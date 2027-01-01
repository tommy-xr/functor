//! The EMBEDDED Functor Lang producer: the portable, in-memory sibling of the desktop
//! runner's `functor_lang_game.rs` and the web shell's `functor_lang_game.rs`, behind the
//! same `GameProducer` seam. Same load-time contract validation and per-frame
//! semantics — sampled input, then the MVU pair (subscriptions fold through
//! `update` before `tick`), the optional `physics` hook (tick → physics →
//! draw), a bad frame
//! keeps the last good model/frame, per-frame errors dedupe — but with **no
//! shell assumptions at all**:
//!
//! - the `.fun` source arrives as strings (an embedded boot scene, a network
//!   push) — no filesystem, no fetch;
//! - no file-watch hot reload; the PUSH path (`reload_source`/`reload_project`)
//!   is the only reload, mirroring the desktop runner's `POST /reload-source`:
//!   parse → lower → check-as-warnings → `Session::load` →
//!   `functor_lang::rebind_value` on the held model;
//! - diagnostics go through the `log` facade (the shell owns the logger — on
//!   Quest that's android_logger; in a host test it's whatever the test
//!   installs), so the producer itself is target-agnostic: it compiles and
//!   runs on native, Android, and wasm alike.
//!
//! First consumer: the Quest shell (`functor-runtime-oculus`), whose tool APK
//! boots an embedded scene and then receives games over the network. The web
//! producer is this file's ancestor and can converge onto it later.

use functor_lang::project::SourceMap;
use functor_lang::{Session, Value};

use crate::functor_lang_prelude::{
    audio_scene_of, frame_value, html_node_value, now_ms, take_ui_handlers, take_webview_handlers, view_value,
    EffectRunner, EffectTree, FunctorHost, NetEventKind, RealEffects, UiHandler,
};
use crate::functor_lang_producer::{
    journal_arm, journal_swap, rebase_connect_retry_deadlines, reused_status, validate_contract,
    ConnectRetryState, EntryNames, EntryRole, FrameCtx, JournalEntry, Reporter, ShellOptions,
    SpanSource,
};
use crate::inspector::{build_trace_doc, inspector_sources, InspectorSource};
use crate::physics;
use crate::protocol::GameProducer;
use crate::runtime_settings::{GameConfig, GameSettings};
use crate::source_pick::{self, Drawn};
use crate::timetravel::{Arrival, Channel, Entry, SceneRecorder};
use crate::jobs::load::Costs;
use crate::ui::View;
use crate::webview::HtmlNode;
use crate::{Frame, FrameTime};

fn replay_status(history_replay: Option<(usize, f64)>) -> String {
    history_replay.map_or_else(String::new, |(frames, elapsed_ms)| {
        format!("; history recomputed from init ({frames} frames, {elapsed_ms:.2}ms)")
    })
}

/// The platform seam between the shared producer and its shell — the only place
/// the two shells genuinely differ (everything else is one shared body). A
/// native shell (Quest/host tests) installs the `log`-crate sink and has no
/// draw-error overlay; the web shell installs a console/event-sink bridge and
/// drives a DOM overlay. Passed to [`FunctorLangEmbeddedGame::create`] and held
/// for the producer's lifetime.
pub trait ProducerPlatform {
    /// One-time, process-global logging/trace/event sink setup. Run at the top
    /// of `create` before the first load so load errors surface.
    fn install_sinks(&self);
    /// Show (`Some(message)`) or hide (`None`) a draw-error overlay, deduped by
    /// the impl so a persistent error doesn't rewrite it every frame. Native:
    /// no-op (the native shells have no such overlay).
    fn set_draw_overlay(&mut self, error: Option<&str>);
    /// Called at the end of a successful reload (`swap_in`). The shell may have
    /// hidden the overlay out-of-band (the web push path hides it in JS), so
    /// this resets any dedupe shadow, letting the reloaded program's first draw
    /// re-show the overlay if it still errors. Native: no-op.
    fn on_reload(&mut self);
}

/// The native platform (Quest shell, host tests): routes diagnostics through
/// the `log` facade (whose backend the shell owns) and has no draw overlay.
pub struct NativePlatform;

impl ProducerPlatform for NativePlatform {
    fn install_sinks(&self) {
        // Route Functor Lang `Debug.log` traces through the runtime event stream
        // (whose sink the shell owns) — the desktop producer's rule.
        crate::functor_lang_prelude::install_debug_log_sink();
    }
    fn set_draw_overlay(&mut self, _error: Option<&str>) {}
    fn on_reload(&mut self) {}
}

pub struct FunctorLangEmbeddedGame {
    path: String,
    /// How the role names its entry bindings (same-file entries): a binding
    /// prefix or an inline `module` block. Kept because an inline-module role
    /// re-resolves against every (re)loaded project.
    role: EntryRole,
    /// The role's resolved entry-point names, from the CURRENT program —
    /// every canonical lookup and contract error goes through it.
    names: EntryNames,
    /// The project's source files (entry FIRST, then siblings) as
    /// `(path, source)` — the in-memory stand-in for the on-disk directory the
    /// desktop producer re-reads on reload. A push (`reload_source`) replaces
    /// only the ENTRY buffer; siblings keep their last-pushed text.
    sources: Vec<(String, String)>,
    /// The lowered module the current session came from — kept (like the
    /// desktop producer) so a pushed reload can rebind model-stored closures
    /// (old module × new module).
    module: functor_lang::ir::Module,
    session: Session,
    model: Value,
    /// How many times [`Self::model`] has been replaced by game logic — the
    /// debug protocol's `model_revision`. Counted by `FrameCtx::absorb`, and
    /// deliberately NOT reset by a hot reload (which rebinds the model rather
    /// than replacing it), so it stays monotone for the life of the process.
    model_revision: u64,
    has_input: bool,
    has_sampled_input: bool,
    /// The shell samples physical state before a fixed simulation step. Hold
    /// that coeffect until the shared frame body has committed any pending
    /// scrub branch, then deliver it against the restored authoritative model.
    pending_sampled_input: Option<crate::InputSnapshot>,
    has_mouse_move: bool,
    has_mouse_wheel: bool,
    has_mouse_button: bool,
    has_subscriptions: bool,
    /// The previous frame's total-time, the left edge of the `(prev, tts]`
    /// window subscriptions fire over. `None` until the first frame has run
    /// (nothing fires on frame one — mirroring the other producers).
    prev_tts: Option<f64>,
    /// The shell's latest asset-loading snapshot (pushed each frame by the
    /// render loop) and the one the game last saw — the `Sub.assets` seam.
    asset_progress: Option<crate::asset::AssetProgress>,
    delivered_asset_progress: Option<crate::asset::AssetProgress>,
    has_physics: bool,
    /// The game defines the optional `soundScape` entry point
    /// (`soundScape(model) -> AudioScene`, the continuous-audio hook). Absent =
    /// silence; unlike `subscriptions` it needs no `update`.
    has_soundscape: bool,
    /// The last serialized soundscape (`soundScape model` → JSON), cached
    /// because `audio_scene_json` is a `&self` accessor — evaluated + deduped
    /// in `render` (the `ui` pattern, same as the other producers).
    last_soundscape_json: String,
    /// The game defines the optional `ui` entry point (`ui(model) -> View`,
    /// the 2D HUD hook).
    has_ui: bool,
    /// The last successfully built HUD View, cached because `ui()` is a
    /// `&self` accessor — a bad `ui` keeps the last good view.
    last_view: View,
    /// The interactive-widget handler table registered by the `ui(model)`
    /// evaluation that built `last_view` (docs/ui-interaction.md U2), kept in
    /// lockstep with it.
    ui_handlers: Vec<UiHandler>,
    /// The game defines the optional `webview` entry point
    /// (`webview(model) -> Html.node`, the HTML/CSS overlay hook).
    has_webview: bool,
    /// The last successfully built webview tree, cached like `last_view`.
    last_webview: Option<HtmlNode>,
    /// The handler table for `last_webview` — the webview's own slot space,
    /// separate from `ui_handlers`. Same lockstep/reload rules.
    webview_handlers: Vec<UiHandler>,
    /// The `config` value and the latest `settings(model)`.
    options: ShellOptions,
    /// Performs `Effect.*` commands (B6). `RealEffects` is portable: its
    /// clock has a per-target implementation.
    effect_runner: Box<dyn EffectRunner>,
    /// Physics queries deferred by the frame's pre-step drains, performed
    /// right after the physics step so their taggers answer against the
    /// fresh world ("commands apply at the step; queries answer after it").
    deferred_queries: Vec<EffectTree>,
    /// This frame's contact transitions, delivered post-step to the
    /// `Physics.events` taggers of the current `subscriptions(model)`.
    pending_events: Vec<crate::physics::PhysicsEvent>,
    /// The recorded physics drive (docs/physics.md Phase 6): the Timeline
    /// recorder + fixed-step accumulator. The World stays in the registry;
    /// this owns the rewind machinery over it.
    physics_rt: physics::SteppedPhysics,
    /// The physics world's fixed frame after the latest advance — what the
    /// coupled scene recorder stores per rendered frame.
    physics_frame: u64,
    /// The coupled time-travel recorder (docs/time-travel.md T1–T3), shared
    /// with the other producers (one tested impl).
    recorder: SceneRecorder,
    /// Δ, the next frame's log (input and effect ops; see `FrameCtx::next`):
    /// committed to `recorder` by `record_frame` (plain data, so it survives
    /// a reload).
    next: Vec<Entry>,
    /// Declared connection keys (`Sub.connect`/`Sub.listen`), reconciled each
    /// frame — see the desktop producer.
    live_conn_keys: std::collections::HashSet<String>,
    connect_retries: std::collections::HashMap<String, ConnectRetryState>,
    /// The url the shell's microphone records for (`Sub.microphone`).
    live_mic: Option<String>,
    /// The last successfully drawn frame, kept so a bad draw shows the last
    /// good picture instead of a blank.
    last_frame: Frame,
    /// What `last_frame` was drawn from, for [`GameProducer::pick_source`].
    /// `None` once a reload, reset, seek or rewind replaced it.
    drawn: Option<Drawn>,
    /// Per-frame error reporting (dedupe + `log` sink + single-source span
    /// rendering) — shared with the other producers
    /// (`functor_lang_producer::Reporter`).
    reporter: Reporter,
    /// The last real frame's replay journal (visual-debugger PR2b): one entry
    /// per model-updating call, swapped in from the thread-local journal at
    /// the end of each `tick`. Replayed through `Session::call_recorded`
    /// while paused.
    last_frame_journal: Vec<JournalEntry>,
    /// A window of recent frames' journals `(frame, entries)` — the recency
    /// gutter's coverage source. Survives rewind/seek; cleared on hot-reload
    /// (old program's spans).
    journal_ring: std::collections::VecDeque<(u64, Vec<JournalEntry>)>,
    /// The static could-run set, recomputed on load/reload.
    runnable: Vec<usize>,
    /// The lazily built + cached inspector-trace JSON for the current paused
    /// frame. Invalidated when the frame advances (`tick`), the paused frame
    /// changes (rewind/seek), or the program reloads.
    cached_trace: Option<String>,
    /// Per-file sha256 of the loaded `.fun` source, computed at load / reload
    /// (not per frame) — the wire contract's `sources`.
    source_hashes: Vec<InspectorSource>,
    /// The shell seam: installs the diagnostics sinks and drives the optional
    /// draw-error overlay. `NativePlatform` for the Quest shell / host tests;
    /// the web shell passes its own DOM-overlay platform.
    platform: Box<dyn ProducerPlatform>,
    release: bool,
    /// Where load jobs run (a thread, started on the first).
    loader: crate::jobs::load::Loader,
    /// A new project loading off the frame thread: until it lands, its
    /// loading screen draws and the running program pauses.
    loading: Option<Loading>,
    /// Who to tell how the load in flight ends.
    load_waiters: Vec<crate::protocol::LoadWaiter>,
    /// The role the running program was loaded for: a failed load job
    /// puts it back.
    loaded_role: EntryRole,
    /// Each def's last evaluation time: a reload that must evaluate a slow
    /// one runs on the loader.
    costs: Costs,
    /// Whether a heavy reload runs on the loader while the program plays
    /// (an interactive shell); else it runs here.
    background: bool,
}

/// A successfully loaded, contract-validated game module (the desktop
/// producer's `Loaded`, verbatim minus the file-shaped fields).
struct Loaded {
    /// The role's binding names, resolved against THIS load (an inline-module
    /// role's canonical path comes from the linked project).
    names: EntryNames,
    sources: SourceMap,
    module: functor_lang::ir::Module,
    session: Session,
    init: Value,
    has_input: bool,
    has_sampled_input: bool,
    has_mouse_move: bool,
    has_mouse_wheel: bool,
    has_mouse_button: bool,
    has_subscriptions: bool,
    has_physics: bool,
    has_soundscape: bool,
    has_ui: bool,
    has_webview: bool,
    config: Option<GameConfig>,
    settings: Option<GameSettings>,
    /// How many top-level values a reload kept (`functor_lang::reuse`).
    reuse: functor_lang::reuse::ReuseStats,
}

/// A project linked on the frame thread, for its role: what a session is
/// loaded into, inline or by the load job.
struct Compiled {
    path: String,
    names: EntryNames,
    project: functor_lang::project::Project,
}

/// Link a game PROJECT for `role`: every project file as `(path, source)`,
/// the ENTRY first, then siblings (`file = module`, so `pieces.fun` is module
/// `Pieces`). Errors come back fully rendered (`path:line:col: message`).
fn compile(sources: &[(String, String)], role: &EntryRole, release: bool) -> Result<Compiled, String> {
    let path = sources
        .first()
        .map(|(p, _)| p.clone())
        .unwrap_or_else(|| "game.fun".to_string());
    let pairs: Vec<(std::path::PathBuf, String)> = sources
        .iter()
        .map(|(p, s)| (std::path::PathBuf::from(p), s.clone()))
        .collect();
    // Link the same executable `.fun` modules and host `.funi` interfaces as
    // the other producers.
    let mut project = functor_lang::project::load_sources_with_bundled_modules(
        pairs,
        &functor_prelude::bundled_modules(),
    )
    .map_err(|e| format!("cannot load {}", e.render()))?;
    // An inline-module role resolves against the linked project, so a reload
    // that renamed or deleted the block fails here — naming the block — rather
    // than reporting its every entry binding as missing.
    let mut names = role.resolve(&path, &project)?;
    if release {
        names.erase_contracts(&mut project.module);
    }
    Ok(Compiled { path, names, project })
}

/// Load, check, and contract-validate a game PROJECT ([`compile`]) — the
/// in-memory counterpart of the desktop `load_source`, shared by the boot
/// path (`create`) and the push path (`reload_source`/`reload_project`).
/// `previous`: the running session, on a hot reload — values it can vouch
/// for are reused (`Session::load_reusing`); a changed pushed data file
/// invalidates its readers.
fn load_source(
    sources: &[(String, String)],
    role: &EntryRole,
    release: bool,
    previous: Option<&Session>,
    costs: &mut Costs,
) -> Result<Loaded, String> {
    evaluate_now(compile(sources, role, release)?, previous, costs)
}

/// [`evaluate`] that runs every def here.
fn evaluate_now(compiled: Compiled, previous: Option<&Session>, costs: &mut Costs) -> Result<Loaded, String> {
    match evaluate(compiled, previous, costs, false)? {
        Evaluation::Loaded(loaded) => Ok(loaded),
        Evaluation::Heavy(..) => unreachable!("only a deferrable load stops"),
    }
}

/// How [`evaluate`] went.
enum Evaluation {
    Loaded(Loaded),
    /// `defer` stopped it before this heavy def: the loader should run it.
    Heavy(Compiled, String),
}

/// [`load_source`] on this thread, from the linked project, timing each
/// def into `costs`; with `defer`, stopping before a heavy one.
fn evaluate(
    compiled: Compiled,
    previous: Option<&Session>,
    costs: &mut Costs,
    defer: bool,
) -> Result<Evaluation, String> {
    use crate::jobs::load::Inline;
    // Type diagnostics are advisory in the dev loop: warn, keep going
    // (the CLI's `build` is the strict gate).
    let (diagnostics, types) = compiled.project.check_with_types();
    for diag in diagnostics {
        log::warn!(
            "warning: {}",
            compiled.project.sources.render(diag.span.start, &diag.message)
        );
    }
    let types = functor_lang::reuse::def_types(&compiled.project.module, &types);
    let module = &compiled.project.module;
    match crate::jobs::load::load_inline(module, &mut FunctorHost, previous, types, costs, defer) {
        Inline::Loaded(session, reuse) => finish(compiled, session, reuse).map(Evaluation::Loaded),
        Inline::Heavy(def) => Ok(Evaluation::Heavy(compiled, def)),
        Inline::Failed(f) => Err(format!(
            "cannot load {}",
            compiled.project.sources.render(f.error.span.start, &f.error.message)
        )),
    }
}

/// Contract-validate a loaded session.
fn finish(
    compiled: Compiled,
    session: Session,
    reuse: functor_lang::reuse::ReuseStats,
) -> Result<Loaded, String> {
    // The producer contract (init a value, tick/draw functions of the right
    // arity, optional hooks well-shaped) is shared with the desktop producer
    // and the CLI's build gate — errors name the ROLE'S resolved bindings
    // (`serverTick`, not `tick`) via `names`.
    let contract = validate_contract(&compiled.path, &session, &compiled.names)?;
    Ok(Loaded {
        names: compiled.names,
        sources: compiled.project.sources,
        module: compiled.project.module,
        session,
        init: contract.init,
        has_input: contract.has_input,
        has_sampled_input: contract.has_sampled_input,
        has_mouse_move: contract.has_mouse_move,
        has_mouse_wheel: contract.has_mouse_wheel,
        has_mouse_button: contract.has_mouse_button,
        has_subscriptions: contract.has_subscriptions,
        has_physics: contract.has_physics,
        has_soundscape: contract.has_soundscape,
        has_ui: contract.has_ui,
        has_webview: contract.has_webview,
        config: contract.config,
        settings: contract.settings,
        reuse,
    })
}

/// A project loading on the loader thread: a new game, while its screen
/// shows (`screen`), or a reload, while the running program plays.
struct Loading {
    job: crate::jobs::load::LoadHandle,
    compiled: Compiled,
    files: Vec<(String, String)>,
    screen: Option<crate::loading::LoadScreen>,
    started: f64,
}

/// Finish a load job's `outcome` into `compiled`: adopt what it evaluated,
/// or load inline (reusing from `previous`) when it couldn't.
fn adopt(
    compiled: Compiled,
    outcome: crate::jobs::load::Outcome,
    previous: Option<&Session>,
    costs: &mut Costs,
) -> Result<Loaded, String> {
    use crate::jobs::load::Outcome;
    match outcome {
        Outcome::Evaluated(evaluated) => match evaluated.adopt(&compiled.project.module, &mut FunctorHost, costs) {
            Ok((session, reuse)) => finish(compiled, session, reuse),
            Err(f) => Err(format!(
                "cannot load {}",
                compiled.project.sources.render(f.error.span.start, &f.error.message)
            )),
        },
        Outcome::Failed { message, .. } => Err(message),
        Outcome::Inline(why) => {
            log::warn!("[functor-lang] {why}, so it loads on the frame thread");
            evaluate_now(compiled, previous, costs)
        }
    }
}

impl FunctorLangEmbeddedGame {
    /// Branch replay on a fork from the selected frame (a test and debug
    /// harness): up to `frames` of the recorder's own log, recorded answers
    /// included. Each replayed frame's model (`state_debug` text) and world;
    /// `Err` at the first divergence, or when input since the frame changed
    /// the live world the fork starts from.
    /// See [`crate::functor_lang_producer::replay_frames`].
    pub fn replay_scene(
        &self,
        frames: usize,
    ) -> Result<Vec<(String, Option<physics::PhysicsSnapshot>)>, String> {
        if !self.next.is_empty() {
            return Err(
                "branch replay needs the selected frame as recorded: input since it".into(),
            );
        }
        let replayed = crate::functor_lang_producer::replay_frames(
            &self.session,
            &self.names,
            &self.recorder,
            self.has_physics,
            self.has_subscriptions,
            frames,
        )?;
        Ok(replayed
            .into_iter()
            .map(|(model, world)| (model.to_string(), world))
            .collect())
    }

    /// Every timeline participant's range and digests (the fuzzer's checks).
    pub(crate) fn participant_states(&mut self) -> Vec<crate::timetravel::ParticipantState> {
        let live = crate::timetravel::Live {
            model: &mut self.model,
            physics: &mut self.physics_rt,
            physics_frame: &mut self.physics_frame,
            has_physics: self.has_physics,
        };
        self.recorder.participant_states(&live)
    }

    /// Which optional hooks the loaded program defines (the fuzzer's input).
    pub(crate) fn fuzz_hooks(&self) -> crate::timetravel::fuzz::Hooks {
        crate::timetravel::fuzz::Hooks {
            input: self.has_input,
            mouse_move: self.has_mouse_move,
            mouse_wheel: self.has_mouse_wheel,
            mouse_button: self.has_mouse_button,
            physics: self.has_physics,
        }
    }

    /// Whether `sources` load as a program for `role` (no producer state
    /// touched): tells a broken edit from a broken reload.
    pub(crate) fn loads(sources: &[(String, String)], role: &EntryRole) -> Result<(), String> {
        load_source(sources, role, false, None, &mut Costs::default()).map(|_| ())
    }

    /// Seed `Effect.random`, so a run's answers depend on `seed` alone.
    pub(crate) fn seed_random(&mut self, seed: u64) {
        self.effect_runner = Box::new(RealEffects::seeded(seed));
    }

    /// Answer the game's effects with `runner` (play-testing's own world).
    pub(crate) fn set_effect_runner(&mut self, runner: Box<dyn EffectRunner>) {
        self.effect_runner = runner;
    }

    /// The last frame `draw` returned, and its `tts`; `None` until it has.
    pub(crate) fn last_drawn(&self) -> Option<(&Frame, f32)> {
        self.drawn.as_ref().map(|drawn| (&self.last_frame, drawn.tts as f32))
    }

    pub(crate) fn has_invariant(&self) -> bool {
        self.session.global(self.names.invariant).is_some()
    }

    /// The part of `invariant` the latest settled failure found false.
    pub(crate) fn invariant_condition(&self) -> Option<&crate::failure_caption::Condition> {
        self.reporter.invariant_condition()
    }

    /// See [`SceneRecorder::reload_may_restart`].
    pub(crate) fn reload_may_restart_history(&self) -> bool {
        self.recorder.reload_may_restart(&self.model)
    }

    /// Whether rendered `frame` logged a broker answer (`Effect.random`, …):
    /// a live replay asks the world afresh there.
    pub(crate) fn logged_answers(&self, frame: u64) -> bool {
        self.recorder
            .logged(frame)
            .is_some_and(|entries| entries.iter().any(|e| matches!(e, Entry::Answer { .. })))
    }

    /// Transport tokens of the ops pending on the tail, and of the parked
    /// arrivals (the fuzzer's hung-op check).
    pub(crate) fn request_tokens(&self) -> (Vec<(Channel, u64)>, Vec<(Channel, u64)>) {
        let requests = self.recorder.requests();
        (requests.pending_tokens(), requests.parked_tokens())
    }

    /// This producer's side of the job pool (the fuzzer installs a fake).
    pub(crate) fn job_port(&mut self) -> &mut crate::jobs::JobPort {
        self.recorder.requests_mut().jobs_mut()
    }

    pub(crate) fn job_port_ref(&self) -> &crate::jobs::JobPort {
        self.recorder.requests().jobs()
    }

    /// Tickets of parked job results.
    pub(crate) fn parked_jobs(&self) -> Vec<crate::jobs::Ticket> {
        self.recorder.requests().parked_jobs()
    }

    /// The live ticket of each job op in flight.
    pub(crate) fn pending_jobs(&self) -> Vec<crate::jobs::Ticket> {
        self.recorder.requests().pending_jobs()
    }

    /// Whether a live replay from `frame` would meet an arrival: one logged
    /// after it, or one a rewind there re-parks or still holds parked.
    pub(crate) fn arrivals_after(&self, frame: u64) -> bool {
        self.recorder.delivered_after(frame) || self.recorder.requests().arrivals_after(frame)
    }

    /// Build the producer from in-memory project sources (entry FIRST, then
    /// siblings). Errors come back fully rendered for the shell to fail loud
    /// with (a boot either gets a valid game or an error).
    pub fn create(
        sources: Vec<(String, String)>,
        platform: Box<dyn ProducerPlatform>,
    ) -> Result<FunctorLangEmbeddedGame, String> {
        Self::create_for_role(sources, EntryRole::Prefix(String::new()), platform)
    }

    /// [`Self::create`] for one same-file ROLE: either a binding prefix
    /// (`"server"` → `serverInit`/`serverTick`/…, empty = the classic
    /// unprefixed contract) or an inline `module Server { … }` block, whose
    /// members ARE the role's contract (`Server.init`/`Server.tick`/…). The
    /// role is kept, so every (re)load re-resolves it against that program.
    pub fn create_for_role(
        sources: Vec<(String, String)>,
        role: EntryRole,
        platform: Box<dyn ProducerPlatform>,
    ) -> Result<FunctorLangEmbeddedGame, String> {
        Self::create_with_mode(sources, role, platform, false)
    }

    /// Only a production export opts out of contracts. Development, tests
    /// and replay keep checks even in an optimized runtime.
    pub fn create_with_mode(
        sources: Vec<(String, String)>,
        role: EntryRole,
        platform: Box<dyn ProducerPlatform>,
        release: bool,
    ) -> Result<FunctorLangEmbeddedGame, String> {
        // Install the shell's diagnostics sinks BEFORE the first load so load
        // errors surface (native: the `log` sink; web: console/event bridge).
        platform.install_sinks();
        let path = sources
            .first()
            .map(|(p, _)| p.clone())
            .unwrap_or_else(|| "game.fun".to_string());
        let mut costs = Costs::default();
        let loaded = load_source(&sources, &role, release, None, &mut costs)?;
        log::info!("[functor-lang] loaded {path}");
        // Arm the paused-inspector journal on this thread: from now on every
        // live model-updating call is journaled (a cheap Rc-clone push).
        journal_arm();
        let source_hashes = inspector_sources(&loaded.sources);
        let runnable = functor_lang::coverage::runnable_offsets(&loaded.module);
        let job_program = crate::jobs::JobProgram::with_mode(&loaded.module, &loaded.sources, release);
        let mut game = FunctorLangEmbeddedGame {
            reporter: Reporter::new(SpanSource::Project(loaded.sources), report_to_log),
            last_frame_journal: Vec::new(),
            journal_ring: std::collections::VecDeque::new(),
            runnable,
            cached_trace: None,
            source_hashes,
            sources,
            path,
            role,
            names: loaded.names,
            module: loaded.module,
            session: loaded.session,
            model: loaded.init,
            model_revision: 0,
            has_input: loaded.has_input,
            has_sampled_input: loaded.has_sampled_input,
            pending_sampled_input: None,
            has_mouse_move: loaded.has_mouse_move,
            has_mouse_wheel: loaded.has_mouse_wheel,
            has_mouse_button: loaded.has_mouse_button,
            has_subscriptions: loaded.has_subscriptions,
            prev_tts: None,
            effect_runner: Box::new(RealEffects::new()),
            deferred_queries: Vec::new(),
            pending_events: Vec::new(),
            physics_rt: physics::SteppedPhysics::new(),
            physics_frame: 0,
            recorder: SceneRecorder::new(),
            next: Vec::new(),
            live_conn_keys: std::collections::HashSet::new(),
            connect_retries: std::collections::HashMap::new(),
            live_mic: None,
            asset_progress: None,
            delivered_asset_progress: None,
            has_physics: loaded.has_physics,
            has_soundscape: loaded.has_soundscape,
            last_soundscape_json: empty_soundscape_json(),
            has_ui: loaded.has_ui,
            last_view: View::Empty,
            ui_handlers: Vec::new(),
            has_webview: loaded.has_webview,
            last_webview: None,
            webview_handlers: Vec::new(),
            options: ShellOptions::new(loaded.config, loaded.settings),
            last_frame: empty_frame(),
            drawn: None,
            platform,
            release,
            loader: Default::default(),
            loading: None,
            load_waiters: Vec::new(),
            loaded_role: EntryRole::Prefix(String::new()),
            costs,
            background: false,
        };
        game.loaded_role = game.role.clone();
        // Cold start (docs/physics.md): declare the initial world before the
        // first frame, so frame 1's physics reads answer instead of raising.
        // The world is a thread-local, so drop whatever an earlier producer on
        // this thread left behind first — otherwise a same-tag body from the
        // previous session would answer this session's priming reads.
        physics::remove_world(physics::DEFAULT_WORLD);
        game.recorder.set_job_program(job_program);
        game.ctx().prime_physics();
        Ok(game)
    }

