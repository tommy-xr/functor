//! Path evidence (D38): the game's moment as a task started, kept, then
//! replayed in a hidden session of the task's baseline files and another of
//! its current files, each captured with its predicted path drawn. The
//! user's own session and working tree are only read.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use functor_app_core::evidence::{EvidenceState, Moment};
use functor_app_core::projects::project_prefix;
use functor_app_core::{listening_url, Event};
use serde_json::{json, Value};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::changes::Git;
use crate::cli::Cli;
use crate::scenes::{input_to, Input, MISSED};
use crate::session::{header, poll_state, request, request_bytes};

/// The most one pair of captures may take: replaying the longest run kept
/// (5 minutes of play) takes about 40 s.
pub(crate) const JOB_TIMEOUT: Duration = Duration::from_secs(120);
/// Between polls of a replaying session.
const POLL: Duration = Duration::from_millis(50);

/// The recorded inputs' file, beside both sides' projects.
const INPUT: &str = "input-log.json";

/// The game's moment, as kept for a task: its frame, its state there and
/// its input from the first step, as `--replay-input` takes it.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Kept {
    frame: u64,
    model: Value,
    log: Value,
}

/// Reads the game's moment from the session at `debug_url` and keeps it as
/// `file`: what both paths replay. `input` is what was collected of its
/// input: none for a headset's, whose own window is all there is. Only reads
/// the session.
pub async fn take_moment(debug_url: &str, input: Option<Input>, file: &Path) -> Moment {
    let missing = |reason: String| Moment::Missing { reason };
    let read = request(debug_url, "GET", "/state", &[], "").await;
    let state = match read.and_then(|state| json_of(&state)) {
        Ok(state) => state,
        Err(e) => return missing(format!("the game could not be read ({e})")),
    };
    if made_requests(&state) {
        return missing("the game made network requests, which a replay would send again".into());
    }
    // What the user rewound past is part of the run.
    let steps = state["clock"]["recorded"]["newest"].as_u64().unwrap_or(0);
    let headset = input.is_none();
    let log = match input_to(&input.unwrap_or_default(), debug_url, &state, steps).await {
        Ok(log) => json!(log),
        Err(reason) if headset && reason == MISSED => {
            return missing("a game on a headset keeps only its last 15 s of input".into())
        }
        Err(reason) => return missing(reason),
    };
    if part_sampled(&log) {
        return missing("the game only took sampledInput for part of the run, which can't be replayed".into());
    }
    let frame = state["frame"].as_u64().unwrap_or(0);
    let kept = Kept {
        frame,
        model: state["model"].clone(),
        log,
    };
    if let Err(e) = crate::store::save_json(file, &kept) {
        return missing(format!("the moment could not be kept ({e})"));
    }
    Moment::Taken { frame, steps }
}

/// Whether only some of `log`'s steps took `sampledInput`: what it did there
/// may be further back than a replay can be checked (`same_input`).
fn part_sampled(log: &Value) -> bool {
    let steps = log["steps"].as_array().into_iter().flatten();
    let (without, with): (Vec<_>, Vec<_>) = steps.partition(|s| s["input"].is_null());
    !with.is_empty() && !without.is_empty()
}

/// Whether the game in `state` (`GET /state`) made network requests, which a
/// replay would send again.
pub(crate) fn made_requests(state: &Value) -> bool {
    ["pending", "completed", "failed"]
        .iter()
        .any(|k| state["http"][k].as_u64().unwrap_or(0) > 0)
}

