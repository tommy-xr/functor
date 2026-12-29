//! The agent's character in the running game (the runtime's `POST
//! /visitor`): it stands where the user pointed for its task, looking as its
//! activity does, until the change is kept or reverted. Each subagent at work
//! has a small one beside it.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::activity::Stance;
use crate::devices::DeviceState;
use crate::session::{Display, Session, SessionStatus};
use crate::state::{headset_game, placement, AppState, Command};
use crate::tasks::{Item, PointedAt, Task, TaskStatus};
use crate::transport::SessionCall;

/// Lines of an edit the character is told, and characters of each; it shows no
/// more.
const LINES: usize = 64;
const LINE: usize = 200;
/// The subagents that show; the game has no place for more.
const HELPERS: usize = 3;

/// Where it stands, and its mood as `POST /visitor` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Visit {
    pub position: [f32; 3],
    pub normal: Option<[f32; 3]>,
    pub mood: &'static str,
    /// While it works: the task's latest edit, as a diff's changed lines.
    pub diff: String,
    /// The moods of its subagents at work.
    pub helpers: Vec<&'static str>,
}

/// From a `PointedAt`, whose equality is total.
impl Eq for Visit {}

/// A session's visitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visitor {
    session: u64,
    /// What the game was last told.
    told: Option<Visit>,
    /// The headset linked again: its game may be a new load that never heard.
    unsure: bool,
    /// The tasks that ran while it did: an older one's spot may be gone.
    ran: BTreeSet<u64>,
}

/// Tells the running game's visitor where to be, once per change.
pub(crate) fn refresh(state: &mut AppState, commands: &mut Vec<Command>) {
    let Some(Session {
        id,
        status: SessionStatus::Running { debug_url, .. },
        ..
    }) = &state.session
    else {
        return;
    };
    if state.visitor.session != *id {
        state.visitor = Visitor::default();
    }
    state.visitor.ran.extend(state.tasks.iter().filter(|t| t.run.is_some()).map(|t| t.id));
    if state.visitor.ran.is_empty() {
        return;
    }
    state.visitor.session = *id;
    // A headset just linked, or whose app restarted: the game is told again once
    // it is known to be on it.
    let headset = headset_game(state).and_then(|id| state.devices.list.iter().find(|d| d.id == id));
    if headset.is_some_and(|d| matches!(d.state, DeviceState::Connected { project: None, .. })) {
        state.visitor.unsure = true;
        return;
    }
    let visit = visit(state);
    let unsure = std::mem::take(&mut state.visitor.unsure) && state.visitor.told.is_some();
    if visit != state.visitor.told || unsure {
        commands.push(Command::Call {
            id: *id,
            debug_url: debug_url.clone(),
            call: SessionCall::Visitor(visit.clone()),
        });
        state.visitor.told = visit;
    }
}

fn visit(state: &AppState) -> Option<Visit> {
    let project = state.active.as_deref()?;
    if Display::new(placement(state, project).session_mode(), state.no_gpu) == Some(Display::Headless) {
        return None;
    }
    // The task being worked on, else the last active still open.
    let (task, activity, spot) = state
        .tasks
        .iter()
        .filter(|t| t.project == project && state.visitor.ran.contains(&t.id))
        .filter_map(|t| {
            let activity = state.activity.get(&t.id)?;
            (activity.stance != Stance::Done).then_some(())?;
            Some((t, activity, spot(t)?))
        })
        .max_by_key(|(t, ..)| (t.run.is_some(), t.updated_at, t.id))?;
    let stance = activity.stance;
    let edit = match stance {
        Stance::Thinking | Stance::Working => latest_edit(task),
        _ => None,
    };
    Some(Visit {
        position: spot.position,
        normal: spot.normal,
        mood: match stance {
            // An edit takes no time: it is shown until the next one.
            Stance::Thinking if edit.is_none() => "curious",
            Stance::Thinking | Stance::Working => "focused",
            Stance::Waiting if task.status == TaskStatus::ReadyForReview => "pleased",
            Stance::Waiting => "waiting",
            Stance::Failed => "stuck",
            Stance::Done => return None,
        },
        diff: edit.unwrap_or_default(),
        // Thinking between calls, or in one.
        helpers: (activity.subagents.iter().take(HELPERS))
            .map(|s| if s.calls.is_empty() { "curious" } else { "focused" })
            .collect(),
    })
}

