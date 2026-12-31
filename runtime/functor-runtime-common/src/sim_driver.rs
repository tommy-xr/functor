//! The shell's one handle on the game producer.
//!
//! Every producer call goes through [`SimDriver`] as an ordered message:
//! `post` (and the named input methods) for fire-and-forget input and events,
//! `call` for queries that need an answer, and [`SimDriver::frame`] for the
//! per-frame [`SimSnapshot`] the render half consumes. The shell keeps the
//! clock and the fixed-step decomposition, so the producer sees the same call
//! stream however it is driven.
//!
//! Inline (the default) the producer runs on the shell's thread. With
//! `--pipelined` it runs on a sim thread: calls queue in order, and each
//! frame's snapshot lands in a single-slot mailbox the render side takes from,
//! so the sim draws frame N while the shell renders N-1. The shell takes
//! exactly frame N-1 (or N in lockstep), never whichever happens to be ready,
//! and the sim waits for the slot to empty, so when feedback derived from a
//! rendered frame (asset progress, preload settlement, terrain hydration)
//! reaches the sim does not depend on thread timing. The shell runs lockstep
//! while that feedback is active, so it lands on the same step as inline.

use std::sync::{mpsc, Arc, Condvar, Mutex, Weak};
use std::time::Instant;

use crate::asset::pipelines::HeightmapData;
use crate::asset::preload::PreloadCommand;
use crate::asset::AssetProgress;
use crate::audio::{AudioCommand, AudioScene};
use crate::net::{ConnCommand, NetCommand};
use crate::physics::DebugLine;
use crate::runtime_settings::{GameConfig, GameSettings};
use crate::terrain::TerrainSource;
use crate::ui::{UiEvent, View};
use crate::{Frame, FrameTime, InputSnapshot};

use crate::protocol::GameProducer as Game;

/// What the shell wants back from one [`SimDriver::frame`] beyond the frame
/// itself. Optional parts cost producer work, so the shell asks only for what
/// it will show.
pub struct FrameRequest {
    pub time: FrameTime,
    /// The presentation sub-step ([`crate::GameClock::alpha`]) `draw` sees.
    pub alpha: f32,
    /// The clock stands still: a function profile ends.
    pub paused: bool,
    pub ui: bool,
    pub webview: bool,
    pub audio_scene: bool,
    pub physics_lines: bool,
    /// False under the embedder transport: connection commands stay queued
    /// for the debug server's `GET /net/outbound`.
    pub conn_commands: bool,
}

/// Producer capabilities the shell routes input by. Read from the latest
/// snapshot, so a hot reload that adds or removes a hook takes effect one
/// frame later.
#[derive(Clone, Copy, Default)]
pub struct SimCaps {
    pub samples_input: bool,
    pub uses_captured_mouse_input: bool,
    /// `config`'s `Xr.floorLocked`: the desktop XR emulator stands its head
    /// above the floor.
    pub xr_floor_locked: bool,
}

