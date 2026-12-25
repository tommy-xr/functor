//! The agent drives the view (D25): its `show_view` and `present` requests,
//! walkthrough cards, the highlight they leave, and the app context its tool
//! server reads. The placement rules themselves are [`Layout::agent_show`].

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent_switch;
use crate::decision::{style_flags, Check, Report};
use crate::layout::{Layout, LayoutOp, Placed, Placement, Target, View};
use crate::projects::check_relative;
use crate::session::{Session, SessionMode, SessionStatus};
use crate::state::{
    broadcast_items, check_view, layout_op, placement, save, save_layout, AppState, Command,
};
use crate::tasks::{has_change, Item, PointedCode};

/// Most view requests one run may make; later ones are refused.
pub const MAX_VIEW_REQUESTS: u32 = 20;
/// Most steps in a walkthrough.
pub const MAX_STEPS: usize = 8;
/// Longest step title and note, in characters.
const MAX_TITLE: usize = 80;
const MAX_NOTE: usize = 400;
/// A run's walkthrough opens by itself only if the user has not changed the
/// layout for this long (ms) before the run ended.
pub const AUTO_QUIET_MS: u64 = 3000;

/// What a view request or walkthrough step shows: one of the run's
/// project's files (`lines` `[first, last]`, 1-based), its task's changes
/// (scrolled to `path`), or the game. Paths are relative to the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewTarget {
    File {
        path: String,
        #[serde(default)]
        lines: Option<[u32; 2]>,
    },
    Changes {
        #[serde(default)]
        path: Option<String>,
    },
    Game,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WalkthroughStep {
    pub title: String,
    #[serde(default)]
    pub note: Option<String>,
    pub view: ViewTarget,
}

/// A request from a run's tool server (`POST /agent/view`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewRequest {
    Show {
        view: ViewTarget,
    },
    /// A walkthrough, and the run's report on its change (D35).
    Present {
        steps: Vec<WalkthroughStep>,
        #[serde(default)]
        summary: Option<String>,
        #[serde(default)]
        notes: Option<Vec<String>>,
        #[serde(default)]
        evidence: Vec<Check>,
    },
    /// A review's report on the change (D31), replacing the agent's; with
    /// highlights when the agent gave no walkthrough.
    Report {
        summary: String,
        notes: Vec<String>,
        #[serde(default)]
        evidence: Vec<Check>,
        #[serde(default)]
        steps: Vec<WalkthroughStep>,
    },
    /// The projects the app can switch to (D42).
    ListProjects,
    /// Switch the app to `path`, one `ListProjects` gave (D42).
    OpenProject {
        path: String,
    },
    /// Push the feedback branch checked out in `worktree`, a worktree of
    /// `functor_repo`, and open it as a draft PR (D49). The shell does it;
    /// the core only records the PR it opened ([`ViewRequest::DraftPrOpened`]).
    DraftPr {
        worktree: String,
        title: String,
        #[serde(default)]
        body: String,
    },
    /// The shell opened run's draft PR at `url` from `branch`: never from
    /// a tool server, so never read from one.
    #[serde(skip_deserializing)]
    DraftPrOpened {
        url: String,
        branch: String,
    },
}

/// The answer the agent reads: what happened, or why nothing did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ViewReply {
    pub ok: bool,
    pub message: String,
}

/// What the agent or a walkthrough step last pointed at, until the user
/// scrolls it out of view or its tab stops being shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Highlight {
    pub project: String,
    pub view: View,
    /// A file's lines, `[first, last]`, 1-based.
    pub lines: Option<[u32; 2]>,
    /// The definition `lines` were in, to find them by after an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub within: Option<String>,
    /// A changes view's file, relative to the repo root.
    pub file: Option<String>,
    /// New per highlight, so showing the same again scrolls again.
    pub seq: u64,
}

/// What the tool server's `app_context` tool reports to the agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AppContext {
    /// The task's project, relative to the repo root.
    pub project: String,
    /// The project the user has open; views are shown only in the task's.
    pub active_project: Option<String>,
    /// The game session's debug URL, when it runs this project.
    pub session: Option<String>,
    pub session_mode: SessionMode,
    /// The task's project's canvas.
    pub layout: LayoutContext,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LayoutContext {
    /// In reading order; the user works in the `focused` one.
    pub panes: Vec<PaneContext>,
    /// Panes the user popped out into windows of their own: a view there is
    /// shown there; new views open in `panes`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<PaneContext>,
    pub game: Placement,
    /// Tabs the agent opened that are still open.
    pub agent_tabs: Vec<View>,
    /// "Let the agent arrange views": off, view requests change nothing.
    pub agent_arranges: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaneContext {
    pub tabs: Vec<View>,
    pub shown: Option<View>,
    pub focused: bool,
}

/// The address of `project`'s running game.
fn running_url(state: &AppState, project: &str) -> Option<String> {
    match &state.session {
        Some(Session {
            status: SessionStatus::Running { debug_url, .. },
            ..
        }) if state.active.as_deref() == Some(project) => Some(debug_url.clone()),
        _ => None,
    }
}

/// Whether `project`'s game runs and fills the window.
fn playing_full(state: &AppState, project: &str) -> bool {
    let fills = state.layouts.get(project).is_none_or(Layout::game_fills);
    fills && running_url(state, project).is_some()
}

/// The context for a run in `project` now.
pub fn app_context(state: &AppState, project: &str) -> AppContext {
    let session = running_url(state, project);
    let layout = state.layouts.get(project).cloned().unwrap_or_default();
    let pane = |p: &crate::layout::Pane| PaneContext {
        tabs: p.tabs.clone(),
        shown: p.tabs.get(p.active).cloned(),
        focused: layout.focus == Some(p.id),
    };
    let mut panes: Vec<PaneContext> = layout.panes().into_iter().map(pane).collect();
    // Behind the game, the other tabs are as good as in its pane.
    if layout.home {
        panes = vec![PaneContext {
            tabs: panes.into_iter().flat_map(|p| p.tabs).collect(),
            shown: Some(View::Game),
            focused: true,
        }];
    }
    let windows = layout.windows.iter().map(|w| pane(&w.pane)).collect();
    AppContext {
        project: project.to_string(),
        active_project: state.active.clone(),
        session,
        session_mode: placement(state, project).session_mode(),
        layout: LayoutContext {
            panes,
            windows,
            game: layout.game.placement,
            agent_tabs: layout.agent.tabs.clone(),
            agent_arranges: layout.agent.arranges,
        },
    }
}

/// For each running task whose context changed since its tool server last
/// got it, a `Command::AppContext`; forgets tasks no longer running.
pub(crate) fn refresh_contexts(state: &mut AppState, commands: &mut Vec<Command>) {
    let running: Vec<(u64, u64, String)> = state
        .tasks
        .iter()
        .filter_map(|t| Some((t.id, t.run.as_ref()?.id, t.project.clone())))
        .collect();
    state
        .contexts
        .retain(|id, _| running.iter().any(|(t, ..)| t == id));
    for (task, run, project) in running {
        let context = app_context(state, &project);
        if state.contexts.get(&task) != Some(&context) {
            state.contexts.insert(task, context.clone());
            commands.push(Command::AppContext { task, run, context });
        }
    }
}

/// The layout view `target` shows, for task `task`.
fn view_of(target: &ViewTarget, task: u64) -> View {
    match target {
        ViewTarget::File { path, .. } => View::File { path: path.clone() },
        ViewTarget::Changes { .. } => View::Changes { task },
        ViewTarget::Game => View::Game,
    }
}

/// `target` in words: "game.fun, lines 4–5", "the changes", "the game".
pub fn describe(target: &ViewTarget) -> String {
    match target {
        ViewTarget::File {
            path,
            lines: Some([a, b]),
        } if a == b => format!("{path}, line {a}"),
        ViewTarget::File {
            path,
            lines: Some([a, b]),
        } => format!("{path}, lines {a}–{b}"),
        ViewTarget::File { path, .. } => path.clone(),
        ViewTarget::Changes { path: Some(path) } => format!("the changes to {path}"),
        ViewTarget::Changes { path: None } => "the changes".to_string(),
        ViewTarget::Game => "the game".to_string(),
    }
}

/// Why `target` cannot be shown for task `task` in `project` now: the file
/// view's rules (project-relative, listed), a change needs git.
fn check_target(
    state: &AppState,
    project: &str,
    task: u64,
    target: &ViewTarget,
) -> Result<(), String> {
    match target {
        ViewTarget::File { path, lines } => {
            if let Some([a, b]) = lines {
                if *a == 0 || a > b {
                    return Err(format!(
                        "lines [{a}, {b}]: give [first, last] with 1 <= first <= last"
                    ));
                }
            }
            check_view(state, project, &View::File { path: path.clone() }).map_err(|e| {
                let listed: Vec<&str> = state.files.iter().take(30).map(String::as_str).collect();
                format!("{e}; its files are: {}", listed.join(", "))
            })
        }
        ViewTarget::Changes { path } => {
            if !state.tracks_changes {
                return Err(
                    "changes are tracked only in a git repository: show the file instead"
                        .to_string(),
                );
            }
            if let Some(path) = path {
                check_relative(path)?;
            }
            check_view(state, project, &View::Changes { task })
        }
        ViewTarget::Game => Ok(()),
    }
}

/// Why `steps` is not a walkthrough: 1 to [`MAX_STEPS`], short titles and notes.
fn check_steps(steps: &[WalkthroughStep]) -> Result<(), String> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!(
            "a walkthrough has 1 to {MAX_STEPS} steps, not {}",
            steps.len()
        ));
    }
    for (i, step) in steps.iter().enumerate() {
        let n = i + 1;
        let title = step.title.trim();
        if title.is_empty() || title.chars().count() > MAX_TITLE {
            return Err(format!("step {n}: a title is 1 to {MAX_TITLE} characters"));
        }
        if step
            .note
            .as_ref()
            .is_some_and(|n| n.chars().count() > MAX_NOTE)
        {
            return Err(format!("step {n}: a note is at most {MAX_NOTE} characters"));
        }
    }
    Ok(())
}