/// What the task last edited since the user's last message.
fn latest_edit(task: &Task) -> Option<String> {
    let mut turn = task.transcript.iter().rev().take_while(|i| !matches!(i, Item::User { .. }));
    turn.find_map(|item| match item {
        Item::Tool { name, input, is_error, .. } if *is_error != Some(true) => edit(name, input),
        _ => None,
    })
}

/// The first [`LINES`] a call edited, each starting with `-` or `+`; `None`
/// when it edited none, or does not say (Codex reports no edits).
fn edit(name: &str, input: &Value) -> Option<String> {
    let one = |v: &Value| replaced(v["old_string"].as_str().unwrap_or(""), v["new_string"].as_str().unwrap_or(""));
    let lines = match name {
        "Edit" => one(input),
        "MultiEdit" => input["edits"].as_array()?.iter().flat_map(one).take(LINES).collect(),
        "Write" => replaced("", input["content"].as_str()?),
        _ => return None,
    };
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The first [`LINES`] that `old` and `new` differ in, without what they share
/// at either end.
fn replaced(old: &str, new: &str) -> Vec<String> {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same..], &new[same..]);
    let after = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count();
    let removed = old[..old.len() - after].iter().map(|l| ('-', l));
    let added = new[..new.len() - after].iter().map(|l| ('+', l));
    let changed = removed.chain(added).filter(|(_, l)| !l.trim().is_empty()).take(LINES);
    changed.map(|(mark, l)| std::iter::once(mark).chain(l.chars().take(LINE)).collect()).collect()
}