/// Everything the render half needs from one sim frame: the drawn frame, the
/// effects it queued, and the timeline/capability reads the shell's chrome
/// shows. Plain data; nothing here points back into the producer.
pub struct SimSnapshot {
    /// The [`SimDriver::frame`] request this answers.
    pub seq: u64,
    /// Producer time spent since the previous snapshot, this frame included.
    pub sim_ns: u64,
    /// The timed parts of `sim_ns`, and physics counters.
    pub stages: crate::frame_telemetry::SimStages,
    /// The time the frame was drawn at, which render-time animation samples.
    pub time: FrameTime,
    pub frame: Arc<Frame>,
    pub ui: View,
    pub webview_html: Option<String>,
    pub audio_commands: Vec<AudioCommand>,
    /// Controller pulses queued since the last snapshot, one per hand.
    pub haptics: crate::haptics::HapticFrame,
    pub audio_scene: Option<AudioScene>,
    pub net_commands: Vec<NetCommand>,
    pub conn_commands: Vec<ConnCommand>,
    /// `Sub.microphone` start/stop/cancel, for the shell's [`crate::microphone::MicHost`].
    pub mic_commands: Vec<crate::microphone::MicCommand>,
    pub preload_commands: Vec<PreloadCommand>,
    /// Heightmaps physics asked for, for the shell's asset driver.
    pub terrain_requests: Vec<TerrainSource>,
    /// Some requested heightmap is not yet hydrated on the producer's thread.
    pub terrain_pending: bool,
    /// The physics world has a `Physics.fusedRoom` body: fuse the room and
    /// hand it over ([`FusedRoomMirror`]).
    pub wants_fused_room: bool,
    pub physics_lines: Vec<DebugLine>,
    pub scene_frame: Option<u64>,
    pub scene_range: Option<(u64, u64)>,
    pub program_revision: u64,
    pub timeline_generation: u64,
    pub caps: SimCaps,
    /// The game's latest `settings(model)`, applied by the shell on change.
    pub settings: Option<GameSettings>,
    /// The game's launch-time `config`.
    pub config: Option<GameConfig>,
    /// While the game's steps fail, the error that began it: the shell's
    /// error card ([`crate::step_errors::lines`]).
    pub step_error: Option<crate::step_errors::StepError>,
    /// [`Game::invariant_failures`], for the shell's pause.
    pub invariant_failures: u64,
}

/// The producer, run either on the calling thread or on its own sim thread.
pub struct SimDriver {
    mode: Mode,
    /// Frames requested so far; each snapshot carries its request's number.
    posted: u64,
    /// The newest snapshot handed to the shell.
    consumed: u64,
    /// Producer time since the last snapshot (inline; the sim thread keeps
    /// its own).
    busy_ns: u64,
    /// Time the shell blocked on the sim thread since the last
    /// [`Self::take_wait_ns`].
    wait_ns: u64,
}

enum Mode {
    Inline(Box<dyn Game>),
    Threaded(Worker),
}

struct Worker {
    jobs: Option<mpsc::Sender<Job>>,
    mailbox: Arc<Mailbox>,
    thread: Option<std::thread::JoinHandle<()>>,
}

enum Job {
    Call(Box<dyn FnOnce(&mut dyn Game) + Send>),
    Frame(FrameRequest, u64),
}

const SIM_EXITED: &str = "[sim] the producer thread exited";

impl SimDriver {
    /// Drive `game` on the calling thread.
    pub fn inline(game: Box<dyn Game>) -> Self {
        Self::with_mode(Mode::Inline(game))
    }

    /// Create the producer on a new sim thread and drive it there. The
    /// producer never leaves that thread, so it need not be `Send`.
    pub fn spawn(make_game: impl FnOnce() -> Box<dyn Game> + Send + 'static) -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        let mailbox = Arc::new(Mailbox::default());
        let sim_mailbox = mailbox.clone();
        let thread = std::thread::Builder::new()
            .name("functor-sim".to_string())
            // The interpreter recurses; match the main thread's stack so the
            // same programs run in both modes.
            .stack_size(8 << 20)
            .spawn(move || run_worker(make_game(), rx, &sim_mailbox))
            .expect("spawn the sim thread");
        Self::with_mode(Mode::Threaded(Worker {
            jobs: Some(jobs),
            mailbox,
            thread: Some(thread),
        }))
    }

    fn with_mode(mode: Mode) -> Self {
        Self {
            mode,
            posted: 0,
            consumed: 0,
            busy_ns: 0,
            wait_ns: 0,
        }
    }

    pub fn is_threaded(&self) -> bool {
        matches!(self.mode, Mode::Threaded(_))
    }

    /// Queue a call; it runs after everything queued before it.
    pub fn post(&mut self, f: impl FnOnce(&mut dyn Game) + Send + 'static) {
        match &mut self.mode {
            Mode::Inline(game) => {
                let started = Instant::now();
                f(&mut **game);
                self.busy_ns += elapsed_ns(started);
            }
            Mode::Threaded(worker) => worker.send(Job::Call(Box::new(f))),
        }
    }