    /// Swap in a freshly loaded program, KEEPING THE MODEL — the desktop
    /// producer's `swap_in`, verbatim. `init` from the new program only fills
    /// the fields the model lacks: state survives the edit, and closures
    /// stored in the model rebind to the edited code (B5 part 2,
    /// `functor_lang::rebind_value`). The physics world is deliberately KEPT
    /// too, like the model: it lives in this process's registry, so bodies
    /// stay where they are across the edit (removing the `physics` hook drops
    /// the world). `prev_tts` is kept as well: `Sub.every` fires on the global
    /// time grid, so timers tick right through a reload. Returns the number of
    /// stored closures rebound, for the status line.
    fn swap_in(&mut self, loaded: Loaded) -> (usize, Option<(usize, f64)>) {
        let retry_tts_before_reload = self.prev_tts;
        let generation = self.recorder.generation();
        let (live_model_was_safe, delta_dropped) = self.recorder.prepare_reload(
            &mut self.model,
            &mut self.physics_rt,
            &mut self.physics_frame,
            self.has_physics,
            &mut self.prev_tts,
        );
        // Reloading while scrubbed may branch from the scrubbed frame.
        let branched = self.recorder.generation() != generation;
        if delta_dropped {
            self.next.clear();
            self.deferred_queries.clear();
        }
        rebase_connect_retry_deadlines(
            &mut self.connect_retries,
            retry_tts_before_reload,
            self.prev_tts,
        );
        let failing = self.ctx().failing_alone();
        let (model, report) = functor_lang::rebind_value(&self.model, &self.module, &loaded.module);
        self.model = model;
        // The new code may read fields the edit added.
        let filled = functor_lang::fill_fields(&mut self.model, &loaded.init);
        for warning in &report.warnings {
            log::warn!("[functor-lang] reload: {warning}");
        }
        // In-flight requests rebind like the model, so their responses land.
        let job_program = crate::jobs::JobProgram::with_mode(&loaded.module, &loaded.sources, self.release);
        for cancelled in self.recorder.rebind_requests(&self.module, &loaded.module, job_program) {
            log::warn!("[functor-lang] {cancelled}");
        }
        // Recompute the inspector source hashes for the edited files, and drop
        // the journal + cached trace: they refer to the OLD program's spans
        // and execution (reload clears both, like the other producers).
        self.source_hashes = inspector_sources(&loaded.sources);
        self.last_frame_journal.clear();
        self.journal_ring.clear(); // old program's spans
        self.runnable = functor_lang::coverage::runnable_offsets(&loaded.module);
        self.cached_trace = None;
        journal_swap(); // discard any partial current-frame journal
        self.reporter
            .set_source(SpanSource::Project(loaded.sources));
        self.drawn = None;
        self.names = loaded.names;
        self.module = loaded.module;
        self.session = loaded.session;
        self.has_input = loaded.has_input;
        self.has_sampled_input = loaded.has_sampled_input;
        self.pending_sampled_input = None;
        self.has_mouse_move = loaded.has_mouse_move;
        self.has_mouse_wheel = loaded.has_mouse_wheel;
        self.has_mouse_button = loaded.has_mouse_button;
        self.has_subscriptions = loaded.has_subscriptions;
        let had_physics = self.has_physics;
        self.has_physics = loaded.has_physics;
        if !self.has_physics {
            physics::remove_world(physics::DEFAULT_WORLD);
        } else if !had_physics {
            // The edit ADDED the hook: there is no surviving world to keep, so
            // this reload is a cold start for physics and must prime like one
            // (docs/physics.md). Without it the very next frame's reads face an
            // empty world — the cold-start hole this PR closes, reopened by the
            // most common way to reach it.
            self.ctx().prime_physics();
        } else {
            // The kept world predates the new code until it steps: a body the
            // edit adds draws as a ghost meanwhile (a paused redraw).
            physics::with_world(physics::DEFAULT_WORLD, |w| w.mark_stale());
        }
        self.has_soundscape = loaded.has_soundscape;
        if !self.has_soundscape {
            // Deleting the `soundScape` hook drops the soundscape to silence
            // (the physics-world / `ui` rule).
            self.last_soundscape_json = empty_soundscape_json();
        }
        // A deferred query holds a tagger — a closure into the OLD session;
        // drop them rather than let them dangle.
        self.deferred_queries.clear();
        self.pending_events.clear();
        // The widget handler table holds msgs/taggers into the OLD session;
        // the next render's `ui(model)` rebuilds it against the new one.
        self.ui_handlers.clear();
        self.webview_handlers.clear();
        // Plain-data snapshots remain seekable under the new program. A model
        // history containing callable or opaque host values instead starts a
        // new generation anchored at this rebound live frame.
        self.recorder
            .configure_origin_replay_for_sampled_input(self.has_sampled_input);
        self.recorder
            .finish_reload(&self.model, self.physics_frame, live_model_was_safe);
        let replay_started = now_ms();
        let history_replay = match crate::functor_lang_producer::materialize_counterfactual_history(
            &self.session,
            &self.names,
            &mut self.model,
            &mut self.recorder,
            self.has_physics,
            self.has_subscriptions,
            !self.next.is_empty(),
        ) {
            Ok(frames) => frames.map(|frames| (frames, now_ms() - replay_started)),
            Err(error) => {
                self.reporter.report_once(format!("[functor-lang] {error}"));
                None
            }
        };
        self.has_ui = loaded.has_ui;
        if !self.has_ui {
            // Deleting the `ui` hook drops the HUD (the physics-world rule).
            self.last_view = View::Empty;
        }
        self.has_webview = loaded.has_webview;
        if !self.has_webview {
            // Deleting the `webview` hook drops the overlay (the `ui` rule).
            self.last_webview = None;
        }
        self.options
            .reload(loaded.config, loaded.settings, &mut self.reporter);
        self.reporter.reset();
        if history_replay.is_none() {
            self.recorder.fill_history(&loaded.init);
        }
        self.ctx().model_filled(filled, history_replay.is_some());
        self.ctx()
            .invariant_reloaded(failing, branched, delta_dropped, history_replay.is_some());
        // The shell may have hidden the draw-error overlay out-of-band during
        // the reload; reset the platform's dedupe shadow so the reloaded
        // program's first draw re-shows it if that program's `draw` still errors.
        self.platform.on_reload();
        (report.rebound, history_replay)
    }

    /// Install a freshly loaded project as a NEW game. This is deliberately
    /// separate from `swap_in`: a device runtime boots a tiny placeholder
    /// program, so its first real project cannot preserve that unrelated
    /// model or runtime history.
    fn reset_in(&mut self, loaded: Loaded) {
        self.supersede_load();
        let mut ctx = self.ctx();
        ctx.close_all_connections();
        // The old game's clip is not sent.
        ctx.cancel_mic();
        physics::remove_world(physics::DEFAULT_WORLD);
        let job_program = crate::jobs::JobProgram::with_mode(&loaded.module, &loaded.sources, self.release);

        self.source_hashes = inspector_sources(&loaded.sources);
        self.last_frame_journal.clear();
        self.journal_ring.clear();
        self.runnable = functor_lang::coverage::runnable_offsets(&loaded.module);
        self.cached_trace = None;
        journal_swap();
        self.reporter
            .set_source(SpanSource::Project(loaded.sources));
        self.names = loaded.names;
        self.module = loaded.module;
        self.session = loaded.session;
        self.model = loaded.init;
        self.has_input = loaded.has_input;
        self.has_sampled_input = loaded.has_sampled_input;
        self.pending_sampled_input = None;
        self.has_mouse_move = loaded.has_mouse_move;
        self.has_mouse_wheel = loaded.has_mouse_wheel;
        self.has_mouse_button = loaded.has_mouse_button;
        self.has_subscriptions = loaded.has_subscriptions;
        self.prev_tts = None;
        self.asset_progress = None;
        self.delivered_asset_progress = None;
        self.has_physics = loaded.has_physics;
        self.has_soundscape = loaded.has_soundscape;
        self.last_soundscape_json = empty_soundscape_json();
        self.has_ui = loaded.has_ui;
        self.last_view = View::Empty;
        self.ui_handlers.clear();
        self.has_webview = loaded.has_webview;
        self.last_webview = None;
        self.webview_handlers.clear();
        self.options = ShellOptions::new(loaded.config, loaded.settings);
        self.effect_runner = Box::new(RealEffects::new());
        self.deferred_queries.clear();
        self.pending_events.clear();
        self.physics_rt = physics::SteppedPhysics::new();
        self.physics_frame = 0;
        self.recorder = self.recorder.renewed();
        self.recorder.set_job_program(job_program);
        self.next.clear();
        self.last_frame = empty_frame();
        self.drawn = None;
        self.reporter.reset();
        self.reporter.forget_invariant();
        // A reset is a cold start: the model is `init` again and the world was
        // removed, so re-prime it (a hot reload deliberately does NOT — there
        // the world, like the model, survives).
        self.ctx().prime_physics();
        self.platform.on_reload();
    }

    /// Start loading `files` as a new game on the loader thread: linked
    /// here (a link error returns at once), evaluated there.
    fn begin_load(&mut self, files: &[(String, String)]) -> Result<String, String> {
        if files.is_empty() {
            return Err("a pushed project needs at least the entry file".to_string());
        }
        let compiled = compile(files, &self.role, self.release)?;
        let source = std::sync::Arc::new(crate::jobs::ProgramSource::with_mode(files.to_vec(), self.release));
        let reader = self.recorder.job_reader();
        let Some(job) = self.loader.start(source, reader, None) else {
            return self.load_project(files);
        };
        let sources = &compiled.project.sources;
        let render = |span: functor_lang::Span, message: &str| sources.render(span.start, message);
        let view = crate::loading::LoadingView::of_game(&compiled.project.module, compiled.names.loading, render);
        let status = format!("loading {} ({} file(s)) off the frame thread", compiled.path, files.len());
        log::info!("[functor-lang] {status}");
        self.supersede_load();
        self.loading = Some(Loading {
            job,
            compiled,
            files: files.to_vec(),
            screen: Some(crate::loading::LoadScreen::new(view)),
            started: now_ms(),
        });
        Ok(status)
    }

    /// Run heavy reloads on the loader while the program plays (an
    /// interactive shell).
    pub fn load_in_background(mut self) -> Self {
        self.background = true;
        self
    }

    /// Whether a new game is loading (its screen shows, the program waits).
    fn loading_new(&self) -> bool {
        self.loading.as_ref().is_some_and(|loading| loading.screen.is_some())
    }

    /// Reload `files` keeping the model: here, or, when that would evaluate
    /// a heavy def, on the loader while the running program plays. A push
    /// during a new game's load loads it again instead.
    fn reload(&mut self, files: Vec<(String, String)>, from: &str) -> Result<String, String> {
        if self.loading_new() {
            // The new game's load starts over with these files; whoever
            // waits on it still hears when it lands.
            let waiters = std::mem::take(&mut self.load_waiters);
            let begun = self.begin_load(&files);
            self.load_waiters.extend(waiters);
            return begun;
        }
        // A reload still on the loader is older than this push, even one
        // that doesn't compile.
        self.supersede_load();
        let started = now_ms();
        let compiled = compile(&files, &self.role, self.release)?;
        match evaluate(compiled, Some(&self.session), &mut self.costs, self.background)? {
            Evaluation::Loaded(loaded) => {
                let status = self.install_reload(files, loaded, started, from);
                log::info!("[functor-lang] {status}");
                Ok(status)
            }
            Evaluation::Heavy(compiled, def) => self.begin_reload(compiled, files, &def),
        }
    }

    /// Run a reload that must evaluate `def` on the loader.
    fn begin_reload(&mut self, compiled: Compiled, files: Vec<(String, String)>, def: &str) -> Result<String, String> {
        let source = std::sync::Arc::new(crate::jobs::ProgramSource::with_mode(files.clone(), self.release));
        let Some(job) = self.loader.start(source, self.recorder.job_reader(), Some(&self.session)) else {
            let started = now_ms();
            let loaded = evaluate_now(compiled, Some(&self.session), &mut self.costs)?;
            let status = self.install_reload(files, loaded, started, "");
            log::info!("[functor-lang] {status}");
            return Ok(status);
        };
        let status = format!(
            "reloading {} off the frame thread (it reaches `{def}`, which may be heavy); the running program \
plays until it lands",
            compiled.path
        );
        log::info!("[functor-lang] {status}");
        self.loading = Some(Loading { job, compiled, files, screen: None, started: now_ms() });
        Ok(status)
    }

    /// Swap in a reloaded program; its status line, for the caller to log.
    fn install_reload(&mut self, files: Vec<(String, String)>, loaded: Loaded, started: f64, from: &str) -> String {
        let reused = reused_status(&loaded.reuse, &loaded.sources);
        self.path = files[0].0.clone();
        self.sources = files;
        let (rebound, history_replay) = self.swap_in(loaded);
        let stored = if rebound > 0 {
            format!("; {rebound} stored closure(s) rebound")
        } else {
            String::new()
        };
        let filled = self.reporter.errors().filled_status();
        let history = replay_status(history_replay);
        let status = format!(
            "reloaded {}{from} in {:.2}ms ({reused}model preserved{filled}{stored}{history})",
            self.path,
            now_ms() - started
        );
        status
    }

    /// Install the load in flight once its job has finished. A failed load
    /// keeps the running program.
    fn poll_load_job(&mut self) {
        let Some(loading) = &mut self.loading else { return };
        let Some(outcome) = loading.job.take() else { return };
        let loading = self.loading.take().expect("checked above");
        let adopting = now_ms();
        let files = loading.files;
        let previous = loading.screen.is_none().then_some(&self.session);
        let result = adopt(loading.compiled, outcome, previous, &mut self.costs);
        let result = match (result, loading.screen) {
            (Ok(loaded), Some(_)) => {
                self.path = files[0].0.clone();
                self.sources = files;
                self.reset_in(loaded);
                // A load: no `reload.last` describes it.
                self.reporter.note_untracked();
                self.loaded_role = self.role.clone();
                Ok(format!(
                    "loaded {} in {:.0} ms ({:.1} ms on the frame thread; model initialized)",
                    self.path,
                    now_ms() - loading.started,
                    now_ms() - adopting
                ))
            }
            (Ok(loaded), None) => {
                let status = self.install_reload(files, loaded, loading.started, " off the frame thread");
                Ok(format!("{status}; {:.1} ms of it on the frame thread", now_ms() - adopting))
            }
            (Err(message), screen) => {
                if screen.is_some() {
                    self.role = self.loaded_role.clone();
                }
                log::error!("[functor-lang] load failed, keeping the running program: {message}");
                Err(message)
            }
        };
        if let Ok(status) = &result {
            log::info!("[functor-lang] {status}");
        }
        for done in std::mem::take(&mut self.load_waiters) {
            done(result.clone());
        }
    }

    /// Drop the load in flight (its job stops), telling its waiters.
    fn supersede_load(&mut self) {
        if self.loading.take().is_some() {
            for done in std::mem::take(&mut self.load_waiters) {
                done(Err("superseded by a newer load".to_string()));
            }
        }
    }

    /// The screen of the load in flight (tests).
    #[cfg(test)]
    pub(crate) fn load_screen(&self) -> Option<&crate::loading::LoadScreen> {
        self.loading.as_ref().and_then(|loading| loading.screen.as_ref())
    }

    /// Bundle this producer's per-frame state into the shared [`FrameCtx`]
    /// (docs/time-travel.md T6a) — the frame body and its helpers (`absorb`,
    /// `pump_subscriptions`, `step_physics`, `deliver_*`) live there, one copy
    /// for all shells. A cheap borrow-only view, rebuilt per call.
    fn ctx(&mut self) -> FrameCtx<'_> {
        FrameCtx {
            session: &self.session,
            names: &self.names,
            model: &mut self.model,
            model_revision: &mut self.model_revision,
            physics_rt: &mut self.physics_rt,
            physics_frame: &mut self.physics_frame,
            recorder: &mut self.recorder,
            effect_runner: &mut *self.effect_runner,
            deferred_queries: &mut self.deferred_queries,
            pending_events: &mut self.pending_events,
            live_conn_keys: &mut self.live_conn_keys,
            connect_retries: &mut self.connect_retries,
            live_mic: &mut self.live_mic,
            prev_tts: &mut self.prev_tts,
            next: &mut self.next,
            has_physics: self.has_physics,
            has_subscriptions: self.has_subscriptions,
            asset_progress: self.asset_progress.clone(),
            delivered_asset_progress: &mut self.delivered_asset_progress,
            suppress_outbound: false,
            reporter: &mut self.reporter,
        }
    }
}

impl GameProducer for FunctorLangEmbeddedGame {
    // File-watch hot reload needs a filesystem; the PUSH path below is the
    // embedded producer's reload.
    // A reload that ran on the loader lands here, between frames; a new
    // game waits for the shell's `poll_load`.
    fn check_hot_reload(&mut self, _frame_time: FrameTime) {
        if !self.loading_new() {
            self.poll_load_job();
        }
    }

    fn poll_load(&mut self) {
        self.poll_load_job();
    }

