//! The Functor Lang producer (docs/functor-lang.md Track C2): game logic written in `.fun`,
//! run by the real interpreter (`functor_lang::Session`) with the Functor prelude
//! (`Scene.*` / `Camera3D.*` / `Frame.*` — see
//! `functor_runtime_common::functor_lang_prelude`). This replaces the Milestone-0
//! throwaway spike (`functor_lang_spike.rs`, deleted with this producer's arrival).
//!
//! Game contract (see the `functor-lang` skill and `examples/hello-cubes`):
//!
//! ```text
//! let init = { … }                       // the initial model (a value)
//! let sampledInput = (model, snapshot) => model' // optional per-tick held/device input
//! let tick = (model, dt, tts) => model'  // per-frame step
//! let draw = (model, tts) => Frame.create(camera, scene)
//! // optional MVU pair (C4b-2) — timer messages fold through update:
//! let update = (model, msg) => model'
//! let subscriptions = (model) => Sub.every(Time.seconds(1.0), Msg)
//! let physics = (model) => Physics.scene(Vec3.make(gx, gy, gz), [body, …])  // OPTIONAL
//! let ui = (model) => Ui.column([…]) |> Ui.panel(Ui.topLeft())   // OPTIONAL HUD
//! ```
//!
//! Frame order with physics: sampledInput → subscriptions/update → tick →
//! physics (reconcile + fixed-step the singleton world) → draw, so
//! `Physics.position`/`Physics.transformed` in
//! `draw` read the frame's stepped world. The world lives in this process's
//! registry, so like the model it survives hot reload.
//!
//! The model is a plain Functor Lang value the host holds between frames — the
//! serializable-state seam hot-reload (C3) will swap sessions around.
//! Per-frame errors print and keep the previous model/frame (a bad frame
//! must not kill the session); load errors fail loud at startup.

use std::time::Instant;

use functor_lang::project::SourceMap;
use functor_lang::{Session, Value};
use functor_runtime_common::jobs::load::Costs;
use functor_runtime_common::jobs::JobProgram;
use functor_runtime_common::data_watch::{self, DataWatch};
use functor_runtime_common::events::{self, RuntimeEvent};
use functor_runtime_common::functor_lang_prelude::{
    audio_scene_of, frame_value, html_node_value, take_ui_handlers, take_webview_handlers, view_value, EffectRunner,
    EffectTree, FunctorHost, NetEventKind, RealEffects, UiHandler,
};
use functor_runtime_common::functor_lang_producer::{
    journal_arm, journal_push, journal_swap, rebase_connect_retry_deadlines, reuse_counts,
    reused_status, validate_contract,
    ConnectRetryState, EntryNames, EntryRole, FrameCtx, JournalEntry, Provenance, Reporter,
    ShellOptions, SpanSource,
};
use functor_runtime_common::inspector::{build_trace_doc, inspector_sources, InspectorSource};
use functor_runtime_common::physics;
use functor_runtime_common::runtime_settings::{GameConfig, GameSettings};
use functor_runtime_common::source_pick::{self, Drawn, Pointer};
use functor_runtime_common::timetravel::{Arrival, Entry, SceneRecorder};
use functor_runtime_common::ui::View;
use functor_runtime_common::webview::HtmlNode;
use functor_runtime_common::{Frame, FrameTime};
use std::path::PathBuf;
use std::time::SystemTime;

use crate::game::Game;

fn replay_status(history_replay: Option<(usize, f64)>) -> String {
    history_replay.map_or_else(String::new, |(frames, elapsed_ms)| {
        format!("; history recomputed from init ({frames} frames, {elapsed_ms:.2}ms)")
    })
}

pub struct FunctorLangGame {
    path: String,
    /// How the role names its entry bindings (same-file entries): a binding
    /// prefix or an inline `module` block. Kept because an inline-module role
    /// re-resolves against every (re)loaded project.
    role: EntryRole,
    /// The role's resolved entry-point names, from the CURRENT program —
    /// every canonical lookup and contract error goes through it.
    names: EntryNames,
    /// Per-file mtimes of the WHOLE project (every sibling `.fun` — B8:
    /// file = module), so editing a non-entry module hot-reloads too; a
    /// file appearing or disappearing changes the stamp as well.
    stamp: Vec<(PathBuf, SystemTime)>,
    /// The last ENTRY source accepted over `reload_source`, kept so a
    /// sibling-file save reloads AROUND the pushed buffer instead of
    /// reverting the entry to disk. Cleared when the entry file itself
    /// changes on disk (last-write-wins, from either side — the existing
    /// push contract, now per file).
    pushed_entry: Option<String>,
    /// The last WHOLE project accepted over `reload_project`. Unlike an
    /// entry-only push, these sources are a closed in-memory file set. A
    /// subsequent `reload_source` replaces its entry while retaining its
    /// siblings; any on-disk project edit clears it (disk is the newer whole
    /// project in the desktop shell's last-write-wins model).
    pushed_project: Option<Vec<(String, String)>>,
    /// The data files the current program read (`File.bytes`/`File.exists`,
    /// through mounts): a change reloads it.
    data_watch: DataWatch,
    /// The `.fun` sources the CURRENT program was built from — file name and
    /// text, entry first, project files only. Serves `GET /project`: after a
    /// pushed edit (`reload_source`/`reload_project`) these differ from what
    /// is on disk, and they, not the directory, are what the game is running.
    sources: Vec<(String, String)>,
    /// The lowered (merged) module the current session came from — kept so
    /// a reload can rebind model-stored closures (old module × new module).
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
    pending_sampled_input: Option<functor_runtime_common::InputSnapshot>,
    has_mouse_move: bool,
    has_mouse_wheel: bool,
    has_mouse_button: bool,
    has_subscriptions: bool,
    /// The previous frame's total-time, the left edge of the `(prev, tts]`
    /// window subscriptions fire over. `None` until the first frame has run
    /// (nothing fires on frame one — mirroring the F# executor). Producer
    /// state, not model state: it survives a hot reload, and the stateless
    /// time-grid semantics of `Sub.every` do the rest.
    prev_tts: Option<f64>,
    /// The shell's latest asset-loading snapshot (pushed each frame by the
    /// run loop) and the one the game last saw — the `Sub.assets` seam.
    asset_progress: Option<functor_runtime_common::asset::AssetProgress>,
    delivered_asset_progress: Option<functor_runtime_common::asset::AssetProgress>,
    has_physics: bool,
    /// The game defines the optional `soundScape` entry point
    /// (`soundScape(model) -> AudioScene`, the continuous-audio hook). Absent =
    /// silence; unlike `subscriptions` it needs no `update`.
    has_soundscape: bool,
    /// The game defines the optional `ui` entry point (`ui(model) -> View`,
    /// the 2D HUD hook).
    has_ui: bool,
    /// The last successfully built HUD View, cached because `Game::ui` is a
    /// `&self` accessor — evaluated beside `draw` each frame. A bad `ui`
    /// keeps the last good view (the `last_frame` rule); a reload that drops
    /// the hook clears it.
    last_view: View,
    /// The interactive-widget handler table registered by the `ui(model)`
    /// evaluation that built `last_view` (docs/ui-interaction.md U2): a
    /// `UiEvent` the shell reports resolves its slot here. Kept in lockstep
    /// with `last_view` (updated only on a successful evaluation) and cleared
    /// on reload — its values may close over the old session.
    ui_handlers: Vec<UiHandler>,
    /// The game defines the optional `webview` entry point
    /// (`webview(model) -> Html.node`, the HTML/CSS overlay hook).
    has_webview: bool,
    /// The last successfully built webview tree, cached like `last_view`.
    /// `None` = no webview (hook absent, or its first evaluation hasn't
    /// succeeded yet).
    last_webview: Option<HtmlNode>,
    /// The handler table for `last_webview` — the webview's own slot space,
    /// separate from `ui_handlers` (each hook's evaluation drains the shared
    /// per-eval table into its own copy). Same lockstep/reload rules.
    webview_handlers: Vec<UiHandler>,
    /// The `config` value and the latest `settings(model)`. Desktop has no
    /// headset, so it only reports them (`GET /state`).
    options: ShellOptions,
    /// The last serialized soundscape (`soundScape model` → JSON), cached
    /// because `audio_scene_json` is a `&self` accessor — evaluated beside
    /// `draw` each frame so errors can `&mut`-dedupe. A bad frame keeps the
    /// last good scene; a reload that drops the hook resets it to silence.
    last_soundscape_json: String,
    /// Performs `Effect.*` commands — the real world in the runner; the
    /// drain logic itself is `functor_lang_prelude::drain_effects` (tested there
    /// with fake/replay runners).
    effect_runner: RealEffects,
    /// Physics queries deferred by the frame's pre-step drains, performed
    /// right after the physics step so their taggers answer against the
    /// fresh world ("commands apply at the step; queries answer after it").
    deferred_queries: Vec<EffectTree>,
    /// This frame's contact transitions, delivered post-step to the
    /// `Physics.events` taggers of the current `subscriptions(model)`.
    pending_events: Vec<functor_runtime_common::physics::PhysicsEvent>,
    /// The recorded physics drive (docs/physics.md Phase 6): the Timeline
    /// recorder + fixed-step accumulator. The World stays in the registry;
    /// this owns the rewind machinery over it (driven by the shell scrubber).
    physics_rt: physics::SteppedPhysics,
    /// The physics world's fixed frame after the latest advance — what the
    /// coupled scene recorder stores per rendered frame.
    physics_frame: u64,
    /// The coupled time-travel recorder (docs/time-travel.md T1–T3): records the
    /// settled `model` + physics fixed-frame each rendered frame and seeks/
    /// rewinds them together. Shared with the web producer (one tested impl).
    recorder: SceneRecorder,
    /// Δ, the next frame's log (input and effect ops; see `FrameCtx::next`):
    /// committed to `recorder` by `record_frame` (plain data, so it survives
    /// a hot reload).
    next: Vec<Entry>,
    /// Endpoint keys of the connections currently declared by
    /// `subscriptions` (`Sub.connect`/`Sub.listen`) — diffed each frame to
    /// open newly-declared ones and close dropped ones. The shell's
    /// connection manager owns the live sockets; this is just the reconcile
    /// key set (kept across hot reload, like the model — Connect is
    /// idempotent).
    live_conn_keys: std::collections::HashSet<String>,
    connect_retries: std::collections::HashMap<String, ConnectRetryState>,
    /// The url the shell's microphone records for (`Sub.microphone`).
    live_mic: Option<String>,
    /// The last successfully drawn frame, kept so a bad draw shows the last
    /// good picture instead of a blank.
    last_frame: Frame,
    /// What `last_frame` was drawn from, for [`Game::pick_source`]. `None`
    /// once a reload, reset, seek or rewind replaced it.
    last_draw: Option<Drawn>,
    /// Per-frame error reporting (dedupe + stderr sink + project-span
    /// rendering) — shared with the web producer (`functor_lang_producer::Reporter`).
    reporter: Reporter,
    /// The last real frame's replay journal (visual-debugger PR2): one entry
    /// per model-updating call, swapped in from the thread-local journal at the
    /// end of each `tick`. A paused frame runs no `tick`, so this is preserved
    /// — the inspector reads the last real frame. `GET /trace` replays each
    /// entry through `Session::call_recorded` while paused.
    last_frame_journal: Vec<JournalEntry>,
    /// A window of recent frames' journals `(frame, entries)` — the recency
    /// gutter's coverage source (functor_runtime_common::inspector). Survives
    /// rewind/seek (that's what makes "ran in a frame AFTER" observable when
    /// scrubbed back); cleared on hot-reload (old program's spans). A
    /// resume-from-scrub BRANCH can briefly leave both timelines' entries for
    /// a reused frame number — the merged coverage is approximate there and
    /// ages out within the window.
    journal_ring: std::collections::VecDeque<(u64, Vec<JournalEntry>)>,
    /// The static could-run set (functor_lang::coverage::runnable_offsets),
    /// recomputed on load/reload.
    runnable: Vec<usize>,
    /// The lazily built + cached `/trace` JSON for the current paused frame.
    /// Invalidated when the frame advances (`tick`), the paused frame changes
    /// (rewind/seek), or the program reloads.
    cached_trace: Option<String>,
    /// Per-file sha256 of the loaded `.fun` source, computed at load /
    /// hot-reload (not per frame) — the wire contract's `sources`, and the
    /// per-file base→(file, local offset) map for binding spans.
    source_hashes: Vec<InspectorSource>,
    // rolling per-frame eval cost, printed every STATS_EVERY frames (the C6
    // perf gate watches these). Physics is engine cost, not Functor Lang eval cost, so
    // it gets its own counter — a heavy scene must not read as an interpreter
    // regression.
    frames: u64,
    // Frames drawn this window. A frame runs 0..N fixed steps, so per-frame
    // stages (draw, GL, sim) average over this, not over `frames`.
    drawn: u64,
    tick_ns: u64,
    physics_ns: u64,
    draw_ns: u64,
    // GL cost the shell measures around its render/swap calls and folds back via
    // `record_gl_timing` — the render pass and the vsync-blocking buffer swap.
    render_ns: u64,
    swap_ns: u64,
    // Shell-measured stage timing via `record_stage_timing`: the whole sim
    // stage, and the render side's wait on it (pipelined runs).
    sim_ns: u64,
    sim_wait_ns: u64,
    /// Where load jobs run (a thread, started on the first).
    loader: functor_runtime_common::jobs::load::Loader,
    /// Until the game's first load lands: the stand-in program (the
    /// engine's loading view) runs, and this draws instead of it.
    boot: Option<Boot>,
    /// A reload on the loader; the program plays until it lands.
    reloading: Option<Reloading>,
    /// Who to tell how it ends.
    load_waiters: Vec<functor_runtime_common::protocol::LoadWaiter>,
    /// Each def's last evaluation time: a reload that must evaluate a slow
    /// one runs on the loader.
    costs: Costs,
    /// Whether a heavy reload runs on the loader while the program plays
    /// (an interactive window); else it runs here.
    background: bool,
}

const STATS_EVERY: u64 = 300;

/// Round a microsecond figure to one decimal, matching the old stats line's
/// `{:.1}` precision so the reported numbers stay tidy across both renderers.
fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// A successfully loaded, contract-validated game project.
struct Loaded {
    /// The role's binding names, resolved against THIS load (an inline-module
    /// role's canonical path comes from the linked project).
    names: EntryNames,
    sources: SourceMap,
    module: functor_lang::ir::Module,
    session: Session,
    init: Value,
    /// The game defines the optional `input` entry point.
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
    /// The project files the load read or re-checked, by version when read.
    file_reads: std::collections::BTreeMap<String, Option<String>>,
}

/// Load, check, and contract-validate a game project (B8: the entry plus
/// every sibling `.fun` file — file = module). Errors come back as fully
/// rendered strings (`path:line:col: message`) so `create` can exit loud with
/// them and hot-reload can print-and-keep-running with the same text.
///
/// `previous`: the running session, on a hot reload — values it can vouch
/// for are reused (`Session::load_reusing`).
fn load_project(
    path: &str,
    entry_src: Option<String>,
    role: &EntryRole,
    previous: Option<&Session>,
) -> Result<Loaded, String> {
    finish_load(path, link_disk(path, entry_src)?, role, previous)
}

// The CLI enters the selected project directory before starting the native runner.
// Absolute entries can also belong to that project. Without a manifest, discover the owner.
fn selected_root(entry: &std::path::Path) -> Option<&'static std::path::Path> {
    (entry.is_relative() || std::path::Path::new("functor.json").is_file())
        .then_some(std::path::Path::new("."))
}

/// Link the project on disk; a pushed buffer (network reload) stands in for
/// the entry file, and siblings still load from disk.
fn link_disk(path: &str, entry_src: Option<String>) -> Result<functor_lang::project::Project, String> {
    let entry = std::path::Path::new(path);
    let overrides = match entry_src {
        Some(src) => std::collections::HashMap::from([(entry.to_path_buf(), src)]),
        None => std::collections::HashMap::new(),
    };
    // Link the engine's executable `.fun` modules and host `.funi` interfaces.
    functor_lang::project::load_with_bundled_modules_in(
        entry, &overrides, &functor_prelude::bundled_modules(), selected_root(entry),
    )
    .map_err(|e| format!("cannot load {}", e.render()))
}

/// Load an exact in-memory project: entry first, then sibling modules. This
/// is the desktop counterpart of the embedded/Quest producer's whole-project
/// push and deliberately performs no filesystem reads.
fn load_sources(
    files: &[(String, String)],
    role: &EntryRole,
    previous: Option<&Session>,
) -> Result<Loaded, String> {
    let (path, project) = link_files(files)?;
    finish_load(&path, project, role, previous)
}

/// Link an in-memory project; its entry's path with it.
fn link_files(files: &[(String, String)]) -> Result<(String, functor_lang::project::Project), String> {
    let path = files
        .first()
        .map(|(path, _)| path.clone())
        .unwrap_or_else(|| "game.fun".to_string());
    let sources = files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), source.clone()))
        .collect();
    let project = functor_lang::project::load_sources_with_bundled_modules(
        sources,
        &functor_prelude::bundled_modules(),
    )
    .map_err(|e| format!("cannot load {}", e.render()))?;
    Ok((path, project))
}

/// The project's OWN files out of a linked source map: bundled prelude and
/// stdlib modules carry `<prelude>`/`<stdlib>` pseudo-paths (the same rule
/// `inspector_sources` uses), and a project is one flat directory, so each
/// file is reported by its name.
fn project_sources_of(sources: &SourceMap) -> Vec<(String, String)> {
    sources
        .files()
        .iter()
        .filter(|file| !file.path.to_string_lossy().starts_with('<'))
        .map(|file| {
            let name = file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.path.to_string_lossy().into_owned());
            (name, file.src.clone())
        })
        .collect()
}

/// Contract-check the already linked project. Both disk-backed and pushed
/// projects pass through this one validation path.
fn finish_load(
    path: &str,
    project: functor_lang::project::Project,
    role: &EntryRole,
    previous: Option<&Session>,
) -> Result<Loaded, String> {
    match try_finish(path, project, role, previous, &mut Costs::default(), false)? {
        Attempt::Loaded(loaded) => Ok(*loaded),
        Attempt::Heavy { .. } => unreachable!("only a deferrable load stops"),
    }
}

/// How [`try_finish`] went.
enum Attempt {
    Loaded(Box<Loaded>),
    /// `defer` stopped it before this heavy def: the loader should run it.
    Heavy { project: functor_lang::project::Project, names: EntryNames, def: String },
}

/// [`finish_load`], timing each def into `costs`; with `defer`, stopping
/// before a heavy one.
fn try_finish(
    path: &str,
    project: functor_lang::project::Project,
    role: &EntryRole,
    previous: Option<&Session>,
    costs: &mut Costs,
    defer: bool,
) -> Result<Attempt, String> {
    use functor_runtime_common::jobs::load::Inline;
    // An inline-module role resolves against the linked project, so a reload
    // that renamed or deleted the block fails here — naming the block — rather
    // than reporting its every entry binding as missing.
    let names = role.resolve(path, &project)?;
    // Type diagnostics are advisory in the dev loop: print, keep going.
    let (diagnostics, types) = project.check_with_types();
    for diag in diagnostics {
        eprintln!(
            "warning: {}",
            project.sources.render(diag.span.start, &diag.message)
        );
    }
    let types = functor_lang::reuse::def_types(&project.module, &types);
    functor_runtime_common::functor_lang_prelude::bytes::take_file_reads();
    let loaded = functor_runtime_common::jobs::load::load_inline(
        &project.module,
        &mut FunctorHost,
        previous,
        types,
        costs,
        defer,
    );
    // A failure leaves its reads for `watch_failed_reads`.
    let (session, reuse) = match loaded {
        Inline::Loaded(session, reuse) => (session, reuse),
        Inline::Heavy(def) => return Ok(Attempt::Heavy { project, names, def }),
        Inline::Failed(f) => {
            return Err(format!(
                "cannot load {}",
                project.sources.render(f.error.span.start, &f.error.message)
            ))
        }
    };
    let file_reads = functor_runtime_common::functor_lang_prelude::bytes::take_file_reads();
    let loaded = contract(path, names, project.module, project.sources, session, reuse, file_reads)?;
    Ok(Attempt::Loaded(Box::new(loaded)))
}

/// A reload running on the loader while the program plays.
struct Reloading {
    job: functor_runtime_common::jobs::load::LoadHandle,
    /// The data files whose change started it (a failure retries them).
    changed: Vec<String>,
    path: String,
    project: functor_lang::project::Project,
    names: EntryNames,
    started: Instant,
}

/// How a reload went: done here, or running on the loader (its status).
enum Reloaded {
    Now(Box<Loaded>),
    Later(String),
}

/// The producer contract (init a value, tick/draw functions of the right
/// arity, optional hooks well-shaped) is shared with the embedded producer
/// and the CLI's build gate — errors name the ROLE'S resolved bindings
/// (`serverTick`, not `tick`) via `names`.
fn contract(
    path: &str,
    names: EntryNames,
    module: functor_lang::ir::Module,
    sources: SourceMap,
    session: Session,
    reuse: functor_lang::reuse::ReuseStats,
    file_reads: std::collections::BTreeMap<String, Option<String>>,
) -> Result<Loaded, String> {
    let contract = validate_contract(path, &session, &names)?;
    Ok(Loaded {
        names,
        sources,
        module,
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
        file_reads,
    })
}

/// The game's first load, running on the loader thread while its screen
/// draws; once it fails, just the screen (with the error) until an edit.
struct Boot {
    /// `None` once the load failed.
    job: Option<functor_runtime_common::jobs::load::LoadHandle>,
    names: EntryNames,
    /// What the frame thread linked, to adopt the job's values into.
    project: Option<functor_lang::project::Project>,
    screen: functor_runtime_common::loading::LoadScreen,
    started: Instant,
}