    /// Run a call after everything queued before it and return its result.
    pub fn call<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut dyn Game) -> R + Send + 'static,
    ) -> R {
        match &mut self.mode {
            Mode::Inline(game) => {
                let started = Instant::now();
                let result = f(&mut **game);
                self.busy_ns += elapsed_ns(started);
                result
            }
            Mode::Threaded(worker) => {
                let (tx, rx) = mpsc::sync_channel(1);
                worker.send(Job::Call(Box::new(move |g| {
                    let _ = tx.send(f(g));
                })));
                let started = Instant::now();
                let result = rx.recv().expect(SIM_EXITED);
                self.wait_ns += elapsed_ns(started);
                result
            }
        }
    }

    pub fn caps(&mut self) -> SimCaps {
        self.call(|g| caps(g))
    }

    /// Request this frame's snapshot and return the one the shell renders.
    ///
    /// Inline, that is this frame's. On the sim thread it is exactly the
    /// previous frame's (the sim draws frame N while the shell renders N-1),
    /// or this frame's under `lockstep`, with any skipped snapshot's effects
    /// folded in. `None` means nothing new: the shell re-renders what it has,
    /// which happens once each time lockstep ends.
    pub fn frame(&mut self, req: FrameRequest, lockstep: bool) -> Option<SimSnapshot> {
        self.posted += 1;
        let seq = self.posted;
        let snapshot = match &mut self.mode {
            Mode::Inline(game) => {
                let started = Instant::now();
                let mut snapshot = snapshot(&mut **game, req, false);
                snapshot.seq = seq;
                snapshot.sim_ns = std::mem::take(&mut self.busy_ns) + elapsed_ns(started);
                Some(snapshot)
            }
            Mode::Threaded(worker) => {
                worker.send(Job::Frame(req, seq));
                let need = if lockstep { seq } else { (seq - 1).max(1) };
                (need > self.consumed).then(|| {
                    let started = Instant::now();
                    let thread = worker.thread.as_ref();
                    let mut snapshot = worker.mailbox.take(thread);
                    while snapshot.seq < need {
                        let mut newer = worker.mailbox.take(thread);
                        newer.absorb_older(snapshot);
                        snapshot = newer;
                    }
                    self.wait_ns += elapsed_ns(started);
                    snapshot
                })
            }
        };
        if let Some(snapshot) = &snapshot {
            self.consumed = snapshot.seq;
        }
        snapshot
    }

    /// The number of the frame last requested with [`Self::frame`].
    pub fn posted(&self) -> u64 {
        self.posted
    }

    /// Preloads queued since the last snapshot, read where the shell drives
    /// them. Inline this includes those queued by input after the last
    /// render; on the sim thread they ride the next snapshot instead.
    pub fn drain_preloads(&mut self) -> Vec<PreloadCommand> {
        if self.is_threaded() {
            return Vec::new();
        }
        self.call(|g| parse_drain(&g.preload_drain_commands(), "preload"))
    }

    /// Take the one-shots of everything queued before now, a frame in flight
    /// on the sim thread included: later snapshots carry only later ones.
    pub fn take_one_shots(&mut self) -> Vec<AudioCommand> {
        let queued = self.call(|g| parse_drain(&g.audio_drain_commands(), "audio"));
        let mut one_shots = Vec::new();
        if let Mode::Threaded(worker) = &self.mode {
            // The call ran after the frame in flight, so that is published.
            if let Some(snapshot) = &mut worker.mailbox.slot.lock().unwrap().snapshot {
                one_shots.append(&mut snapshot.audio_commands);
            }
        }
        one_shots.extend(queued);
        one_shots
    }

    /// On project replacement, discard the old game's queued asset work.
    /// Leave the new game's physics prime on the producer for queue_terrain_requests.
    pub fn discard_project_asset_commands(&mut self) {
        self.call(|g| { g.preload_drain_commands(); });
        if let Mode::Threaded(worker) = &self.mode {
            // The call waited for any in-flight frame to publish its snapshot.
            if let Some(snapshot) = &mut worker.mailbox.slot.lock().unwrap().snapshot {
                snapshot.preload_commands.clear();
                snapshot.terrain_requests.clear();
            }
        }
    }

    /// Take the heightmap requests the producer made outside a frame (the
    /// physics prime at load) and queue them for the shell's asset driver.
    pub fn queue_terrain_requests(&mut self, scene_context: &crate::SceneContext) {
        scene_context.queue_terrain_requests(
            self.call(|_| crate::terrain::take_heightmap_requests()),
        );
    }

    pub fn take_wait_ns(&mut self) -> u64 {
        std::mem::take(&mut self.wait_ns)
    }

    /// Drop the producer and wait time counted so far, so calls made between
    /// frames (an idle session's polls) do not count toward the next frame.
    /// The sim thread's own count is kept.
    pub fn forget_busy(&mut self) {
        self.busy_ns = 0;
        self.wait_ns = 0;
    }

    pub fn key_event(&mut self, code: i32, is_down: bool) {
        self.post(move |g| g.key_event(code, is_down));
    }

    pub fn mouse_move(&mut self, x: i32, y: i32) {
        self.post(move |g| g.mouse_move(x, y));
    }

    pub fn mouse_wheel(&mut self, delta: i32) {
        self.post(move |g| g.mouse_wheel(delta));
    }

    pub fn mouse_button(&mut self, button: i32, is_down: bool) {
        self.post(move |g| g.mouse_button(button, is_down));
    }

    pub fn ui_event(&mut self, event: UiEvent) {
        self.post(move |g| g.ui_event(event));
    }

    pub fn webview_event(&mut self, event: UiEvent) {
        self.post(move |g| g.webview_event(event));
    }

    /// Deliver a fixed step's input sample if the producer samples input,
    /// checked when it runs: the shell's [`SimCaps`] can lag a reload or load
    /// by a frame on the sim thread, so pipelined shells send it regardless.
    pub fn sampled_input(&mut self, snapshot: InputSnapshot) {
        self.post(move |g| {
            if g.samples_input() {
                g.sampled_input(&snapshot);
            }
        });
    }

    pub fn tick(&mut self, frame_time: FrameTime) {
        self.post(move |g| g.tick(frame_time));
    }

    /// Quit the producer once every queued call has run.
    pub fn quit(self) {
        match self.mode {
            Mode::Inline(mut game) => game.quit(),
            Mode::Threaded(mut worker) => {
                // Closing the queue ends the worker, which then quits; an
                // untaken snapshot must not keep it waiting on the slot.
                worker.jobs = None;
                worker.mailbox.close();
                if let Some(thread) = worker.thread.take() {
                    let _ = thread.join();
                }
            }
        }
    }
}

