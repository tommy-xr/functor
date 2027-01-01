//! Random play-testing (`functor test --play`): play a game headlessly from
//! `init` with seeded random input, and a host that misbehaves, until its
//! `invariant` fails or an entry point raises an error, then shrink what did
//! it.
//!
//! It drives the embedded (web + Quest) producer as a shell does, one fixed
//! step at a time, drawing now and then. A run depends on the project's files,
//! its seed, its input and its faults alone: the clock, `Effect.random` and
//! saves are the run's own, jobs finish on the next step, and HTTP requests
//! never leave the machine: each fails, or gets the answer its [`Fault`] names.
//!
//! The shells' outbound queues (audio, HTTP, preloads) are process-wide, so
//! only one run may be in progress at a time.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::asset::pipelines::HeightmapData;
use crate::failure_caption::FailureDetails;
use crate::failure_gif::frames_shown;
use crate::functor_lang_game_embedded::{FunctorLangEmbeddedGame, NativePlatform};
use crate::functor_lang_prelude::{EffectRunner, EffectValue, FakeEffects, RealEffects};
use crate::functor_lang_producer::EntryRole;
use crate::game_clock::FIXED_DT;
use crate::net::{ConnCommand, NetCommand};
use crate::protocol::GameProducer;
use crate::input::{apply_key_transition_to_snapshot, apply_mouse_transition_to_snapshot};
use crate::timetravel::fuzz::{catch_panic, keys_read, mentions, Rng};
use crate::{Frame, FrameTime, GameClock, InputEdges, InputSnapshot, Key, MouseButton};

/// Steps per game: 30 seconds of play.
pub const STEPS: u32 = 1800;

/// Replays shortening one failure may take.
const SHRINK_RUNS: usize = 400;

/// The pointer's surface, as a shell reports it.
const SURFACE: (u32, u32) = (1280, 720);

/// Steps between draws, which cost far more than the logic. An error only
/// `draw` raises is found if it lasts this long.
const DRAW_EVERY: u32 = 10;

/// Steps until a sound the game waits on (`Effect.playThen`) finishes.
const SOUND_STEPS: u32 = 30;

/// A game to play, and the input it reads.
pub struct Game {
    /// Entry FIRST, then siblings, as `(file name, source)`.
    sources: Vec<(String, String)>,
    role: EntryRole,
    pub keys: Vec<Key>,
    pub buttons: Vec<MouseButton>,
    pub pointer: bool,
    pub wheel: bool,
    pub has_invariant: bool,
    /// Of the sources: tells whether they were edited since.
    pub fingerprint: u64,
    /// Terrain decoded so far, by path: every run needs the same.
    heightmaps: Mutex<HashMap<String, Arc<HeightmapData>>>,
}

impl Game {
    /// Load the program once to find what it reads: the keys and mouse
    /// buttons its source names (all of them if it names none).
    pub fn load(sources: Vec<(String, String)>, role: EntryRole) -> Result<Game, String> {
        let game = FunctorLangEmbeddedGame::create_for_role(
            sources.clone(),
            role.clone(),
            Box::new(NativePlatform),
        )?;
        let hooks = game.fuzz_hooks();
        let all: String = sources.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        let samples_mouse = game.samples_input() && mentions(&all, "mouse");
        let mut buttons = Vec::new();
        if hooks.mouse_button || samples_mouse {
            let known = &MouseButton::ALL[1..];
            let named = |b: &MouseButton| b.ctor_tag().is_some_and(|tag| mentions(&all, &tag));
            buttons = known.iter().copied().filter(named).collect();
            if buttons.is_empty() {
                buttons = known.to_vec();
            }
        }
        let mut hasher = DefaultHasher::new();
        sources.hash(&mut hasher);
        Ok(Game {
            fingerprint: hasher.finish(),
            keys: keys_read(&game, &all),
            buttons,
            pointer: hooks.mouse_move || samples_mouse,
            wheel: hooks.mouse_wheel,
            has_invariant: game.has_invariant(),
            sources,
            role,
            heightmaps: Mutex::default(),
        })
    }

    fn heightmap(&self, path: &str) -> Result<Arc<HeightmapData>, String> {
        let mut decoded = self.heightmaps.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(data) = decoded.get(path) {
            return Ok(data.clone());
        }
        let reader = crate::storage::project_reader().ok_or("no project to read from")?;
        let bytes = reader
            .read(path)
            .map_err(|_| format!("cannot play-test without the heightmap `{path}`: not a readable project file"))?;
        let data = Arc::new(HeightmapData::decode(&bytes));
        decoded.insert(path.to_string(), data.clone());
        Ok(data)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Input {
    Key(Key),
    Button(MouseButton),
    Pointer { x: i32, y: i32 },
    Wheel(i32),
}

/// One thing the player does: `input` from step `at` (the first is 1), held
/// for `hold` steps (1 for a pointer move or a wheel notch).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Act {
    pub at: u32,
    pub hold: u32,
    pub input: Input,
}

impl Act {
    fn covers(&self, step: u32) -> bool {
        (self.at..self.at + self.hold).contains(&step)
    }
}

impl fmt::Display for Act {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "step {}: ", self.at)?;
        let held = match self.input {
            Input::Key(key) => format!("{key:?}"),
            Input::Button(button) => format!("the {button:?} mouse button"),
            Input::Pointer { x, y } => return write!(f, "move the mouse to {x}, {y}"),
            Input::Wheel(delta) => return write!(f, "turn the mouse wheel {delta}"),
        };
        match self.hold {
            1 => write!(f, "tap {held}"),
            n => write!(f, "hold {held} for {n} steps"),
        }
    }
}

/// How one HTTP request goes wrong. A request without one fails on the next
/// step.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    /// Which request, from 1, in the order the game sends them: unlike a
    /// step, this holds while the input is shortened.
    pub request: u32,
    /// Steps the answer comes after the next one.
    pub late: u32,
    pub answer: Answer,
}

