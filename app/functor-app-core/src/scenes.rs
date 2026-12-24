//! Scenes: moments of the game to start from again. One is the input that
//! led there, replayed under the project's code as it is now.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::projects::project_dir;
use crate::protocol::ClientMsg;
use crate::session::{Display, SessionStatus};
use crate::state::{start, stop, AppState, Command};
use crate::tasks::typed_name;

/// The longest name kept, in characters.
const MAX_NAME: usize = 60;
/// A game that draws nothing (`--headless`) cannot replay input.
const NO_GPU: &str = "scenes need a GPU, which this app runs without";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Scene {
    /// The shell's, naming its files; its picture is `/scene/<id>.png`.
    pub id: String,
    pub name: String,
    /// The recorded frame it shows: 60 to a second of play.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub frame: u64,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub saved_ms: u64,
}

/// The session replaying its way to a scene.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SceneOpening {
    pub id: String,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub session: u64,
}

/// The project's scenes, and what is happening to them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Scenes {
    /// Newest first.
    pub list: Vec<Scene>,
    pub saving: bool,
    pub opening: Option<SceneOpening>,
    /// Why the last save, open or change did not happen.
    pub error: Option<String>,
}

/// Handles a scene message; whether the state changed.
pub(crate) fn client(state: &mut AppState, msg: ClientMsg, commands: &mut Vec<Command>) -> bool {
    let before = state.scenes.clone();
    state.scenes.error = None;
    if let Err(reason) = act(state, msg, commands) {
        state.scenes.error = Some(reason);
    }
    state.scenes != before || !commands.is_empty()
}

fn act(state: &mut AppState, msg: ClientMsg, commands: &mut Vec<Command>) -> Result<(), String> {
    let path = state.active.clone().ok_or("no project is open")?;
    let dir = project_dir(Path::new(&state.repo_root), &path);
    let known = |state: &AppState, id: &str| match state.scenes.list.iter().any(|s| s.id == id) {
        true => Ok(()),
        false => Err("that scene is gone".to_string()),
    };
    match msg {
        ClientMsg::SaveScene => {
            let (session, debug_url) = match &state.session {
                Some(s) => match &s.status {
                    SessionStatus::Running { debug_url, .. } => (s.id, debug_url.clone()),
                    _ => return Err("start the game to save a moment of it".into()),
                },
                None => return Err("start the game to save a moment of it".into()),
            };
            match display(state) {
                None => return Err("a game on a headset can't be saved yet".into()),
                Some(Display::Headless) => return Err(NO_GPU.into()),
                Some(Display::Hidden | Display::Window) => {}
            }
            if state.scenes.opening.is_some() || state.scenes.saving {
                return Ok(());
            }
            state.scenes.saving = true;
            commands.push(Command::SaveScene {
                session,
                debug_url,
                path,
                dir,
                name: next_name(&state.scenes.list),
            });
        }
        ClientMsg::OpenScene { id } => {
            known(state, &id)?;
            // The game being saved must run until it is.
            if state.scenes.saving {
                return Ok(());
            }
            match display(state) {
                Some(Display::Hidden) => {}
                Some(Display::Headless) => return Err(NO_GPU.into()),
                None | Some(Display::Window) => {
                    return Err("bring the game back into the app to start from a scene".into())
                }
            }
            stop(state, commands);
            start(state, commands);
            let Some(Command::StartSession { id: session, scene, .. }) = commands
                .iter_mut()
                .rfind(|c| matches!(c, Command::StartSession { .. }))
            else {
                return Err("the game could not start".into());
            };
            *scene = Some(id.clone());
            state.scenes.opening = Some(SceneOpening { id, session: *session });
        }
        ClientMsg::RenameScene { id, name } => {
            known(state, &id)?;
            let name = typed_name(&name, "a scene's name", MAX_NAME)?;
            commands.push(Command::RenameScene { path, dir, id, name });
        }
        ClientMsg::DeleteScene { id } => {
            known(state, &id)?;
            // The game is reading its input.
            if state.scenes.opening.as_ref().is_some_and(|o| o.id == id) {
                return Err("the game is on its way to that scene: delete it once it is there".into());
            }
            commands.push(Command::DeleteScene { path, dir, id });
        }
        _ => unreachable!("not a scene message"),
    }
    Ok(())
}

/// Where the active project's game shows; `None` on a headset.
fn display(state: &AppState) -> Option<Display> {
    // A project never arranged has no layout yet.
    let layout = state.layouts.get(state.active.as_ref()?);
    let placement = layout.map(|l| l.game.placement).unwrap_or_default();
    Display::new(placement.session_mode(), state.no_gpu)
}

/// `Scene 1`, or one past the highest number still in use.
fn next_name(list: &[Scene]) -> String {
    let used = list.iter().filter_map(|s| s.name.strip_prefix("Scene ")?.parse::<u32>().ok());
    format!("Scene {}", used.max().unwrap_or(0).saturating_add(1))
}