pub(crate) fn json_of(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// One pair of captures to take.
pub struct Job {
    pub task: u64,
    pub git: Arc<Git>,
    /// The project's directory, and its path in the repo.
    pub dir: PathBuf,
    pub project: String,
    pub baseline: String,
    pub tree: String,
    /// The size of the user's game, for captures that line up with it.
    pub surface: Option<[u32; 2]>,
}

/// Takes captures one job at a time, off the core loop; a job for a task
/// replaces that task's pending or running one.
pub struct Worker(UnboundedSender<Job>);

impl Worker {
    pub fn new(cli: Arc<Cli>, home: PathBuf, events: UnboundedSender<Event>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(work(rx, cli, home, events));
        Self(tx)
    }

    pub fn take(&self, job: Job) {
        let _ = self.0.send(job);
    }
}

async fn work(
    mut jobs: UnboundedReceiver<Job>,
    cli: Arc<Cli>,
    home: PathBuf,
    events: UnboundedSender<Event>,
) {
    let mut pending: VecDeque<Job> = VecDeque::new();
    loop {
        let job = match pending.pop_front() {
            Some(job) => job,
            None => match jobs.recv().await {
                Some(job) => job,
                None => return,
            },
        };
        let functor = cli.path();
        let taking = tokio::time::timeout(JOB_TIMEOUT, async {
            match &functor {
                Ok(functor) => take(&job, functor, &home).await,
                Err(reason) => withheld(reason.clone()),
            }
        });
        tokio::pin!(taking);
        let state = loop {
            tokio::select! {
                taken = &mut taking => break Some(taken.unwrap_or_else(|_| withheld(format!(
                    "taking the paths took longer than {} s", JOB_TIMEOUT.as_secs()
                )))),
                Some(next) = jobs.recv() => {
                    pending.retain(|j| j.task != next.task);
                    if next.task == job.task {
                        // Dropping the capture kills its sessions.
                        pending.push_front(next);
                        break None;
                    }
                    pending.push_back(next);
                }
            }
        };
        if let Some(state) = state {
            let (task, tree) = (job.task, job.tree.clone());
            let _ = events.send(Event::Evidence { task, tree, state });
        }
    }
}

/// Whether `name` is one this module names a capture (`<uuid>-before.png`):
/// all a request or a stored task may point the app at.
pub fn is_name(name: &str) -> bool {
    let id = name
        .strip_suffix("-before.png")
        .or_else(|| name.strip_suffix("-after.png"));
    id.is_some_and(crate::store::is_id)
}

fn withheld(reason: String) -> EvidenceState {
    EvidenceState::Withheld { reason }
}

/// Both captures, compared: shown, the same, or withheld with the reason.
async fn take(job: &Job, functor: &Path, home: &Path) -> EvidenceState {
    let started = std::time::Instant::now();
    let state = match pair(job, functor, home).await {
        Ok(None) => EvidenceState::Same,
        Ok(Some((before, after))) => {
            let dir = crate::store::evidence_dir(home);
            let name = |side: &str| format!("{}-{side}.png", uuid::Uuid::new_v4().simple());
            let (b, a) = (name("before"), name("after"));
            let saved = crate::store::save_private(&dir.join(&b), &before)
                .and_then(|()| crate::store::save_private(&dir.join(&a), &after));
            match saved {
                Ok(()) => EvidenceState::Shown {
                    before: b,
                    after: a,
                },
                Err(e) => withheld(format!("the captures could not be kept ({e})")),
            }
        }
        Err(reason) => withheld(reason),
    };
    eprintln!(
        "functor-app: task {}'s paths: {} in {:.1} s",
        job.task,
        match &state {
            EvidenceState::Shown { .. } => "taken".to_string(),
            EvidenceState::Same => "the same".to_string(),
            EvidenceState::Withheld { reason } => format!("withheld: {reason}"),
            EvidenceState::Taking => unreachable!(),
        },
        started.elapsed().as_secs_f32()
    );
    state
}

/// A task's moment, and the code before and after its change to replay it in.
pub(crate) struct Replay {
    work: Scratch,
    kept: Kept,
    surface: Option<[u32; 2]>,
}

impl Replay {
    pub async fn new(job: &Job, home: &Path) -> Result<Self, String> {
        let file = crate::store::moment_file(home, &job.dir, job.task);
        let kept: Kept = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or("the game's moment was not kept")?;
        if kept.model.is_null() {
            return Err("the game's state cannot be compared, so a replay cannot be checked".into());
        }
        let work = Scratch::new()?;
        std::fs::write(work.0.join(INPUT), kept.log.to_string())
            .map_err(|e| format!("cannot write the inputs: {e}"))?;
        for (name, tree) in [("old", &job.baseline), ("new", &job.tree)] {
            materialize(job, tree, &work.0.join(name)).await?;
        }
        Ok(Self {
            work,
            kept,
            surface: job.surface,
        })
    }

    /// The recorded frame it is about.
    pub fn frame(&self) -> u64 {
        self.kept.frame
    }

    /// Two games paused there, of the old and the new code. Together: each
    /// replays the whole run, 5 minutes of it in about 40 s.
    pub async fn open(&self, functor: &Path) -> Result<[Game; 2], String> {
        let side = |name: &'static str, check| async move {
            let game = Game::replay(functor, &self.work.0.join(name), self, check).await;
            game.map_err(|e| format!("the {name} code: {e}"))
        };
        let (old, new) = tokio::try_join!(side("old", Some(&self.kept.model)), side("new", None))?;
        Ok([old, new])
    }
}