/// Answers run `run` of task `task`'s view request with a
/// `Command::ViewReply`; whether the state changed.
pub(crate) fn agent_view(
    state: &mut AppState,
    task: u64,
    run: u64,
    review: bool,
    request: ViewRequest,
    commands: &mut Vec<Command>,
) -> bool {
    let handled = match (review, request) {
        (_, ViewRequest::ListProjects) => agent_switch::list(state, task, run, review),
        (_, ViewRequest::OpenProject { path }) => {
            agent_switch::open(state, task, run, review, &path, commands)
        }
        (_, ViewRequest::DraftPr { .. }) => Err("the app opens a draft PR itself".to_string()),
        (false, ViewRequest::DraftPrOpened { url, branch }) => {
            draft_pr_opened(state, task, url, branch, commands)
        }
        (true, request) => report(state, task, run, request),
        (false, request) => handle(state, task, run, request, commands),
    };
    let (ok, message, changed) = match handled {
        Ok((message, changed)) => (true, message, changed),
        Err(message) => (false, message, false),
    };
    commands.push(Command::ViewReply(ViewReply { ok, message }));
    changed
}

/// A run of task `id` has a draft PR at `url` (the shell opened it):
/// kept on the task, where the chat and the headset show its link.
fn draft_pr_opened(
    state: &mut AppState,
    id: u64,
    url: String,
    branch: String,
    commands: &mut Vec<Command>,
) -> Result<(String, bool), String> {
    let root = Path::new(&state.repo_root).to_path_buf();
    // Kept even when the run ended while the PR was opened: the PR exists.
    let task = (state.tasks.iter_mut())
        .find(|t| t.id == id)
        .ok_or(format!("the task is gone: the draft PR {url} is open, but not on a task"))?;
    task.transcript.push(Item::DraftPr {
        url: url.clone(),
        branch,
    });
    commands.push(save(&root, task));
    broadcast_items(commands, task, vec![task.transcript.len() - 1]);
    Ok((
        format!(
            "Opened the draft PR {url}. The chat and the headset show its link; give it in your \
             reply too."
        ),
        false,
    ))
}

/// A review's `report`, held with the review (a later call replaces it)
/// until it ends: then its report replaces the agent's, and its steps become
/// the walkthrough when the run that made the change gave none.
fn report(
    state: &mut AppState,
    id: u64,
    run: u64,
    request: ViewRequest,
) -> Result<(String, bool), String> {
    let ViewRequest::Report {
        summary,
        notes,
        evidence,
        steps,
    } = request
    else {
        return Err("a review only reports: nothing was shown".to_string());
    };
    let preparing =
        |t: &crate::tasks::Task| t.id == id && t.review.as_ref().is_some_and(|r| r.preparing(run));
    let task = state
        .tasks
        .iter()
        .find(|t| preparing(t))
        .ok_or("this review has ended: nothing was saved")?;
    let project = task.project.clone();
    // The run's own items: after its user message.
    let start = run as usize + 1;
    let walked = (task.transcript.iter().skip(start)).any(|i| matches!(i, Item::Walkthrough { .. }));
    let report = Report::new(Some(summary), Some(notes), evidence)
        .map_err(|e| format!("{e}; nothing was saved"))?
        .filter(|r| r.summary.is_some())
        .ok_or("a report needs a summary; nothing was saved")?;
    let flags = style_flags(report.summary.as_deref().unwrap_or_default());
    let mut also = String::new();
    let steps = match (steps.is_empty(), walked) {
        (true, _) => vec![],
        (false, true) => {
            also = " The agent's own walkthrough stays: your steps were left out.".to_string();
            vec![]
        }
        _ if state.active.as_deref() != Some(project.as_str()) => {
            also = " The user has another project open: your steps were left out.".to_string();
            vec![]
        }
        (false, false) => {
            check_steps(&steps)?;
            for (i, step) in steps.iter().enumerate() {
                check_target(state, &project, id, &step.view)
                    .map_err(|e| format!("step {}: {e}; nothing was saved", i + 1))?;
            }
            steps
        }
    };
    let task = state.tasks.iter_mut().find(|t| preparing(t)).expect("found");
    task.review.as_mut().expect("found").staged = Some((report, steps));
    if !flags.is_empty() {
        also += &format!(
            " Its summary breaks Simplified Technical English rules: {} Call `report` again to fix it, or stop.",
            flags.join(" ")
        );
    }
    let saved = "Saved: it shows on the decision page when you stop.";
    Ok((format!("{saved}{also}"), false))
}