/// Show a first load's failure (its job, if any, stops).
fn boot_failed(boot: &mut Option<Boot>, message: String) {
    if let Some(boot) = boot {
        boot.job = None;
        boot.screen.fail(message);
    }
}

/// How long [`FunctorLangGame::create_loading_for_role`] waits for the load
/// before the loading screen shows: a small game is ready by then.
const BOOT_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

/// A project file's version through the installed reader (mounts included).
fn data_version(
    reader: &Option<std::sync::Arc<dyn functor_runtime_common::storage::ProjectReader>>,
    path: &str,
) -> Result<Option<String>, String> {
    reader
        .as_ref()
        .map_or(Ok(None), |reader| reader.version(path))
}


/// Per-file mtimes of every `.fun` file in the entry's project, sorted by
/// path — the hot-reload change stamp. Any edited, added, or removed file
/// changes the stamp (a file we cannot stat contributes UNIX_EPOCH, so a
/// mid-save disappearing file still registers as a change).
/// The entry file's mtime within a stamp ([`project_files`] lists the
/// entry first).
fn entry_mtime(stamp: &[(PathBuf, SystemTime)]) -> Option<SystemTime> {
    stamp.first().map(|(_, mtime)| *mtime)
}

fn project_stamp(path: &str) -> Vec<(PathBuf, SystemTime)> {
    let entry = std::path::Path::new(path);
    let files = functor_lang::project::project_files_in(entry, selected_root(entry)).unwrap_or_default();
    files
        .into_iter()
        .map(|file| {
            let mtime = std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (file, mtime)
        })
        .collect()
}

impl FunctorLangGame {
    pub fn create(path: &str) -> FunctorLangGame {
        Self::create_for_role(path, EntryRole::Prefix(String::new()))
    }

    /// [`Self::create`] for one same-file ROLE: either a binding prefix
    /// (`"server"` → `serverInit`/`serverTick`/…, empty = the classic
    /// unprefixed contract) or an inline `module Server { … }` block, whose
    /// members ARE the role's contract (`Server.init`/`Server.tick`/…).
    pub fn create_for_role(path: &str, role: EntryRole) -> FunctorLangGame {
        Self::create_with_entry_source(path, role, None)
    }

    /// [`Self::create_for_role`], with `entry_source` standing in for the
    /// entry file — kept across sibling reloads, like a pushed entry.
    pub fn create_with_entry_source(
        path: &str,
        role: EntryRole,
        entry_source: Option<String>,
    ) -> FunctorLangGame {
        let stamp = Self::prepare(path);
        let loaded = match load_project(path, entry_source.clone(), &role, None) {
            Ok(loaded) => loaded,
            Err(message) => {
                eprintln!("error: {message}");
                std::process::exit(1);
            }
        };
        Self::from_loaded(path, role, stamp, loaded, entry_source)
    }

    /// [`Self::create_for_role`] that evaluates the top-level values on the
    /// loader thread: the loading screen draws (once the load outlasts
    /// [`BOOT_GRACE`]) until they land. A link error still exits.
    pub fn create_loading_for_role(path: &str, role: EntryRole) -> FunctorLangGame {
        Self::create_loading_with_entry_source(path, role, None)
    }