impl Worker {
    fn send(&self, job: Job) {
        self.jobs
            .as_ref()
            .expect(SIM_EXITED)
            .send(job)
            .expect(SIM_EXITED);
    }
}

/// The sim thread: run queued calls in order, publishing each frame's
/// snapshot to the mailbox, until the queue closes.
fn run_worker(mut game: Box<dyn Game>, jobs: mpsc::Receiver<Job>, mailbox: &Mailbox) {
    let mut busy_ns = 0;
    for job in jobs {
        let started = Instant::now();
        match job {
            Job::Call(f) => {
                f(&mut *game);
                busy_ns += elapsed_ns(started);
            }
            Job::Frame(req, seq) => {
                let mut snapshot = snapshot(&mut *game, req, true);
                snapshot.seq = seq;
                snapshot.sim_ns = std::mem::take(&mut busy_ns) + elapsed_ns(started);
                mailbox.put(snapshot);
            }
        }
    }
    game.quit();
}

/// The single-slot hand-off from the sim thread to the shell. The sim waits
/// for the slot to empty before publishing, so the shell sees every snapshot
/// in order and the sim runs at most one frame ahead.
#[derive(Default)]
struct Mailbox {
    slot: Mutex<Slot>,
    ready: Condvar,
}

#[derive(Default)]
struct Slot {
    snapshot: Option<SimSnapshot>,
    closed: bool,
}