/// A review that ended: its staged report replaces the agent's summary and
/// notes; the agent's checks stay as they ran (the verdict's first rule
/// reads a failed one), the review's added after them; its steps become the
/// walkthrough (checked when staged). Whether it had one.
pub(crate) fn publish_review(task: &mut crate::tasks::Task, commands: &mut Vec<Command>) -> bool {
    let Some((mut report, steps)) = task.review.as_mut().and_then(|r| r.staged.take()) else {
        return false;
    };
    // First, so the cap never drops them.
    let mut evidence: Vec<Check> = (task.report.iter())
        .flat_map(|r| &r.evidence)
        .cloned()
        .collect();
    let reviews: Vec<Check> = (std::mem::take(&mut report.evidence).into_iter())
        .filter(|c| !evidence.contains(c))
        .collect();
    evidence.extend(reviews);
    evidence.truncate(crate::decision::MAX_ITEMS);
    report.evidence = evidence;
    task.report = Some(Report {
        reviewed: true,
        ..report
    });
    if !steps.is_empty() {
        task.transcript.push(Item::Walkthrough {
            steps,
            current: None,
        });
        broadcast_items(commands, task, vec![task.transcript.len() - 1]);
    }
    true
}

fn handle(
    state: &mut AppState,
    id: u64,
    run: u64,
    request: ViewRequest,
    commands: &mut Vec<Command>,
) -> Result<(String, bool), String> {
    if matches!(request, ViewRequest::Report { .. }) {
        return Err("only a review reports: use `present`".to_string());
    }
    let active = state.active.clone();
    let task = state
        .tasks
        .iter_mut()
        .find(|t| t.id == id && t.run.as_ref().is_some_and(|r| r.id == run))
        .ok_or("this run has ended: nothing can be shown for it")?;
    let project = task.project.clone();
    if active.as_deref() != Some(project.as_str()) {
        let other = active.as_deref().unwrap_or("nothing");
        return Err(format!(
            "the user has {other} open, not {project}: nothing was shown"
        ));
    }
    // Refused requests count too, so a confused agent cannot flood the app.
    let views = &mut task.run.as_mut().expect("found").views;
    if *views >= MAX_VIEW_REQUESTS {
        return Err(format!(
            "this run has made {MAX_VIEW_REQUESTS} view requests, the most one run may: nothing was shown"
        ));
    }
    *views += 1;
    let arranges = state.layouts.get(&project).is_none_or(|l| l.agent.arranges);
    let playing = playing_full(state, &project);
    match request {
        ViewRequest::Report { .. } => unreachable!("refused above"),
        ViewRequest::ListProjects | ViewRequest::OpenProject { .. } => {
            unreachable!("agent_switch's")
        }
        ViewRequest::DraftPr { .. } | ViewRequest::DraftPrOpened { .. } => {
            unreachable!("answered in agent_view")
        }
        ViewRequest::Show { view } => {
            check_target(state, &project, id, &view)?;
            if !arranges {
                return Ok((off(&view), false));
            }
            let (message, _) = agent_show(state, &project, [id, run], &view, commands)?;
            Ok((message, true))
        }
        ViewRequest::Present {
            steps,
            summary,
            notes,
            evidence,
        } => {
            check_steps(&steps)?;
            for (i, step) in steps.iter().enumerate() {
                check_target(state, &project, id, &step.view)
                    .map_err(|e| format!("step {}: {e}; nothing was added", i + 1))?;
            }
            let report = Report::new(summary, notes, evidence)
                .map_err(|e| format!("{e}; nothing was added"))?;
            let n = steps.len();
            let root = Path::new(&state.repo_root).to_path_buf();
            let task = state.tasks.iter_mut().find(|t| t.id == id).expect("found");
            task.transcript.push(Item::Walkthrough {
                steps,
                current: None,
            });
            let changed = task.report != report;
            task.report = report;
            commands.push(save(&root, task));
            broadcast_items(commands, task, vec![task.transcript.len() - 1]);
            let then = match arranges {
                true if playing => "the game stays in full view when this run ends, and its steps open when the user clicks them",
                true => "its first step opens beside the user's work when this run ends",
                false => "the user has turned off \"Let the agent arrange views\", so it opens only when they click it",
            };
            Ok((
                format!(
                    "Added a walkthrough of {n} step{} to the chat; {then}.",
                    plural(n)
                ),
                // The report rides with the task, in the state.
                changed,
            ))
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn off(view: &ViewTarget) -> String {
    format!(
        "The user has turned off \"Let the agent arrange views\" for this project: {} was not opened.",
        describe(view)
    )
}

/// Shows `target` for run `[task, run]` under the agent's rules and
/// highlights it; what happened, in words and as a [`Placed`].
fn agent_show(
    state: &mut AppState,
    project: &str,
    run: [u64; 2],
    target: &ViewTarget,
    commands: &mut Vec<Command>,
) -> Result<(String, Placed), String> {
    let view = view_of(target, run[0]);
    let mut layout = state.layouts.get(project).cloned().unwrap_or_default();
    let before = layout.clone();
    let placed = layout.agent_show(&view, state.canvas_stacked, run, |v| {
        check_view(state, project, v)
    })?;
    if layout != before {
        save_layout(state, project, layout, commands);
    }
    let what = describe(target);
    let message = match placed {
        Placed::Opened => format!("Opened {what} in the pane beside the user's."),
        Placed::Shown => format!("Showed {what} in the pane beside the user's."),
        // The user is reading it: neither scrolled nor highlighted under them.
        Placed::InView => {
            let message =
                format!("{what} is the tab the user is reading; it was left as they have it.");
            return Ok((message, placed));
        }
        Placed::Behind => {
            let message = format!(
                "The user's canvas is too narrow to split, so {what} is a tab behind the one they are reading; it was not brought forward."
            );
            return Ok((message, placed));
        }
        Placed::GameElsewhere(placement) => {
            let where_ = match placement {
                Placement::Mini => "in its mini view",
                _ => "in its own window",
            };
            let message = format!("The game is already in sight {where_}; nothing was moved.");
            return Ok((message, placed));
        }
    };
    highlight(state, project, &view, target);
    Ok((message, placed))
}

/// Points the highlight at `target`'s lines or changed file, when it has one.
fn highlight(state: &mut AppState, project: &str, view: &View, target: &ViewTarget) {
    let (lines, file) = match target {
        ViewTarget::File { lines, .. } => (*lines, None),
        ViewTarget::Changes { path } => {
            let repo = |p: &String| match project {
                "." => p.clone(),
                _ => format!("{project}/{p}"),
            };
            (None, path.as_ref().map(repo))
        }
        ViewTarget::Game => (None, None),
    };
    if lines.is_none() && file.is_none() {
        state.highlight = None;
        return;
    }
    // Never reused, so a page that scrolled to one never skips the next.
    state.highlight_seq += 1;
    let seq = state.highlight_seq;
    state.highlight = Some(Highlight {
        project: project.to_string(),
        view: view.clone(),
        lines,
        within: None,
        file,
        seq,
    });
}

/// Drops the highlight once its tab is not shown in the active project's
/// canvas or a window of its own (closed, or the user opened something over it).
pub(crate) fn prune_highlight(state: &mut AppState) {
    let Some(h) = &state.highlight else {
        return;
    };
    let shown = state.active.as_ref() == Some(&h.project)
        && state.layouts.get(&h.project).is_some_and(|l| {
            let windows = l.windows.iter().map(|w| &w.pane);
            l.panes()
                .into_iter()
                .chain(windows)
                .any(|p| p.tabs.get(p.active) == Some(&h.view))
        });
    if !shown {
        state.highlight = None;
    }
}

/// The walkthrough at `item` of task `id`, mutably, with its project.
fn walkthrough(
    state: &mut AppState,
    id: u64,
    item: usize,
) -> Result<(&mut Vec<WalkthroughStep>, &mut Option<usize>), String> {
    let task = state
        .tasks
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("there is no task {id}"))?;
    match task.transcript.get_mut(item) {
        Some(Item::Walkthrough { steps, current }) => Ok((steps, current)),
        _ => Err(format!("task {id} has no walkthrough at {item}")),
    }
}

/// The user clicked step `step` of the walkthrough at `item`: its view
/// opens as "Show code" opens one (beside, or focused where it is), then
/// is highlighted and marked current. Whether the state changed.
pub(crate) fn step_clicked(
    state: &mut AppState,
    id: u64,
    item: usize,
    step: usize,
    commands: &mut Vec<Command>,
) -> Result<bool, String> {
    let project = state
        .tasks
        .iter()
        .find(|t| t.id == id)
        .map(|t| t.project.clone())
        .ok_or_else(|| format!("there is no task {id}"))?;
    if state.active.as_deref() != Some(project.as_str()) {
        return Err(format!("task {id} is in another project"));
    }
    let (steps, _) = walkthrough(state, id, item)?;
    let target = steps
        .get(step)
        .ok_or_else(|| format!("the walkthrough has no step {}", step + 1))?
        .view
        .clone();
    available(state, &project, id, &target)?;
    let view = view_of(&target, id);
    let in_sight = view == View::Game && !placement(state, &project).tabbed();
    let changed = !in_sight && open_beside(state, &project, &view, &target, commands);
    state.user_layout_at = Some(state.clock);
    mark_current(state, id, item, step, commands);
    Ok(changed)
}

/// The user asked for the `code` of a spot they pointed at in `project`: it
/// shows beside the game. Whether the state changed.
pub(crate) fn code_clicked(
    state: &mut AppState,
    project: String,
    code: PointedCode,
    commands: &mut Vec<Command>,
) -> Result<bool, String> {
    if state.active.as_ref() != Some(&project) {
        return Err(format!("{} is in another project", code.file));
    }
    let view = View::File { path: code.file.clone() };
    let target = ViewTarget::File { path: code.file, lines: Some([code.line, code.line]) };
    check_target(state, &project, 0, &target)?;
    open_beside(state, &project, &view, &target, commands);
    if let Some(h) = &mut state.highlight {
        h.within = code.within;
    }
    state.user_layout_at = Some(state.clock);
    // At least the highlight is new.
    Ok(true)
}

/// Opens `view` beside what the user looks at (never over the game), or shows it where it is open,
/// with `target`'s lines or file highlighted. Whether the layout changed.
fn open_beside(
    state: &mut AppState,
    project: &str,
    view: &View,
    target: &ViewTarget,
    commands: &mut Vec<Command>,
) -> bool {
    let open = LayoutOp::Open {
        view: view.clone(),
        target: state.layouts.get(project).map_or(Target::Side, |l| l.beside_game(view)),
    };
    let changed = layout_op(state, open, commands);
    highlight(state, project, view, target);
    changed
}

/// Why a walkthrough step cannot be shown now: its file is gone, or its
/// task's change is (the card shows it as unavailable).
fn available(
    state: &AppState,
    project: &str,
    task: u64,
    target: &ViewTarget,
) -> Result<(), String> {
    match target {
        ViewTarget::Changes { .. } => {
            let t = state.tasks.iter().find(|t| t.id == task);
            match t.is_some_and(has_change) && state.tracks_changes {
                true => Ok(()),
                false => Err("this step's change is no longer there".to_string()),
            }
        }
        target => check_target(state, project, task, target),
    }
}

/// Marks step `step` current, saving and broadcasting the item.
fn mark_current(
    state: &mut AppState,
    id: u64,
    item: usize,
    step: usize,
    commands: &mut Vec<Command>,
) {
    let root = Path::new(&state.repo_root).to_path_buf();
    let task = state
        .tasks
        .iter_mut()
        .find(|t| t.id == id)
        .expect("checked");
    if let Some(Item::Walkthrough { current, .. }) = task.transcript.get_mut(item) {
        *current = Some(step);
    }
    commands.push(save(&root, task));
    broadcast_items(commands, task, vec![item]);
}

/// Run `run` of task `id` ended: the first step of its last walkthrough
/// opens under the agent's rules, once, if no step of it was shown yet, the
/// setting is on, its project is open, no running game fills the window
/// (it is what the user is looking at) and the user has not changed the
/// layout in the [`AUTO_QUIET_MS`] before. Whether the state changed.
pub(crate) fn auto_apply(
    state: &mut AppState,
    id: u64,
    run: u64,
    commands: &mut Vec<Command>,
) -> bool {
    let Some(task) = state.tasks.iter().find(|t| t.id == id) else {
        return false;
    };
    let project = task.project.clone();
    let last = task
        .transcript
        .iter()
        .enumerate()
        .skip(run as usize + 1)
        .rev()
        .find_map(|(i, item)| match item {
            Item::Walkthrough { steps, current } => Some((i, steps.first().cloned(), *current)),
            _ => None,
        });
    let Some((item, Some(first), None)) = last else {
        return false;
    };
    let quiet = state
        .user_layout_at
        .is_none_or(|at| state.clock.saturating_sub(at) >= AUTO_QUIET_MS);
    let arranges = state.layouts.get(&project).is_none_or(|l| l.agent.arranges);
    if !quiet || !arranges || playing_full(state, &project) || state.active.as_deref() != Some(project.as_str()) {
        return false;
    }
    if available(state, &project, id, &first.view).is_err() {
        return false;
    }
    // A step left behind the user's tab (a stacked canvas) was not shown:
    // the card stays at its start.
    match agent_show(state, &project, [id, run], &first.view, commands) {
        Ok((_, Placed::Behind)) => true,
        Ok(_) => {
            mark_current(state, id, item, 0, commands);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{Entries, Project};
    use crate::protocol::{ClientMsg, ServerMsg};
    use crate::state::{update, Event};
    use crate::tasks::{AgentEvent, Harness, RunEvent};

    fn project(path: &str) -> Project {
        Project {
            name: path.rsplit('/').next().unwrap().to_string(),
            path: path.to_string(),
            entries: Entries::Single {
                file: "game.fun".to_string(),
            },
        }
    }

    const A: &str = "examples/a";

    /// Project a open (game.fun listed, a.fun the user's tab) with task 1
    /// running (run 0).
    fn running() -> AppState {
        let mut s = AppState {
            repo_root: "/repo".to_string(),
            projects: vec![project(A), project("examples/b")],
            active: Some(A.to_string()),
            files: ["a.fun", "functor.json", "game.fun"]
                .map(String::from)
                .to_vec(),
            harnesses: vec![Harness::Claude],
            tracks_changes: true,
            ..AppState::none()
        };
        s.layouts.insert(A.to_string(), user_layout());
        let new = Event::NewTask {
            id: Ok(1),
            message: "make it count by two".to_string(),
            harness: Harness::Claude,
            points: Vec::new(),
            voice: None,
            scope: Default::default(),
        };
        update(s, new).0
    }

    /// One pane showing a.fun, behind it the game.
    fn user_layout() -> Layout {
        let mut l = Layout::initial();
        let open = LayoutOp::Open {
            view: file("a.fun"),
            target: Target::Focused,
        };
        l.apply(open, |_| Ok(())).unwrap();
        l
    }

    fn file(path: &str) -> View {
        View::File {
            path: path.to_string(),
        }
    }

    fn show(target: ViewTarget) -> Event {
        Event::AgentView {
            task: 1,
            run: 0,
            review: false,
            request: ViewRequest::Show { view: target },
        }
    }

    fn game_fun(lines: Option<[u32; 2]>) -> ViewTarget {
        ViewTarget::File {
            path: "game.fun".to_string(),
            lines,
        }
    }

    fn present(steps: Vec<WalkthroughStep>) -> Event {
        Event::AgentView {
            task: 1,
            run: 0,
            review: false,
            request: ViewRequest::Present {
                steps,
                summary: None,
                notes: None,
                evidence: vec![],
            },
        }
    }

    fn step(title: &str, view: ViewTarget) -> WalkthroughStep {
        WalkthroughStep {
            title: title.to_string(),
            note: None,
            view,
        }
    }

    fn reply(commands: &[Command]) -> &ViewReply {
        let replies: Vec<&ViewReply> = commands
            .iter()
            .filter_map(|c| match c {
                Command::ViewReply(r) => Some(r),
                _ => None,
            })
            .collect();
        assert_eq!(replies.len(), 1, "{commands:?}");
        replies[0]
    }

    fn layout(s: &AppState) -> &Layout {
        &s.layouts[A]
    }

    fn ended(s: AppState) -> (AppState, Vec<Command>) {
        let s = update(
            s,
            agent_event(AgentEvent::Finished {
                ok: true,
                summary: None,
            }),
        )
        .0;
        update(
            s,
            Event::Run {
                task: 1,
                run: 0,
                event: RunEvent::Ended { error: None },
            },
        )
    }

    fn agent_event(event: AgentEvent) -> Event {
        Event::Run {
            task: 1,
            run: 0,
            event: RunEvent::Agent(event),
        }
    }

    fn walkthrough(s: &AppState) -> (usize, Vec<WalkthroughStep>, Option<usize>) {
        let t = s.tasks.iter().find(|t| t.id == 1).unwrap();
        t.transcript
            .iter()
            .enumerate()
            .find_map(|(i, item)| match item {
                Item::Walkthrough { steps, current } => Some((i, steps.clone(), *current)),
                _ => None,
            })
            .expect("a walkthrough")
    }

    #[test]
    fn show_view_opens_beside_the_user_and_highlights_the_lines() {
        let s = running();
        let (s, commands) = update(s, show(game_fun(Some([4, 5]))));
        let r = reply(&commands);
        assert!(r.ok, "{r:?}");
        assert_eq!(
            r.message,
            "Opened game.fun, lines 4–5 in the pane beside the user's."
        );
        assert_eq!(
            crate::print_layout(layout(&s)),
            "right 50% (>#1[game, *file:a.fun] | #3[*file:game.fun])"
        );
        assert_eq!(layout(&s).agent.tabs, [file("game.fun")]);
        let h = s.highlight.clone().unwrap();
        assert_eq!(
            (h.view, h.lines, h.project.as_str()),
            (file("game.fun"), Some([4, 5]), A)
        );
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::SaveLayout { .. })));
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::Broadcast(ServerMsg::State { .. }))));
    }

    #[test]
    fn a_bad_or_foreign_request_is_refused_with_a_reason_and_changes_nothing() {
        let s = running();
        let before = s.layouts.clone();
        for (target, why) in [
            (
                ViewTarget::File {
                    path: "../secret".into(),
                    lines: None,
                },
                "not a path inside",
            ),
            (
                ViewTarget::File {
                    path: "/etc/passwd".into(),
                    lines: None,
                },
                "not a path inside",
            ),
            (
                ViewTarget::File {
                    path: "notes.txt".into(),
                    lines: None,
                },
                "its files are: a.fun, functor.json, game.fun",
            ),
            (game_fun(Some([0, 2])), "1 <= first"),
            (game_fun(Some([5, 4])), "1 <= first"),
            (
                ViewTarget::Changes {
                    path: Some("../x".into()),
                },
                "not a path inside",
            ),
        ] {
            let (next, commands) = update(s.clone(), show(target.clone()));
            let r = reply(&commands);
            assert!(!r.ok && r.message.contains(why), "{target:?}: {r:?}");
            assert_eq!(next.layouts, before);
            assert_eq!(next.highlight, None);
        }
        // Another task's, an ended run's, or a run that never was.
        for (task, run) in [(2, 0), (1, 7)] {
            let request = ViewRequest::Show {
                view: ViewTarget::Game,
            };
            let review = false;
            let event = Event::AgentView {
                task,
                run,
                review,
                request,
            };
            let (_, commands) = update(s.clone(), event);
            assert!(
                reply(&commands).message.contains("this run has ended"),
                "{commands:?}"
            );
        }
        // The user has another project open.
        let (b, _) = update(
            s.clone(),
            Event::Client(ClientMsg::SetActiveProject {
                path: "examples/b".into(),
            }),
        );
        let (b, commands) = update(b, show(game_fun(None)));
        assert!(reply(&commands)
            .message
            .contains("the user has examples/b open"));
        assert_eq!(b.layouts.get(A), before.get(A));
        // Outside git there are no changes to show.
        let mut untracked = s.clone();
        untracked.tracks_changes = false;
        let (_, commands) = update(untracked, show(ViewTarget::Changes { path: None }));
        assert!(reply(&commands)
            .message
            .contains("only in a git repository"));
    }

    #[test]
    fn the_draft_pr_the_shell_opened_is_kept_on_the_runs_task() {
        let request = |request| Event::AgentView {
            task: 1,
            run: 0,
            review: false,
            request,
        };
        let opened = || {
            request(ViewRequest::DraftPrOpened {
                url: "https://github.com/o/functor/pull/7".to_string(),
                branch: "app/feedback-x".to_string(),
            })
        };
        let (s, commands) = update(running(), opened());
        let r = reply(&commands);
        assert!(r.ok && r.message.starts_with("Opened the draft PR https://"), "{r:?}");
        let t = s.tasks.iter().find(|t| t.id == 1).unwrap();
        assert_eq!(
            crate::print_item(t.transcript.last().unwrap()),
            "draft pr: https://github.com/o/functor/pull/7 (app/feedback-x)"
        );
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::SaveTask { .. })));
        // The run ended while the PR opened: kept all the same.
        let (s, commands) = update(ended(s).0, opened());
        assert!(reply(&commands).ok);
        let t = s.tasks.iter().find(|t| t.id == 1).unwrap();
        assert!(matches!(t.transcript.last(), Some(Item::DraftPr { .. })));
        // Only the shell says a PR opened; the core opens none.
        let forged = r#"{"op": "draft_pr_opened", "url": "https://x", "branch": "b"}"#;
        assert!(serde_json::from_str::<ViewRequest>(forged).is_err());
        let ask = ViewRequest::DraftPr {
            worktree: "/w".to_string(),
            title: "t".to_string(),
            body: String::new(),
        };
        let (_, commands) = update(running(), request(ask));
        assert!(!reply(&commands).ok);
    }

    #[test]
    fn a_run_may_make_only_so_many_view_requests() {
        let mut s = running();
        for _ in 0..MAX_VIEW_REQUESTS {
            let commands;
            (s, commands) = update(s, show(ViewTarget::Game));
            assert!(reply(&commands).ok);
        }
        let (s, commands) = update(s, show(game_fun(None)));
        let r = reply(&commands);
        assert!(!r.ok && r.message.contains("the most one run may"), "{r:?}");
        assert!(layout(&s).find(&file("game.fun")).is_none());
        // A walkthrough counts as one too.
        let (_, commands) = update(s, present(vec![step("t", ViewTarget::Game)]));
        assert!(!reply(&commands).ok);
    }

    #[test]
    fn with_the_setting_off_nothing_moves_but_the_card_is_added() {
        let s = running();
        let off = LayoutOp::AgentArranges { on: false };
        let (s, _) = update(s, Event::Client(ClientMsg::Layout { op: off }));
        let before = layout(&s).clone();
        let (s, commands) = update(s, show(game_fun(Some([1, 2]))));
        let r = reply(&commands);
        assert!(r.ok && r.message.contains("turned off"), "{r:?}");
        assert_eq!(layout(&s), &before);
        assert_eq!(s.highlight, None);
        let (s, commands) = update(s, present(vec![step("The rule", game_fun(Some([1, 2])))]));
        assert!(reply(&commands)
            .message
            .contains("opens only when they click it"));
        let (s, _) = ended(s);
        assert_eq!(walkthrough(&s).2, None, "not applied at the end");
        assert_eq!(layout(&s), &before);
    }

    #[test]
    fn present_adds_one_saved_card_and_refuses_a_bad_step_whole() {
        let s = running();
        let steps = vec![
            step("The new step", game_fun(Some([4, 5]))),
            step("The game", ViewTarget::Game),
        ];
        let (next, commands) = update(s.clone(), present(steps.clone()));
        assert!(reply(&commands).ok);
        assert_eq!(walkthrough(&next), (1, steps.clone(), None));
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::SaveTask { .. })));
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::Broadcast(ServerMsg::Item { index: 1, .. }))));
        assert_eq!(
            next.layouts, s.layouts,
            "nothing opens while the run goes on"
        );
        let long = "x".repeat(81);
        for (bad, why) in [
            (vec![], "1 to 8 steps"),
            (vec![step("t", ViewTarget::Game); 9], "1 to 8 steps"),
            (vec![step(" ", ViewTarget::Game)], "step 1: a title"),
            (vec![step(&long, ViewTarget::Game)], "step 1: a title"),
            (
                vec![
                    steps[0].clone(),
                    step(
                        "Gone",
                        ViewTarget::File {
                            path: "x.fun".into(),
                            lines: None,
                        },
                    ),
                ],
                "step 2: x.fun is not one of",
            ),
        ] {
            let (after, commands) = update(s.clone(), present(bad));
            let r = reply(&commands);
            assert!(!r.ok && r.message.contains(why), "{r:?}");
            assert_eq!(after.tasks[0].transcript.len(), 1, "no card");
        }
    }

    #[test]
    fn present_keeps_the_runs_report_until_the_next_run() {
        let request = |notes: Option<Vec<String>>| Event::AgentView {
            task: 1,
            run: 0,
            review: false,
            request: ViewRequest::Present {
                steps: vec![step("The game", ViewTarget::Game)],
                summary: Some("The agent changed one value.".into()),
                notes,
                evidence: vec![Check {
                    ran: "functor test".into(),
                    result: "4 expects pass".into(),
                    ok: true,
                }],
            },
        };
        let (s, commands) = update(running(), request(Some(vec!["Not tried on a pad.".into()])));
        assert!(reply(&commands).ok);
        let report = s.tasks[0].report.clone().expect("a report");
        assert_eq!(
            report.summary.as_deref(),
            Some("The agent changed one value.")
        );
        assert_eq!(report.notes, Some(vec!["Not tried on a pad.".to_string()]));
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::Broadcast(ServerMsg::State { .. }))));
        let back = crate::tasks::from_stored(&crate::tasks::to_stored(&s.tasks[0])).unwrap();
        assert_eq!(back.report, Some(report));

        // A malformed report is refused whole: no card, the report as it was.
        let (after, commands) = update(s.clone(), request(Some(vec![" ".into()])));
        assert!(!reply(&commands).ok);
        assert_eq!(after.tasks[0].transcript, s.tasks[0].transcript);
        assert_eq!(after.tasks[0].report, s.tasks[0].report);

        // The next run starts without it.
        let (s, _) = ended(s);
        assert!(s.tasks[0].report.is_some());
        let more = Event::Client(ClientMsg::SendMessage {
            task: 1,
            message: "And the other one".into(),
            points: Vec::new(),
        });
        let (s, _) = update(s, more);
        assert_eq!(s.tasks[0].report, None);

        let wire = r#"{"op": "present", "steps": [{"title": "t", "view": {"kind": "game"}}], "summary": "s", "notes": ["n"], "evidence": [{"ran": "r", "result": "x", "ok": true}]}"#;
        assert!(serde_json::from_str::<ViewRequest>(wire).is_ok());
        let extra = wire.replace(r#""ok": true"#, r#""ok": true, "why": 1"#);
        assert!(serde_json::from_str::<ViewRequest>(&extra).is_err());
    }

    #[test]
    fn at_the_end_of_the_run_the_first_step_opens_once() {
        let s = running();
        let steps = vec![
            step("The rule", game_fun(Some([4, 5]))),
            step("The game", ViewTarget::Game),
        ];
        let (s, _) = update(s, present(steps));
        let (s, _) = ended(s);
        assert_eq!(walkthrough(&s).2, Some(0));
        assert_eq!(
            crate::print_layout(layout(&s)),
            "right 50% (>#1[game, *file:a.fun] | #3[*file:game.fun])"
        );
        assert_eq!(s.highlight.as_ref().unwrap().lines, Some([4, 5]));
        assert!(layout(&s).agent.restore.is_some());
        // "Restore my layout" puts the user's back in one step.
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::Layout {
                op: LayoutOp::Restore,
            }),
        );
        assert_eq!(crate::print_layout(layout(&s)), ">#1[game, *file:a.fun]");
        assert_eq!(s.highlight, None, "its tab is gone");
        // The next run's end does not apply it again.
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::SendMessage {
                task: 1,
                message: "and?".into(),
                points: Vec::new(),
            }),
        );
        let run = s.tasks[0].run.as_ref().unwrap().id;
        let s = update(
            s,
            Event::Run {
                task: 1,
                run,
                event: RunEvent::Ended { error: None },
            },
        )
        .0;
        assert_eq!(crate::print_layout(layout(&s)), ">#1[game, *file:a.fun]");
    }

    #[test]
    fn at_the_end_of_the_run_a_game_that_fills_the_window_stays() {
        // With no other view open, or in front of them.
        let mut front = user_layout();
        front.apply(LayoutOp::Home, |_| Ok(())).unwrap();
        for fills in [Layout::initial(), front] {
            let end = |mut s: AppState| {
                s.layouts.insert(A.to_string(), fills.clone());
                let (s, _) = update(s, present(vec![step("The rule", game_fun(None))]));
                ended(s).0
            };
            let s = end(live(running()));
            assert_eq!(layout(&s), &fills);
            assert_eq!(walkthrough(&s).2, None, "its card waits at the start");
            // Stopped, there is nothing there to look at.
            assert_eq!(walkthrough(&end(running())).2, Some(0));
        }
    }

    #[test]
    fn the_end_of_run_step_waits_for_a_quiet_layout_and_an_untouched_card() {
        let steps = vec![step("The rule", game_fun(None))];
        // The user moved a tab a second before the run ended.
        let mut s = running();
        s.clock = 10_000;
        let (mut s, _) = update(
            s,
            Event::Client(ClientMsg::Layout {
                op: LayoutOp::Split {
                    pane: 1,
                    direction: crate::layout::Direction::Down,
                },
            }),
        );
        let (s2, _) = update(s.clone(), present(steps.clone()));
        let mut busy = s2.clone();
        busy.clock = 11_000;
        let (busy, _) = ended(busy);
        assert_eq!(walkthrough(&busy).2, None);
        // Three seconds later it is quiet enough.
        s = s2;
        s.clock = 10_000 + AUTO_QUIET_MS;
        let (quiet, _) = ended(s);
        assert_eq!(walkthrough(&quiet).2, Some(0));
        // A card the user already stepped through is theirs.
        let (s, _) = update(
            running(),
            present(vec![step("a", game_fun(None)), step("b", ViewTarget::Game)]),
        );
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 1,
            }),
        );
        let mut s = s;
        s.clock = 60_000;
        let before = layout(&s).clone();
        let (s, _) = ended(s);
        assert_eq!(walkthrough(&s).2, Some(1));
        assert_eq!(layout(&s), &before);
    }

    fn code(path: &str, line: u32) -> Event {
        code_in("examples/a", path, line)
    }

    fn code_in(project: &str, path: &str, line: u32) -> Event {
        let (shape, within) = ("cube".to_string(), Some("tree".to_string()));
        let code = PointedCode { shape, within, file: path.to_string(), line };
        Event::Client(ClientMsg::ShowCode { project: project.to_string(), code })
    }

    #[test]
    fn the_code_of_a_spot_opens_beside_the_game_at_its_line() {
        let mut s = running();
        s.files = vec!["game.fun".into(), "trees.fun".into()];
        let open = LayoutOp::Open { view: View::Game, target: Target::Focused };
        let (s, _) = update(s, Event::Client(ClientMsg::Layout { op: open }));
        let (s, _) = update(s, code("game.fun", 24));
        let h = s.highlight.clone().unwrap();
        assert_eq!((h.lines, h.within.as_deref()), (Some([24, 24]), Some("tree")));
        assert_eq!(h.view, View::File { path: "game.fun".into() });
        assert!(layout(&s).agent.tabs.is_empty(), "the user opened it");
        // Asked again, it scrolls there again.
        let (again, _) = update(s.clone(), code("game.fun", 24));
        assert!(again.highlight.unwrap().seq > h.seq);
        // Another file joins the first; the game stays in sight.
        let (two, _) = update(s.clone(), code("trees.fun", 3));
        let file = |path: &str| View::File { path: path.into() };
        let shown = |s: &AppState| -> Vec<View> {
            layout(s).panes().iter().map(|p| p.tabs[p.active].clone()).collect()
        };
        assert_eq!(shown(&two), [View::Game, file("trees.fun")]);
        // From a tab behind the game too, whichever pane has the focus.
        let (game, _) = layout(&s).find(&View::Game).unwrap();
        let (other, _) = layout(&s).find(&file("game.fun")).unwrap();
        let op = |s, op| update(s, Event::Client(ClientMsg::Layout { op })).0;
        let behind = LayoutOp::Open { view: file("trees.fun"), target: Target::Pane { pane: game } };
        let behind = op(s.clone(), behind);
        for pane in [game, other] {
            let from = op(behind.clone(), LayoutOp::Focus { pane });
            let from = op(from, LayoutOp::Open { view: View::Game, target: Target::Focused });
            let from = op(from, LayoutOp::Focus { pane });
            assert_eq!(shown(&update(from, code("trees.fun", 3)).0), [View::Game, file("trees.fun")]);
        }
        for refused in [
            code("other.fun", 1),
            code("../game.fun", 1),
            code("game.fun", 0),
            code_in("examples/b", "game.fun", 1),
        ] {
            assert_eq!(update(s.clone(), refused).0, s);
        }
    }

    #[test]
    fn code_in_a_window_of_its_own_is_highlighted_there() {
        let (s, _) = update(running(), code("game.fun", 24));
        let (pane, _) = layout(&s).find(&View::File { path: "game.fun".into() }).unwrap();
        let (s, _) = update(s, Event::Client(ClientMsg::Layout { op: LayoutOp::PopOut { pane } }));
        let (s, _) = update(s, code("game.fun", 30));
        assert_eq!(s.highlight.unwrap().lines, Some([30, 30]));
    }

    #[test]
    fn a_clicked_step_opens_as_the_users_own_and_is_marked_current() {
        let (s, _) = update(
            running(),
            present(vec![
                step("a", game_fun(Some([2, 2]))),
                step("b", ViewTarget::Game),
            ]),
        );
        let (s, commands) = update(
            s,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 0,
            }),
        );
        // Beside, focused there (a click is the user's), not marked as the agent's.
        assert_eq!(
            crate::print_layout(layout(&s)),
            "right 50% (#1[game, *file:a.fun] | >#3[*file:game.fun])"
        );
        assert!(layout(&s).agent.tabs.is_empty());
        assert_eq!(walkthrough(&s).2, Some(0));
        assert_eq!(s.highlight.as_ref().unwrap().lines, Some([2, 2]));
        assert!(commands
            .iter()
            .any(|c| matches!(c, Command::SaveTask { .. })));
        // The game step focuses its tab where it is.
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 1,
            }),
        );
        assert_eq!(
            crate::print_layout(layout(&s)),
            "right 50% (>#1[*game, file:a.fun] | #3[*file:game.fun])"
        );
        // A step whose file is gone is refused, not applied.
        let mut gone = s.clone();
        gone.files.retain(|f| f != "game.fun");
        let (after, commands) = update(
            gone,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 0,
            }),
        );
        assert!(
            matches!(&commands[..], [Command::Reply(ServerMsg::Rejected { .. })]),
            "{commands:?}"
        );
        assert_eq!(walkthrough(&after).2, Some(1));
        // No such item or step.
        for (item, step) in [(0, 0), (1, 5)] {
            let (_, commands) = update(
                s.clone(),
                Event::Client(ClientMsg::WalkthroughStep {
                    task: 1,
                    item,
                    step,
                }),
            );
            assert!(
                matches!(&commands[..], [Command::Reply(ServerMsg::Rejected { .. })]),
                "{commands:?}"
            );
        }
    }

    #[test]
    fn the_highlight_goes_when_its_tab_is_covered_or_scrolled_away() {
        let (s, _) = update(running(), show(game_fun(Some([4, 5]))));
        let seq = s.highlight.as_ref().unwrap().seq;
        // A stale clear leaves a newer highlight.
        let (s, _) = update(s, Event::Client(ClientMsg::ClearHighlight { seq: seq + 1 }));
        assert!(s.highlight.is_some());
        let (cleared, _) = update(s.clone(), Event::Client(ClientMsg::ClearHighlight { seq }));
        assert_eq!(cleared.highlight, None);
        // The user opens something over it.
        let open = LayoutOp::Open {
            view: View::Changes { task: 1 },
            target: Target::Pane { pane: 3 },
        };
        let (covered, _) = update(s, Event::Client(ClientMsg::Layout { op: open }));
        assert_eq!(covered.highlight, None);
    }

    #[test]
    fn the_tool_server_gets_the_context_again_when_the_layout_changes() {
        let s = running();
        assert_eq!(s.contexts[&1].layout.panes.len(), 1);
        let (s, commands) = update(s, show(game_fun(None)));
        let contexts: Vec<&AppContext> = commands
            .iter()
            .filter_map(|c| match c {
                Command::AppContext {
                    task: 1,
                    run: 0,
                    context,
                } => Some(context),
                _ => None,
            })
            .collect();
        assert_eq!(contexts.len(), 1, "{commands:?}");
        let panes = &contexts[0].layout.panes;
        assert_eq!(panes.len(), 2);
        assert!(panes[0].focused && !panes[1].focused);
        assert_eq!(panes[1].shown, Some(file("game.fun")));
        assert_eq!(contexts[0].layout.agent_tabs, [file("game.fun")]);
        // Nothing changed, nothing sent.
        let (s, commands) = update(s, Event::Client(ClientMsg::GetState));
        assert!(!commands
            .iter()
            .any(|c| matches!(c, Command::AppContext { .. })));
        // Switching projects and placements are news too.
        let place = LayoutOp::Place {
            placement: Placement::Mini,
        };
        let (s, commands) = update(s, Event::Client(ClientMsg::Layout { op: place }));
        assert!(commands.iter().any(|c| matches!(c, Command::AppContext { context, .. } if context.layout.game == Placement::Mini)));
        let (s, commands) = update(
            s,
            Event::Client(ClientMsg::SetActiveProject {
                path: "examples/b".into(),
            }),
        );
        assert!(commands.iter().any(|c| matches!(c, Command::AppContext { context, .. } if context.active_project.as_deref() == Some("examples/b"))));
        // A run that ends is forgotten.
        let (s, _) = ended(s);
        assert!(s.contexts.is_empty());
    }

    #[test]
    fn walkthroughs_persist_with_the_transcript() {
        let (s, _) = update(
            running(),
            present(vec![WalkthroughStep {
                title: "The rule".into(),
                note: Some("It counts by two.".into()),
                view: ViewTarget::Changes {
                    path: Some("game.fun".into()),
                },
            }]),
        );
        let task = s.tasks[0].clone();
        let back = crate::tasks::from_stored(&crate::tasks::to_stored(&task)).unwrap();
        assert_eq!(back.transcript, task.transcript);
        // Unknown ops, kinds and request fields are refused.
        for bad in [
            r#"{"op": "show", "view": {"kind": "game"}, "beside": true}"#,
            r#"{"op": "show", "view": {"kind": "task", "task": 1}}"#,
            r#"{"op": "close", "view": {"kind": "game"}}"#,
        ] {
            assert!(serde_json::from_str::<ViewRequest>(bad).is_err(), "{bad}");
        }
        let ok = r#"{"op": "present", "steps": [{"title": "t", "view": {"kind": "file", "path": "a.fun", "lines": [1, 2]}}]}"#;
        assert!(serde_json::from_str::<ViewRequest>(ok).is_ok());
    }

    #[test]
    fn the_file_the_user_is_reading_is_neither_scrolled_nor_highlighted() {
        let (s, commands) = update(
            running(),
            show(ViewTarget::File {
                path: "a.fun".into(),
                lines: Some([3, 4]),
            }),
        );
        assert!(
            reply(&commands)
                .message
                .contains("the tab the user is reading"),
            "{commands:?}"
        );
        assert_eq!(s.highlight, None);
        assert_eq!(layout(&s), &user_layout());
    }

    #[test]
    fn a_stacked_canvas_gets_a_background_tab_and_a_mini_game_stays_put() {
        let (s, _) = update(
            running(),
            Event::Client(ClientMsg::CanvasStacked { stacked: true }),
        );
        let (s, commands) = update(s, show(game_fun(Some([1, 1]))));
        assert!(
            reply(&commands).message.contains("too narrow to split"),
            "{commands:?}"
        );
        assert_eq!(
            crate::print_layout(layout(&s)),
            ">#1[game, *file:a.fun, file:game.fun]"
        );
        let place = LayoutOp::Place {
            placement: Placement::Mini,
        };
        let (s, _) = update(s, Event::Client(ClientMsg::Layout { op: place }));
        let before = layout(&s).clone();
        let (s, commands) = update(s, show(ViewTarget::Game));
        assert!(reply(&commands)
            .message
            .contains("already in sight in its mini view"));
        assert_eq!(layout(&s), &before);
    }

    fn live(mut s: AppState) -> AppState {
        s.session = Some(Session {
            id: 1,
            pid: None,
            status: SessionStatus::Running {
                debug_url: "http://127.0.0.1:9".into(),
                surface: None,
                pointer: crate::session::Pointer::Visible,
                timeline: Default::default(),
            },
            mirror: None,
        });
        s
    }

    fn op(op: LayoutOp) -> Event {
        Event::Client(ClientMsg::Layout { op })
    }

    #[test]
    fn restore_with_a_live_game_keeps_the_users_tab_and_close_leaves_the_game() {
        // The user's a.fun shows, the game behind it; the session runs.
        let s = live(running());
        let (s, _) = update(s, show(game_fun(None)));
        let (s, _) = update(s, op(LayoutOp::Restore));
        assert_eq!(crate::print_layout(layout(&s)), ">#1[game, *file:a.fun]");
        // The agent's Game tab, once the game runs, stays on "Close agent tabs".
        let (s, _) = update(running(), op(LayoutOp::Close { view: View::Game }));
        let (s, _) = update(s, show(ViewTarget::Game));
        let (s, _) = update(s, show(game_fun(None)));
        assert!(
            layout(&s).agent.tabs.contains(&View::Game),
            "{:?}",
            layout(&s)
        );
        let (s, commands) = update(live(s), op(LayoutOp::CloseAgentTabs));
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, Command::Reply(ServerMsg::Rejected { .. }))),
            "{commands:?}"
        );
        assert!(layout(&s).find(&View::Game).is_some());
        assert!(layout(&s).find(&file("game.fun")).is_none());
        assert!(layout(&s).agent.tabs.is_empty());
    }

    #[test]
    fn a_later_runs_first_change_takes_a_new_snapshot() {
        let (s, _) = update(running(), show(game_fun(None)));
        let (s, _) = ended(s);
        // The user works on: closes the agent's tab, opens their own.
        let (s, _) = update(
            s,
            op(LayoutOp::Open {
                view: View::Changes { task: 1 },
                target: Target::Side,
            }),
        );
        let users = crate::print_layout(layout(&s));
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::SendMessage {
                task: 1,
                message: "more".into(),
                points: Vec::new(),
            }),
        );
        let run = s.tasks[0].run.as_ref().unwrap().id;
        let request = ViewRequest::Show {
            view: ViewTarget::Game,
        };
        let (s, _) = update(
            s,
            Event::AgentView {
                task: 1,
                run,
                review: false,
                request,
            },
        );
        let (s, _) = update(s, op(LayoutOp::Restore));
        assert_eq!(
            crate::print_layout(layout(&s)),
            users,
            "back to before this run, not the first"
        );
    }

    #[test]
    fn highlights_are_never_numbered_twice_and_a_step_click_sends_its_highlight() {
        let (s, _) = update(running(), show(game_fun(Some([1, 1]))));
        let first = s.highlight.as_ref().unwrap().seq;
        let (s, _) = update(s, Event::Client(ClientMsg::ClearHighlight { seq: first }));
        let (s, _) = update(s, show(game_fun(Some([1, 1]))));
        assert!(s.highlight.as_ref().unwrap().seq > first);
        // Two steps in one shown file: the second click moves only the highlight.
        let steps = vec![
            step("a", game_fun(Some([1, 1]))),
            step("b", game_fun(Some([2, 2]))),
        ];
        let (s, _) = update(s, present(steps));
        let (s, _) = update(
            s,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 0,
            }),
        );
        let (s, commands) = update(
            s,
            Event::Client(ClientMsg::WalkthroughStep {
                task: 1,
                item: 1,
                step: 1,
            }),
        );
        assert_eq!(s.highlight.as_ref().unwrap().lines, Some([2, 2]));
        assert!(commands.iter().any(|c| matches!(c, Command::Broadcast(ServerMsg::State { state }) if state.highlight.as_ref().unwrap().lines == Some([2, 2]))), "{commands:?}");
    }

    #[test]
    fn a_step_left_behind_the_users_tab_is_not_marked_shown() {
        let (s, _) = update(
            running(),
            Event::Client(ClientMsg::CanvasStacked { stacked: true }),
        );
        let (s, _) = update(s, present(vec![step("a", game_fun(None))]));
        let (s, _) = ended(s);
        assert_eq!(walkthrough(&s).2, None);
    }
}