    /// [`Self::create_loading_for_role`], with `entry_source` standing in
    /// for the entry file.
    pub fn create_loading_with_entry_source(
        path: &str,
        role: EntryRole,
        entry_source: Option<String>,
    ) -> FunctorLangGame {
        let stamp = Self::prepare(path);
        let stand_in = vec![(
            functor_runtime_common::loading::ENGINE_VIEW_PATH.to_string(),
            functor_runtime_common::loading::ENGINE_VIEW.to_string(),
        )];
        let stand_in = load_sources(&stand_in, &EntryRole::Prefix(String::new()), None)
            .expect("the engine's loading view loads");
        let mut game = Self::from_loaded(path, role, stamp, stand_in, entry_source);
        game.background = true;
        if let Err(message) = game.begin_boot() {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
        let waited = Instant::now();
        while game.boot.as_ref().is_some_and(|boot| boot.job.is_some()) && waited.elapsed() < BOOT_GRACE {
            std::thread::sleep(std::time::Duration::from_millis(2));
            game.poll_boot();
        }
        game
    }

    /// Process-wide setup before a first load; the project's stamp, taken
    /// BEFORE reading: an edit that lands mid-load then compares unequal on
    /// the next frame and triggers a reload, instead of being silently
    /// absorbed into a stale session.
    fn prepare(path: &str) -> Vec<(PathBuf, SystemTime)> {
        // Route Functor Lang `Debug.log` traces into the region-aware event stream (once
        // per process; survives hot-reload's Session rebuild — the sink is
        // installed on the process, not the Session). See functor_lang_prelude.
        functor_runtime_common::functor_lang_prelude::install_debug_log_sink();
        // `Persistence.save`/`Persistence.load` slots belong to the PROJECT, not the
        // process's working directory: point the store at the game dir before
        // the first frame can issue a load.
        functor_runtime_common::storage::set_project_root(std::path::PathBuf::from(path));
        project_stamp(path)
    }

    fn from_loaded(
        path: &str,
        role: EntryRole,
        stamp: Vec<(PathBuf, SystemTime)>,
        loaded: Loaded,
        entry_source: Option<String>,
    ) -> FunctorLangGame {
        // Arm the paused-inspector journal on this (the render) thread: from now
        // on every live model-updating call is journaled (a cheap Rc-clone push).
        // The web producer never arms it — its shared frame body pays only a
        // `None` check. See `functor_lang_producer`.
        journal_arm();
        let source_hashes = inspector_sources(&loaded.sources);
        let sources = project_sources_of(&loaded.sources);
        let runnable = functor_lang::coverage::runnable_offsets(&loaded.module);
        let job_program = JobProgram::new(&loaded.module, &loaded.sources);
        let mut data_watch = DataWatch::new();
        data_watch.watch(loaded.file_reads);
        let mut game = FunctorLangGame {
            path: path.to_string(),
            role,
            names: loaded.names,
            stamp,
            pushed_entry: entry_source,
            pushed_project: None,
            data_watch,
            sources,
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
            has_physics: loaded.has_physics,
            has_soundscape: loaded.has_soundscape,
            has_ui: loaded.has_ui,
            last_view: View::Empty,
            ui_handlers: Vec::new(),
            has_webview: loaded.has_webview,
            last_webview: None,
            webview_handlers: Vec::new(),
            options: ShellOptions::new(loaded.config, loaded.settings),
            last_soundscape_json: empty_soundscape_json(),
            effect_runner: RealEffects::new(),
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
            last_frame: empty_frame(),
            last_draw: None,
            reporter: Reporter::new(SpanSource::Project(loaded.sources), report_to_stderr),
            last_frame_journal: Vec::new(),
            journal_ring: std::collections::VecDeque::new(),
            runnable,
            cached_trace: None,
            source_hashes,
            frames: 0,
            drawn: 0,
            tick_ns: 0,
            physics_ns: 0,
            draw_ns: 0,
            render_ns: 0,
            swap_ns: 0,
            sim_ns: 0,
            sim_wait_ns: 0,
            loader: Default::default(),
            boot: None,
            reloading: None,
            load_waiters: Vec::new(),
            costs: Costs::default(),
            background: false,
        };
        // Cold start (docs/physics.md): declare the initial world before the
        // first frame, so frame 1's physics reads answer instead of raising.
        // The world is a thread-local, so drop whatever an earlier producer on
        // this thread left behind first — otherwise a same-tag body from the
        // previous session would answer this session's priming reads.
        physics::remove_world(physics::DEFAULT_WORLD);
        game.recorder.set_job_program(job_program);
        game.ctx().prime_physics();
        game
    }

    /// Start the game's first load on the loader thread: linked here (a
    /// link error returns), evaluated there.
    fn begin_boot(&mut self) -> Result<(), String> {
        let project = link_disk(&self.path, self.pushed_entry.clone())?;
        let names = self.role.resolve(&self.path, &project)?;
        let source = std::sync::Arc::new(functor_runtime_common::jobs::ProgramSource::of(&project.sources));
        let reader = self.recorder.job_reader();
        let render = |span: functor_lang::Span, message: &str| project.sources.render(span.start, message);
        let view = functor_runtime_common::loading::LoadingView::of_game(&project.module, names.loading, render);
        let mut screen = functor_runtime_common::loading::LoadScreen::new(view);
        let job = self.loader.start(source, reader, None);
        if job.is_none() {
            screen.fail("the loader thread couldn't start".to_string());
        }
        self.boot = Some(Boot { job, names, project: Some(project), screen, started: Instant::now() });
        Ok(())
    }

    /// [`finish_load`] here, timing each def; `previous`: reuse from the
    /// running session.
    fn finish_now(&mut self, path: &str, project: functor_lang::project::Project, previous: bool) -> Result<Loaded, String> {
        let previous = previous.then_some(&self.session);
        match try_finish(path, project, &self.role, previous, &mut self.costs, false)? {
            Attempt::Loaded(loaded) => Ok(*loaded),
            Attempt::Heavy { .. } => unreachable!("only a deferrable load stops"),
        }
    }

    /// What a load job's `outcome` loads into `project`: its values adopted
    /// (the rest evaluated here), or the error. `previous`: reuse from the
    /// running session if the load must run here after all.
    fn adopt_outcome(
        &mut self,
        path: &str,
        project: functor_lang::project::Project,
        names: EntryNames,
        outcome: functor_runtime_common::jobs::load::Outcome,
        previous: bool,
    ) -> Result<Loaded, String> {
        use functor_runtime_common::functor_lang_prelude::bytes::take_file_reads;
        use functor_runtime_common::jobs::load::Outcome;
        match outcome {
            Outcome::Evaluated(mut evaluated) => {
                take_file_reads();
                let mut file_reads = std::mem::take(&mut evaluated.file_reads);
                match evaluated.adopt(&project.module, &mut FunctorHost, &mut self.costs) {
                    Ok((session, reuse)) => {
                        file_reads.extend(take_file_reads());
                        contract(path, names, project.module, project.sources, session, reuse, file_reads)
                    }
                    Err(f) => Err(format!(
                        "cannot load {}",
                        project.sources.render(f.error.span.start, &f.error.message)
                    )),
                }
            }
            Outcome::Failed { message, file_reads } => {
                self.data_watch.extend(file_reads);
                Err(message)
            }
            Outcome::Inline(why) => {
                eprintln!("[functor-lang] {why}, so it loads on the frame thread");
                self.finish_now(path, project, previous)
            }
        }
    }

    /// Install the first load once its job has finished; a failure keeps
    /// the screen, now showing the error, until an edit retries.
    fn poll_boot(&mut self) {
        let Some(boot) = &mut self.boot else { return };
        let Some(job) = &boot.job else { return };
        boot.screen.advance(job.progress());
        let Some(outcome) = job.take() else { return };
        boot.job = None;
        let adopting = Instant::now();
        let project = boot.project.take().expect("linked at begin");
        let names = boot.names;
        if self.reads_changed(&outcome) {
            // A file changed after the loader read it: load again there.
            if let Err(message) = self.begin_boot() {
                eprintln!("error: {message}");
                boot_failed(&mut self.boot, message);
            }
            return;
        }
        let result = self.adopt_outcome(&self.path.clone(), project, names, outcome, false);
        let boot = self.boot.as_mut().expect("checked above");
        match result {
            Ok(loaded) => {
                let total = boot.started.elapsed();
                self.boot = None;
                self.reset_in(loaded);
                eprintln!(
                    "[functor-lang] loaded {} in {:.0} ms ({:.1} ms on the frame thread)",
                    self.path,
                    total.as_secs_f64() * 1000.0,
                    adopting.elapsed().as_secs_f64() * 1000.0
                );
            }
            Err(message) => {
                eprintln!("error: {message}");
                boot.screen.fail(message);
            }
        }
    }

    /// While booting: an edit restarts the first load (running or failed);
    /// a changed file it read retries a failed one.
    fn check_boot(&mut self) {
        self.poll_boot();
        let Some(boot) = &self.boot else { return };
        let failed = boot.job.is_none();
        let stamp = project_stamp(&self.path);
        let data_changed = failed && {
            let reader = functor_runtime_common::storage::project_reader();
            !self.data_watch.poll(Instant::now(), |path| data_version(&reader, path)).is_empty()
        };
        if stamp == self.stamp && !data_changed {
            return;
        }
        self.stamp = stamp;
        if let Err(message) = self.begin_boot() {
            eprintln!("error: {message}");
            boot_failed(&mut self.boot, message);
        }
    }

    /// Whether a file a load job read has a new version since.
    fn reads_changed(&self, outcome: &functor_runtime_common::jobs::load::Outcome) -> bool {
        let functor_runtime_common::jobs::load::Outcome::Evaluated(evaluated) = outcome else {
            return false;
        };
        let reader = functor_runtime_common::storage::project_reader();
        evaluated
            .file_reads
            .iter()
            .any(|(path, version)| data_version(&reader, path).ok().as_ref() != Some(version))
    }

    /// The loading screen while booting (tests).
    #[cfg(test)]
    fn boot_screen(&self) -> Option<&functor_runtime_common::loading::LoadScreen> {
        self.boot.as_ref().map(|boot| &boot.screen)
    }

    /// Bundle this producer's per-frame state into the shared [`FrameCtx`]
    /// (docs/time-travel.md T6a) — the frame body and its helpers (`absorb`,
    /// `pump_subscriptions`, `step_physics`, `deliver_*`) live there, one copy
    /// for both shells. A cheap borrow-only view, rebuilt per call.
    fn ctx(&mut self) -> FrameCtx<'_> {
        FrameCtx {
            session: &self.session,
            names: &self.names,
            model: &mut self.model,
            model_revision: &mut self.model_revision,
            physics_rt: &mut self.physics_rt,
            physics_frame: &mut self.physics_frame,
            recorder: &mut self.recorder,
            effect_runner: &mut self.effect_runner as &mut dyn EffectRunner,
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

    /// Also watch what a failed load read: creating a file it lacked retries.
    fn watch_failed_reads(&mut self) {
        let reads = functor_runtime_common::functor_lang_prelude::bytes::take_file_reads();
        self.data_watch.extend(reads);
    }

    /// Link the program as it stands, around any pushed sources.
    fn link_current(&self) -> Result<(String, functor_lang::project::Project), String> {
        match (&self.pushed_project, &self.pushed_entry) {
            (Some(files), _) => link_files(files),
            (None, entry) => Ok((self.path.clone(), link_disk(&self.path, entry.clone())?)),
        }
    }

    /// Reload `project` keeping the model: here, or, when that would
    /// evaluate a heavy def, on the loader while the program plays.
    fn reload_linked(&mut self, path: String, project: functor_lang::project::Project) -> Result<Reloaded, String> {
        let defer = self.background && self.boot.is_none();
        let attempt = try_finish(&path, project, &self.role, Some(&self.session), &mut self.costs, defer)?;
        let (project, names, def) = match attempt {
            Attempt::Loaded(loaded) => return Ok(Reloaded::Now(loaded)),
            Attempt::Heavy { project, names, def } => (project, names, def),
        };
        let source = std::sync::Arc::new(functor_runtime_common::jobs::ProgramSource::of(&project.sources));
        let Some(job) = self.loader.start(source, self.recorder.job_reader(), Some(&self.session)) else {
            return self.finish_now(&path, project, true).map(|l| Reloaded::Now(Box::new(l)));
        };
        let status = format!(
            "reloading {path} off the frame thread (it reaches `{def}`, which may be heavy); the running \
program plays until it lands"
        );
        self.reloading = Some(Reloading { job, changed: Vec::new(), path, project, names, started: Instant::now() });
        Ok(Reloaded::Later(status))
    }

    /// Drop the reload on the loader (its job stops), telling its waiters.
    fn supersede_reload(&mut self) {
        if self.reloading.take().is_some() {
            for done in std::mem::take(&mut self.load_waiters) {
                done(Err("superseded by a newer reload".to_string()));
            }
        }
    }

    /// Swap in the reload on the loader once it has landed: between frames,
    /// like any reload.
    fn poll_reload(&mut self) {
        let Some(reloading) = &self.reloading else { return };
        let Some(outcome) = reloading.job.take() else { return };
        let reloading = self.reloading.take().expect("checked above");
        if self.reads_changed(&outcome) {
            // A file changed after the loader read it: reload again.
            let result = self.link_current().and_then(|(path, project)| self.reload_linked(path, project));
            match result {
                Ok(Reloaded::Now(loaded)) => self.finish_reload(Ok(*loaded), reloading.started),
                Ok(Reloaded::Later(_)) => {}
                Err(message) => self.finish_reload(Err(message), reloading.started),
            }
            return;
        }
        let adopting = Instant::now();
        let Reloading { path, project, names, started, changed, .. } = reloading;
        let result = self.adopt_outcome(&path, project, names, outcome, true);
        if result.is_err() {
            // A data file read mid-write: retry once it settles.
            self.data_watch.failed(&changed, Instant::now());
        }
        self.finish_reload(result, started);
        eprintln!(
            "[functor-lang] the reload took {:.1} ms on the frame thread (adopt + swap)",
            adopting.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Swap in a reload that ran on the loader, report it, and tell its
    /// waiters.
    fn finish_reload(&mut self, result: Result<Loaded, String>, started: Instant) {
        let result = result.map(|loaded| {
            let swapped = self.swap_in_reporting(loaded);
            // No push waits on it: the file watch's.
            if self.load_waiters.is_empty() {
                self.reporter.note_untracked();
            }
            format!(
                "reloaded {} off the frame thread in {:.0}ms ({swapped})",
                self.path,
                started.elapsed().as_secs_f64() * 1000.0
            )
        });
        let (ok, message) = match &result {
            Ok(message) => (true, message.clone()),
            Err(message) => (false, format!("reload failed, keeping old program: {message}")),
        };
        events::emit(RuntimeEvent::HotReload { ok, message });
        for done in std::mem::take(&mut self.load_waiters) {
            done(result.clone());
        }
    }

    /// Reload once a data file the program read has changed and settled
    /// (`data_watch`); reuse re-runs only the bindings that read it. The
    /// status line, or `None` when nothing changed.
    fn check_data_reload(&mut self, now: Instant) -> Option<Result<String, String>> {
        let reader = functor_runtime_common::storage::project_reader();
        let changed = self
            .data_watch
            .poll(now, |path| data_version(&reader, path));
        if changed.is_empty() {
            return None;
        }
        let started = Instant::now();
        let what = data_watch::describe(&changed);
        self.supersede_reload();
        let reloaded = self.link_current().and_then(|(path, project)| self.reload_linked(path, project));
        let result = match reloaded {
            Ok(Reloaded::Later(status)) => {
                if let Some(reloading) = &mut self.reloading {
                    reloading.changed = changed.clone();
                }
                Ok(format!("data changed: {what} → {status}"))
            }
            Ok(Reloaded::Now(loaded)) => {
                let (reused, values) = reuse_counts(&loaded.reuse, &loaded.sources);
                self.swap_in(*loaded);
                self.reporter.note_untracked();
                Ok(format!(
                    "data changed: {what} → reloaded in {:.0} ms (reused {reused} of {values}{})",
                    started.elapsed().as_secs_f64() * 1000.0,
                    self.reporter.errors().filled_status()
                ))
            }
            Err(message) => {
                // Maybe read mid-write: try again once it settles.
                self.data_watch.failed(&changed, now);
                self.watch_failed_reads();
                Err(format!(
                    "data changed: {what} → reload failed, keeping old program: {message}"
                ))
            }
        };
        let (ok, message) = match &result {
            Ok(message) => (true, message.clone()),
            Err(message) => (false, message.clone()),
        };
        events::emit(RuntimeEvent::HotReload { ok, message });
        Some(result)
    }

    /// [`Self::swap_in`], and its status: what was reused and rebound.
    fn swap_in_reporting(&mut self, loaded: Loaded) -> String {
        let reused = reused_status(&loaded.reuse, &loaded.sources);
        let (rebound, history_replay) = self.swap_in(loaded);
        let stored = if rebound > 0 {
            format!("; {rebound} stored closure(s) rebound")
        } else {
            String::new()
        };
        let filled = self.reporter.errors().filled_status();
        let history = replay_status(history_replay);
        format!("{reused}model preserved{filled}{stored}{history}")
    }

    /// Swap in a freshly loaded program, KEEPING THE MODEL — the shared tail
    /// of both reload paths (file watch and network push). `init` from the
    /// new program only fills the fields the model lacks: state survives the
    /// edit, and closures stored in the model rebind to the edited code (B5
    /// part 2, `functor_lang::rebind_value`). The physics world is deliberately KEPT too, like
    /// the model: it lives in this process's registry, so bodies stay where
    /// they are across the edit and the next frame's declaration re-diffs
    /// against them (removing the `physics` hook drops the world). `prev_tts`
    /// is kept as well: `Sub.every` fires on the global time grid, so timers
    /// tick right through a reload. Returns the number of stored closures
    /// rebound, for the status line.
    fn swap_in(&mut self, mut loaded: Loaded) -> (usize, Option<(usize, f64)>) {
        // Before the game's first load lands, the running program is the
        // loading view's stand-in: nothing to keep.
        if self.boot.is_some() {
            self.reset_in(loaded);
            return (0, None);
        }
        self.data_watch
            .watch(std::mem::take(&mut loaded.file_reads));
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
            eprintln!("[functor-lang] reload: {warning}");
        }
        // In-flight requests rebind like the model, so their responses land.
        let job_program = JobProgram::new(&loaded.module, &loaded.sources);
        for cancelled in self.recorder.rebind_requests(&self.module, &loaded.module, job_program) {
            eprintln!("[functor-lang] {cancelled}");
        }
        // Recompute the inspector source hashes for the edited files, and drop
        // the journal + cached trace: they refer to the OLD program's spans and
        // execution (visual-debugger PR2 — hot-reload clears both).
        self.source_hashes = inspector_sources(&loaded.sources);
        self.sources = project_sources_of(&loaded.sources);
        self.last_frame_journal.clear();
        self.journal_ring.clear(); // old program's spans
        self.runnable = functor_lang::coverage::runnable_offsets(&loaded.module);
        self.cached_trace = None;
        journal_swap(); // discard any partial current-frame journal
        self.reporter
            .set_source(SpanSource::Project(loaded.sources));
        self.names = loaded.names;
        self.module = loaded.module;
        self.session = loaded.session;
        self.last_draw = None;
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
            // (the physics-world / `ui` rule); the shell reconciles the empty
            // scene next frame, stopping every live voice.
            self.last_soundscape_json = empty_soundscape_json();
        }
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
        // A deferred query holds a tagger — a closure into the OLD session;
        // drop them rather than let them dangle.
        self.deferred_queries.clear();
        self.pending_events.clear();
        // The widget handler table holds msgs/taggers into the OLD session;
        // the next render's `ui(model)` rebuilds it against the new one. A
        // click landing in the gap resolves an unknown slot and is dropped.
        self.ui_handlers.clear();
        self.webview_handlers.clear();
        // Plain-data snapshots remain seekable under the new program. A model
        // history containing callable or opaque host values instead starts a new
        // generation anchored at this rebound live frame.
        self.recorder
            .configure_origin_replay_for_sampled_input(self.has_sampled_input);
        self.recorder
            .finish_reload(&self.model, self.physics_frame, live_model_was_safe);
        let replay_started = Instant::now();
        let history_replay =
            match functor_runtime_common::functor_lang_producer::materialize_counterfactual_history(
                &self.session,
                &self.names,
                &mut self.model,
                &mut self.recorder,
                self.has_physics,
                self.has_subscriptions,
                !self.next.is_empty(),
            ) {
                Ok(frames) => {
                    frames.map(|frames| (frames, replay_started.elapsed().as_secs_f64() * 1000.0))
                }
                Err(error) => {
                    self.reporter.report_once(format!("[functor-lang] {error}"));
                    None
                }
            };
        if history_replay.is_none() {
            self.recorder.fill_history(&loaded.init);
        }
        self.ctx().model_filled(filled, history_replay.is_some());
        self.ctx()
            .invariant_reloaded(failing, branched, delta_dropped, history_replay.is_some());
        (report.rebound, history_replay)
    }

    fn reset_in(&mut self, mut loaded: Loaded) {
        // A new game supersedes the first load, running or failed, and a
        // reload on the loader.
        self.boot = None;
        self.supersede_reload();
        self.data_watch
            .watch(std::mem::take(&mut loaded.file_reads));
        let mut ctx = self.ctx();
        ctx.close_all_connections();
        // The old game's clip is not sent.
        ctx.cancel_mic();
        physics::remove_world(physics::DEFAULT_WORLD);
        let job_program = JobProgram::new(&loaded.module, &loaded.sources);

        self.source_hashes = inspector_sources(&loaded.sources);
        self.sources = project_sources_of(&loaded.sources);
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
        self.effect_runner = RealEffects::new();
        self.deferred_queries.clear();
        self.pending_events.clear();
        self.physics_rt = physics::SteppedPhysics::new();
        self.physics_frame = 0;
        self.recorder = self.recorder.renewed();
        self.recorder.set_job_program(job_program);
        self.next.clear();
        self.last_frame = empty_frame();
        self.last_draw = None;
        self.reporter.reset();
        self.reporter.forget_invariant();
        self.frames = 0;
        self.drawn = 0;
        self.tick_ns = 0;
        self.physics_ns = 0;
        self.draw_ns = 0;
        self.render_ns = 0;
        self.swap_ns = 0;
        self.sim_ns = 0;
        self.sim_wait_ns = 0;
        // A reset is a cold start: the model is `init` again and the world was
        // removed, so re-prime it (a hot reload deliberately does NOT — there
        // the world, like the model, survives).
        self.ctx().prime_physics();
    }

    fn report_stats(&mut self) {
        if self.frames > 0 && self.frames % STATS_EVERY == 0 {
            let tick_us = self.tick_ns as f64 / STATS_EVERY as f64 / 1000.0;
            let drawn = self.drawn.max(1) as f64;
            let draw_us = self.draw_ns as f64 / drawn / 1000.0;
            let render_us = self.render_ns as f64 / drawn / 1000.0;
            let swap_us = self.swap_ns as f64 / drawn / 1000.0;
            let sim_us = self.sim_ns as f64 / drawn / 1000.0;
            let sim_wait_us = self.sim_wait_ns as f64 / drawn / 1000.0;
            // The producer's whole cost per drawn frame: every step it ran
            // plus its draw, so `budget_pct` reads against a frame's budget.
            let frame_us = (self.tick_ns + self.physics_ns + self.draw_ns) as f64 / drawn / 1000.0;
            let counters = functor_runtime_common::gpu_counters::gpu_counters();
            let live = counters.live();
            let window = counters.take_window();
            let terrain = counters.frame_terrain();
            events::emit(RuntimeEvent::FrameStats {
                tick_us: round1(tick_us),
                draw_us: round1(draw_us),
                render_us: round1(render_us),
                swap_us: round1(swap_us),
                sim_us: round1(sim_us),
                sim_wait_us: round1(sim_wait_us),
                frame_us: round1(frame_us),
                budget_pct: round1(frame_us / 16_666.0 * 100.0),
                over_n_frames: STATS_EVERY as u32,
                gpu_live_vaos: live.vaos,
                gpu_live_buffers: live.buffers,
                gpu_live_textures: live.textures,
                gpu_bytes_per_frame: round1(window.bytes_uploaded as f64 / drawn),
                gpu_bytes_uploaded: window.bytes_uploaded,
                gpu_cache_hits: window.cache_hits,
                gpu_cache_misses: window.cache_misses,
                gpu_instance_uploads_per_frame: round1(window.instance_uploads as f64 / drawn),
                gpu_instance_bytes_per_frame: round1(window.instance_upload_bytes as f64 / drawn),
                gpu_terrain_patches: terrain.patches,
                gpu_terrain_vertices: terrain.vertices,
            });
            self.drawn = 0;
            self.tick_ns = 0;
            self.physics_ns = 0;
            self.draw_ns = 0;
            self.render_ns = 0;
            self.swap_ns = 0;
            self.sim_ns = 0;
            self.sim_wait_ns = 0;
        }
    }
}

impl Game for FunctorLangGame {
    fn uses_captured_mouse_input(&self) -> bool {
        self.has_mouse_move || self.has_mouse_wheel || self.has_mouse_button
    }

    fn check_hot_reload(&mut self, _frame_time: FrameTime) {
        if self.boot.is_some() {
            return self.check_boot();
        }
        // Poll every project file's mtime (a few stats per frame is ~free)
        // and swap in a new session on change — editing a SIBLING module
        // hot-reloads exactly like editing the entry (B8). THE MODEL IS
        // KEPT: it is a plain value the host holds, so state survives the
        // edit and all functions rebind — the dev-loop payoff the language
        // was built for (docs/functor-lang.md C3). Closures STORED IN THE MODEL
        // rebind too (B5 part 2, `functor_lang::rebind`): they adopt the edited code
        // with their captured env carried over; one that can't be matched
        // keeps its old body with a loud warning. A broken edit prints and
        // keeps the old program running.
        let stamp = project_stamp(&self.path);
        if stamp == self.stamp {
            // A reload on the loader lands here, unless an edit supersedes it
            // (below).
            self.poll_reload();
            self.check_data_reload(Instant::now());
            return;
        }
        // Any disk edit is newer than a closed whole-project push, so return
        // to the filesystem project. Entry-only pushes retain their existing
        // per-file last-write-wins behavior below.
        if self.pushed_project.is_some() {
            self.pushed_project = None;
            self.pushed_entry = None;
        }
        // Disk wins for the ENTRY only when the entry file itself changed;
        // a sibling-only change reloads around a pushed entry buffer, so a
        // live-preview push isn't silently reverted by editing a sibling.
        let entry_changed = entry_mtime(&stamp) != entry_mtime(&self.stamp);
        self.stamp = stamp;
        // A reload still on the loader is older than this edit, even one
        // that doesn't link.
        self.supersede_reload();
        if entry_changed {
            self.pushed_entry = None;
        }
        let started = Instant::now();
        let reloaded = self.link_current().and_then(|(path, project)| self.reload_linked(path, project));
        match reloaded {
            Ok(Reloaded::Later(status)) => {
                events::emit(RuntimeEvent::HotReload { ok: true, message: status });
            }
            Ok(Reloaded::Now(loaded)) => {
                let swapped = self.swap_in_reporting(*loaded);
                self.reporter.note_untracked();
                events::emit(RuntimeEvent::HotReload {
                    ok: true,
                    message: format!(
                        "hot-reloaded {} in {:.2}ms ({swapped}; edited \
`init` values take effect on restart)",
                        self.path,
                        started.elapsed().as_secs_f64() * 1000.0
                    ),
                });
            }
            Err(message) => {
                self.watch_failed_reads();
                events::emit(RuntimeEvent::HotReload {
                    ok: false,
                    message: format!("reload failed, keeping old program: {message}"),
                });
            }
        }
    }

    fn load_pending(&self) -> bool {
        self.reloading.is_some()
    }

    fn when_loaded(&mut self, done: functor_runtime_common::protocol::LoadWaiter) {
        match self.reloading {
            Some(_) => self.load_waiters.push(done),
            None => done(Ok("loaded".to_string())),
        }
    }

    fn project_sources(&self) -> Option<functor_runtime_common::debug_protocol::ProjectSources> {
        // What the SESSION is running, which after a push (or before a save)
        // is not what the project directory holds.
        Some(self.sources.clone())
    }

    fn reload_source(&mut self, source: &str) -> Result<String, String> {
        // Same semantics as the file-watch path: model preserved, a broken
        // push keeps the old program (and the error goes back to the pusher,
        // who is looking at the source that caused it). The on-disk file is
        // untouched — a later save still wins via the mtime watcher
        // (last-write-wins, from either side).
        let started = Instant::now();
        // Stamp BEFORE reading sources (the same rule as `create`): a
        // sibling saved mid-load then compares unequal next frame and
        // triggers a reload (around the pushed entry), instead of its mtime
        // being absorbed while the session holds its stale content. Any save
        // already on disk here is either in this load or older than the
        // push — absorbing its mtime is correct either way.
        let stamp = project_stamp(&self.path);
        self.supersede_reload();
        let pushed_project = self.pushed_project.as_ref().map(|files| {
            let mut files = files.clone();
            files[0].1 = source.to_string();
            files
        });
        let (path, project) = match &pushed_project {
            Some(files) => link_files(files)?,
            None => (self.path.clone(), link_disk(&self.path, Some(source.to_string()))?),
        };
        let reloaded = self.reload_linked(path, project)?;
        if let Some(files) = pushed_project {
            self.pushed_project = Some(files);
            self.pushed_entry = None;
        } else {
            self.pushed_entry = Some(source.to_string());
        }
        let loaded = match reloaded {
            Reloaded::Now(loaded) => *loaded,
            Reloaded::Later(status) => {
                self.stamp = stamp;
                return Ok(status);
            }
        };
        let swapped = self.swap_in_reporting(loaded);
        self.stamp = stamp;
        let status = format!(
            "reloaded {} from pushed source in {:.2}ms ({swapped})",
            self.path,
            started.elapsed().as_secs_f64() * 1000.0
        );
        events::emit(RuntimeEvent::HotReload {
            ok: true,
            message: status.clone(),
        });
        Ok(status)
    }

    fn set_entry_role(&mut self, role: EntryRole) -> Option<EntryRole> {
        Some(std::mem::replace(&mut self.role, role))
    }

    fn entry_role(&self) -> Option<EntryRole> {
        Some(self.role.clone())
    }

    fn reload_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        if files.is_empty() {
            return Err("a pushed project needs at least the entry file".to_string());
        }
        let started = Instant::now();
        let stamp = project_stamp(&self.path);
        self.supersede_reload();
        let (path, project) = link_files(files)?;
        let reloaded = self.reload_linked(path, project)?;
        self.pushed_project = Some(files.to_vec());
        self.pushed_entry = None;
        let loaded = match reloaded {
            Reloaded::Now(loaded) => *loaded,
            Reloaded::Later(status) => {
                self.stamp = stamp;
                return Ok(status);
            }
        };
        let swapped = self.swap_in_reporting(loaded);
        self.stamp = stamp;
        let status = format!(
            "reloaded {} ({} file(s)) from pushed project in {:.2}ms \
({swapped})",
            self.path,
            files.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        events::emit(RuntimeEvent::HotReload {
            ok: true,
            message: status.clone(),
        });
        Ok(status)
    }

    fn load_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        if files.is_empty() {
            return Err("a pushed project needs at least the entry file".to_string());
        }
        let started = Instant::now();
        let (path, project) = link_files(files)?;
        let loaded = self.finish_now(&path, project, false)?;
        self.pushed_project = Some(files.to_vec());
        self.pushed_entry = None;
        self.reset_in(loaded);
        // A load: no `reload.last` describes it.
        self.reporter.note_untracked();
        self.stamp = project_stamp(&self.path);
        let status = format!(
            "loaded {} ({} file(s)) from pushed project in {:.2}ms (model initialized)",
            files[0].0,
            files.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        events::emit(RuntimeEvent::HotReload {
            ok: true,
            message: status.clone(),
        });
        Ok(status)
    }

    fn reset(&mut self) -> Result<String, String> {
        if self.boot.is_some() || self.reloading.is_some() {
            return Err("a load is in flight; reset once it lands".to_string());
        }
        let started = Instant::now();
        // The sources the session runs, not the disk: a broken save there
        // leaves the running program resettable.
        let (path, project) = link_files(&self.sources)?;
        let loaded = self.finish_now(&path, project, true)?;
        self.reset_in(loaded);
        self.reporter.note_untracked();
        let status = format!(
            "reset {} in {:.2}ms (model initialized)",
            self.path,
            started.elapsed().as_secs_f64() * 1000.0
        );
        events::emit(RuntimeEvent::HotReload {
            ok: true,
            message: status.clone(),
        });
        Ok(status)
    }

    /// Coupled scene rewind — the shared [`FrameCtx::rewind_scene_to`]
    /// (docs/time-travel.md T1). Restores model + world to `target` and branches
    /// the future; exact-or-refused.
    fn rewind_scene_to(&mut self, target: u64) -> Result<String, String> {
        let result = self.ctx().rewind_scene_to(target);
        if result.is_ok() {
            // The paused frame moved to `target`, for which we hold no journal
            // (only the last real frame's) — drop the stale trace so the
            // inspector reports the rewound frame with no invocations (PR2).
            self.last_frame_journal.clear();
            self.cached_trace = None;
            self.last_draw = None;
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

    fn recorded_inputs_at(&self, rendered_frame: u64) -> Vec<functor_runtime_common::RecordedInput> {
        self.recorder.inputs_at(rendered_frame)
    }

    fn recorded_frame_time_at(&self, rendered_frame: u64) -> Option<FrameTime> {
        self.recorder.frame_time_at(rendered_frame)
    }

    /// The recording generation, which bumps whenever existing recorded frames
    /// may have been REPLACED (a destructive rewind, a reload that resets the
    /// rings). Without this the trait's default `0` made the preview cache's
    /// generation term dead on native: an in-place branch commit — same
    /// selected frame, same tts, same program revision, rewritten history —
    /// would keep serving the pre-branch backward trail, showing a past that
    /// no longer exists.
    fn scene_timeline_generation(&self) -> u64 {
        self.recorder.generation()
    }

    fn scene_branches(&self) -> Vec<u64> {
        self.recorder.branches().to_vec()
    }

    fn scene_program_revision(&self) -> u64 {
        self.recorder.program_revision()
    }

    fn held_input(&self) -> functor_runtime_common::InputSnapshot {
        self.recorder.held_input(&self.next)
    }

    fn set_releases(&mut self, releases: Vec<functor_runtime_common::RecordedInput>) {
        self.recorder.set_releases(releases);
    }

    fn current_scene_tts(&self) -> Option<f64> {
        self.recorder.current_scene_frame_tts()
    }

    /// Forward-ghosting (docs/time-travel.md T6d): step the scene forward over a
    /// window of `divisions` divisions, each `dt` wide, from `start_tts` (a dry
    /// run over throwaway state — the live producer is untouched), then `draw`
    /// each stepped model at its division-boundary time and return the frames for
    /// the shell to composite. To keep velocity-integrated motion (the platformer's jump)
    /// faithful, each division is advanced in FINE `sub_dt = 1/60` sub-steps
    /// (`steps_per_division ≈ dt / sub_dt`) and sampled only at the boundary, so
    /// the strobe still has `divisions` frames but each is accurate integration.
    /// Division `div` draws at `tts = start_tts + (div+1)*steps_per_division*sub_dt`,
    /// matching the time `forward_step_scene` stepped the model to (the same f32
    /// arithmetic). Each frame retains its authored camera; the shell applies
    /// the timeline's pin/follow view policy at composition time. A draw that
    /// errors or doesn't return a Frame is skipped, so the result may be shorter
    /// than `divisions`.
    ///
    /// `script_inputs` selects the input source (docs/time-travel.md F2). When
    /// `Some`, the ghost forward-steps from `self.model` (the live anchor — K is
    /// NOT resolved from the recorder) replaying the caller-supplied SCRIPT slice,
    /// so the strobe is the *scripted* trajectory under the current code. When
    /// `None`, the T6d behavior: resolve K and replay the recorder's own log.
    fn ghost_frames(
        &self,
        divisions: usize,
        dt: f32,
        start_tts: f64,
        script_inputs: Option<&[Vec<functor_runtime_common::RecordedInput>]>,
    ) -> Vec<(Frame, FrameTime)> {
        // The body is shared (`functor_lang_producer::ghost_frames`) so both shells ghost
        // through one impl; this just hands it the producer's state.
        functor_runtime_common::functor_lang_producer::ghost_frames(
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

    /// Backward-trailing (docs/time-travel.md T6e) — the recorded mirror of
    /// `ghost_frames`, delegated to the same shared producer body so both
    /// shells reconstruct the past through one impl.
    fn history_frames(&self, divisions: usize, dt: f32) -> Vec<(Frame, FrameTime)> {
        functor_runtime_common::functor_lang_producer::history_frames(
            &self.session,
            &self.names,
            &self.recorder,
            &self.physics_rt,
            self.has_physics,
            divisions,
            dt,
        )
    }

    fn failure_details(
        &self,
        frame: u64,
    ) -> functor_runtime_common::failure_caption::FailureDetails {
        functor_runtime_common::functor_lang_producer::failure_details(
            &self.recorder,
            &self.reporter,
            frame,
        )
    }

    fn recorded_frames(&self, picks: &[u64]) -> Vec<(u64, Frame, FrameTime)> {
        functor_runtime_common::functor_lang_producer::recorded_frames(
            &self.session,
            &self.names,
            &self.recorder,
            &self.physics_rt,
            self.has_physics,
            picks,
        )
    }

    /// Non-destructive scrub — the shared [`FrameCtx::seek_scene_to`]
    /// (docs/time-travel.md T3): restore model + world for display without
    /// truncating, so the draggable bar can seek back and forth.
    fn seek_scene_to(&mut self, target: u64) -> Result<String, String> {
        let result = self.ctx().seek_scene_to(target);
        if result.is_ok() {
            // The scrubbed frame changed: drop the stale journal + cached trace
            // (we hold a journal only for the last real frame, not the scrubbed
            // target) — PR2, like `rewind_scene_to`.
            self.last_frame_journal.clear();
            self.cached_trace = None;
            self.last_draw = None;
        }
        result
    }

    fn tick(&mut self, frame_time: FrameTime) {
        self.poll_boot();
        if self.boot.is_some() {
            return;
        }
        // The frame body lives in the shared `FrameCtx` (docs/time-travel.md
        // T6a); native splits it at the physics boundary to keep the separate
        // `tick_ns` / `physics_ns` perf counters the C6 gate watches.
        let started = Instant::now();
        let sampled_input = self.pending_sampled_input.take();
        let runs = self
            .ctx()
            .before_physics(frame_time, sampled_input.as_ref());
        self.tick_ns += started.elapsed().as_nanos() as u64;
        if !runs {
            // Resuming was refused (an open connection): still scrubbed.
            return;
        }
        let physics_started = Instant::now();
        self.ctx().physics_phase(frame_time);
        self.physics_ns += physics_started.elapsed().as_nanos() as u64;
        self.ctx().record_frame(frame_time);
        // A real frame ran: swap its journal into `last_frame_journal` (leaving
        // a fresh armed journal) and drop the cached trace (the frame advanced).
        // A paused frame never reaches here, so its last real frame is kept.
        if let Some(journal) = journal_swap() {
            // The ring shares the frame's entries (Rc-cloned args — cheap);
            // coverage replays them lazily at pause time.
            let frame = self.recorder.current_scene_frame().unwrap_or(0);
            self.journal_ring.push_back((frame, journal.clone()));
            while self.journal_ring.len() > functor_runtime_common::inspector::COVERAGE_RING_FRAMES
            {
                self.journal_ring.pop_front();
            }
            self.last_frame_journal = journal;
        }
        self.cached_trace = None;
        self.frames += 1;
        self.report_stats();
    }

    fn samples_input(&self) -> bool {
        self.has_sampled_input
    }

    fn sampled_input(&mut self, snapshot: &functor_runtime_common::InputSnapshot) {
        self.pending_sampled_input = Some(snapshot.clone());
    }

    fn key_event(&mut self, code: i32, is_down: bool) {
        // The optional `input` entry point: (model, key, isDown) => model.
        // Keys cross as the built-in `Key` module's variants (`Key.W`,
        // `Key.Up`, `Key.Num0`), so games match constructors, not strings.
        if !self.has_input {
            return;
        }
        let Some(key_value) = functor_runtime_common::key_input_value(code) else {
            return; // unrecognized code / Key::Unknown — never delivered.
        };
        let args = vec![self.model.clone(), key_value, Value::Bool(is_down)];
        journal_push(self.names.input, &args, Provenance::Input);
        match self.session.call(self.names.input, args, &mut FunctorHost) {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.input, &err),
        }
        // Buffer the raw event for the frame-indexed input log (T6b): flushed
        // into the recorder by `record_frame`, replayed by the forward-step.
        self.next
            .push(Entry::Input(functor_runtime_common::RecordedInput::Key {
                code,
                is_down,
            }));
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
        journal_push(self.names.mouse_move, &args, Provenance::MouseMove);
        match self
            .session
            .call(self.names.mouse_move, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_move, &err),
        }
        self.next.push(Entry::Input(
            functor_runtime_common::RecordedInput::MouseMove { x, y },
        ));
    }

    fn mouse_wheel(&mut self, delta: i32) {
        if !self.has_mouse_wheel {
            return;
        }
        let args = vec![self.model.clone(), Value::Number(delta as f64)];
        journal_push(self.names.mouse_wheel, &args, Provenance::MouseWheel);
        match self
            .session
            .call(self.names.mouse_wheel, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_wheel, &err),
        }
        self.next.push(Entry::Input(
            functor_runtime_common::RecordedInput::MouseWheel { delta },
        ));
    }

    fn mouse_button(&mut self, button: i32, is_down: bool) {
        // The optional `mouseButton` entry point: (model, button, isDown) =>
        // model. Buttons cross as the built-in `Mouse` module's variants
        // (`Mouse.Left`), mirroring keys.
        if !self.has_mouse_button {
            return;
        }
        let Some(button_value) = functor_runtime_common::mouse_button_input_value(button) else {
            return; // unrecognized code / MouseButton::Unknown — never delivered.
        };
        let args = vec![self.model.clone(), button_value, Value::Bool(is_down)];
        journal_push(self.names.mouse_button, &args, Provenance::MouseButton);
        match self
            .session
            .call(self.names.mouse_button, args, &mut FunctorHost)
        {
            Ok(returned) => self.ctx().absorb(returned),
            Err(err) => self.reporter.input_error(self.names.mouse_button, &err),
        }
        self.next.push(Entry::Input(
            functor_runtime_common::RecordedInput::MouseButton { button, is_down },
        ));
    }

    fn ui_event(&mut self, event: functor_runtime_common::ui::UiEvent) {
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
        self.next.push(Entry::Input(
            functor_runtime_common::RecordedInput::UiEvent(event),
        ));
    }

    fn webview_event(&mut self, event: functor_runtime_common::ui::UiEvent) {
        // The `ui_event` shape, against the webview's own handler table.
        if !self.has_webview {
            return;
        }
        let handlers = std::mem::take(&mut self.webview_handlers);
        self.ctx().deliver_ui_event(&handlers, &event);
        self.webview_handlers = handlers;
        // Buffer for the frame-indexed input log like `ui_event` — its own
        // variant, so replay resolves against the webview handler table.
        self.next.push(Entry::Input(
            functor_runtime_common::RecordedInput::WebviewEvent(event),
        ));
    }

    fn render_at(&mut self, frame_time: FrameTime, alpha: f32) -> Frame {
        self.settle_invariant();
        self.poll_boot();
        if let Some(boot) = &mut self.boot {
            return boot.screen.frame(frame_time.tts as f64);
        }
        let started = Instant::now();
        // While scrubbing, draw at the scrubbed frame's recorded `tts` so
        // `tts`-driven visuals (orbiting lights, `sin(tts)` motion) rewind with
        // the model; live play uses the real clock (docs/time-travel.md).
        let tts = self
            .recorder
            .scrub_render_tts()
            .unwrap_or(frame_time.tts as f64);
        // Scrubbing pauses the clock, so a scrubbed frame gets alpha 0.
        let args = functor_runtime_common::functor_lang_producer::draw_args(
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
                    self.last_draw = Some(Drawn {
                        model: self.model.clone(),
                        tts,
                        alpha,
                        frame: self.recorder.shown_frame(),
                    });
                }
                None => {
                    self.reporter.draw_not_a_frame(self.names.draw, value.kind_name());
                }
            },
            Err(err) => self.reporter.draw_error(self.names.draw, &err),
        }
        // One frame of the `Scene.memo` clock: evicts sites `draw` stopped using.
        functor_runtime_common::functor_lang_prelude::sweep_scene_memos();
        // Draw-eval handlers are display-only: drop them so they neither
        // accumulate across frames nor pollute the ui/webview tables below.
        if functor_runtime_common::functor_lang_prelude::drop_draw_eval_ui_handlers() {
            self.reporter.report_once(
                functor_runtime_common::functor_lang_prelude::DRAW_EVAL_HANDLERS_WARNING
                    .to_string(),
            );
        }
        // The optional HUD, evaluated beside `draw` (same settled model) and
        // cached — `Game::ui` is a `&self` accessor, and errors need `&mut`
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
        // The optional soundscape, evaluated beside `draw` (same settled model)
        // and cached — `audio_scene_json` is a `&self` accessor, and errors
        // need `&mut` dedupe. A bad frame keeps the last good scene (the
        // last_frame rule).
        if self.has_soundscape {
            match self.session.call(
                self.names.sound_scape,
                vec![self.model.clone()],
                &mut FunctorHost,
            ) {
                Ok(value) => match audio_scene_of(&value) {
                    Some(scene) => {
                        self.last_soundscape_json =
                            functor_runtime_common::audio::scene_to_json(scene)
                    }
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
        self.draw_ns += started.elapsed().as_nanos() as u64;
        self.drawn += 1;
        // On failure this is the last good frame — a bad draw must not blank
        // the screen.
        self.last_frame.clone()
    }

    fn record_gl_timing(&mut self, render_ns: u64, swap_ns: u64) {
        // The shell measured this frame's GL render + swap (it owns the GL
        // calls); fold them into the same rolling window `report_stats` averages
        // — same one-frame lag as `draw_ns`, which is likewise accumulated after
        // `tick` runs `report_stats`.
        self.render_ns += render_ns;
        self.swap_ns += swap_ns;
    }

    fn record_stage_timing(&mut self, sim_ns: u64, wait_ns: u64) {
        self.sim_ns += sim_ns;
        self.sim_wait_ns += wait_ns;
    }

    fn open_ui_slots(&self) -> Vec<bool> {
        functor_runtime_common::functor_lang_prelude::open_slots(&self.session, self.names.update, &self.ui_handlers)
    }

    fn open_webview_slots(&self) -> Vec<bool> {
        functor_runtime_common::functor_lang_prelude::open_slots(&self.session, self.names.update, &self.webview_handlers)
    }

    fn ui(&self) -> View {
        match &self.boot {
            Some(boot) => boot.screen.ui(),
            None => self.last_view.clone(),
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
        functor_runtime_common::functor_lang_prelude::value_to_json(&self.model)
    }

    fn state_fields(&self, names: &[String]) -> serde_json::Value {
        functor_runtime_common::functor_lang_prelude::state_fields(&self.model, names)
    }

    fn pointing_at(&mut self) -> Option<String> {
        let frame = self.recorder.shown_frame();
        functor_runtime_common::functor_lang_producer::pointing_at(
            &self.session,
            &self.names,
            &self.model,
            frame,
            &mut self.reporter,
        )
    }

    fn model_revision(&self) -> u64 {
        self.model_revision
    }

    fn step_errors(&self) -> Option<&functor_runtime_common::step_errors::ErrorLog> {
        Some(self.reporter.errors())
    }

    fn invariant_violation(&self) -> Option<functor_runtime_common::debug_protocol::InvariantViolation> {
        self.reporter.invariant().cloned()
    }

    fn invariant_failures(&self) -> u64 {
        self.reporter.invariant_failures()
    }

    fn settle_invariant(&mut self) {
        self.reporter.settle_invariant_shown(&self.recorder);
    }

    fn pick_source(
        &mut self,
        pointer: Pointer,
    ) -> Result<functor_runtime_common::debug_protocol::Pick, String> {
        source_pick::pick_drawn(
            self.last_draw.as_ref(),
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
    ) -> Result<functor_runtime_common::function_profile::FunctionProfile, String> {
        let sources = self.reporter.source().project().ok_or("no program is loaded")?;
        Ok(functor_runtime_common::function_profile::report(&self.module, sources, frames, times))
    }

    /// The paused-inspector trace (visual-debugger PR2). When NOT paused, a
    /// cheap early-out: `paused: false` with empty invocations — and NO
    /// `frame`/`tts`, which change every frame: the LSP's idle poll dedups on
    /// the doc bytes, so the unpaused doc must stay byte-identical while the
    /// sources are unchanged (otherwise every poll would churn a hint/lens
    /// refresh in the editor). When paused, lazily replay the last real
    /// frame's journal into the wire-contract `invocations` and CACHE the
    /// result until the frame advances (`tick`), the scrubbed frame changes,
    /// or the program reloads. `paused` is the shell's clock state
    /// (`GameClock::is_paused`).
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
        let draw_args = functor_runtime_common::functor_lang_producer::draw_args(
            &self.session,
            self.names.draw,
            self.model.clone(),
            tts,
            0.0,
        );
        let ring: Vec<(u64, Vec<JournalEntry>)> = self.journal_ring.iter().cloned().collect();
        let json = functor_runtime_common::inspector::build_trace_doc_with_coverage(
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

    /// Debug input delivered while PAUSED (`POST /input` with the clock
    /// pinned) journaled its entry-point calls, but no `tick` runs to swap
    /// them — fold them into the last real frame's journal now, so the
    /// injection shows up in `GET /trace` as a first-class invocation (with
    /// its bindings) instead of lingering and leaking into the RESUME frame's
    /// journal as a phantom. The cached trace is dropped so the next `/trace`
    /// rebuilds with the injected calls included.
    fn absorb_paused_input(&mut self) {
        if let Some(mut entries) = journal_swap() {
            if !entries.is_empty() {
                self.last_frame_journal.append(&mut entries);
                self.cached_trace = None;
            }
        }
    }

    fn net_drain_commands(&self) -> String {
        // HttpRequest commands (Effect.httpGet/httpPost), performed by the
        // shell's net_dispatch; the response returns via net_push_http_*.
        functor_runtime_common::net::drain_commands_json()
    }
    fn push_asset_progress(&mut self, progress: functor_runtime_common::asset::AssetProgress) {
        // Stored, not delivered here: the producer compares it against what
        // the game last saw during the frame's subscription phase.
        self.asset_progress = Some(progress);
    }
    fn net_push_http_response(&mut self, token: i32, status: i32, body: String) {
        self.ctx()
            .push_arrival(Arrival::http_response(token, status, body));
    }
    fn net_push_http_error(&mut self, token: i32, message: String) {
        self.ctx().push_arrival(Arrival::http_error(token, message));
    }
    fn audio_drain_commands(&self) -> String {
        // One-shot commands (Effect.play/playAt/playThen), performed by the
        // shell's audio device; a playThen finish returns via audio_push_finished.
        functor_runtime_common::audio::drain_commands_json()
    }
    fn audio_scene_json(&self) -> String {
        // The continuous soundscape (`soundScape model`), reconciled by the
        // shell against its live voices. Evaluated + cached in `render` (the
        // `ui` pattern) so this stays a cheap `&self` read.
        self.last_soundscape_json.clone()
    }
    fn net_drain_conn_commands(&self) -> String {
        functor_runtime_common::net::drain_conn_commands_json()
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
    fn mic_push_event(&mut self, key: String, event: functor_runtime_common::microphone::MicEvent) {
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

/// The desktop `Reporter` sink: per-frame problems go to stderr.
fn report_to_stderr(message: &str) {
    eprintln!("{message}");
}

/// The silent soundscape's wire form — the default before/without a
/// `soundScape` hook (matches `AudioScene::default()` serialized).
fn empty_soundscape_json() -> String {
    "{\"sources\":[]}".to_string()
}

pub(crate) fn empty_frame() -> Frame {
    use cgmath::{Matrix4, SquareMatrix};
    Frame::new(
        functor_runtime_common::Camera::default(),
        functor_runtime_common::Scene3D {
            obj: functor_runtime_common::SceneObject::Group(vec![]),
            xform: Matrix4::identity(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // The net conn-command queue is process-global, so the two net tests
    // below must not run concurrently — serialize them.
    static NET_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn captured_mouse_capability_matches_declared_hooks() {
        for (suffix, hook, expected) in [
            ("none", "", false),
            ("move", "let mouseMove = (model, x, y) => model\n", true),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "functor-lang-captured-mouse-{suffix}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("game.fun"),
                format!(
                    "let init = {{}}\n\
                     {hook}\
                     let tick = (model, dt, tts) => model\n\
                     let draw = (model, tts) => \
                       Frame.create(\
                         Camera3D.lookAt(\
                           Vec3.make(0.0, 0.0, -3.0), \
                           Vec3.make(0.0, 0.0, 0.0)), \
                         Scene.cube())\n"
                ),
            )
            .unwrap();

            let game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());
            assert_eq!(game.uses_captured_mouse_input(), expected, "{suffix}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The whole networking path, headless — no socket, no GL. Drives a
    /// live `FunctorLangGame` for the wsdemo port: declaring `Sub.connect`
    /// reconciles into a `Connect` command; a `Connected` event routes
    /// through the tagger → `update`, storing the id and replying with
    /// `Effect.send`; a `Message` event lands in the model.
    #[test]
    fn websocket_connect_send_receive() {
        let _guard = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use functor_runtime_common::net::{drain_conn_commands, ConnCommand};
        const ENDPOINT: &str = "ws://127.0.0.1:9001/echo";
        let dir = std::env::temp_dir().join(format!("functor-lang-net-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("game.fun"),
            "type Conn = | NoConn | Conn(id: Float)\n\
             type Model = { conn: Conn, last: String }\n\
             type Msg = | Ws(ev: Net.NetEvent)\n\
             let init = { conn: NoConn, last: \"\" }\n\
             let update = (m: Model, msg: Msg) =>\n\
               match msg with\n\
               | Ws(ev) =>\n\
                 (match ev with\n\
                  | Net.Connected(id) => ({ m with conn: Conn(id) }, Effect.send(id, \"hello\"))\n\
                  | Net.Message(id, text) => { m with last: text }\n\
                  | Net.Disconnected(id) => { m with conn: NoConn }\n\
                  | Net.Error(id, e) => { m with last: e })\n\
             let subscriptions = (m: Model) => Sub.connect(\"ws://127.0.0.1:9001/echo\", Ws)\n\
             let tick = (m: Model, dt: Float, tts: Float) => m\n\
             let draw = (m: Model, tts: Float) =>\n\
               Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .unwrap();
        let _ = drain_conn_commands(); // clear the shared queue

        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());

        // 1. Declaring the connection queues a Connect on the first frame.
        game.tick(FrameTime {
            tts: 0.0,
            dts: 0.016,
        });
        let cmds = drain_conn_commands();
        // Exactly one Connect (declared once) — the dedupe guard. [Codex M]
        let connects = cmds
            .iter()
            .filter(|c| matches!(c, ConnCommand::Connect { key, .. } if key == ENDPOINT))
            .count();
        assert_eq!(connects, 1, "expected exactly one Connect, got {cmds:?}");

        // 2. A Connected event → the game stores the id and replies with send.
        game.net_push_connected(ENDPOINT.to_string(), 5);
        let cmds = drain_conn_commands();
        assert!(
            cmds.iter().any(
                |c| matches!(c, ConnCommand::Send { conn, payload } if *conn == 5 && payload == b"hello")
            ),
            "expected Send(5, hello), got {cmds:?}"
        );

        // 3. A Message event lands in the model.
        game.net_push_conn_message(ENDPOINT.to_string(), 5, "echo".to_string());
        assert!(
            game.state_debug().contains("echo"),
            "model should hold the message: {}",
            game.state_debug()
        );
    }

    /// The server (Sub.listen) path with a CLOSURE tagger: listening queues
    /// a Listen command, a client Connected event greets THAT client by id,
    /// and a Message is echoed back to its sender.
    #[test]
    fn websocket_server_listen_greet_echo() {
        let _guard = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use functor_runtime_common::net::{drain_conn_commands, ConnCommand};
        const BIND: &str = "127.0.0.1:9001";
        let dir =
            std::env::temp_dir().join(format!("functor-lang-net-server-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("game.fun"),
            "type Model = { clients: Float, last: String }\n\
             type Msg = | Joined(id: Float) | Got(id: Float, text: String) | Left(id: Float)\n\
             let toMsg = (ev: Net.NetEvent): Msg =>\n\
               match ev with\n\
               | Net.Connected(id) => Joined(id)\n\
               | Net.Message(id, text) => Got(id, text)\n\
               | Net.Disconnected(id) => Left(id)\n\
               | Net.Error(id, e) => Left(id)\n\
             let init = { clients: 0.0, last: \"\" }\n\
             let update = (m: Model, msg: Msg) =>\n\
               match msg with\n\
               | Joined(id) => ({ m with clients: m.clients + 1.0 }, Effect.send(id, \"welcome\"))\n\
               | Got(id, text) => ({ m with last: text }, Effect.send(id, text))\n\
               | Left(id) => { m with clients: m.clients - 1.0 }\n\
             let subscriptions = (m: Model) => Sub.listen(\"127.0.0.1:9001\", toMsg)\n\
             let tick = (m: Model, dt: Float, tts: Float) => m\n\
             let draw = (m: Model, tts: Float) =>\n\
               Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .unwrap();
        let _ = drain_conn_commands();
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());

        game.tick(FrameTime {
            tts: 0.0,
            dts: 0.016,
        });
        let cmds = drain_conn_commands();
        assert!(
            cmds.iter()
                .any(|c| matches!(c, ConnCommand::Listen { key, .. } if key == BIND)),
            "expected a Listen for {BIND}, got {cmds:?}"
        );

        // Two clients connect; each is greeted by its OWN id.
        game.net_push_connected(BIND.to_string(), 11);
        game.net_push_connected(BIND.to_string(), 22);
        let cmds = drain_conn_commands();
        assert!(cmds.iter().any(
            |c| matches!(c, ConnCommand::Send { conn: 11, payload } if payload == b"welcome")
        ));
        assert!(cmds.iter().any(
            |c| matches!(c, ConnCommand::Send { conn: 22, payload } if payload == b"welcome")
        ));
        assert!(
            game.state_debug().contains("clients: 2"),
            "{}",
            game.state_debug()
        );

        // A message from client 22 is echoed back to 22.
        game.net_push_conn_message(BIND.to_string(), 22, "ping".to_string());
        let cmds = drain_conn_commands();
        assert!(cmds
            .iter()
            .any(|c| matches!(c, ConnCommand::Send { conn: 22, payload } if payload == b"ping")));
    }

    /// `model_revision` is the version label a NETWORKED session needs, and
    /// `frame` is not: an inbound message folds through `update` with no tick
    /// at all — which is exactly what a paused authority does, since pausing
    /// pins the clock and not the transport. So a delivery with no step must
    /// still move the revision, and a delivery the game ignores must not.
    #[test]
    fn model_revision_counts_network_folds_that_no_tick_ran() {
        let _guard = NET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use functor_runtime_common::net::drain_conn_commands;
        const BIND: &str = "127.0.0.1:9002";
        let dir = std::env::temp_dir().join(format!("functor-lang-net-rev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("game.fun"),
            "type Model = { clients: Float }\n\
             type Msg = | Joined(id: Float) | Other\n\
             let toMsg = (ev: Net.NetEvent): Msg =>\n\
               match ev with\n\
               | Net.Connected(id) => Joined(id)\n\
               | Net.Message(id, text) => Other\n\
               | Net.Disconnected(id) => Other\n\
               | Net.Error(id, e) => Other\n\
             let init = { clients: 0.0 }\n\
             let update = (m: Model, msg: Msg) =>\n\
               match msg with\n\
               | Joined(id) => { m with clients: m.clients + 1.0 }\n\
               | Other => m\n\
             let subscriptions = (m: Model) => Sub.listen(\"127.0.0.1:9002\", toMsg)\n\
             let tick = (m: Model, dt: Float, tts: Float) => m\n\
             let draw = (m: Model, tts: Float) =>\n\
               Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .unwrap();
        let _ = drain_conn_commands();
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());
        game.tick(FrameTime {
            tts: 0.0,
            dts: 0.016,
        });
        let _ = drain_conn_commands();

        // No tick from here on: every later revision is network-driven.
        let quiet = game.model_revision();
        game.net_push_connected(BIND.to_string(), 11);
        let after_join = game.model_revision();
        assert!(
            after_join > quiet,
            "a fold with no tick must move the revision ({quiet} -> {after_join})"
        );
        assert!(
            game.state_debug().contains("clients: 1"),
            "{}",
            game.state_debug()
        );

        // Monotone, and it counts the FOLD rather than the change: a second
        // client is a second revision.
        game.net_push_connected(BIND.to_string(), 22);
        assert!(game.model_revision() > after_join);
    }

    /// Write `src` as `game.fun` in its own temp directory (a directory is
    /// a whole project since B8 — a shared temp dir would drag stray `.fun`
    /// files in as sibling modules) and return `load_project`'s error.
    fn load_err(name: &str, src: &str) -> String {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let path = dir.join("game.fun");
        std::fs::write(&path, src).expect("write temp game");
        let err = load_project(
            path.to_str().expect("utf-8 temp path"),
            None,
            &EntryRole::Prefix(String::new()),
            None,
        )
        .err()
        .expect("load should fail");
        let _ = std::fs::remove_dir_all(&dir);
        err
    }

    const BASE: &str = "let init = { n: 0.0 }\n\
         let tick = (m, dt, tts) => m\n\
         let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";

    /// Subscriptions produce messages; without an `update` they have nowhere
    /// to go — a load error, not a per-frame one.
    #[test]
    fn subscriptions_require_update() {
        let err = load_err(
            "subs-no-update",
            &format!("{BASE}let subscriptions = (m) => Sub.none()\n"),
        );
        assert!(
            err.contains("no `let update = (model, msg) => …` to receive them"),
            "unexpected error: {err}"
        );
    }

    /// Effects are commands, not data: an Effect inside `init` would make
    /// the pair sniff ambiguous — rejected at load. [Codex H — B6 review]
    #[test]
    fn init_containing_an_effect_is_rejected() {
        let err = load_err(
            "init-effect",
            "let init = (0.0, Effect.none())
             let tick = (m, dt, tts) => m
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
",
        );
        assert!(
            err.contains("`init` contains an Effect value"),
            "unexpected error: {err}"
        );
    }

    /// A `{ "file": …, "module": "Server" }` role runs the BLOCK's members as
    /// its contract, and keeps hot-reloading: the block is re-resolved against
    /// each reloaded project (model preserved), while an edit that removes it
    /// fails loudly and keeps the old program.
    #[test]
    fn a_module_role_loads_and_hot_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-module-role",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let role_src = |probe: f64| {
            format!(
                "{BASE}module Server {{\n\
                 let init = {{ n: 7.0 }}\n\
                 let tick = (m, dt, tts) => m\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n\
                 let probe = {probe}.0\n\
                 }}\n"
            )
        };
        std::fs::write(&entry, role_src(1.0)).expect("write entry");
        let mut game = FunctorLangGame::create_for_role(
            entry.to_str().expect("utf-8 path"),
            EntryRole::Module("Server".to_string()),
        );
        // The role's contract is the block's, not the file's top level.
        assert_eq!(game.names.tick, "Server.tick");
        assert_eq!(game.model.to_string(), "{ n: 7 }");

        // Edit: the model survives and the block re-resolves.
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        std::fs::write(&entry, role_src(2.0)).expect("edit entry");
        game.check_hot_reload(FrameTime { tts: 0.0, dts: 0.0 });
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "the edit must have landed"
        );
        assert_eq!(game.names.tick, "Server.tick");
        assert_eq!(game.model.to_string(), "{ n: 7 }", "model preserved");

        // Delete the block: the reload fails naming it, keeping the program.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&entry, BASE).expect("edit entry");
        game.check_hot_reload(FrameTime { tts: 0.0, dts: 0.0 });
        assert_eq!(
            game.session
                .global("Server.probe")
                .expect("probe")
                .to_string(),
            "2",
            "a role whose module vanished keeps the old program"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save that adds a field to the entry's `init` and its reader fills
    /// the running model, a frame recorded before it, and says so.
    #[test]
    fn a_saved_edit_fills_the_fields_the_kept_model_lacks() {
        let dir = std::env::temp_dir().join(format!("functor-lang-game-test-{}-fill", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let server = dir.join("server.fun");
        let source = |init: &str, step: &str| {
            BASE.replace("{ n: 0.0 }", init).replace("=> m\n", &format!("=> {{ m with n: m.n + {step} }}\n"))
        };
        std::fs::write(dir.join("client.fun"), BASE).unwrap();
        std::fs::write(&server, source("{ n: 0.0 }", "1.0")).unwrap();
        let mut game = FunctorLangGame::create(server.to_str().expect("utf-8 path"));
        let time = FrameTime { tts: 0.0, dts: 0.016 };
        game.tick(time.clone());
        game.tick(time.clone());
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        std::fs::write(&server, source("{ n: 0.0, by: 10.0 }", "m.by")).unwrap();
        game.check_hot_reload(time.clone());
        assert_eq!(game.model.to_string(), "{ n: 2, by: 10 }");
        assert_eq!(game.reporter.errors().filled_status(), "; filled `by` from the new `init`");
        assert_eq!(game.reporter.errors().pushed_filled(), None, "a save is no push");
        game.tick(time.clone());
        assert_eq!(game.model.to_string(), "{ n: 12, by: 10 }");
        game.seek_scene_to(0).expect("seeks");
        assert_eq!(game.model.to_string(), "{ n: 1, by: 10 }");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A hot reload that ADDS the `physics` hook is a cold start for physics —
    /// there is no surviving world to keep — so it must prime like one. Without
    /// this the developer's very next frame faces an empty world, which for a
    /// hook that reads its own bodies is the permanent wedge the priming exists
    /// to remove. [xreview High]
    #[test]
    fn a_reload_that_adds_the_physics_hook_primes_the_world() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-adds-physics",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        std::fs::write(&entry, BASE).expect("write entry");
        physics::remove_world(physics::DEFAULT_WORLD);
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));
        assert!(!game.has_physics);

        // The edit introduces a hook that READS the body it declares — the
        // shape that used to wedge forever.
        let with_physics = format!(
            "{BASE}let ballTag = Physics.tag(\"ball\")\n\
             let physics = (m) =>\n\
             \x20 let ball = Physics.position(ballTag) in\n\
             \x20 Physics.scene(Vec3.make(0.0, -10.0, 0.0),\n\
             \x20   [Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
             \x20      |> Physics.at(Vec3.make(0.0, ball.y + 4.0, 0.0))])\n"
        );
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        std::fs::write(&entry, with_physics).expect("edit entry");
        game.check_hot_reload(FrameTime { tts: 0.0, dts: 0.0 });
        assert!(game.has_physics, "the reload must have landed");
        assert!(
            physics::with_world(physics::DEFAULT_WORLD, |w| w
                .body_transform("ball")
                .is_some())
            .unwrap_or(false),
            "adding the hook must prime the world before the next frame"
        );
        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An on-disk edit of a constant reloads keeping a sibling's unchanged
    /// value (the same list, not rebuilt) and says so in the status line.
    #[test]
    fn hot_reload_reuses_unchanged_values() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-reuse",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let write_entry = |speed: f64| {
            let src = format!("{BASE}let speed = {speed:?}\nlet table = Level.table\n");
            std::fs::write(&entry, src).expect("write entry");
        };
        write_entry(1.0);
        std::fs::write(dir.join("level.fun"), "let table = List.range(1000.0)\n").expect("level");
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));
        let table = |game: &FunctorLangGame| match game.session.global("Level.table") {
            Some(Value::List(items)) => items,
            _ => panic!("Level.table is a list"),
        };
        let before = table(&game);
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        write_entry(2.0);
        let status = game.reload_source(&std::fs::read_to_string(&entry).unwrap()).unwrap();
        assert!(status.contains("(reused 3 of 4 bindings; model preserved"), "{status}");
        assert!(std::rc::Rc::ptr_eq(&before, &table(&game)));
        assert_eq!(game.session.global("speed").unwrap().to_string(), "2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first load runs on the loader while the loading screen draws;
    /// a failure stays on screen until an edit fixes it, which loads.
    #[test]
    fn the_first_load_draws_its_screen_and_an_edit_retries_a_failure() {
        let dir = std::env::temp_dir().join(format!("functor-lang-game-test-{}-boot", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let slow = |tail: &str| {
            format!(
                "let total = 100000.0\n\
                 let slow = List.fold((acc, i) => Job.report(i / total, acc + i), 0.0, List.range(total)){tail}\n\
                 let init = {{ sum: slow }}\n\
                 let tick = (m, dt, tts) => m\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
            )
        };
        std::fs::write(&entry, slow(" + Text.length(1.0)")).expect("write entry");
        let mut game = FunctorLangGame::create_loading_for_role(entry.to_str().expect("utf-8"), EntryRole::Prefix(String::new()));
        let frame = |game: &mut FunctorLangGame, n: u32| {
            let time = FrameTime { tts: n as f32 / 60.0, dts: 1.0 / 60.0 };
            game.check_hot_reload(time.clone());
            game.tick(time.clone());
            game.render_at(time, 0.0)
        };
        let failed = (0..).find_map(|n| {
            assert!(n < 100_000, "the load never failed");
            frame(&mut game, n);
            game.boot_screen().and_then(|screen| screen.failed()).map(str::to_string)
        });
        let failed = failed.expect("found above");
        assert!(failed.contains("game.fun:"), "located: {failed}");
        assert!(matches!(game.ui(), View::Panel { child, .. } if matches!(&*child, View::Text { text, .. } if text.contains("Load failed"))));
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        std::fs::write(&entry, slow("")).expect("fix entry");
        for n in 0.. {
            assert!(n < 100_000, "the fixed load never landed");
            frame(&mut game, n);
            if game.boot_screen().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(game.state_debug().contains("4999950000"), "{}", game.state_debug());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reads `dir`, independent of the process-wide project root.
    struct DirReader(PathBuf);

    impl functor_runtime_common::storage::ProjectReader for DirReader {
        fn read(&self, path: &str) -> Result<std::sync::Arc<[u8]>, functor_runtime_common::storage::ProjectReadError> {
            functor_runtime_common::storage::read_confined(&self.0, path)
        }
        fn exists(&self, path: &str) -> bool {
            functor_runtime_common::storage::is_file_confined(&self.0, path)
        }
        fn version(&self, path: &str) -> Result<Option<String>, String> {
            Ok(functor_runtime_common::storage::version_confined(&self.0, path))
        }
    }

    /// Held by a test that installs a process-wide project reader.
    static READER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A reload that must evaluate a file reader runs on the loader while
    /// the program plays; it lands with the model kept, and a function in
    /// that model still reads its values once the program stops naming it.
    #[test]
    fn a_data_reload_runs_off_the_frame_while_the_program_plays() {
        let dir = std::env::temp_dir().join(format!("functor-lang-game-test-{}-bg-reload", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        std::fs::write(dir.join("data.bin"), [1u8, 2, 3]).expect("data");
        let _reader = READER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        functor_runtime_common::storage::set_project_reader(Some(std::sync::Arc::new(DirReader(dir.clone()))));
        std::fs::write(dir.join("ai.fun"), "let speed = 41.0\nlet chase = (x) => x + speed\nlet flee = (x) => 0.0 - x\n")
            .expect("write ai");
        let source = "let size = Bytes.length(File.bytes(Path.of(\"data.bin\")))\n\
             let init = { act: Ai.chase, went: 0.0, size: 0.0, frames: 0.0 }\n\
             let tick = (m, dt, tts) => { m with went: m.act(size), size: size, frames: m.frames + 1.0 }\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        std::fs::write(&entry, source).expect("write entry");
        // Loaded here, so the loader has never seen what this program reached.
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8"));
        game.background = true;
        let mut frame = 0;
        let mut step = |game: &mut FunctorLangGame| {
            frame += 1;
            let time = FrameTime { tts: frame as f32 / 60.0, dts: 1.0 / 60.0 };
            game.check_hot_reload(time.clone());
            game.tick(time);
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        step(&mut game);
        assert!(game.state_debug().contains("size: 3"), "{}", game.state_debug());
        std::fs::write(&entry, source.replace("Ai.chase", "Ai.flee")).expect("edit entry");
        std::fs::write(dir.join("data.bin"), [1u8; 5]).expect("edit data");
        let mut ticked_while_reloading = false;
        for _ in 0..20_000 {
            step(&mut game);
            if game.load_pending() {
                ticked_while_reloading = true;
            }
            if game.state_debug().contains("size: 5") {
                break;
            }
        }
        assert!(ticked_while_reloading, "the reload ran on the loader");
        let model = game.state_debug();
        assert!(model.contains("size: 5"), "{model}");
        assert!(model.contains("went: 46"), "the model's function runs: {model}");
        assert!(!model.contains("frames: 1,") && !model.contains("frames: 0"), "the model was kept: {model}");
        functor_runtime_common::storage::set_project_reader(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pushed project during the first load replaces it: the boot stops
    /// and never lands over the pushed game.
    #[test]
    fn a_pushed_project_during_boot_replaces_it() {
        let dir = std::env::temp_dir().join(format!("functor-lang-game-test-{}-boot-push", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let slow = "let slow = List.fold((acc, i) => acc + i, 0.0, List.range(3000000.0))\n";
        std::fs::write(&entry, format!("{slow}{BASE}")).expect("write entry");
        let mut game = FunctorLangGame::create_loading_for_role(entry.to_str().expect("utf-8"), EntryRole::Prefix(String::new()));
        assert!(game.boot_screen().is_some(), "still booting");
        let pushed = BASE.replace("n: 0.0", "n: 7.0");
        game.load_project(&[("other.fun".to_string(), pushed)]).expect("loads");
        assert!(game.boot_screen().is_none());
        for n in 0..30 {
            let time = FrameTime { tts: n as f32 / 60.0, dts: 1.0 / 60.0 };
            game.check_hot_reload(time.clone());
            game.tick(time);
        }
        assert!(game.state_debug().contains("n: 7"), "{}", game.state_debug());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A changed data file the program read reloads it once settled, re-running
    /// only the binding that read it; an unread file doesn't; a rename-save
    /// does; a delete fails the reload and the recreate (with the retry) loads.
    #[test]
    fn data_file_changes_reload_only_their_readers() {
        use functor_runtime_common::storage;
        let _reader = READER_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-data-reload",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(dir.join("a.bin"), b"aa").unwrap();
        std::fs::write(dir.join("b.bin"), b"bbb").unwrap();
        std::fs::write(dir.join("unread.bin"), b"u").unwrap();
        let entry = dir.join("game.fun");
        std::fs::write(
            &entry,
            format!(
                "let b = Bytes.length(File.bytes(Path.of(\"b.bin\")))\n\
                 {}let a = Bytes.length(File.bytes(Path.of(\"a.bin\")))\n\
                 let c = if File.exists(Path.of(\"flag\")) then \
                 Bytes.length(File.bytes(Path.of(\"c.bin\"))) else 0.0\n",
                BASE.replace("{ n: 0.0 }", "if b > 3.0 then { n: 0.0, big: b } else { n: 0.0 }")
            ),
        )
        .unwrap();
        storage::set_project_reader(Some(std::sync::Arc::new(DirReader(dir.clone()))));
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));
        assert_eq!(game.data_watch.len(), 3, "a.bin, b.bin and flag");
        let global =
            |game: &FunctorLangGame, name: &str| game.session.global(name).unwrap().to_string();
        let t = Instant::now();
        let at = |ms: u64| t + std::time::Duration::from_millis(ms);
        assert!(game.check_data_reload(at(0)).is_none());
        assert!(game.check_data_reload(at(200)).is_none(), "unchanged");

        std::fs::write(dir.join("unread.bin"), b"uu").unwrap();
        assert!(game.check_data_reload(at(300)).is_none());
        assert!(
            game.check_data_reload(at(400)).is_none(),
            "unread: no reload"
        );

        std::fs::write(dir.join("a.bin"), b"aaaa").unwrap();
        assert!(game.check_data_reload(at(500)).is_none(), "settling");
        let status = game.check_data_reload(at(700)).unwrap().unwrap();
        assert!(
            status.starts_with("data changed: a.bin → reloaded in "),
            "{status}"
        );
        assert!(
            status.ends_with("(reused 3 of 4)"),
            "only `a` re-ran: {status}"
        );
        assert_eq!(global(&game, "a"), "4");

        // An editor's save: write a temp file, rename it over.
        std::fs::write(dir.join("b.tmp"), b"bbbbb").unwrap();
        std::fs::rename(dir.join("b.tmp"), dir.join("b.bin")).unwrap();
        game.check_data_reload(at(800));
        let status = game.check_data_reload(at(1000)).unwrap().unwrap();
        assert!(status.contains("data changed: b.bin"), "{status}");
        assert!(status.ends_with("; filled `big` from the new `init`)"), "{status}");
        assert_eq!(game.model.to_string(), "{ n: 0, big: 5 }");
        assert_eq!(global(&game, "b"), "5");

        // Deleted: the reload fails and keeps the program; recreated, it loads.
        std::fs::remove_file(dir.join("a.bin")).unwrap();
        game.check_data_reload(at(1100));
        let failed = game.check_data_reload(at(1300)).unwrap().unwrap_err();
        assert!(failed.contains("keeping old program"), "{failed}");
        assert_eq!(global(&game, "a"), "4");
        std::fs::write(dir.join("a.bin"), b"a").unwrap();
        game.check_data_reload(at(1400));
        let status = game.check_data_reload(at(1600)).unwrap().unwrap();
        assert!(status.contains("data changed: a.bin"), "{status}");
        assert_eq!(global(&game, "a"), "1");

        // A new dependency the failed load lacked loads once created.
        std::fs::write(dir.join("flag"), b"").unwrap();
        game.check_data_reload(at(1700));
        let failed = game.check_data_reload(at(1900)).unwrap().unwrap_err();
        assert!(failed.contains("c.bin"), "{failed}");
        game.check_data_reload(at(2000));
        assert!(
            game.check_data_reload(at(2200)).unwrap().is_err(),
            "the retry"
        );
        std::fs::write(dir.join("c.bin"), b"cc").unwrap();
        game.check_data_reload(at(2300));
        let status = game.check_data_reload(at(2500)).unwrap().unwrap();
        assert!(status.contains("data changed: c.bin"), "{status}");
        assert_eq!(global(&game, "c"), "2");

        storage::set_project_reader(None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pushed entry buffer survives a SIBLING-file reload: editing
    /// `tuning.fun` must reload around the pushed `game.fun`, and only an
    /// on-disk edit of the entry itself reverts to disk (last-write-wins,
    /// per file). [Codex Medium — B8 review]
    #[test]
    fn pushed_entry_survives_sibling_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-push",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let disk_game = format!("{BASE}let probe = 1.0\n");
        std::fs::write(&entry, &disk_game).expect("write entry");
        std::fs::write(dir.join("tuning.fun"), "let k = 1.0\n").expect("write sibling");
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));

        // Push an entry variant distinguishable from the disk one.
        let pushed = format!("{BASE}let probe = 2.0\nlet k = Tuning.k\n");
        game.reload_source(&pushed).expect("push should load");
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "2"
        );

        // Edit the SIBLING: the reload must keep the pushed entry.
        std::thread::sleep(std::time::Duration::from_millis(20)); // distinct mtime
        std::fs::write(dir.join("tuning.fun"), "let k = 5.0\n").expect("edit sibling");
        game.check_hot_reload(FrameTime { tts: 0.0, dts: 0.0 });
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "2",
            "a sibling edit must not revert the pushed entry"
        );
        assert_eq!(
            game.session.global("Tuning.k").expect("k").to_string(),
            "5",
            "the sibling edit itself must have landed"
        );

        // Edit the ENTRY on disk: disk wins, the push is dropped.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&entry, format!("{BASE}let probe = 3.0\n")).expect("edit entry");
        game.check_hot_reload(FrameTime { tts: 0.0, dts: 0.0 });
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "3",
            "an on-disk entry edit wins over the stale push"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The shared debug protocol's whole-project route must be real on
    /// desktop too: pushed siblings are linked from memory, an entry-only
    /// follow-up retains them, and a broken push keeps the accepted program.
    #[test]
    fn pushed_project_reloads_all_sources_in_memory() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-project-push",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        std::fs::write(&entry, format!("{BASE}let probe = 1.0\n")).expect("write entry");
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));

        let pushed_entry = format!("{BASE}let probe = Tuning.k\n");
        let files = vec![
            ("game.fun".to_string(), pushed_entry.clone()),
            ("tuning.fun".to_string(), "let k = 7.0\n".to_string()),
        ];
        let status = game
            .reload_project(&files)
            .expect("project push should load");
        assert!(status.contains("2 file(s)"), "unexpected status: {status}");
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "7"
        );

        // Entry-only pushes after a project push keep the pushed siblings,
        // matching the embedded producer rather than consulting disk.
        game.reload_source(&format!("{BASE}let probe = Tuning.k + 2.0\n"))
            .expect("entry push should retain project siblings");
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "9"
        );

        // `GET /project` reports what the SESSION is running: the pushed
        // entry (not the file still on disk) plus the pushed sibling, which
        // has no on-disk existence at all.
        let reported = game.project_sources().expect("an .fun game has sources");
        assert_eq!(
            reported
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>(),
            vec!["game.fun", "tuning.fun"],
            "the entry comes first, then siblings"
        );
        assert!(reported[0].1.contains("Tuning.k + 2.0"), "{reported:?}");
        assert_eq!(reported[1].1, "let k = 7.0\n");

        let broken = vec![("game.fun".to_string(), "let init =".to_string())];
        assert!(game.reload_project(&broken).is_err());
        assert_eq!(
            game.session.global("probe").expect("probe").to_string(),
            "9",
            "a rejected project push must keep the previous program"
        );

        let new_game = BASE.replace("{ n: 0.0 }", "{ speed: 3.0 }");
        let status = game
            .load_project(&[("other.fun".to_string(), new_game)])
            .expect("new project load should initialize its model");
        assert!(status.contains("model initialized"), "{status}");
        let model = game.state_debug();
        assert!(model.contains("speed"), "{model}");
        assert!(!model.contains("n:"), "{model}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pick replays the drawn model, not the live one, and is refused from a
    /// reload, reset, seek or rewind until the next draw.
    #[test]
    fn a_pick_reads_the_last_draw() {
        use functor_runtime_common::TrackingPose;
        // The cube is ahead of the controller only at n = 2.
        const GAME: &str = "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),\n\
             Scene.cube() |> Scene.translate(Vec3.make((m.n - 2.0) * 50.0, 0.0, 0.0)))\n";
        let dir = std::env::temp_dir().join(format!("functor-lang-game-test-{}-pick", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        std::fs::write(&entry, GAME).expect("write game");
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));
        let time = FrameTime { tts: 0.0, dts: 0.016 };
        let pointer = Pointer::Controller {
            aim: TrackingPose::IDENTITY,
            head: TrackingPose::IDENTITY,
            feed_composited: false,
        };
        let line = |game: &mut FunctorLangGame| {
            let source = game.pick_source(pointer)?.source.unwrap();
            Ok::<_, String>(source["hit"]["source"]["line"].as_u64())
        };
        let refused = |game: &mut FunctorLangGame| {
            assert!(line(game).unwrap_err().contains("nothing drawn"));
            game.render(FrameTime { tts: 0.0, dts: 0.016 });
            line(game).unwrap();
        };
        refused(&mut game);

        game.tick(time.clone());
        game.tick(time.clone());
        game.render(time.clone());
        game.tick(time.clone());
        let live = game.state_json();
        assert_eq!(line(&mut game), Ok(Some(4)));
        assert_eq!(game.state_json(), live);

        let first = game.recorder.scene_frame_range().expect("recorded frames").0;
        game.seek_scene_to(first).expect("seeks");
        refused(&mut game);
        game.rewind_scene_to(first).expect("rewinds");
        refused(&mut game);
        game.reload_source(&GAME.replace("cube", "sphere")).expect("reloads");
        refused(&mut game);
        game.reset().expect("resets");
        refused(&mut game);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reset starts the running program over: `init`, an empty new
    /// history generation. A broken save on disk doesn't stop it.
    #[test]
    fn a_reset_starts_the_program_over_from_init() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-reset",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let entry = dir.join("game.fun");
        let source = BASE.replace("=> m\n", "=> { m with n: m.n + 1.0 }\n");
        std::fs::write(&entry, &source).expect("write game");
        let mut game = FunctorLangGame::create(entry.to_str().expect("utf-8 path"));
        for _ in 0..3 {
            game.tick(FrameTime { tts: 0.0, dts: 0.016 });
        }
        assert_eq!(game.state_json(), serde_json::json!({ "n": 3.0 }));
        let generation = game.scene_timeline_generation();

        let status = game.reset().expect("the reset loads");
        assert!(status.contains("model initialized"), "{status}");
        assert_eq!(game.state_json(), serde_json::json!({ "n": 0.0 }));
        assert_eq!(game.recorder.scene_frame_range(), None);
        assert_ne!(game.scene_timeline_generation(), generation);

        game.tick(FrameTime { tts: 0.0, dts: 0.016 });
        std::fs::write(&entry, "let init =").expect("break the game");
        game.reset().expect("the running program resets");
        assert_eq!(game.state_json(), serde_json::json!({ "n": 0.0 }));
        assert_eq!(game.project_sources().unwrap()[0].1, source, "the running code");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The optional `ui` HUD hook is arity-validated at load like every
    /// other entry point: `ui(model)`, one parameter.
    #[test]
    fn ui_arity_is_validated() {
        let err = load_err(
            "ui-arity",
            &format!("{BASE}let ui = (m, tts) => Ui.text(\"hud\")\n"),
        );
        assert!(
            err.contains("`ui` must take 1 parameter(s), takes 2"),
            "unexpected error: {err}"
        );
        let err = load_err("ui-not-fn", &format!("{BASE}let ui = 3.0\n"));
        assert!(
            err.contains("`ui` must be a function, got a number"),
            "unexpected error: {err}"
        );
    }

    /// The MVU pair is arity-validated at load like every other entry point.
    #[test]
    fn update_arity_is_validated() {
        let err = load_err(
            "update-arity",
            &format!("{BASE}let update = (m) => m\nlet subscriptions = (m) => Sub.none()\n"),
        );
        assert!(
            err.contains("`update` must take 2 parameter(s), takes 1"),
            "unexpected error: {err}"
        );
    }

    /// Recording wiring (docs/time-travel.md T1): each rendered frame's settled
    /// model lands in `model_history`, keyed by the rendered-frame clock, with
    /// the live model left untouched. Drives the real MVU loop headlessly.
    #[test]
    fn model_history_records_each_rendered_frame() {
        fn n_of(v: &Value) -> f64 {
            match v {
                Value::Record(fields) => {
                    match &fields.iter().find(|(k, _)| k == "n").expect("n field").1 {
                        Value::Number(x) => *x,
                        other => panic!("n is not a number: {other}"),
                    }
                }
                other => panic!("model is not a record: {other}"),
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-history",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Nothing recorded until the first frame runs.
        assert_eq!(game.recorder.scene_frame_range(), None);

        for _ in 0..5 {
            game.tick(FrameTime {
                tts: 0.0,
                dts: 0.016,
            });
        }

        // Five rendered frames, indexed 0..4; recording left the live model
        // untouched (n incremented once per tick).
        assert_eq!(game.recorder.scene_frame_range(), Some((0, 4)));
        assert_eq!(n_of(&game.model), 5.0);
        // Each frame holds that frame's settled model — seeking is exact.
        game.seek_scene_to(0).expect("seek 0");
        assert_eq!(n_of(&game.model), 1.0);
        game.seek_scene_to(4).expect("seek 4");
        assert_eq!(n_of(&game.model), 5.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Plain-data model history carries no module IR, so a reload while
    /// scrubbed keeps the selected cursor and full future. Resume—not reload—
    /// commits the branch and recording continues consecutively.
    #[test]
    fn hot_reload_preserves_a_plain_data_scrub_and_future_until_resume() {
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-history-reload",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        let src = "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        std::fs::write(dir.join("game.fun"), src).expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        for _ in 0..3 {
            game.tick(FrameTime {
                tts: 0.0,
                dts: 0.016,
            });
        }
        assert_eq!(game.recorder.scene_frame_range(), Some((0, 2)));
        game.seek_scene_to(0).expect("scrub before reload");

        // Push a fresh source: the model is rebound and the plain-data history
        // remains available under the new program without moving the cursor.
        game.reload_source(src).expect("reload should succeed");
        assert_eq!(
            game.recorder.scene_frame_range(),
            Some((0, 2)),
            "plain-data history should survive the reload"
        );
        assert_eq!(game.current_scene_frame(), Some(0));

        // Resume commits the branch from frame 0, then records frame 1.
        game.tick(FrameTime {
            tts: 0.0,
            dts: 0.016,
        });
        assert_eq!(game.recorder.scene_frame_range(), Some((0, 1)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The coupled seek (docs/time-travel.md T1): `rewind_scene_to` restores the
    /// MVU model AND the physics world together to an earlier rendered frame.
    /// Driven headlessly at `dt = FIXED_DT` (one physics step per rendered
    /// frame, so the rendered and fixed clocks stay aligned).
    #[test]
    fn rewind_scene_restores_model_and_physics_together() {
        fn n_of(v: &Value) -> f64 {
            match v {
                Value::Record(fields) => match &fields.iter().find(|(k, _)| k == "n").unwrap().1 {
                    Value::Number(x) => *x,
                    _ => panic!("n not a number"),
                },
                _ => panic!("not a record"),
            }
        }
        fn ball_y() -> f32 {
            physics::with_world(physics::DEFAULT_WORLD, |w| {
                w.body_transform("ball").map(|(pos, _)| pos[1])
            })
            .flatten()
            .expect("ball transform")
        }

        // Isolate the physics world from any prior test on this thread.
        physics::remove_world(physics::DEFAULT_WORLD);

        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-coupled",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.fixed(\"ground\", Physics.box(20.0, 0.4, 20.0)) |> Physics.at(Vec3.make(0.0, -0.2, 0.0)),\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 8.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        let dt = FrameTime {
            tts: 0.0,
            dts: physics::FIXED_DT,
        };
        // Frames 0..3 (4 ticks): the ball falls under gravity, n counts up.
        for _ in 0..4 {
            game.tick(dt.clone());
        }
        let y_at_3 = ball_y();
        // Frames 4..9 (6 more ticks): ball falls further, n reaches 10.
        for _ in 0..6 {
            game.tick(dt.clone());
        }
        let y_at_9 = ball_y();
        assert_eq!(n_of(&game.model), 10.0);
        assert!(
            y_at_3 > y_at_9,
            "ball should have fallen further by frame 9"
        );

        // Rewind the WHOLE scene to rendered frame 3.
        let status = game.rewind_scene_to(3).expect("rewind should succeed");
        assert!(status.contains("frame 3"), "unexpected status: {status}");

        // Model restored to frame 3 (n == 4), physics world restored to the
        // ball's frame-3 pose — byte-exact, so it matches y_at_3 and NOT y_at_9.
        assert_eq!(n_of(&game.model), 4.0, "model did not rewind");
        let y_after = ball_y();
        assert!(
            (y_after - y_at_3).abs() < 1e-5,
            "physics did not rewind to frame 3: {y_after} vs {y_at_3}"
        );
        assert!(
            (y_after - y_at_9).abs() > 1e-4,
            "physics still at frame 9 after rewind"
        );
        // Both rings branched from the seek point (range truncated to 0..3;
        // recording resumes at 4).
        assert_eq!(game.recorder.scene_frame_range(), Some((0, 3)));

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Per-frame stages average over drawn frames, not fixed steps: an
    /// uncapped window draws several frames per step, and averaging over
    /// steps inflated `sim_us`/`draw_us` by the frames-per-step ratio.
    #[test]
    fn frame_stats_average_frame_stages_over_drawn_frames() {
        // The sink is process-wide and first-wins: this is the only test in
        // the crate that installs one.
        static SIM_US: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());
        functor_runtime_common::events::set_sink(Box::new(|event| {
            if let functor_runtime_common::events::RuntimeEvent::FrameStats { sim_us, .. } = event {
                SIM_US.lock().unwrap().push(sim_us);
            }
        }));
        physics::remove_world(physics::DEFAULT_WORLD);
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-stats",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = 0.0\n\
             let tick = (m, dt, tts) => m + 1.0\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Three drawn frames per fixed step, each a 1.234 ms sim stage.
        let time = FrameTime {
            tts: 0.0,
            dts: 1.0 / 60.0,
        };
        for _ in 0..STATS_EVERY {
            for _ in 0..3 {
                let _ = game.render(time.clone());
                game.record_stage_timing(1_234_000, 0);
            }
            game.tick(time.clone());
        }
        assert!(
            SIM_US.lock().unwrap().contains(&1234.0),
            "sim_us is per drawn frame: {:?}",
            SIM_US.lock().unwrap()
        );

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// End-to-end tts rewind (docs/time-travel.md): a game whose `draw` is
    /// driven by the render clock `tts` (like `examples/lighting`'s orbiting
    /// lights) must, WHILE SCRUBBING, render at the scrubbed frame's RECORDED
    /// tts — not the live "now" clock. Here the camera eye tracks tts, so the
    /// returned `Frame` exposes which tts `draw` actually ran at. Exercises the
    /// real production render path (`render` → `current_scene_tts` override).
    #[test]
    fn scrubbed_frame_renders_at_its_recorded_tts() {
        physics::remove_world(physics::DEFAULT_WORLD);
        let dir =
            std::env::temp_dir().join(format!("functor-lang-game-test-{}-tts", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        // eye.x == tts, so the drawn Frame reveals the tts `draw` ran at.
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(tts, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Five frames with an advancing render clock: frame i records tts = i+1.
        for i in 0..5u64 {
            game.tick(FrameTime {
                tts: (i + 1) as f32,
                dts: 1.0,
            });
        }
        assert_eq!(game.scene_frame_range(), Some((0, 4)));

        // Live (not scrubbing): render draws at the real clock — eye.x == 42.0.
        let live = game.render(FrameTime {
            tts: 42.0,
            dts: 1.0,
        });
        assert_eq!(live.camera.eye[0], 42.0, "live render uses the real clock");

        // Scrub back to frame 1 (recorded tts = 2.0). Even though render is
        // handed a bogus live tts, `draw` must run at the RECORDED tts, so the
        // tts-driven camera rewinds to eye.x == 2.0 — the bug this fixes.
        game.seek_scene_to(1).expect("seek 1");
        let scrubbed = game.render(FrameTime {
            tts: 99.0,
            dts: 0.0,
        });
        assert_eq!(
            scrubbed.camera.eye[0], 2.0,
            "scrubbed frame must render at its recorded tts, not the live clock"
        );

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The draggable scrubber (docs/time-travel.md T3): `seek_scene_to` is
    /// NON-destructive — you can seek back and forth freely (the range stays
    /// intact) — and the future is branched only when play RESUMES from the
    /// scrubbed frame.
    #[test]
    fn scrub_is_non_destructive_then_branches_on_resume() {
        fn n_of(v: &Value) -> f64 {
            match v {
                Value::Record(fields) => match &fields.iter().find(|(k, _)| k == "n").unwrap().1 {
                    Value::Number(x) => *x,
                    _ => panic!("n not a number"),
                },
                _ => panic!("not a record"),
            }
        }
        physics::remove_world(physics::DEFAULT_WORLD);
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-scrub",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 8.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        let dt = FrameTime {
            tts: 0.0,
            dts: physics::FIXED_DT,
        };
        for _ in 0..10 {
            game.tick(dt.clone());
        }
        assert_eq!(game.scene_frame_range(), Some((0, 9)));

        // Scrub back, forward, back — the window never shrinks (non-destructive),
        // and the model follows the handle.
        game.seek_scene_to(3).expect("seek 3");
        assert_eq!(n_of(&game.model), 4.0);
        assert_eq!(game.current_scene_frame(), Some(3));
        assert_eq!(
            game.scene_frame_range(),
            Some((0, 9)),
            "seek must not truncate"
        );
        game.seek_scene_to(7).expect("seek 7");
        assert_eq!(
            n_of(&game.model),
            8.0,
            "can scrub FORWARD again (non-destructive)"
        );
        assert_eq!(game.scene_frame_range(), Some((0, 9)));
        game.seek_scene_to(2).expect("seek 2");
        assert_eq!(n_of(&game.model), 3.0);

        // Resume (dts > 0): the branch commits from frame 2 — the future after 2
        // is discarded, and recording continues at frame 3.
        game.tick(dt.clone());
        assert_eq!(game.current_scene_frame(), Some(3), "no longer scrubbing");
        assert_eq!(
            game.scene_frame_range(),
            Some((0, 3)),
            "future branched away"
        );
        assert_eq!(
            n_of(&game.model),
            4.0,
            "model advanced from the scrubbed frame"
        );

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The scrubber's drag-past-the-end path: scrub back, then `SeekTo` beyond
    /// the newest frame seeks to the newest and steps on. The world must return
    /// to the live tail, or the resumed step records out of order and panics.
    #[test]
    fn scrub_back_then_past_the_end_resumes_from_the_live_tail() {
        fn ball() -> Vec<u8> {
            physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()).expect("world")
        }
        physics::remove_world(physics::DEFAULT_WORLD);
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-scrub-tail",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 8.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));
        let dt = FrameTime {
            tts: 0.0,
            dts: physics::FIXED_DT,
        };
        for _ in 0..40 {
            game.tick(dt.clone());
        }
        let tail = ball();

        game.seek_scene_to(16).expect("seek 16");
        game.seek_scene_to(39).expect("seek newest");
        assert!(ball() == tail, "the newest frame must restore the live tail");
        for _ in 0..5 {
            game.tick(dt.clone());
        }
        assert_eq!(game.scene_frame_range(), Some((0, 44)));

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rewinding to the LATEST rendered frame is a no-op that must not desync:
    /// that frame's recorded fixed frame equals the live world frame (no step
    /// happened after it), so the world needs no seek and the model is already
    /// current (exercises the `PhysicsSeek::None` guard — the coupled off-by-one
    /// both xreview engines flagged).
    #[test]
    fn rewind_to_latest_frame_does_not_desync() {
        fn ball_y() -> f32 {
            physics::with_world(physics::DEFAULT_WORLD, |w| {
                w.body_transform("ball").map(|(pos, _)| pos[1])
            })
            .flatten()
            .expect("ball transform")
        }

        physics::remove_world(physics::DEFAULT_WORLD);
        let dir = std::env::temp_dir().join(format!(
            "functor-lang-game-test-{}-latest",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 8.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        let dt = FrameTime {
            tts: 0.0,
            dts: physics::FIXED_DT,
        };
        for _ in 0..8 {
            game.tick(dt.clone());
        }
        let y_before = ball_y();

        // Latest recorded frame is 7 (0..7).
        let status = game
            .rewind_scene_to(7)
            .expect("rewind to latest should succeed");
        assert!(status.contains("frame 7"), "unexpected status: {status}");
        // World untouched (no physics seek), model still current.
        assert!(
            (ball_y() - y_before).abs() < 1e-6,
            "latest-frame rewind moved the world"
        );
        assert_eq!(game.recorder.scene_frame_range(), Some((0, 7)));

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The deterministic SUB-STEPPED headless forward-step (docs/time-travel.md
    /// T6b / F1): from a fork point, `forward_step_scene` steps the whole scene
    /// forward at a fine `sub_dt = 1/60` (`STEPS_PER_DIV` sub-ticks per division)
    /// and its DIVISION-BOUNDARY snapshots reproduce EXACTLY the sequence a fresh
    /// 1/60 live continuation produces — model (`Value` via `to_string`) and
    /// physics world (snapshot bytes) both byte-equal — WITHOUT touching the live
    /// producer state. The game is pure (no `Now` / unseeded `Random`): a ball
    /// falls onto a slab and a contact counter folds through `update`, so both
    /// the model and the world genuinely evolve and stay coupled. A game reading
    /// wall-clock `Now` / unseeded `Random` would NOT match — the determinism
    /// boundary; a `tts`-driven / seeded game does, since the forward-step
    /// supplies `tts`.
    #[test]
    fn forward_step_is_deterministic_and_non_destructive() {
        // The physics registry is a per-thread thread-local shared by every
        // physics test on this thread — start from an empty world.
        physics::remove_world(physics::DEFAULT_WORLD);

        let dir =
            std::env::temp_dir().join(format!("functor-lang-fwd-step-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "type Msg = | Contact(ev: e)\n\
             let init = { n: 0.0, hits: 0.0 }\n\
             let tick = (m, dt, tts) => { m with n: m.n + 1.0 }\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.fixed(\"ground\", Physics.box(10.0, 0.4, 10.0)) |> Physics.at(Vec3.make(0.0, -0.2, 0.0)),\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 4.0, 0.0))])\n\
             let subscriptions = (m) => Physics.events(Contact)\n\
             let update = (m, msg) =>\n\
               match msg with\n\
               | Contact(e) => (match e.started with | true => { m with hits: m.hits + 1.0 } | false => m)\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Fine sub-step at 1/60 (= FIXED_DT, so each fine tick is one physics
        // step); the forward-step snapshots every STEPS_PER_DIV fine ticks.
        const SUB_DT: f32 = physics::FIXED_DT;
        const K: usize = 45;
        const DIVISIONS: usize = 5;
        const STEPS_PER_DIV: usize = 5;
        const N: usize = DIVISIONS * STEPS_PER_DIV; // total fine ticks in the window

        // Drive K frames to the fork point.
        let mut tts = 0.0f32;
        for _ in 0..K {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
        }

        // Capture the fork state + a baseline of the live producer state.
        let fork_model = game.model.clone();
        let fork_prev_tts = game.prev_tts;
        let fork_tts = tts;
        let live_model_before = game.model.to_string();
        let live_world_before = physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot());
        let live_frame_before = game.physics_frame;

        // Forward-step DIVISIONS divisions (STEPS_PER_DIV fine ticks each) from
        // the fork — a dry run over throwaway state.
        let forward = functor_runtime_common::functor_lang_producer::forward_step_scene(
            &game.session,
            &EntryNames::UNPREFIXED,
            &fork_model,
            game.has_physics,
            game.has_subscriptions,
            fork_prev_tts,
            fork_tts,
            SUB_DT,
            DIVISIONS,
            STEPS_PER_DIV,
            &[],
        );

        // The live producer state is UNCHANGED by the forward-step.
        assert_eq!(game.model.to_string(), live_model_before, "model untouched");
        assert_eq!(
            physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()),
            live_world_before,
            "live world untouched"
        );
        assert_eq!(
            game.physics_frame, live_frame_before,
            "live fixed frame untouched"
        );

        // The live continuation at 1/60: the ground truth the sub-stepped
        // forward-step must match at its division boundaries.
        let mut live: Vec<(
            String,
            Option<functor_runtime_common::physics::PhysicsSnapshot>,
        )> = Vec::with_capacity(N);
        for _ in 0..N {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            let world = physics::with_world(physics::DEFAULT_WORLD, |w| w.checkpoint());
            live.push((game.model.to_string(), world));
        }

        assert_eq!(forward.len(), DIVISIONS, "division count");
        // The scene genuinely evolves: the world moves across the window and the
        // ball lands (a Contact folds `hits` up through `update`).
        assert_ne!(
            live[0].1,
            live[N - 1].1,
            "world should move over the window"
        );
        assert!(
            game.model.to_string().contains("hits: ")
                && !game.model.to_string().contains("hits: 0"),
            "the ball should have landed within the window: {}",
            game.model.to_string()
        );
        // Each forward DIVISION-BOUNDARY snapshot matches the live 1/60 frame at
        // fine step (div+1)*STEPS_PER_DIV — proving the ARC is accurate at fine dt.
        for (div, (fwd_m, fwd_w)) in forward.iter().enumerate() {
            let live_idx = (div + 1) * STEPS_PER_DIV - 1;
            let (live_m, live_w) = &live[live_idx];
            assert_eq!(
                fwd_m.to_string(),
                *live_m,
                "model diverged at division {div}"
            );
            assert_eq!(fwd_w, live_w, "world diverged at division {div}");
        }

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The frame-indexed input log payoff (docs/time-travel.md T6b): forward-
    /// stepping the REAL `examples/platformer` game while REPLAYING its recorded input
    /// log reproduces a scripted jump exactly, and the projected character clears
    /// the chasm. The platformer has no `physics` hook (`has_physics = false`), so the
    /// projection is exact — the whole state forward-steps in `tick`, driven only
    /// by the replayed inputs. This is the "record a jump, replay it forward"
    /// demo, runtime-verified headlessly.
    #[test]
    fn platformer_forward_step_replays_recorded_jump_and_clears_chasm() {
        use functor_runtime_common::Key;

        fn field(v: &Value, name: &str) -> f64 {
            match v {
                Value::Record(fields) => match &fields.iter().find(|(k, _)| k == name).unwrap().1 {
                    Value::Number(x) => *x,
                    Value::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    other => panic!("{name} is not a number/bool: {other}"),
                },
                _ => panic!("model is not a record"),
            }
        }

        let platformer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/platformer/game.fun"
        );
        let mut game = FunctorLangGame::create(platformer);
        assert!(!game.has_physics, "platformer must have no physics hook");

        const SUB_DT: f32 = 1.0 / 60.0; // fine sub-step (one rendered frame)
        const K: usize = 10; // pre-jump fork point (still running left of the edge)
        const DIVISIONS: usize = 15;
        const STEPS_PER_DIV: usize = 5;
        const N: usize = DIVISIONS * STEPS_PER_DIV; // 75 fine frames: run to the edge, jump, land, run

        // Hold Right from the very first frame (a single key-down, then held).
        game.key_event(Key::Right as i32, true);

        // Phase 1: drive K frames of running to the fork point (pre-jump).
        let mut tts = 0.0f32;
        for _ in 0..K {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
        }
        let fork_model = game.model.clone();
        let fork_prev_tts = game.prev_tts;
        let fork_tts = tts;
        // The fork is pre-jump: grounded, running, still well left of the chasm.
        assert_eq!(field(&fork_model, "grounded"), 1.0, "fork must be grounded");
        assert!(
            field(&fork_model, "x") < -3.0,
            "fork must be left of the edge"
        );

        // Phase 2: the live continuation — run to the edge and JUMP at the last
        // grounded frame before walking off (the optimal launch), then land. This
        // fills the recorder's input log for frames K.. and is the ground truth.
        let mut live: Vec<(f64, f64)> = Vec::with_capacity(N);
        let mut jumped = false;
        for _ in 0..N {
            // Jump just before walking off the left platform (mirrors a player
            // timing the jump at the edge). One press, gated on grounded.
            if !jumped
                && field(&game.model, "grounded") == 1.0
                && field(&game.model, "x") + (8.0 * SUB_DT as f64) >= -3.0
            {
                game.key_event(Key::Up as i32, true);
                jumped = true;
            }
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            live.push((field(&game.model, "x"), field(&game.model, "y")));
        }
        assert!(jumped, "the scripted jump must have fired");

        // The recorded input log for the continuation frames (K..), replayed by
        // the forward-step. `current_scene_frame` is the newest recorded frame
        // (K + N - 1); ghosting resolves K from it, so replay frames K.. .
        let inputs = game.recorder.inputs_from(K as u64);
        assert_eq!(inputs.len(), N, "one input entry per continuation frame");
        // The jump was recorded as a single Up key-down somewhere in the window.
        let up_events: usize = inputs
            .iter()
            .flatten()
            .filter(|e| {
                matches!(e, functor_runtime_common::RecordedInput::Key { code, is_down }
                if *code == Key::Up as i32 && *is_down)
            })
            .count();
        assert_eq!(up_events, 1, "exactly one recorded jump");

        // Forward-step from the PRE-JUMP fork, replaying the recorded inputs,
        // SUB-STEPPED at 1/60 (STEPS_PER_DIV fine ticks per division snapshot).
        let forward = functor_runtime_common::functor_lang_producer::forward_step_scene(
            &game.session,
            &EntryNames::UNPREFIXED,
            &fork_model,
            game.has_physics,
            game.has_subscriptions,
            fork_prev_tts,
            fork_tts,
            SUB_DT,
            DIVISIONS,
            STEPS_PER_DIV,
            &inputs,
        );
        assert_eq!(forward.len(), DIVISIONS, "division count");

        // (a) Each forward DIVISION-BOUNDARY snapshot matches the live 1/60 frame
        // at fine step (div+1)*STEPS_PER_DIV — the replayed jump reproduces the
        // recorded arc EXACTLY at fine dt (velocity-integrated jump projected
        // faithfully, not coarsely).
        for (div, (fwd_m, _w)) in forward.iter().enumerate() {
            let live_idx = (div + 1) * STEPS_PER_DIV - 1;
            let (lx, ly) = live[live_idx];
            assert!(
                (field(fwd_m, "x") - lx).abs() < 1e-9,
                "x diverged at division {div}: {} vs {lx}",
                field(fwd_m, "x")
            );
            assert!(
                (field(fwd_m, "y") - ly).abs() < 1e-9,
                "y diverged at division {div}: {} vs {ly}",
                field(fwd_m, "y")
            );
        }

        // (b) The character CLEARS the chasm: it lands on the RIGHT platform
        // (x past chasmHalf 3.0 and inside rightEdge 11.0), grounded — not fallen
        // into the gap and respawned.
        let (final_x, _final_y) = *live.last().unwrap();
        assert!(
            final_x > 3.0 && final_x < 11.0,
            "character should have cleared the chasm and landed on the right platform, final x = {final_x}"
        );
        assert_eq!(
            field(&game.model, "grounded"),
            1.0,
            "character should be grounded on the right platform"
        );
    }

    /// The INTERACTIVE scrubber+ghost path end-to-end (docs/time-travel.md T6d):
    /// record a live run+jump at the fixed 1/60 step, SCRUB back to a pre-jump
    /// frame, then resolve the fork exactly as `functor_lang_producer::ghost_frames` does —
    /// `k = current_scene_frame()`, the log's input from `k + 1`, forward-step from the
    /// scrubbed `model` — and assert the strobe's per-division models reproduce the
    /// RECORDED future exactly. Unlike `platformer_forward_step_...` (which hand-picks a
    /// fork model + input slice) this exercises `seek_scene_to` +
    /// `current_scene_frame` + `inputs_from` integration — the alignment the live
    /// scrubber+ghost actually depends on.
    #[test]
    fn platformer_interactive_ghost_from_scrubbed_frame_matches_recorded_future() {
        use functor_runtime_common::Key;

        fn field(v: &Value, name: &str) -> f64 {
            match v {
                Value::Record(fields) => match &fields.iter().find(|(k, _)| k == name).unwrap().1 {
                    Value::Number(x) => *x,
                    Value::Bool(b) => (*b as i32) as f64,
                    other => panic!("{name} is not a number/bool: {other}"),
                },
                _ => panic!("model is not a record"),
            }
        }

        let platformer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/platformer/game.fun"
        );
        let mut game = FunctorLangGame::create(platformer);

        const SUB_DT: f32 = 1.0 / 60.0;
        const N: usize = 90; // run to the edge, jump, land, run on the right

        // Live play at the fixed step: hold Right, jump at the edge, recording the
        // settled (x, y) of every frame as ground truth. `game.tick` fills the
        // recorder exactly as the shell's fixed-timestep loop now does.
        game.key_event(Key::Right as i32, true);
        let mut recorded: Vec<(f64, f64)> = Vec::with_capacity(N);
        let mut tts = 0.0f32;
        let mut jumped = false;
        for _ in 0..N {
            if !jumped
                && field(&game.model, "grounded") == 1.0
                && field(&game.model, "x") + (8.0 * SUB_DT as f64) >= -3.0
            {
                game.key_event(Key::Up as i32, true);
                jumped = true;
            }
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            recorded.push((field(&game.model, "x"), field(&game.model, "y")));
        }
        assert!(jumped, "the scripted jump must have fired");

        // Scrub back to a PRE-JUMP frame and confirm the scene sits on it.
        const S: u64 = 3;
        game.seek_scene_to(S).expect("seek to S");
        assert_eq!(game.current_scene_frame(), Some(S), "scrubbed to frame S");
        assert!(
            (field(&game.model, "x") - recorded[S as usize].0).abs() < 1e-9,
            "scrubbed model must be the recorded frame S"
        );
        assert_eq!(
            field(&game.model, "grounded"),
            1.0,
            "S is pre-jump / grounded"
        );

        // Resolve the fork EXACTLY as `ghost_frames(script_inputs = None)` does.
        let k = game.current_scene_frame().unwrap();
        let inputs = game.recorder.inputs_from(k + 1);
        let start_tts = game.recorder.current_scene_frame_tts().unwrap() as f32;

        const DIVISIONS: usize = 8;
        const STEPS_PER_DIV: usize = 5;
        let forward = functor_runtime_common::functor_lang_producer::forward_step_scene(
            &game.session,
            &EntryNames::UNPREFIXED,
            &game.model, // the scrubbed model = seek(k)
            game.has_physics,
            game.has_subscriptions,
            game.prev_tts,
            start_tts,
            SUB_DT,
            DIVISIONS,
            STEPS_PER_DIV,
            &inputs,
        );
        assert_eq!(forward.len(), DIVISIONS, "division count");

        // Each division boundary reproduces recorded frame S + (div+1)*STEPS — the
        // strobe retraces the true recorded arc (exact at fixed dt).
        let mut peak_y = f64::MIN;
        for (div, (m, _w)) in forward.iter().enumerate() {
            peak_y = peak_y.max(field(m, "y"));
            let f = S as usize + (div + 1) * STEPS_PER_DIV;
            if f >= N {
                break; // beyond the recorded window the step coasts; stop comparing
            }
            let (rx, ry) = recorded[f];
            assert!(
                (field(m, "x") - rx).abs() < 1e-9,
                "ghost x diverged at division {div} (frame {f}): {} vs {rx}",
                field(m, "x")
            );
            assert!(
                (field(m, "y") - ry).abs() < 1e-9,
                "ghost y diverged at division {div} (frame {f}): {} vs {ry}",
                field(m, "y")
            );
        }
        // The strobe visibly shows the JUMP: some division rose above the ground.
        assert!(
            peak_y > 0.5,
            "the ghost should show the jump arc, peak y = {peak_y}"
        );
    }

    /// The webview flavor of the recorded-input replay (docs/time-travel.md
    /// T6b): a live webview click is recorded as
    /// `RecordedInput::WebviewEvent` and the forward-step replays it against
    /// the WEBVIEW handler table. The game defines BOTH `ui` and `webview`
    /// with DIFFERENT messages at slot 0, so replaying against the wrong (ui)
    /// table — the hazard the dedicated variant exists to close — would
    /// visibly diverge the model.
    #[test]
    fn forward_step_replays_recorded_webview_click_against_the_webview_table() {
        use functor_runtime_common::ui::{UiEvent, UiEventKind};

        let dir = std::env::temp_dir().join(format!(
            "functor-lang-webview-replay-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "type Msg = | UiClicked | WebClicked\n\
             let init = { ui: 0.0, web: 0.0, t: 0.0 }\n\
             let update = (m, msg) =>\n\
               match msg with\n\
               | UiClicked => { m with ui: m.ui + 1.0 }\n\
               | WebClicked => { m with web: m.web + 1.0 }\n\
             let tick = (m, dt, tts) => { m with t: m.t + dt }\n\
             let ui = (m) => Ui.button(\"ui\", UiClicked)\n\
             let webview = (m) => Html.div([], [Html.button([Attr.onClick(WebClicked)], [Html.text(\"web\")]),\n\
             Html.button([Attr.attr(\"disabled\", \"\"), Attr.onClick(WebClicked)], [])])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));
        assert!(game.has_webview, "the game must have a webview hook");

        const SUB_DT: f32 = 1.0 / 60.0;
        const K: usize = 5; // fork point
        const N: usize = 10; // continuation window

        // Drive K frames to the fork point.
        let mut tts = 0.0f32;
        for _ in 0..K {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
        }
        let fork_model = game.model.clone();
        let fork_prev_tts = game.prev_tts;
        let fork_tts = tts;

        // Live continuation: a render adopts both handler tables (the tree the
        // user saw), then the shell reports a webview click, then N frames run.
        let _ = game.render(FrameTime { tts, dts: SUB_DT });
        // Slot 1's button is disabled: recorded, but refused live and in replay.
        for slot in [0, 1] {
            game.webview_event(UiEvent { slot, kind: UiEventKind::Clicked });
        }
        let mut live: Vec<String> = Vec::with_capacity(N);
        for _ in 0..N {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            live.push(game.model.to_string());
        }
        // The click routed to the WEBVIEW handler live: web = 1, ui untouched.
        assert!(
            live[0].contains("ui: 0") && live[0].contains("web: 1"),
            "live click must hit the webview handler: {}",
            live[0]
        );

        // The click was recorded as a WebviewEvent on the first continuation
        // frame — the variant this test exists to pin.
        let inputs = game.recorder.inputs_from(K as u64);
        assert_eq!(inputs.len(), N, "one input entry per continuation frame");
        let webview_events: usize = inputs
            .iter()
            .flatten()
            .filter(|e| matches!(e, functor_runtime_common::RecordedInput::WebviewEvent(_)))
            .count();
        assert_eq!(webview_events, 2, "both webview clicks are recorded");

        // Forward-step from the fork, replaying the recorded log: every frame's
        // model reproduces the live continuation exactly (divisions = N fine
        // steps of 1, so each boundary is one rendered frame).
        let forward = functor_runtime_common::functor_lang_producer::forward_step_scene(
            &game.session,
            &EntryNames::UNPREFIXED,
            &fork_model,
            game.has_physics,
            game.has_subscriptions,
            fork_prev_tts,
            fork_tts,
            SUB_DT,
            N, // divisions
            1, // steps per division
            &inputs,
        );
        assert_eq!(forward.len(), N, "division count");
        for (i, (m, _w)) in forward.iter().enumerate() {
            assert_eq!(m.to_string(), live[i], "model diverged at frame {i}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bret-Victor authoring regression: a failed jump recorded under the old
    /// program must be recomputed all the way through under a hot-reloaded
    /// jump constant. The old future contributes inputs only, never model
    /// snapshots or outcomes.
    #[test]
    fn platformer_hot_reload_recomputes_the_entire_extrapolated_future() {
        use functor_runtime_common::Key;

        fn field(v: &Value, name: &str) -> f64 {
            match v {
                Value::Record(fields) => match &fields.iter().find(|(k, _)| k == name).unwrap().1 {
                    Value::Number(x) => *x,
                    Value::Bool(b) => (*b as i32) as f64,
                    other => panic!("{name} is not a number/bool: {other}"),
                },
                _ => panic!("model is not a record"),
            }
        }

        let platformer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/platformer/game.fun"
        );
        let source = std::fs::read_to_string(platformer).expect("read platformer source");
        // `jumpVelocity` is the example's tuning knob, so read the CURRENT value
        // out of the source and weaken it, rather than hardcoding the literal:
        // a hardcoded needle silently stops matching the moment the example is
        // retuned, turning the whole regression into a no-op.
        const JUMP_BINDING: &str = "let jumpVelocity = ";
        let jump_line = source
            .lines()
            .find(|line| line.starts_with(JUMP_BINDING))
            .expect("platformer source must define `let jumpVelocity = <number>`");
        let tuned_jump: f64 = jump_line[JUMP_BINDING.len()..]
            .split_whitespace()
            .next()
            .and_then(|literal| literal.parse().ok())
            .expect("`let jumpVelocity` must be followed by a number literal");
        // Half the tuned launch speed falls short of the chasm; the downstream
        // "weak jump should fall and respawn" assertion is the check that this
        // is still true if the example's other tunables move. `{:?}` (not `{}`)
        // so an integral half still prints as a float literal.
        let weak_jump = source.replacen(
            jump_line,
            &format!("{JUMP_BINDING}{:?}", tuned_jump / 2.0),
            1,
        );
        assert_ne!(
            weak_jump, source,
            "test must rewrite the jump constant (looked for {jump_line:?})"
        );

        let mut game = FunctorLangGame::create(platformer);
        const SUB_DT: f32 = 1.0 / 60.0;
        let mut tts = 0.0f32;
        // Match the browser workflow after the old ~15-second retention cliff:
        // model snapshots have pruned frame zero, but the session input log has
        // not, so edited-code reconstruction can still start from `init`.
        for _ in 0..(functor_runtime_common::timetravel::DEFAULT_HISTORY_FRAMES + 30) {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
        }
        assert!(
            game.scene_frame_range().unwrap().0 > 0,
            "the regression must exercise pruned model history"
        );
        game.reload_source(&weak_jump).expect("load weak jump");

        const N: usize = 90;
        game.key_event(Key::Right as i32, true);
        let mut jumped = false;
        let mut jump_frame = None;
        for _ in 0..N {
            if !jumped
                && field(&game.model, "grounded") == 1.0
                && field(&game.model, "x") + (8.0 * SUB_DT as f64) >= -3.0
            {
                game.key_event(Key::Up as i32, true);
                jumped = true;
                jump_frame = Some(game.recorder.next_frame());
            }
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
        }
        assert!(jumped, "the weak jump must have fired");
        assert_eq!(
            field(&game.model, "x"),
            -6.0,
            "weak jump should fall and respawn"
        );

        // Scrub to an airborne frame AFTER the jump input. Replaying only from
        // this old-code snapshot is the bug: it has already baked in the weak
        // launch velocity, so the edited constant can never affect the jump.
        // Counterfactual extrapolation must rebuild the selected anchor from
        // retained inputs under the new program before projecting its future.
        let s = jump_frame.expect("recorded jump frame") + 15;
        game.seek_scene_to(s).expect("scrub into the failed jump");
        let reload_status = game.reload_source(&source).expect("reload stronger jump");
        assert!(
            reload_status.contains("history recomputed from init (")
                && reload_status.contains(" frames, "),
            "reload status must disclose reconstruction and timing: {reload_status}"
        );

        // Reload recomputes every retained snapshot once, so later scrubbing is
        // an O(1) restore and the old recorded failure has already disappeared.
        game.seek_scene_to(s + 50).expect("seek rebuilt future");
        assert!(
            field(&game.model, "x") > 3.0,
            "the retained future itself must be rebuilt under the stronger jump: {}",
            game.model
        );
        game.seek_scene_to(s).expect("return to rebuilt anchor");

        let inputs = game.recorder.inputs_from(s + 1);
        let start_tts = game.recorder.current_scene_frame_tts().unwrap() as f32;
        let anchor = game.model.clone();
        let forward = functor_runtime_common::functor_lang_producer::forward_step_scene(
            &game.session,
            &EntryNames::UNPREFIXED,
            &anchor,
            game.has_physics,
            game.has_subscriptions,
            Some(start_tts as f64),
            start_tts,
            SUB_DT,
            10,
            5,
            &inputs,
        );
        let recomputed = &forward.last().expect("projected future").0;
        assert!(
            field(recomputed, "x") > 3.0,
            "the stronger jump must clear the chasm instead of coalescing back to the old fall: {recomputed}"
        );

        // The counterfactual anchor is authoritative, not a preview-only
        // illusion: Resume must branch from it and reach the same landing.
        let mut branch_tts = start_tts;
        for _ in 0..50 {
            branch_tts += SUB_DT;
            game.tick(FrameTime {
                tts: branch_tts,
                dts: SUB_DT,
            });
        }
        assert!(
            field(&game.model, "x") > 3.0,
            "resumed play must follow the recomputed strong-jump branch: {}",
            game.model
        );
    }

    /// Same-code reconstruction is the determinism invariant behind edited-code
    /// extrapolation: replaying the exact frame-indexed inputs from `init` must
    /// reproduce every retained model byte-for-byte.
    #[test]
    fn scrubbed_same_source_reload_rebuilds_identical_history() {
        use functor_runtime_common::Key;

        fn retained_models(game: &mut FunctorLangGame) -> Vec<(u64, String)> {
            let (lo, hi) = game.scene_frame_range().expect("recorded history");
            (lo..=hi)
                .map(|frame| {
                    game.seek_scene_to(frame).expect("seek retained frame");
                    (frame, game.model.to_string())
                })
                .collect()
        }

        let platformer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/platformer/game.fun"
        );
        let source = std::fs::read_to_string(platformer).expect("read platformer source");
        let mut game = FunctorLangGame::create(platformer);
        const SUB_DT: f32 = 1.0 / 60.0;

        // Exercise the real shell bootstrap: this zero-delta tick is not a
        // visible timeline frame, but exact reconstruction must replay it.
        game.tick(FrameTime { tts: 0.0, dts: 0.0 });

        for frame in 0..120 {
            match frame {
                5 => game.key_event(Key::Right as i32, true),
                25 => game.key_event(Key::Up as i32, true),
                26 => game.key_event(Key::Up as i32, false),
                // Exact reconstruction deliberately replays this release at its
                // recorded frame. A future "coast" mode would instead cut off
                // recorded input here, but that is a separate authoring choice.
                70 => game.key_event(Key::Right as i32, false),
                _ => {}
            }
            game.tick(FrameTime {
                tts: (frame + 1) as f32 * SUB_DT,
                dts: SUB_DT,
            });
        }

        let selected = 40;
        let before = retained_models(&mut game);
        game.seek_scene_to(selected).expect("scrub into history");
        let status = game
            .reload_source(&source)
            .expect("reload identical source");
        assert!(
            status.contains("history recomputed from init (120 frames, "),
            "reload status must disclose deterministic reconstruction: {status}"
        );
        let after = retained_models(&mut game);

        assert_eq!(after, before, "same-source replay must be byte-identical");
    }

    /// Regression (xreview): under the fixed-timestep loop a live input can be
    /// buffered on a 0-substep render frame — `key_event` buffers it, but no
    /// `tick` runs that frame, so `record_frame` never drains it. If the user
    /// then SCRUBS, the model is restored to the recorded frame while the buffered
    /// event is left orphaned; recording it into the resulting branch on resume
    /// would diverge a ghost/replay. `seek_scene_to` (and `rewind_scene_to`) must
    /// drop the buffer when they restore the model.
    #[test]
    fn scrub_drops_input_buffered_on_a_zero_substep_frame() {
        use functor_runtime_common::Key;

        let platformer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/platformer/game.fun"
        );
        let mut game = FunctorLangGame::create(platformer);

        // Record a few frames of history at the fixed step (each tick records).
        let sub_dt = 1.0 / 60.0;
        for i in 0..5u32 {
            game.tick(FrameTime {
                tts: (i + 1) as f32 * sub_dt,
                dts: sub_dt,
            });
        }
        assert!(game.current_scene_frame().is_some(), "history recorded");

        // A live input on a 0-SUBSTEP frame: buffered, but no tick drains it.
        game.key_event(Key::Up as i32, true);
        assert!(
            !game.next.is_empty(),
            "input must be buffered when no tick follows it"
        );

        // Scrub back — the model is restored, so the buffered event is orphaned
        // and must be dropped (the fix), not recorded into the branch.
        game.seek_scene_to(1).expect("seek to an earlier frame");
        assert!(
            game.next.is_empty(),
            "seek must drop input orphaned by the model restore"
        );
    }

    /// Ghosting a PHYSICS game end-to-end (the world-scoped host,
    /// docs/time-travel.md T6b): the ghost's `draw` calls resolve
    /// `Physics.transformed` against each division's PROJECTED world — the
    /// strobe shows the ball falling through its future poses, not N copies of
    /// the paused pose — and a scripted input whose handler issues a physics
    /// COMMAND (`Physics.applyImpulse`) kicks the projected ball, altering the
    /// ghost trajectory. The live world stays byte-identical throughout.
    #[test]
    fn ghost_frames_project_physics_poses_and_replay_commands() {
        use functor_runtime_common::{Key, RecordedInput};

        physics::remove_world(physics::DEFAULT_WORLD);

        let dir =
            std::env::temp_dir().join(format!("functor-lang-ghost-phys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => m\n\
             let input = (m, key, isDown) =>\n\
               match key with\n\
               | Key.K =>\n\
                 (match isDown with\n\
                  | true => (m, Physics.applyImpulse(\"ball\", Vec3.make(6.0, 0.0, 0.0)))\n\
                  | false => m)\n\
               | _ => m\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.fixed(\"ground\", Physics.box(10.0, 0.4, 10.0)) |> Physics.at(Vec3.make(0.0, -0.2, 0.0)),\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 4.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(\n\
               Camera3D.lookAt(Vec3.make(tts, 2.0, -6.0), Vec3.make(tts, 0.0, 0.0)),\n\
               Scene.sphere() |> Physics.transformed(\"ball\"))\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Drive to a fork point mid-fall (ticks record history; render seeds
        // `last_frame`, which remains the live anchor).
        const SUB_DT: f32 = 1.0 / 60.0;
        const K: usize = 10;
        let mut tts = 0.0f32;
        for _ in 0..K {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            game.render(FrameTime { tts, dts: SUB_DT });
        }
        let paused_y = game.last_frame.scene.xform.w.y;
        assert!(
            paused_y < 4.0 && paused_y > 3.0,
            "fork mid-fall, y = {paused_y}"
        );
        let live_world_before = physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot());

        // The strobe over ~1s in 4 divisions: each ghost frame's draw must
        // read that division's projected world — falling, then resting.
        const DIVISIONS: usize = 4;
        const DT: f32 = 0.25;
        let ghosts = game.ghost_frames(DIVISIONS, DT, tts as f64, None);
        assert_eq!(ghosts.len(), DIVISIONS, "one frame per division");
        // Each frame is paired with its division-boundary time (the compositor
        // renders it at that time, so render-time animation advances).
        for (i, (_, ft)) in ghosts.iter().enumerate() {
            let expected = tts + (i as f32 + 1.0) * DT;
            assert!(
                (ft.tts - expected).abs() < 1e-4,
                "division {i} time: {} vs {expected}",
                ft.tts
            );
            assert_eq!(ft.dts, 0.0, "a ghost frame is a still of the future");
        }
        assert!(
            ghosts[0].0.camera.eye[0] > game.last_frame.camera.eye[0],
            "the producer must retain the future frame's authored camera"
        );
        for pair in ghosts.windows(2) {
            assert!(
                pair[1].0.camera.eye[0] > pair[0].0.camera.eye[0],
                "future authored cameras remain truthful for shell policy/culling"
            );
        }
        let ys: Vec<f32> = ghosts.iter().map(|(f, _)| f.scene.xform.w.y).collect();
        assert!(
            ys[0] < paused_y - 0.5,
            "division 0 must have fallen past the paused pose: {ys:?} vs {paused_y}"
        );
        for pair in ys.windows(2) {
            // Allow a small settle-bounce near the slab (restitution), but the
            // strobe must never show the ball climbing back up.
            assert!(
                pair[1] <= pair[0] + 0.1,
                "the ghost ball must keep falling/settling: {ys:?}"
            );
        }
        let rest_y = *ys.last().unwrap();
        assert!(
            (0.3..0.7).contains(&rest_y),
            "the ghost ball should come to rest on the slab: {ys:?}"
        );

        // A scripted kick (K down at the first fine step) must alter the ghost:
        // its handler returns Physics.applyImpulse, which applies to the
        // PROJECTED world — the kicked ghost drifts in +x, the coast ghost
        // stays on the fall line.
        let steps = DIVISIONS * ((DT / SUB_DT).round() as usize).max(1);
        let mut script: Vec<Vec<RecordedInput>> = vec![Vec::new(); steps];
        script[0].push(RecordedInput::Key {
            code: Key::K as i32,
            is_down: true,
        });
        let kicked = game.ghost_frames(DIVISIONS, DT, tts as f64, Some(&script));
        assert_eq!(kicked.len(), DIVISIONS);
        let coast_x = ghosts.last().unwrap().0.scene.xform.w.x;
        let kicked_x = kicked.last().unwrap().0.scene.xform.w.x;
        assert!(
            coast_x.abs() < 1e-3,
            "coast ghost stays centered: {coast_x}"
        );
        assert!(
            kicked_x > 1.0,
            "the replayed kick must move the projected ball: {kicked_x}"
        );

        // The live producer and world are untouched by all of the above.
        assert_eq!(
            physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()),
            live_world_before,
            "live world untouched by ghosting"
        );
        assert!(
            (game.last_frame.scene.xform.w.y - paused_y).abs() < 1e-6,
            "live frame untouched by ghosting"
        );

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The BACKWARD trail on a PHYSICS game (docs/time-travel.md T6e), the
    /// mirror of the ghost test above. Nothing is simulated: every returned
    /// frame must reproduce a RECORDED frame byte-for-byte — the recorded
    /// model, drawn at that frame's recorded `tts`, against that frame's
    /// recorded physics world. So the ball's `Physics.transformed` y in each
    /// past frame must equal EXACTLY the y that frame rendered when it was
    /// live, and the window must clip at the ring's floor instead of inventing
    /// history. The live world and model stay untouched.
    #[test]
    fn history_frames_replay_recorded_models_and_physics_poses() {
        physics::remove_world(physics::DEFAULT_WORLD);

        let dir =
            std::env::temp_dir().join(format!("functor-lang-hist-phys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => m\n\
             let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
             \x20 Physics.fixed(\"ground\", Physics.box(10.0, 0.4, 10.0)) |> Physics.at(Vec3.make(0.0, -0.2, 0.0)),\n\
             \x20 Physics.dynamic(\"ball\", Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 4.0, 0.0))])\n\
             let draw = (m, tts) => Frame.create(\n\
               Camera3D.lookAt(Vec3.make(tts, 2.0, -6.0), Vec3.make(tts, 0.0, 0.0)),\n\
               Scene.sphere() |> Physics.transformed(\"ball\"))\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        // Drive the fall, keeping the y each frame ACTUALLY rendered — the
        // oracle the reconstruction has to match bit-for-bit.
        const SUB_DT: f32 = 1.0 / 60.0;
        const K: usize = 20;
        let mut tts = 0.0f32;
        let mut live_ys: Vec<(f32, f32)> = Vec::new();
        for _ in 0..K {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            game.render(FrameTime { tts, dts: SUB_DT });
            live_ys.push((tts, game.last_frame.scene.xform.w.y));
        }
        let paused_y = game.last_frame.scene.xform.w.y;
        let live_world_before = physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot());

        const DIVISIONS: usize = 4;
        const DT: f32 = 2.0 / 60.0;
        let past = game.history_frames(DIVISIONS, DT);
        assert_eq!(past.len(), DIVISIONS, "one frame per division");

        for (i, (frame, ft)) in past.iter().enumerate() {
            assert_eq!(ft.dts, 0.0, "a past frame is a still of the past");
            // Every frame must BE a recorded frame — same tts, and the exact
            // same rendered pose. A live-world draw would put them all at
            // `paused_y`; a re-simulated one would drift off the recorded
            // float.
            let (rec_tts, rec_y) = live_ys
                .iter()
                .find(|(t, _)| (t - ft.tts).abs() < 1e-9)
                .copied()
                .unwrap_or_else(|| panic!("frame {i} tts {} is not a recorded tts", ft.tts));
            assert_eq!(
                frame.scene.xform.w.y, rec_y,
                "past frame {i} (tts {rec_tts}) must reproduce the recorded pose exactly"
            );
            // The authored camera is drawn from the RECORDED tts too.
            assert!((frame.camera.eye[0] - ft.tts).abs() < 1e-6);
        }

        // Nearest-past-FIRST, walking away from the anchor: a falling ball was
        // HIGHER the further back you look.
        let ys: Vec<f32> = past.iter().map(|(f, _)| f.scene.xform.w.y).collect();
        assert!(ys[0] > paused_y, "the nearest past is above the live pose");
        for pair in ys.windows(2) {
            assert!(pair[1] > pair[0], "further back = higher: {ys:?}");
        }

        // The window CLIPS at the ring's floor rather than inventing history:
        // 60 divisions of 2 frames each reaches far past the 20 recorded
        // frames, so the walk stops at `lo`.
        let (lo, _hi) = game.scene_frame_range().expect("a recorded range");
        let clipped = game.history_frames(60, DT);
        assert!(
            clipped.len() < 60 && clipped.len() <= K,
            "a window longer than history clips: {} frames",
            clipped.len()
        );
        let oldest = clipped.last().expect("at least one past frame").1.tts;
        let lo_tts = live_ys[lo as usize].0;
        assert!(
            (oldest - lo_tts).abs() < 1e-6,
            "the oldest reconstructed frame is the ring floor: {oldest} vs {lo_tts}"
        );

        // A window FINER than the recording cadence (dt below one rendered
        // frame) must not emit the same frame twice: divisions that resolve to
        // an already-emitted frame are skipped, so the marks stay spread over
        // distinct recorded moments instead of stacking.
        let dense = game.history_frames(16, SUB_DT / 4.0);
        let mut seen: Vec<f32> = dense.iter().map(|(_, ft)| ft.tts).collect();
        let before = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), before, "no duplicate frames: {seen:?}");
        assert!(
            dense.len() < 16,
            "a sub-frame window dedupes down: {} frames",
            dense.len()
        );

        // Reconstruction is READ-ONLY: the live world and live frame are
        // exactly as they were.
        assert_eq!(
            physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()),
            live_world_before,
            "live world untouched by history reconstruction"
        );
        assert_eq!(
            game.last_frame.scene.xform.w.y, paused_y,
            "live frame untouched by history reconstruction"
        );

        physics::remove_world(physics::DEFAULT_WORLD);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A MULTI-ENTRY role must reconstruct its past through the ROLE's entry
    /// names. `history_frames` used to call a hardcoded `draw`, which a
    /// `client`-prefixed project does not define — and because a failed draw is
    /// deliberately skipped rather than fatal, the backward trail came back
    /// EMPTY with no error at all. The regression is silent, so this test
    /// asserts frames actually come back.
    #[test]
    fn history_frames_resolve_draw_through_prefixed_entry_names() {
        let dir =
            std::env::temp_dir().join(format!("functor-lang-hist-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        // Every entry carries the `client` prefix, exactly as a multi-entry
        // project's role does.
        std::fs::write(
            dir.join("game.fun"),
            "let clientInit = { n: 0.0 }\n\
             let clientTick = (m, dt, tts) => { n: m.n + 1.0 }\n\
             let clientDraw = (m, tts) => Frame.create(\n\
               Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),\n\
               Scene.cube() |> Scene.translate(Vec3.make(m.n, 0.0, 0.0)))\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create_for_role(
            dir.join("game.fun").to_str().expect("utf-8 path"),
            EntryRole::Prefix("client".to_string()),
        );

        const SUB_DT: f32 = 1.0 / 60.0;
        let mut tts = 0.0f32;
        for _ in 0..12 {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            game.render(FrameTime { tts, dts: SUB_DT });
        }

        // Exact picks keep their numbers; one past the recording is left out.
        let numbers: Vec<u64> =
            game.recorded_frames(&[1_000, 2, 1]).iter().map(|(frame, ..)| *frame).collect();
        assert_eq!(numbers, [2, 1]);

        let past = game.history_frames(3, 2.0 / 60.0);
        assert_eq!(past.len(), 3, "the prefixed role's past must reconstruct");
        // Each past frame is a real recorded pose: the cube walked +x, so
        // further back is a SMALLER x.
        let xs: Vec<f32> = past.iter().map(|(f, _)| f.scene.xform.w.x).collect();
        let live_x = game.last_frame.scene.xform.w.x;
        assert!(
            xs[0] < live_x,
            "the nearest past is behind the live pose: {xs:?}"
        );
        for pair in xs.windows(2) {
            assert!(pair[1] < pair[0], "further back = smaller x: {xs:?}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The preview cache keys on `scene_timeline_generation` so a rewritten
    /// timeline invalidates it. The native producer used to inherit the trait's
    /// constant `0`, making that term dead here: an in-place destructive
    /// rewind — same selected frame, same tts, same program revision, but the
    /// recorded future discarded — left every other key term identical, so a
    /// cached backward trail would keep showing a past that no longer exists.
    #[test]
    fn a_destructive_rewind_bumps_the_timeline_generation_on_native() {
        let dir =
            std::env::temp_dir().join(format!("functor-lang-hist-gen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp project dir");
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
             let draw = (m, tts) => Frame.create(\n\
               Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),\n\
               Scene.cube() |> Scene.translate(Vec3.make(m.n, 0.0, 0.0)))\n",
        )
        .expect("write game");
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().expect("utf-8 path"));

        const SUB_DT: f32 = 1.0 / 60.0;
        let mut tts = 0.0f32;
        for _ in 0..12 {
            tts += SUB_DT;
            game.tick(FrameTime { tts, dts: SUB_DT });
            game.render(FrameTime { tts, dts: SUB_DT });
        }

        // The producer must report the recorder's real generation, not the
        // trait default.
        let gen_before = game.scene_timeline_generation();

        // A non-destructive scrub is exactly what the cache is meant to serve:
        // it changes the selected frame but NOT the generation.
        game.seek_scene_to(6).expect("seek to an earlier frame");
        let key_before = (
            game.current_scene_frame(),
            game.scene_program_revision(),
            game.scene_timeline_generation(),
        );
        assert_eq!(
            key_before.2, gen_before,
            "a non-destructive scrub must not invalidate the preview cache"
        );

        // Resuming from the scrubbed frame COMMITS a branch in place: the
        // program is unchanged, so the generation is the only term that can
        // carry the invalidation.
        game.tick(FrameTime {
            tts: tts + SUB_DT,
            dts: SUB_DT,
        });
        let key_after = (
            game.current_scene_frame(),
            game.scene_program_revision(),
            game.scene_timeline_generation(),
        );
        assert_eq!(
            key_before.1, key_after.1,
            "the program did not change, so the revision term cannot catch this"
        );
        assert_ne!(
            key_before.2, key_after.2,
            "a destructive rewind must bump the generation so the cache drops \
             its now-stale backward trail"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- Paused-inspector trace (visual-debugger PR2) -----------------------

    /// A per-second subscription whose `update` fires an `Effect.now` — one
    /// timer firing drives TWO `update`s in a frame (the message + its effect
    /// result), so the trace shows `update` count > 1. The `input` hook exists
    /// for the paused-injection test below.
    const INSPECTOR_GAME: &str = "\
        type Msg = | Tick | GotTime(t: Float)\n\
        type Model = { ticks: Float, lastTime: Float }\n\
        let init = { ticks: 0.0, lastTime: 0.0 }\n\
        let update = (m: Model, msg: Msg) =>\n\
          match msg with\n\
          | Tick => ({ m with ticks: m.ticks + 1.0 }, Effect.now((t) => GotTime(t)))\n\
          | GotTime(t) => { m with lastTime: t }\n\
        let subscriptions = (m: Model) => Sub.every(Time.seconds(1.0), Tick)\n\
        let input = (m: Model, key: Key.t, isDown: Bool) => { m with ticks: m.ticks + 100.0 }\n\
        let tick = (m: Model, dt: Float, tts: Float) => m\n\
        let draw = (m: Model, tts: Float) =>\n\
          Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";

    #[test]
    fn inspector_trace_replays_the_paused_frame_and_is_empty_while_playing() {
        let dir = std::env::temp_dir().join(format!("functor-inspector-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game.fun"), INSPECTOR_GAME).unwrap();
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());

        // Frame 1 seeds prev_tts (nothing fires on frame one); frame 2 crosses
        // the 1s boundary → the timer fires.
        game.tick(FrameTime { dts: 0.9, tts: 0.9 });
        game.tick(FrameTime { dts: 0.2, tts: 1.1 });

        // NOT paused: the cheap early-out — no replay, empty invocations, and
        // NO frame/tts (they change every frame; the LSP's idle poll dedups on
        // the doc bytes, so the unpaused doc must be byte-identical while the
        // sources are unchanged). (Also proves the recorder is only armed on
        // the paused path — `build_invocations` never runs here.)
        let playing_doc = game.inspector_trace(false);
        let playing: serde_json::Value = serde_json::from_str(&playing_doc).unwrap();
        assert_eq!(playing["paused"], serde_json::json!(false));
        assert_eq!(playing["invocations"].as_array().unwrap().len(), 0);
        assert!(!playing["sources"].as_array().unwrap().is_empty());
        assert!(playing.get("frame").is_none(), "no frame while playing");
        assert!(playing.get("tts").is_none(), "no tts while playing");
        // Byte-identical across ticks (sources unchanged) — the dedup contract.
        game.tick(FrameTime { dts: 0.1, tts: 1.2 });
        assert_eq!(game.inspector_trace(false), playing_doc);
        // Restore the frame state the paused assertions below expect (a fresh
        // last real frame at tts 1.1's shape: tick-only would differ — so
        // re-run the boundary-crossing frame).
        game.tick(FrameTime { dts: 0.7, tts: 1.9 });
        game.tick(FrameTime { dts: 0.2, tts: 2.1 });

        // PAUSED: the last real frame replays into invocations.
        let paused: serde_json::Value = serde_json::from_str(&game.inspector_trace(true)).unwrap();
        assert_eq!(paused["paused"], serde_json::json!(true));
        let invs = paused["invocations"].as_array().unwrap();
        let updates: Vec<_> = invs.iter().filter(|i| i["entry"] == "update").collect();
        assert_eq!(updates.len(), 2, "update count > 1: {invs:#?}");
        assert_eq!(updates[0]["count"], serde_json::json!(2));
        assert_eq!(updates[0]["index"], serde_json::json!(0));
        assert_eq!(
            updates[0]["provenance"],
            serde_json::json!("subscription: Tick")
        );
        assert!(updates[1]["provenance"]
            .as_str()
            .unwrap()
            .starts_with("effect result: GotTime("));
        assert_eq!(updates[0]["ghost"], serde_json::json!(false));

        // Bindings map to the entry file with LOCAL byte offsets + values.
        let bindings = updates[0]["bindings"].as_array().unwrap();
        assert!(!bindings.is_empty());
        assert!(bindings.iter().all(|b| b["file"] == "game.fun"));
        assert!(bindings
            .iter()
            .all(|b| b["start"].as_u64().is_some() && b["value"].is_string()));

        // The `tick` invocation is present with its dt provenance.
        let tick = invs.iter().find(|i| i["entry"] == "tick").unwrap();
        assert_eq!(tick["provenance"], serde_json::json!("tick dt=0.2"));

        // sources: one entry per project file, each a 64-hex sha256.
        assert_eq!(paused["sources"][0]["file"], serde_json::json!("game.fun"));
        assert_eq!(paused["sources"][0]["hash"].as_str().unwrap().len(), 64);

        // A second /trace while still paused is served from cache (identical).
        assert_eq!(game.inspector_trace(true), game.inspector_trace(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The paused-injection contract (visual-debugger PR2): input delivered
    /// while PAUSED (the debug server's `POST /input`, followed by the shell's
    /// `absorb_paused_input` call) folds into the last-frame journal — so it
    /// shows in `GET /trace` as a first-class invocation with bindings — and
    /// does NOT leak into the resume frame's journal as a phantom.
    #[test]
    fn paused_injected_input_folds_into_the_trace_not_the_resume_frame() {
        let dir =
            std::env::temp_dir().join(format!("functor-inspector-input-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game.fun"), INSPECTOR_GAME).unwrap();
        let mut game = FunctorLangGame::create(dir.join("game.fun").to_str().unwrap());

        // One real frame (no timer boundary): the last-frame journal is [tick].
        game.tick(FrameTime { dts: 0.5, tts: 0.5 });

        // Pause: prime the cached trace, then inject a key (the POST /input
        // path) and fold — exactly what the shell does while the clock is
        // paused.
        let before = game.inspector_trace(true);
        game.key_event(functor_runtime_common::Key::W as i32, true);
        game.absorb_paused_input();

        // The cache was invalidated and the injection is now a first-class
        // invocation with its bindings, appended after the frame's tick.
        let after = game.inspector_trace(true);
        assert_ne!(before, after, "cached trace must be invalidated");
        let doc: serde_json::Value = serde_json::from_str(&after).unwrap();
        let invs = doc["invocations"].as_array().unwrap();
        let input = invs
            .iter()
            .find(|i| i["entry"] == "input")
            .expect("injected input invocation");
        assert_eq!(input["provenance"], serde_json::json!("input: Key.W down"));
        assert_eq!(input["count"], serde_json::json!(1));
        assert!(!input["bindings"].as_array().unwrap().is_empty());

        // Resume (a real frame runs): the new frame's journal replaces
        // everything — no phantom input carried over from the paused injection.
        game.tick(FrameTime { dts: 0.1, tts: 0.6 });
        let resumed: serde_json::Value = serde_json::from_str(&game.inspector_trace(true)).unwrap();
        let entries: Vec<&str> = resumed["invocations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["entry"].as_str().unwrap())
            .collect();
        // Only the resume frame's own entries survive (no phantom input),
        // plus the trace-time synthesized draw pass (trace v2).
        assert_eq!(
            entries,
            vec!["tick", "draw"],
            "only the resume frame's own entries survive"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