/// An answer any shell's host can give, plainest first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    /// No response: a transport failure.
    Failure,
    /// An error status, with the HTML page a proxy sends.
    Status(u16),
    /// A 200 with no body.
    Empty,
    /// A 200 whose body is not the game's data: [`GARBLED`].
    Garbled,
}

/// The error statuses drawn, plainest first.
const STATUSES: [u16; 8] = [500, 404, 400, 401, 403, 429, 502, 503];

/// A sign-in page put in the way, with a byte that wasn't UTF-8.
const GARBLED: &str = "<html><body>Sign in to continue \u{FFFD}</body></html>";

impl Fault {
    /// `requests`: [`Failure::requests`], to say what was asked for.
    pub fn describe(&self, requests: &[String]) -> String {
        let n = self.request;
        let ordinal = match (n % 10, n % 100) {
            (1, tens) if tens != 11 => "st",
            (2, tens) if tens != 12 => "nd",
            (3, tens) if tens != 13 => "rd",
            _ => "th",
        };
        let asked = requests.get(n as usize - 1).map(|r| format!(" ({r})")).unwrap_or_default();
        let answer = match self.answer {
            Answer::Failure => "fails".to_string(),
            Answer::Status(status) => format!("answers {status}"),
            Answer::Empty => "answers 200 with an empty body".to_string(),
            Answer::Garbled => "answers 200 with a garbled body".to_string(),
        };
        let late = match self.late {
            0 => String::new(),
            1 => ", 1 step late".to_string(),
            n => format!(", {n} steps late"),
        };
        format!("the {n}{ordinal} HTTP request{asked}: {answer}{late}")
    }
}

/// What went wrong, and what counts as the same thing going wrong again.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The part of `invariant` found false, or the hook's own failure.
    Invariant(String),
    /// An entry point raised an error at `path:line:col`, or, where that is
    /// unknown, with this message.
    Error { entry: String, at: String },
    /// The engine panicked.
    Panic(String),
}

#[derive(Clone, Debug)]
pub struct Failure {
    /// The step it happened in; 0 is the first frame, before time passes.
    pub step: u32,
    pub kind: Kind,
    pub message: String,
    /// The HTTP requests sent by then, in order: `GET https://…`, the
    /// URL as [`shown_url`] cuts it.
    pub requests: Vec<String>,
    /// Only the faults reached before the failure.
    pub host: HostFaults,
}

/// A failure, and the input and faults that reach it.
#[derive(Clone, Debug)]
pub struct Found {
    /// Which game failed, from 1.
    pub game: u64,
    pub failure: Failure,
    pub acts: Vec<Act>,
    /// By rising [`Fault::request`].
    pub faults: Vec<Fault>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HostFaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_load: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_preload: Option<LatePreload>,
    /// One-based across live File.load, Job.run and Nav.path jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_job: Option<u64>,
    /// One-based across connection and listener attempts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_connection: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionTiming>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionTiming {
    /// Count attempts as for `refused_connection`.
    pub attempt: u64,
    /// Extra steps before the connection opens.
    pub late: u32,
    /// Steps to stay open. Zero keeps the connection up.
    pub disconnect_after: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatePreload {
    /// Only preloadThen has a callback. Count those from one.
    pub request: u64,
    /// Extra steps beyond the usual next-step delivery.
    pub late: u32,
}

/// Use the oldest version that can play every fault in this file.
fn replay_version(faults: &[Fault], host: HostFaults) -> u32 {
    if host.connection.is_some() {
        7
    } else if host.refused_connection.is_some() {
        6
    } else if host.failed_job.is_some() {
        5
    } else if host.late_preload.is_some() {
        4
    } else if host.missing_load.is_some() {
        3
    } else if faults.is_empty() {
        1
    } else {
        2
    }
}

/// A failure's file (`functor test --play --replay`): what [`play`] needs to
/// reach it again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    version: u32,
    /// Which game failed, which also seeds its randomness.
    pub game: u64,
    /// The step it failed in.
    pub step: u32,
    /// What failed, for the reader.
    pub failure: String,
    /// [`Game::fingerprint`] when it failed: only its GIF needs the same game.
    #[serde(default)]
    pub fingerprint: u64,
    pub acts: Vec<Act>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faults: Vec<Fault>,
    #[serde(flatten)]
    pub host: HostFaults,
}

