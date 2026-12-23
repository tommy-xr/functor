//! Scenes: a running game's input, kept from its first step so any moment of
//! it can be saved, and a game started from one replayed there. The debug
//! server holds only the last 15 s, so a [`Recorder`] collects it as it goes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use functor_app_core::protocol::{GameInput, MouseButton};
use functor_app_core::scenes::Scene;
use functor_app_core::{Event, SessionEvent};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Mutex;

use crate::agent::AbortOnDrop;
use crate::session::{poll_state, request, request_bytes};
use crate::store::{gone, is_id};

/// Between reads of the game's input: well inside the 15 s it holds.
const READ_EVERY: Duration = Duration::from_secs(1);
/// Between polls of a game replaying to its scene, and the longest it may
/// stand still on the way.
const REACH_POLL: Duration = Duration::from_millis(50);
const REACH_STALL: Duration = Duration::from_secs(30);
/// Five minutes of play: a scene further in would be slow to start from.
const MAX_STEPS: usize = 5 * 60 * 60;

/// One step of `GET /input-log`, as a replay needs it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Step {
    frame: u64,
    tts: f32,
    dts: f32,
    events: Vec<Value>,
    /// What `sampledInput` was given (the window's size and gamepad included),
    /// as text; none for a game without it.
    input: Option<Box<RawValue>>,
}

#[derive(Serialize, Deserialize)]
struct Log {
    generation: u64,
    oldest: u64,
    newest: u64,
    steps: Vec<Step>,
}

/// The game's steps from its first, with none missing.
#[derive(Default)]
struct Recording {
    steps: Vec<Step>,
    generation: Option<u64>,
    /// The next frame to read.
    next: u64,
}

impl Recording {
    /// Reads what is new; everything held, after a rewind or a restart.
    async fn read(&mut self, url: &str) -> Result<(), String> {
        let mut page = read_log(url, self.next).await?;
        let replaced = self.generation != Some(page.generation);
        if replaced {
            page = read_log(url, 1).await?;
        }
        self.take(page, replaced);
        Ok(())
    }

    /// Adds `page`'s steps. `replaced`: it is the game's whole window, which
    /// continues what was kept before it.
    fn take(&mut self, page: Log, replaced: bool) {
        self.generation = Some(page.generation);
        self.next = page.newest + 1;
        if replaced {
            let first = page.steps.first().map_or(1, |s| s.frame);
            self.steps.truncate(first as usize - 1);
        }
        for step in page.steps {
            // After a gap nothing fits, so what is kept stays whole.
            if step.frame == self.steps.len() as u64 + 1 && self.steps.len() < MAX_STEPS {
                self.steps.push(step);
            }
        }
    }

    /// The steps leading to `frame`, or why they cannot be replayed.
    fn upto(&self, frame: u64) -> Result<Vec<Step>, String> {
        if frame == 0 {
            return Err("the game has not started: play to the moment first".into());
        }
        let Some(steps) = self.steps.get(..frame as usize) else {
            return Err(if self.steps.len() == MAX_STEPS {
                "only the first 5 minutes of a game can be saved: restart it and play to the moment"
            } else {
                "some of the input that led here was missed: restart the game and play to the moment"
            }
            .into());
        };
        if steps.iter().any(|s| s.dts != 1.0 / 60.0) {
            return Err("the game was stepped by hand, which can't be replayed".into());
        }
        let replays = |e: &Value| {
            ["Key", "MouseButton", "MouseMove", "MouseWheel"]
                .iter()
                .any(|kind| e.get(kind).is_some())
        };
        if !steps.iter().flat_map(|s| &s.events).all(replays) {
            return Err("the game's own buttons or fields were used, which can't be replayed yet".into());
        }
        Ok(steps.to_vec())
    }
}

async fn read_log(url: &str, from: u64) -> Result<Log, String> {
    let body = request(url, "GET", &format!("/input-log?from={from}"), &[], "").await?;
    serde_json::from_str(&body).map_err(|e| format!("GET /input-log: {e}"))
}

