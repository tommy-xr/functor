//! The headset panel's content (D28), derived from the state for each
//! connected headset and sent when it changes; and the panel's actions,
//! which become the client messages the desktop UI sends for the same
//! choices.

use crate::activity::{classify, question, Activity, CallKind, Stance};
use crate::decision::{count, Depth, Kind};
use crate::devices::{DeviceState, LinkCommand};
use crate::layout::Placement;
use crate::protocol::ClientMsg;
use crate::queue::Wait;
use crate::route::{Destination, Move};
use crate::state::{AppState, Command};
use crate::tasks::{Item, Task, TaskStatus};

/// Most tasks a panel lists; notes on its decision page.
pub const TASKS: usize = 6;
pub const NOTES: usize = 3;
/// The conversation's latest items a panel carries, and bytes of each
/// one's text (longer is cut, and marked): the link's limits.
pub const SAID: usize = 12;
pub const SAID_BYTES: usize = 4000;
/// Least time between two panels sent to one headset (streaming agent text
/// changes it many times a second); a newer one waits for the next update
/// past it (the link's tick comes every second), and the latest wins.
pub const RESEND_MS: u64 = 500;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Panel {
    /// The open project; `None` with no folder open.
    pub project: Option<String>,
    /// Its game is placed on this headset.
    pub placed: bool,
    /// The task in front of the user: the running one, else the latest
    /// waiting on the user, else the latest.
    pub now: Option<u64>,
    /// `now` first, then those waiting on the user, then the latest.
    pub tasks: Vec<PanelTask>,
    /// While tasks are queued, why they wait: "Waiting for your decision
    /// on “…”".
    pub waiting: Option<String>,
    /// This headset's latest utterance's route, while it can be moved.
    pub route: Option<PanelRoute>,
    /// The current task's conversation (D41): the desktop chat's current
    /// task, else `now`.
    pub conversation: Option<Conversation>,
    /// Where this headset's request in flight is (D43).
    pub progress: Option<Progress>,
}

/// One request's step (D43), as one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    /// The words heard, where it went, what the agent is doing, or the
    /// outcome; may be empty.
    pub detail: String,
    /// The step failed: `detail` says why.
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Received,
    Transcribed,
    Processing,
    Agent,
    Outcome,
}

/// A task's recent conversation as text: no file contents, diffs or tool
/// inputs, only the step labels the chat shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub task: u64,
    pub title: String,
    pub stance: Stance,
    /// Its running call's label, or empty.
    pub activity: String,
    /// The agent asked a question it waits on.
    pub question: bool,
    /// The index of `items[0]` among all the task's items: older ones stay
    /// on the desktop, and a headset can hold its place as the window moves.
    pub first: u32,
    /// Oldest first, at most [`SAID`].
    pub items: Vec<Said>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub role: Role,
    /// Said aloud in a headset.
    pub spoken: bool,
    /// Cut to [`SAID_BYTES`].
    pub cut: bool,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    You,
    Agent,
    /// The app: the router's line, steps, the result.
    App,
}

/// Where the router put an utterance (D29), and where it can go instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRoute {
    pub id: u64,
    pub line: String,
    pub moves: Vec<Move>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelTask {
    pub id: u64,
    pub title: String,
    pub stance: Stance,
    /// In the project's queue (D30).
    pub queued: bool,
    /// Its running call's label, its error, or empty.
    pub activity: String,
    pub decision: Option<PanelDecision>,
}

/// A waiting change's first page (D35), as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelDecision {
    /// `Change::tree`, which a revert must name.
    pub tree: String,
    pub size: String,
    pub glance: bool,
    pub reason: String,
    pub summary: String,
    pub notes: Vec<String>,
}

/// What the headset's user chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelAction {
    Select {
        task: u64,
    },
    Keep {
        task: u64,
    },
    Revert {
        task: u64,
        tree: String,
    },
    Stop {
        task: u64,
    },
    /// Move route `id` to `to`.
    Move {
        id: u64,
        to: Destination,
    },
}