    fn begin_load_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        self.begin_load(files)
    }

    fn load_pending(&self) -> bool {
        self.loading.is_some()
    }

    fn when_loaded(&mut self, done: crate::protocol::LoadWaiter) {
        match self.loading {
            Some(_) => self.load_waiters.push(done),
            None => done(Ok("loaded".to_string())),
        }
    }

    fn uses_captured_mouse_input(&self) -> bool {
        self.has_mouse_move || self.has_mouse_wheel || self.has_mouse_button
    }

    fn push_asset_progress(&mut self, progress: crate::asset::AssetProgress) {
        // Stored, not delivered here: the producer compares it against what
        // the game last saw during the frame's subscription phase.
        self.asset_progress = Some(progress);
    }

    fn project_sources(&self) -> Option<crate::debug_protocol::ProjectSources> {
        // Every source this producer has ever run arrived over the wire, so
        // its own buffers ARE the truth.
        Some(self.sources.clone())
    }

    fn reload_source(&mut self, source: &str) -> Result<String, String> {
        // The editor push path (docs/functor-lang.md D4), same semantics as the
        // desktop runner's `POST /reload-source`: model preserved, a broken
        // push keeps the old program (and the error goes back to the pusher,
        // who is looking at the source that caused it).
        // The push replaces the ENTRY buffer; siblings keep their last-pushed
        // text. A load failure leaves `self.sources` untouched. During a load
        // job, the push edits that project.
        let mut sources = match &self.loading {
            Some(loading) => loading.files.clone(),
            None => self.sources.clone(),
        };
        if let Some(entry) = sources.first_mut() {
            entry.1 = source.to_string();
        } else {
            sources.push((self.path.clone(), source.to_string()));
        }
        self.reload(sources, " from pushed source")
    }

    fn set_entry_role(&mut self, role: EntryRole) -> Option<EntryRole> {
        Some(std::mem::replace(&mut self.role, role))
    }

    fn entry_role(&self) -> Option<EntryRole> {
        Some(self.role.clone())
    }

    fn reload_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        // The multi-file push path: the pusher owns the WHOLE file set, so —
        // unlike `reload_source`, which swaps the entry and keeps the
        // last-pushed siblings — this replaces every module. Entry first,
        // then siblings; same keep-old-program-on-failure semantics.
        if files.is_empty() {
            return Err("a pushed project needs at least the entry file".to_string());
        }
        self.reload(files.to_vec(), &format!(" ({} file(s)) from pushed project", files.len()))
    }

    fn load_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        if files.is_empty() {
            return Err("a pushed project needs at least the entry file".to_string());
        }
        let started = now_ms();
        let loaded = load_source(files, &self.role, self.release, None, &mut self.costs)?;
        self.sources = files.to_vec();
        self.path = files[0].0.clone();
        self.reset_in(loaded);
        // A load: no `reload.last` describes it.
        self.reporter.note_untracked();
        self.loaded_role = self.role.clone();
        let status = format!(
            "loaded {} ({} file(s)) from pushed project in {:.2}ms (model initialized)",
            self.path,
            files.len(),
            now_ms() - started
        );
        log::info!("[functor-lang] {status}");
        Ok(status)
    }

    fn reset(&mut self) -> Result<String, String> {
        if self.loading.is_some() {
            return Err("a load is in flight; reset once it lands".to_string());
        }
        let started = now_ms();
        let loaded = load_source(&self.sources, &self.role, self.release, Some(&self.session), &mut self.costs)?;
        self.reset_in(loaded);
        self.reporter.note_untracked();
        let status = format!("reset {} in {:.2}ms (model initialized)", self.path, now_ms() - started);
        log::info!("[functor-lang] {status}");
        Ok(status)
    }

    /// Coupled scene rewind — delegated to the shared [`SceneRecorder`]
    /// (docs/time-travel.md T1), identical to the other producers.
    fn rewind_scene_to(&mut self, target: u64) -> Result<String, String> {
        let result = self.ctx().rewind_scene_to(target);
        if result.is_ok() {
            // The scrubbed frame is a historical one whose journal we didn't
            // keep — report it honestly as empty invocations.
            self.last_frame_journal.clear();
            self.cached_trace = None;
            self.drawn = None;
        }
        result
    }

    fn seek_scene_to(&mut self, target: u64) -> Result<String, String> {
        let result = self.ctx().seek_scene_to(target);
        if result.is_ok() {
            // The paused frame changed — clear the last-frame journal and cache
            // so the trace reflects the scrubbed frame.
            self.last_frame_journal.clear();
            self.cached_trace = None;
            self.drawn = None;
        }
        result
    }

    fn current_scene_frame(&self) -> Option<u64> {
        self.recorder.current_scene_frame()
    }

    fn state_frame(&self) -> Option<u64> {
        Some(self.recorder.shown_frame())
    }

    fn scene_frame_range(&self) -> Option<(u64, u64)> {
        self.recorder.scene_frame_range()
    }

    fn recorded_inputs_at(&self, rendered_frame: u64) -> Vec<crate::RecordedInput> {
        self.recorder.inputs_at(rendered_frame)
    }

    fn recorded_frame_time_at(&self, rendered_frame: u64) -> Option<FrameTime> {
        self.recorder.frame_time_at(rendered_frame)
    }

    fn scene_timeline_generation(&self) -> u64 {
        self.recorder.generation()
    }

    fn scene_branches(&self) -> Vec<u64> {
        self.recorder.branches().to_vec()
    }

    fn scene_program_revision(&self) -> u64 {
        self.recorder.program_revision()
    }

    fn held_input(&self) -> crate::InputSnapshot {
        self.recorder.held_input(&self.next)
    }

    fn set_releases(&mut self, releases: Vec<crate::RecordedInput>) {
        self.recorder.set_releases(releases);
    }

    fn current_scene_tts(&self) -> Option<f64> {
        self.recorder.current_scene_frame_tts()
    }

    fn failure_details(&self, frame: u64) -> crate::failure_caption::FailureDetails {
        crate::functor_lang_producer::failure_details(&self.recorder, &self.reporter, frame)
    }

    fn recorded_frames(&self, picks: &[u64]) -> Vec<(u64, Frame, FrameTime)> {
        crate::functor_lang_producer::recorded_frames(
            &self.session,
            &self.names,
            &self.recorder,
            &self.physics_rt,
            self.has_physics,
            picks,
        )
    }

    /// Backward-trailing (docs/time-travel.md T6e) — delegated to the shared
    /// producer body (`functor_lang_producer::history_frames`), identical to
    /// the other producers.
    fn history_frames(&self, divisions: usize, dt: f32) -> Vec<(Frame, FrameTime)> {
        crate::functor_lang_producer::history_frames(
            &self.session,
            &self.names,
            &self.recorder,
            &self.physics_rt,
            self.has_physics,
            divisions,
            dt,
        )
    }

    /// Forward-ghosting (docs/time-travel.md T6d) — delegated to the shared
    /// producer body (`functor_lang_producer::ghost_frames`), identical to the
    /// other producers.
    fn ghost_frames(
        &self,
        divisions: usize,
        dt: f32,
        start_tts: f64,
        script_inputs: Option<&[Vec<crate::RecordedInput>]>,
    ) -> Vec<(Frame, FrameTime)> {
        crate::functor_lang_producer::ghost_frames(
            &self.session,
            &self.names,
            &self.model,
            &self.recorder,
            self.has_physics,
            self.has_subscriptions,
            self.prev_tts,
            divisions,
            dt,
            start_tts,
            script_inputs,
        )
    }

    fn tick(&mut self, frame_time: FrameTime) {
        if self.loading_new() {
            return;
        }
        // The whole MVU frame body lives in the shared `FrameCtx`
        // (docs/time-travel.md T6a), run as one call — like the web producer,
        // there is no per-frame perf timing to split it at the physics
        // boundary (the C6 perf gate measures on desktop).
        let sampled_input = self.pending_sampled_input.take();
        self.ctx().run_frame(frame_time, sampled_input.as_ref());
        // A real frame ran: swap its journal into `last_frame_journal`
        // (leaving a fresh armed journal) and drop the cached trace (the frame
        // advanced). A paused frame never reaches here, so its last real frame
        // is kept.
        if let Some(journal) = journal_swap() {
            // The ring shares the frame's entries (Rc-cloned args — cheap);
            // coverage replays them lazily at pause time.
            let frame = self.recorder.current_scene_frame().unwrap_or(0);
            self.journal_ring.push_back((frame, journal.clone()));
            while self.journal_ring.len() > crate::inspector::COVERAGE_RING_FRAMES {
                self.journal_ring.pop_front();
            }
            self.last_frame_journal = journal;
        }
        self.cached_trace = None;
    }

    fn samples_input(&self) -> bool {
        self.has_sampled_input
    }

    fn sampled_input(&mut self, snapshot: &crate::InputSnapshot) {
        self.pending_sampled_input = Some(snapshot.clone());
    }

    fn key_event(&mut self, code: i32, is_down: bool) {
        // The optional `input` entry point: (model, key, isDown) => model.
        // Keys cross as the built-in `Key` module's variants (`Key.W`,
        // `Key.Up`, `Key.Num0`) — mirrors the other producers.
        if !self.has_input {
            return;
        }
        let Some(key_value) = crate::key_input_value(code) else {
            return; // unrecognized code / Key::Unknown — never delivered.
        };
        let args = vec![self.model.clone(), key_value, Value::Bool(is_down)];
        match self.session.call(self.names.input, args, &mut FunctorHost) {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.input, &err),
        }
        // Buffer the raw event for the frame-indexed input log (T6b): flushed
        // into the recorder by `record_frame`, replayed by the forward-step.
        self.next
            .push(Entry::Input(crate::RecordedInput::Key { code, is_down }));
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        if !self.has_mouse_move {
            return;
        }
        let args = vec![
            self.model.clone(),
            Value::Number(x as f64),
            Value::Number(y as f64),
        ];
        match self
            .session
            .call(self.names.mouse_move, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_move, &err),
        }
        self.next
            .push(Entry::Input(crate::RecordedInput::MouseMove { x, y }));
    }

    fn mouse_wheel(&mut self, delta: i32) {
        if !self.has_mouse_wheel {
            return;
        }
        let args = vec![self.model.clone(), Value::Number(delta as f64)];
        match self
            .session
            .call(self.names.mouse_wheel, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_wheel, &err),
        }
        self.next
            .push(Entry::Input(crate::RecordedInput::MouseWheel { delta }));
    }

    fn mouse_button(&mut self, button: i32, is_down: bool) {
        // The optional `mouseButton` entry point: (model, button, isDown) =>
        // model. Buttons cross as the built-in `Mouse` module's variants
        // (`Mouse.Left`) — mirrors the other producers.
        if !self.has_mouse_button {
            return;
        }
        let Some(button_value) = crate::mouse_button_input_value(button) else {
            return; // unrecognized code / MouseButton::Unknown — never delivered.
        };
        let args = vec![self.model.clone(), button_value, Value::Bool(is_down)];
        match self
            .session
            .call(self.names.mouse_button, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_button, &err),
        }
        self.next
            .push(Entry::Input(crate::RecordedInput::MouseButton {
                button,
                is_down,
            }));
    }

    fn ui_event(&mut self, event: crate::ui::UiEvent) {
        // No `ui` hook → no widgets to have interacted with; drop silently
        // (mirrors the has_input gates above).
        if !self.has_ui {
            return;
        }
        // The table is moved out for the call — `ctx()` borrows every other
        // producer field mutably — and restored after.
        let handlers = std::mem::take(&mut self.ui_handlers);
        self.ctx().deliver_ui_event(&handlers, &event);
        self.ui_handlers = handlers;
        // Buffer for the frame-indexed input log (T6b), like key events, so a
        // replay re-delivers the interaction.
        self.next
            .push(Entry::Input(crate::RecordedInput::UiEvent(event)));
    }

    fn webview_event(&mut self, event: crate::ui::UiEvent) {
        // The `ui_event` shape, against the webview's own handler table.
        if !self.has_webview {
            return;
        }
        let handlers = std::mem::take(&mut self.webview_handlers);
        self.ctx().deliver_ui_event(&handlers, &event);
        self.webview_handlers = handlers;
        // Its own variant, so replay resolves against the webview handler table.
        self.next
            .push(Entry::Input(crate::RecordedInput::WebviewEvent(event)));
    }

    fn render_at(&mut self, frame_time: FrameTime, alpha: f32) -> Frame {
        self.settle_invariant();
        if let Some(Loading { job, screen: Some(screen), .. }) = &mut self.loading {
            screen.advance(job.progress());
            return screen.frame(frame_time.tts as f64);
        }
        // While scrubbing, draw at the scrubbed frame's recorded `tts` so
        // `tts`-driven visuals rewind with the model; live play uses the real
        // clock (docs/time-travel.md).
        let tts = self
            .recorder
            .scrub_render_tts()
            .unwrap_or(frame_time.tts as f64);
        // Scrubbing pauses the clock, so a scrubbed frame gets alpha 0.
        let args = crate::functor_lang_producer::draw_args(
            &self.session,
            self.names.draw,
            self.model.clone(),
            tts,
            alpha,
        );
        match self.session.call(self.names.draw, args, &mut FunctorHost) {
            Ok(value) => match frame_value(&value) {
                Some(frame) => {
                    self.last_frame = frame.clone();
                    self.drawn = Some(Drawn {
                        model: self.model.clone(),
                        tts,
                        alpha,
                        frame: self.recorder.shown_frame(),
                    });
                    // A live draw clears any draw-error overlay: the shell is
                    // rendering again (a transient/first-frame error recovers).
                    self.platform.set_draw_overlay(None);
                }
                None => {
                    let rendered = self.reporter.draw_not_a_frame(self.names.draw, value.kind_name());
                    self.platform.set_draw_overlay(Some(&rendered));
                }
            },
            Err(err) => {
                let rendered = self.reporter.render_frame_error(self.names.draw, &err);
                self.platform.set_draw_overlay(Some(&rendered));
                self.reporter.draw_error(self.names.draw, &err);
            }
        }
        // One frame of the `Scene.memo` clock: evicts sites `draw` stopped using.
        crate::functor_lang_prelude::sweep_scene_memos();
        // Draw-eval handlers are display-only: drop them so they neither
        // accumulate across frames nor pollute the ui/webview tables below.
        if crate::functor_lang_prelude::drop_draw_eval_ui_handlers() {
            self.reporter
                .report_once(crate::functor_lang_prelude::DRAW_EVAL_HANDLERS_WARNING.to_string());
        }
        // The optional HUD, evaluated beside `draw` (same settled model) and
        // cached — `ui()` is a `&self` accessor, and errors need `&mut`
        // dedupe. A bad `ui` keeps the last good view (the last_frame rule).
        if self.has_ui {
            match self
                .session
                .call(self.names.ui, vec![self.model.clone()], &mut FunctorHost)
            {
                Ok(value) => match view_value(&value) {
                    Some(view) => {
                        self.last_view = view.clone();
                        // The evaluation registered this tree's widget handlers
                        // — adopt them in lockstep with the view they address.
                        self.ui_handlers = take_ui_handlers();
                    }
                    None => {
                        let _ = take_ui_handlers();
                        self.reporter.report_once(format!(
                            "[functor-lang] {} must return a View (Ui.text / Ui.column / Ui.panel), got {}",
                            self.names.ui,
                            value.kind_name()
                        ))
                    }
                },
                Err(err) => {
                    // A failed evaluation keeps the last good view AND its
                    // handlers; drop the partial table it registered.
                    let _ = take_ui_handlers();
                    self.reporter.draw_error(self.names.ui, &err)
                }
            }
        }
        // The optional webview, evaluated beside `draw` like `ui` — same
        // caching, same handler-adoption lockstep, its own handler table.
        if self.has_webview {
            match self.session.call(
                self.names.webview,
                vec![self.model.clone()],
                &mut FunctorHost,
            ) {
                Ok(value) => match html_node_value(&value) {
                    Some(node) => {
                        self.webview_handlers = take_webview_handlers(node);
                        self.last_webview = Some(node.clone());
                    }
                    None => {
                        let _ = take_ui_handlers();
                        self.reporter.report_once(format!(
                            "[functor-lang] {} must return an Html node (Html.div / Html.text / …), got {}",
                            self.names.webview,
                            value.kind_name()
                        ))
                    }
                },
                Err(err) => {
                    let _ = take_ui_handlers();
                    self.reporter.draw_error(self.names.webview, &err)
                }
            }
        }
        // The optional soundscape, evaluated beside `draw` (same settled
        // model) and cached — `audio_scene_json` is a `&self` accessor, and
        // errors need `&mut` dedupe (the `ui` pattern).
        if self.has_soundscape {
            match self.session.call(
                self.names.sound_scape,
                vec![self.model.clone()],
                &mut FunctorHost,
            ) {
                Ok(value) => match audio_scene_of(&value) {
                    Some(scene) => self.last_soundscape_json = crate::audio::scene_to_json(scene),
                    None => self.reporter.report_once(format!(
                        "[functor-lang] {} must return an AudioScene (AudioScene.create), got {}",
                        self.names.sound_scape,
                        value.kind_name()
                    )),
                },
                Err(err) => self.reporter.draw_error(self.names.sound_scape, &err),
            }
        }
        self.options
            .evaluate(&self.session, &self.names, &self.model, &mut self.reporter);
        // On failure this is the last good frame — a bad draw must not blank
        // the screen.
        self.last_frame.clone()
    }

    fn open_ui_slots(&self) -> Vec<bool> {
        crate::functor_lang_prelude::open_slots(&self.session, self.names.update, &self.ui_handlers)
    }

    fn open_webview_slots(&self) -> Vec<bool> {
        crate::functor_lang_prelude::open_slots(&self.session, self.names.update, &self.webview_handlers)
    }

    fn ui(&self) -> View {
        match &self.loading {
            Some(Loading { screen: Some(screen), .. }) => screen.ui(),
            _ => self.last_view.clone(),
        }
    }

    fn webview(&self) -> Option<HtmlNode> {
        self.last_webview.clone()
    }

    fn config(&self) -> Option<GameConfig> {
        self.options.config()
    }

    fn settings(&self) -> Option<GameSettings> {
        self.options.settings()
    }

    fn state_debug(&self) -> String {
        self.model.to_string()
    }

    fn state_json(&self) -> serde_json::Value {
        crate::functor_lang_prelude::value_to_json(&self.model)
    }

    fn state_fields(&self, names: &[String]) -> serde_json::Value {
        crate::functor_lang_prelude::state_fields(&self.model, names)
    }

    fn pointing_at(&mut self) -> Option<String> {
        let frame = self.recorder.shown_frame();
        crate::functor_lang_producer::pointing_at(&self.session, &self.names, &self.model, frame, &mut self.reporter)
    }

    fn model_revision(&self) -> u64 {
        self.model_revision
    }

    fn step_errors(&self) -> Option<&crate::step_errors::ErrorLog> {
        Some(self.reporter.errors())
    }

    fn invariant_violation(&self) -> Option<crate::debug_protocol::InvariantViolation> {
        self.reporter.invariant().cloned()
    }

    fn invariant_failures(&self) -> u64 {
        self.reporter.invariant_failures()
    }

    fn settle_invariant(&mut self) {
        self.reporter.settle_invariant_shown(&self.recorder);
    }

    /// The paused-inspector trace (visual-debugger PR2b), same contract and
    /// caching as the other producers: the byte-stable stub while playing, and
    /// a lazily built + cached full doc while paused.
    fn inspector_trace(&mut self, paused: bool) -> String {
        if !paused {
            return build_trace_doc(false, 0, 0.0, &self.source_hashes, &[], None, &self.session);
        }
        if let Some(cached) = &self.cached_trace {
            return cached.clone();
        }
        let frame = self.recorder.current_scene_frame().unwrap_or(0);
        let tts = self.recorder.current_scene_frame_tts().unwrap_or(0.0);
        // Draw is pure and never journaled; the builder replays it once
        // against the frozen model so the render pass is inspectable too.
        let draw_args = crate::functor_lang_producer::draw_args(
            &self.session,
            self.names.draw,
            self.model.clone(),
            tts,
            0.0,
        );
        let ring: Vec<(u64, Vec<JournalEntry>)> = self.journal_ring.iter().cloned().collect();
        let json = crate::inspector::build_trace_doc_with_coverage(
            true,
            frame,
            tts,
            &self.source_hashes,
            &self.last_frame_journal,
            Some((self.names.draw, &draw_args)),
            &ring,
            &self.runnable,
            &self.session,
        );
        self.cached_trace = Some(json.clone());
        json
    }

    fn pick_source(
        &mut self,
        pointer: crate::source_pick::Pointer,
    ) -> Result<crate::debug_protocol::Pick, String> {
        source_pick::pick_drawn(
            self.drawn.as_ref().filter(|_| !self.loading_new()),
            &self.module,
            &self.session,
            self.names.draw,
            self.reporter.source().project(),
            pointer,
        )
    }

    fn function_profile(
        &self,
        frames: u32,
        times: Vec<functor_lang::profile::CallTime>,
    ) -> Result<crate::function_profile::FunctionProfile, String> {
        let sources = self.reporter.source().project().ok_or("no program is loaded")?;
        Ok(crate::function_profile::report(&self.module, sources, frames, times))
    }

    fn net_drain_commands(&self) -> String {
        // HttpRequest commands (Effect.httpGet/httpPost), which the shell
        // performs.
        crate::net::drain_commands_json()
    }
    fn net_push_http_response(&mut self, token: i32, status: i32, body: String) {
        self.ctx()
            .push_arrival(Arrival::http_response(token, status, body));
    }
    fn net_push_http_error(&mut self, token: i32, message: String) {
        self.ctx().push_arrival(Arrival::http_error(token, message));
    }
    fn audio_drain_commands(&self) -> String {
        // One-shot commands (Effect.play/playAt/playThen); the shell's audio
        // host plays them (or drains-and-drops without one).
        crate::audio::drain_commands_json()
    }
    fn audio_scene_json(&self) -> String {
        // The continuous soundscape, evaluated + cached in `render` (the `ui`
        // pattern) so this stays a cheap `&self` read.
        self.last_soundscape_json.clone()
    }
    fn net_drain_conn_commands(&self) -> String {
        crate::net::drain_conn_commands_json()
    }
    fn net_push_connected(&mut self, key: String, conn: i32) {
        self.ctx()
            .push_arrival(Arrival::net(key, NetEventKind::Connected, conn, String::new()));
    }
    fn net_push_conn_message(&mut self, key: String, conn: i32, text: String) {
        self.ctx()
            .push_arrival(Arrival::net(key, NetEventKind::Message, conn, text));
    }
    fn net_push_disconnected(&mut self, key: String, conn: i32) {
        self.ctx()
            .push_arrival(Arrival::net(key, NetEventKind::Disconnected, conn, String::new()));
    }
    fn net_push_conn_error(&mut self, key: String, conn: i32, message: String) {
        self.ctx()
            .push_arrival(Arrival::net(key, NetEventKind::Error, conn, message));
    }
    fn mic_push_event(&mut self, key: String, event: crate::microphone::MicEvent) {
        self.ctx().push_arrival(Arrival::Mic { key, event });
    }
    fn audio_push_finished(&mut self, token: i32) {
        self.ctx()
            .push_arrival(Arrival::AudioFinished(token as u64));
    }

    // preload_drain_commands: the trait default drains the shared queue.
    fn preload_push_settled(&mut self, token: u64) {
        self.ctx().push_arrival(Arrival::PreloadSettled(token));
    }

    fn quit(&mut self) {
        let mut ctx = self.ctx();
        ctx.close_all_connections();
        ctx.cancel_mic();
    }
}

/// The embedded `Reporter` sink: per-frame problems go through the `log`
/// facade (the shell owns the logger).
fn report_to_log(message: &str) {
    log::error!("{message}");
}

/// The silent soundscape's wire form — the default before/without a
/// `soundScape` hook (matches `AudioScene::default()` serialized).
fn empty_soundscape_json() -> String {
    "{\"sources\":[]}".to_string()
}