/// Collects a session's input until dropped.
pub struct Recorder {
    recording: Arc<Mutex<Recording>>,
    _task: AbortOnDrop,
}

impl Recorder {
    /// For session `id` at `url`. With `log`, the scene it is replaying,
    /// reports when it gets there, and carries on from that input.
    pub fn start(id: u64, url: String, log: Option<PathBuf>, events: UnboundedSender<Event>) -> Self {
        let recording: Arc<Mutex<Recording>> = Arc::default();
        let kept = recording.clone();
        let task = tokio::spawn(async move {
            if let Some(log) = log {
                // A log that does not read fails the game, which says so.
                let text = std::fs::read_to_string(&log).unwrap_or_default();
                let steps = serde_json::from_str(&text).map_or(vec![], |log: Log| log.steps);
                let frame = steps.len() as u64;
                kept.lock().await.steps = steps;
                let event = SessionEvent::SceneReached(reach(&url, frame).await);
                let _ = events.send(Event::Session { id, event });
            }
            loop {
                let _ = kept.lock().await.read(&url).await;
                tokio::time::sleep(READ_EVERY).await;
            }
        });
        Self {
            recording,
            _task: AbortOnDrop(task),
        }
    }

    /// Saves the moment shown as a scene of the project at `dir`.
    pub fn save(
        &self,
        url: String,
        home: PathBuf,
        dir: PathBuf,
        name: String,
    ) -> impl std::future::Future<Output = Result<(), String>> + 'static {
        let recording = self.recording.clone();
        async move {
            // First, so that it is no later than the moment.
            let picture = request_bytes(&url, "POST", "/capture", &[], "").await?;
            let state = request(&url, "GET", "/state?model=0", &[], "").await?;
            let state: Value = serde_json::from_str(&state).map_err(|e| format!("GET /state: {e}"))?;
            if crate::evidence::made_requests(&state) {
                return Err("the game made network requests, which can't be replayed".into());
            }
            let frame = state["frame"].as_u64().unwrap_or(0);
            let steps = {
                let mut recording = recording.lock().await;
                recording.read(&url).await?;
                if state["clock"]["generation"].as_u64() != recording.generation {
                    return Err("the game went back in time as it was saved: try again".into());
                }
                recording.upto(frame)?
            };
            let id = uuid::Uuid::new_v4().simple().to_string();
            let scene = Scene {
                id,
                name,
                frame,
                saved_ms: crate::server::wall_ms(),
            };
            let log = Log {
                generation: 0,
                oldest: 1,
                newest: frame,
                steps,
            };
            crate::store::save_private(&picture_file(&home, &scene.id), &picture)
                .map_err(cannot_save)?;
            crate::store::save_json(&log_file(&home, &dir, &scene.id), &log).map_err(cannot_save)?;
            // Last: a scene is listed once this is there.
            crate::store::save_json(&scene_file(&home, &dir, &scene.id), &scene).map_err(cannot_save)
        }
    }
}

fn cannot_save(e: std::io::Error) -> String {
    format!("the scene could not be saved: {e}")
}

/// Waits until the game at `url` is paused on `frame` (or on its failed
/// `invariant`), then lets go of the keys and buttons the input left down:
/// nobody is holding them now.
async fn reach(url: &str, frame: u64) -> Result<(), String> {
    let (mut at, mut moved) = (0, tokio::time::Instant::now());
    loop {
        if let Ok(polled) = poll_state(url).await {
            let clock = polled.clock.unwrap_or_default();
            let invariant = clock.paused_by == Some(functor_app_core::transport::PausedBy::Invariant);
            if clock.paused && (polled.frame >= frame || invariant) {
                break;
            }
            if polled.frame != at {
                (at, moved) = (polled.frame, tokio::time::Instant::now());
            }
        }
        if moved.elapsed() > REACH_STALL {
            return Err("the game stopped on its way to the scene".into());
        }
        tokio::time::sleep(REACH_POLL).await;
    }
    let state = request(url, "GET", "/state?model=0", &[], "").await?;
    for input in releases(&serde_json::from_str(&state).unwrap_or_default()) {
        let body = serde_json::to_string(&input).expect("GameInput serializes");
        request(url, "POST", "/input", &[], &body).await?;
    }
    Ok(())
}