/// The panel for headset `device`: the open project's tasks.
pub fn panel(state: &AppState, device: &str) -> Panel {
    let Some(project) = state.active.clone() else {
        return Panel::default();
    };
    let placed = state.layouts.get(&project).is_some_and(|l| {
        l.game.placement == Placement::Headset && l.game.headset.as_deref() == Some(device)
    });
    let stance = |t: &Task| state.activity.get(&t.id).map_or(Stance::Done, |a| a.stance);
    let latest = |t: &&Task| (t.updated_at.or(t.created_at), t.id);
    let mut tasks: Vec<&Task> = state
        .tasks
        .iter()
        .filter(|t| t.project == project)
        .collect();
    tasks.sort_by_key(|t| std::cmp::Reverse(latest(t)));
    let now = tasks
        .iter()
        .find(|t| t.run.is_some())
        .or_else(|| tasks.iter().find(|t| stance(t) == Stance::Waiting))
        .or(tasks.first())
        .map(|t| t.id);
    // Stable: within each group, the latest first.
    tasks.sort_by_key(|t| (Some(t.id) != now, stance(t) != Stance::Waiting));
    let tasks = tasks
        .into_iter()
        .take(TASKS)
        .map(|t| {
            let activity = state.activity.get(&t.id);
            PanelTask {
                id: t.id,
                title: t.title.clone(),
                stance: stance(t),
                queued: t.status == TaskStatus::Queued,
                activity: activity_line(activity),
                decision: decision(state, t),
            }
        })
        .collect();
    let title = |id: u64| {
        let t = state.tasks.iter().find(|t| t.id == id);
        t.map_or(format!("task {id}"), |t| t.title.clone())
    };
    let waiting = state
        .queues
        .get(&project)
        .filter(|q| !q.tasks.is_empty())
        .and_then(|q| q.wait.as_ref())
        .map(|w| match w {
            Wait::Decision { task } => format!(
                "Waiting for your decision on \u{201c}{}\u{201d}",
                title(*task)
            ),
            Wait::Running { task } => format!("Starts after \u{201c}{}\u{201d}", title(*task)),
            Wait::Reverting { task } => {
                format!("Waiting for \u{201c}{}\u{201d} to revert", title(*task))
            }
            Wait::Measuring { task } => format!(
                "Waiting for \u{201c}{}\u{201d}'s change to be measured",
                title(*task)
            ),
        });
    // The newest open decision on this headset's speech.
    let route = state
        .routed
        .iter()
        .rev()
        .filter(|o| o.device == device)
        .find_map(|o| state.routes.iter().find(|r| r.id == o.id))
        .map(|r| PanelRoute {
            id: r.id,
            line: r.line.clone(),
            moves: r.moves.clone(),
        });
    // The task this headset last opened, else the one in front.
    let opened = state.panel_tasks.get(device).copied();
    let conversation = opened
        .filter(|id| {
            state
                .tasks
                .iter()
                .any(|t| t.id == *id && t.project == project)
        })
        .or(now)
        .and_then(|id| {
            state
                .tasks
                .iter()
                .find(|t| t.id == id && t.project == project)
        })
        .map(|t| conversation(state, t));
    Panel {
        project: Some(project),
        placed,
        now,
        tasks,
        waiting,
        route,
        conversation,
        progress: progress(state, device),
    }
}

/// This headset's latest spoken request still followed by the app: queued
/// (processing, where it went), then the agent's step: its running call,
/// else its words while they are the latest, else thinking.
// Until the app keeps one progress record per request (D43), the voice jobs
// are what the core knows; the steps before (received, transcribed) and the
// outcome are the voice status's.
fn progress(state: &AppState, device: &str) -> Option<Progress> {
    let job = state.voice.iter().rev().find(|j| j.device == device)?;
    let task = state.tasks.iter().find(|t| t.id == job.task)?;
    let routed = |t: &Task| {
        let spoken = t.transcript.iter().rev().find_map(|i| match i {
            Item::User {
                spoken: Some(s), ..
            } => Some(s),
            _ => None,
        });
        spoken.and_then(|s| s.route.clone()).unwrap_or_default()
    };
    Some(match job.run {
        None => Progress {
            step: Step::Processing,
            detail: routed(task),
            failed: false,
        },
        Some(run) => {
            // Its running call (or the game it holds paused), else its words.
            let call = state.activity.get(&task.id).and_then(|a| match a.game_paused {
                true => Some(GAME_PAUSED.to_string()),
                false => a.calls.first().map(|c| c.label.clone()),
            });
            let says = || says(&task.transcript, run).map(|s| format!("says: {s}"));
            Progress {
                step: Step::Agent,
                detail: call.or_else(says).unwrap_or_else(|| "thinking".to_string()),
                failed: false,
            }
        }
    })
}