fn empty_frame() -> Frame {
    use cgmath::{Matrix4, SquareMatrix};
    Frame::new(
        crate::Camera::default(),
        crate::Scene3D {
            obj: crate::SceneObject::Group(vec![]),
            xform: Matrix4::identity(),
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const BOOT: &str = r#"
let init = { spin: 0.0 }

let tick = (model, dt, tts) => { spin: model.spin + dt }

let draw = (model, tts) =>
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(6.0, 4.0, -8.0), Vec3.make(0.0, 0.5, 0.0)),
    Scene.group([
      Scene.cube() |> Scene.rotateY(Angle.radians(model.spin))
    ]),
    [Light.ambient(Color.rgb(0.2, 0.2, 0.2))])
"#;

    fn frame_time(tts: f32, dts: f32) -> FrameTime {
        FrameTime { tts, dts }
    }

    /// A rig at `x = steps`, drawn at `lerp(prev, cur, alpha)` — the camera eye
    /// carries the drawn x.
    pub(crate) const INTERPOLATED: &str = r#"
let init = { prev: 0.0, cur: 0.0 }
let tick = (model, dt, tts) => { prev: model.cur, cur: model.cur + 1.0 }
let draw = (model, tts, alpha) =>
  Frame.create(
    Camera3D.lookAt(
      Vec3.make(model.prev + (model.cur - model.prev) * alpha, 0.0, -5.0),
      Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;

    /// `GET /ui`: each enabled control takes the event it names, and each
    /// disabled one refuses it, however the view was put together.
    #[test]
    fn the_controls_listed_are_the_ones_that_work() {
        use crate::ui::{UiEvent, UiEventKind};
        use crate::ui_controls::{list, UiQuery, UiTrees};
        const GAME: &str = r#"
type Msg = | Add | Buy | Speed(v: float) | Name(s: string) | Page | Note(s: string)
let init = { adds: 0.0, buys: 0.0, speed: 0.0, name: "", pages: 0.0, note: "" }
let tick = (m, dt, tts) => m
let update = (m, msg) =>
  match msg with
  | Add => { m with adds: m.adds + 1.0 }
  | Buy => { m with buys: m.buys + 1.0 }
  | Speed(v) => { m with speed: v }
  | Name(s) => { m with name: s }
  | Page => { m with pages: m.pages + 1.0 }
  | Note(s) => { m with note: s }
let ui = (m) =>
  let add = Ui.button("add", Add) in
  let buy = Ui.button("buy", Buy) in
  Ui.column([add, buy, Ui.disabled(true, buy), Ui.slider(0.0, 5.0, m.speed, Speed), Ui.textInput(m.name, Name)])
let webview = (m) =>
  Html.div([], [Html.button([Attr.onClick(Page)], [Html.text("page")]), Html.input([Attr.onInput(Note)])])
let draw = (m, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;
        let mut game = embedded(GAME);
        let time = frame_time(0.0, 0.1);
        game.tick(time.clone());
        game.render(time.clone());
        let controls = list(&UiTrees::of(&game), UiQuery::parse("").unwrap()).controls.items;
        let enabled: Vec<_> = controls.iter().map(|control| (control.slot, control.enabled)).collect();
        // `buy` is shown twice, and disabling one disables the slot they share.
        assert_eq!(enabled, [(0, true), (1, false), (1, false), (2, true), (3, true), (0, true), (1, true)]);
        for control in controls {
            let kind = match control.kind {
                "slider" => UiEventKind::SliderChanged(4.0),
                "text_input" => UiEventKind::TextChanged("kit".into()),
                _ => UiEventKind::Clicked,
            };
            let event = UiEvent { slot: control.slot, kind };
            match control.event {
                "ui_event" => game.ui_event(event),
                _ => game.webview_event(event),
            }
        }
        game.tick(time);
        assert_eq!(
            game.state_json(),
            serde_json::json!({ "adds": 1.0, "buys": 0.0, "speed": 4.0, "name": "kit", "pages": 1.0, "note": "kit" })
        );

        let mut deaf = embedded(&GAME.replace("let update =", "let unused ="));
        deaf.render(frame_time(0.0, 0.1));
        let controls = list(&UiTrees::of(&deaf), UiQuery::parse("").unwrap()).controls.items;
        assert!(controls.len() == 7 && controls.iter().all(|control| !control.enabled), "nothing receives them");
    }

    /// A disabled control in the webview refuses its event, and `GET /ui` says
    /// so. A slot also shown on an enabled control still works from there.
    #[test]
    fn a_disabled_webview_control_refuses_its_event() {
        use crate::ui::{UiEvent, UiEventKind};
        use crate::ui_controls::{list, UiQuery, UiTrees};
        const GAME: &str = r#"
type Msg = | Hit(name: string) | Typed(text: string)
let init = { hits: [], locked: true }
let tick = (m, dt, tts) => m
let update = (m, msg) =>
  match msg with
  | Hit("unlock") => { m with locked: false }
  | Hit(name) => { m with hits: List.append([name], m.hits) }
  | Typed(text) => { m with hits: List.append([text], m.hits) }
let webview = (m) =>
  let off = if m.locked then [Attr.attr("disabled", "")] else [] in
  let shared = Attr.onClick(Hit("shared")) in
  // Its other element is text in a textarea, which nobody can click.
  let quoted = Attr.onClick(Hit("quoted")) in
  Html.div([Attr.onClick(Hit("page"))], [
    Html.button(List.append(off, [Attr.onClick(Hit("buy"))]), [
      Html.span([Attr.onClick(Hit("inside"))], [Html.text("Buy")])]),
    Html.input(List.append(off, [Attr.onInput(Typed)])),
    Html.element("fieldset", off, [
      Html.element("legend", [], [Html.button([Attr.onClick(Hit("legend"))], [])]),
      Html.button([Attr.onClick(Hit("fenced"))], []),
      Html.div([Attr.onClick(Hit("div"))], []),
      Html.button([shared], [])]),
    Html.button([shared], []),
    Html.button(List.append(off, [quoted]), []),
    Html.element("textarea", [], [Html.span([quoted], [])]),
    Html.button([Attr.onClick(Hit("unlock"))], [Html.text("unlock")])])
let draw = (m, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;
        let mut game = embedded(GAME);
        let time = frame_time(0.0, 0.1);
        // Use every control listed, `unlock` last.
        let mut use_all = |game: &mut FunctorLangEmbeddedGame| {
            game.render(time.clone());
            let controls = list(&UiTrees::of(game), UiQuery::parse("").unwrap()).controls.items;
            for control in &controls {
                let kind = match control.kind {
                    "text_input" => UiEventKind::TextChanged("typed".into()),
                    _ => UiEventKind::Clicked,
                };
                game.webview_event(UiEvent { slot: control.slot, kind });
            }
            controls.iter().map(|control| control.enabled).collect::<Vec<_>>()
        };
        // page, buy, inside, typed, legend, fenced, div, shared twice, quoted, unlock.
        let enabled = use_all(&mut game);
        assert_eq!(enabled, [true, false, false, false, true, false, true, false, true, false, true]);
        // `shared` is one slot: its event arrives for both, by the enabled one.
        assert_eq!(game.state_json()["hits"], serde_json::json!(["page", "legend", "div", "shared", "shared"]));
        assert!(use_all(&mut game).iter().all(|enabled| *enabled), "unlocked");
        assert_eq!(game.state_json()["hits"].as_array().unwrap().len(), 5 + 10);
    }

    /// The headset's `POST /pick`: the model, time and alpha of the last frame
    /// drawn, not `init`'s, and a hand's aim from the sample. The running game
    /// goes on as if never asked.
    #[test]
    fn a_hand_picks_the_code_behind_the_last_frame() {
        use crate::haptics::Hand;
        use crate::source_pick::Pointer;
        use crate::{TrackingPose, XrControllerSnapshot, XrInputSnapshot};
        // Each is ahead only once `tick` has run, at tts 2, or at alpha 0.5.
        const GAME: &str = r#"
type Msg = | Clicked
let init = { x: 50.0, clicks: 0.0 }
let tick = (m, dt, tts) => { m with x: m.clicks * 50.0 }
let update = (m, msg) => { x: 50.0, clicks: m.clicks + 1.0 }
let ui = (m) => Ui.button("go", Clicked)
let at = (x, z, shape) => shape |> Scene.translate(Vec3.make(x, 0.0, z))
let draw = (m, tts, alpha) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.group([
      Scene.cube() |> at(m.x, 0.0),
      Scene.sphere() |> at((tts - 2.0) * 50.0, 5.0),
      Scene.cylinder() |> at((alpha - 0.5) * 50.0, 10.0),
      Scene.memo("far", 15.0, (z) => Scene.cube() |> at(0.0, z))]))
"#;
        let files = vec![("game.fun".to_string(), GAME.to_string())];
        let mut game =
            FunctorLangEmbeddedGame::create(files, Box::new(NativePlatform)).expect("loads");
        let xr = XrInputSnapshot {
            right: XrControllerSnapshot {
                aim: Some(TrackingPose::IDENTITY),
                ..Default::default()
            },
            ..Default::default()
        };
        let right = Pointer::from_hand(&xr, Hand::Right, false).unwrap();
        let untracked = Pointer::from_hand(&xr, Hand::Left, false).unwrap_err();
        assert!(untracked.contains("left"));
        let not_drawn = |game: &mut FunctorLangEmbeddedGame| {
            game.pick_source(right).unwrap_err().contains("nothing drawn")
        };
        assert!(not_drawn(&mut game));

        let time = frame_time(2.0, 0.1);
        let seen = |game: &mut FunctorLangEmbeddedGame, frame: &Frame| {
            let frame = serde_json::to_value(frame).unwrap();
            (frame, game.state_json(), game.state_frame(), game.model_revision())
        };
        game.tick(time.clone());
        let drawn = game.render_at(time.clone(), 0.5);
        let before = seen(&mut game, &drawn);

        let pick = game.pick_source(right).unwrap();
        assert_eq!(Some(pick.frame), game.state_frame());
        let (hit, source) = (pick.hit.unwrap(), pick.source.unwrap());
        assert_eq!((hit.position, hit.distance), ([0.0, 0.0, -0.5], 4.5));
        assert_eq!(source["hit"]["source"]["line"], 12, "{source:#}");
        let behind = source["behind"].as_array().unwrap();
        let lines: Vec<_> = behind.iter().map(|b| b["source"]["line"].clone()).collect();
        assert_eq!(lines, [13, 14, 15], "{source:#}");
        let away = Pointer::Controller {
            aim: TrackingPose::new([0.0, 20.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            head: TrackingPose::IDENTITY,
            feed_composited: false,
        };
        assert_eq!(game.pick_source(away).unwrap().hit, None);

        // The last frame's button still delivers; the next frame is the same.
        assert_eq!(game.ui_handlers.len(), 1);
        let again = game.render_at(time.clone(), 0.5);
        assert_eq!(seen(&mut game, &again), before);
        game.pick_source(right).unwrap();
        game.ui_event(crate::ui::UiEvent {
            slot: 0,
            kind: crate::ui::UiEventKind::Clicked,
        });
        // The click moved the cube, but the picture still shows it ahead.
        assert_eq!(game.state_json()["x"], 50.0);
        let pick = game.pick_source(right).unwrap();
        assert_eq!(pick.source.unwrap()["hit"]["source"]["line"], 12);
        game.tick(time.clone());
        assert_eq!(game.state_json()["clicks"], 1.0);

        // A model shown by a seek or a reset has no draw to replay yet.
        game.render(time.clone());
        game.pick_source(right).unwrap();
        game.seek_scene_to(game.current_scene_frame().unwrap()).unwrap();
        assert!(not_drawn(&mut game));
        game.render(time.clone());
        game.pick_source(right).unwrap();
        game.reload_source(&GAME.replace("Scene.cube()", "Scene.cylinder()")).unwrap();
        assert!(not_drawn(&mut game));
        game.render(time);
        game.pick_source(right).unwrap();
        game.reset().unwrap();
        assert!(not_drawn(&mut game));
    }

    /// Loads `data/level.bin` on demand from `tick` until it lands, from
    /// the second frame (so the replay from frame 0 holds the delivery).
    const FILE_LOAD: &str = r#"
type Msg = | Loaded(r: Result.t<Bytes.t, File.error>)
let init = { n: 0.0, size: -1.0 }
let update = (m, msg) =>
  match msg with
  | Loaded(r) =>
    (match r with
     | Result.Ok(data) => { m with size: Bytes.length(data) }
     | Result.Error(_) => { m with size: -2.0 })
let tick = (m, dt, tts) =>
  let next = { m with n: m.n + 1.0 } in
  if m.size < 0.0 && m.n >= 2.0 then (next, File.load(Path.of("data/level.bin"), Loaded)) else next
let draw = (m, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(m.size, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

    use crate::jobs::Counted;

    #[test]
    fn a_file_load_on_the_pool_replays_exactly_without_reading_again() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/level.bin"), [7u8; 9]).unwrap();
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), FILE_LOAD.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads");
        let counted = std::rc::Rc::new(Counted(std::cell::Cell::new(0)));
        game.job_port().set_dispatch(counted.clone());
        let reader = crate::storage::ProjectDirReader(dir.path().to_path_buf());
        game.job_port().set_reader(Some(std::sync::Arc::new(reader)));
        game.tick(frame_time(0.0, 0.0));
        // Live: frames run while the read is on a worker; asked every frame,
        // it is dispatched once.
        let mut models = Vec::new();
        let started = std::time::Instant::now();
        while !game.state_debug().contains("size: 9") {
            assert!(started.elapsed().as_secs() < 10, "the load never landed");
            std::thread::sleep(std::time::Duration::from_millis(1));
            let n = models.len() as f32 + 1.0;
            game.tick(frame_time(n / 60.0, 1.0 / 60.0));
            models.push(game.state_debug());
        }
        for _ in 0..3 {
            let n = models.len() as f32 + 1.0;
            game.tick(frame_time(n / 60.0, 1.0 / 60.0));
            models.push(game.state_debug());
        }
        assert_eq!(counted.0.get(), 1, "same-path asks while in flight drop");

        // Replay on a fork from frame 0: the same models, the read never
        // dispatched again.
        game.seek_scene_to(0).expect("seek");
        let replayed = game.replay_scene(models.len() - 1).expect("replays");
        let recorded: Vec<String> = models[1..].to_vec();
        let replayed: Vec<String> = replayed.into_iter().map(|(model, _)| model).collect();
        assert_eq!(replayed, recorded);
        assert_eq!(counted.0.get(), 1, "a replay never reads again");
    }

    /// Routes 0 → 2 on a line 0 — 1 — 2 with a costly 0 → 2 link, asked from
    /// `tick` until a route for the latest `seq` lands. Space re-asks with
    /// 1 → 2 cut; C cancels the route, F cancels a file load with the same
    /// key.
    const NAV: &str = r#"
type Msg = | Routed(r: Nav.result)
let link = (a, b, cost) => { from: a, to: b, cost: cost, bits: 1.0, door: Option.None }
let nav = Nav.graph({
  nodes: [Vec3.make(0.0, 0.0, 0.0), Vec3.make(1.0, 0.0, 0.0), Vec3.make(2.0, 0.0, 0.0)],
  links: [link(0.0, 1.0, 1.0), link(1.0, 2.0, 1.0), link(0.0, 2.0, 5.0)] })
let init = { seq: 1.0, n: 0.0, len: -1.0, outcome: 0.0, graphOk: false, stale: 0.0 }
let ask = (m) =>
  let cut = if m.seq > 1.0 then [{ from: 1.0, to: 2.0, penalty: Nav.Cut, until: 100.0 }] else [] in
  Nav.path(nav, "a", { from: Vec3.make(0.0, 0.0, 0.0), to: Vec3.make(2.0, 0.0, 0.0), bits: 1.0,
                       closedDoors: [], links: cut, nodes: [], now: 0.0, seq: m.seq }, Routed)
let input = (m, key, isDown) =>
  match key with
  | Key.Space => if isDown then { m with seq: m.seq + 1.0, len: -1.0 } else m
  | Key.C => if isDown then (m, Nav.cancel("a")) else m
  | Key.F => if isDown then (m, File.cancel(Path.of("a"))) else m
  | _ => m
let update = (m, msg) =>
  match msg with
  | Routed(r) =>
    if r.query.seq == m.seq then
      { m with len: List.length(r.waypoints), graphOk: r.graph == Nav.revision(nav),
               outcome: (match r.outcome with | Nav.Full => 1.0 | Nav.Partial => 2.0 | Nav.Failed => 3.0 | Nav.NotRun(_) => 4.0) }
    else { m with stale: m.stale + 1.0 }
let tick = (m, dt, tts) =>
  let next = { m with n: m.n + 1.0 } in
  if m.len < 0.0 && m.n >= 2.0 then (next, ask(m)) else next
let draw = (m, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(m.len, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

    fn nav_game() -> FunctorLangEmbeddedGame {
        FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), NAV.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads")
    }

    fn nav_on_fake() -> (FunctorLangEmbeddedGame, std::rc::Rc<crate::jobs::FakeJobs>) {
        let mut game = nav_game();
        let fake = std::rc::Rc::new(crate::jobs::FakeJobs::default());
        game.job_port().set_dispatch(fake.clone());
        for n in 0..3 {
            game.tick(frame_time(n as f32 / 60.0, 1.0 / 60.0));
        }
        assert_eq!(fake.dispatched().len(), 1, "asked on the third frame");
        (game, fake)
    }

    #[test]
    fn a_nav_path_on_the_pool_replays_exactly_without_searching_again() {
        let mut game = nav_game();
        let counted = std::rc::Rc::new(Counted(std::cell::Cell::new(0)));
        game.job_port().set_dispatch(counted.clone());
        game.tick(frame_time(0.0, 0.0));
        let mut models = Vec::new();
        let started = std::time::Instant::now();
        while !game.state_debug().contains("len: 3") {
            assert!(started.elapsed().as_secs() < 10, "the route never landed");
            std::thread::sleep(std::time::Duration::from_millis(1));
            let n = models.len() as f32 + 1.0;
            game.tick(frame_time(n / 60.0, 1.0 / 60.0));
            models.push(game.state_debug());
        }
        let model = game.state_debug();
        assert!(model.contains("outcome: 1") && model.contains("graphOk: true"), "{model}");
        assert_eq!(counted.0.get(), 1, "same-key asks while in flight drop");

        game.seek_scene_to(0).expect("seek");
        let replayed = game.replay_scene(models.len() - 1).expect("replays");
        let replayed: Vec<String> = replayed.into_iter().map(|(model, _)| model).collect();
        assert_eq!(replayed, models[1..].to_vec());
        assert_eq!(counted.0.get(), 1, "a replay never searches again");
    }

    /// A result for an older `seq` is ignored by the game, and the re-ask
    /// dropped while it was in flight goes out once it lands.
    #[test]
    fn a_stale_route_is_dropped_and_the_latest_ask_follows() {
        let (mut game, fake) = nav_on_fake();
        game.key_event(crate::Key::Space as i32, true);
        game.tick(frame_time(3.0 / 60.0, 1.0 / 60.0));
        assert_eq!(fake.dispatched().len(), 1, "seq 2 dropped while seq 1 is in flight");
        assert!(fake.complete(fake.held()[0]));
        game.tick(frame_time(4.0 / 60.0, 1.0 / 60.0));
        let model = game.state_debug();
        assert!(model.contains("stale: 1") && model.contains("len: -1"), "{model}");
        assert_eq!(fake.dispatched().len(), 2, "re-asked for seq 2");
        assert!(fake.complete(fake.held()[0]));
        game.tick(frame_time(5.0 / 60.0, 1.0 / 60.0));
        // 1 → 2 is cut: straight to 2 over the costly link.
        let model = game.state_debug();
        assert!(model.contains("len: 2") && model.contains("outcome: 1"), "{model}");
    }

    /// `Nav.cancel` stops the search; `File.cancel` of the same key doesn't.
    #[test]
    fn nav_cancel_stops_only_its_own_key() {
        let (mut game, fake) = nav_on_fake();
        let first = fake.held()[0];
        game.key_event(crate::Key::F as i32, true);
        game.tick(frame_time(3.0 / 60.0, 1.0 / 60.0));
        assert_eq!(fake.stopped(first), Some(false));
        assert_eq!(fake.dispatched().len(), 1);
        game.key_event(crate::Key::C as i32, true);
        game.tick(frame_time(4.0 / 60.0, 1.0 / 60.0));
        assert_eq!(fake.stopped(first), Some(true));
        // That frame's `tick` asked again: cancel-then-ask replaces.
        assert_eq!(fake.dispatched().len(), 2);
        assert!(fake.complete(first));
        game.tick(frame_time(5.0 / 60.0, 1.0 / 60.0));
        assert!(game.state_debug().contains("len: -1"), "the cancelled route never lands");
    }

    /// Each side of the path preview draws alone: with nothing recorded yet the
    /// past side is empty, and the future side isn't.
    #[test]
    fn the_path_preview_draws_only_the_sides_asked_for() {
        const MOVER: &str = r#"
let init = { x: 0.0 }
let tick = (m, dt, tts) => { x: m.x + dt * 2.0 }
let draw = (m, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube() |> Scene.translate(Vec3.make(m.x, 0.0, 0.0)))
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), MOVER.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads");
        let step = 1.0 / 60.0;
        let trail = |game: &FunctorLangEmbeddedGame, frame: &Frame, tts: f32, past, future| {
            let opts = crate::trajectory::PreviewOptions {
                divisions: 4,
                window: 0.5,
                eps: 0.05,
                max_step: 3.0,
                trail: true,
                strobe: None,
                forward: future,
                backward: past,
            };
            let preview =
                crate::trajectory::frame_preview(game, frame, tts as f64, None, &opts);
            serde_json::to_string(&preview.scene.trail).unwrap()
        };

        game.tick(frame_time(step, step));
        let frame = game.render(frame_time(step, step));
        assert_eq!(trail(&game, &frame, step, true, false), "null");
        assert_ne!(trail(&game, &frame, step, false, true), "null");

        for i in 2..=60 {
            game.tick(frame_time(i as f32 * step, step));
        }
        let frame = game.render(frame_time(1.0, step));
        let past = trail(&game, &frame, 1.0, true, false);
        let future = trail(&game, &frame, 1.0, false, true);
        let both = trail(&game, &frame, 1.0, true, true);
        assert_ne!(past, "null");
        assert!(past != future && both.len() > past.len().max(future.len()));
    }

    #[test]
    fn a_three_parameter_draw_receives_the_presentation_alpha() {
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), INTERPOLATED.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads");
        let ft = frame_time(1.0 / 60.0, 1.0 / 60.0);
        game.tick(ft);
        game.tick(ft);
        // prev = 1, cur = 2.
        assert_eq!(game.render_at(ft, 0.25).camera.eye[0], 1.25);
        assert_eq!(game.render(ft).camera.eye[0], 1.0, "render is alpha 0");
    }

    #[test]
    fn draw_takes_two_or_three_parameters() {
        let four = INTERPOLATED.replace("(model, tts, alpha) =>", "(model, tts, alpha, extra) =>");
        let err = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), four)],
            Box::new(NativePlatform),
        )
        .err()
        .expect("a four-parameter draw is a contract error");
        assert!(err.contains("`draw` must take 2 parameters `(model, tts)` or 3 `(model, tts, alpha)`, takes 4"), "{err}");
    }

    // The draw-eval drain: a `Frame.withUiTarget` button's handler must never
    // reach the `ui` hook's adopted table — otherwise every HUD slot shifts
    // and clicks resolve against the wrong handlers.
    #[test]
    fn draw_eval_ui_target_handlers_never_reach_the_ui_table() {
        const SRC: &str = r#"
let hud = RenderTarget.named("hud")
type Msg = | FromScreen | FromHud
let init = { n: 0.0 }
let tick = (model, dt, tts) => model
let update = (model, msg) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.quad() |> Scene.screen(hud))
  |> Frame.withUiTarget(hud, Ui.button("screen", FromScreen))
let ui = (model) => Ui.button("hud", FromHud)
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), SRC.to_string())],
            Box::new(NativePlatform),
        )
        .expect("boot scene loads");
        let ft = frame_time(0.016, 0.016);
        game.tick(ft.clone());
        let frame = game.render(ft);
        assert_eq!(frame.ui_targets.len(), 1);
        // The adopted table holds ONLY the ui hook's button, and the view's
        // slot numbering starts at 0 — the draw eval's handler was dropped.
        assert_eq!(game.ui_handlers.len(), 1);
        assert!(matches!(game.ui(), View::Button { slot: 0, .. }));
    }

    // Ui.disabled is enforced at dispatch: a click on a disabled button's
    // slot (as `POST /input` injects it) delivers nothing, and the same click
    // delivers once the view re-enables it.
    #[test]
    fn a_disabled_button_refuses_clicks_until_reenabled() {
        const SRC: &str = r#"
type Msg = | Buy | Unlock
let init = { locked: true, bought: 0.0 }
let tick = (model, dt, tts) => model
let update = (model, msg) =>
  match msg with
  | Buy => { model with bought: model.bought + 1.0 }
  | Unlock => { model with locked: false }
let draw = (model, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.group([]))
let ui = (model) =>
  Ui.row([Ui.button("Buy", Buy) |> Ui.disabled(model.locked), Ui.button("Unlock", Unlock)])
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), SRC.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads");
        let mut frame = |game: &mut FunctorLangEmbeddedGame, i: u32| {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            game.render(ft);
        };
        let click = |slot| crate::ui::UiEvent {
            slot,
            kind: crate::ui::UiEventKind::Clicked,
        };
        frame(&mut game, 1);
        assert!(matches!(game.ui(), View::Row(items) if matches!(items[0], View::Disabled(_))));

        game.ui_event(click(0));
        frame(&mut game, 2);
        assert_eq!(game.state_json()["bought"], 0.0, "a disabled click is refused");

        game.ui_event(click(1));
        frame(&mut game, 3);
        assert!(matches!(game.ui(), View::Row(items) if matches!(items[0], View::Button { slot: 0, .. })));
        game.ui_event(click(0));
        frame(&mut game, 4);
        assert_eq!(game.state_json()["bought"], 1.0, "re-enabled, the click delivers");
    }

    /// A sibling `adapter.fun` supplies both options for an unmodified game;
    /// `settings` follows the model frame by frame, and a reload keeps the
    /// launch `config` while a fresh load adopts the new one.
    #[test]
    fn sibling_config_and_settings_reach_the_shell() {
        use crate::runtime_settings::FoveationLevel;
        const ADAPTER: &str = r#"
let config = Config.create() |> Config.xr(Xr.create() |> Xr.refreshRate(90))
let settings = (model) =>
  Settings.create()
    |> Settings.xr(Xr.create() |> Xr.foveation(if model.spin > 0.02 then Xr.Low else Xr.High))
"#;
        let files = vec![
            ("game.fun".to_string(), BOOT.to_string()),
            ("adapter.fun".to_string(), ADAPTER.to_string()),
        ];
        let mut game =
            FunctorLangEmbeddedGame::create(files.clone(), Box::new(NativePlatform)).expect("loads");
        let foveation = |game: &FunctorLangEmbeddedGame| game.settings().unwrap().xr.foveation;
        assert_eq!(game.config().unwrap().xr.refresh_rate, Some(90.0));
        assert_eq!(foveation(&game), Some(FoveationLevel::High));
        for i in 1..=2 {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            game.render(ft);
        }
        assert_eq!(foveation(&game), Some(FoveationLevel::Low), "spin passed 0.02");

        let edited = vec![
            files[0].clone(),
            ("adapter.fun".to_string(), ADAPTER.replace("90", "72")),
        ];
        game.reload_project(&edited).expect("reloads");
        assert_eq!(game.config().unwrap().xr.refresh_rate, Some(90.0), "restart to apply");
        game.load_project(&edited).expect("loads");
        assert_eq!(game.config().unwrap().xr.refresh_rate, Some(72.0));
        assert_eq!(foveation(&game), Some(FoveationLevel::High), "settings(init)");
    }

    /// A reload keeps a top-level value whose code, dependencies and project
    /// files are unchanged — the SAME value, not evaluated again — and
    /// evaluates its readers again when a pushed data file changes. A value
    /// reading the live physics world is never kept.
    #[test]
    fn reload_reuses_values_until_a_file_they_read_changes() {
        let _guard = crate::storage::SAVE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                crate::storage::set_project_reader(None);
            }
        }
        let _reset = Reset;
        let cache = std::sync::Arc::new(crate::asset::AssetCache::new());
        cache.replace_uploaded("data/level.bin", vec![1, 2, 3]);
        cache.replace_uploaded("data/other.bin", vec![9]);
        crate::storage::set_project_reader(Some(cache.clone()));
        const LEVEL: &str = "let data = File.bytes(Path.of(\"data/level.bin\"))
