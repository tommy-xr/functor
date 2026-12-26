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
/// How far a playing game may run on while its picture is taken.
const PICTURE_STEPS: u64 = 60;
/// Five minutes of play: a scene further in would be slow to start from.
const MAX_STEPS: usize = 5 * 60 * 60;

/// One step of `GET /input-log`, as a replay needs it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Step {
    frame: u64,
    tts: f32,
    dts: f32,
    #[serde(default)]
    events: Vec<Value>,
    /// What `sampledInput` was given (the window's size and gamepad included),
    /// as text; none for a game without it.
    input: Option<Box<RawValue>>,
}

#[derive(Serialize, Deserialize)]
pub struct Log {
    generation: u64,
    /// The last step each recent generation shares with the one before it.
    #[serde(default)]
    branches: Vec<u64>,
    oldest: u64,
    newest: u64,
    steps: Vec<Step>,
}

/// A session's recording, shared with whoever saves from it.
pub type Input = Arc<Mutex<Recording>>;

/// Why a run with a gap cannot be replayed.
pub const MISSED: &str = "some of the input that led there was missed";

/// The game's steps from its first, with none missing.
#[derive(Default)]
pub struct Recording {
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
        // A scene's own steps are the replay's first generation.
        let missed = page.generation.saturating_sub(self.generation.unwrap_or(0)) as usize;
        self.generation = Some(page.generation);
        self.next = page.newest + 1;
        if replaced {
            let first = page.steps.first().map_or(1, |s| s.frame) as usize;
            // Only what every generation since the last read still shares.
            let shared = match page.branches.len().checked_sub(missed) {
                Some(from) => page.branches[from..].iter().min().map_or(usize::MAX, |s| *s as usize),
                None => 0,
            };
            self.steps.truncate(shared.min(first - 1));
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
        let Some(steps) = self.steps.get(..frame as usize) else {
            return Err(if self.steps.len() == MAX_STEPS {
                "only the first 5 minutes of a game are kept"
            } else {
                MISSED
            }
            .into());
        };
        if steps.iter().any(|s| s.dts != 1.0 / 60.0) {
            return Err("the game was stepped by hand, which can't be replayed".into());
        }
        // The code took it up on the way: a replay would give the steps before
        // that whatever its own window has.
        let takes = |s: &Step| s.input.is_some();
        if steps.last().is_some_and(takes) && !steps.iter().all(takes) {
            return Err("the game only took sampledInput for part of the run, which can't be replayed".into());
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

/// The input of the game at `url` from its first step to `frame`, as a replay
/// takes it, or why there is none. `state` is the game's (`GET /state`), read
/// just before.
pub async fn input_to(input: &Input, url: &str, state: &Value, frame: u64) -> Result<Log, String> {
    let mut recording = input.lock().await;
    recording.read(url).await.map_err(|e| format!("the game could not be read ({e})"))?;
    if state["clock"]["generation"].as_u64() != recording.generation {
        return Err("the game went back in time as its input was read".into());
    }
    Ok(Log {
        generation: 0,
        branches: vec![],
        oldest: 1,
        newest: frame,
        steps: recording.upto(frame)?,
    })
}

/// Collects a session's input until dropped.
pub struct Recorder {
    recording: Input,
    _task: AbortOnDrop,
}

impl Recorder {
    /// For session `id` at `url`. With `log`, the scene it is replaying,
    /// reports when it gets there, and carries on from that input.
    pub fn start(id: u64, url: String, log: Option<PathBuf>, events: UnboundedSender<Event>) -> Self {
        let recording = Input::default();
        let kept = recording.clone();
        let task = tokio::spawn(async move {
            if let Some(log) = log {
                // A log that does not read fails the game, which says so.
                let text = std::fs::read_to_string(&log).unwrap_or_default();
                let steps = serde_json::from_str(&text).map_or(vec![], |log: Log| log.steps);
                let frame = steps.len() as u64;
                let reached = reach(&url, frame).await;
                // Only now: read on the way, the game has fewer of them.
                *kept.lock().await = Recording { steps, ..Default::default() };
                let event = SessionEvent::SceneReached(reached);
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

    /// What it has collected, and goes on collecting.
    pub fn input(&self) -> Input {
        self.recording.clone()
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
            let before = read_state(&url).await?;
            let (_, picture) = request_bytes(&url, "POST", "/capture", &[], "").await?;
            let state = read_state(&url).await?;
            if !same_moment(&before, &state) {
                return Err("the game moved as it was saved: try again".into());
            }
            if crate::evidence::made_requests(&state) {
                return Err("the game made network requests, which can't be replayed".into());
            }
            let frame = state["frame"].as_u64().unwrap_or(0);
            if frame == 0 {
                return Err("the game has not started: play to the moment first".into());
            }
            let log = input_to(&recording, &url, &state, frame).await;
            let log = log.map_err(|e| format!("{e}: try again, or restart the game and play to the moment"))?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let scene = Scene {
                id,
                name,
                frame,
                saved_ms: crate::server::wall_ms(),
            };
            // The scene last: it is listed once that is there.
            let saved = crate::store::save_private(&picture_file(&home, &scene.id), &picture)
                .and_then(|()| crate::store::save_json(&log_file(&home, &dir, &scene.id), &log))
                .and_then(|()| crate::store::save_json(&scene_file(&home, &dir, &scene.id), &scene));
            saved.map_err(|e| {
                let _ = delete(&home, &dir, &scene.id);
                cannot_save(e)
            })
        }
    }
}

async fn read_state(url: &str) -> Result<Value, String> {
    let state = request(url, "GET", "/state?model=0", &[], "").await?;
    serde_json::from_str(&state).map_err(|e| format!("GET /state: {e}"))
}

/// Whether a picture taken between two `GET /state`s shows the second: the
/// same frame if the game stood still, moments before it if it played on.
fn same_moment(before: &Value, after: &Value) -> bool {
    let frame = |state: &Value| state["frame"].as_u64().unwrap_or(0);
    let still = |state: &Value| state["clock"]["paused"] == true;
    let same = |key: &str| before["clock"][key] == after["clock"][key];
    let ran = match still(before) && still(after) {
        true => 0..=0,
        false => 0..=PICTURE_STEPS,
    };
    same("generation") && same("program_revision") && frame(after).checked_sub(frame(before)).is_some_and(|n| ran.contains(&n))
}

fn cannot_save(e: std::io::Error) -> String {
    format!("the scene could not be saved: {e}")
}

/// Waits until the game at `url` is paused on `frame`, then lets go of the
/// keys and buttons the input left down: nobody is holding them now.
async fn reach(url: &str, frame: u64) -> Result<(), String> {
    let (mut at, mut moved) = (0, tokio::time::Instant::now());
    loop {
        if let Ok(polled) = poll_state(url).await {
            let clock = polled.clock.unwrap_or_default();
            if clock.paused && polled.frame >= frame {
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
    for input in releases(&read_state(url).await?) {
        let body = serde_json::to_string(&input).expect("GameInput serializes");
        request(url, "POST", "/input", &[], &body).await?;
    }
    Ok(())
}

/// Releases everything `state` (`GET /state`) holds down.
pub(crate) fn releases(state: &Value) -> Vec<GameInput> {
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
    let scene = gone(std::fs::remove_dir_all(crate::store::scenes_dir(home, dir).join(id)));
    let picture = gone(std::fs::remove_file(picture_file(home, id)));
    scene
        .and(picture)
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

    /// Every generation but the first branched after step `shared`.
    fn branched(shared: u64, page: Log) -> Log {
        Log { branches: vec![shared; page.generation as usize], ..page }
    }

    fn page(generation: u64, frames: std::ops::RangeInclusive<u64>) -> Log {
        Log {
            generation,
            branches: vec![],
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
        r.take(branched(3, page(1, 3..=5)), true);
        assert_eq!(frames(&r), [1, 2, 3, 4, 5]);
        // Reset.
        r.take(Log { generation: 2, branches: vec![3, 0], oldest: 0, newest: 0, steps: vec![] }, true);
        assert_eq!((frames(&r), r.next), (vec![], 1));
    }

    #[test]
    fn a_restart_missed_until_its_first_steps_are_gone_is_a_gap() {
        for (page, kept) in [
            (branched(0, page(1, 101..=1000)), 0),    // Reset.
            (branched(50, page(1, 101..=1000)), 50),  // Rewound to 50.
            (Log { branches: vec![0, 1100], ..page(2, 101..=1200) }, 0), // Reset, then rewound.
            (page(40, 101..=1000), 0),                // More than the game remembers.
            (branched(100, page(1, 101..=1000)), 1000),
        ] {
            let mut r = Recording::default();
            r.take(super::tests::page(0, 1..=1200), true);
            r.take(page, true);
            assert_eq!(r.steps.len(), kept);
            assert_eq!(r.upto(1000).is_ok(), kept == 1000);
        }
    }

    #[test]
    fn a_picture_is_of_the_moment_saved() {
        let at = |frame: u64, paused: bool, generation: u64| {
            json!({"frame": frame, "clock": {"paused": paused, "generation": generation}})
        };
        assert!(same_moment(&at(9, true, 0), &at(9, true, 0)));
        assert!(same_moment(&at(9, false, 0), &at(14, false, 0)));
        assert!(same_moment(&at(9, false, 0), &at(14, true, 0)));
        let mut edited = at(9, true, 0);
        edited["clock"]["program_revision"] = json!(1);
        assert!(!same_moment(&at(9, true, 0), &edited));
        // Stepped, scrubbed or branched meanwhile.
        assert!(!same_moment(&at(9, true, 0), &at(10, true, 0)));
        assert!(!same_moment(&at(900, false, 0), &at(14, true, 0)));
        assert!(!same_moment(&at(9, false, 0), &at(500, true, 0)));
        assert!(!same_moment(&at(9, false, 0), &at(14, false, 1)));
    }

    #[test]
    fn only_a_whole_run_of_replayable_input_is_saved() {
        let mut r = Recording::default();
        assert_eq!(r.upto(0).unwrap().len(), 0);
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
        r.steps[2].input = Some(RawValue::from_string("{}".into()).unwrap());
        r.steps[1].events.clear();
        assert!(r.upto(2).is_ok());
        assert!(r.upto(3).unwrap_err().contains("sampledInput"));
        r.steps.swap(1, 2);
        assert!(r.upto(3).is_ok(), "dropped on the way, no step wants it");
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