/// Run `run`'s latest item when it is the agent's words, written whole:
/// their headline ("I can only change this game").
fn says(items: &[Item], run: u64) -> Option<String> {
    let last = (items.iter().skip(run as usize + 1))
        .take_while(|i| !matches!(i, Item::User { .. }))
        .filter(|i| !matches!(i, Item::Usage { .. } | Item::Walkthrough { .. } | Item::DraftPr { .. }))
        .last()?;
    match last {
        Item::Agent { text, partial: false } => crate::reply::headline(&without_code(text)),
        _ => None,
    }
}

/// `task`'s latest [`SAID`] items. Each run of tool calls is one step line
/// ("3 steps, last: reading game.fun"); a question the agent asks is its
/// own line.
fn conversation(state: &AppState, task: &Task) -> Conversation {
    let activity = state.activity.get(&task.id);
    let mut items: Vec<Said> = Vec::new();
    let mut steps = 0;
    let push = |items: &mut Vec<Said>, role, spoken, text: &str| {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let (text, cut) = match text.len() > SAID_BYTES {
            true => {
                let mut end = SAID_BYTES;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                (&text[..end], true)
            }
            false => (text, false),
        };
        items.push(Said {
            role,
            spoken,
            cut,
            text: text.to_string(),
        });
    };
    for item in &task.transcript {
        let call = match item {
            Item::Tool { name, input, .. } => Some(classify(name, input)),
            _ => None,
        };
        let ask = call.as_ref().is_some_and(|c| c.kind == CallKind::Ask);
        if call.is_none() || ask {
            steps = 0;
        }
        match item {
            Item::User { text, spoken, .. } => {
                push(&mut items, Role::You, spoken.is_some(), text);
                if let Some(line) = spoken.as_ref().and_then(|s| s.route.as_deref()) {
                    push(&mut items, Role::App, false, line);
                }
            }
            Item::Agent { text, .. } => push(&mut items, Role::Agent, false, &without_code(text)),
            Item::Tool { input, .. } if ask => {
                push(
                    &mut items,
                    Role::Agent,
                    false,
                    &without_code(question(input)),
                );
            }
            Item::Tool { .. } => {
                let label = call.map(|c| c.label).unwrap_or_default();
                steps += 1;
                if steps > 1 {
                    items.pop();
                }
                let text = match steps {
                    1 => label,
                    n => format!("{n} steps, last: {label}"),
                };
                push(&mut items, Role::App, false, &text);
            }
            // As the chat says it: a success's summary is the agent's last
            // message, already above; a failure, its first line.
            Item::Finished { ok: true, .. } => push(&mut items, Role::App, false, "Done"),
            Item::Finished { ok: false, summary } => {
                let first = summary.as_deref().and_then(|s| s.lines().next());
                let text = match first.map(str::trim) {
                    Some(s) if !s.is_empty() => format!("Failed: {}", crate::print::cut(s, 120)),
                    _ => "Failed".to_string(),
                };
                push(&mut items, Role::App, false, &text);
            }
            Item::Stopped => push(&mut items, Role::App, false, "Stopped"),
            Item::Kept => push(&mut items, Role::App, false, "Kept the change"),
            Item::Reverted => push(&mut items, Role::App, false, "Reverted the change"),
            Item::DraftPr { url, .. } => {
                push(&mut items, Role::App, false, &format!("Draft PR for Functor: {url}"))
            }
            Item::Usage { .. } | Item::Walkthrough { .. } => {}
        }
    }
    let first = items.len().saturating_sub(SAID);
    items.drain(..first);
    Conversation {
        task: task.id,
        title: task.title.clone(),
        stance: activity.map_or(Stance::Done, |a| a.stance),
        activity: activity_line(activity),
        question: activity.is_some_and(|a| a.calls.iter().any(|c| c.kind == CallKind::Ask)),
        first: first as u32,
        items,
    }
}

fn decision(state: &AppState, task: &Task) -> Option<PanelDecision> {
    let d = state.decisions.get(&task.id)?;
    let report = task.report.as_ref();
    let files = count(d.size.files, "file", "files");
    let mut size = vec![format!("+{} -{}", d.size.added, d.size.removed), files];
    size.extend(d.size.kinds.iter().map(|k| {
        match k {
            Kind::GameLogic => "game logic",
            Kind::Assets => "assets",
            Kind::Config => "config",
            Kind::Other => "other files",
        }
        .to_string()
    }));
    Some(PanelDecision {
        tree: task.change.as_ref()?.tree.clone(),
        size: size.join(", "),
        glance: d.depth == Depth::Glance,
        reason: d.reason.clone(),
        summary: report.and_then(|r| r.summary.clone()).unwrap_or_default(),
        notes: report
            .and_then(|r| r.notes.as_ref())
            .map(|n| n.iter().take(NOTES).cloned().collect())
            .unwrap_or_default(),
    })
}