/// Releases everything `state` (`GET /state`) holds down.
fn releases(state: &Value) -> Vec<GameInput> {
    let input = &state["input"];
    let keys = input["held_keys"].as_array().into_iter().flatten();
    let keys = keys.filter_map(Value::as_str).map(|key| GameInput::Key {
        key: key.into(),
        down: false,
    });
    let held = &input["mouse"]["buttons"];
    let buttons = [
        ("left", MouseButton::Left),
        ("right", MouseButton::Right),
        ("middle", MouseButton::Middle),
    ]
    .into_iter()
    .filter(|(name, _)| held[name] == true)
    .map(|(_, button)| GameInput::MouseButton { button, down: false });
    keys.chain(buttons).collect()
}

fn scene_file(home: &Path, dir: &Path, id: &str) -> PathBuf {
    crate::store::scenes_dir(home, dir).join(id).join("scene.json")
}

/// Scene `id`'s input, as `run native --replay-input` takes it.
pub fn log_file(home: &Path, dir: &Path, id: &str) -> PathBuf {
    crate::store::scenes_dir(home, dir).join(id).join("input.json")
}

/// Scene `id`'s picture, kept with every project's: the page asks by id alone.
pub fn picture_file(home: &Path, id: &str) -> PathBuf {
    home.join("scene-pictures").join(format!("{id}.png"))
}

/// The scenes of the project at `dir`, newest first; any that does not read
/// is left out.
pub fn list(home: &Path, dir: &Path) -> Vec<Scene> {
    let entries = std::fs::read_dir(crate::store::scenes_dir(home, dir));
    let mut scenes: Vec<Scene> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| load(home, dir, &entry.file_name().into_string().ok()?).ok())
        .collect();
    scenes.sort_by(|a, b| (b.saved_ms, &b.id).cmp(&(a.saved_ms, &a.id)));
    scenes
}

fn load(home: &Path, dir: &Path, id: &str) -> Result<Scene, String> {
    if !is_id(id) {
        return Err("not a scene".into());
    }
    let text = std::fs::read_to_string(scene_file(home, dir, id)).map_err(|e| e.to_string())?;
    let scene: Scene = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(Scene { id: id.into(), ..scene })
}

pub fn rename(home: &Path, dir: &Path, id: &str, name: String) -> Result<(), String> {
    let scene = load(home, dir, id).map_err(|e| format!("the scene could not be read: {e}"))?;
    crate::store::save_json(&scene_file(home, dir, id), &Scene { name, ..scene }).map_err(cannot_save)
}