/// Where the user last pointed for its open change; `None` when that is not a
/// place in the 3D scene.
fn spot(task: &Task) -> Option<&PointedAt> {
    let mut open = task.transcript.iter().rev().take_while(|i| !matches!(i, Item::Kept | Item::Reverted));
    let points = open.find_map(|item| match item {
        Item::User { points, .. } if !points.is_empty() => Some(points),
        _ => None,
    })?;
    points.iter().find(|p| p.layer.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Placement;
    use crate::state::tests::{with_headsets, with_session};
    use crate::tasks::Run;
    use crate::transport::Timeline;

    fn state(session: u64) -> AppState {
        let status = SessionStatus::Running {
            debug_url: "http://127.0.0.1:1".into(),
            surface: None,
            pointer: Default::default(),
            timeline: Box::<Timeline>::default(),
        };
        AppState {
            no_gpu: false,
            tasks: vec![],
            ..with_session(session, None, status)
        }
    }

    fn at(x: f32, layer: Option<u32>) -> PointedAt {
        PointedAt {
            position: [x, 0.0, 0.0],
            normal: Some([0.0, 1.0, 0.0]),
            frame: 1,
            layer,
            code: None,
        }
    }

    fn says(points: Vec<PointedAt>) -> Item {
        Item::User {
            text: "this".into(),
            spoken: None,
            points,
        }
    }

    /// A task of the active project, `running` or as `status` left it.
    fn add(state: &mut AppState, id: u64, running: bool, status: TaskStatus, transcript: Vec<Item>) {
        let task: Task = serde_json::from_value(serde_json::json!({
            "id": id, "project": state.active, "title": "t", "status": {"kind": "in_progress"},
            "harness": "claude", "model": null, "session_id": null, "run": null, "transcript": [],
        }))
        .unwrap();
        let run = running.then(Run::default);
        state.tasks.push(Task { run, status, transcript, ..task });
        state.activity = crate::activity::activities(&state.tasks, &Default::default(), None);
    }

    /// What a step tells the game, as (x, mood).
    fn told(state: &mut AppState) -> Vec<Option<(f32, &'static str)>> {
        let mut commands = vec![];
        refresh(state, &mut commands);
        commands
            .into_iter()
            .map(|c| match c {
                Command::Call { call: SessionCall::Visitor(v), .. } => v.map(|v| (v.position[0], v.mood)),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn it_stands_where_its_task_was_pointed_at_until_the_change_is_settled() {
        let mut s = state(1);
        assert_eq!(told(&mut s), [], "nobody to call");
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)]), says(vec![])]);
        assert_eq!(told(&mut s), [Some((1.0, "curious"))], "a follow-up without a spot stays there");
        assert_eq!(told(&mut s), [], "told once");
        for (status, mood) in [
            (TaskStatus::WaitingOnYou, Some((1.0, "waiting"))),
            (TaskStatus::ReadyForReview, Some((1.0, "pleased"))),
            (TaskStatus::Failed { summary: None }, Some((1.0, "stuck"))),
            (TaskStatus::Kept, None),
            (TaskStatus::ReadyForReview, Some((1.0, "pleased"))),
            (TaskStatus::Reverted, None),
        ] {
            let transcript = s.tasks.pop().unwrap().transcript;
            add(&mut s, 1, false, status, transcript);
            assert_eq!(told(&mut s), [mood]);
        }
    }

    #[test]
    fn it_is_told_the_latest_edit_while_it_works() {
        let tool = |name: &str, input: Value| Item::Tool {
            name: name.into(),
            input,
            result: None,
            id: None,
            parent_id: None,
            is_error: None,
        };
        let mut s = state(1);
        let first = tool("Edit", serde_json::json!({"old_string": "a\nb\nd", "new_string": "a\nc\nd"}));
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)]), first]);
        told(&mut s);
        let said = visit(&s).unwrap();
        assert_eq!((said.mood, said.diff.as_str()), ("focused", "-b\n+c"));
        // Its result comes at once.
        if let Item::Tool { result, .. } = &mut s.tasks[0].transcript[1] {
            *result = Some("done".into());
        }
        s.activity = crate::activity::activities(&s.tasks, &Default::default(), None);
        assert_eq!(s.activity[&1].stance, Stance::Thinking);
        assert_eq!(visit(&s), Some(said));
        let mut failed = tool("Write", serde_json::json!({"content": "x"}));
        if let Item::Tool { is_error, .. } = &mut failed {
            *is_error = Some(true);
        }
        s.tasks[0].transcript.push(failed);
        assert_eq!(latest_edit(&s.tasks[0]).as_deref(), Some("-b\n+c"), "a failed one changed nothing");
        s.tasks[0].transcript.push(says(vec![]));
        assert_eq!(latest_edit(&s.tasks[0]), None, "not the last turn's");
    }

    #[test]
    fn each_subagent_at_work_has_one_beside_it() {
        let call = |name: &str, id: &str, parent: Option<&str>, result: Option<&str>| Item::Tool {
            name: name.into(),
            input: serde_json::json!({"description": "look"}),
            result: result.map(Into::into),
            id: Some(id.into()),
            parent_id: parent.map(Into::into),
            is_error: None,
        };
        let mut s = state(1);
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)])]);
        told(&mut s);
        // What the game is told as the calls change; nothing when no helper does.
        let mut helpers = |calls: Vec<Item>| {
            s.tasks[0].transcript.truncate(1);
            s.tasks[0].transcript.extend(calls);
            s.activity = crate::activity::activities(&s.tasks, &Default::default(), None);
            let mut commands = vec![];
            refresh(&mut s, &mut commands);
            commands.pop().map(|c| match c {
                Command::Call { call: SessionCall::Visitor(Some(v)), .. } => v.helpers,
                other => panic!("{other:?}"),
            })
        };
        let one = call("Agent", "a", None, None);
        assert_eq!(helpers(vec![one.clone()]).unwrap(), ["curious"]);
        assert_eq!(helpers(vec![one.clone()]), None);
        let two = call("Agent", "b", None, None);
        let reads = call("Read", "c", Some("a"), None);
        assert_eq!(helpers(vec![one.clone(), reads.clone()]).unwrap(), ["focused"]);
        assert_eq!(helpers(vec![one.clone()]).unwrap(), ["curious"]);
        assert_eq!(helpers(vec![one.clone(), two, reads]).unwrap(), ["focused", "curious"]);
        assert_eq!(helpers(vec![one.clone(); 5]).unwrap().len(), HELPERS);
        assert_eq!(helpers(vec![call("Agent", "a", None, Some("found it"))]).unwrap(), [""; 0], "it is done");
        // Stopped with one still out.
        helpers(vec![one]).unwrap();
        s.tasks[0].run = None;
        s.activity = crate::activity::activities(&s.tasks, &Default::default(), None);
        assert_eq!(visit(&s).unwrap().helpers, [""; 0]);
    }

    #[test]
    fn each_edit_tool_reads_as_changed_lines() {
        let j = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        for (name, input, lines) in [
            ("MultiEdit", j(r#"{"edits":[{"old_string":"x","new_string":"y"},{"old_string":"","new_string":"z"}]}"#), Some("-x\n+y\n+z")),
            ("Write", j(r#"{"content":"one\n\ntwo\n"}"#), Some("+one\n+two")),
            ("shell", j(r#"{"command":"ls -la"}"#), None),
            ("Edit", j(r#"{"old_string":"x","new_string":"x"}"#), None),
            ("Read", j(r#"{"file_path":"a"}"#), None),
        ] {
            assert_eq!(edit(name, &input).as_deref(), lines, "{name} {input}");
        }
        assert_eq!(edit("Write", &serde_json::json!({"content": "a\n".repeat(500)})).unwrap().lines().count(), LINES);
        let long = edit("Write", &serde_json::json!({"content": "字".repeat(500)})).unwrap();
        assert_eq!(long.chars().count(), 1 + LINE);
    }

    #[test]
    fn a_running_task_comes_first_and_each_session_is_told() {
        let mut s = state(1);
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)])]);
        add(&mut s, 2, true, TaskStatus::InProgress, vec![says(vec![at(2.0, None)])]);
        assert_eq!(told(&mut s), [Some((2.0, "curious"))]);
        let transcript = s.tasks.pop().unwrap().transcript;
        add(&mut s, 2, false, TaskStatus::ReadyForReview, transcript);
        assert_eq!(told(&mut s), [Some((1.0, "curious"))]);
        s.session = state(2).session;
        assert_eq!(told(&mut s), [Some((1.0, "curious"))]);
    }

    #[test]
    fn a_settled_or_older_task_does_not_bring_it_back() {
        let mut s = state(1);
        add(&mut s, 1, false, TaskStatus::Failed { summary: None }, vec![says(vec![at(1.0, None)])]);
        assert_eq!(told(&mut s), [], "it ran before this session");
        let kept = vec![says(vec![at(2.0, None)]), Item::Kept, says(vec![])];
        add(&mut s, 2, true, TaskStatus::InProgress, kept);
        assert_eq!(told(&mut s), [], "its next change was not pointed at");
        let sprite = vec![says(vec![at(3.0, None)]), says(vec![at(4.0, Some(0))])];
        add(&mut s, 3, true, TaskStatus::InProgress, sprite);
        assert_eq!(told(&mut s), [], "it is about the sprite now");
    }

    #[test]
    fn a_sprite_or_a_session_without_a_picture_has_no_place_for_it() {
        let mut s = state(1);
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, Some(0))])]);
        assert_eq!(told(&mut s), []);
        add(&mut s, 2, true, TaskStatus::InProgress, vec![says(vec![at(2.0, None)])]);
        s.no_gpu = true;
        assert_eq!(told(&mut s), []);
        let project = s.active.clone().unwrap();
        s.layouts.entry(project).or_default().game.placement = Placement::Headset;
        assert_eq!(told(&mut s), [Some((2.0, "curious"))], "a headset draws its own");
    }

    /// Its app restarts within one session: the game loaded on it again never
    /// had the character.
    #[test]
    fn a_headset_that_restarted_is_told_again_once_the_game_is_back() {
        let mut s = with_headsets(state(1), &["q3"], &["q3"]);
        let session = state(1).session;
        let project = s.active.clone().unwrap();
        let game = &mut s.layouts.entry(project).or_default().game;
        (game.placement, game.headset) = (Placement::Headset, Some("q3".into()));
        s.tasks.clear();
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)])]);
        let runs = |s: &mut AppState, project: Option<&str>| {
            let d = s.devices.list.iter_mut().find(|d| d.id == "q3").unwrap();
            let DeviceState::Connected { project: p, .. } = &mut d.state else { panic!() };
            *p = project.map(String::from);
            s.session = session.clone();
            told(s)
        };
        assert_eq!(runs(&mut s, None), [], "the game is not on it yet");
        assert_eq!(runs(&mut s, Some("a")), [Some((1.0, "curious"))]);
        assert_eq!(runs(&mut s, Some("a")), []);
        assert_eq!(runs(&mut s, None), [], "it restarted");
        assert_eq!(runs(&mut s, Some("a")), [Some((1.0, "curious"))]);
        // Kept while the link came back to a game that ran on.
        assert_eq!(runs(&mut s, None), []);
        s.tasks[0].status = TaskStatus::Kept;
        s.tasks[0].run = None;
        s.activity = crate::activity::activities(&s.tasks, &Default::default(), None);
        assert_eq!(runs(&mut s, Some("a")), [None], "it leaves");
        assert_eq!(runs(&mut s, Some("a")), []);
    }
}