/// `text` without code: a fenced block becomes one "[code on the desktop]"
/// line, and diff headers go. Paths the agent writes in prose stay, as the
/// chat shows them.
fn without_code(text: &str) -> String {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            if !fenced {
                out.push("[code on the desktop]");
            }
            fenced = !fenced;
        } else if !fenced && !line.starts_with("diff --git") && !line.starts_with("@@ ") {
            out.push(line);
        }
    }
    out.join("\n")
}

/// What an agent holding the game paused is doing (D48).
const GAME_PAUSED: &str = "checking the change, game paused";

/// What a task is doing: checking the change with the game paused, else its
/// running call's label, else its error, else nothing.
fn activity_line(a: Option<&Activity>) -> String {
    if a.is_some_and(|a| a.game_paused) {
        return GAME_PAUSED.to_string();
    }
    a.and_then(|a| a.calls.first().map(|c| &c.label).or(a.error.as_ref()))
        .cloned()
        .unwrap_or_default()
}

/// For each connected headset whose link is new (a relink may come before
/// the old one drops), or whose panel changed and was last sent at least
/// [`RESEND_MS`] ago, a `LinkCommand::Panel`; forgets the rest.
pub(crate) fn refresh_panels(state: &mut AppState, commands: &mut Vec<Command>) {
    let connected: Vec<(String, u64)> = state
        .devices
        .list
        .iter()
        .filter(|d| matches!(d.state, DeviceState::Connected { .. }))
        .filter_map(|d| Some((d.id.clone(), d.conn?)))
        .collect();
    state
        .panels
        .retain(|id, _| connected.iter().any(|(c, _)| c == id));
    for (device, conn) in connected {
        let sent = state.panels.get(&device);
        let relinked = sent.is_none_or(|(c, ..)| *c != conn);
        // Built only when it could be sent.
        if !relinked && sent.is_some_and(|(_, _, at)| state.clock < at + RESEND_MS) {
            continue;
        }
        let panel = panel(state, &device);
        let changed = sent.is_none_or(|(_, p, _)| *p != panel);
        if relinked || changed {
            let at = state.clock;
            state
                .panels
                .insert(device.clone(), (conn, panel.clone(), at));
            commands.push(Command::Link(LinkCommand::Panel {
                conn,
                panel: Box::new(panel),
            }));
        }
    }
}

/// The client message for `action` from connection `conn`; refused (with
/// why, to answer) unless `conn` is a connected headset's link and the
/// task is in its panel's project. An unlinked connection gets no answer.
pub(crate) fn client_msg(
    state: &AppState,
    conn: u64,
    action: PanelAction,
) -> Result<ClientMsg, Option<String>> {
    let Some(device) = state
        .devices
        .list
        .iter()
        .find(|d| d.conn == Some(conn) && matches!(d.state, DeviceState::Connected { .. }))
    else {
        return Err(None);
    };
    let (task, msg) = match action {
        // A route is the headset's own utterance's, as its panel shows it.
        PanelAction::Move { id, to } => {
            let own = state
                .routed
                .iter()
                .any(|o| o.id == id && o.device == device.id);
            if !own || !state.routes.iter().any(|r| r.id == id) {
                return Err(Some("that message can no longer be moved".to_string()));
            }
            return Ok(ClientMsg::MoveUtterance { id, to });
        }
        PanelAction::Select { task } => (
            task,
            ClientMsg::SelectTask {
                task: Some(task),
                if_unset: false,
            },
        ),
        PanelAction::Keep { task } => (task, ClientMsg::KeepChange { task }),
        PanelAction::Revert { task, tree } => (task, ClientMsg::RevertChange { task, tree }),
        PanelAction::Stop { task } => (task, ClientMsg::StopTask { task }),
    };
    if !state
        .tasks
        .iter()
        .any(|t| t.id == task && Some(&t.project) == state.active.as_ref())
    {
        return Err(Some(format!("there is no task {task} here")));
    }
    Ok(msg)
}