/// The before and after captures, or `None` when they are the same.
async fn pair(
    job: &Job,
    functor: &Path,
    home: &Path,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    // Holds the games' files until both are captured.
    let replay = Replay::new(job, home).await?;
    let [old, new] = replay.open(functor).await?;
    let (before, after) = tokio::try_join!(old.capture(), new.capture())?;
    compare(before, after)
}

/// Whether an error left the scene and its camera as drawn: one of the hooks
/// that run beside `draw`, under any role's name (`ui`, `Server.ui`, `serverUi`).
fn beside_the_scene(error: &str) -> bool {
    let entry = error.split([' ', ':']).next().unwrap_or_default().to_ascii_lowercase();
    ["ui", "webview", "soundscape"].iter().any(|hook| entry.ends_with(hook))
}

/// Both pictures if they differ. The old code may be failing there, its
/// error card what the change fixes, maybe over a stale frame's camera; a new
/// one that fails proves nothing.
fn compare(before: Side, after: Side) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    if let Some(error) = after.step_error {
        return Err(format!("the new code fails at that moment: {error}"));
    }
    let stale = before.step_error.is_some_and(|error| !beside_the_scene(&error));
    if !stale && before.camera != after.camera {
        return Err("the camera differs between the old and new code at that moment".into());
    }
    Ok((before.png != after.png).then_some((before.png, after.png)))
}

/// Snapshot `tree`'s project files as `dir`, with copies of the working
/// tree's ignored files (fetched assets): no snapshot holds them, and the
/// change cannot have changed them. Ignored directories (saves, build output)
/// are left out, so nothing a replay writes reaches the user's files.
async fn materialize(job: &Job, tree: &str, dir: &Path) -> Result<(), String> {
    job.git
        .export(tree, &job.project, dir)
        .await
        .map_err(|e| format!("cannot write its files: {e}"))?;
    let root = job.git.root();
    let prefix = project_prefix(&job.project);
    for path in job.git.ignored(&job.project).await? {
        let Some(rest) = path.strip_prefix(&prefix).filter(|r| !r.ends_with('/')) else {
            continue;
        };
        let copy = dir.join(rest);
        if let Some(parent) = copy.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::copy(root.join(&path), &copy).map_err(|e| format!("cannot copy {rest}: {e}"))?;
    }
    Ok(())
}

/// Why the session at `dir` ended, its paths relative to the project.
fn cause(tail: &VecDeque<String>, dir: &Path) -> String {
    let cause = crate::session::cause(tail).unwrap_or("it exited");
    cause.replace(&format!("{}/", dir.display()), "")
}

fn failed(tail: &VecDeque<String>, dir: &Path) -> String {
    let cause = cause(tail, dir);
    format!("the game did not load or replay: {cause}")
}

/// One side's capture, with the camera it was drawn from.
struct Side {
    png: Vec<u8>,
    camera: Value,
    /// The game was failing in it, so it may be stale.
    step_error: Option<String>,
}

/// A hidden session replayed to a moment; dropping it kills it.
pub(crate) struct Game {
    pub url: String,
    child: tokio::process::Child,
    /// Its last lines, for a failure.
    tail: Arc<Mutex<VecDeque<String>>>,
    dir: PathBuf,
}

