//! Random play-testing (`functor test --play`): play a game headlessly from
//! `init` with seeded random input until its `invariant` fails or an entry
//! point raises an error, then shrink the input that did it.
//!
//! It drives the embedded (web + Quest) producer as a shell does, one fixed
//! step at a time, drawing now and then. A run depends on the project's files,
//! its seed and its input alone: the clock, `Effect.random` and saves are the
//! run's own, jobs finish on the next step, and HTTP requests fail instead of
//! leaving the machine.
//!
//! The shells' outbound queues (audio, HTTP, preloads) are process-wide, so
//! only one run may be in progress at a time.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::asset::pipelines::HeightmapData;
use crate::failure_caption::FailureDetails;
use crate::failure_gif::frames_shown;
use crate::functor_lang_game_embedded::{FunctorLangEmbeddedGame, NativePlatform};
use crate::functor_lang_prelude::{EffectRunner, EffectValue, FakeEffects, RealEffects};
use crate::functor_lang_producer::EntryRole;
use crate::game_clock::FIXED_DT;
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
}

/// A failure and the input that reaches it.
#[derive(Clone, Debug)]
pub struct Found {
    /// Which game failed, from 1.
    pub game: u64,
    pub failure: Failure,
    pub acts: Vec<Act>,
}

/// [`Replay::version`]: raised when an older file would play differently.
const REPLAY_VERSION: u32 = 1;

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
}