impl Replay {
    pub fn new(fingerprint: u64, found: &Found) -> Replay {
        Replay {
            version: replay_version(&found.faults, found.failure.host),
            game: found.game,
            step: found.failure.step,
            failure: found.failure.message.clone(),
            fingerprint,
            acts: found.acts.clone(),
            faults: found.faults.clone(),
            host: found.failure.host,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("plain data") + "\n"
    }

    pub fn parse(text: &str) -> Result<Replay, String> {
        let replay: Replay = serde_json::from_str(text).map_err(|e| format!("not a play-test replay: {e}"))?;
        if replay.host.missing_load == Some(0) {
            return Err("missing_load counts from 1".into());
        }
        if replay.host.refused_connection == Some(0) {
            return Err("refused_connection counts from 1".into());
        }
        if let Some(conn) = replay.host.connection {
            if conn.attempt == 0 || replay.host.refused_connection == Some(conn.attempt) {
                return Err("connection needs a positive attempt that isn't refused".into());
            }
            if conn.late > STEPS || conn.disconnect_after > STEPS {
                return Err(format!("connection delays cannot exceed {STEPS} steps"));
            }
        }
        if replay.host.failed_job == Some(0) {
            return Err("failed_job counts from 1".into());
        }
        if let Some(delay) = replay.host.late_preload {
            if delay.request == 0 || !(1..=STEPS).contains(&delay.late) {
                return Err(format!("late_preload needs a request from 1 and a delay of 1 to {STEPS} steps"));
            }
        }
        let expected = replay_version(&replay.faults, replay.host);
        if replay.version != expected {
            return Err(format!("these replay faults require version {expected}, got {}", replay.version));
        }
        // A step the game never plays would be dropped without a word.
        let played = |a: &Act| a.at >= 1 && a.hold >= 1 && a.at <= STEPS && a.hold <= STEPS + 1 - a.at;
        if let Some(act) = replay.acts.iter().find(|a| !played(a)) {
            return Err(format!("`{act}`: a game's steps run from 1 to {STEPS}"));
        }
        let mut last = 0;
        for Fault { request, late, answer } in &replay.faults {
            if *request <= last {
                return Err(format!("fault for request {request}: they count up from 1"));
            }
            last = *request;
            if *late > STEPS {
                return Err(format!("fault for request {request}: {late} steps late, but a game has {STEPS}"));
            }
            if matches!(answer, Answer::Status(status) if !(400..600).contains(status)) {
                return Err(format!("fault for request {request}: an error status is 400 to 599"));
            }
        }
        Ok(replay)
    }
}

/// Play up to `games` games of [`STEPS`] steps, stopping at the first failure,
/// its input and faults as played ([`shrink`] shortens them).
pub fn search(game: &Game, games: u64) -> Result<Option<Found>, String> {
    for n in 1..=games {
        let acts = random_acts(game, n);
        let faults = random_faults(n);
        // After game one, miss load 1, delay preload 1, miss load 2, and so on.
        let host = HostFaults {
            refused_connection: (n > 1).then_some(n - 1),
            // Try a late open and a dropped peer on each successive endpoint.
            connection: (n >= 4).then(|| ConnectionTiming {
                attempt: n / 2 - 1,
                late: if n % 2 == 0 { 30 } else { 0 },
                disconnect_after: if n % 2 == 0 { 0 } else { 30 },
            }),
            // Exercise the first two saves and preloads before adding worker failures.
            failed_job: (n > 5).then(|| n - 5),
            missing_load: (n % 2 == 0).then_some(n / 2),
            late_preload: (n > 1 && n % 2 == 1).then_some(LatePreload { request: n / 2, late: 30 }),
        };
        if let Some(failure) = play(game, n, &acts, &faults, host, STEPS)? {
            return Ok(Some(Found { game: n, failure, acts, faults }));
        }
    }
    Ok(None)
}

/// Game `seed`'s input. Each game leaves out some of the keys, so that one
/// key which resets or ends the game doesn't cut every game short.
fn random_acts(game: &Game, seed: u64) -> Vec<Act> {
    let mut rng = Rng::new(seed);
    let mut held: Vec<Input> = game.keys.iter().map(|k| Input::Key(*k)).collect();
    held.extend(game.buttons.iter().map(|b| Input::Button(*b)));
    let picked: Vec<Input> = held.iter().copied().filter(|_| rng.chance(0.7)).collect();
    if !picked.is_empty() {
        held = picked;
    }
    let (pointer, wheel) = (game.pointer as u64, game.wheel as u64);
    let choices = held.len() as u64 + pointer + wheel;
    let mut acts: Vec<Act> = Vec::new();
    let mut at = 1;
    while choices > 0 && at <= STEPS {
        let pick = rng.below(choices);
        let input = match held.get(pick as usize) {
            Some(input) => *input,
            None if pick == held.len() as u64 && game.pointer => Input::Pointer {
                x: rng.below(SURFACE.0 as u64) as i32,
                y: rng.below(SURFACE.1 as u64) as i32,
            },
            None => Input::Wheel(if rng.chance(0.5) { 1 } else { -1 }),
        };
        // Mostly taps, and some long holds.
        let longest = match input {
            Input::Pointer { .. } | Input::Wheel(_) => 1,
            _ if rng.chance(0.7) => 6,
            _ => 90,
        };
        let hold = 1 + rng.below(longest) as u32;
        // A key still down (or just up) has nothing to press.
        if !acts.iter().any(|a| a.input == input && at <= a.at + a.hold) {
            acts.push(Act { at, hold, input });
        }
        // Mostly quick, with some pauses.
        let longest = if rng.chance(0.8) { 12 } else { 90 };
        at += 1 + rng.below(longest) as u32;
    }
    acts
}

/// Game `seed`'s faults, for as many requests as it has steps. Drawn apart
/// from its input, which is the same whether or not it sends any.
fn random_faults(seed: u64) -> Vec<Fault> {
    let mut rng = Rng::new(!seed);
    let mut faults = Vec::new();
    for request in 1..=STEPS {
        let answer = match rng.below(4) {
            0 => Answer::Failure,
            1 => Answer::Status(STATUSES[rng.below(STATUSES.len() as u64) as usize]),
            2 => Answer::Empty,
            _ => Answer::Garbled,
        };
        // Half on time; the rest mostly behind a request or two sent soon
        // after, and some by up to ten seconds.
        let longest = if rng.chance(0.7) { 30 } else { 600 };
        let late = if rng.chance(0.5) { 0 } else { 1 + rng.below(longest) as u32 };
        if (answer, late) != (Answer::Failure, 0) {
            faults.push(Fault { request, late, answer });
        }
    }
    faults
}

/// The run's own world: a clock that follows the game's, seeded randomness,
/// and saves in memory.
struct PlayEffects {
    now: Rc<Cell<f64>>,
    random: RealEffects,
    saves: FakeEffects,
    progress: Arc<Mutex<Progress>>,
    loads: u64,
    missing_load: Option<u64>,
}

impl EffectRunner for PlayEffects {
    fn now(&mut self) -> f64 {
        self.now.get()
    }
    fn random(&mut self) -> f64 {
        self.random.random()
    }
    fn raycast(&mut self, origin: [f32; 3], dir: [f32; 3], max_dist: f32) -> EffectValue {
        self.random.raycast(origin, dir, max_dist)
    }
    fn save(&mut self, slot: &str, payload: &EffectValue) -> Result<(), String> {
        self.saves.save(slot, payload)
    }
    fn load(&mut self, slot: &str) -> EffectValue {
        self.loads += 1;
        if self.missing_load == Some(self.loads) {
            self.progress.lock().expect("this thread's own").host.missing_load = self.missing_load;
            return crate::functor_lang_prelude::save_slot_value(None);
        }
        self.saves.load(slot)
    }
}

/// How far a run got, kept outside it for when it panics.
#[derive(Default)]
struct Progress {
    step: u32,
    /// [`Failure::requests`].
    requests: Vec<String>,
    host: HostFaults,
    preloads: u64,
    connection_attempts: u64,
    last_connection_id: i32,
}

/// Play `acts` and `faults` for up to `steps` steps on a fresh thread, whose
/// thread-locals (the physics world, memo tables) start clean. The first
/// failure, if any; `Err` if the program or its terrain doesn't load.
pub fn play(game: &Game, seed: u64, acts: &[Act], faults: &[Fault], host: HostFaults, steps: u32) -> Result<Option<Failure>, String> {
    let progress = Arc::<Mutex<Progress>>::default();
    let failed = on_own_thread(|| Player::new(game, seed, host, progress.clone())?.play(acts, faults, steps, &progress))?
        .unwrap_or_else(|panic| {
            let message = format!("the engine panicked: {panic}");
            Ok(Some((Kind::Panic(panic), message)))
        })?;
    let progress = Arc::into_inner(progress).expect("player dropped");
    let Progress { step, requests, host, .. } = progress.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(failed.map(|(kind, message)| Failure { step, kind, message, requests, host }))
}

/// `run`'s result on a fresh thread, or its panic; `Err` if none can start.
fn on_own_thread<T: Send>(run: impl FnOnce() -> T + Send) -> Result<Result<T, String>, String> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            // Deep game programs recurse further than the default 2 MiB.
            .stack_size(64 << 20)
            .spawn_scoped(scope, || {
                // One failing input is replayed many times over.
                let _mute = functor_lang::suppress_trace();
                catch_panic(run)
            })
            .map_err(|e| format!("cannot start a play-test: {e}"))?;
        Ok(thread.join().expect("the run thread catches its panics"))
    })
}