impl Game {
    /// Runs the project at `dir`, replays `to`'s inputs and shows its frame,
    /// paused, at its surface's size or the session's own without one. With
    /// `check`, the game's state there must be that one: the replay
    /// reproduced the run.
    async fn replay(
        functor: &Path,
        dir: &Path,
        to: &Replay,
        check: Option<&Value>,
    ) -> Result<Self, String> {
        let (frame, steps) = (to.kept.frame, to.kept.log["newest"].as_u64().unwrap_or(0));
        // Nothing is sent: sockets' traffic stays in the session (`embedder`),
        // and requests fail.
        let mut child = tokio::process::Command::new(functor)
            .arg("-d")
            .arg(dir)
            .args(["run", "native", "--hidden", "--preview-presence", "1"])
            .args(["--net-transport", "embedder", "--offline"])
            .arg("--replay-input")
            .arg(to.work.0.join(INPUT))
            .args(["--debug-port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", functor.display()))?;
        let (line_tx, mut lines) = mpsc::unbounded_channel();
        crate::session::forward(child.stdout.take().expect("piped"), line_tx.clone());
        crate::session::forward(child.stderr.take().expect("piped"), line_tx);
        // Its last lines, for a failure.
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let push = |tail: &Mutex<VecDeque<String>>, line: String| {
            let mut tail = tail.lock().unwrap();
            if tail.len() == crate::session::TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line);
        };
        let url = loop {
            let Some(line) = lines.recv().await else {
                let _ = child.wait().await;
                return Err(failed(&tail.lock().unwrap(), dir));
            };
            let url = listening_url(&line);
            push(&tail, line);
            if let Some(url) = url {
                break url;
            }
        };
        let kept = tail.clone();
        let reader = tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                push(&kept, line);
            }
        });
        // Replayed: paused on the last step.
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                // Lines written just before the exit may still be in the pipes.
                let _ = tokio::time::timeout(crate::session::DRAIN_TIMEOUT, reader).await;
                return Err(failed(&tail.lock().unwrap(), dir));
            }
            if let Ok(polled) = poll_state(&url).await {
                let clock = polled.clock.unwrap_or_default();
                let newest = clock.recorded.map_or(0, |[_, newest]| newest);
                if clock.paused && polled.frame == steps && newest == steps {
                    break;
                }
            }
            tokio::time::sleep(POLL).await;
        }
        // The shell rebuilds sampled input from the events: it must be what
        // the game was given.
        let replayed = json_of(&request(&url, "GET", "/input-log", &[], "").await?)?;
        if !same_input(&replayed, &to.kept.log) {
            return Err("its replayed input differs from what the game was given".into());
        }
        if frame != steps {
            request(
                &url,
                "POST",
                "/seek",
                &[],
                &json!({ "frame": frame }).to_string(),
            )
            .await?;
        }
        let state = json_of(&request(&url, "GET", "/state", &[], "").await?)?;
        if state["frame"].as_u64() != Some(frame) {
            return Err(format!("it could not show frame {frame}"));
        }
        if check.is_some_and(|model| state["model"] != *model) {
            return Err(
                "replaying the recorded inputs did not reach the game's state at that \
                 moment (randomness, the clock or files can do that), so its paths could mislead"
                    .into(),
            );
        }
        if made_requests(&state) {
            return Err("it makes network requests, which a replay does not send".into());
        }
        if let Some([width, height]) = to.surface.map(capture_size) {
            let size = json!({ "width": width, "height": height }).to_string();
            request(&url, "POST", "/surface", &[], &size).await?;
        }
        Ok(Self {
            url,
            child,
            tail,
            dir: dir.to_path_buf(),
        })
    }

    /// Its picture with the predicted path drawn.
    async fn capture(&self) -> Result<Side, String> {
        let scene = json_of(&request(&self.url, "GET", "/scene", &[], "").await?)?;
        let extrapolate = json!({ "extrapolate": true }).to_string();
        request(&self.url, "POST", "/preview", &[], &extrapolate).await?;
        let (head, png) = request_bytes(&self.url, "POST", "/capture", &[], "").await?;
        Ok(Side {
            png,
            camera: scene["camera"].clone(),
            step_error: header(&head, crate::link::STEP_ERROR_HEADER).map(str::to_string),
        })
    }

    /// Why it ended, once it has.
    pub fn ended(&mut self) -> Option<String> {
        self.child.try_wait().ok()??;
        Some(cause(&self.tail.lock().unwrap(), &self.dir))
    }
}