let size = Bytes.length(data)
let probe = Physics.cast(Vec3.make(0.0, 10.0, 0.0), Vec3.make(0.0, -1.0, 0.0), 100.0)
";
        let files = |speed: f64| {
            vec![
                ("game.fun".to_string(), format!("{BOOT}\nlet speed = {speed:?}\nlet size = Level.size\nlet cast = Level.probe\n")),
                ("level.fun".to_string(), LEVEL.to_string()),
            ]
        };
        let mut game =
            FunctorLangEmbeddedGame::create(files(1.0), Box::new(NativePlatform)).expect("loads");
        let global = |game: &FunctorLangEmbeddedGame, name: &str| game.session.global(name).unwrap();
        let same = |a: &Value, b: &Value| match (a, b) {
            (Value::HostData(a), Value::HostData(b)) => std::rc::Rc::ptr_eq(a, b),
            (Value::Record(a), Value::Record(b)) => std::rc::Rc::ptr_eq(a, b),
            _ => panic!("not a shared value"),
        };
        let (data, probe) = (global(&game, "Level.data"), global(&game, "Level.probe"));

        let status = game.reload_project(&files(2.0)).expect("reloads");
        assert!(status.contains("reused 4 of 7 bindings"), "{status}");
        assert!(same(&data, &global(&game, "Level.data")), "an unchanged read is kept");
        assert!(!same(&probe, &global(&game, "Level.probe")), "a live read never is");

        cache.replace_uploaded("data/other.bin", vec![8]);
        game.reload_project(&files(2.0)).expect("reloads");
        assert!(same(&data, &global(&game, "Level.data")), "an unrelated file changed");

        cache.replace_uploaded("data/level.bin", vec![1, 2, 3, 4]);
        game.reload_project(&files(2.0)).expect("reloads");
        assert!(!same(&data, &global(&game, "Level.data")), "the file it read changed");
        assert!(matches!(global(&game, "size"), Value::Number(n) if n == 4.0), "and its readers");
    }

    /// A `Physics.reset` returned on a frame too short to step stays queued
    /// through a hot reload that rebuilds the body, and through a rewind to
    /// that frame. Every frame shows the old throw or the whole reset.
    #[test]
    fn a_reset_queued_across_a_hot_reload_and_a_rewind_applies_whole() {
        const GAME: &str = r#"
let ballTag = Physics.tag("ball")
let still = Vec3.make(0.0, 0.0, 0.0)
let tee = {
  position: { x: 9.0, y: 1.0, z: 0.0 }, forward: { x: 0.0, y: 0.0, z: 1.0 }, up: { x: 0.0, y: 1.0, z: 0.0 }
}
let init = 0.0
let tick = (m, dt, tts) =>
  if m == 10.0 then (m + 1.0, Physics.reset(ballTag, { pose: tee, velocity: still, angularVelocity: still }))
  else (m + 1.0, Effect.none())
let physics = (m) =>
  Physics.scene(still, [
    Physics.dynamic(ballTag, Physics.sphere(0.5)) |> Physics.mass(1.0) |> Physics.velocity(Vec3.make(2.0, 0.0, 0.0))])
let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), still), Scene.cube())
"#;
        let files = vec![("game.fun".to_string(), GAME.to_string())];
        let mut game = FunctorLangEmbeddedGame::create(files, Box::new(NativePlatform)).expect("loads");
        let mut tts = 0.0;
        let mut step = |game: &mut FunctorLangEmbeddedGame, dts: f32| {
            tts += dts;
            game.tick(frame_time(tts, dts));
        };
        // Where the ball is along x, and how fast it moves.
        let ball = || {
            physics::with_world(physics::DEFAULT_WORLD, |w| {
                (w.body_transform("ball").unwrap().0[0], w.body_velocity("ball").unwrap()[0])
            })
            .unwrap()
        };
        for _ in 0..10 {
            step(&mut game, physics::FIXED_DT);
        }
        let thrown = ball();
        assert!(thrown.0 < 1.0 && thrown.1 == 2.0, "{thrown:?}");
        step(&mut game, physics::FIXED_DT * 0.25);
        let short = game.current_scene_frame().unwrap();
        assert_eq!(game.physics_rt.pending_commands().len(), 1);
        assert_eq!(ball(), thrown, "no step yet, so nothing of it shows");

        game.reload_source(&GAME.replace("Physics.mass(1.0)", "Physics.mass(5.0)")).expect("reloads");
        assert_eq!(ball(), thrown);
        for _ in 0..5 {
            step(&mut game, physics::FIXED_DT);
            assert_eq!(ball(), (9.0, 0.0));
        }

        game.rewind_scene_to(short).expect("rewinds");
        assert_eq!(ball(), thrown, "in flight again");
        step(&mut game, physics::FIXED_DT);
        assert_eq!(ball(), (9.0, 0.0));
    }

    /// A hot reload keeps the recorded `invariant` failure (the model
    /// survives it, so it is the same failure); a project load drops it.
    #[test]
    fn a_hot_reload_keeps_the_invariant_failure_and_a_project_load_drops_it() {
        let broken = format!("{BOOT}\nlet invariant = (model) => false\n");
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), broken.clone())],
            Box::new(NativePlatform),
        )
        .expect("loads");
        let step = |game: &mut FunctorLangEmbeddedGame| game.tick(frame_time(0.016, 0.016));
        step(&mut game);
        let failure = game.invariant_violation().expect("recorded");
        assert_eq!(failure.frame, 1);
        assert_eq!(game.invariant_failures(), 1);
        game.reload_source(&broken.replace("model.spin + dt", "model.spin + dt + dt"))
            .expect("reloads");
        assert_eq!(game.invariant_violation(), Some(failure.clone()), "a hot reload keeps it");
        step(&mut game);
        assert_eq!(game.invariant_failures(), 1, "still broken: no new failure to pause on");
        game.load_project(&[("game.fun".to_string(), broken)]).expect("loads");
        assert_eq!(game.invariant_violation(), None, "a project load drops it");
        step(&mut game);
        assert_eq!(game.invariant_failures(), 2, "the new program's failure counts");
    }

    #[test]
    fn release_skips_contracts_from_initialization_through_reset() {
        let src = format!(
            "let guard = (x: float) requires x < 0.0 ensures result > 100.0 => x\n{}\nlet invariant = (m) => false",
            BOOT.replace("spin: 0.0", "spin: guard(0.0)").replace("model.spin + dt", "guard(model.spin + dt)")
        );
        let files = vec![("game.fun".to_string(), src)];
        let role = EntryRole::Prefix(String::new());
        let start = || FunctorLangEmbeddedGame::create_for_role(files.clone(), role.clone(), Box::new(NativePlatform));
        let err = start().err().expect("dev catches invalid init");
        assert!(err.contains("requires"), "{err}");
        let mut game = FunctorLangEmbeddedGame::create_with_mode(
            files.clone(), role.clone(), Box::new(NativePlatform), true,
        ).expect("export runs the plain body");
        assert!(!game.has_invariant());
        for _ in 0..2 {
            game.tick(frame_time(0.5, 0.5));
            assert_eq!(game.model.to_string(), "{ spin: 0.5 }");
            game.reset().unwrap();
        }
        game.reload_source(&files[0].1).unwrap();
        assert!(!game.has_invariant());
        assert!(game.session.global("invariant").is_some());
        game.load_project(&files).unwrap();
        assert!(!game.has_invariant());
        assert!(start().is_err(), "release mode leaked to dev");
    }

    fn embedded(source: &str) -> FunctorLangEmbeddedGame {
        FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("loads")
    }

    #[test]
    fn state_fields_project_the_live_record_without_debug_text_or_pointing() {
        use crate::debug_protocol::StateModel;
        let source = BOOT.replace("{ spin: 0.0 }", "{ spin: 0.0, cells: [1.0, 2.0] }")
            .replace("{ spin: model.spin + dt }", "{ model with spin: model.spin + dt }");
        let mut game = embedded(&format!("{source}\nlet pointingAt = (model) => Option.Some(\"panel\")\n"));
        game.tick(frame_time(0.5, 0.5));
        let fields = StateModel::Fields(vec!["spin".into(), "missing".into()]);
        assert_eq!(fields.read(&mut game), (serde_json::json!({"spin": 0.5}), String::new(), None));
        assert_eq!(StateModel::Omit.read(&mut game), (serde_json::Value::Null, String::new(), None));
        let (full, debug, pointing) = StateModel::Full.read(&mut game);
        assert_eq!(full, serde_json::json!({"spin": 0.5, "cells": [1.0, 2.0]}));
        assert!(!debug.is_empty());
        assert_eq!(pointing.as_deref(), Some("panel"));
    }

    #[test]
    fn state_fields_skip_a_failing_hook_even_for_a_non_record() {
        use crate::debug_protocol::StateModel;
        let mut game = embedded(&format!("{BOOT}\nlet pointingAt = (model) => model.missing\n"));
        game.model = Value::Number(3.0);
        assert_eq!(StateModel::Fields(vec!["spin".into()]).read(&mut game).0, serde_json::Value::Null);
        assert!(game.step_errors().unwrap().state().last.is_empty());
        StateModel::Full.read(&mut game);
        assert_eq!(game.step_errors().unwrap().state().last[0].entry, "pointingAt");
    }

    /// The embedded producer (Quest, web) answers `pointingAt` for the model
    /// it holds, and nothing without the hook.
    #[test]
    fn pointing_at_reads_the_live_model() {
        assert_eq!(embedded(BOOT).pointing_at(), None);
        let source = format!(
            "{BOOT}\nlet pointingAt = (model) => if model.spin > 0.0 then Option.Some(\"panel:tasks\") \
else Option.None\n"
        );
        let mut game = embedded(&source);
        assert_eq!(game.pointing_at(), None);
        game.tick(frame_time(0.016, 0.016));
        assert_eq!(game.pointing_at().as_deref(), Some("panel:tasks"));
    }

    /// A reload drops a failure the edit may have fixed: one reported by an
    /// erroring hook (so the fixed hook's verdict reports), or by a hook the
    /// edit deleted.
    #[test]
    fn a_reload_forgets_an_erroring_or_deleted_invariant() {
        let erroring = format!("{BOOT}\nlet invariant = (model) => model.missing > 0.0\n");
        let mut game = embedded(&erroring);
        game.tick(frame_time(0.016, 0.016));
        assert_eq!(game.invariant_failures(), 1);
        let fixed = format!("{BOOT}\nlet invariant = (model) => false\n");
        game.reload_source(&fixed).expect("reloads");
        assert_eq!(game.invariant_violation(), None);
        game.tick(frame_time(0.032, 0.016));
        assert_eq!(game.invariant_failures(), 2, "the fixed hook's failure reports");
        assert!(game.invariant_violation().unwrap().message.contains("failed"));
        game.reload_source(BOOT).expect("reloads");
        assert_eq!(game.invariant_violation(), None, "no hook, no failure");
    }

    /// The first step after a reload is compared with the last one before it,
    /// if the reload keeps the history. If it restarts it (a closure in the
    /// model), with the live model, input since that step included.
    #[test]
    fn a_two_model_invariant_compares_across_a_reload() {
        for (init, sides) in [("{ n: 0.0 }", "5.5 <= 1"), ("{ n: 0.0, f: (x) => x }", "5 <= 1")] {
            let source = format!(
                "let init = {init}\n\
                 let input = (m, key, isDown) => {{ m with n: m.n + 0.5 }}\n\
                 let tick = (m, dt, tts) => {{ m with n: m.n + 1.0 }}\n\
                 let invariant = (before, after) => after.n - before.n <= 1.0\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
                 Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
            );
            let mut game = embedded(&source);
            game.tick(frame_time(0.016, 0.016));
            game.tick(frame_time(0.032, 0.016));
            game.key_event(crate::Key::Space as i32, true); // 2 → 2.5
            game.reload_source(&source.replace("m.n + 1.0", "m.n + 5.0")).expect("reloads");
            assert_eq!(game.invariant_failures(), 0, "{init}: a reload is not a step");
            game.tick(frame_time(0.048, 0.016)); // 2.5 → 7.5
            assert_eq!(game.invariant_failures(), 1, "{init}");
            let (_, compared) = game.invariant_condition().expect("the failed condition");
            assert_eq!(compared.as_deref(), Some(sides), "{init}");
        }
    }

    /// A reload while scrubbed over a history it can't keep (a closure in the
    /// model) branches from the scrubbed frame: before the failure it drops
    /// and re-arms it; at or after it, it keeps it.
    #[test]
    fn a_reload_while_scrubbed_branches_the_invariant_failure_with_the_history() {
        let source = "let init = { n: 0.0, f: (x) => x }\n\
            let tick = (model, dt, tts) => { model with n: model.n + 1.0 }\n\
            let invariant = (model) => model.n < 3.0\n\
            let draw = (model, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        for (seek, failures, kept) in [(0, 2, false), (3, 1, true)] {
            let mut game = embedded(source);
            for i in 1..=4 {
                game.tick(frame_time(i as f32 * 0.016, 0.016)); // fails at 3
            }
            game.seek_scene_to(seek).expect("seeks");
            let generation = game.scene_timeline_generation();
            game.reload_source(&format!("{source}// edited\n")).expect("reloads");
            assert_ne!(game.scene_timeline_generation(), generation, "the reload branched");
            assert_eq!(game.invariant_violation().is_some(), kept, "seek {seek}");
            for i in 5..=6 {
                game.tick(frame_time(i as f32 * 0.016, 0.016));
            }
            assert_eq!(game.invariant_failures(), failures, "seek {seek}");
            assert_eq!(game.invariant_violation().map(|v| v.frame), Some(3), "seek {seek}");
        }
    }

    /// A reload while scrubbed over plain data replays the history under the
    /// edit: the old failure is forgotten, and the replayed model decides
    /// whether resuming reports one.
    #[test]
    fn a_counterfactual_reload_forgets_the_invariant_failure() {
        let source = "let init = { n: 0.0 }\n\
            let tick = (model, dt, tts) => { model with n: model.n + 1.0 }\n\
            let invariant = (model) => model.n < 3.0\n\
            let draw = (model, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        for (seek, failures) in [(1, 2), (2, 1)] {
            let mut game = embedded(source);
            for i in 1..=4 {
                game.tick(frame_time(i as f32 * 0.016, 0.016)); // fails at 3
            }
            game.seek_scene_to(seek).expect("seeks");
            let status = game.reload_source(&format!("{source}// edited\n")).expect("reloads");
            assert!(status.contains("history recomputed"), "a counterfactual replay: {status}");
            assert_eq!(game.invariant_violation(), None, "seek {seek}");
            for i in 5..=6 {
                game.tick(frame_time(i as f32 * 0.016, 0.016));
            }
            // Before the failure, resuming enters it again; at it, it is held.
            assert_eq!(game.invariant_failures(), failures, "seek {seek}");
        }
    }

    /// A failure input causes while scrubbed back settles once, on resume,
    /// whether or not an edit in between recomputes the history (`update`
    /// opts out of that), and whether one model breaks the rule or a change.
    #[test]
    fn a_reload_keeps_a_failure_injected_while_scrubbed() {
        let update = "let update = (m, msg) => m\n";
        for (update, replays) in [("", true), (update, false)] {
            for (key, rule, sides) in [
                ("50.0", "(m) => m.n < 10.0", "50 < 10"),
                ("0.0 - 50.0", "(before, after) => after.n >= before.n", "-50 >= 2"),
            ] {
                let source = format!(
                    "let init = {{ n: 0.0 }}\n\
                     let input = (m, key, isDown) => {{ n: {key} }}\n\
                     let tick = (m, dt, tts) => {{ n: m.n + 1.0 }}\n\
                     let invariant = {rule}\n{update}\
                     let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
                     Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
                );
                let case = format!("{rule}, replays: {replays}");
                let mut game = embedded(&source);
                for i in 1..=4 {
                    game.tick(frame_time(i as f32 * 0.016, 0.016));
                }
                game.seek_scene_to(1).expect("seeks"); // state frame 2
                game.key_event(crate::Key::Space as i32, true);
                let status =
                    game.reload_source(&source.replace("m.n + 1.0", "m.n + 2.0")).expect("reloads");
                assert_eq!(status.contains("history recomputed"), replays, "{case}: {status}");
                assert_eq!(game.invariant_failures(), 0, "{case}: observed, not settled");
                for i in 5..=6 {
                    game.tick(frame_time(i as f32 * 0.016, 0.016));
                    assert_eq!(game.invariant_failures(), 1, "{case}: once");
                }
                assert_eq!(game.invariant_violation().map(|v| v.frame), Some(3), "{case}");
                let (_, compared) = game.invariant_condition().expect("the failed condition");
                assert_eq!(compared.as_deref(), Some(sides), "{case}");
            }
        }
    }

    const FROM_EDIT: &str = "exposed by an edit, not a step";

    /// `{ n }`, up 1 a step and 100 a key press, judged by `rule`. With
    /// `replays`, an edit made while scrubbed back recomputes the timeline
    /// (`update` opts out).
    fn judged(rule: &str, replays: bool) -> String {
        let update = if replays { "" } else { "let update = (m, msg) => m\n" };
        format!("{}let invariant = {rule}\n{update}", counting("", "1.0"))
    }

    /// The live model fails the edited rule: no step will say so, so the next
    /// one reports it, once, as the edit's.
    #[test]
    fn an_edit_the_live_model_fails_is_reported_once() {
        for replays in [true, false] {
            for (rule, edited, sides) in [
                ("(m) => m.n < 9.0", "(m) => m.n < 1.0", Some("2 < 1")),
                ("(m) => m.n < m.cap", "(m) => m.n < 1.0", Some("2 < 1")), // raised
                ("(m) => m.n < 9.0", "(m) => m.n < m.cap", None),          // raises now
                ("(a, b) => b.n >= a.n", "(a, b) => b.n >= a.n && b.n < 1.0", Some("2 < 1")),
            ] {
                for scrubbed in [true, false] {
                    let case = format!("{rule} -> {edited}, {replays}, scrubbed: {scrubbed}");
                    let mut game = embedded(&judged(rule, replays));
                    play(&mut game, 1..=if scrubbed { 4 } else { 2 });
                    if scrubbed {
                        game.seek_scene_to(1).expect("seeks"); // n = 2
                    }
                    let before = game.invariant_failures();
                    let status = game.reload_source(&judged(edited, replays)).expect("reloads");
                    assert_eq!(status.contains("recomputed"), scrubbed && replays, "{case}");
                    let _ = game.render(frame_time(0.064, 0.0));
                    assert_eq!(game.invariant_failures(), before, "{case}: waits for a step");
                    for i in 5..=6 {
                        play(&mut game, i..=i);
                        assert_eq!(game.invariant_failures(), before + 1, "{case}: step {i}");
                    }
                    let failure = game.invariant_violation().expect("settled");
                    assert_eq!((failure.frame, failure.recorded), (3, true), "{case}");
                    let compared = game.invariant_condition().and_then(|(_, sides)| sides.as_deref());
                    assert_eq!(compared, sides, "{case}");
                    assert!(failure.message.contains(FROM_EDIT), "{case}: {}", failure.message);
                    assert_eq!(game.failure_details(2).changed, [FROM_EDIT], "{case}");
                }
            }
        }
    }

    /// Only an edit the model fails by reports: not one that relaxes the rule,
    /// one undone before a step, or one saved over a failure already reported.
    #[test]
    fn an_edit_that_exposes_nothing_new_reports_nothing() {
        let (loose, tight, tighter) = ("(m) => m.n < 9.0", "(m) => m.n < 2.0", "(m) => m.n < 1.0");
        let raises = "(m) => m.n < m.cap";
        for replays in [true, false] {
            for scrubbed in [true, false] {
                for (rules, reported) in [
                    (&[loose, "(m) => m.n < 99.0"][..], 0),
                    (&[loose, tight, loose], 0),
                    (&[loose, tight, tighter, tight], 1), // still one report
                    (&[tight, tighter], 1),               // the step's own
                    (&[tight, loose], 1),
                    (&[tight, loose, tight], 1), // an edit undone
                    (&[tight, raises, tight], 1),
                    (&[tight, loose, tight, loose, tighter], 1),
                    (&["(a, b) => b.n > a.n", "(a, b) => b.n > a.n && true"], 0),
                    (&["(a, b) => b.n >= a.n", "(a, b) => b.n > a.n", "(a, b) => b.n > a.n"], 1),
                ] {
                    let case = format!("{rules:?}, replays: {replays}, scrubbed: {scrubbed}");
                    let mut game = embedded(&judged(rules[0], replays));
                    play(&mut game, 1..=3);
                    if scrubbed {
                        game.seek_scene_to(1).expect("seeks"); // n = 2
                    }
                    for rule in &rules[1..] {
                        game.reload_source(&judged(rule, replays)).expect("reloads");
                        let _ = game.render(frame_time(0.048, 0.0));
                    }
                    play(&mut game, 4..=5);
                    assert_eq!(game.invariant_failures(), reported, "{case}");
                }
            }
        }
    }

    /// Input that breaks the model and then an edit that would expose it are
    /// one failure, the input's; input that repairs what an edit exposed
    /// leaves nothing to report.
    #[test]
    fn an_edit_and_input_report_one_failure() {
        for replays in [true, false] {
            let mut game = embedded(&judged("(m) => m.n < 9.0", replays));
            play(&mut game, 1..=4);
            game.seek_scene_to(1).expect("seeks");
            game.key_event(crate::Key::Space as i32, true); // 102
            game.reload_source(&judged("(m) => m.n < 1.0", replays)).expect("reloads");
            play(&mut game, 5..=6);
            assert_eq!(game.invariant_failures(), 1);
            let failure = game.invariant_violation().expect("settled");
            assert!(!failure.message.contains(FROM_EDIT), "{}", failure.message);

            let mut game = embedded(&judged("(m) => m.n < 9.0", replays));
            play(&mut game, 1..=4);
            game.seek_scene_to(1).expect("seeks");
            game.reload_source(&judged("(m) => m.n > 99.0", replays)).expect("reloads");
            game.key_event(crate::Key::Space as i32, true); // 102
            play(&mut game, 5..=6);
            assert_eq!(game.invariant_failures(), 0);
        }
    }

    /// An edit undone before a step leaves the next failure to report.
    #[test]
    fn an_undone_edit_hides_no_later_failure() {
        for replays in [true, false] {
            for scrubbed in [true, false] {
                let case = format!("replays: {replays}, scrubbed: {scrubbed}");
                let mut game = embedded(&judged("(m) => m.n < 3.0", replays));
                play(&mut game, 1..=2);
                if scrubbed {
                    play(&mut game, 3..=4); // fails at 3
                    game.seek_scene_to(1).expect("seeks"); // n = 2
                }
                let before = game.invariant_failures();
                for rule in ["(m) => m.n < 1.0", "(m) => m.n < 3.0"] {
                    game.reload_source(&judged(rule, replays)).expect("reloads");
                }
                play(&mut game, 5..=5); // 3
                assert_eq!(game.invariant_failures(), before + 1, "{case}");
                let failure = game.invariant_violation().expect("settled");
                assert!(!failure.message.contains(FROM_EDIT), "{case}: {}", failure.message);
            }
        }
    }

    /// At the newest frame too, input that repairs what an edit exposed and
    /// then fails by itself is one failure, the input's.
    #[test]
    fn input_after_an_edit_reports_its_own_failure() {
        // Key up takes 1 from n = 3, key down makes it 50.
        for (rule, edited, keys, sides) in [
            ("(m) => m.n < 99.0", "(m) => m.n < 2.0", &[false, false, true][..], "50 < 2"),
            // The change fails, though the model it leaves holds by itself.
            ("(a, b) => b.n >= a.n", "(a, b) => b.n >= a.n && b.n != 3.0", &[false], "2 >= 3"),
        ] {
            let source = |rule: &str| {
                judged(rule, true).replace("m.n + 100.0", "if isDown then 50.0 else m.n - 1.0")
            };
            let mut game = embedded(&source(rule));
            play(&mut game, 1..=3);
            game.reload_source(&source(edited)).expect("reloads");
            for down in keys {
                game.key_event(crate::Key::Space as i32, *down);
            }
            let _ = game.render(frame_time(0.048, 0.0)); // settles input's
            play(&mut game, 4..=4);
            assert_eq!(game.invariant_failures(), 1, "{rule}");
            let failure = game.invariant_violation().expect("settled");
            assert!(!failure.message.contains(FROM_EDIT), "{}", failure.message);
            let compared = game.invariant_condition().and_then(|(_, sides)| sides.as_deref());
            assert_eq!(compared, Some(sides), "{rule}");
        }
    }

    /// Whichever frame play resumes from is judged: it reports what the edit
    /// exposed there, not a failure the old rule had reported. Input made on
    /// the way, which a seek drops, changes neither.
    #[test]
    fn a_seek_after_the_edit_reports_what_it_exposed_there() {
        for replays in [true, false] {
            for (seek, reported) in [(0, 0), (1, 1), (2, 1), (3, 0), (4, 0)] {
                for (away, down) in [(0, false), (4, false), (seek, true)] {
                    let case = format!("seek {seek}, {away}, {down}, replays: {replays}");
                    let source = |rule: &str| {
                        judged(rule, replays).replace("m.n + 100.0", "if isDown then 0.0 else m.n")
                    };
                    let mut game = embedded(&source("(m) => m.n < 4.0"));
                    play(&mut game, 1..=5);
                    assert_eq!(game.invariant_failures(), 1, "{case}"); // from 4 on
                    game.seek_scene_to(1).expect("seeks");
                    game.reload_source(&source("(m) => m.n < 2.0")).expect("reloads");
                    game.seek_scene_to(away).expect("seeks");
                    game.key_event(crate::Key::Space as i32, down); // nothing, or n = 0
                    game.reload_source(&format!("{}//", source("(m) => m.n < 2.0"))).expect("reloads");
                    game.seek_scene_to(seek).expect("seeks");
                    let _ = game.render(frame_time(0.08, 0.0));
                    game.tick(frame_time(0.096, 0.016));
                    let said = game.invariant_violation().is_some_and(|v| v.message.contains(FROM_EDIT));
                    assert_eq!(u64::from(said), reported, "{case}");
                    // From n = 1 the step itself fails, at 2.
                    let step = u64::from(seek == 0);
                    assert_eq!(game.invariant_failures(), 1 + reported + step, "{case}");
                }
            }
        }
    }

    /// A failure already reported isn't the edit's that restores its rule,
    /// though the model was scrubbed away from, or stepped on while the hook
    /// raised, in between.
    #[test]
    fn a_reported_failure_is_not_a_restored_rules() {
        let (tight, loose) = ("(m) => m.n < 3.0", "(m) => m.n < 99.0");
        for replays in [true, false] {
            let mut game = embedded(&judged(tight, replays));
            play(&mut game, 1..=6);
            game.seek_scene_to(4).expect("seeks");
            game.reload_source(&judged(loose, replays)).expect("reloads");
            game.seek_scene_to(1).expect("seeks");
            game.seek_scene_to(4).expect("seeks");
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 7..=8);
            assert_eq!(game.invariant_failures(), 1, "scrubbed, replays: {replays}");

            let mut game = embedded(&judged(tight, replays));
            play(&mut game, 1..=6);
            game.reload_source(&judged("(m) => m.nn < 3.0", replays)).expect("reloads");
            play(&mut game, 7..=7);
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 8..=9);
            assert_eq!(game.invariant_failures(), 1, "stepped, replays: {replays}");

            let mut game = embedded(&judged(tight, replays));
            play(&mut game, 1..=6);
            game.reload_source(&judged(loose, replays)).expect("reloads");
            game.rewind_scene_to(4).expect("rewinds");
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 7..=8);
            assert_eq!(game.invariant_failures(), 1, "rewound, replays: {replays}");

            let mut game = embedded(&judged(loose, replays));
            play(&mut game, 1..=6);
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 7..=7); // the edit's report, on n = 6
            game.reload_source(&judged(loose, replays)).expect("reloads");
            game.rewind_scene_to(5).expect("rewinds");
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 8..=8);
            assert_eq!(game.invariant_failures(), 1, "exposed, replays: {replays}");

            let mut game = embedded(&judged(tight, replays));
            play(&mut game, 1..=6);
            game.reload_source(&counting("", "1.0")).expect("reloads"); // no hook
            game.reload_source(&judged(tight, replays)).expect("reloads");
            play(&mut game, 7..=8);
            assert_eq!(game.invariant_failures(), 1, "deleted, replays: {replays}");

            // Deleted, then restored after a key: none if it changed nothing.
            for (add, seek, reports) in [("0.0", None, 1), ("0.0", Some(4), 1), ("1.0", None, 2)] {
                let keyed = |source: String| source.replace("m.n + 100.0", &format!("m.n + {add}"));
                let mut game = embedded(&keyed(judged(tight, replays)));
                play(&mut game, 1..=6);
                let bare = judged(tight, replays).replace("let invariant", "let unused");
                game.reload_source(&keyed(bare)).expect("reloads");
                if let Some(frame) = seek {
                    game.seek_scene_to(frame).expect("seeks");
                }
                game.key_event(crate::Key::Space as i32, true);
                game.reload_source(&keyed(judged(tight, replays))).expect("reloads");
                play(&mut game, 7..=8);
                assert_eq!(game.invariant_failures(), reports, "deleted, {seek:?}, key adds {add}");
            }

            // A key that changes nothing doesn't make it another model.
            let keyed = |rule: &str| judged(rule, replays).replace("m.n + 100.0", "m.n");
            let mut game = embedded(&keyed(loose));
            play(&mut game, 1..=6);
            game.key_event(crate::Key::Space as i32, true);
            game.reload_source(&keyed(tight)).expect("reloads");
            play(&mut game, 7..=7);
            game.reload_source(&keyed(loose)).expect("reloads");
            game.rewind_scene_to(5).expect("rewinds");
            game.reload_source(&keyed(tight)).expect("reloads");
            play(&mut game, 8..=8);
            assert_eq!(game.invariant_failures(), 1, "keyed, replays: {replays}");
        }

        // A `tick` edit that recomputes the reported model, undone.
        let mut game = embedded(&judged(tight, true));
        play(&mut game, 1..=6);
        game.seek_scene_to(4).expect("seeks");
        let slow = judged(tight, true).replace("m.n + 1.0", "m.n + 0.1");
        game.reload_source(&slow).expect("reloads");
        game.reload_source(&judged(tight, true)).expect("reloads");
        play(&mut game, 7..=8);
        assert_eq!(game.invariant_failures(), 1, "recomputed");

        // A field the edit adds.
        let mut game = embedded(&judged(tight, false));
        play(&mut game, 1..=6);
        let wider = |rule: &str| judged(rule, false).replace("{ n: 0.0", "{ more: 1.0, n: 0.0");
        assert_ne!(wider(loose), judged(loose, false));
        game.reload_source(&wider(loose)).expect("reloads");
        game.seek_scene_to(4).expect("seeks");
        game.reload_source(&wider(tight)).expect("reloads");
        play(&mut game, 7..=8);
        assert_eq!(game.invariant_failures(), 1, "filled");
    }

    /// A report is of a model, not of its frame: another model there, before
    /// input or after a recompute, is still to report.
    #[test]
    fn a_report_does_not_cover_another_model_on_its_frame() {
        let mut game = embedded(&judged("(m) => m.n < 200.0", true));
        play(&mut game, 1..=2);
        game.key_event(crate::Key::Space as i32, true); // 102
        game.reload_source(&judged("(m) => m.n < 100.0", true)).expect("reloads");
        play(&mut game, 3..=3);
        assert_eq!(game.invariant_failures(), 1);
        game.rewind_scene_to(1).expect("rewinds"); // 2
        game.reload_source(&judged("(m) => m.n < 2.0", true)).expect("reloads");
        play(&mut game, 4..=4);
        assert_eq!(game.invariant_failures(), 2, "before input");

        for (scrub, seek) in [(2, 2), (0, 2)] {
            let tens = |rule: &str| judged(rule, true).replace("m.n + 1.0", "m.n + 10.0");
            let mut game = embedded(&judged("(m) => m.n < 3.0", true));
            play(&mut game, 1..=4); // reported at 3
            game.seek_scene_to(scrub).expect("seeks");
            game.reload_source(&tens("(m) => m.n < 99.0")).expect("reloads"); // 3 is now 30
            game.reload_source(&tens("(m) => m.n < 9.0")).expect("reloads");
            game.seek_scene_to(seek).expect("seeks");
            play(&mut game, 5..=5);
            assert_eq!(game.invariant_failures(), 2, "recomputed at {scrub}");

            // The rule and the recompute in one save.
            let mut game = embedded(&judged("(m) => m.n < 3.0", true));
            play(&mut game, 1..=4);
            game.seek_scene_to(2).expect("seeks");
            game.reload_source(&judged("(m) => m.n < 99.0", true)).expect("reloads");
            game.reload_source(&tens("(m) => m.n < 9.0")).expect("reloads");
            play(&mut game, 5..=5);
            assert_eq!(game.invariant_failures(), 2, "one save");

            // Models that print alike.
            let at = |rule: &str| {
                let source = judged(rule, true).replace("n: 0.0", "n: Vec3.make(0.0, 0.0, 0.0)");
                source.replace("m.n + 1.0", "Vec3.add(m.n, Vec3.make(1.0, 0.0, 0.0))")
                    .replace("m.n + 100.0", "m.n")
            };
            let mut game = embedded(&at("(m) => Vec3.length(m.n) < 3.0"));
            play(&mut game, 1..=4);
            game.rewind_scene_to(0).expect("rewinds"); // length 1
            game.reload_source(&at("(m) => Vec3.length(m.n) < 0.5")).expect("reloads");
            play(&mut game, 5..=5);
            assert_eq!(game.invariant_failures(), 2, "Vec3");
        }
    }

    /// Saving over a two-model rule that keeps failing by its change alone
    /// doesn't report it again.
    #[test]
    fn a_save_does_not_rearm_a_change_that_keeps_failing() {
        let source = judged("(a, b) => b.n >= 3.0 && b.n <= a.n", true);
        let mut game = embedded(&source);
        play(&mut game, 1..=4);
        assert_eq!(game.invariant_failures(), 1); // n < 3, then n rises
        game.reload_source(&format!("{source}//")).expect("reloads");
        play(&mut game, 5..=6);
        assert_eq!(game.invariant_failures(), 1);
    }

    /// Relaxing a rule already reported lets the relaxed one report.
    #[test]
    fn a_relaxed_rule_reports_its_own_failure() {
        let mut game = embedded(&judged("(m) => m.n < 3.0", true));
        play(&mut game, 1..=3);
        game.reload_source(&judged("(m) => m.n < 4.0", true)).expect("reloads");
        play(&mut game, 4..=4);
        assert_eq!(game.invariant_failures(), 2);
        let failure = game.invariant_violation().expect("settled");
        assert!(failure.message.contains("n: 4") && !failure.message.contains(FROM_EDIT));

        // So does relaxing one that failed the frame rewound to, unreported.
        let mut game = embedded(&judged("(m) => m.n < 99.0", true));
        play(&mut game, 1..=6);
        game.reload_source(&judged("(m) => m.n < 3.0", true)).expect("reloads");
        play(&mut game, 7..=7); // the edit's
        game.rewind_scene_to(3).expect("rewinds"); // 4
        game.reload_source(&judged("(m) => m.n < 5.0", true)).expect("reloads");
        play(&mut game, 8..=8);
        assert_eq!(game.invariant_failures(), 2, "rewound");
    }

    /// A save that leaves the rule's verdict alone exposes nothing, on this
    /// frame or one resumed from later: not after its report, and not for a
    /// rule that fails a model alone though its steps pass.
    #[test]
    fn a_save_that_exposes_nothing_reports_nothing_elsewhere() {
        for replays in [true, false] {
            for (rule, edited) in [
                ("(m) => m.n < 99.0", "(m) => m.n < 3.0"),
                // Really fails at 5, where `tick` sticks.
                ("(a, b) => b.n > a.n", "(a, b) => b.n > a.n"),
                ("(a, b) => b.n < 3.0 || b.n > a.n", "(a, b) => b.n < 3.0 || b.n > a.n"),
            ] {
                for seek in [2, 3, 5] {
                    let source = |rule: &str, step: &str| judged(rule, replays).replace("m.n + 1.0", step);
                    let sticks = "(if m.n < 5.0 || m.n > 5.5 then m.n + 1.0 else m.n)";
                    let first = if rule == edited { sticks } else { "m.n + 1.0" };
                    let mut game = embedded(&source(rule, first));
                    play(&mut game, 1..=6);
                    game.reload_source(&source(edited, first)).expect("reloads");
                    play(&mut game, 7..=7);
                    assert_eq!(game.invariant_failures(), 1, "{edited}");
                    game.reload_source(&format!("{}//", source(edited, "m.n + 1.0"))).expect("reloads");
                    game.seek_scene_to(seek).expect("seeks");
                    play(&mut game, 8..=8);
                    assert_eq!(game.invariant_failures(), 1, "{edited}, seek {seek}, {replays}");
                }
            }
        }
    }

    /// Input repaired a frame that had failed and been reported, an edit then
    /// fails the repaired model, and a seek drops the input: the frame's own
    /// failure is still the reported one.
    #[test]
    fn a_seek_that_drops_a_repair_reports_nothing_new() {
        let source = |rule: &str| judged(rule, false).replace("m.n + 100.0", "1.0");
        let mut game = embedded(&source("(m) => m.n < 2.0"));
        play(&mut game, 1..=3);
        game.seek_scene_to(1).expect("seeks"); // n = 2
        game.key_event(crate::Key::Space as i32, true); // 1
        game.reload_source(&source("(m) => m.n < 1.0")).expect("reloads");
        game.seek_scene_to(1).expect("seeks");
        play(&mut game, 4..=5);
        assert_eq!(game.invariant_failures(), 1);
    }

    /// After input made while scrubbed back, the resumed step is compared with
    /// the frame that input was made on, though edits recomputed the timeline
    /// since: no false report, and no real one missed.
    #[test]
    fn a_resumed_step_is_compared_with_the_frame_input_was_made_on() {
        for replays in [true, false] {
            for (rule, edits, compared) in [
                ("(a, b) => b.n >= a.n", &["200.0"][..], None), // 3 → 203
                ("(a, b) => b.n >= a.n", &["200.0", "300.0"], None),
                ("(a, b) => b.n - a.n <= 1.0", &["200.0"], Some("200 <= 1")),
                ("(a, b) => b.n - a.n <= 1.0", &["200.0", "300.0"], Some("300 <= 1")),
            ] {
                let case = format!("{rule}, {edits:?}, replays: {replays}");
                // The key press itself changes nothing.
                let source = judged(rule, replays).replace("m.n + 100.0", "m.n");
                let mut game = embedded(&source);
                play(&mut game, 1..=6);
                game.seek_scene_to(2).expect("seeks"); // n = 3
                game.key_event(crate::Key::Space as i32, true);
                for step in edits {
                    // The frame compared with gains the added `cap` too.
                    let edited = source
                        .replace("m.n + 1.0", &format!("m.n + {step}"))
                        .replace("{ n: 0.0", "{ n: 0.0, cap: 0.0")
                        .replace("b.n", "b.n - a.cap");
                    let status = game.reload_source(&edited).expect("reloads");
                    assert_eq!(status.contains("recomputed"), replays, "{case}: {status}");
                }
                play(&mut game, 7..=7);
                assert_eq!(game.invariant_failures(), u64::from(compared.is_some()), "{case}");
                let failed = game.invariant_condition().and_then(|(_, sides)| sides.as_deref());
                assert_eq!(failed, compared, "{case}");
                if compared.is_some() {
                    // The GIF's caption starts from the same model.
                    let to = if edits.len() == 1 { 203 } else { 303 };
                    let changed = game.failure_details(3).changed;
                    assert_eq!(changed, [format!("n: 3 → {to}")], "{case}");
                }
            }
        }
    }

    /// With no failure pending, a replay re-checks a model input changed under
    /// the new rule: passing it re-arms, failing it is one report, the edit's.
    #[test]
    fn a_replay_rechecks_a_parked_model_with_no_failure_pending() {
        let source = "let init = { n: 0.0 }\n\
            let input = (m, key, isDown) => if isDown then { n: 50.0 } else m\n\
            let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
            let invariant = (m) => m.n < 3.0\n\
            let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        // Frame 3 (n = 3) breaks the first rule and passes the second; frame 2
        // the other way round. Then a key breaks the model, or changes nothing.
        for (rule, edited, seek, breaks, reported) in
            [("n < 3.0", "n < 9.0", 2, true, 1), ("n < 9.0", "n > 9.0", 1, false, 1)]
        {
            let source = source.replace("n < 3.0", rule);
            let mut game = embedded(&source);
            for i in 1..=4 {
                game.tick(frame_time(i as f32 * 0.016, 0.016));
            }
            game.seek_scene_to(seek).expect("seeks");
            game.key_event(crate::Key::Space as i32, false); // changes nothing
            let before = game.invariant_failures();
            let status = game.reload_source(&source.replace(rule, edited)).expect("reloads");
            assert!(status.contains("history recomputed"), "a counterfactual replay: {status}");
            game.key_event(crate::Key::Space as i32, breaks);
            game.tick(frame_time(0.08, 0.016));
            assert_eq!(game.invariant_failures() - before, reported, "{rule} -> {edited}");
        }
    }

    /// The failure input caused is the one that settles, though more input
    /// repaired the model and an edit makes the resumed step fail too.
    #[test]
    fn a_reload_keeps_a_pending_failure_input_repaired() {
        let update = "let update = (m, msg) => m\n";
        for (update, replays) in [("", true), (update, false)] {
            for (rule, step, edited, failed) in [
                ("(m) => m.n < 10.0", "m.n + 1.0", "m.n + 20.0", "50 < 10"),
                ("(m) => m.n < 10.0", "(m) => m.n < 10.0", "(m) => m.n < 1.0", "50 < 10"),
                ("(a, b) => b.n - a.n < 10.0", "m.n + 1.0", "m.n * 20.0", "48 < 10"),
            ] {
                let source = format!(
                    "let init = {{ n: 0.0 }}\n\
                     let input = (m, key, isDown) => if isDown then {{ n: 50.0 }} else {{ n: 2.0 }}\n\
                     let tick = (m, dt, tts) => {{ n: m.n + 1.0 }}\n\
                     let invariant = {rule}\n{update}\
                     let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
                     Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
                );
                let case = format!("{rule}, {edited}, replays: {replays}");
                let mut game = embedded(&source);
                for i in 1..=4 {
                    game.tick(frame_time(i as f32 * 0.016, 0.016));
                }
                game.seek_scene_to(1).expect("seeks");
                game.key_event(crate::Key::Space as i32, true);
                game.key_event(crate::Key::Space as i32, false);
                let status = game.reload_source(&source.replace(step, edited)).expect("reloads");
                assert_eq!(status.contains("history recomputed"), replays, "{case}: {status}");
                game.tick(frame_time(0.08, 0.016));
                assert_eq!(game.invariant_failures(), 1, "{case}");
                let (_, compared) = game.invariant_condition().expect("the failed condition");
                assert_eq!(compared.as_deref(), Some(failed), "{case}");
            }
        }
    }

    /// Input made the hook raise, then broke the model: the reload drops the
    /// raise, not the broken model's failure.
    #[test]
    fn a_reload_keeps_a_broken_model_pending_after_a_raise() {
        let source = "let init = { n: 0.0 }\n\
            let input = (m, key, isDown) => \
              if isDown then { n: 50.0 } else if m.n == 50.0 then { n: 2.0 } else { n: 70.0 }\n\
            let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
            let invariant = (m) => if m.n == 50.0 then m.missing else m.n < 10.0\n\
            let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut game = embedded(source);
        for i in 1..=4 {
            game.tick(frame_time(i as f32 * 0.016, 0.016));
        }
        game.seek_scene_to(1).expect("seeks");
        for is_down in [true, false, false] {
            game.key_event(crate::Key::Space as i32, is_down); // raises, holds, fails
        }
        game.reload_source(&format!("{source}// edited\n")).expect("reloads");
        game.tick(frame_time(0.08, 0.016));
        assert_eq!(game.invariant_failures(), 1);
        let failure = game.invariant_violation().expect("settled");
        assert!(failure.message.contains("n: 70"), "{}", failure.message);
    }

    /// Which pending failures a replay keeps: a broken model's, even if the
    /// edit relaxes the rule, but not a raise's, a deleted hook's, or that of
    /// a model the replay replaced (a paused tick's, which no input logged).
    #[test]
    fn a_replay_keeps_only_a_surviving_broken_models_pending_failure() {
        let rule = "invariant = (m) => m.n < 10.0";
        let raises = "invariant = (m) => if m.n < 10.0 then true else m.missing";
        let relaxed = "invariant = (m) => m.n < 100.0";
        let deleted = "unused = (m) => m.n < 10.0";
        for (hook, edited, by_input, failures) in [
            (rule, relaxed, true, 1),
            (raises, relaxed, true, 0),
            (rule, deleted, true, 0),
            (rule, relaxed, false, 0),
        ] {
            let source = format!(
                "let init = {{ n: 0.0 }}\n\
                 let input = (m, key, isDown) => {{ n: 50.0 }}\n\
                 let tick = (m, dt, tts) => if dt == 0.0 then {{ n: 50.0 }} else {{ n: m.n + 1.0 }}\n\
                 let {hook}\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
                 Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
            );
            let case = format!("{hook} -> {edited}, by input: {by_input}");
            let mut game = embedded(&source);
            for i in 1..=4 {
                game.tick(frame_time(i as f32 * 0.016, 0.016));
            }
            game.seek_scene_to(1).expect("seeks");
            if by_input {
                game.key_event(crate::Key::Space as i32, true);
            } else {
                game.tick(frame_time(0.064, 0.0));
            }
            assert!(game.reporter.invariant_pending(), "{case}");
            let status = game.reload_source(&source.replace(hook, edited)).expect("reloads");
            assert!(status.contains("history recomputed"), "{case}: {status}");
            assert_eq!(game.invariant_failures(), 0, "{case}: settles on resume");
            for i in 5..=6 {
                game.tick(frame_time(i as f32 * 0.016, 0.016));
                assert_eq!(game.invariant_failures(), failures, "{case}");
            }
            if failures > 0 {
                let (rule, compared) = game.invariant_condition().expect("the failed condition");
                let failed = (rule.as_str(), compared.as_deref());
                assert_eq!(failed, ("m.n < 10.0", Some("50 < 10")), "{case}");
            }
        }
    }

    /// A counterfactual replay moves the frame shown but keeps a model input
    /// changed while parked on it: no step made that difference, so it must
    /// not hold back the resumed step's failure.
    #[test]
    fn a_replay_under_a_parked_input_does_not_hide_the_resumed_failure() {
        let source = "let init = { n: 0.0 }\n\
            let input = (m, key, isDown) => if isDown then { n: m.n + 1.0 } else m\n\
            let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
            let invariant = (before, after) => after.n >= before.n\n\
            let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut game = embedded(source);
        for i in 1..=4 {
            game.tick(frame_time(i as f32 * 0.016, 0.016));
        }
        game.seek_scene_to(1).expect("seeks"); // n: 2
        game.key_event(crate::Key::Space as i32, true); // n: 3
        // Only the resumed step drops the score.
        let edited = source.replace(
            "tts) => { n: m.n + 1.0 }",
            "tts) => { n: if m.n == 3.0 then 1.0 else m.n + 10.0 }",
        );
        let status = game.reload_source(&edited).expect("reloads"); // the frame shown: 20
        assert!(status.contains("history recomputed"), "a counterfactual replay: {status}");
        assert_eq!(game.invariant_failures(), 0);
        game.tick(frame_time(0.08, 0.016)); // 3 → 1
        assert_eq!(game.invariant_failures(), 1);
        let (_, compared) = game.invariant_condition().expect("the failed condition");
        assert_eq!(compared.as_deref(), Some("1 >= 2"));
    }

    /// Resuming lets go of a key held in the frame shown but not now. What the
    /// game does then is part of the resumed step, compared with that frame.
    #[test]
    fn a_key_let_go_by_resuming_is_compared_with_the_frame_shown() {
        let mut game = embedded("let init = 0.0\n\
            let input = (m, key, isDown) => if isDown then m else m - 5.0\n\
            let tick = (m, dt, tts) => m + 1.0\n\
            let invariant = (before, after) => after >= before\n\
            let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
            Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n");
        for i in 1..=4 {
            game.tick(frame_time(i as f32 * 0.016, 0.016));
        }
        game.seek_scene_to(2).expect("seeks"); // 3
        game.set_releases(vec![crate::RecordedInput::Key { code: crate::Key::W as i32, is_down: false }]);
        assert_eq!(game.invariant_failures(), 0);
        game.tick(frame_time(0.08, 0.016));
        assert_eq!(game.invariant_failures(), 1);
        let (_, compared) = game.invariant_condition().expect("the failed condition");
        assert_eq!(compared.as_deref(), Some("-2 >= 3"));
    }

    /// A failure reported by an erroring hook that later held is still the
    /// error's record, so a reload drops it.
    #[test]
    fn a_reload_drops_an_error_record_once_the_hook_held() {
        let source = format!(
            "{BOOT}\nlet invariant = (model) => if model.spin > 0.02 then true else model.missing > 0.0\n"
        );
        let mut game = embedded(&source);
        game.tick(frame_time(0.016, 0.016)); // errors
        game.tick(frame_time(0.032, 0.016)); // holds
        assert_eq!(game.invariant_failures(), 1);
        assert!(game.invariant_violation().is_some());
        game.reload_source(&format!("{source}// edited\n")).expect("reloads");
        assert_eq!(game.invariant_violation(), None);
    }

    #[test]
    fn boots_ticks_renders_and_reloads_preserving_the_model() {
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), BOOT.to_string())],
            Box::new(NativePlatform),
        )
        .expect("boot scene loads");

        // A few frames advance the model and produce a real (non-empty) frame.
        for i in 1..=3 {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let frame = game.render(ft);
            assert!(
                !matches!(&frame.scene.obj, crate::SceneObject::Group(children) if children.is_empty()),
                "draw produced the game's scene, not the empty fallback"
            );
        }
        let spun = game.state_debug();
        assert!(spun.contains("spin"), "model is the game's record: {spun}");

        // Push an edited program: the model must survive (spin keeps its
        // accumulated value; only the code changed).
        let edited = BOOT.replace("model.spin + dt", "model.spin + dt + dt");
        let status = game.reload_source(&edited).expect("push reloads");
        assert!(
            status.contains("model preserved"),
            "reload status says so: {status}"
        );
        assert_eq!(
            game.state_debug(),
            spun,
            "the pushed reload preserved the model verbatim"
        );

        // A broken push keeps the old program running.
        let err = game
            .reload_source("let init = { spin: 0.0 }")
            .expect_err("missing tick/draw is a load error");
        assert!(err.contains("tick"), "the error names the contract: {err}");
        let ft = frame_time(0.1, 0.016);
        game.tick(ft.clone());
        let _ = game.render(ft); // still renders under the old program
    }

    /// `BOOT` with a `scroll` field too, that `tick` sets to `step`.
    fn scrolling(init: &str, step: &str) -> String {
        BOOT.replace("{ spin: 0.0 }", &format!("{{ spin: 0.0, scroll: {init} }}"))
            .replace("{ spin: model.spin + dt }", &format!("{{ spin: model.spin + dt, scroll: {step} }}"))
    }

    /// A reload whose code wants a field in a shape the kept model's doesn't
    /// have fails every step: `/state.errors` and the reload's first step say
    /// so, and a fix clears them.
    #[test]
    fn a_reload_that_outgrows_the_kept_model_reports_its_step_errors() {
        let mut game = embedded(&scrolling("0.0", "model.scroll"));
        let step = |game: &mut FunctorLangEmbeddedGame, i: u32| {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render(ft);
        };
        for i in 1..=2 {
            step(&mut game, i);
        }
        let errors = || game.step_errors().unwrap().state();
        assert_eq!((errors().count, errors().failing), (0, false));

        let status = game
            .reload_source(&scrolling("{ y: 0.0 }", "{ y: model.scroll.y }"))
            .expect("the push loads");
        assert!(
            status.contains("model preserved; `scroll` is a number, a record in `init`: if the game fails, `POST /reset`"),
            "{status}"
        );
        for i in 3..=5 {
            step(&mut game, i);
        }
        let log = game.step_errors().unwrap();
        let state = log.state();
        assert!(state.failing, "{state:?}");
        assert_eq!(state.count, 3, "one a step");
        let tick = &state.last[0];
        assert_eq!(tick.entry, "tick");
        assert!(tick.at.starts_with("game.fun:4:"), "{tick:?}");
        assert_eq!(tick.message, "`.y` on a number, not a record");
        assert_eq!((tick.count, tick.frame), (3, game.state_frame().unwrap()));
        assert_eq!(log.first_step_ok(), Some(false));
        assert_eq!(log.failing_error().map(|e| e.entry.as_str()), Some("tick"));

        game.reload_source(&scrolling("{ y: 0.0 }", "{ y: 0.0 }")).expect("the fix loads");
        for i in 6..=7 {
            step(&mut game, i);
        }
        let log = game.step_errors().unwrap();
        assert_eq!((log.state().count, log.state().failing), (0, false));
        assert_eq!(log.first_step_ok(), Some(true));
        assert_eq!(log.failing_error(), None);
    }

    /// A game whose `init` has `fields` besides `n`; `tick` adds `step`.
    fn counting(fields: &str, step: &str) -> String {
        format!(
            "let init = {{ n: 0.0{fields} }}\n\
             let input = (m, key, isDown) => {{ m with n: m.n + 100.0 }}\n\
             let tick = (m, dt, tts) => {{ m with n: m.n + {step} }}\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
             Vec3.make({step}, 0.0, 0.0)), Scene.cube())\n"
        )
    }

    /// Step and draw `frames`; the model then, which no error stopped.
    fn play(game: &mut FunctorLangEmbeddedGame, frames: std::ops::RangeInclusive<u32>) -> String {
        for i in frames {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render(ft);
        }
        assert_eq!(game.step_errors().unwrap().state().last, vec![]);
        game.model.to_string()
    }

    /// An edit that adds a field and the code reading it, in one save: the
    /// kept model gains it from the new `init` and plays on. Removing it
    /// again leaves it there, so adding it back finds the kept value.
    #[test]
    fn a_reload_fills_the_fields_the_kept_model_lacks() {
        let mut game = embedded(&counting(", eye: { y: 1.0 }", "m.eye.y"));
        assert_eq!(play(&mut game, 1..=2), "{ n: 2, eye: { y: 1 } }");

        let grown = counting(", scale: 2.0, eye: { y: 5.0, x: 10.0 }", "m.eye.x * m.scale");
        let status = game.reload_source(&grown).expect("reloads");
        assert!(status.contains("model preserved; filled `scale`, `eye.x` from the new `init`"), "{status}");
        let filled = Some(vec!["scale".to_string(), "eye.x".to_string()]);
        assert_eq!(game.step_errors().unwrap().pushed_filled(), filled);
        assert_eq!(play(&mut game, 3..=3), "{ n: 22, eye: { y: 1, x: 10 }, scale: 2 }");
        assert_eq!(game.step_errors().unwrap().first_step_ok(), Some(true));

        for (source, model) in [
            (counting("", "1.0"), "{ n: 23, eye: { y: 1, x: 10 }, scale: 2 }"),
            (counting(", scale: 3.0", "m.scale"), "{ n: 25, eye: { y: 1, x: 10 }, scale: 2 }"),
        ] {
            let status = game.reload_source(&source).expect("reloads");
            assert!(!status.contains("filled"), "{status}");
            assert_eq!(game.step_errors().unwrap().pushed_filled(), None);
            assert_eq!(play(&mut game, 4..=4), model);
        }
    }

    /// Frames recorded before the edit lack the field too: they are filled,
    /// so one draws, and resumes, whether the reload came before the seek or
    /// after it. Scrubbed, the reload may recompute them from the new `init`
    /// instead (`update` opts out).
    #[test]
    fn a_reload_fills_the_recorded_frames() {
        let update = "let update = (m, msg) => m\n";
        for (extra, seek_first, shown, resumed) in [
            ("", false, "{ n: 2, eye: 10 }", "{ n: 12, eye: 10 }"),
            (update, false, "{ n: 2, eye: 10 }", "{ n: 12, eye: 10 }"),
            (update, true, "{ n: 2, eye: 10 }", "{ n: 12, eye: 10 }"),
            ("", true, "{ n: 20, eye: 10 }", "{ n: 30, eye: 10 }"),
        ] {
            let case = format!("{extra:?}, seek first: {seek_first}");
            let mut game = embedded(&format!("{}{extra}", counting("", "1.0")));
            play(&mut game, 1..=4);
            let grown = format!("{}{extra}", counting(", eye: 10.0", "m.eye"));
            if seek_first {
                game.seek_scene_to(1).expect("seeks");
            }
            let status = game.reload_source(&grown).expect("reloads");
            assert!(status.contains("filled `eye`"), "{case}: {status}");
            assert_eq!(status.contains("history recomputed"), seek_first && extra.is_empty(), "{case}: {status}");
            game.seek_scene_to(0).expect("seeks");
            game.seek_scene_to(1).expect("seeks");
            assert_eq!(game.model.to_string(), shown, "{case}");
            // Played on from there, as the recorded frames and as ghosts.
            let replayed = game.replay_scene(2).expect("replays");
            assert_eq!(replayed[0].0, resumed, "{case}");
            assert_eq!(game.ghost_frames(2, 0.016, 0.032, None).len(), 2, "{case}");
            assert_eq!(game.history_frames(1, 0.016).len(), 1, "{case}");
            let _ = game.render(frame_time(0.032, 0.0));
            assert_eq!(play(&mut game, 5..=5), resumed, "{case}");
        }
    }

    /// A recomputed model has the new `init`'s shape, so a field that changed
    /// shape is no conflict; unless input since the frame keeps the old model.
    #[test]
    fn a_recomputing_reload_resolves_a_changed_shape() {
        for (input, model) in [(false, "{ n: 20, by: { x: 10 } }"), (true, "{ n: 102, by: 1 }")] {
            let mut game = embedded(&counting(", by: 1.0", "m.by"));
            play(&mut game, 1..=4);
            game.seek_scene_to(1).expect("seeks");
            if input {
                game.key_event(crate::Key::Space as i32, true);
            }
            let status = game.reload_source(&counting(", by: { x: 10.0 }", "m.by.x")).expect("reloads");
            assert!(status.contains("history recomputed"), "{status}");
            assert_eq!(status.contains("`by` is a number, a record in `init`"), input, "{status}");
            assert_eq!(game.model.to_string(), model);
        }
    }

    /// An added function runs the new code, and rebinds on later reloads.
    /// History from before it stays seekable until one, as for any function
    /// in the model.
    #[test]
    fn a_reload_fills_a_function() {
        let grown = |by: &str| counting(&format!(", grow: (x) => x + {by}"), "m.grow(0.0)");
        let mut game = embedded(&counting("", "1.0"));
        play(&mut game, 1..=2);
        game.reload_source(&grown("10.0")).expect("reloads");
        assert!(play(&mut game, 3..=3).starts_with("{ n: 12, "));
        game.seek_scene_to(0).expect("seeks");
        assert!(play(&mut game, 4..=4).starts_with("{ n: 11, "));
        let status = game.reload_source(&grown("50.0")).expect("reloads");
        assert!(status.contains("1 stored closure(s) rebound"), "{status}");
        // A new history, from the live frame.
        let (oldest, newest) = game.recorder.scene_frame_range().unwrap();
        assert_eq!((oldest, game.model.to_string().starts_with("{ n: 11, ")), (newest, true));
        assert!(play(&mut game, 5..=5).starts_with("{ n: 61, "));
    }

    /// What fills it is the session's own `init` (a list built in it is the
    /// same one), with its reused values; and the role's, not the file's.
    #[test]
    fn a_reload_fills_from_the_sessions_own_init() {
        let server = |fields: &str, table: &str| {
            let table = format!("let table = List.range(1000.0)\nlet size = {table}\n");
            let role = counting(fields, "1.0").replace("n: 0.0", "n: 7.0");
            format!("{}{table}module Server {{\n{role}}}\n", counting(", eye: 1.0", "m.eye"))
        };
        let mut game = FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), server("", "1.0"))],
            EntryRole::Module("Server".to_string()),
            Box::new(NativePlatform),
        )
        .expect("loads");
        let list = |value: &Value, name: &str| match value {
            Value::Record(fields) => match &fields.iter().find(|(field, _)| field == name).unwrap().1 {
                Value::List(items) => std::rc::Rc::as_ptr(items),
                other => panic!("{other}"),
            },
            Value::List(items) => std::rc::Rc::as_ptr(items),
            other => panic!("{other}"),
        };
        let before = list(&game.session.global("table").unwrap(), "");
        let status = game
            .reload_source(&server(", table: table, own: List.range(9.0)", "2.0"))
            .expect("reloads");
        assert!(status.contains("filled `table`, `own` from"), "{status}");
        assert_eq!(list(&game.model, "table"), before);
        let init = game.session.global("Server.init").unwrap();
        assert_eq!(list(&game.model, "own"), list(&init, "own"));
        assert!(play(&mut game, 1..=1).starts_with("{ n: 8, table: "));
    }

    /// The step after a reload is compared with a frame from before it, which
    /// has the field too; a failure already reported, or pending, is still
    /// the same one when the rule now reads the added field.
    #[test]
    fn a_filled_field_keeps_the_invariants_state() {
        let game_of = |fields: &str, rule: &str, extra: &str| {
            format!("{}let invariant = {rule}\n{extra}", counting(fields, "1.0"))
        };
        let mut game = embedded(&game_of("", "(before, after) => true", ""));
        play(&mut game, 1..=2);
        game.reload_source(&game_of(", cap: 5.0", "(before, after) => after.cap >= before.cap", ""))
            .expect("reloads");
        play(&mut game, 3..=3);
        assert_eq!(game.invariant_violation(), None);

        let mut game = embedded(&game_of("", "(m) => m.n < 2.0", ""));
        play(&mut game, 1..=3);
        assert_eq!(game.invariant_failures(), 1);
        let failure = game.invariant_violation();
        game.reload_source(&game_of(", cap: 2.0", "(m) => m.n < m.cap", "")).expect("reloads");
        play(&mut game, 4..=4);
        assert_eq!((game.invariant_failures(), game.invariant_violation()), (1, failure));

        for extra in ["", "let update = (m, msg) => m\n"] {
            let mut game = embedded(&game_of("", "(m) => m.n < 50.0", extra));
            play(&mut game, 1..=3);
            game.seek_scene_to(0).expect("seeks");
            game.key_event(crate::Key::Space as i32, true); // 1 → 101
            game.reload_source(&game_of(", cap: 50.0", "(m) => m.n < m.cap", extra)).expect("reloads");
            assert_eq!(play(&mut game, 4..=5), "{ n: 103, cap: 50 }");
            assert_eq!(game.invariant_failures(), 1, "{extra:?}");
        }
    }

    /// After a seek or rewind the frame shown decides: it fails if its own
    /// step did, or if `draw` can't draw it.
    #[test]
    fn a_seek_leaves_the_failing_step_behind() {
        // Both raise from the third step on, in the hook named.
        let broken = |hook: &str| match hook {
            "tick" => BOOT.replace("{ spin: model.spin + dt }", "{ spin: if model.spin > 0.03 then model.gone else model.spin + dt }"),
            _ => BOOT.replace("let draw = (model, tts) =>", "let draw = (model, tts) =>\n  let _ = if model.spin > 0.03 then model.gone else 0.0 in"),
        };
        for hook in ["tick", "draw"] {
            for rewind in [false, true] {
                let mut game = FunctorLangEmbeddedGame::create(
                    vec![("game.fun".to_string(), broken(hook))],
                    Box::new(NativePlatform),
                )
                .expect("loads");
                for i in 1..=5 {
                    let ft = frame_time(i as f32 * 0.016, 0.016);
                    game.tick(ft.clone());
                    let _ = game.render(ft);
                }
                // The entry failing, and the frame stamped on it.
                let failing = |game: &FunctorLangEmbeddedGame| {
                    game.step_errors().unwrap().failing_error().map(|e| (e.entry.clone(), e.frame))
                };
                let at = |frame| Some((hook.to_string(), frame));
                let begun = failing(&game);
                assert_eq!(begun.as_ref().map(|(entry, _)| entry.as_str()), Some(hook));
                // Away, back to the latest step, then to a failing one before it.
                for target in [0, 4, 3] {
                    game.seek_scene_to(target).expect("seeks");
                    if hook == "draw" {
                        assert_eq!(failing(&game), None, "not redrawn yet");
                    }
                    let _ = game.render(frame_time(0.08, 0.0));
                    let expected = match (target, hook) {
                        (0, _) => None,
                        // What began the run, as when it was live.
                        (_, "tick") => begun.clone(),
                        (_, _) => at(target + 1),
                    };
                    assert_eq!(failing(&game), expected, "{hook} at {target}");
                }
                // From a healthy frame to a failing one, then a healthy one.
                game.seek_scene_to(1).expect("seeks");
                for target in [3, 0] {
                    if rewind { game.rewind_scene_to(target) } else { game.seek_scene_to(target) }.expect("moves");
                    let _ = game.render(frame_time(0.08, 0.0));
                    let entry = failing(&game).map(|(entry, _)| entry);
                    assert_eq!(entry.as_deref(), (target == 3).then_some(hook), "rewind {rewind}");
                }
            }
        }
    }

    /// A step whose `draw` failed live, between steps, is healthy once shown
    /// again at `alpha` 0, where it draws.
    #[test]
    fn a_redraw_that_succeeds_is_healthy() {
        let source = INTERPOLATED.replace(
            "let draw = (model, tts, alpha) =>",
            "let draw = (model, tts, alpha) =>\n  let _ = if alpha > 0.0 then model.gone else 0.0 in",
        );
        let mut game =
            FunctorLangEmbeddedGame::create(vec![("game.fun".to_string(), source)], Box::new(NativePlatform))
                .expect("loads");
        for i in 1..=3 {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render_at(ft, 0.5);
        }
        let failing = |game: &FunctorLangEmbeddedGame| game.step_errors().unwrap().failing();
        assert!(failing(&game), "live");
        for target in [2, 1] {
            game.seek_scene_to(target).expect("seeks");
            let frame = game.render(frame_time(0.048, 0.0));
            assert_eq!(frame.camera.eye[0], target as f32, "a fresh picture");
            assert!(!failing(&game), "scene frame {target}");
        }
    }

    /// `update` raising between steps, on an input's effect, fails the next
    /// step though its `tick` is healthy; the step after is clean.
    #[test]
    fn a_failing_update_between_steps_is_the_next_steps() {
        let source = BOOT.replace(
            "let tick =",
            "type Msg =\n  | Got(r: float)\n\
let input = (model, key, down) => (model, Effect.random(Got))\n\
let update = (model, msg) =>\n  match msg with\n  | Got(r) => { spin: model.scroll }\n\
let tick =",
        );
        let mut game =
            FunctorLangEmbeddedGame::create(vec![("game.fun".to_string(), source)], Box::new(NativePlatform))
                .expect("loads");
        let failing = |game: &FunctorLangEmbeddedGame| game.step_errors().unwrap().failing();
        for i in 1..=4 {
            if i == 3 {
                game.key_event(crate::Key::W as i32, true);
                assert!(failing(&game), "at once");
            }
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render(ft);
            assert_eq!(failing(&game), i == 3, "step {i}");
        }
        for (target, expected) in [(2, true), (1, false), (3, false)] {
            game.seek_scene_to(target).expect("seeks");
            let _ = game.render(frame_time(0.08, 0.0));
            assert_eq!(failing(&game), expected, "scene frame {target}");
        }
    }

    /// A `draw` that returns something else fails its step, as one that
    /// raises does.
    #[test]
    fn a_draw_that_returns_no_frame_is_a_step_error() {
        let source = format!("{}\nlet draw = (model, tts) => 42.0\n", BOOT.split("let draw").next().unwrap());
        let mut game =
            FunctorLangEmbeddedGame::create(vec![("game.fun".to_string(), source)], Box::new(NativePlatform))
                .expect("loads");
        let ft = frame_time(0.016, 0.016);
        game.tick(ft.clone());
        let _ = game.render(ft);
        let error = game.step_errors().unwrap().failing_error().expect("failing").to_string();
        assert!(error.starts_with("draw: must return Frame.create(camera, scene), got "), "{error}");
    }

    /// A reset starts the running program over: its `init`, no step errors,
    /// and a new history generation that pre-reset frames are not part of.
    #[test]
    fn a_reset_starts_the_running_program_over_from_init() {
        let mut game = embedded(&scrolling("0.0", "model.scroll"));
        let step = |game: &mut FunctorLangEmbeddedGame, i: u32| {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render(ft);
        };
        for i in 1..=3 {
            step(&mut game, i);
        }
        let reshaped = scrolling("{ y: 2.0 }", "{ y: model.scroll.y }");
        game.reload_source(&reshaped).expect("the push loads");
        for i in 4..=5 {
            step(&mut game, i);
        }
        assert!(game.step_errors().unwrap().failing());
        let generation = game.scene_timeline_generation();
        let before = game.state_frame().unwrap();
        assert!(before >= 5, "{before}");

        let status = game.reset().expect("the reset loads");
        assert!(status.contains("model initialized"), "{status}");
        assert_eq!(game.state_json(), serde_json::json!({ "spin": 0.0, "scroll": { "y": 2.0 } }));
        let log = game.step_errors().unwrap();
        assert_eq!((log.state().count, log.failing()), (0, false));
        assert_eq!(log.pushed_first_step_ok(), None, "no push describes a reset");
        assert_ne!(game.scene_timeline_generation(), generation);
        assert_eq!(game.scene_branches().last(), Some(&0), "nothing is shared across a reset");
        assert_eq!(game.project_sources().unwrap()[0].1, reshaped, "the code is kept");

        step(&mut game, 1);
        assert!(!game.step_errors().unwrap().failing());
        assert!(game.state_frame().unwrap() < before, "frames number from the reset");
        // Rewinding as far as the old numbering went lands in the new history:
        // every pre-reset model's `scroll` was a number.
        crate::protocol::rewind_to_state_frame(&mut game, before).expect("clamped");
        assert_eq!(game.state_json()["scroll"]["y"], 2.0);
    }

    /// An effect-result `update` that fails every step is a step error too,
    /// though the drain loses its position.
    #[test]
    fn a_failing_effect_result_update_is_a_step_error() {
        let source = BOOT
            .replace(
                "let tick = (model, dt, tts) => { spin: model.spin + dt }",
                "type Msg =\n  | Got(r: float)\n\
let tick = (model, dt, tts) => (model, Effect.random(Got))\n\
let update = (model, msg) =>\n  match msg with\n  | Got(r) => { spin: model.scroll }",
            );
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source)],
            Box::new(NativePlatform),
        )
        .expect("loads");
        for i in 1..=2 {
            let ft = frame_time(i as f32 * 0.016, 0.016);
            game.tick(ft.clone());
            let _ = game.render(ft);
        }
        let state = game.step_errors().unwrap().state();
        assert!(state.failing, "{state:?}");
        let error = &state.last[0];
        assert_eq!((error.entry.as_str(), error.at.as_str()), ("effects", ""), "{error:?}");
        assert!(error.message.contains("scroll"), "{error:?}");
    }

    #[test]
    fn a_prefixed_role_resolves_and_names_the_prefixed_contract() {
        // The boot scene as a `server` role (same-file entries): every entry
        // binding resolves through the prefix as camelCase.
        let server_boot = BOOT
            .replace("let init", "let serverInit")
            .replace("let tick", "let serverTick")
            .replace("let draw", "let serverDraw");
        let mut game = FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), server_boot)],
            EntryRole::Prefix("server".to_string()),
            Box::new(NativePlatform),
        )
        .expect("prefixed role loads");
        let ft = frame_time(0.016, 0.016);
        game.tick(ft.clone());
        let frame = game.render(ft);
        assert!(
            !matches!(&frame.scene.obj, crate::SceneObject::Group(children) if children.is_empty()),
            "serverDraw produced the game's scene, not the empty fallback"
        );
        assert!(
            game.state_debug().contains("spin"),
            "serverTick advanced the model"
        );

        // The prefixed sibling of the broken-push case below: a push missing
        // the role's tick names `serverTick`, never the canonical `tick`.
        let err = game
            .reload_source("let serverInit = { spin: 0.0 }")
            .expect_err("missing serverTick/serverDraw is a load error");
        assert!(
            err.contains("serverTick"),
            "the error names the prefixed contract: {err}"
        );

        // An UNPREFIXED program under the server role misses the contract —
        // and the error teaches the resolved name it looked for.
        let err = match FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), BOOT.to_string())],
            EntryRole::Prefix("server".to_string()),
            Box::new(NativePlatform),
        ) {
            Err(err) => err,
            Ok(_) => panic!("unprefixed bindings don't satisfy a prefixed role"),
        };
        assert!(err.contains("serverInit"), "{err}");
    }

    /// A `{ "file": …, "module": "Server" }` role runs the BLOCK's members as
    /// its contract on the EMBEDDED producer too (the web/device shells), and
    /// keeps re-resolving them on every pushed reload: an edit inside the
    /// block lands with the model preserved, while a push that removes the
    /// block fails loudly — naming it — and keeps the old program.
    #[test]
    fn a_module_role_resolves_and_hot_reloads_on_a_push() {
        let role_src = |probe: f64| {
            format!(
                "{BOOT}module Server {{\n\
                 let init = {{ n: 7.0 }}\n\
                 let tick = (m, dt, tts) => m\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n\
                 let probe = {probe}.0\n\
                 }}\n"
            )
        };
        let mut game = FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), role_src(1.0))],
            EntryRole::Module("Server".to_string()),
            Box::new(NativePlatform),
        )
        .expect("module role loads");
        // The role's contract is the block's, not the file's top level: the
        // file's own `init` is `{ spin: 0.0 }`.
        assert_eq!(game.names.tick, "Server.tick");
        assert!(
            game.state_debug().contains("n: 7"),
            "the block's init is the role's model: {}",
            game.state_debug()
        );
        let ft = frame_time(0.016, 0.016);
        game.tick(ft.clone());
        let _ = game.render(ft);

        // A push re-resolves the block: the edit lands, the model survives.
        game.reload_source(&role_src(2.0)).expect("push reloads");
        assert_eq!(game.names.tick, "Server.tick");
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "the edit must have landed"
        );
        assert!(game.state_debug().contains("n: 7"), "model preserved");

        // Deleting the block fails the reload naming it, keeping the program.
        let err = game
            .reload_source(BOOT)
            .expect_err("a role whose module vanished cannot load");
        assert!(
            err.contains("module Server"),
            "the error names the block: {err}"
        );
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "the old program keeps running"
        );
    }

    /// An unknown role module is a load error naming the role's file and the
    /// blocks it DOES declare — the resolver's teaching error, reaching the
    /// embedded shells' boot path.
    #[test]
    fn an_unknown_role_module_lists_the_files_blocks() {
        let source = format!("{BOOT}module Server {{ let probe = 1.0 }}\n");
        let err = FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), source)],
            EntryRole::Module("Sever".to_string()),
            Box::new(NativePlatform),
        )
        .err()
        .expect("an unknown block cannot boot");
        assert!(
            err.contains("no inline `module Sever") && err.contains("it declares: Server"),
            "{err}"
        );
    }

    /// The DEVICE path (`functor run vr`): the APK boots its embedded scene
    /// under the plain contract and learns the role from the push itself.
    /// This is the whole wire loop minus HTTP — adopt the declared role, load,
    /// re-push under it, and reject a push that deletes the block.
    #[test]
    fn a_pushed_role_boots_re_resolves_and_survives_a_broken_push() {
        let role_src = |probe: f64| {
            format!(
                "let unrelated = 1.0\n\
                 module Server {{\n\
                 let init = {{ n: 7.0 }}\n\
                 let tick = (m, dt, tts) => m\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n\
                 let probe = {probe}.0\n\
                 }}\n"
            )
        };
        // The APK's boot: the unprefixed contract, no role in sight.
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("boot.fun".to_string(), BOOT.to_string())],
            Box::new(NativePlatform),
        )
        .expect("boot scene loads");
        assert_eq!(game.names.tick, "tick");

        // `POST /load-project?module=Server`. The pushed file has NO top-level
        // contract, so reaching a loaded state at all proves the role resolved.
        let files = |probe: f64| vec![("game.fun".to_string(), role_src(probe))];
        crate::protocol::load_with_role(
            &mut game,
            Some(EntryRole::Module("Server".to_string())),
            |game| game.load_project(&files(1.0)),
        )
        .expect("the declared role boots on the push");
        assert_eq!(game.names.tick, "Server.tick");
        assert!(
            game.state_debug().contains("n: 7"),
            "{}",
            game.state_debug()
        );

        // A re-push re-resolves the same role and preserves the model.
        crate::protocol::reload_with_role(
            &mut game,
            Some(EntryRole::Module("Server".to_string())),
            |game| game.reload_project(&files(2.0)),
        )
        .expect("the re-push reloads");
        assert_eq!(game.names.tick, "Server.tick");
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "the edit landed"
        );
        assert!(game.state_debug().contains("n: 7"), "model preserved");

        // A push that DELETES the block fails loudly naming it; the old
        // program AND its role keep running, so the next good push works.
        let err = crate::protocol::reload_with_role(
            &mut game,
            Some(EntryRole::Module("Server".to_string())),
            |game| game.reload_project(&[("game.fun".to_string(), "let unrelated = 1.0\n".into())]),
        )
        .expect_err("a role whose block vanished cannot load");
        assert!(err.contains("module Server"), "{err}");
        assert_eq!(game.names.tick, "Server.tick", "the role is intact");
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "the old program keeps running"
        );
        crate::protocol::reload_with_role(&mut game, None, |game| game.reload_project(&files(3.0)))
            .expect("a role-less push runs the role already in force");
        assert_eq!(game.names.tick, "Server.tick");

        // A DIFFERENT role on the model-preserving route is refused: adopting
        // it would hand Server's model to the plain contract's `tick`. The
        // error names the route that does start a new game.
        let err = crate::protocol::reload_with_role(
            &mut game,
            Some(EntryRole::Prefix(String::new())),
            |game| game.reload_project(&files(4.0)),
        )
        .expect_err("a role CHANGE is not a model-preserving reload");
        assert!(err.contains("/load-project"), "{err}");
        assert_eq!(game.names.tick, "Server.tick", "the role is untouched");

        // The same change IS a load — a new game, its model from `init`.
        crate::protocol::load_with_role(
            &mut game,
            Some(EntryRole::Prefix(String::new())),
            |game| game.load_project(&[("boot.fun".to_string(), BOOT.to_string())]),
        )
        .expect("a role change loads as a new game");
        assert_eq!(game.names.tick, "tick");
    }

    /// A prefixed role's EFFECTS must fold through the role's own update
    /// (`serverUpdate`), not the canonical `update` — the drain would
    /// otherwise fail its call and silently drop every message.
    #[test]
    fn a_prefixed_role_drains_its_effects_through_its_own_update() {
        let source = "\
type Msg = | GotTime(t: Float)\n\
let serverInit = { ticks: 0.0, stamped: 0.0 }\n\
let serverUpdate = (m, msg) =>\n\
  match msg with\n\
  | GotTime(t) => { m with stamped: m.stamped + 1.0 }\n\
let serverTick = (m, dt, tts) =>\n\
  ({ m with ticks: m.ticks + dt }, Effect.now((t) => GotTime(t)))\n\
let serverDraw = (m, tts) =>\n\
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut game = FunctorLangEmbeddedGame::create_for_role(
            vec![("game.fun".to_string(), source.to_string())],
            EntryRole::Prefix("server".to_string()),
            Box::new(NativePlatform),
        )
        .expect("prefixed role loads");
        game.tick(frame_time(0.016, 0.016));
        let model = game.state_debug();
        assert!(
            model.contains("stamped: 1"),
            "serverTick's Effect.now result reached serverUpdate: {model}"
        );
    }

    #[test]
    fn loading_a_new_project_initializes_its_own_model() {
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("boot.fun".to_string(), BOOT.to_string())],
            Box::new(NativePlatform),
        )
        .expect("boot scene loads");
        game.tick(frame_time(0.016, 0.016));

        let project = BOOT
            .replace("spin:", "speed:")
            .replace("model.spin", "model.speed");
        let status = game
            .load_project(&[("game.fun".to_string(), project)])
            .expect("new project loads");

        assert!(status.contains("model initialized"), "{status}");
        let model = game.state_debug();
        assert!(model.contains("speed"), "{model}");
        assert!(!model.contains("spin"), "{model}");
        let ft = frame_time(0.032, 0.016);
        game.tick(ft.clone());
        let frame = game.render(ft);
        assert!(
            !matches!(&frame.scene.obj, crate::SceneObject::Group(children) if children.is_empty()),
            "new project renders with its initialized model"
        );
    }

    #[test]
    fn partial_body_input_is_recorded_and_clears_on_loss() {
        let source = r#"
let config = Config.create() |> Config.xr(Xr.create() |> Xr.bodyTracking(true))
let init = false
let sampledInput = (m, s: Input.snapshot) =>
  match Option.bind((xr: Input.xr) => xr.body, s.xr) with
  | Option.None => false
  | Option.Some(b) =>
    let knee = b.joints.leftKnee in
    b.fidelity == "high" && b.confidence == 0.75 &&
    knee.positionTracked && not knee.orientationTracked &&
    Option.isNone(knee.orientation) && Option.isNone(b.joints.rightKnee.position) &&
    Option.map((p: Input.point3) => p.y, knee.position) == Option.Some(0.5)
let tick = (m, dt, tts) => m
let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".into(), source.into())], Box::new(NativePlatform),
        ).unwrap();
        let mut snapshot = crate::InputSnapshot::default();
        snapshot.xr = Some(serde_json::from_value(serde_json::json!({
            "body": {"confidence": 0.75, "fidelity": "high", "joints": {
                "left_knee": {"position": [-0.2, 0.5, 0.0], "position_tracked": true}
            }}
        })).unwrap());
        game.sampled_input(&snapshot);
        game.tick(frame_time(0.016, 0.016));
        assert_eq!(game.state_debug(), "true");
        assert!(matches!(game.recorded_inputs_at(0).as_slice(),
            [crate::RecordedInput::Snapshot(recorded)] if recorded.as_ref() == &snapshot));
        snapshot.xr.as_mut().unwrap().body = None;
        game.sampled_input(&snapshot);
        game.tick(frame_time(0.032, 0.016));
        assert_eq!(game.state_debug(), "false");
    }

    #[test]
    fn sampled_input_is_typed_delivered_and_recorded_per_tick() {
        let source = r#"
let init = {
  trigger: 0.0,
  held: 0.0,
  pressed: 0.0,
  released: 0.0,
  mousePressed: false,
  mouseReleased: false,
  mouseX: 0.0,
  padX: 0.0,
  padSouth: false,
  padTrigger: 0.0,
  touchCount: 0.0,
  tapX: 0.0,
  releasedCount: 0.0
}
let sampledInput = (model, snapshot: Input.snapshot) =>
  let (padX, padSouth, padTrigger) =
    (match snapshot.gamepad with
     | Option.Some(pad) => (pad.leftStick.x, pad.south, pad.rightTrigger)
     | Option.None => (0.0, false, 0.0)) in
  let (touchCount, tapX, releasedCount) =
    (match snapshot.touch with
     | Option.Some(t) =>
       (List.length(t.touches),
        t.pressed |> List.head |> Option.map((p) => p.x) |> Option.defaultValue(0.0),
        List.length(t.released))
     | Option.None => (0.0, 0.0, 0.0)) in
  match snapshot.xr with
  | Option.Some(xr) => {
      trigger: xr.right.trigger,
      held: List.length(snapshot.heldKeys),
      pressed: List.length(snapshot.pressedKeys),
      released: List.length(snapshot.releasedKeys),
      mousePressed: snapshot.mouse.pressed.left,
      mouseReleased: snapshot.mouse.released.right,
      mouseX: snapshot.mouse.x,
      padX: padX,
      padSouth: padSouth,
      padTrigger: padTrigger,
      touchCount: touchCount,
      tapX: tapX,
      releasedCount: releasedCount
    }
  | Option.None => model
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        assert!(game.samples_input());

        let snapshot = crate::InputSnapshot {
            held_keys: vec![crate::Key::W, crate::Key::Space],
            pressed_keys: vec![crate::Key::Space],
            released_keys: vec![crate::Key::Enter],
            mouse: crate::MouseSnapshot {
                x: 42,
                y: 9,
                pressed: crate::MouseButtons {
                    left: true,
                    ..crate::MouseButtons::default()
                },
                released: crate::MouseButtons {
                    right: true,
                    ..crate::MouseButtons::default()
                },
                ..Default::default()
            },
            xr: Some(crate::XrInputSnapshot {
                right: crate::XrControllerSnapshot {
                    active: true,
                    trigger: 0.625,
                    ..crate::XrControllerSnapshot::default()
                },
                ..crate::XrInputSnapshot::default()
            }),
            gamepad: Some(crate::GamepadSnapshot {
                left_stick: [-0.5, 1.0],
                south: true,
                right_trigger: 0.25,
                ..crate::GamepadSnapshot::default()
            }),
            touch: Some(crate::TouchSnapshot {
                touches: vec![crate::TouchPoint {
                    id: 0,
                    x: 120.0,
                    y: 48.0,
                }],
                pressed: vec![crate::TouchPoint {
                    id: 0,
                    x: 118.5,
                    y: 50.0,
                }],
                released: vec![crate::TouchPoint {
                    id: 1,
                    x: 10.0,
                    y: 10.0,
                }],
            }),
            ..crate::InputSnapshot::default()
        };
        game.sampled_input(&snapshot);
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));

        let model = game.state_debug();
        assert!(model.contains("trigger: 0.625"), "{model}");
        assert!(model.contains("held: 2"), "{model}");
        assert!(model.contains("pressed: 1"), "{model}");
        assert!(model.contains("released: 1"), "{model}");
        assert!(model.contains("mousePressed: true"), "{model}");
        assert!(model.contains("mouseReleased: true"), "{model}");
        assert!(model.contains("mouseX: 42"), "{model}");
        assert!(model.contains("padX: -0.5"), "{model}");
        assert!(model.contains("padSouth: true"), "{model}");
        assert!(model.contains("padTrigger: 0.25"), "{model}");
        assert!(model.contains("touchCount: 1"), "{model}");
        assert!(model.contains("tapX: 118.5"), "{model}");
        assert!(model.contains("releasedCount: 1"), "{model}");
        assert!(matches!(
            game.recorded_inputs_at(0).as_slice(),
            [crate::RecordedInput::Snapshot(recorded)] if recorded.as_ref() == &snapshot
        ));
    }

    /// Lightmap layer intensities are model state: seeking back to a frame
    /// redraws exactly that frame's `Texture.withLayers` (switch and flicker).
    #[test]
    fn a_scrub_redraws_the_frames_layer_intensities() {
        let source = r#"
let px = { width: 1.0, height: 1.0, format: Texture.Rgb8, colorSpace: Texture.Linear, pixels: Bytes.fromU8([0.0, 0.0, 0.0]) }
let layer = (id) => { id: id, pixels: Bytes.fromU8([255.0, 255.0, 255.0]) }
let lm = Texture.atlas({ images: [{ pixels: px, layers: [layer(1.0), layer(2.0)] }], padding: 0.0, maxSize: 4.0 })
let room = Model.static({
  positions: Bytes.fromF32le([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
  normals: Bytes.fromF32le([0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
  uvs: Bytes.fromF32le([]), uvs2: Bytes.fromF32le([0.5, 0.5, 0.5, 0.5, 0.5, 0.5]),
  triangles: Bytes.fromU32le([0.0, 1.0, 2.0]), groups: [],
  lightmap: Option.Some({ texture: lm.texture, scale: 1.0, floor: Color.rgb(0.0, 0.0, 0.0) })
})
let init = { on: false, lights: Map.fromList([]) }
let tick = (model, dt, tts) =>
  let on = if model.on then false else true in
  { on: on, lights: Map.fromList([(1.0, if on then 1.0 else 0.0), (2.0, 0.5 + 0.5 * Math.sin(tts * 13.0))]) }
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, 3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.modelOf(room) |> Scene.withLightmap(Texture.withLayers(model.lights, lm.texture)))
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("layered game loads");
        let intensities = |frame: &Frame| match &frame.scene.obj {
            crate::SceneObject::Model(model) => match &model.overrides[..] {
                [(_, crate::scene3d::MeshOverride::Lightmap(crate::TextureDescription::Layered {
                    intensities,
                    ..
                }))] => intensities.clone(),
                other => panic!("expected a layered lightmap, got {other:?}"),
            },
            other => panic!("expected a model, got {other:?}"),
        };
        let mut seen = Vec::new();
        for i in 1..=4 {
            let ft = frame_time(i as f32 * 0.1, 0.1);
            game.tick(ft.clone());
            let frame = game.render(ft);
            seen.push((game.current_scene_frame().unwrap(), intensities(&frame)));
        }
        assert_ne!(seen[0].1, seen[1].1, "the switch and flicker move");
        for (at, want) in seen.iter().rev() {
            game.seek_scene_to(*at).expect("seekable");
            assert_eq!(&intensities(&game.render(frame_time(9.0, 0.1))), want, "frame {at}");
        }
    }

    #[test]
    fn sampled_input_is_applied_after_a_resuming_scrub_restores_the_model() {
        let source = r#"
let init = { sample: 0, ticks: 0.0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { sample: snapshot.mouse.x, ticks: model.ticks }
let tick = (model, dt, tts) =>
  { sample: model.sample, ticks: model.ticks + 1.0 }
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        let snapshot = |x| crate::InputSnapshot {
            mouse: crate::MouseSnapshot {
                x,
                y: 0,
                ..Default::default()
            },
            ..crate::InputSnapshot::default()
        };

        game.sampled_input(&snapshot(1));
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.sampled_input(&snapshot(2));
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        game.seek_scene_to(0).expect("frame zero remains seekable");

        // The queued live sample belongs to the new branch. It must land after
        // Resume restores frame zero, or that restoration silently erases it.
        game.sampled_input(&snapshot(10));
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));

        let model = game.state_debug();
        assert!(model.contains("sample: 10"), "{model}");
        assert!(model.contains("ticks: 2"), "{model}");
        assert!(matches!(
            game.recorded_inputs_at(1).as_slice(),
            [crate::RecordedInput::Snapshot(recorded)] if recorded.mouse.x == 10
        ));
    }

    /// A key held in the frame play resumes from, but not now, is let go: in
    /// the model, in the step's edges, and in the log a replay reads.
    #[test]
    fn resuming_releases_what_is_no_longer_held() {
        let source = r#"
let init = { walking: false, firing: false }
let input = (model, key, isDown) =>
  if key == Key.W then { model with walking: isDown } else model
let mouseButton = (model, button, isDown) => { model with firing: isDown }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("game loads");
        let (w, left) = (crate::Key::W, crate::MouseButton::Left);
        let step = |game: &mut FunctorLangEmbeddedGame, n: f32| {
            game.tick(frame_time(n / 60.0, 1.0 / 60.0));
        };
        game.key_event(w as i32, true);
        game.mouse_button(left as i32, true);
        step(&mut game, 1.0);
        game.key_event(w as i32, false);
        game.mouse_button(left as i32, false);
        step(&mut game, 2.0);
        assert_eq!(game.held_input(), Default::default());

        // Pressed again while paused, W carries on; the button is let go, once
        // the step runs.
        let none = Default::default();
        let buttons = crate::MouseButtons::default();
        let w_down = std::collections::BTreeSet::from([w]);
        game.seek_scene_to(0).expect("frame zero remains seekable");
        let again = crate::protocol::release_stale_input(&mut game, &none, buttons, &w_down);
        assert_eq!(again, vec![w]);
        assert!(game.state_debug().contains("firing: true"), "{}", game.state_debug());
        step(&mut game, 2.0);
        assert!(game.state_debug().contains("walking: true"), "{}", game.state_debug());
        assert!(game.state_debug().contains("firing: false"), "{}", game.state_debug());

        // Then let go while paused: W is too, once.
        for n in [3.0, 4.0] {
            crate::protocol::release_stale_input(&mut game, &none, buttons, &none);
            step(&mut game, n);
        }
        assert!(game.state_debug().contains("walking: false"), "{}", game.state_debug());
        let release = |code| crate::RecordedInput::Key { code, is_down: false };
        assert_eq!(game.recorded_inputs_at(2), vec![release(w as i32)]);
        assert_eq!(game.recorded_inputs_at(3), vec![]);
    }

    /// A game that samples input sees the release among the step's edges, and
    /// one key held since before play began is still known.
    #[test]
    fn a_sampled_game_sees_the_release_of_a_stale_key() {
        let source = r#"
let init = { released: 0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { released: model.released + List.length(snapshot.releasedKeys) }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        let held = crate::InputSnapshot {
            held_keys: vec![crate::Key::W],
            ..Default::default()
        };
        game.sampled_input(&held);
        game.tick(frame_time(0.0, 0.0));
        assert_eq!(game.held_input().held_keys, vec![crate::Key::W], "from the bootstrap");
        game.sampled_input(&held);
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        for n in [2.0, 3.0] {
            let none = Default::default();
            crate::protocol::release_stale_input(&mut game, &none, Default::default(), &none);
            game.sampled_input(&crate::InputSnapshot::default());
            game.tick(frame_time(n / 60.0, 1.0 / 60.0));
        }
        assert!(game.state_debug().contains("released: 1"), "{}", game.state_debug());
    }

    /// `GET /input-log` numbers steps as `/state` numbers `frame`, with the
    /// clock and the snapshot each consumed.
    #[test]
    fn the_input_log_reports_each_steps_clock_and_snapshot() {
        let source = r#"
let init = { sample: 0 }
let sampledInput = (model, snapshot: Input.snapshot) => { sample: snapshot.mouse.x }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), source.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        let dt = 1.0 / 60.0;
        for x in 1..=3 {
            let snapshot = crate::InputSnapshot {
                mouse: crate::MouseSnapshot { x, ..Default::default() },
                ..crate::InputSnapshot::default()
            };
            game.sampled_input(&snapshot);
            game.tick(frame_time(x as f32 * dt, dt));
        }

        let log = crate::protocol::input_log(&game, 2);
        assert_eq!((log.oldest, log.newest), (1, 3));
        assert_eq!(game.state_frame(), Some(log.newest));
        let steps: Vec<_> = log
            .steps
            .iter()
            .map(|s| (s.frame, s.tts, s.dts, s.input.as_ref().map(|i| i.mouse.x)))
            .collect();
        assert_eq!(steps, vec![(2, 2.0 * dt, dt, Some(2)), (3, 3.0 * dt, dt, Some(3))]);
        assert!(crate::protocol::input_log(&game, 4).steps.is_empty());
    }

    /// `/state.clock`, `/seek` and the input log's marks all number frames as
    /// `/state` does: a seek shows a frame and keeps the future, the next
    /// step branches from it.
    #[test]
    fn the_clock_seek_and_marks_number_frames_as_state_does() {
        use crate::debug_protocol::{RecordedFrames, TimelineMark};
        use crate::protocol::{clock_state, input_log, seek_to_state_frame};
        let mut game = parked_input_game();
        assert_eq!(clock_state(&game, false, None).recorded, None);
        let dt = 1.0 / 60.0;
        for frame in 1..=3 {
            if frame == 2 {
                game.key_event(crate::Key::Space as i32, true);
            }
            game.tick(frame_time(frame as f32 * dt, dt));
        }
        let clock = clock_state(&game, true, None);
        assert!(clock.paused);
        assert_eq!(
            clock.recorded,
            Some(RecordedFrames {
                oldest: 1,
                newest: 3
            })
        );
        let steps = input_log(&game, 1).steps;
        let marks: Vec<_> = steps.iter().map(|s| s.marks.clone()).collect();
        let space = TimelineMark {
            kind: "key-down".into(),
            label: "Space down".into(),
        };
        assert_eq!(marks, vec![vec![], vec![space], vec![]]);
        // The same event as replay data (v40).
        let events: Vec<_> = steps.into_iter().map(|s| s.events).collect();
        let down = crate::RecordedInput::Key {
            code: crate::Key::Space as i32,
            is_down: true,
        };
        assert_eq!(events, vec![vec![], vec![down], vec![]]);

        assert_eq!(
            seek_to_state_frame(&mut game, 2).as_deref(),
            Ok("showing frame 2")
        );
        assert_eq!(game.state_frame(), Some(2));
        // The future is kept: seek forward again.
        assert_eq!(clock_state(&game, true, None).recorded, clock.recorded);
        assert_eq!(
            seek_to_state_frame(&mut game, 99).as_deref(),
            Ok("showing frame 3 (requested 99, clamped to the recorded window)")
        );
        seek_to_state_frame(&mut game, 1).unwrap();
        // The next step branches: frames 2 and 3 are replaced.
        game.tick(frame_time(2.0 * dt, dt));
        let branched = clock_state(&game, true, None);
        assert_eq!(
            branched.recorded,
            Some(RecordedFrames {
                oldest: 1,
                newest: 2
            })
        );
        assert_ne!(branched.generation, clock.generation);
        // It shares frame 1 with the history it left.
        assert_eq!(crate::protocol::input_log(&game, 1).branches, [1]);
        assert_eq!(game.state_frame(), Some(2));
    }

    /// Each key press counts and fires a raycast; each answer counts.
    const PARKED_INPUT_GAME: &str = r#"
type Msg<'h> = | Hit(hit: 'h)
let init = { presses: 0.0, answers: 0.0, ticks: 0.0 }
let input = (model, key, isDown) =>
  if isDown then
    ({ model with presses: model.presses + 1.0 },
     Physics.raycast(Vec3.make(0.0, 1.0, 0.0), Vec3.make(0.0, 0.0 - 1.0, 0.0), 5.0, Hit))
  else model
let update = (model, msg) => { model with answers: model.answers + 1.0 }
let tick = (model, dt, tts) => { model with ticks: model.ticks + 1.0 }
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;

    fn parked_input_game() -> FunctorLangEmbeddedGame {
        FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), PARKED_INPUT_GAME.to_string())],
            Box::new(NativePlatform),
        )
        .expect("input game loads")
    }

    /// An edge event delivered while parked on a scrubbed frame runs its hook
    /// at once, and the input log records it on the branch's first frame. The
    /// resume must keep its model change and the query it issued, or replaying
    /// that log applies an input the branch never saw.
    #[test]
    fn input_while_parked_on_a_scrub_survives_the_resume() {
        let mut game = parked_input_game();
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        game.seek_scene_to(0).expect("frame zero remains seekable");

        game.key_event(crate::Key::Space as i32, true);
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));

        let model = game.state_debug();
        assert!(model.contains("presses: 1"), "{model}");
        assert!(model.contains("answers: 1"), "{model}");
        assert!(model.contains("ticks: 2"), "{model}");
        assert!(matches!(
            game.recorded_inputs_at(1).as_slice(),
            [crate::RecordedInput::Key { is_down: true, .. }]
        ));
    }

    /// A seek discards input since the frame — its model change, its log
    /// entry, and the query it issued.
    #[test]
    fn a_seek_drops_input_from_before_it() {
        let mut game = parked_input_game();
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        game.key_event(crate::Key::Space as i32, true);
        game.seek_scene_to(0).expect("frame zero remains seekable");
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));

        let model = game.state_debug();
        assert!(model.contains("presses: 0"), "{model}");
        assert!(model.contains("answers: 0"), "{model}");
        assert!(game.recorded_inputs_at(1).is_empty());
    }

    /// Input delivered since the last frame belongs to the next one, where the
    /// log records it. A reload in between must not fold it into the last
    /// frame's snapshot too, or a replay from there applies it twice.
    #[test]
    fn reload_keeps_pending_input_out_of_the_recorded_snapshot() {
        let mut game = parked_input_game();
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.key_event(crate::Key::Space as i32, true);
        game.reload_source(&format!("{PARKED_INPUT_GAME}\n// edited\n"))
            .expect("reload");
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        assert!(game.state_debug().contains("presses: 1"));
        assert_eq!(game.recorded_inputs_at(1).len(), 1, "logged on frame 1");

        game.seek_scene_to(0).expect("seek");
        let model = game.state_debug();
        assert!(model.contains("presses: 0"), "{model}");
    }

    #[test]
    fn reload_that_adds_sampled_input_keeps_selected_snapshot_semantics() {
        let old = r#"
let init = { n: 0.0, gate: 0.0 }
let tick = (model, dt, tts) =>
  { n: model.n + 1.0, gate: model.gate }
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let new = r#"
let init = { n: 0.0, gate: 0.0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { n: model.n, gate: 1.0 }
let tick = (model, dt, tts) =>
  { n: model.n + model.gate, gate: model.gate }
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), old.to_string())],
            Box::new(NativePlatform),
        )
        .expect("edge-only game loads");
        for frame in 1..=3 {
            game.tick(frame_time(frame as f32 / 60.0, 1.0 / 60.0));
        }
        game.seek_scene_to(0).expect("frame zero is seekable");

        let status = game.reload_source(new).expect("sampled hook reloads");
        let model = game.state_debug();
        assert!(model.contains("n: 1"), "{model}");
        assert!(model.contains("gate: 0"), "{model}");
        assert!(!status.contains("history recomputed"), "{status}");

        // The missing historical coeffects are a property of the retained
        // timeline, not just this code swap. A second edit while still
        // scrubbed must not re-enable origin replay.
        let status = game.reload_source(new).expect("second reload succeeds");
        let model = game.state_debug();
        assert!(model.contains("n: 1"), "{model}");
        assert!(model.contains("gate: 0"), "{model}");
        assert!(!status.contains("history recomputed"), "{status}");

        // Recording a sampled frame does not fill the older gap. Seeking back
        // across that gap and reloading must keep selected-snapshot semantics.
        game.sampled_input(&crate::InputSnapshot::default());
        game.tick(frame_time(4.0 / 60.0, 1.0 / 60.0));
        game.seek_scene_to(0).expect("frame zero remains seekable");
        let status = game.reload_source(new).expect("later reload succeeds");
        let model = game.state_debug();
        assert!(model.contains("n: 1"), "{model}");
        assert!(model.contains("gate: 0"), "{model}");
        assert!(!status.contains("history recomputed"), "{status}");
    }

    #[test]
    fn removing_and_readding_sampled_input_reuses_complete_coeffects() {
        let sampled = r#"
let init = { sum: 0.0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { sum: model.sum + snapshot.mouse.x }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let without_sampled = r#"
let init = { sum: 0.0 }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), sampled.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        for (frame, x) in [1, 2, 3].into_iter().enumerate() {
            game.sampled_input(&crate::InputSnapshot {
                mouse: crate::MouseSnapshot {
                    x,
                    y: 0,
                    ..Default::default()
                },
                ..crate::InputSnapshot::default()
            });
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        }
        game.seek_scene_to(0).expect("frame zero is seekable");

        let removed = game
            .reload_source(without_sampled)
            .expect("removing the hook reloads");
        assert!(removed.contains("history recomputed"), "{removed}");
        let readded = game
            .reload_source(sampled)
            .expect("re-adding the hook reloads");
        assert!(readded.contains("history recomputed"), "{readded}");

        game.seek_scene_to(2)
            .expect("rebuilt future remains seekable");
        let model = game.state_debug();
        assert!(model.contains("sum: 6"), "{model}");
    }

    #[test]
    fn adding_sampled_input_before_the_first_step_keeps_origin_complete() {
        let old = r#"
let init = { sum: 0.0 }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let sampled = r#"
let init = { sum: 0.0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { sum: model.sum + snapshot.mouse.x }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), old.to_string())],
            Box::new(NativePlatform),
        )
        .expect("edge-only game loads");
        game.reload_source(sampled)
            .expect("hook added before the first step");

        for (frame, x) in [1, 2].into_iter().enumerate() {
            game.sampled_input(&crate::InputSnapshot {
                mouse: crate::MouseSnapshot {
                    x,
                    y: 0,
                    ..Default::default()
                },
                ..crate::InputSnapshot::default()
            });
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        }
        game.seek_scene_to(0).expect("frame zero is seekable");
        let status = game.reload_source(sampled).expect("later reload succeeds");
        assert!(status.contains("history recomputed"), "{status}");
        game.seek_scene_to(1)
            .expect("rebuilt future remains seekable");
        let model = game.state_debug();
        assert!(model.contains("sum: 3"), "{model}");
    }

    #[test]
    fn rewinding_before_a_sample_gap_restores_origin_replay() {
        let sampled = r#"
let init = { sum: 0.0 }
let sampledInput = (model, snapshot: Input.snapshot) =>
  { sum: model.sum + snapshot.mouse.x }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let without_sampled = r#"
let init = { sum: 0.0 }
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#;
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), sampled.to_string())],
            Box::new(NativePlatform),
        )
        .expect("sampled-input game loads");
        for (frame, x) in [1, 2, 3].into_iter().enumerate() {
            game.sampled_input(&crate::InputSnapshot {
                mouse: crate::MouseSnapshot {
                    x,
                    y: 0,
                    ..Default::default()
                },
                ..crate::InputSnapshot::default()
            });
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        }

        game.reload_source(without_sampled)
            .expect("removing the hook reloads");
        game.tick(frame_time(4.0 / 60.0, 1.0 / 60.0));
        game.reload_source(sampled)
            .expect("re-adding after the gap reloads");

        game.rewind_scene_to(2)
            .expect("rewind discards the unsampled frame");
        game.seek_scene_to(0).expect("frame zero is seekable");
        let status = game
            .reload_source(sampled)
            .expect("same-hook reload revalidates the current branch");
        assert!(status.contains("history recomputed"), "{status}");
        game.seek_scene_to(2)
            .expect("rebuilt future remains seekable");
        let model = game.state_debug();
        assert!(model.contains("sum: 6"), "{model}");
    }

    /// Branch replay hands each `Effect.random` its recorded answer, and a
    /// reload that inserts a call diverges loudly instead of shifting answers.
    #[test]
    fn branch_replay_reproduces_randoms_and_an_inserted_call_diverges() {
        let game_src = |rolls: &str| {
            format!(
                r#"
type Msg = | Rolled(r: float)
let init = {{ r: 0.0, sum: 0.0 }}
let update = (model, msg) =>
  match msg with
  | Rolled(r) => {{ model with r: r, sum: model.sum + r }}
let tick = (model, dt, tts) => (model, Effect.batch([{rolls}]))
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.0, -3.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
"#
            )
        };
        let one = game_src("Effect.random(Rolled)");
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), one.clone())],
            Box::new(NativePlatform),
        )
        .expect("random game loads");
        let mut recorded = Vec::new();
        for frame in 0..4 {
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
            recorded.push(game.state_debug());
        }
        game.seek_scene_to(0).expect("frame zero is seekable");
        let replayed: Vec<String> = game
            .replay_scene(3)
            .expect("same code replays")
            .into_iter()
            .map(|(model, _)| model)
            .collect();
        assert_eq!(replayed, recorded[1..]);
        let tts = game.current_scene_tts().expect("selected frame");
        assert_eq!(game.ghost_frames(3, 1.0 / 60.0, tts, None).len(), 3);

        let two = game_src("Effect.random(Rolled), Effect.random(Rolled)");
        game.reload_source(&two).expect("edit reloads");
        let error = game.replay_scene(3).expect_err("an inserted call diverges");
        assert!(error.contains("replay diverged"), "{error}");
        assert!(
            game.ghost_frames(3, 1.0 / 60.0, tts, None).is_empty(),
            "the ghost ends where answers stop lining up"
        );
    }

    /// `Space` fires a GET whose tagger names the press; `update` counts.
    const HTTP_GAME: &str = r#"