impl Replay {
    pub fn new(fingerprint: u64, found: &Found) -> Replay {
        Replay {
            version: REPLAY_VERSION,
            game: found.game,
            step: found.failure.step,
            failure: found.failure.message.clone(),
            fingerprint,
            acts: found.acts.clone(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("plain data") + "\n"
    }

    pub fn parse(text: &str) -> Result<Replay, String> {
        let replay: Replay = serde_json::from_str(text).map_err(|e| format!("not a play-test replay: {e}"))?;
        if replay.version != REPLAY_VERSION {
            return Err(format!("replay version {} is not {REPLAY_VERSION}", replay.version));
        }
        // A step the game never plays would be dropped without a word.
        let played = |a: &Act| a.at >= 1 && a.hold >= 1 && a.at <= STEPS && a.hold <= STEPS + 1 - a.at;
        if let Some(act) = replay.acts.iter().find(|a| !played(a)) {
            return Err(format!("`{act}`: a game's steps run from 1 to {STEPS}"));
        }
        Ok(replay)
    }
}

/// Play up to `games` games of [`STEPS`] steps, stopping at the first failure,
/// its input as played ([`shrink`] shortens it).
pub fn search(game: &Game, games: u64) -> Result<Option<Found>, String> {
    for n in 1..=games {
        let acts = random_acts(game, n);
        if let Some(failure) = play(game, n, &acts, STEPS)? {
            return Ok(Some(Found { game: n, failure, acts }));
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

/// The run's own world: a clock that follows the game's, seeded randomness,
/// and saves in memory.
struct PlayEffects {
    now: Rc<Cell<f64>>,
    random: RealEffects,
    saves: FakeEffects,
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
        self.saves.load(slot)
    }
}

/// Play `acts` for up to `steps` steps on a fresh thread, whose thread-locals
/// (the physics world, memo tables) start clean. The first failure, if any;
/// `Err` if the program or its terrain doesn't load.
pub fn play(game: &Game, seed: u64, acts: &[Act], steps: u32) -> Result<Option<Failure>, String> {
    let step = AtomicU32::new(0);
    on_own_thread(|| Player::new(game, seed)?.play(acts, steps, &step))?.unwrap_or_else(|panic| {
        let message = format!("the engine panicked: {panic}");
        Ok(Some(Failure { step: step.load(Ordering::Relaxed), kind: Kind::Panic(panic), message }))
    })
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

/// Play `acts` again to their failure, for its picture; `None` if they don't
/// fail.
pub fn picture(game: &Game, seed: u64, acts: &[Act]) -> Result<Option<Picture>, String> {
    let step = AtomicU32::new(0);
    on_own_thread(|| {
        let mut player = Player::new(game, seed)?;
        let Some(failure) = player.play(acts, STEPS, &step)? else { return Ok(None) };
        player.picture(failure).map(Some)
    })?
    .unwrap_or_else(|panic| Err(format!("the engine panicked: {panic}")))
}

/// Something the game waits on.
enum Completion {
    Sound(u64),
    Preload(u64),
    Http(u64),
}

struct Player<'a> {
    source: &'a Game,
    game: FunctorLangEmbeddedGame,
    clock: GameClock,
    now: Rc<Cell<f64>>,
    jobs: Rc<crate::jobs::FakeJobs>,
    /// Completions, and the step each arrives in.
    due: Vec<(u32, Completion)>,
    input: InputSnapshot,
    edges: InputEdges,
    /// What the physics bridge holds only weakly.
    terrain: Vec<Arc<HeightmapData>>,
}

impl<'a> Player<'a> {
    fn new(game: &'a Game, seed: u64) -> Result<Player<'a>, String> {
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
            due: Vec::new(),
            input,
            edges: InputEdges::default(),
            terrain: Vec::new(),
        })
    }

    /// `at` follows the step being played.
    fn play(&mut self, acts: &[Act], steps: u32, at: &AtomicU32) -> Result<Option<Failure>, String> {
        // A shell's bootstrap: a zero-delta first frame.
        self.tick(0.0);
        for step in 0..=steps {
            at.store(step, Ordering::Relaxed);
            if step > 0 {
                self.deliver(step);
                self.feed(acts, step);
                self.tick(FIXED_DT);
            }
            // A failed step isn't drawn: `draw`'s own error could hide its.
            if step % DRAW_EVERY == 0 && self.failure().is_none() {
                self.game.render(FrameTime { dts: 0.0, tts: self.clock.current_tts() });
            }
            if let Some((kind, message)) = self.failure() {
                return Ok(Some(Failure { step, kind, message }));
            }
            self.collect(step);
            self.load_terrain()?;
        }
        Ok(None)
    }

    /// The recorded steps up to `failure`, which just ended the run.
    fn picture(&mut self, failure: Failure) -> Result<Picture, String> {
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
        let (what, details) = match failure.kind {
            Kind::Invariant(_) => ("INVARIANT FAILED", self.game.failure_details(newest)),
            _ => ("ERROR", FailureDetails::default()),
        };
        // An error can come before its step is recorded, or from drawing it.
        let shown = if last == failure.step { String::new() } else { format!(" (STEP {last} SHOWN)") };
        Ok(Picture {
            step: failure.step,
            heading: format!("{what} AT STEP {}{shown}", failure.step),
            message: failure.message,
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
    fn deliver(&mut self, step: u32) {
        for ticket in self.jobs.held() {
            self.jobs.complete(ticket);
        }
        let (due, later) = std::mem::take(&mut self.due).into_iter().partition(|(at, _)| *at <= step);
        self.due = later;
        let due: Vec<(u32, Completion)> = due;
        for (_, completion) in due {
            match completion {
                Completion::Sound(token) => self.game.audio_push_finished(token as i32),
                Completion::Preload(token) => self.game.preload_push_settled(token),
                Completion::Http(token) => self
                    .game
                    .net_push_http_error(token as i32, "play-testing runs offline".to_string()),
            }
        }
    }

    /// Take what the game sent out in this step.
    fn collect(&mut self, step: u32) {
        let sent = drain_outbound();
        self.due.extend(sent.into_iter().map(|c| match c {
            Completion::Sound(_) => (step + SOUND_STEPS, c),
            _ => (step + 1, c),
        }));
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

/// Empty the queues a shell would perform: what the game waits on.
fn drain_outbound() -> Vec<Completion> {
    let mut sent = Vec::new();
    for command in crate::audio::drain_commands() {
        let crate::audio::AudioCommand::PlayOneShot { token, .. } = command;
        sent.extend(token.map(Completion::Sound));
    }
    for command in crate::asset::preload::drain_commands() {
        sent.extend(command.token.map(Completion::Preload));
    }
    for command in crate::net::drain_commands() {
        let crate::net::NetCommand::HttpRequest { token, .. } = command;
        sent.push(Completion::Http(token));
    }
    // Connections, haptics and the microphone never answer.
    crate::net::drain_conn_commands();
    crate::haptics::take();
    crate::microphone::drain_commands();
    sent
}

/// The simplest input found that still fails the same way, no later: fewer
/// acts, then shorter holds, then shorter waits, until none helps.
pub fn shrink(game: &Game, found: Found) -> Found {
    let Found { game: seed, mut failure, mut acts } = found;
    let mut runs = 0;
    // Adopt `candidate` if it still fails. Presses are joined before the
    // replay, since joining can reorder releases: what is kept is what failed.
    let mut attempt = |acts: &mut Vec<Act>, failure: &mut Failure, candidate: Vec<Act>| {
        let candidate = cut(candidate, failure.step);
        if runs == SHRINK_RUNS || candidate == *acts {
            return false;
        }
        runs += 1;
        match play(game, seed, &candidate, failure.step) {
            Ok(Some(f)) if f.kind == failure.kind => {
                *acts = cut(candidate, f.step);
                *failure = f;
                true
            }
            // `Err`: it reached terrain that can't be read.
            _ => false,
        }
    };
    acts = cut(acts, failure.step);
    loop {
        let before = acts.clone();
        let mut chunk = acts.len();
        while chunk > 0 {
            let mut i = 0;
            while i < acts.len() {
                let mut candidate = acts.clone();
                candidate.drain(i..(i + chunk).min(acts.len()));
                if !attempt(&mut acts, &mut failure, candidate) {
                    i += chunk;
                }
            }
            chunk /= 2;
        }
        // An accepted candidate may drop acts past an earlier failure.
        let mut i = 0;
        while i < acts.len() {
            let mut hold = 1;
            while i < acts.len() && hold < acts[i].hold {
                let mut candidate = acts.clone();
                candidate[i].hold = hold;
                if attempt(&mut acts, &mut failure, candidate) {
                    break;
                }
                hold *= 2;
            }
            i += 1;
        }
        let mut i = 0;
        while i < acts.len() {
            let start = if i == 0 { 1 } else { acts[i - 1].at };
            let mut earlier = acts[i].at - start;
            while i < acts.len() && earlier > 0 {
                let mut candidate = acts.clone();
                candidate[i..].iter_mut().for_each(|a| a.at -= earlier);
                if attempt(&mut acts, &mut failure, candidate) {
                    break;
                }
                earlier /= 2;
            }
            i += 1;
        }
        if acts == before {
            return Found { game: seed, failure, acts };
        }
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
        let failure = Failure { step: 3, kind: Kind::Panic(String::new()), message: "broke".to_string() };
        let replay = Replay::new(u64::MAX, &Found { game: 7, failure, acts });
        let text = replay.to_json();
        assert_eq!(Replay::parse(&text), Ok(replay));
        for (from, to) in [("\"version\": 1", "\"version\": 2"), ("\"at\": 1", "\"at\": 0"), ("\"at\": 1", "\"at\": 9999"), ("\"hold\": 1", "\"hold\": 1800"), ("Space", "Spice")] {
            assert!(text.contains(from));
            assert!(Replay::parse(&text.replace(from, to)).is_err(), "{to}");
        }
    }
}