/// Whether the steps the `replayed` game still holds (its last 15 s) were
/// given what `recorded`, the whole run, has for them.
fn same_input(replayed: &Value, recorded: &Value) -> bool {
    fn steps(log: &Value) -> Vec<(Option<u64>, &Value)> {
        let steps = log["steps"].as_array().into_iter().flatten();
        steps.map(|s| (s["frame"].as_u64(), &s["input"])).collect()
    }
    let (held, all) = (steps(replayed), steps(recorded));
    held.is_empty() == all.is_empty() && all.ends_with(&held)
}

/// `surface`, smaller in its shape where `/surface` would refuse it: a side
/// outside 64–4096.
fn capture_size(surface: [u32; 2]) -> [u32; 2] {
    let scale = (4096.0 / f64::from(surface[0].max(surface[1]))).min(1.0);
    surface.map(|side| ((f64::from(side) * scale).round() as u32).clamp(64, 4096))
}

/// A temporary directory, removed when dropped.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    /// Private (0700): it holds the project's files and recorded inputs.
    fn new() -> Result<Self, String> {
        let dir =
            std::env::temp_dir().join(format!("functor-paths-{}", uuid::Uuid::new_v4().simple()));
        crate::store::create_private_dir(&dir)
            .map_err(|e| format!("cannot make a work directory: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_take_the_games_size_or_its_shape_when_too_large() {
        assert_eq!(capture_size([1440, 861]), [1440, 861]);
        assert_eq!(capture_size([5120, 1440]), [4096, 1152]);
        assert_eq!(capture_size([5120, 40]), [4096, 64]);
    }

    #[test]
    fn a_failing_new_side_is_no_evidence_but_a_failing_old_one_is() {
        let side = |png: &str, error: Option<&str>| Side {
            png: png.into(),
            camera: png.into(),
            step_error: error.map(str::to_string),
        };
        let fixed = compare(side("card", Some("draw: no field")), side("scene", None));
        assert_eq!(fixed, Ok(Some((b"card".to_vec(), b"scene".to_vec()))));
        let broken = compare(side("scene", None), side("card", Some("draw: no field")));
        assert_eq!(broken, Err("the new code fails at that moment: draw: no field".into()));
        // Two healthy sides must share a camera.
        assert!(compare(side("a", None), side("b", None)).is_err());
        // So must one failing beside its scene, whose camera is current.
        for entry in ["ui at game.fun:4:2", "Server.webview", "serverSoundScape"] {
            let error = format!("{entry}: no field");
            assert!(compare(side("a", Some(&error)), side("b", None)).is_err(), "{entry}");
        }
    }

    /// Replayed for real: a change that fixes a failing `draw` is shown, its
    /// error card before; one that breaks it is withheld. The failing game
    /// still saves as a scene.
    #[tokio::test]
    #[ignore = "needs a GL display, and a built `functor` in FUNCTOR_BIN"]
    async fn a_fix_is_shown_and_a_break_is_withheld() {
        const GOOD: &str = "let init = { n: 0.0 }
let tick = (model, dt: float, tts: float) => { n: model.n + dt }
let draw = (model, tts: float) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 3.0, -6.0 - model.n), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
";
        let bad = GOOD.replace("Scene.cube()", "if model.n > 0.1 then model.gone else Scene.cube()");
        let functor = PathBuf::from(std::env::var_os("FUNCTOR_BIN").expect("FUNCTOR_BIN"));
        for (old, new) in [(bad.as_str(), GOOD), (GOOD, bad.as_str())] {
            let config = r#"{"language":"functor-lang","entry":"game.fun"}"#;
            let repo = crate::changes::tests::Repo::new(&[("a/functor.json", config), ("a/game.fun", old)]);
            let git = Arc::new(Git::open(&repo.root, &repo.home).unwrap());
            let baseline = git.snapshot().await.unwrap();
            let dir = repo.root.join("a");
            let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let url = format!("http://127.0.0.1:{port}");
            let mut played = tokio::process::Command::new(&functor)
                .arg("-d")
                .arg(&dir)
                .args(["run", "native", "--hidden", "--debug-port", &port.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let running = async {
                while !poll_state(&url).await.is_ok_and(|state| state.frame > 30) {
                    assert!(played.try_wait().unwrap().is_none(), "the game ended");
                    tokio::time::sleep(POLL).await;
                }
            };
            tokio::time::timeout(JOB_TIMEOUT, running).await.expect("the game runs");
            request(&url, "POST", "/time", &[], r#"{"type":"set","tts":1}"#).await.unwrap();
            let kept = crate::store::moment_file(&repo.home, &dir, 1);
            let moment = take_moment(&url, None, &kept).await;
            assert!(matches!(moment, Moment::Taken { .. }), "{moment:?}");
            let recorder = crate::scenes::Recorder::start(1, url.clone(), None, mpsc::unbounded_channel().0);
            let saved = recorder.save(url.clone(), repo.home.clone(), dir.clone(), "moment".into()).await;
            assert_eq!(saved, Ok(()));
            played.kill().await.unwrap();
            repo.write("a/game.fun", new);
            let tree = git.snapshot().await.unwrap();
            let project = "a".to_string();
            let job = Job { task: 1, git, dir, project, baseline, tree, surface: None };
            let taken = tokio::time::timeout(JOB_TIMEOUT, pair(&job, &functor, &repo.home)).await.unwrap();
            if new == GOOD {
                assert!(taken.unwrap().is_some(), "a fix is shown");
            } else {
                let reason = taken.unwrap_err();
                assert!(reason.starts_with("the new code fails at that moment: draw at "), "{reason}");
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failing_games_capture_keeps_its_error() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let game = Game {
            url: format!("http://{}", listener.local_addr().unwrap()),
            child: tokio::process::Command::new("sleep").arg("60").kill_on_drop(true).spawn().unwrap(),
            tail: Default::default(),
            dir: PathBuf::new(),
        };
        let serve = async {
            for (extra, body) in [
                ("", r#"{"camera":1}"#),
                ("", "ok"),
                ("X-Functor-Step-Error: draw: no field\r\n", "png"),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 1024]).await.unwrap();
                let reply = format!("HTTP/1.0 200 OK\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len());
                socket.write_all(reply.as_bytes()).await.unwrap();
                socket.shutdown().await.unwrap();
            }
        };
        let both = async { tokio::join!(game.capture(), serve) };
        let (side, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), both).await.unwrap();
        let side = side.unwrap();
        assert_eq!((side.png, side.camera), (b"png".to_vec(), json!(1)));
        assert_eq!(side.step_error.as_deref(), Some("draw: no field"));
    }

    #[test]
    fn a_run_sampled_for_only_some_steps_has_no_moment() {
        let log = |inputs: [Value; 3]| json!({"steps": inputs.map(|input| json!({"input": input}))});
        assert!(!part_sampled(&log([json!({}), json!({}), json!({})])));
        assert!(!part_sampled(&log([Value::Null, Value::Null, Value::Null])));
        assert!(part_sampled(&log([json!({}), Value::Null, Value::Null])), "dropped");
        assert!(part_sampled(&log([Value::Null, json!({}), json!({})])), "taken up");
    }

    #[test]
    fn a_long_replay_is_checked_by_the_steps_it_still_holds() {
        let log = |keys: &[&str]| {
            let steps = keys.iter().map(|k| json!({"frame": k.as_bytes()[0], "input": k}));
            json!({"steps": steps.collect::<Vec<_>>()})
        };
        let run = log(&["a", "b", "c"]);
        assert!(same_input(&run, &run));
        assert!(same_input(&log(&["b", "c"]), &run));
        assert!(!same_input(&log(&["a", "b"]), &run));
        assert!(!same_input(&run, &log(&["b", "c"])));
        assert!(!same_input(&log(&[]), &run));
        assert!(same_input(&log(&[]), &log(&[])));
    }

    #[test]
    fn only_its_own_names_are_captures() {
        let id = "0123456789abcdef0123456789abcdef";
        assert!(is_name(&format!("{id}-before.png")));
        assert!(is_name(&format!("{id}-after.png")));
        for bad in [
            "../x-before.png".to_string(),
            format!("{id}-side.png"),
            format!("{id}x-after.png"),
            format!("../{}-after.png", &id[3..]),
            "-before.png".to_string(),
        ] {
            assert!(!is_name(&bad), "{bad}");
        }
    }
}