impl Mailbox {
    fn put(&self, snapshot: SimSnapshot) {
        let mut slot = self.slot.lock().unwrap();
        while slot.snapshot.is_some() && !slot.closed {
            slot = self.ready.wait(slot).unwrap();
        }
        slot.snapshot = Some(snapshot);
        self.ready.notify_all();
    }

    /// Wait for the next snapshot.
    fn take(&self, thread: Option<&std::thread::JoinHandle<()>>) -> SimSnapshot {
        let mut slot = self.slot.lock().unwrap();
        loop {
            if let Some(snapshot) = slot.snapshot.take() {
                self.ready.notify_all();
                return snapshot;
            }
            // A panicked producer never publishes again.
            if thread.is_none_or(|t| t.is_finished()) {
                panic!("{SIM_EXITED}");
            }
            slot = self
                .ready
                .wait_timeout(slot, std::time::Duration::from_millis(100))
                .unwrap()
                .0;
        }
    }

    /// Stop the sim from waiting on the slot (shutdown).
    fn close(&self) {
        self.slot.lock().unwrap().closed = true;
        self.ready.notify_all();
    }
}

impl SimSnapshot {
    /// `GET /state`'s `frame` for this snapshot (the producer's
    /// `state_frame`, from its recorded scene frame).
    pub fn state_frame(&self) -> u64 {
        self.scene_frame.map_or(0, |f| f + 1)
    }

    /// Fold an older snapshot the shell skips (leaving pipelining) in ahead
    /// of ours, so its effects are not lost.
    fn absorb_older(&mut self, mut older: SimSnapshot) {
        fn prepend<T>(newer: &mut Vec<T>, mut older: Vec<T>) {
            older.append(newer);
            *newer = older;
        }
        prepend(
            &mut self.audio_commands,
            std::mem::take(&mut older.audio_commands),
        );
        self.haptics.absorb(older.haptics);
        prepend(
            &mut self.net_commands,
            std::mem::take(&mut older.net_commands),
        );
        prepend(
            &mut self.conn_commands,
            std::mem::take(&mut older.conn_commands),
        );
        prepend(
            &mut self.mic_commands,
            std::mem::take(&mut older.mic_commands),
        );
        prepend(
            &mut self.preload_commands,
            std::mem::take(&mut older.preload_commands),
        );
        prepend(
            &mut self.terrain_requests,
            std::mem::take(&mut older.terrain_requests),
        );
        self.terrain_pending |= older.terrain_pending;
        self.sim_ns += older.sim_ns;
        self.stages.absorb_older(older.stages);
    }
}


/// Mirrors the heightmaps hydrated on the shell's thread (by its asset driver
/// and terrain draw) onto the sim thread's bridge, where physics reads them.
/// Held weakly, like the bridge itself, so maps don't outlive their assets.
#[derive(Default)]
pub struct HeightmapMirror {
    mirrored: Vec<(TerrainSource, Weak<HeightmapData>)>,
}

impl HeightmapMirror {
    /// Post any change to the sim thread; true if something changed. Inline
    /// there is one bridge, so this does nothing.
    pub fn sync(&mut self, sim: &mut SimDriver) -> bool {
        if !sim.is_threaded() {
            return false;
        }
        let hydrated = crate::terrain::hydrated_heightmaps();
        let unchanged = hydrated.len() == self.mirrored.len()
            && hydrated
                .iter()
                .zip(&self.mirrored)
                .all(|(a, b)| a.0 == b.0 && Arc::as_ptr(&a.1) == b.1.as_ptr());
        if unchanged {
            return false;
        }
        self.mirrored = hydrated
            .iter()
            .map(|(source, data)| (source.clone(), Arc::downgrade(data)))
            .collect();
        sim.post(move |_| {
            for (source, data) in hydrated {
                crate::terrain::publish_heightmap(&source, data);
            }
        });
        true
    }
}