/// The shell's listing of project `path`'s scenes in `dir`, after a save, a
/// change, or the project opening; whether the state changed.
pub(crate) fn listed(
    state: &mut AppState,
    path: &str,
    dir: PathBuf,
    result: Result<Vec<Scene>, String>,
    saved: bool,
) -> bool {
    let root = Path::new(&state.repo_root);
    if state.active.as_deref() != Some(path) || project_dir(root, path) != dir {
        return false;
    }
    let before = state.scenes.clone();
    if saved {
        state.scenes.saving = false;
    }
    match result {
        Ok(list) => state.scenes.list = list,
        Err(reason) => state.scenes.error = Some(reason),
    }
    state.scenes != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::{client as said, session, state, with_session};
    use crate::state::{update, Event};
    use crate::session::SessionEvent;

    fn scene(id: &str, name: &str) -> Scene {
        Scene { id: id.into(), name: name.into(), frame: 90, saved_ms: 1 }
    }

    fn running() -> AppState {
        let (s, _) = update(with_session(1, None, SessionStatus::Starting), session(1, SessionEvent::Listening {
            debug_url: "http://127.0.0.1:1".into(),
        }));
        s
    }

    fn list(scenes: Vec<Scene>, saved: bool) -> Event {
        Event::Scenes {
            path: "examples/a".into(),
            dir: "/repo/examples/a".into(),
            result: Ok(scenes),
            saved,
        }
    }

    #[test]
    fn a_running_game_is_saved_once_at_a_time_under_the_next_name() {
        let (s, _) = update(running(), list(vec![scene("x", "Scene 4"), scene("y", "Boss")], false));
        let (s, commands) = update(s, said(ClientMsg::SaveScene));
        assert!(s.scenes.saving);
        assert!(commands.iter().any(|c| matches!(c, Command::SaveScene { name, session: 1, .. } if name == "Scene 5")));
        let (s, commands) = update(s, said(ClientMsg::SaveScene));
        assert!(!commands.iter().any(|c| matches!(c, Command::SaveScene { .. })));
        let (s, commands) = update(s, said(ClientMsg::OpenScene { id: "x".into() }));
        assert!(!commands.contains(&Command::StopSession { id: 1 }));
        let (s, _) = update(s, list(vec![scene("z", "Scene 5")], true));
        assert!(!s.scenes.saving);
        assert_eq!(s.scenes.list.len(), 1);
    }

    #[test]
    fn with_no_game_running_saving_says_why() {
        let (s, commands) = update(state(), said(ClientMsg::SaveScene));
        assert_eq!(s.scenes.error.as_deref(), Some("start the game to save a moment of it"));
        assert!(!commands.iter().any(|c| matches!(c, Command::SaveScene { .. })));
    }

    #[test]
    fn opening_restarts_the_game_replaying_to_the_scene() {
        let (s, _) = update(running(), list(vec![scene("x", "Boss")], false));
        let (s, commands) = update(s, said(ClientMsg::OpenScene { id: "x".into() }));
        assert_eq!(s.scenes.opening, Some(SceneOpening { id: "x".into(), session: 2 }));
        assert!(commands.contains(&Command::StopSession { id: 1 }));
        assert!(commands.iter().any(
            |c| matches!(c, Command::StartSession { id: 2, scene: Some(id), .. } if id == "x")
        ));
        let (_, commands) = update(s.clone(), said(ClientMsg::DeleteScene { id: "x".into() }));
        assert!(!commands.iter().any(|c| matches!(c, Command::DeleteScene { .. })));
        // The old game's end is not the new one's.
        let (s, _) = update(s, session(1, SessionEvent::Exited { reason: "killed".into() }));
        assert!(s.scenes.opening.is_some());
        let (there, _) = update(s.clone(), session(2, SessionEvent::SceneReached(Ok(()))));
        assert_eq!(there.scenes.opening, None);
        let short = SessionEvent::SceneReached(Err("slow".into()));
        let (stuck, _) = update(s.clone(), session(2, short));
        assert_eq!((stuck.scenes.opening, stuck.scenes.error.as_deref()), (None, Some("slow")));
        // A replay that fails is no longer on its way.
        let (failed, _) = update(s, session(2, SessionEvent::Exited { reason: "error".into() }));
        assert_eq!(failed.scenes.opening, None);
        let (gone, _) = update(failed, said(ClientMsg::OpenScene { id: "nope".into() }));
        assert_eq!(gone.scenes.error.as_deref(), Some("that scene is gone"));
    }

    #[test]
    fn a_rename_is_trimmed_and_never_empty() {
        let (s, _) = update(state(), list(vec![scene("x", "Boss")], false));
        let rename = |name: &str| said(ClientMsg::RenameScene { id: "x".into(), name: name.into() });
        let (_, commands) = update(s.clone(), rename("  Lobby at night "));
        assert!(commands.iter().any(|c| matches!(c, Command::RenameScene { name, .. } if name == "Lobby at night")));
        let (s, commands) = update(s, rename("  "));
        assert!(!commands.iter().any(|c| matches!(c, Command::RenameScene { .. })));
        assert!(s.scenes.error.is_some());
    }

    #[test]
    fn another_projects_scenes_are_dropped() {
        let other = Event::Scenes {
            path: "examples/b".into(),
            dir: "/repo/examples/b".into(),
            result: Ok(vec![scene("x", "Boss")]),
            saved: false,
        };
        assert!(update(state(), other).0.scenes.list.is_empty());
    }
}