pub fn delete(home: &Path, dir: &Path, id: &str) -> Result<(), String> {
    if !is_id(id) {
        return Err("not a scene".into());
    }
    gone(std::fs::remove_dir_all(crate::store::scenes_dir(home, dir).join(id)))
        .and_then(|()| gone(std::fs::remove_file(picture_file(home, id))))
        .map_err(|e| format!("the scene could not be deleted: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(frame: u64) -> Step {
        Step {
            frame,
            tts: frame as f32 / 60.0,
            dts: 1.0 / 60.0,
            events: vec![],
            input: None,
        }
    }

    fn page(generation: u64, frames: std::ops::RangeInclusive<u64>) -> Log {
        Log {
            generation,
            oldest: *frames.start(),
            newest: *frames.end(),
            steps: frames.map(step).collect(),
        }
    }

    fn frames(recording: &Recording) -> Vec<u64> {
        recording.steps.iter().map(|s| s.frame).collect()
    }

    #[test]
    fn a_recording_grows_and_follows_a_rewind() {
        let mut r = Recording::default();
        r.take(page(0, 1..=3), true);
        r.take(page(0, 4..=6), false);
        assert_eq!((frames(&r), r.next), ((1..=6).collect(), 7));
        // Rewound to 4 and played on, the game holding only 3 onwards.
        r.take(page(1, 3..=5), true);
        assert_eq!(frames(&r), [1, 2, 3, 4, 5]);
        // Reset.
        r.take(Log { generation: 2, oldest: 0, newest: 0, steps: vec![] }, true);
        assert_eq!((frames(&r), r.next), (vec![], 1));
    }

    #[test]
    fn only_a_whole_run_of_replayable_input_is_saved() {
        let mut r = Recording::default();
        assert!(r.upto(0).is_err());
        r.take(page(0, 1..=3), true);
        // 4 was missed: up to 3 is still whole.
        r.take(page(0, 5..=8), false);
        assert_eq!(r.upto(3).unwrap().len(), 3);
        assert!(r.upto(6).unwrap_err().contains("missed"));
        r.steps[1].events = vec![json!({"MouseWheel": {"delta": 1}})];
        assert!(r.upto(3).is_ok());
        r.steps[1].events = vec![json!({"UiEvent": {"slot": 0, "kind": "Clicked"}})];
        assert!(r.upto(1).is_ok());
        assert!(r.upto(3).unwrap_err().contains("buttons"));
        r.steps[0].dts = 0.5;
        assert!(r.upto(1).unwrap_err().contains("by hand"));
        r.steps = (1..=MAX_STEPS as u64).map(step).collect();
        assert!(r.upto(MAX_STEPS as u64 + 1).unwrap_err().contains("5 minutes"));
    }

    #[test]
    fn a_step_is_kept_as_the_replay_reads_it() {
        let read = r#"{"frame":1,"tts":0.016666668,"dts":0.016666668,"input":{"held_keys":[]},
            "marks":[{"kind":"key-down","label":"W down"}],"events":[{"Key":{"code":23,"is_down":true}}]}"#;
        let step: Step = serde_json::from_str(read).unwrap();
        assert_eq!(
            serde_json::to_string(&step).unwrap(),
            r#"{"frame":1,"tts":0.016666668,"dts":0.016666668,"events":[{"Key":{"code":23,"is_down":true}}],"input":{"held_keys":[]}}"#
        );
    }

    #[test]
    fn what_the_replay_left_held_is_released() {
        let state = json!({"input": {"held_keys": ["W", "Num1"],
            "mouse": {"buttons": {"left": true, "right": false, "middle": false}}}});
        assert_eq!(
            releases(&state),
            [
                GameInput::Key { key: "W".into(), down: false },
                GameInput::Key { key: "Num1".into(), down: false },
                GameInput::MouseButton { button: MouseButton::Left, down: false },
            ]
        );
        assert!(releases(&Value::Null).is_empty());
    }

    #[test]
    fn scenes_are_listed_newest_first_renamed_and_deleted() {
        let home = tempfile::tempdir().unwrap();
        let (home, dir) = (home.path(), Path::new("/games/a"));
        let ids = ["a".repeat(32), "b".repeat(32)];
        for (n, id) in ids.iter().enumerate() {
            let scene = Scene {
                id: id.clone(),
                name: format!("Scene {n}"),
                frame: 9,
                saved_ms: n as u64,
            };
            crate::store::save_json(&scene_file(home, dir, id), &scene).unwrap();
            crate::store::save_private(&picture_file(home, id), b"png").unwrap();
        }
        rename(home, dir, &ids[0], "Boss".into()).unwrap();
        let names = |home| list(home, dir).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(home), ["Scene 1", "Boss"]);
        delete(home, dir, &ids[1]).unwrap();
        assert_eq!(names(home), ["Boss"]);
        assert!(!picture_file(home, &ids[1]).exists());
        assert!(delete(home, dir, "../x").is_err());
        assert!(list(home, Path::new("/games/b")).is_empty());
    }
}
