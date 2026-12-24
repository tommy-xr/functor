//! Playing a change against the code before it: two hidden games of a task's
//! baseline and its change, from the moment the task started, given the same
//! input on the same steps. The shell runs them; the user's own game waits.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::projects::project_dir;
use crate::protocol::GameInput;
use crate::session::{Pointer, SessionStatus};
use crate::state::{AppState, Command};
use crate::tasks::TaskStatus;

/// The two games being compared, for `task`'s change measured as `tree`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Compare {
    /// Told apart from the comparison before it.
    pub id: u64,
    pub task: u64,
    pub tree: String,
    pub state: CompareState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompareState {
    /// Both are replaying to the moment, the first time or for a restart.
    Starting,
    Running {
        /// The debug servers whose `/stream`s show them.
        before: String,
        after: String,
        /// The pointer space input is in, and how the game takes the mouse.
        surface: [u32; 2],
        pointer: Pointer,
        playing: bool,
    },
    /// One could not start, replay or go on.
    Failed { reason: String },
}

/// What is done to both at once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CompareCall {
    Play,
    Pause,
    /// Back to the moment, playing.
    Restart,
    Input { input: GameInput },
}

/// Starts comparing `task`'s change, in place of any other comparison.
pub(crate) fn start(state: &mut AppState, id: u64, commands: &mut Vec<Command>) -> Result<(), String> {
    let task = state.tasks.iter().find(|t| t.id == id).ok_or("that task is gone")?;
    let (Some(baseline), Some(change)) = (&task.baseline, &task.change) else {
        return Err("there is no change to play".into());
    };
    let compare = Compare {
        id: state.compare_seq + 1,
        task: id,
        tree: change.tree.clone(),
        state: CompareState::Starting,
    };
    if !wanted(state, &compare) {
        return Err("a change can be played while it waits for review, with the game running here".into());
    }
    let surface = match state.session.as_ref().map(|s| &s.status) {
        Some(SessionStatus::Running { surface, .. }) => *surface,
        _ => None,
    };
    commands.push(Command::StartCompare {
        id: compare.id,
        task: id,
        dir: project_dir(Path::new(&state.repo_root), &task.project),
        project: task.project.clone(),
        baseline: baseline.clone(),
        tree: compare.tree.clone(),
        surface,
    });
    state.compare_seq = compare.id;
    state.compare = Some(compare);
    Ok(())
}

/// The shell's report; one from a comparison since ended is dropped.
pub(crate) fn report(state: &mut AppState, id: u64, now: CompareState) -> bool {
    match &mut state.compare {
        Some(compare) if compare.id == id => std::mem::replace(&mut compare.state, now) != compare.state,
        _ => false,
    }
}

/// Whether the comparison still has its change, its project, a game to go
/// back to, and a page to show it.
fn wanted(state: &AppState, compare: &Compare) -> bool {
    let running = matches!(
        state.session.as_ref().map(|s| &s.status),
        Some(SessionStatus::Running { .. })
    );
    running
        && state.transport_watched
        && state.tasks.iter().any(|t| {
            t.id == compare.task
                && state.active.as_ref() == Some(&t.project)
                && t.status == TaskStatus::ReadyForReview
                && t.change.as_ref().is_some_and(|c| c.tree == compare.tree)
        })
}

/// Ends a comparison nothing wants any more; whether the state changed.
pub(crate) fn settle(state: &mut AppState, commands: &mut Vec<Command>) -> bool {
    let over = state.compare.as_ref().is_some_and(|c| !wanted(state, c));
    over && end(state, commands)
}

/// Ends the comparison, killing both games.
pub(crate) fn end(state: &mut AppState, commands: &mut Vec<Command>) -> bool {
    let ended = state.compare.take().is_some();
    if ended {
        commands.push(Command::StopCompare);
    }
    ended
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::Change;
    use crate::protocol::ClientMsg;
    use crate::session::SessionEvent;
    use crate::state::tests::{client, reviewed, session, with_session};
    use crate::state::{update, Event};

    fn change() -> Change {
        Change {
            tree: "now-2".into(),
            more: 1,
            files: vec![],
        }
    }

    /// Task 1's change waiting, over a running game a page shows.
    fn waiting() -> AppState {
        let mut s = reviewed(change());
        s.session = with_session(1, None, SessionStatus::Starting).session;
        let url = "http://127.0.0.1:1".to_string();
        let (s, _) = update(s, session(1, SessionEvent::Listening { debug_url: url }));
        update(s, client(ClientMsg::WatchTransport { on: true })).0
    }

    fn started() -> AppState {
        let (s, commands) = update(waiting(), client(ClientMsg::StartCompare { task: 1 }));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::StartCompare { id: 1, task: 1, baseline, tree, .. } if baseline == "tree-1" && tree == "now-2"
        )), "{commands:?}");
        assert_eq!(s.compare.as_ref().unwrap().state, CompareState::Starting);
        s
    }

    #[test]
    fn a_change_waiting_for_review_is_played_and_reports_of_another_are_dropped() {
        let failed = |id| Event::Compare {
            id,
            state: CompareState::Failed { reason: "x".into() },
        };
        let (s, _) = update(started(), failed(9));
        assert_eq!(s.compare.as_ref().unwrap().state, CompareState::Starting);
        let (s, _) = update(s, failed(1));
        assert_eq!(s.compare.as_ref().unwrap().state, CompareState::Failed { reason: "x".into() });
        let (_, commands) = update(s, client(ClientMsg::Compare { call: CompareCall::Pause }));
        assert_eq!(commands, [Command::Compare { call: CompareCall::Pause }]);
    }

    #[test]
    fn it_ends_with_the_review_the_game_or_the_page() {
        for over in [
            ClientMsg::StopCompare,
            ClientMsg::KeepChange { task: 1 },
            ClientMsg::StopSession,
            ClientMsg::WatchTransport { on: false },
        ] {
            let (s, commands) = update(started(), client(over.clone()));
            assert_eq!(s.compare, None, "{over:?}");
            assert_eq!(commands.iter().filter(|c| **c == Command::StopCompare).count(), 1, "{over:?}");
        }
    }

    #[test]
    fn without_a_change_waiting_nothing_starts() {
        let (s, _) = update(waiting(), client(ClientMsg::KeepChange { task: 1 }));
        let (s, commands) = update(s, client(ClientMsg::StartCompare { task: 1 }));
        assert_eq!(s.compare, None);
        assert!(!commands.iter().any(|c| matches!(c, Command::StartCompare { .. })));
        let (_, commands) = update(s, client(ClientMsg::Compare { call: CompareCall::Play }));
        assert!(commands.is_empty());
    }
}