type Msg = | Got(i: float, resp: Net.HttpResponse)
let init = { sent: 0.0, got: 0.0, last: 0.0 }
let input = (model, key, isDown) =>
  match key with
  | Key.Space => if isDown then ({ model with sent: model.sent + 1.0 }, Effect.httpGet("http://fake/a", (r) => Got(model.sent, r))) else model
  | _ => model
let update = (model, msg) =>
  match msg with
  | Got(i, resp) => { model with got: model.got + 1.0, last: i }
let tick = (model, dt, tts) => model
let draw = (model, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

    fn http_game() -> FunctorLangEmbeddedGame {
        FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), HTTP_GAME.to_string())],
            Box::new(NativePlatform),
        )
        .expect("http game loads")
    }

    /// Press `Space` and play a frame: the request's token.
    fn request(game: &mut FunctorLangEmbeddedGame, frame: u32) -> i32 {
        game.key_event(crate::Key::Space as i32, true);
        game.key_event(crate::Key::Space as i32, false);
        game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        match crate::net::drain_commands().as_slice() {
            [crate::net::NetCommand::HttpRequest { token, .. }] => *token as i32,
            other => panic!("expected one request, got {other:?}"),
        }
    }

    /// A response whose `update` raises arrives between steps: it fails the
    /// next step, though that step's `tick` is healthy, and no other.
    #[test]
    fn a_failing_arrival_is_the_next_steps() {
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let source = HTTP_GAME.replace("got: model.got + 1.0", "got: model.gone");
        let mut game =
            FunctorLangEmbeddedGame::create(vec![("game.fun".to_string(), source)], Box::new(NativePlatform))
                .expect("loads");
        let failing = |game: &FunctorLangEmbeddedGame| game.step_errors().unwrap().failing();
        let token = request(&mut game, 0);
        assert!(!failing(&game));
        game.net_push_http_response(token, 200, String::new());
        assert!(failing(&game), "at once");
        for (frame, expected) in [(2, true), (3, false)] {
            game.tick(frame_time(frame as f32 / 60.0, 1.0 / 60.0));
            assert_eq!(failing(&game), expected, "step {frame}");
        }
        for (target, expected) in [(1, true), (0, false), (2, false)] {
            game.seek_scene_to(target).expect("seeks");
            assert_eq!(failing(&game), expected, "scene frame {target}");
        }
    }

    /// A response arriving while scrubbed parks; resuming delivers it if its
    /// request survives the branch, and drops a request the branch cut.
    #[test]
    fn arrivals_while_scrubbed_park_until_the_branch_and_follow_it() {
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let mut game = http_game();
        let kept = request(&mut game, 0);
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        let cut = request(&mut game, 2);
        game.seek_scene_to(1).expect("seek");
        game.net_push_http_response(kept, 200, String::new());
        game.net_push_http_response(cut, 200, String::new());
        assert!(game.state_debug().contains("got: 0"), "parked: {}", game.state_debug());

        game.tick(frame_time(3.0 / 60.0, 1.0 / 60.0));
        let model = game.state_debug();
        assert!(model.contains("got: 1") && model.contains("last: 0"), "{model}");
    }

    /// A reload keeps a request in flight: its tagger is rebound and the
    /// response lands.
    #[test]
    fn a_reload_keeps_requests_in_flight() {
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let mut game = http_game();
        let token = request(&mut game, 0);
        let edited = HTTP_GAME.replace("got: model.got + 1.0", "got: model.got + 10.0");
        game.reload_source(&edited).expect("edit reloads");
        game.net_push_http_response(token, 200, String::new());
        assert!(game.state_debug().contains("got: 10"), "{}", game.state_debug());
    }

    /// A rewind keeps a request issued before the target, and drops one
    /// issued after it.
    #[test]
    fn a_rewind_keeps_only_requests_issued_before_it() {
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let mut game = http_game();
        let kept = request(&mut game, 0);
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        let cut = request(&mut game, 2);
        game.rewind_scene_to(1).expect("rewind");
        game.net_push_http_response(cut, 200, String::new());
        assert!(game.state_debug().contains("got: 0"), "{}", game.state_debug());
        game.net_push_http_response(kept, 200, String::new());
        let model = game.state_debug();
        assert!(model.contains("got: 1") && model.contains("last: 0"), "{model}");
    }

    /// The blocking client's workers (Quest's HTTP path) perform a request
    /// and deliver its response to the waiting tagger, counted from pending
    /// to completed.
    #[test]
    fn http_workers_deliver_responses_to_the_tagger() {
        let _gauge = crate::net::INBOUND_GAUGE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let mut game = http_game();
        let token = request(&mut game, 0);
        let port = crate::net::http_client::tests::serve_once(|_, _| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let workers = crate::net::HttpWorkers::spawn(tx);
        let before = crate::net::http_stats();
        workers.submit(crate::net::NetCommand::HttpRequest {
            token: token as u64,
            method: crate::net::HttpMethod::Get,
            url: format!("http://127.0.0.1:{port}/a"),
            headers: vec![],
            body: vec![],
        });
        assert!(crate::net::http_stats().pending > before.pending);
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the worker answers");
        crate::net::note_inbound_delivered();
        assert!(matches!(&result, crate::net::NetInbound::HttpResponse { status: 200, body, .. } if body == b"ok"));
        crate::net::http_client::deliver(&mut game, result);
        assert!(crate::net::http_stats().completed > before.completed);
        assert!(game.state_debug().contains("got: 1"), "{}", game.state_debug());
    }

    /// Two producers on one thread keep their own pending requests.
    #[test]
    fn producers_do_not_share_pending_requests() {
        let _net = crate::net::OUTBOUND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::net::drain_commands();
        let mut a = http_game();
        let mut b = http_game();
        let token = request(&mut a, 0);
        b.net_push_http_response(token, 200, String::new());
        assert!(b.state_debug().contains("got: 0"), "{}", b.state_debug());
        a.net_push_http_response(token, 200, String::new());
        assert!(a.state_debug().contains("got: 1"), "{}", a.state_debug());
    }

    /// Hold `Space` to record; the clip's answer lands in the model.
    const MIC_GAME: &str = r#"
type Msg = | Heard(event: Mic.event)
let init = { talking: false, status: "idle", reply: "", seen: "" }
let input = (model, key, isDown) =>
  match key with
  | Key.Space => { model with talking: isDown }
  | _ => model
let subscriptions = (model) => Sub.microphone("URL", model.talking, Heard)
let tag = (event) =>
  match event with
  | Mic.Listening(level, seconds, left) => if seconds == 0.0 then "open" else "level"
  | Mic.Sending => "sending"
  | Mic.Sent(response) => "sent"
  | _ => "other"
let heard = (model, event) =>
  match event with
  | Mic.Sent(response) =>
    (match response with
     | Net.Response(status, body) => { model with status: "sent", reply: body }
     | Net.Failure(error) => { model with status: error })
  | _ => { model with status: tag(event) }
let logged = (m, seen) => { m with seen: seen }
let update = (model, msg) =>
  match msg with
  | Heard(event) => logged(heard(model, event), $"{model.seen} {tag(event)}")
let tick = (model, dt, tts) => model
let draw = (model, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

    /// A reset mid-recording discards the clip: `init` stops recording, and
    /// the old game's audio is not sent.
    #[test]
    fn a_reset_cancels_a_recording() {
        use crate::microphone::{self, MicCommand};
        let _mic = microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = microphone::drain_commands();
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), MIC_GAME.to_string())],
            Box::new(NativePlatform),
        )
        .expect("mic game loads");
        game.key_event(crate::Key::Space as i32, true);
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        assert_eq!(microphone::drain_commands(), vec![MicCommand::Start { key: "URL".into() }]);
        game.reset().expect("the reset loads");
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        assert_eq!(microphone::drain_commands(), vec![MicCommand::Cancel { key: "URL".into() }]);
    }

    /// A held key records (from the fake source), the release POSTs a WAV to
    /// the url, and the server's answer lands in the model; a replay of the
    /// session reproduces every model from the logged answers alone — no
    /// microphone, no request.
    #[test]
    fn a_held_microphone_posts_its_clip_and_replays_without_audio() {
        use crate::microphone::{self, FakeCapture, MicHost, MicCommand};
        let _mic = microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = microphone::drain_commands();
        let (got_tx, got_rx) = std::sync::mpsc::channel();
        // The server answers only once told to: an answer already in by the
        // release frame's `host.frame` would go to the game there, leaving
        // the wait below nothing to see.
        let (answer_tx, answer_rx) = std::sync::mpsc::channel::<()>();
        let port = crate::net::http_client::tests::serve_once(move |head, body| {
            got_tx.send((head.to_string(), body.to_vec())).unwrap();
            let _ = answer_rx.recv();
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nheard".to_vec()
        });
        let url = format!("http://127.0.0.1:{port}/clip");
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), MIC_GAME.replace("URL", &url))],
            Box::new(NativePlatform),
        )
        .expect("mic game loads");
        let mut host = MicHost::default();
        let mut recorded = Vec::new();
        let mut play = |game: &mut FunctorLangEmbeddedGame, host: &mut MicHost, frame: u32| {
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
            recorded.push(game.state_debug());
            for cmd in microphone::drain_commands() {
                host.command(cmd, || Ok(Box::new(FakeCapture::tone())));
            }
            host.frame();
            for (key, event) in host.take_events() {
                game.mic_push_event(key, event);
            }
        };
        play(&mut game, &mut host, 0);
        game.key_event(crate::Key::Space as i32, true);
        play(&mut game, &mut host, 1);
        // The open, then the fake source's second as one meter reading.
        assert!(game.state_debug().contains("seen: \" open level\""), "{}", game.state_debug());
        game.key_event(crate::Key::Space as i32, false);
        play(&mut game, &mut host, 2);

        let (head, body) = got_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the clip is POSTed");
        assert!(head.starts_with("POST /clip "), "{head}");
        assert!(head.contains("Content-Type: audio/wav"), "{head}");
        assert_eq!(&body[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(body[24..28].try_into().unwrap()), microphone::SAMPLE_RATE);
        // The fake source's one second, 16-bit mono.
        assert_eq!(body.len(), 44 + 2 * microphone::SAMPLE_RATE as usize);
        answer_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let answer = loop {
            host.frame();
            let events = host.take_events();
            if !events.is_empty() {
                break events;
            }
            assert!(std::time::Instant::now() < deadline, "the answer arrives");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        for (key, event) in answer {
            game.mic_push_event(key, event);
        }
        play(&mut game, &mut host, 3);
        let model = game.state_debug();
        assert!(model.contains("status: \"sent\"") && model.contains("reply: \"heard\""), "{model}");
        assert!(model.contains("seen: \" open level sending sent\""), "{model}");

        game.seek_scene_to(0).expect("frame zero is seekable");
        let replayed: Vec<String> = game
            .replay_scene(3)
            .expect("the session replays")
            .into_iter()
            .map(|(model, _)| model)
            .collect();
        assert_eq!(replayed, recorded[1..]);
        assert_eq!(microphone::drain_commands(), Vec::<MicCommand>::new(), "a replay records nothing");
    }

    /// A rewind discards a recording in progress; the next frame starts a
    /// new one if the restored model still records.
    #[test]
    fn a_rewind_cancels_the_recording() {
        use crate::microphone::{self, MicCommand};
        let _mic = microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = microphone::drain_commands();
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), MIC_GAME.replace("URL", "http://x/clip"))],
            Box::new(NativePlatform),
        )
        .expect("mic game loads");
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.key_event(crate::Key::Space as i32, true);
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        game.rewind_scene_to(0).expect("rewind");
        game.tick(frame_time(3.0 / 60.0, 1.0 / 60.0));
        let key = "http://x/clip".to_string();
        assert_eq!(
            microphone::drain_commands(),
            vec![MicCommand::Start { key: key.clone() }, MicCommand::Cancel { key }],
            "the restored model is not recording: no Stop, nothing sent"
        );
    }

    /// Dropping the sub while recording discards the clip.
    #[test]
    fn dropping_the_microphone_sub_cancels_the_recording() {
        use crate::microphone::{self, MicCommand};
        let _mic = microphone::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = microphone::drain_commands();
        let src = MIC_GAME.replace(
            "Sub.microphone(\"URL\", model.talking, Heard)",
            "if model.talking then Sub.microphone(\"http://x/clip\", true, Heard) else Sub.none()",
        );
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), src)],
            Box::new(NativePlatform),
        )
        .expect("mic game loads");
        game.key_event(crate::Key::Space as i32, true);
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        game.key_event(crate::Key::Space as i32, false);
        game.tick(frame_time(2.0 / 60.0, 1.0 / 60.0));
        let key = "http://x/clip".to_string();
        assert_eq!(
            microphone::drain_commands(),
            vec![MicCommand::Start { key: key.clone() }, MicCommand::Cancel { key }]
        );
    }

    /// The second tick pulses the left controller once.
    const HAPTIC_GAME: &str = r#"