/// Hands the shell's fused room to the producer's thread for
/// `Physics.fusedRoom` bodies whenever its meshes change. Posted in order
/// before the next frame's tick, so inline (and lockstep) runs see a room
/// fused while rendering frame N from frame N+1's physics step.
#[derive(Default)]
pub struct FusedRoomMirror {
    last: Option<Arc<crate::physics::RoomMeshes>>,
}

impl FusedRoomMirror {
    /// Post the room if it changed since the last post; does nothing unless
    /// `wanted` (a `Physics.fusedRoom` body exists).
    pub fn sync(
        &mut self,
        sim: &mut SimDriver,
        scene_context: &crate::SceneContext,
        wanted: bool,
    ) {
        let room = if wanted {
            scene_context.fused_room_meshes()
        } else {
            None
        };
        let unchanged = match (&room, &self.last) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if unchanged {
            return;
        }
        self.last = room.clone();
        sim.post(move |_| crate::physics::publish_fused_room(room.unwrap_or_default()));
    }
}

/// Whether assets are still settling: the cache moved since `pushed` was sent
/// to the sim, or loads are in flight. Pipelined shells step in lockstep then.
pub fn assets_busy(pushed: &AssetProgress, current: &AssetProgress) -> bool {
    current != pushed || current.loaded + current.failed.len() < current.total
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos() as u64
}

fn caps(game: &dyn Game) -> SimCaps {
    SimCaps {
        samples_input: game.samples_input(),
        uses_captured_mouse_input: game.uses_captured_mouse_input(),
        xr_floor_locked: crate::runtime_settings::floor_locked_requested(game.config()),
    }
}

/// Parse a drained JSON command array; a malformed drain logs and drops.
fn parse_drain<T: serde::de::DeserializeOwned>(json: &str, what: &str) -> Vec<T> {
    if json == "[]" {
        return Vec::new();
    }
    serde_json::from_str(json).unwrap_or_else(|e| {
        eprintln!("[{what}] bad commands json: {e}");
        Vec::new()
    })
}