/// What a failure's GIF shows.
#[derive(Clone, Debug)]
pub struct Picture {
    /// The step that failed.
    pub step: u32,
    pub heading: String,
    pub message: String,
    pub details: FailureDetails,
    /// Every third step's frame up to the failure, oldest first: the last two
    /// seconds. At least one.
    pub frames: Vec<(Frame, FrameTime)>,
}

/// Play `acts` and `faults` again to their failure, for its picture; `None`
/// if they don't fail.
pub fn picture(game: &Game, seed: u64, acts: &[Act], faults: &[Fault], host: HostFaults) -> Result<Option<Picture>, String> {
    let progress = Arc::<Mutex<Progress>>::default();
    on_own_thread(|| {
        let mut player = Player::new(game, seed, host, progress.clone())?;
        let Some((kind, message)) = player.play(acts, faults, STEPS, &progress)? else { return Ok(None) };
        let step = progress.lock().expect("this thread's own").step;
        player.picture(step, kind, message).map(Some)
    })?
    .unwrap_or_else(|panic| Err(format!("the engine panicked: {panic}")))
}

/// Something the game waits on.
enum Completion {
    Sound(u64),
    Preload(u64),
    Http(u64, Answer),
    Refused(String, i32),
    Connected(String, Option<i32>, ConnectionTiming),
    Disconnected(String, i32),
}

struct Player<'a> {
    source: &'a Game,
    game: FunctorLangEmbeddedGame,
    clock: GameClock,
    now: Rc<Cell<f64>>,
    jobs: Rc<crate::jobs::FakeJobs>,
    jobs_seen: u64,
    host: HostFaults,
    /// Completions, and the step each arrives in.
    due: Vec<(u32, Completion)>,
    input: InputSnapshot,
    edges: InputEdges,
    /// What the physics bridge holds only weakly.
    terrain: Vec<Arc<HeightmapData>>,
}