let init = 0.0
let tick = (model, dt, tts) =>
  (model + 1.0, if model == 1.0 then Effect.haptic(Xr.Left, 0.5, 20ms) else Effect.none())
let draw = (model, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

    /// A live tick offers its pulse once; seek, rewind and reload restore or
    /// rebind state without re-running effects, so they offer none.
    #[test]
    fn haptics_fire_live_once_and_never_on_seek_rewind_or_reload() {
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::haptics::take();
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), HAPTIC_GAME.to_string())],
            Box::new(NativePlatform),
        )
        .expect("haptic game loads");
        for frame in 0..4 {
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        }
        let live = crate::haptics::take();
        let pulse = crate::haptics::HapticPulse {
            hand: crate::haptics::Hand::Left,
            amplitude: 0.5,
            seconds: 0.02,
        };
        assert_eq!((live.left, live.right, live.superseded), (Some(pulse), None, 0));

        game.seek_scene_to(1).expect("seek");
        game.seek_scene_to(3).expect("seek back to the newest");
        game.rewind_scene_to(2).expect("rewind");
        game.reload_source(&HAPTIC_GAME.replace("0.5", "0.6"))
            .expect("edit reloads");
        assert!(crate::haptics::take().is_empty(), "nothing re-fired");
    }

    /// Design-systems D4: with a connection open, a branch commit is refused
    /// — the scene stays scrubbed and records nothing — while scrubbing and
    /// resuming at the newest frame still work.
    #[test]
    fn an_open_connection_refuses_a_branch_commit() {
        let src = HTTP_GAME.replace(
            "let tick =",
            "let subscriptions = (model) => Sub.connect(\"ws://fake\", (e) => Got(-1.0, Net.Failure(\"ws\")))\nlet tick =",
        );
        let mut game = FunctorLangEmbeddedGame::create(
            vec![("game.fun".to_string(), src)],
            Box::new(NativePlatform),
        )
        .expect("connected game loads");
        for frame in 0..3 {
            game.tick(frame_time((frame + 1) as f32 / 60.0, 1.0 / 60.0));
        }
        game.net_push_connected("ws://fake".to_string(), 1);
        let error = game.rewind_scene_to(0).expect_err("a connected rewind is refused");
        assert!(error.contains("1 connection(s) open"), "{error}");

        game.seek_scene_to(0).expect("scrubbing still works");
        game.set_releases(vec![crate::RecordedInput::Key {
            code: crate::Key::W as i32,
            is_down: false,
        }]);
        game.tick(frame_time(1.0 / 60.0, 1.0 / 60.0));
        assert_eq!(game.current_scene_frame(), Some(0), "still scrubbed");
        assert_eq!(game.scene_frame_range(), Some((0, 2)), "nothing recorded or cut");

        game.seek_scene_to(2).expect("seek newest");
        game.tick(frame_time(4.0 / 60.0, 1.0 / 60.0));
        assert_eq!(game.scene_frame_range(), Some((0, 3)), "resumed at the newest frame");
        assert_eq!(game.recorded_inputs_at(3), vec![], "a refused resume's release is dropped");

        game.net_push_disconnected("ws://fake".to_string(), 1);
        game.rewind_scene_to(0).expect("disconnected: the rewind branches");
    }
}