/// Draw and drain one frame. `drain_preloads` is false inline, where the
/// shell reads preloads at the top of the next frame instead
/// ([`SimDriver::drain_preloads`]).
fn snapshot(game: &mut dyn Game, req: FrameRequest, drain_preloads: bool) -> SimSnapshot {
    let draw = crate::frame_telemetry::span(crate::frame_telemetry::SimStage::Draw);
    let frame = Arc::new(game.render_at(req.time.clone(), req.alpha));
    drop(draw);
    let audio_scene = req.audio_scene.then(|| {
        serde_json::from_str::<AudioScene>(&game.audio_scene_json())
            .map_err(|e| eprintln!("[audio] bad scene json: {e}"))
            .ok()
    });
    let terrain_requests = crate::terrain::take_heightmap_requests();
    let terrain_pending = terrain_requests
        .iter()
        .any(|source| crate::terrain::hydrated_heightmap(source).is_none());
    let snapshot = SimSnapshot {
        seq: 0,
        sim_ns: 0,
        time: game.render_time(req.time),
        frame,
        ui: if req.ui { game.ui() } else { View::Empty },
        webview_html: req
            .webview
            .then(|| game.webview().map(|node| node.to_blitz_html()))
            .flatten(),
        audio_commands: parse_drain(&game.audio_drain_commands(), "audio"),
        haptics: crate::haptics::take(),
        audio_scene: audio_scene.flatten(),
        net_commands: parse_drain(&game.net_drain_commands(), "net"),
        conn_commands: if req.conn_commands {
            parse_drain(&game.net_drain_conn_commands(), "net")
        } else {
            Vec::new()
        },
        mic_commands: crate::microphone::drain_commands(),
        preload_commands: if drain_preloads {
            parse_drain(&game.preload_drain_commands(), "preload")
        } else {
            Vec::new()
        },
        terrain_requests,
        terrain_pending,
        wants_fused_room: crate::physics::wants_fused_room(),
        physics_lines: if req.physics_lines {
            crate::physics::with_world(
                crate::physics::DEFAULT_WORLD,
                |w| w.debug_lines(),
            )
            .unwrap_or_default()
        } else {
            Vec::new()
        },
        scene_frame: game.current_scene_frame(),
        scene_range: game.scene_frame_range(),
        program_revision: game.scene_program_revision(),
        timeline_generation: game.scene_timeline_generation(),
        caps: caps(game),
        settings: game.settings(),
        config: game.config(),
        step_error: game.step_errors().and_then(|errors| errors.failing_error().cloned()),
        invariant_failures: game.invariant_failures(),
        stages: crate::frame_telemetry::take_sim(),
    };
    crate::function_profile::end_frame(game, req.paused);
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functor_lang_game_embedded::{FunctorLangEmbeddedGame, NativePlatform};
    use crate::GameClock;

    fn interpolated() -> Box<dyn Game> {
        Box::new(
            FunctorLangEmbeddedGame::create(
                vec![(
                    "game.fun".to_string(),
                    crate::functor_lang_game_embedded::tests::INTERPOLATED.to_string(),
                )],
                Box::new(NativePlatform),
            )
            .expect("loads"),
        )
    }

    /// Drive `sim` as the shells do over `deltas`; `(seq, drawn rig x)` per
    /// snapshot returned.
    fn drawn(mut sim: SimDriver, deltas: &[f32], lockstep: bool) -> Vec<(u64, f32)> {
        let mut clock = GameClock::new(None);
        let xs = deltas
            .iter()
            .filter_map(|&dt| {
                for sub in clock.fixed_frames(dt) {
                    sim.tick(sub);
                }
                let req = FrameRequest {
                    time: FrameTime { dts: 0.0, tts: clock.current_tts() },
                    alpha: clock.alpha(),
                    paused: clock.is_paused(),
                    ui: false,
                    webview: false,
                    audio_scene: false,
                    physics_lines: false,
                    conn_commands: false,
                };
                sim.frame(req, lockstep)
                    .map(|snapshot| (snapshot.seq, snapshot.frame.camera.eye[0]))
            })
            .collect();
        sim.quit();
        xs
    }

    #[test]
    fn project_switch_discards_queued_and_in_flight_preloads() {
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _mic = crate::microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _queues = crate::audio::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let request = || FrameRequest {
            time: FrameTime { dts: 0.0, tts: 0.0 },
            alpha: 0.0,
            paused: false,
            ui: false,
            webview: false,
            audio_scene: false,
            physics_lines: false,
            conn_commands: false,
        };
        for mut sim in [SimDriver::inline(interpolated()), SimDriver::spawn(interpolated)] {
            sim.frame(request(), false).unwrap();
            let enqueue = |name: &str| crate::asset::preload::push_command(PreloadCommand {
                kind: crate::asset::preload::PreloadKind::Model,
                locator: name.into(),
                token: None,
            });
            enqueue("old.glb");
            sim.frame(request(), false);
            sim.discard_project_asset_commands();
            enqueue("new.glb");
            // The first draw after replacement is lockstep, even in pipelined mode.
            let fresh = sim.frame(request(), true).unwrap();
            assert_eq!(fresh.seq, sim.posted());
            let mut commands = fresh.preload_commands;
            commands.extend(sim.drain_preloads());
            assert_eq!(commands.len(), 1);
            assert_eq!(commands[0].locator, "new.glb");
            sim.quit();
        }
    }

    #[test]
    fn taking_one_shots_leaves_only_later_ones() {
        // Its snapshots take these shared queues.
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _mic = crate::microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _audio = crate::audio::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::audio::drain_commands();
        let shot = |name: &str| AudioCommand::play_one_shot(name.to_string());
        let request = || FrameRequest {
            time: FrameTime { dts: 0.0, tts: 0.0 },
            alpha: 0.0,
            paused: false,
            ui: false,
            webview: false,
            audio_scene: false,
            physics_lines: false,
            conn_commands: false,
        };
        for pipelined in [false, true] {
            let mut sim =
                if pipelined { SimDriver::spawn(interpolated) } else { SimDriver::inline(interpolated()) };
            let fire = |sim: &mut SimDriver, name: &str| {
                let shot = shot(name);
                sim.post(move |_| crate::audio::push_command(shot));
            };
            sim.frame(request(), false).expect("the first frame");
            fire(&mut sim, "last frame");
            let presented = sim.frame(request(), false);
            assert_eq!(presented.is_none(), pipelined, "pipelined, it is in flight");
            fire(&mut sim, "doze");
            let taken = sim.take_one_shots();
            let expected = if pipelined { vec![shot("last frame"), shot("doze")] } else { vec![shot("doze")] };
            assert_eq!(taken, expected, "pipelined: {pipelined}");
            fire(&mut sim, "after");
            let mut later = Vec::new();
            for _ in 0..3 {
                later.extend(sim.frame(request(), false).map(|s| s.audio_commands).unwrap_or_default());
            }
            assert_eq!(later, vec![shot("after")], "pipelined: {pipelined}");
            sim.quit();
        }
    }

    #[test]
    fn pipelined_draws_the_same_interpolated_poses_as_inline() {
        // Its snapshots take the shared haptic queue.
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _mic = crate::microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let deltas: Vec<f32> = [1.0 / 120.0, 1.0 / 90.0, 1.0 / 30.0]
            .iter()
            .flat_map(|&dt| std::iter::repeat(dt).take(12))
            .collect();
        let inline = drawn(SimDriver::inline(interpolated()), &deltas, false);
        assert_eq!(drawn(SimDriver::spawn(interpolated), &deltas, true), inline);
        // Pipelined presents frame N-1 while drawing N: each snapshot still
        // carries the pose drawn with its own request's alpha.
        let pipelined = drawn(SimDriver::spawn(interpolated), &deltas, false);
        assert!(!pipelined.is_empty());
        for (seq, x) in &pipelined {
            assert_eq!(inline[*seq as usize - 1], (*seq, *x));
        }
        // At 120 Hz, frames between steps draw between the stepped poses.
        assert!(inline[..12].iter().any(|(_, x)| x.fract() != 0.0), "{inline:?}");
    }

    #[test]
    fn a_profile_names_what_the_next_frames_ran() {
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _mic = crate::microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use crate::function_profile::{start, FunctionKind, ProfileCommand};
        // Recorded on the producer's own thread, over 3 of the frames drawn.
        let mut sim = SimDriver::spawn(interpolated);
        let (tx, rx) = mpsc::channel();
        let until = std::time::Instant::now() + crate::function_profile::DEADLINE;
        sim.post(move |g| start(g, ProfileCommand { frames: 3 }, until, tx));
        drawn(sim, &[1.0 / 60.0; 5], true);

        let profile = rx.try_recv().expect("answered by its last frame").unwrap();
        assert_eq!(profile.frames, 3);
        let of = |name: &str| profile.functions.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name}: {profile:?}"));
        let draw = of("draw");
        assert_eq!((draw.kind, draw.calls), (FunctionKind::Function, 1.0));
        assert_eq!(draw.at.as_deref(), Some("game.fun:4"));
        assert!(draw.total_us >= draw.self_us && draw.self_us > 0.0);
        assert_eq!((of("Frame.create").kind, &of("Frame.create").at), (FunctionKind::Engine, &None));
        assert!(profile.functions.windows(2).all(|f| f[0].self_us >= f[1].self_us));
    }
}