impl<'a> Player<'a> {
    fn new(game: &'a Game, seed: u64, host: HostFaults, progress: Arc<Mutex<Progress>>) -> Result<Player<'a>, String> {
        // An earlier run's leftovers.
        drain_outbound();
        let mut producer = FunctorLangEmbeddedGame::create_for_role(
            game.sources.clone(),
            game.role.clone(),
            Box::new(NativePlatform),
        )?;
        let now = Rc::new(Cell::new(0.0));
        producer.set_effect_runner(Box::new(PlayEffects {
            now: now.clone(),
            random: RealEffects::seeded(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            saves: FakeEffects::new(0.0, vec![0.0]),
            progress,
            loads: 0,
            missing_load: host.missing_load,
        }));
        let jobs = Rc::new(crate::jobs::FakeJobs::default());
        producer.job_port().set_dispatch(jobs.clone());
        // Assets never load headlessly: report them ready, so that a game
        // gets past its loading screen.
        producer.push_asset_progress(crate::asset::AssetProgress {
            loaded: 1,
            total: 1,
            failed: Vec::new(),
        });
        let mut input = InputSnapshot::default();
        (input.mouse.surface_width, input.mouse.surface_height) = SURFACE;
        Ok(Player {
            source: game,
            game: producer,
            clock: GameClock::new(None),
            now,
            jobs,
            jobs_seen: 0,
            host,
            due: Vec::new(),
            input,
            edges: InputEdges::default(),
            terrain: Vec::new(),
        })
    }

    /// The first failure, if any, in the step `progress` stopped at.
    fn play(
        &mut self,
        acts: &[Act],
        faults: &[Fault],
        steps: u32,
        progress: &Mutex<Progress>,
    ) -> Result<Option<(Kind, String)>, String> {
        // A shell's bootstrap: a zero-delta first frame.
        self.tick(0.0);
        for step in 0..=steps {
            progress.lock().expect("this thread's own").step = step;
            if step > 0 {
                self.deliver(step, progress);
                self.feed(acts, step);
                self.tick(FIXED_DT);
            }
            // A failed step isn't drawn: `draw`'s own error could hide its.
            if step % DRAW_EVERY == 0 && self.failure().is_none() {
                self.game.render(FrameTime { dts: 0.0, tts: self.clock.current_tts() });
            }
            if let Some(failure) = self.failure() {
                return Ok(Some(failure));
            }
            self.collect(step, faults, &mut progress.lock().expect("this thread's own"));
            self.load_terrain()?;
        }
        Ok(None)
    }

    /// The recorded steps up to the failure in `step`, which just ended the run.
    fn picture(&mut self, step: u32, kind: Kind, message: String) -> Result<Picture, String> {
        let (oldest, newest) = self.game.scene_frame_range().unwrap_or_default();
        let mut picks = frames_shown(newest, oldest);
        picks.reverse();
        let recorded = self.game.recorded_frames(&picks);
        // Scene frame 0 is step 1.
        let mut last = recorded.first().map_or(0, |(frame, ..)| *frame as u32 + 1);
        let mut frames: Vec<_> = recorded.into_iter().rev().map(|(_, frame, time)| (frame, time)).collect();
        if frames.is_empty() {
            // No recorded step can be drawn: the last frame that was, or the
            // first, drawn now, if `init` failed.
            if self.game.last_drawn().is_none() {
                self.game.render(FrameTime { dts: 0.0, tts: self.clock.current_tts() });
            }
            let (frame, tts) = self.game.last_drawn().ok_or("`draw` never drew a frame")?;
            last = (tts / FIXED_DT).round() as u32;
            frames.push((frame.clone(), FrameTime { dts: 0.0, tts }));
        }
        let (what, details) = match kind {
            Kind::Invariant(_) => ("INVARIANT FAILED", self.game.failure_details(newest)),
            _ => ("ERROR", FailureDetails::default()),
        };
        // An error can come before its step is recorded, or from drawing it.
        let shown = if last == step { String::new() } else { format!(" (STEP {last} SHOWN)") };
        Ok(Picture {
            step,
            heading: format!("{what} AT STEP {step}{shown}"),
            message,
            details,
            frames,
        })
    }

    /// Give physics the heightmaps it asked for, for the next step on.
    fn load_terrain(&mut self) -> Result<(), String> {
        for source in crate::terrain::take_heightmap_requests() {
            if crate::terrain::hydrated_heightmap(&source).is_none() {
                let data = self.source.heightmap(&source.locator)?;
                crate::terrain::publish_heightmap(&source, data.clone());
                self.terrain.push(data);
            }
        }
        Ok(())
    }

    /// The clock's fixed steps for `delta`: one, or a zero-delta first.
    fn tick(&mut self, delta: f32) {
        for ft in self.clock.fixed_frames(delta) {
            // An arbitrary date, moving with the game.
            self.now.set(1_700_000_000.0 + ft.tts as f64);
            if self.game.samples_input() {
                let mut sample = self.input.clone();
                std::mem::take(&mut self.edges).apply_to(&mut sample);
                self.game.sampled_input(&sample);
            }
            // A new step forgets the errors raised since the last one (by an
            // HTTP answer's `update`, say), so stop at them first.
            if self.failure().is_some() {
                return;
            }
            self.game.tick(ft);
        }
    }

    /// Send the changes between the last step's input and this one's:
    /// releases, then presses.
    fn feed(&mut self, acts: &[Act], step: u32) {
        for is_down in [false, true] {
            for act in acts.iter().filter(|a| a.at == step || a.at + a.hold == step) {
                let down = acts.iter().any(|a| a.input == act.input && a.covers(step));
                if down != is_down {
                    continue;
                }
                match act.input {
                    Input::Key(key) => {
                        if apply_key_transition_to_snapshot(&mut self.input, &mut self.edges, key, is_down, true) {
                            self.game.key_event(key as i32, is_down);
                        }
                    }
                    Input::Button(button) => {
                        if apply_mouse_transition_to_snapshot(&mut self.input, &mut self.edges, button, is_down, true) {
                            self.game.mouse_button(button as i32, is_down);
                        }
                    }
                    _ if act.at != step => {}
                    Input::Pointer { x, y } => {
                        (self.input.mouse.x, self.input.mouse.y) = (x, y);
                        self.game.mouse_move(x, y);
                    }
                    Input::Wheel(delta) => self.game.mouse_wheel(delta),
                }
            }
        }
    }

    /// Finish the jobs dispatched before this step, and what else is due.
    fn deliver(&mut self, step: u32, progress: &Mutex<Progress>) {
        self.jobs.finish_held(|| {
            self.jobs_seen += 1;
            if self.host.failed_job != Some(self.jobs_seen) {
                return None;
            }
            progress.lock().expect("this thread's own").host.failed_job = self.host.failed_job;
            Some(crate::jobs::JobError::Failed("simulated worker failure".into()))
        });
        let (due, later) = std::mem::take(&mut self.due).into_iter().partition(|(at, _)| *at <= step);
        self.due = later;
        let due: Vec<(u32, Completion)> = due;
        for (_, completion) in due {
            match completion {
                Completion::Sound(token) => self.game.audio_push_finished(token as i32),
                Completion::Preload(token) => self.game.preload_push_settled(token),
                Completion::Refused(key, id) => {
                    let message = if id == 0 { "simulated bind failure" } else { "simulated connection refusal" };
                    self.game.net_push_conn_error(key, id, message.into());
                }
                Completion::Connected(key, client, timing) => {
                    let mut progress = progress.lock().expect("this thread's own");
                    // A listener assigns an ID only when the peer arrives.
                    let id = client.unwrap_or_else(|| {
                        progress.last_connection_id += 1;
                        progress.last_connection_id
                    });
                    progress.host.connection = Some(ConnectionTiming { disconnect_after: 0, ..timing });
                    drop(progress);
                    if timing.disconnect_after > 0 {
                        self.due.push((step + timing.disconnect_after, Completion::Disconnected(key.clone(), id)));
                    }
                    self.game.net_push_connected(key, id);
                }
                Completion::Disconnected(key, id) => {
                    progress.lock().expect("this thread's own").host.connection = self.host.connection;
                    self.game.net_push_disconnected(key, id);
                }
                Completion::Http(token, answer) => {
                    let token = token as i32;
                    match answer {
                        Answer::Failure => {
                            self.game.net_push_http_error(token, "play-testing runs offline".to_string())
                        }
                        Answer::Status(status) => {
                            let page = format!("<html><body><h1>Error {status}</h1></body></html>");
                            self.game.net_push_http_response(token, status as i32, page)
                        }
                        Answer::Empty => self.game.net_push_http_response(token, 200, String::new()),
                        Answer::Garbled => self.game.net_push_http_response(token, 200, GARBLED.to_string()),
                    }
                }
            }
        }
    }

    /// Take what the game sent out in this step, adding to its `requests`.
    fn collect(&mut self, step: u32, faults: &[Fault], progress: &mut Progress) {
        let (sent, http, connections) = drain_outbound();
        self.due.extend(sent.into_iter().map(|c| match c {
            Completion::Sound(_) => (step + SOUND_STEPS, c),
            Completion::Preload(_) => {
                progress.preloads += 1;
                let delay = self.host.late_preload.filter(|d| d.request == progress.preloads);
                if delay.is_some() {
                    progress.host.late_preload = delay;
                }
                (step + 1 + delay.map_or(0, |d| d.late), c)
            }
            _ => unreachable!("networking is collected separately"),
        }));
        // As on native, each client attempt gets an ID. A failed bind uses zero.
        for command in connections {
            let (key, client) = match command {
                ConnCommand::Connect { key, .. } => {
                    progress.last_connection_id += 1;
                    (key, Some(progress.last_connection_id))
                }
                ConnCommand::Listen { key, .. } => (key, None),
                ConnCommand::CloseKey { key } => {
                    // A later subscription can reuse this key. Discard stale events.
                    self.due.retain(|(_, event)| !matches!(event,
                        Completion::Connected(k, ..) | Completion::Disconnected(k, _) |
                        Completion::Refused(k, _) if k == &key));
                    continue;
                }
                // The game producer closes subscriptions by key. No peer handles sends.
                ConnCommand::CloseConn { .. } | ConnCommand::Send { .. } => continue,
            };
            progress.connection_attempts += 1;
            if self.host.refused_connection == Some(progress.connection_attempts) {
                progress.host.refused_connection = self.host.refused_connection;
                self.due.push((step + 1, Completion::Refused(key, client.unwrap_or(0))));
            } else if let Some(timing) = self.host.connection.filter(|c| c.attempt == progress.connection_attempts) {
                self.due.push((step + 1 + timing.late, Completion::Connected(key, client, timing)));
            }
        }
        let requests = &mut progress.requests;
        for NetCommand::HttpRequest { token, method, url, .. } in http {
            requests.push(format!("{} {}", method.as_str(), shown_url(&url)));
            let fault = faults.iter().find(|f| f.request as usize == requests.len());
            let (late, answer) = fault.map_or((0, Answer::Failure), |f| (f.late, f.answer));
            self.due.push((step + 1 + late, Completion::Http(token, answer)));
        }
    }

    fn failure(&self) -> Option<(Kind, String)> {
        if let Some(error) = self.game.step_errors().and_then(|e| e.failing_error().cloned()) {
            let at = if error.at.is_empty() { String::new() } else { format!(" at {}", error.at) };
            let message = format!("`{}` raised an error{at}: {}", error.entry, error.message);
            let at = if error.at.is_empty() { error.message } else { error.at };
            return Some((Kind::Error { entry: error.entry, at }, message));
        }
        let violation = self.game.invariant_violation()?;
        let report = violation.message.trim_start_matches("[functor-lang] ").to_string();
        Some(match self.game.invariant_condition() {
            None => (Kind::Invariant(report.clone()), report),
            Some((condition, sides)) => {
                let condition = condition.split_whitespace().collect::<Vec<_>>().join(" ");
                let sides = sides.as_ref().map(|s| format!(" ({s})")).unwrap_or_default();
                let message = format!("{report}\n  false: {condition}{sides}");
                (Kind::Invariant(condition), message)
            }
        })
    }
}

/// `url` without what may be secret, since reports end up in CI logs: all up
/// to the last `@` (credentials), and all after `?` or `#`.
fn shown_url(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let more = if end < url.len() { "…" } else { "" };
    let address = match url[..end].rsplit_once('@') {
        Some((_, rest)) => format!("…@{rest}"),
        None => url[..end].to_string(),
    };
    format!("{address}{}{more}", url[end..].get(..1).unwrap_or_default())
}

/// Empty the queues a shell would perform, keeping network commands separate.
fn drain_outbound() -> (Vec<Completion>, Vec<NetCommand>, Vec<ConnCommand>) {
    let mut sent = Vec::new();
    for command in crate::audio::drain_commands() {
        let crate::audio::AudioCommand::PlayOneShot { token, .. } = command;
        sent.extend(token.map(Completion::Sound));
    }
    for command in crate::asset::preload::drain_commands() {
        sent.extend(command.token.map(Completion::Preload));
    }
    // Haptics and the microphone never answer.
    crate::haptics::take();
    crate::microphone::drain_commands();
    (sent, crate::net::drain_commands(), crate::net::drain_conn_commands())
}

/// The simplest input and faults found that still fail the same way, no later:
/// fewer faults, sooner and plainer, then fewer acts, then shorter holds, then
/// shorter waits, until none helps.
pub fn shrink(game: &Game, mut found: Found) -> Found {
    // Runs so far, and how many the passes under way may reach.
    let (runs, limit) = (Cell::new(0), Cell::new(SHRINK_RUNS));
    // Adopt `candidate` if it still fails. Presses are joined before the
    // replay, since joining can reorder releases: what is kept is what failed.
    let mut attempt = |found: &mut Found, mut candidate: Found| {
        candidate.cut();
        if runs.get() >= limit.get() || (candidate.acts == found.acts
            && candidate.faults == found.faults && candidate.failure.host == found.failure.host) {
            return false;
        }
        runs.set(runs.get() + 1);
        match play(game, found.game, &candidate.acts, &candidate.faults, candidate.failure.host, found.failure.step) {
            Ok(Some(f)) if f.kind == found.failure.kind => {
                candidate.failure = f;
                candidate.cut();
                *found = candidate;
                true
            }
            // `Err`: it reached terrain that can't be read.
            _ => false,
        }
    };
    found.cut();
    // An accepted candidate may drop acts and faults past an earlier failure,
    // so each index is checked again.
    loop {
        let before = (found.acts.clone(), found.faults.clone(), found.failure.host);
        if found.failure.host.connection.is_some() {
            let mut candidate = found.clone();
            candidate.failure.host.connection = None;
            attempt(&mut found, candidate);
        }
        // Try keeping the peer up, then shorter lifetimes and earlier opens.
        for lifetime in [true, false] {
            let Some(conn) = found.failure.host.connection else { break };
            let mut less = if lifetime { conn.disconnect_after } else { conn.late };
            while less > 0 {
                let Some(mut conn) = found.failure.host.connection else { break };
                let delay = if lifetime { &mut conn.disconnect_after } else { &mut conn.late };
                *delay = delay.saturating_sub(less);
                let mut candidate = found.clone();
                candidate.failure.host.connection = Some(conn);
                attempt(&mut found, candidate);
                less /= 2;
            }
        }
        if found.failure.host.refused_connection.is_some() {
            let mut candidate = found.clone();
            candidate.failure.host.refused_connection = None;
            attempt(&mut found, candidate);
        }
        if found.failure.host.failed_job.is_some() {
            let mut candidate = found.clone();
            candidate.failure.host.failed_job = None;
            attempt(&mut found, candidate);
        }
        if found.failure.host.missing_load.is_some() {
            let mut candidate = found.clone();
            candidate.failure.host.missing_load = None;
            attempt(&mut found, candidate);
        }
        if let Some(delay) = found.failure.host.late_preload {
            let mut less = delay.late;
            while less > 0 {
                let Some(mut delay) = found.failure.host.late_preload else { break };
                let mut candidate = found.clone();
                delay.late = delay.late.saturating_sub(less);
                candidate.failure.host.late_preload = (delay.late > 0).then_some(delay);
                attempt(&mut found, candidate);
                less /= 2;
            }
        }
        // Many faults must leave runs for the input.
        limit.set(runs.get() + (SHRINK_RUNS - runs.get()) / 2);
        drop_chunks(&mut found, |f| &mut f.faults, &mut attempt);
        let mut i = 0;
        while i < found.faults.len() && runs.get() < limit.get() {
            // Of an earlier request, which needs less input to reach.
            let last = if i == 0 { 0 } else { found.faults[i - 1].request };
            let mut less = found.faults[i].request - last - 1;
            while less > 0 && i < found.faults.len() {
                let mut candidate = found.clone();
                candidate.faults[i..].iter_mut().for_each(|f| f.request -= less);
                if attempt(&mut found, candidate) {
                    break;
                }
                less /= 2;
            }
            let mut less = found.faults.get(i).map_or(0, |f| f.late);
            while less > 0 && found.faults.get(i).is_some_and(|f| f.late >= less) {
                let mut candidate = found.clone();
                candidate.faults[i].late -= less;
                attempt(&mut found, candidate);
                less /= 2;
            }
            for answer in [Answer::Failure, Answer::Status(STATUSES[0]), Answer::Status(STATUSES[1]), Answer::Empty] {
                // No plainer one is left; a status is plainer than an empty 200.
                let done = |f: &Fault| f.answer == answer || matches!((f.answer, answer), (Answer::Status(_), Answer::Empty));
                if found.faults.get(i).is_none_or(done) {
                    break;
                }
                let mut candidate = found.clone();
                candidate.faults[i].answer = answer;
                if attempt(&mut found, candidate) {
                    break;
                }
            }
            i += 1;
        }
        limit.set(SHRINK_RUNS);
        drop_chunks(&mut found, |f| &mut f.acts, &mut attempt);
        let mut i = 0;
        while i < found.acts.len() {
            let mut hold = 1;
            while i < found.acts.len() && hold < found.acts[i].hold {
                let mut candidate = found.clone();
                candidate.acts[i].hold = hold;
                if attempt(&mut found, candidate) {
                    break;
                }
                hold *= 2;
            }
            i += 1;
        }
        let mut i = 0;
        while i < found.acts.len() {
            let start = if i == 0 { 1 } else { found.acts[i - 1].at };
            let mut earlier = found.acts[i].at - start;
            while i < found.acts.len() && earlier > 0 {
                let mut candidate = found.clone();
                candidate.acts[i..].iter_mut().for_each(|a| a.at -= earlier);
                if attempt(&mut found, candidate) {
                    break;
                }
                earlier /= 2;
            }
            i += 1;
        }
        if found.acts == before.0 && found.faults == before.1 && found.failure.host == before.2 {
            return found;
        }
    }
}

/// Drop runs of `list` that `attempt` finds aren't needed: all of it, then
/// halves, down to single items.
fn drop_chunks<T>(
    found: &mut Found,
    list: fn(&mut Found) -> &mut Vec<T>,
    attempt: &mut impl FnMut(&mut Found, Found) -> bool,
) {
    let mut chunk = list(found).len();
    while chunk > 0 {
        let mut i = 0;
        while i < list(found).len() {
            let mut candidate = found.clone();
            let items = list(&mut candidate);
            items.drain(i..(i + chunk).min(items.len()));
            if !attempt(found, candidate) {
                i += chunk;
            }
        }
        chunk /= 2;
    }
}

impl Found {
    /// Leave out what comes after the failure: later input, and faults of
    /// requests not sent by then.
    fn cut(&mut self) {
        self.acts = cut(std::mem::take(&mut self.acts), self.failure.step);
        self.faults.retain(|f| f.request as usize <= self.failure.requests.len());
    }
}

/// `acts` as far as the failing step, since nothing later matters, with
/// presses that touch or overlap joined: the game saw one.
fn cut(mut acts: Vec<Act>, step: u32) -> Vec<Act> {
    acts.retain(|a| a.at <= step);
    for act in &mut acts {
        act.hold = act.hold.min(step + 1 - act.at);
    }
    let mut joined: Vec<Act> = Vec::new();
    for act in acts {
        let held = matches!(act.input, Input::Key(_) | Input::Button(_));
        let touching = |a: &&mut Act| held && a.input == act.input && act.at <= a.at + a.hold;
        match joined.iter_mut().rev().find(touching) {
            Some(earlier) => earlier.hold = earlier.hold.max(act.at + act.hold - earlier.at),
            None => joined.push(act),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_presses_read_as_the_one_the_game_saw() {
        let tap = |at, hold, key| Act { at, hold, input: Input::Key(key) };
        let acts = vec![tap(1, 3, Key::D), tap(2, 1, Key::A), tap(4, 2, Key::D), tap(7, 9, Key::D), tap(12, 1, Key::A)];
        assert_eq!(cut(acts, 10), [tap(1, 5, Key::D), tap(2, 1, Key::A), tap(7, 4, Key::D)]);
    }

    #[test]
    fn a_replay_file_keeps_every_kind_of_input() {
        let act = |at, input| Act { at, hold: 1, input };
        let acts = vec![
            act(1, Input::Key(Key::Space)),
            act(2, Input::Button(MouseButton::Left)),
            act(3, Input::Pointer { x: -4, y: 5 }),
            act(3, Input::Wheel(-1)),
        ];
        let failure = Failure { step: 3, kind: Kind::Panic(String::new()), message: "broke".to_string(), requests: vec![], host: HostFaults::default() };
        let replay = Replay::new(u64::MAX, &Found { game: 7, failure, acts, faults: vec![] });
        let text = replay.to_json();
        assert_eq!(Replay::parse(&text), Ok(replay));
        for (from, to) in [("\"version\": 1", "\"version\": 2"), ("\"at\": 1", "\"at\": 0"), ("\"at\": 1", "\"at\": 9999"), ("\"hold\": 1", "\"hold\": 1800"), ("Space", "Spice")] {
            assert!(text.contains(from));
            assert!(Replay::parse(&text.replace(from, to)).is_err(), "{to}");
        }
    }

    #[test]
    fn a_replay_file_with_faults_is_version_2() {
        let v1 = r#"{ "version": 1, "game": 7, "step": 3, "failure": "broke", "acts": [] }"#;
        assert_eq!(Replay::parse(v1).expect("an older file").faults, []);
        let faults = [Answer::Failure, Answer::Status(503), Answer::Empty, Answer::Garbled];
        let faults = (1..).zip(faults).map(|(request, answer)| Fault { request, late: 90, answer }).collect();
        let failure = Failure { step: 3, kind: Kind::Panic(String::new()), message: "broke".to_string(), requests: vec![], host: HostFaults::default() };
        let replay = Replay::new(0, &Found { game: 7, failure, acts: vec![], faults });
        let text = replay.to_json();
        assert_eq!(Replay::parse(&text), Ok(replay));
        for (from, to, why) in [
            // A reader of version 1 would ignore them.
            ("\"version\": 2", "\"version\": 1", "version 2"),
            ("\"version\": 2", "\"version\": 3", "version 2"),
            ("\"faults\"", "\"fautls\"", "version 1"),
            ("\"late\"", "\"after\"", "after"),
            ("\"request\": 1", "\"request\": 0", "count up from 1"),
            ("\"request\": 2", "\"request\": 1", "count up from 1"),
            ("\"late\": 90", "\"late\": 9999", "9999 steps late"),
            ("503", "200", "400 to 599"),
            ("garbled", "scrambled", "scrambled"),
        ] {
            assert!(text.contains(from), "{from}: {text}");
            let error = Replay::parse(&text.replacen(from, to, 1)).expect_err(to);
            assert!(error.contains(why), "{to}: {error}");
        }
    }

    #[test]
    fn a_reported_url_keeps_no_secrets() {
        for (url, shown) in [
            ("https://a.example/level/2", "https://a.example/level/2"),
            ("https://a.example/s?token=secret#top", "https://a.example/s?…"),
            ("https://a.example?token=a@b/c", "https://a.example?…"),
            ("https://me:p@ss@a.example:8080/x#secret", "…@a.example:8080/x#…"),
            ("//me:pass@a.example/x", "…@a.example/x"),
            ("https:/me:pass@a.example/x", "…@a.example/x"),
            ("https://é.example/ü", "https://é.example/ü"),
            ("", ""),
        ] {
            assert_eq!(shown_url(url), shown);
        }
    }

    #[test]
    fn a_fault_reads_as_a_sentence() {
        let asked = ["GET https://a.example/scores".to_string()];
        for (request, late, answer, said) in [
            (1, 0, Answer::Empty, "the 1st HTTP request (GET https://a.example/scores): answers 200 with an empty body"),
            (2, 1, Answer::Status(503), "the 2nd HTTP request: answers 503, 1 step late"),
            (13, 90, Answer::Failure, "the 13th HTTP request: fails, 90 steps late"),
            (23, 0, Answer::Garbled, "the 23rd HTTP request: answers 200 with a garbled body"),
        ] {
            assert_eq!(Fault { request, late, answer }.describe(&asked), said);
        }
    }
}
