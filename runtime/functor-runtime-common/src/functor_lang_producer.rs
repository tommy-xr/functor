//! The shared MVU per-frame body for the Functor Lang producers (docs/time-travel.md
//! T6a). Both shells — the desktop `functor-runner` and the web/wasm runtime —
//! run the SAME game contract and per-frame orchestration; only I/O differs
//! (file-watch vs editor push, winit vs DOM input *delivery*, stderr vs the
//! browser console, native perf timing). Historically the frame body and its
//! private helpers were copy-pasted between the two `functor_lang_game.rs` producers;
//! this module owns them once so they can never drift.
//!
//! Two pieces:
//!
//! - [`Reporter`] — per-frame error reporting: dedupe a persistent message to
//!   one line (a 60fps loop must not flood the sink) and render error spans to
//!   `path:line:col`. The SINK (stderr / console) is a shell-supplied `fn`
//!   pointer and the source rendering is a [`SpanSource`], so this stays in
//!   shared code without pulling in `web_sys`.
//! - [`FrameCtx`] — a transient bundle of `&mut` borrows of the producer's
//!   per-frame state. Its methods ARE the frame body (`before_physics` /
//!   `physics_phase` / `record_frame`, or `run_frame` for all three) and the
//!   duplicated helpers (`absorb`, `pump_subscriptions`, `step_physics`,
//!   `deliver_*`). Each producer builds a `FrameCtx` from its owned fields and
//!   drives the phases; the leaf logic (`drain_effects`, `SceneRecorder`,
//!   `SteppedPhysics`) stays where it already lives.
//!
//! Input *delivery* is deliberately NOT unified (the shells queue/interleave it
//! differently); live input still funnels through [`FrameCtx::absorb`], so the
//! frame body begins at the scrub-commit and never absorbs live input itself.

use std::collections::{HashMap, HashSet, VecDeque};

pub(crate) use functor_lang::value::bounded_display;
use functor_lang::{line_col, project::SourceMap, RunError, Session, Span, Value};

use crate::asset::AssetProgress;
use crate::debug_protocol::InvariantViolation;
use crate::failure_caption::{self, Condition, FailureDetails};
use crate::frame_telemetry::{self, SimStage};
use crate::functor_lang_prelude::{
    asset_progress_value, assets_taggers, config_of, contains_effect, contains_new_effect,
    deliver_physics_events,
    drain_effects, frame_value, html_node_value, http_response_value, job_progress_taggers, needs_update,
    mic_event_value, mic_subs, net_conn_subs, net_event_value,
    perform_deferred_queries, physics_event_taggers, physics_scene_value, settings_of,
    split_model_effect, sub_messages_for_frame, take_ui_handlers, take_webview_handlers, EffectRunner, EffectTree,
    FunctorHost, NetEventKind, PrimingScope, ReplayEffects, UiHandler,
};
use crate::input::RecordedInput;
use crate::microphone::{self, MicCommand};
use crate::net::{push_conn_command, ConnCommand};
use crate::physics::{self, PhysicsEvent, SteppedPhysics};
use crate::runtime_settings::{GameConfig, GameSettings};
use crate::timetravel::{Arrival, Delivered, Entry, SceneRecorder};
use crate::{Frame, FrameTime};

// ---------------------------------------------------------------------------
// Per-role entry-point names (same-file entries).
// ---------------------------------------------------------------------------

/// Intern a resolved entry name as `&'static str`, deduped process-wide so
/// repeated hot reloads of the same role never grow the leak (the distinct
/// set is tiny: one batch of names per prefix ever seen).
fn intern(name: String) -> &'static str {
    use std::sync::{Mutex, OnceLock};
    static INTERNED: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let mut names = INTERNED
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .expect("entry-name intern table");
    if let Some(existing) = names.iter().find(|s| **s == name) {
        return existing;
    }
    let leaked: &'static str = Box::leak(name.into_boxed_str());
    names.push(leaked);
    leaked
}

/// The resolved entry-point binding names for one ROLE (same-file entries).
/// A functor.json role declared as `{ "file": "game.fun", "prefix": "server" }`
/// resolves every canonical entry binding through the prefix as camelCase —
/// `serverInit`, `serverTick`, `serverDraw`, … — so two roles can share one
/// file (and hot-reload atomically from one buffer). An empty prefix is the
/// classic unprefixed contract. Built once per load; every canonical-name
/// lookup, contract check, journal entry, and user-facing error message goes
/// through these fields — never ad-hoc string concatenation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryNames {
    pub init: &'static str,
    pub tick: &'static str,
    pub draw: &'static str,
    pub update: &'static str,
    pub input: &'static str,
    pub sampled_input: &'static str,
    pub mouse_move: &'static str,
    pub mouse_wheel: &'static str,
    pub mouse_button: &'static str,
    pub subscriptions: &'static str,
    pub physics: &'static str,
    pub sound_scape: &'static str,
    pub ui: &'static str,
    pub webview: &'static str,
    /// `invariant(model) => bool`, or `(before, after)`: a contract checked on
    /// each settled model — after every entry point's result and its effects
    /// drain, and after the physics phase folds a query answer or collision
    /// event. `before` is the model the last step ended with.
    pub invariant: &'static str,
    /// `pointingAt(model) => Option.t<string>`: what the user points at, by
    /// the game's name for it. Evaluated on demand ([`pointing_at`]).
    pub pointing_at: &'static str,
    /// The launch-time `config` value. Unlike the hooks above, a SIBLING
    /// module may supply it (and `settings`) — see [`EntryRole::resolve`].
    pub config: &'static str,
    pub settings: &'static str,
    /// `loading(progress, tts)`: the loading screen, drawn while the
    /// top-level values load. It reads nothing, so it isn't a hook.
    pub loading: &'static str,
}

impl EntryNames {
    /// The classic contract: plain `init`/`tick`/`draw`/… binding names.
    pub const UNPREFIXED: EntryNames = EntryNames {
        init: "init",
        tick: "tick",
        draw: "draw",
        update: "update",
        input: "input",
        sampled_input: "sampledInput",
        mouse_move: "mouseMove",
        mouse_wheel: "mouseWheel",
        mouse_button: "mouseButton",
        subscriptions: "subscriptions",
        physics: "physics",
        sound_scape: "soundScape",
        ui: "ui",
        webview: "webview",
        invariant: "invariant",
        pointing_at: "pointingAt",
        config: "config",
        settings: "settings",
        loading: "loading",
    };

    /// The bindings the runtime calls with the model, each frame or event
    /// (`settings` too: it's reconciled live).
    pub fn hooks(&self) -> [&'static str; 16] {
        [
            self.tick,
            self.draw,
            self.update,
            self.input,
            self.sampled_input,
            self.mouse_move,
            self.mouse_wheel,
            self.mouse_button,
            self.subscriptions,
            self.physics,
            self.sound_scape,
            self.ui,
            self.webview,
            self.invariant,
            self.pointing_at,
            self.settings,
        ]
    }

    /// The name-mapping rule: `prefix` + the Capitalized canonical base, as
    /// camelCase (`"server"` → `serverInit`, `serverSampledInput`, …). An
    /// empty prefix resolves to the unprefixed names.
    pub fn with_prefix(prefix: &str) -> EntryNames {
        if prefix.is_empty() {
            return EntryNames::UNPREFIXED;
        }
        EntryNames::map(|base| {
            let mut name = String::with_capacity(prefix.len() + base.len());
            name.push_str(prefix);
            let mut chars = base.chars();
            if let Some(first) = chars.next() {
                name.extend(first.to_uppercase());
                name.push_str(chars.as_str());
            }
            intern(name)
        })
    }

    /// The name-mapping rule for a role resolved inside an INLINE MODULE
    /// (`{ "file": "game.fun", "module": "Server" }`): every entry binding is
    /// a member of that block, so it resolves against the module's CANONICAL
    /// path — `Server.init`, `Server.tick`, … The canonical path comes from
    /// the linked project ([`EntryRole::resolve`]), never from the bare block
    /// name. Today a role's file IS its project's entry, whose blocks
    /// canonicalize bare, so `path` is one segment; taking it from the
    /// lowerer is what keeps that an implementation detail.
    pub fn in_module(path: &str) -> EntryNames {
        EntryNames::map(|base| intern(format!("{path}.{base}")))
    }

    /// Build one role's names by mapping each canonical base — the single
    /// place the entry contract is enumerated.
    fn map(n: impl Fn(&'static str) -> &'static str) -> EntryNames {
        let u = EntryNames::UNPREFIXED;
        EntryNames {
            init: n(u.init),
            tick: n(u.tick),
            draw: n(u.draw),
            update: n(u.update),
            input: n(u.input),
            sampled_input: n(u.sampled_input),
            mouse_move: n(u.mouse_move),
            mouse_wheel: n(u.mouse_wheel),
            mouse_button: n(u.mouse_button),
            subscriptions: n(u.subscriptions),
            physics: n(u.physics),
            sound_scape: n(u.sound_scape),
            ui: n(u.ui),
            webview: n(u.webview),
            invariant: n(u.invariant),
            pointing_at: n(u.pointing_at),
            config: n(u.config),
            settings: n(u.settings),
            loading: n(u.loading),
        }
    }
}

/// How a functor.json role names its entry bindings — the declaration, before
/// a project is linked. [`EntryRole::resolve`] turns it into the role's
/// [`EntryNames`] against the loaded project, so an inline-module role is
/// re-resolved on every (hot-)reload: an edit that renames or deletes the
/// block fails loudly there instead of resolving stale names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryRole {
    /// The classic contract, or a `{ "file": …, "prefix": "server" }` role:
    /// camelCase-prefixed names (an empty prefix = the plain contract).
    Prefix(String),
    /// A `{ "file": …, "module": "Server" }` role: the entry bindings are
    /// members of that inline `module` block in the role's own file.
    Module(String),
}

impl EntryRole {
    /// The role a config/flag/boot-config PAIR declares. Every carrier of a
    /// same-file role transports it as two strings — functor.json's
    /// `module`/`prefix` keys, the runtime's `--entry-module`/`--entry-prefix`
    /// flags, the web page's `__functorLangEntryModule`/`…Prefix` globals — so
    /// the "a non-empty module wins, else the prefix (empty = the plain
    /// contract)" rule lives here once rather than at each seam. The declaring
    /// layers refuse both at once; this resolves the pair regardless.
    pub fn from_parts(module: &str, prefix: &str) -> EntryRole {
        if module.is_empty() {
            EntryRole::Prefix(prefix.to_string())
        } else {
            EntryRole::Module(module.to_string())
        }
    }

    /// Is `prefix` spellable as a binding prefix? It concatenates into binding
    /// NAMES (`server` → `serverInit`), so it must itself be an identifier;
    /// empty is the plain contract. Every carrier of a role — functor.json,
    /// the page's boot config, the device push query — validates with THIS,
    /// so no seam accepts a name another would refuse.
    pub fn is_valid_prefix(prefix: &str) -> bool {
        let mut chars = prefix.chars();
        match chars.next() {
            None => true,
            Some(first) => {
                (first.is_ascii_alphabetic() || first == '_')
                    && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            }
        }
    }

    /// Is `module` spellable as an inline module name? It names a
    /// `module Server { … }` block, which the parser only accepts
    /// Capitalized; empty means no module form is declared.
    pub fn is_valid_module(module: &str) -> bool {
        let mut chars = module.chars();
        match chars.next() {
            None => true,
            Some(first) => {
                first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            }
        }
    }

    /// Resolve this role's binding names against the linked `project` whose
    /// entry is the role's file. An inline-module role names a block of THAT
    /// file; an unknown name is an error listing the blocks it does declare.
    ///
    /// `config` and `settings` then fall back to a SIBLING file module when
    /// the role defines neither, so an `adapter.fun` can supply them for an
    /// unmodified game.
    pub fn resolve(
        &self,
        path: &str,
        project: &functor_lang::project::Project,
    ) -> Result<EntryNames, String> {
        let mut names = self.resolve_role(path, project)?;
        names.config =
            sibling_supplied(path, project, names.config, EntryNames::UNPREFIXED.config)?;
        names.settings =
            sibling_supplied(path, project, names.settings, EntryNames::UNPREFIXED.settings)?;
        Ok(names)
    }

    fn resolve_role(
        &self,
        path: &str,
        project: &functor_lang::project::Project,
    ) -> Result<EntryNames, String> {
        match self {
            EntryRole::Prefix(prefix) => Ok(EntryNames::with_prefix(prefix)),
            EntryRole::Module(name) => {
                let in_entry = || {
                    project
                        .inline_modules
                        .iter()
                        .filter(|module| module.file == project.entry)
                };
                match in_entry().find(|module| &module.name == name) {
                    // The canonical path, not the bare block name: that is
                    // what the lowerer keyed the block's members by.
                    Some(module) => Ok(EntryNames::in_module(&module.path)),
                    None => {
                        let declared: Vec<&str> =
                            in_entry().map(|module| module.name.as_str()).collect();
                        let known = if declared.is_empty() {
                            "it declares no inline modules".to_string()
                        } else {
                            format!("it declares: {}", declared.join(", "))
                        };
                        Err(format!(
                            "{path} has no inline `module {name} {{ … }}` for this entry role — \
{known}"
                        ))
                    }
                }
            }
        }
    }
}

/// `own` if the program defines it, else the one sibling FILE module's
/// top-level `base` (`Adapter.settings`), skipping other program roots. Two
/// siblings defining it is ambiguous, so it is an error naming both; none
/// leaves `own` (absent). A load only evaluates what the program reaches, so
/// `functor_lang::project`'s roots name these hooks by the same rule.
fn sibling_supplied(
    path: &str,
    project: &functor_lang::project::Project,
    own: &'static str,
    base: &str,
) -> Result<&'static str, String> {
    let defined = |name: &str| project.module.defs.iter().any(|def| def.name == name);
    if defined(own) {
        return Ok(own);
    }
    let mut found: Vec<(String, String)> = project
        .sources
        .files()
        .iter()
        .filter(|file| !file.path.to_string_lossy().starts_with('<'))
        // Another program root (a multi-entry project's other role, which
        // defines its own `init`) is not an adapter for this one.
        .filter(|file| file.module != project.entry && !defined(&format!("{}.init", file.module)))
        .filter_map(|file| {
            let name = format!("{}.{base}", file.module);
            let file_name = file.path.file_name()?.to_string_lossy().into_owned();
            defined(&name).then_some((name, file_name))
        })
        .collect();
    match found.len() {
        0 => Ok(own),
        1 => Ok(intern(found.remove(0).0)),
        _ => {
            let files: Vec<&str> = found.iter().map(|(_, file)| file.as_str()).collect();
            Err(format!(
                "{path}: `{base}` is defined by several sibling modules ({}) — keep one, or \
define `{own}` in the entry to choose",
                files.join(", ")
            ))
        }
    }
}

/// A load-time-validated game contract: the role's `init` value plus which
/// optional entry points the program defines. One shared implementation for
/// the desktop and embedded producers' load paths AND the CLI's `build`
/// gate, so the rules — and their teaching errors, which name the role's
/// RESOLVED bindings (`serverTick`, never `tick`) — cannot drift.
pub struct GameContract {
    pub init: Value,
    pub has_input: bool,
    pub has_sampled_input: bool,
    pub has_mouse_move: bool,
    pub has_mouse_wheel: bool,
    pub has_mouse_button: bool,
    pub has_subscriptions: bool,
    pub has_physics: bool,
    pub has_soundscape: bool,
    pub has_ui: bool,
    pub has_webview: bool,
    /// The `config` value, if the program defines one.
    pub config: Option<GameConfig>,
    /// `settings(init)`, if the program defines the hook — evaluated at load
    /// so a misplaced knob fails here, not on the first frame.
    pub settings: Option<GameSettings>,
}

/// Contract-validate a loaded session against a role's entry names. The
/// producer contract is knowable at load — fail here, not once per frame:
/// `init` must be a model VALUE, `tick`/`draw` functions of the right arity,
/// and each OPTIONAL entry point, when present, must honor its shape.
pub fn validate_contract(
    path: &str,
    session: &Session,
    names: &EntryNames,
) -> Result<GameContract, String> {
    let init = session
        .global(names.init)
        .ok_or_else(|| format!("{path} has no top-level `let {} = …`", names.init))?;
    if matches!(
        init,
        Value::Closure(_) | Value::Builtin(_) | Value::HostFn(_)
    ) {
        return Err(format!(
            "{path}: `{}` must be a model value, not a function",
            names.init
        ));
    }
    if contains_effect(&init) {
        return Err(format!(
            "{path}: `{}` contains an Effect value — Effects are commands, not data; \
return them beside the model as `(model, effect)`",
            names.init
        ));
    }
    require_function(path, session, names.tick, 3)?;
    // `draw(model, tts)`, or `draw(model, tts, alpha)` to interpolate.
    match session.global(names.draw) {
        Some(Value::Closure(c)) if c.params.len() != 2 && c.params.len() != 3 => {
            return Err(format!(
                "{path}: `{}` must take 2 parameters `(model, tts)` or 3 `(model, tts, alpha)`, takes {}",
                names.draw,
                c.params.len()
            ))
        }
        Some(Value::Closure(_)) => {}
        _ => require_function(path, session, names.draw, 2)?,
    }
    // `input` is optional (many games are non-interactive), but when
    // present it must honor the contract: (model, key, isDown) => model.
    let has_input = session.global(names.input).is_some();
    if has_input {
        require_function(path, session, names.input, 3)?;
    }
    let has_sampled_input = session.global(names.sampled_input).is_some();
    if has_sampled_input {
        require_function(path, session, names.sampled_input, 2)?;
    }
    // Same deal for the mouse: `mouseMove(model, x, y)` in logical shell coordinates,
    // `mouseWheel(model, delta)`.
    let has_mouse_move = session.global(names.mouse_move).is_some();
    if has_mouse_move {
        require_function(path, session, names.mouse_move, 3)?;
    }
    let has_mouse_wheel = session.global(names.mouse_wheel).is_some();
    if has_mouse_wheel {
        require_function(path, session, names.mouse_wheel, 2)?;
    }
    // `mouseButton(model, button, isDown)` — the `input` twin for the pointer.
    let has_mouse_button = session.global(names.mouse_button).is_some();
    if has_mouse_button {
        require_function(path, session, names.mouse_button, 3)?;
    }
    // The MVU pair: `subscriptions(model)` declares timers whose fired
    // messages fold through `update(model, msg)` — so subscriptions
    // without an update have nowhere to deliver.
    let has_subscriptions = session.global(names.subscriptions).is_some();
    if has_subscriptions {
        require_function(path, session, names.subscriptions, 1)?;
        if session.global(names.update).is_none() {
            return Err(format!(
                "{path}: `{}` produces messages but there is no \
`let {} = (model, msg) => …` to receive them",
                names.subscriptions, names.update
            ));
        }
    }
    if session.global(names.update).is_some() {
        require_function(path, session, names.update, 2)?;
    }
    // Optional physics: `physics(model) => Physics.scene(…)` declares the
    // bodies that should exist; the host reconciles + fixed-steps the
    // world after each tick (docs/physics.md).
    let has_physics = session.global(names.physics).is_some();
    if has_physics {
        require_function(path, session, names.physics, 1)?;
    }
    // Optional soundscape: `soundScape(model)` returns an AudioScene (the
    // continuous, reconciled half of audio). No `update` requirement — the
    // scene is reconciled by the shell, not folded back as a message.
    let has_soundscape = session.global(names.sound_scape).is_some();
    if has_soundscape {
        require_function(path, session, names.sound_scape, 1)?;
    }
    // Optional HUD: `ui(model)` returns a View (Ui.text / Ui.column /
    // Ui.panel), lowered to the shared text overlay.
    let has_ui = session.global(names.ui).is_some();
    if has_ui {
        require_function(path, session, names.ui, 1)?;
    }
    // Optional webview: `webview(model)` returns an Html node (Html.div /
    // Html.text / …), rendered by shells that have an HTML overlay.
    let has_webview = session.global(names.webview).is_some();
    if has_webview {
        require_function(path, session, names.webview, 1)?;
    }
    // Optional contract: `invariant(model) => bool` or `(before, after)`,
    // checked after each model write (see `FrameCtx::check_invariant`).
    match session.global(names.invariant) {
        None => {}
        Some(Value::Closure(c)) if c.params.len() == 1 || c.params.len() == 2 => {}
        Some(Value::Closure(c)) => {
            return Err(format!(
                "{path}: `{}` must take 1 parameter `(model)` or 2 `(before, after)`, takes {}",
                names.invariant,
                c.params.len()
            ))
        }
        Some(_) => require_function(path, session, names.invariant, 1)?,
    }
    // Optional `pointingAt(model) => Option.t<string>`. Its answer on `init`
    // checks the type here; one that raises is left to the on-demand reads,
    // which answer `None` (a pointer `init` can't aim yet).
    if session.global(names.pointing_at).is_some() {
        require_function(path, session, names.pointing_at, 1)?;
        if let Ok(value) = session.call(names.pointing_at, vec![init.clone()], &mut FunctorHost) {
            pointing_at_of(&value)
                .ok_or_else(|| format!("{path}: {}", pointing_at_type_error(names, &value)))?;
        }
    }
    // Optional launch config: a plain `Config.t` value, like `init`.
    let config = match session.global(names.config) {
        None => None,
        Some(value) => Some(config_of(&value).ok_or_else(|| {
            format!(
                "{path}: `{0}` must be a Config value (Config.create() |> Config.xr(…)), got {1} \
— if `{0}` is not meant as the game's launch config, rename it",
                names.config,
                value.kind_name()
            )
        })?),
    };
    // Optional live settings: `settings(model) => Settings.t`, reconciled by
    // the shell on change. Its `init` projection is checked here.
    let settings = match session.global(names.settings) {
        None => None,
        Some(_) => {
            require_function(path, session, names.settings, 1).map_err(|e| {
                format!(
                    "{e} — if `{}` is not meant as the game's settings hook, rename it",
                    names.settings
                )
            })?;
            let value = session
                .call(names.settings, vec![init.clone()], &mut FunctorHost)
                .map_err(|e| format!("{path}: `{}` on init: {}", names.settings, e.message))?;
            Some(settings_of(&value).ok_or_else(|| {
                format!(
                    "{path}: `{}` must return a Settings value (Settings.create() |> …), got {}",
                    names.settings,
                    value.kind_name()
                )
            })?)
        }
    };
    Ok(GameContract {
        init,
        has_input,
        has_sampled_input,
        has_mouse_move,
        has_mouse_wheel,
        has_mouse_button,
        has_subscriptions,
        has_physics,
        has_soundscape,
        has_ui,
        has_webview,
        config,
        settings,
    })
}

/// A reload status line's reuse count, over the project's own files (bundled
/// modules carry `<stdlib>`/`<prelude>` paths): `reused 41 of 47 bindings; `.
pub fn reused_status(reuse: &functor_lang::reuse::ReuseStats, sources: &SourceMap) -> String {
    let (reused, values) = reuse_counts(reuse, sources);
    format!("reused {reused} of {values} bindings; ")
}

/// `(reused, values)` over the project's own files (see [`reused_status`]).
pub fn reuse_counts(
    reuse: &functor_lang::reuse::ReuseStats,
    sources: &SourceMap,
) -> (usize, usize) {
    reuse.count(|span| {
        !sources
            .file_at(span.start)
            .path
            .to_string_lossy()
            .starts_with('<')
    })
}

/// The producer side of the `config` value and `settings(model)` hook, one
/// implementation for every producer. `config` is fixed at load; `settings`
/// is re-evaluated each frame and keeps its last good value on error.
#[derive(Default)]
pub struct ShellOptions {
    config: Option<GameConfig>,
    /// `Some` exactly while the program defines the `settings` hook.
    settings: Option<GameSettings>,
}

impl ShellOptions {
    /// A fresh load: the contract's `config` and `settings(init)`.
    pub fn new(contract_config: Option<GameConfig>, contract_settings: Option<GameSettings>) -> Self {
        ShellOptions {
            config: contract_config,
            settings: contract_settings,
        }
    }

    /// A hot reload. The running session keeps its launch `config` (the shell
    /// already applied it), so an edit that changes it only warns; the
    /// `settings` hook may appear or disappear.
    pub fn reload(
        &mut self,
        config: Option<GameConfig>,
        settings: Option<GameSettings>,
        reporter: &mut Reporter,
    ) {
        if config != self.config {
            reporter.report_keyed(
                "config",
                "[functor-lang] `config` changed — restart to apply (the running session keeps \
its launch config)"
                    .to_string(),
            );
        }
        // Keep the live value until the next evaluation; drop it with the hook.
        self.settings = settings.map(|fresh| self.settings.take().unwrap_or(fresh));
    }

    /// Re-evaluate `settings(model)` (the shell applies it on change). A
    /// failure keeps the last good value and logs, rate-limited.
    pub fn evaluate(
        &mut self,
        session: &Session,
        names: &EntryNames,
        model: &Value,
        reporter: &mut Reporter,
    ) {
        if self.settings.is_none() {
            return;
        }
        match session.call(names.settings, vec![model.clone()], &mut FunctorHost) {
            // Its own dedupe channel, so a persistent error here and one in
            // `draw` don't alternate and re-print every frame.
            Ok(value) => match settings_of(&value) {
                Some(settings) => {
                    if let Some(warning) = stream_depth_warning(self.config, &settings) {
                        reporter.report_keyed("settings.streamDepth", warning.to_string());
                    }
                    if let Some(warning) = stream_camera_warning(self.config, &settings) {
                        reporter.report_keyed("settings.streamCamera", warning.to_string());
                    }
                    self.settings = Some(settings)
                }
                None => reporter.report_keyed(
                    "settings",
                    format!(
                        "[functor-lang] {} must return a Settings value (Settings.create() |> …), got {}",
                        names.settings,
                        value.kind_name()
                    ),
                ),
            },
            Err(err) => {
                let at = reporter.record_error(names.settings, &err);
                let (key, line) = gated_error(names.settings, &at, &err.message);
                reporter.log_gated(&key, &line);
            }
        }
    }

    pub fn config(&self) -> Option<GameConfig> {
        self.config
    }

    pub fn settings(&self) -> Option<GameSettings> {
        self.settings.clone()
    }
}

/// Why `settings`' `Xr.streamDepth` streams nothing here, if it does not.
fn stream_depth_warning(config: Option<GameConfig>, settings: &GameSettings) -> Option<&'static str> {
    settings.xr.stream_depth.as_ref()?;
    if cfg!(target_arch = "wasm32") {
        Some("[functor-lang] Xr.streamDepth is not supported on web; nothing streams")
    } else if !crate::runtime_settings::scene_requested(config) {
        Some(
            "[functor-lang] Xr.streamDepth streams the environment depth — add `Xr.scene(true)` \
to `config`; nothing streams without it",
        )
    } else {
        None
    }
}

/// Why `settings`' `Xr.streamCamera` streams nothing here, if it does not.
fn stream_camera_warning(config: Option<GameConfig>, settings: &GameSettings) -> Option<&'static str> {
    settings.xr.stream_camera.as_ref()?;
    if cfg!(target_arch = "wasm32") {
        Some("[functor-lang] Xr.streamCamera is not supported on web; nothing streams")
    } else if !crate::runtime_settings::passthrough_requested(config) {
        Some(
            "[functor-lang] Xr.streamCamera streams the passthrough camera — add \
`Xr.passthrough(true)` to `config`; nothing streams without it",
        )
    } else {
        None
    }
}

/// Most bytes of a `pointingAt` answer, so `/state.pointing_at` holds what
/// a voice capsule keeps (`functor_device_link::voice::MAX_POINTING_AT`).
pub const MAX_POINTING_AT: usize = 256;

/// The `pointingAt` hook's answer: what the user points at, by the game's name
/// for it (`"panel:tasks"`), cut to [`MAX_POINTING_AT`] bytes. Evaluated on
/// demand — a voice capsule, a `/state` read — never per frame. `None` when
/// the game defines no hook, it answers `None`, or it fails; a failure is a
/// step error at `frame` (the frame shown) that fails no step.
pub fn pointing_at(
    session: &Session,
    names: &EntryNames,
    model: &Value,
    frame: u64,
    reporter: &mut Reporter,
) -> Option<String> {
    session.global(names.pointing_at)?;
    let stage = names.pointing_at;
    match session.call(stage, vec![model.clone()], &mut FunctorHost) {
        Ok(value) => match pointing_at_of(&value) {
            Some(answer) => answer.map(|mut name| {
                name.truncate(name.floor_char_boundary(MAX_POINTING_AT));
                name
            }),
            None => {
                let message = pointing_at_type_error(names, &value);
                reporter.aside_error(stage, None, &message, frame);
                None
            }
        },
        Err(err) => {
            reporter.aside_error(stage, Some(err.span), &err.message, frame);
            None
        }
    }
}

/// `Some(answer)` when `value` is an `Option.t<string>`.
fn pointing_at_of(value: &Value) -> Option<Option<String>> {
    match value {
        Value::Variant { ctor, args } => match (ctor.as_ref(), args.as_slice()) {
            ("Option.None", []) => Some(None),
            ("Option.Some", [Value::String(name)]) => Some(Some(name.to_string())),
            _ => None,
        },
        _ => None,
    }
}

fn pointing_at_type_error(names: &EntryNames, value: &Value) -> String {
    format!(
        "`{}` must return an Option.t<string> (Option.Some(\"panel:tasks\") or Option.None), got {}",
        names.pointing_at,
        bounded_display(value, 80)
    )
}

/// `draw`'s arguments: `(model, tts)`, plus the presentation sub-step `alpha`
/// when `draw` declares a third parameter. Auxiliary draws (inspector,
/// time-travel trails) pass 0 — they render step-aligned models.
pub fn draw_args(session: &Session, draw: &str, model: Value, tts: f64, alpha: f32) -> Vec<Value> {
    match session.global(draw) {
        Some(Value::Closure(c)) if c.params.len() == 3 => {
            vec![model, Value::Number(tts), Value::Number(alpha as f64)]
        }
        _ => vec![model, Value::Number(tts)],
    }
}

/// `name` must be a function of `arity` params — a contract violation is
/// reportable at load, and the alternative is one error per frame, forever.
fn require_function(path: &str, session: &Session, name: &str, arity: usize) -> Result<(), String> {
    match session.global(name) {
        Some(Value::Closure(closure)) if closure.params.len() == arity => Ok(()),
        Some(Value::Closure(closure)) => Err(format!(
            "{path}: `{name}` must take {arity} parameter(s), takes {}",
            closure.params.len()
        )),
        Some(other) => Err(format!(
            "{path}: `{name}` must be a function, got {}",
            other.kind_name()
        )),
        None => Err(format!("{path} has no top-level `let {name} = …`")),
    }
}

// ---------------------------------------------------------------------------
// The paused-inspector replay journal (visual-debugger PR2).
//
// During normal play the producer records nothing and renders no Display text —
// the hard perf requirement. Instead each model-updating entry-point call site
// pushes a cheap `(entry, Rc-cloned args, provenance tag)` into a thread-local
// journal. On pause the desktop producer replays each journaled call through
// `Session::call_recorded` (the PR1 recorder) to build the trace; entry points
// are pure functions of their args (the input model is `args[0]`), so replay is
// exact and — effects being plain data that only the drain performs — free of
// side effects.
//
// A THREAD-LOCAL sink (rather than a `FrameCtx` field) keeps this off the web
// producer entirely (it never arms it → the pushes are a `None` check) and off
// the shared effect machinery's signatures. The dry-run forward-step pauses it
// ([`JournalPause`]) so `ghost_frames` calls are never journaled.
// ---------------------------------------------------------------------------

/// One journaled model-updating call: the entry name, its Rc-cloned args, and a
/// lightweight provenance tag. The provenance STRING (the wire vocabulary) is
/// derived from the tag + args only at trace-build time — never during play, so
/// journaling renders no Display text.
#[derive(Clone)]
pub struct JournalEntry {
    /// The entry-point name — `tick` | `input` | `mouseMove` | `mouseWheel` |
    /// `update` (the wire contract's `entry`).
    pub entry: &'static str,
    /// The call's arguments (Rc-cloned). `args[0]` is the input model; for a
    /// message-bearing call `args[1]` is the message.
    pub args: Vec<Value>,
    pub provenance: Provenance,
}

/// Why a model-updating call ran — the source that drove it. Rendered to the
/// wire provenance string by [`Provenance::render`].
#[derive(Clone, Copy)]
pub enum Provenance {
    Tick,
    Input,
    SampledInput,
    MouseMove,
    MouseWheel,
    MouseButton,
    Subscription,
    EffectResult,
    PhysicsQuery,
    Collision,
    NetEvent,
    MicEvent,
    HttpResponse,
    AudioFinished,
    /// A `preloadThen` load settled (loaded or failed) — the shell's preload
    /// driver reported it.
    PreloadSettled,
    /// A job's result (`File.load`) arrived from the pool.
    JobResult,
    UiEvent,
    /// The frame's pure render pass — never journaled during play; the trace
    /// builder synthesizes one draw invocation against the frozen model.
    Draw,
}

impl Provenance {
    /// The wire provenance string, from the tag + the call's args. The
    /// message-bearing variants render `args[1]` (the message); `tick` renders
    /// its `dt` (`args[1]`); `input` reads the key name (`args[1]`, unquoted)
    /// and the down flag (`args[2]`). Built here at trace time, not during play.
    pub fn render(&self, args: &[Value]) -> String {
        let msg = || args.get(1).map(|v| v.to_string()).unwrap_or_default();
        match self {
            // `dt` is f32-sourced (the protocol's FrameTime), so render it at
            // f32 precision — the f64 Value would show cast noise (…0.2000000029).
            Provenance::Tick => {
                let dt = match args.get(1) {
                    Some(Value::Number(n)) => (*n as f32).to_string(),
                    _ => String::new(),
                };
                format!("tick dt={dt}")
            }
            Provenance::Input => {
                let key = match args.get(1) {
                    // The `Key.*` variant the producers deliver (displays as
                    // its canonical tag, `Key.W`).
                    Some(v @ Value::Variant { .. }) => v.to_string(),
                    _ => String::new(),
                };
                let dir = match args.get(2) {
                    Some(Value::Bool(false)) => "up",
                    _ => "down",
                };
                format!("input: {key} {dir}")
            }
            Provenance::SampledInput => "sampled input".to_string(),
            Provenance::MouseMove => "mouseMove".to_string(),
            Provenance::MouseWheel => "mouseWheel".to_string(),
            // Same shape as `input`: the `Mouse.*` variant plus the edge, so a
            // click is as readable in the trace as a keypress.
            Provenance::MouseButton => {
                let button = match args.get(1) {
                    Some(v @ Value::Variant { .. }) => v.to_string(),
                    _ => String::new(),
                };
                let dir = match args.get(2) {
                    Some(Value::Bool(false)) => "up",
                    _ => "down",
                };
                format!("mouseButton: {button} {dir}")
            }
            Provenance::Subscription => format!("subscription: {}", msg()),
            Provenance::EffectResult => format!("effect result: {}", msg()),
            Provenance::PhysicsQuery => format!("physics query: {}", msg()),
            Provenance::Collision => format!("collision: {}", msg()),
            Provenance::NetEvent => format!("net event: {}", msg()),
            Provenance::MicEvent => format!("mic event: {}", msg()),
            Provenance::HttpResponse => format!("http response: {}", msg()),
            Provenance::AudioFinished => format!("audio finished: {}", msg()),
            Provenance::PreloadSettled => format!("preload settled: {}", msg()),
            Provenance::JobResult => format!("job result: {}", msg()),
            Provenance::UiEvent => format!("ui event: {}", msg()),
            Provenance::Draw => "draw".to_string(),
        }
    }
}

thread_local! {
    /// The current frame's journal, `Some` only while the desktop producer is
    /// driving live frames (armed once in `FunctorLangGame::create`). `None`
    /// everywhere else — the web producer, the dry-run forward-step, tests —
    /// so [`journal_push`] is a cheap `None` check with zero allocation.
    static JOURNAL: std::cell::RefCell<Option<Vec<JournalEntry>>> =
        const { std::cell::RefCell::new(None) };
}

/// Push a journal entry if journaling is armed on this thread — otherwise a
/// no-op (one thread-local borrow). Called at every model-updating entry-point
/// call site; `args` is cloned (Rc-shared, cheap).
pub fn journal_push(entry: &'static str, args: &[Value], provenance: Provenance) {
    JOURNAL.with(|j| {
        if let Some(v) = j.borrow_mut().as_mut() {
            v.push(JournalEntry {
                entry,
                args: args.to_vec(),
                provenance,
            });
        }
    });
}

/// Arm journaling for this thread (idempotent). The desktop producer calls this
/// once at startup; the web producer never does, so its shared frame body pays
/// only the `None` check.
pub fn journal_arm() {
    JOURNAL.with(|j| {
        let mut b = j.borrow_mut();
        if b.is_none() {
            *b = Some(Vec::new());
        }
    });
}

/// Swap out the current frame's collected entries, leaving a fresh empty
/// journal armed — called at the end of each real frame (`tick`). `None` when
/// journaling isn't armed (web / tests).
pub fn journal_swap() -> Option<Vec<JournalEntry>> {
    JOURNAL.with(|j| {
        j.borrow_mut()
            .as_mut()
            .map(|v| std::mem::replace(v, Vec::new()))
    })
}

/// Disarm journaling on this thread, dropping any collected entries — for tests
/// that armed it (so a reused test thread starts clean).
pub fn journal_disarm() {
    JOURNAL.with(|j| *j.borrow_mut() = None);
}

/// RAII guard that PAUSES journaling for its lifetime: takes the current
/// journal out (leaving `None`, so nested pushes no-op) and restores it on
/// drop. Wraps the dry-run forward-step so its forward-projection calls
/// never land in the journal, even on an unwind from stepped game code.
struct JournalPause(Option<Vec<JournalEntry>>);

impl JournalPause {
    fn enter() -> JournalPause {
        JournalPause(JOURNAL.with(|j| j.borrow_mut().take()))
    }
}

impl Drop for JournalPause {
    fn drop(&mut self) {
        JOURNAL.with(|j| *j.borrow_mut() = self.0.take());
    }
}

/// Where a producer resolves per-frame error spans to `path:line:col: message`.
/// The two shells hold their source differently (a multi-file project map on
/// desktop; the single fetched entry source on web), so this captures both.
pub enum SpanSource {
    /// Desktop: a whole-project source map (multi-file, project-wide spans).
    Project(SourceMap),
    /// Web: the single fetched entry source plus its label path.
    Single { src: String, path: String },
}

impl SpanSource {
    pub fn project(&self) -> Option<&SourceMap> {
        match self {
            SpanSource::Project(map) => Some(map),
            SpanSource::Single { .. } => None,
        }
    }

    /// The source `span` covers.
    fn text(&self, span: Span) -> Option<&str> {
        let (src, base) = match self {
            SpanSource::Project(map) => {
                let file = map.file_at(span.start);
                (&file.src, file.base)
            }
            SpanSource::Single { src, .. } => (src, 0),
        };
        src.get(span.start.checked_sub(base)?..span.end.checked_sub(base)?)
    }

    /// `path:line:col`.
    fn position(&self, span: Span) -> String {
        match self {
            SpanSource::Project(map) => {
                let (file, line, col) = map.resolve(span.start);
                format!("{}:{line}:{col}", file.path.display())
            }
            SpanSource::Single { src, path } => {
                let (line, col) = line_col(src, span.start);
                format!("{path}:{line}:{col}")
            }
        }
    }
}

/// The [`Reporter`] channel a violated `invariant` reports on.
const INVARIANT_CHANNEL: &str = "invariant";

/// Ends the report of a failure no step or input caused.
pub(crate) const EXPOSED: &str = " (exposed by an edit, not a step)";

/// How much of a violating model the report prints.
const INVARIANT_MODEL_CHARS: usize = 400;

/// Per-frame error reporting, shared by both producers. Dedupes a persistent
/// message to one line and renders `RunError` spans to source positions. The
/// output SINK differs per shell (stderr vs the browser console) — supplied as
/// a plain `fn` pointer at construction — as does the source rendering
/// ([`SpanSource`]).
pub struct Reporter {
    last_error: Option<String>,
    /// Per-CHANNEL dedupe slots ([`Reporter::report_keyed`]) for a persistent
    /// condition that co-occurs with other errors — the single `last_error`
    /// slot only suppresses a repeat of the message that printed LAST, so two
    /// persistent messages alternating would both re-emit every frame.
    keyed: HashMap<&'static str, String>,
    /// Per-frame errors for `/state.errors` and the shells' error card.
    errors: crate::step_errors::ErrorLog,
    /// Rate-limits per-frame error lines, which alternate when several entry
    /// points fail each frame.
    gate: crate::step_errors::LogGate,
    source: SpanSource,
    emit: fn(&str),
    /// An `invariant` failure observed on the live model and not yet given a
    /// frame: the step that records it, or the frame's end, settles it.
    invariant_pending: Option<InvariantReport>,
    /// The latest settled failure (`/state.invariant`), and its kind.
    invariant: Option<(InvariantViolation, bool)>,
    /// The part of the hook the latest settled failure found false.
    invariant_condition: Option<Condition>,
    /// The settled failure was given the frame shown at a frame's end, and
    /// no step has recorded since: a seek drops it with the input behind it.
    invariant_unrecorded: bool,
    /// Settled failures since construction, never reset: a shell pauses when
    /// it rises ([`crate::GameClock::pause_on_invariant`]).
    invariant_failures: u64,
    /// While [`INVARIANT_CHANNEL`] is held: whether by a broken model
    /// (`false`), not an erroring or non-bool hook.
    invariant_held_broken: bool,
    /// An edit since the last step made the live model fail: another frame that
    /// fails unreported does so by that edit too.
    invariant_edited: bool,
    /// Such a failure holds [`INVARIANT_CHANNEL`], for the next step to report
    /// ([`FrameCtx::report_exposed`]).
    invariant_exposed: bool,
    /// The live model's failure already reported, whatever the rule is now:
    /// [`FrameCtx::failing_alone`] then.
    invariant_told: Option<bool>,
    /// The latest models with one, for a seek, a rewind or a recompute that
    /// brings one back.
    invariant_told_of: VecDeque<(Value, bool)>,
}

/// An observed `invariant` failure: its report, and whether the model failed
/// it (`false`) rather than the hook erroring or returning a non-bool.
struct InvariantReport {
    message: String,
    broken_model: bool,
    condition: Option<Condition>,
}

impl Reporter {
    pub fn new(source: SpanSource, emit: fn(&str)) -> Reporter {
        Reporter {
            last_error: None,
            keyed: HashMap::new(),
            errors: Default::default(),
            gate: Default::default(),
            source,
            emit,
            invariant_pending: None,
            invariant: None,
            invariant_condition: None,
            invariant_unrecorded: false,
            invariant_failures: 0,
            invariant_held_broken: false,
            invariant_edited: false,
            invariant_exposed: false,
            invariant_told: None,
            invariant_told_of: VecDeque::new(),
        }
    }

    /// Swap the source rendered against — a hot reload / push replaced it.
    pub fn set_source(&mut self, source: SpanSource) {
        self.source = source;
    }

    pub fn source(&self) -> &SpanSource {
        &self.source
    }

    /// Clear the dedupe slots: a reload starts a fresh error stream. The
    /// invariant's stays, with its record: the model survives a hot reload, so
    /// a still-broken one is the same failure, not a new one to pause on.
    pub fn reset(&mut self) {
        self.last_error = None;
        self.keyed.retain(|channel, _| *channel == INVARIANT_CHANNEL);
        self.errors.reset();
        self.gate.reset();
    }

    /// A step begins ([`crate::step_errors::ErrorLog::begin_step`]).
    pub fn begin_step(&mut self, frame: u64) {
        self.errors.begin_step(frame);
    }

    /// The step is done ([`crate::step_errors::ErrorLog::end_step`]).
    pub fn end_step(&mut self, recorded: bool) {
        self.errors.end_step(recorded);
    }

    /// A seek or rewind landed ([`crate::step_errors::ErrorLog::show_frame`]).
    pub fn show_frame(&mut self, frame: u64) {
        self.errors.show_frame(frame);
    }

    /// The program's per-frame errors.
    pub fn errors(&self) -> &crate::step_errors::ErrorLog {
        &self.errors
    }

    /// The program just swapped in came from a file watch or a load, not a push
    /// ([`crate::step_errors::ErrorLog::note_untracked`]).
    pub fn note_untracked(&mut self) {
        self.errors.note_untracked();
    }

    /// A new program (a project load): its invariant starts unreported.
    pub fn forget_invariant(&mut self) {
        self.keyed.remove(INVARIANT_CHANNEL);
        self.invariant_pending = None;
        self.invariant = None;
        self.invariant_unrecorded = false;
        self.invariant_edited = false;
        self.invariant_exposed = false;
        self.invariant_told = None;
        self.invariant_told_of.clear();
    }

    /// A hot reload kept the model. A still-broken one is the same failure
    /// only if the new program still has the hook and the model failed it:
    /// a report of an erroring hook, which the edit may have fixed, goes, and
    /// a deleted hook reports nothing.
    pub fn invariant_reloaded(&mut self, has_invariant: bool) {
        if !has_invariant {
            // Restoring the hook doesn't report the same failure again.
            let told = (self.invariant_told, std::mem::take(&mut self.invariant_told_of));
            self.forget_invariant();
            (self.invariant_told, self.invariant_told_of) = told;
            return;
        }
        if self.invariant_pending.as_ref().is_some_and(|r| !r.broken_model) {
            self.invariant_pending = None;
        }
        if self.invariant.as_ref().is_some_and(|(_, broken)| !broken) {
            self.invariant = None;
        }
        if self.reporting(INVARIANT_CHANNEL) && !self.invariant_held_broken {
            self.keyed.remove(INVARIANT_CHANNEL);
        }
    }

    /// Hold [`INVARIANT_CHANNEL`] (`Some(broken_model)`) or release it, without
    /// reporting: the verdict on a model the channel never checked.
    fn hold_invariant(&mut self, held: Option<bool>) {
        match held {
            Some(broken) => {
                self.keyed.entry(INVARIANT_CHANNEL).or_default();
                self.invariant_held_broken = broken;
            }
            None => self.clear(INVARIANT_CHANNEL),
        }
    }

    /// Give a pending failure the frame a recorded step stores it as, as
    /// `/state` numbers it, and count it.
    pub fn settle_invariant(&mut self, frame: u64) {
        self.settle_invariant_as(frame, true);
    }

    fn settle_invariant_as(&mut self, frame: u64, recorded: bool) {
        self.invariant_unrecorded = !recorded;
        if let Some(report) = self.invariant_pending.take() {
            let violation = InvariantViolation { frame, recorded, message: report.message, gif: None };
            self.invariant = Some((violation, report.broken_model));
            self.invariant_condition = report.condition;
            self.invariant_failures += 1;
        }
    }

    /// A frame's end: a pending failure no step recorded names the frame
    /// shown. Not while scrubbed: a seek discards it, a resume records it.
    pub fn settle_invariant_shown(&mut self, recorder: &SceneRecorder) {
        if recorder.is_scrubbed() || self.invariant_pending.is_none() {
            return;
        }
        self.settle_invariant_as(recorder.shown_frame(), false);
    }

    /// Whether a failure observed on the live model awaits its frame.
    pub fn invariant_pending(&self) -> bool {
        self.invariant_pending.is_some()
    }

    /// The live model was replaced (a seek, a rewind, a reload back at the
    /// newest frame): a failure observed on it and not yet recorded never
    /// happened. The caller resyncs the channel.
    pub fn discard_invariant(&mut self) {
        self.invariant_pending = None;
        if std::mem::take(&mut self.invariant_unrecorded) {
            self.invariant = None;
        }
    }

    /// A timeline branch kept the recorded frames up to state frame `newest`:
    /// a settled failure past it is in the discarded future.
    pub fn invariant_branched(&mut self, newest: u64) {
        if self.invariant.as_ref().is_some_and(|(v, _)| v.frame > newest) {
            self.invariant = None;
        }
    }

    /// Remember that the live `model`'s failure was reported, if it was.
    fn remember_told(&mut self, model: &Value) {
        if let Some(told) = self.invariant_told {
            // A model stuck failing counts once.
            let latest = self.invariant_told_of.back();
            if latest.is_some_and(|(m, t)| *t == told && failure_caption::equal(m, model)) {
                return;
            }
            self.invariant_told_of.push_back((model.clone(), told));
            // About the frames a seek can reach.
            if self.invariant_told_of.len() > crate::timetravel::DEFAULT_HISTORY_FRAMES {
                self.invariant_told_of.pop_front();
            }
        }
    }

    /// The failure already reported on a model equal to `model`.
    fn told_of(&self, model: &Value) -> Option<bool> {
        let of = self.invariant_told_of.iter().rev();
        of.filter(|(told, _)| failure_caption::equal(told, model)).map(|(_, told)| *told).max()
    }

    /// The latest settled `invariant` failure.
    pub fn invariant(&self) -> Option<&InvariantViolation> {
        self.invariant.as_ref().map(|(violation, _)| violation)
    }

    /// The part of the hook the latest settled failure found false.
    pub(crate) fn invariant_condition(&self) -> Option<&Condition> {
        self.invariant_condition.as_ref()
    }

    /// How many `invariant` failures have settled, reloads included.
    pub fn invariant_failures(&self) -> u64 {
        self.invariant_failures
    }

    fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }

    /// Print a message once per distinct string — a 60fps loop must not flood
    /// the sink with one persistent bug.
    pub fn report_once(&mut self, message: String) {
        if self.last_error.as_deref() != Some(message.as_str()) {
            (self.emit)(&message);
            self.last_error = Some(message);
        }
    }

    /// Print a message once per distinct string ON ITS OWN CHANNEL — for a
    /// persistent condition that co-occurs with other reported errors (the
    /// degraded `physics` hook, whose broken declaration also provokes
    /// per-frame command warnings). Sharing the single `report_once` slot would
    /// make the two alternate and re-emit at 60 Hz.
    pub fn report_keyed(&mut self, channel: &'static str, message: String) {
        if self.keyed.get(channel).map(String::as_str) != Some(message.as_str()) {
            (self.emit)(&message);
            self.keyed.insert(channel, message);
        }
    }

    /// Whether `channel` has reported and not been [`Reporter::clear`]ed — for
    /// a condition whose message changes every frame while it persists (a
    /// violated invariant names the current model), so the caller reports
    /// only on entry.
    pub fn reporting(&self, channel: &'static str) -> bool {
        self.keyed.contains_key(channel)
    }

    /// The condition on `channel` has cleared: its next failure reports.
    pub fn clear(&mut self, channel: &'static str) {
        self.keyed.remove(channel);
    }

    /// Render + report a per-frame `RunError` at its source position, and
    /// record it in [`Self::errors`]. The span identifies the file too
    /// (project-wide spans), so an error in a sibling module names that
    /// module's file. A repeat logs at most every
    /// [`crate::step_errors::LOG_EVERY_MS`], with its count. Between steps
    /// (an arrival, an input's effect) it is the next step's.
    pub fn frame_error(&mut self, stage: &str, err: &RunError) {
        if self.errors.stepping() {
            self.draw_error(stage, err);
        } else {
            self.input_error(stage, err);
        }
    }

    /// [`Self::frame_error`] for a hook that shows the latest step (`draw`,
    /// `ui`, `soundScape`), so its error is that step's.
    pub fn draw_error(&mut self, stage: &str, err: &RunError) {
        let at = self.record_error(stage, err);
        self.log_error(stage, &at, &err.message);
    }

    /// [`Self::frame_error`] for an error raised between steps:
    /// it counts toward the next step, so `failing` still shows it.
    pub fn input_error(&mut self, stage: &str, err: &RunError) {
        let at = self.source.position(err.span);
        self.errors.record_between(stage, &at, &err.message);
        self.log_error(stage, &at, &err.message);
    }

    /// Record + report a hook read on demand that failed (`pointingAt`), at
    /// `frame`, the frame shown, without failing a step
    /// ([`crate::step_errors::ErrorLog::record_aside`]). `span` is where it
    /// raised, if it did.
    pub fn aside_error(&mut self, stage: &str, span: Option<Span>, message: &str, frame: u64) {
        let at = span.map(|span| self.source.position(span)).unwrap_or_default();
        self.errors.record_aside(stage, &at, message, frame);
        self.log_error(stage, &at, message);
    }

    /// Record + report an effect drain's report (an effect-result `update` or
    /// a tagger that raised, the drain cap). Its position is lost to the
    /// drain, so `at` is empty.
    pub fn effect_report(&mut self, message: String) {
        let text = message.strip_prefix("[functor-lang] ").unwrap_or(&message);
        if self.errors.stepping() {
            self.errors.record("effects", "", text);
        } else {
            self.errors.record_between("effects", "", text);
        }
        self.log_repeating(message);
    }

    /// Record + report a `draw` that returned `got`, not a frame: like one
    /// that raised, it leaves the last good frame showing. The logged line.
    pub fn draw_not_a_frame(&mut self, stage: &str, got: &str) -> String {
        let message = format!("must return Frame.create(camera, scene), got {got}");
        self.errors.record(stage, "", &message);
        let line = format!("[functor-lang] {stage} {message}");
        self.log_repeating(line.clone());
        line
    }

    /// Log an error through the rate-limiting gate.
    fn log_error(&mut self, stage: &str, at: &str, message: &str) {
        let (key, line) = gated_error(stage, at, message);
        self.log_gated(&key, &line);
        self.last_error = Some(line);
    }

    /// Emit `line` through the rate-limiting gate.
    fn log_repeating(&mut self, line: String) {
        self.log_gated(&line, &line);
        self.last_error = Some(line);
    }

    /// Emit `line` through the gate as a repeat of `key`'s, leaving
    /// [`Self::report_once`]'s slot alone.
    fn log_gated(&mut self, key: &str, line: &str) {
        if let Some(out) = self.gate.admit(key, line, crate::functor_lang_prelude::now_ms()) {
            (self.emit)(&out);
        }
    }

    /// Record a per-frame `RunError` in [`Self::errors`] without logging it,
    /// for a caller that logs it on its own channel. Its `path:line:col`.
    pub fn record_error(&mut self, stage: &str, err: &RunError) -> String {
        let at = self.source.position(err.span);
        self.errors.record(stage, &at, &err.message);
        at
    }

    /// Render a per-frame `RunError` to its `[functor-lang] {stage} error at
    /// path:line:col: message` form WITHOUT reporting it — for a caller (the web
    /// error overlay) that also surfaces the text elsewhere, so it can report
    /// once and display the same string without re-deriving the position.
    pub fn render_frame_error(&self, stage: &str, err: &RunError) -> String {
        frame_error_line(stage, &self.source.position(err.span), &err.message)
    }
}

/// `[functor-lang] {stage} error at path:line:col: message`.
fn frame_error_line(stage: &str, at: &str, message: &str) -> String {
    format!("[functor-lang] {stage} error at {at}: {message}")
}

/// An error's log line and, first, the key the gate knows it by: its place,
/// since the message can name values that change each frame.
fn gated_error(stage: &str, at: &str, message: &str) -> (String, String) {
    let line = frame_error_line(stage, at, message);
    let key = if at.is_empty() { line.clone() } else { frame_error_line(stage, at, "") };
    (key, line)
}

/// A transient bundle of `&mut` borrows of a producer's per-frame state. The
/// shared MVU frame body and its helpers run through it, so both shells execute
/// byte-identical game logic. Built cheaply (all borrows) whenever a producer
/// needs to run frame work, and dropped at the end of the call.
pub struct FrameCtx<'a> {
    pub session: &'a Session,
    /// The role's resolved entry-point names (same-file entries) — every
    /// canonical lookup and error message in the frame body goes through it.
    pub names: &'a EntryNames,
    pub model: &'a mut Value,
    /// How many times `model` has been replaced (see [`FrameCtx::absorb`], the
    /// producer's single model assignment). The debug protocol reports it as
    /// `model_revision`: the version label for a model a NETWORK can change
    /// while the clock is paused and `frame` stands still.
    pub model_revision: &'a mut u64,
    pub physics_rt: &'a mut SteppedPhysics,
    /// The physics world's current fixed frame (what the coupled scene
    /// recorder stores per rendered frame).
    pub physics_frame: &'a mut u64,
    pub recorder: &'a mut SceneRecorder,
    pub effect_runner: &'a mut dyn EffectRunner,
    pub deferred_queries: &'a mut Vec<EffectTree>,
    pub pending_events: &'a mut Vec<PhysicsEvent>,
    pub live_conn_keys: &'a mut HashSet<String>,
    pub connect_retries: &'a mut HashMap<String, ConnectRetryState>,
    /// The url the shell's microphone records for (`Sub.microphone`), if any.
    pub live_mic: &'a mut Option<String>,
    pub prev_tts: &'a mut Option<f64>,
    /// Δ, the next frame's log under construction (design-systems §2.4): each
    /// shell appends input in `key_event`/`mouse_move`/…, the effect drains
    /// append answers and outbound intents, and [`Self::record_frame`] commits
    /// a played frame's worth to the recorder (or the bootstrap prefix). A
    /// seek drops it with the model change it made; resume and reload keep it.
    /// The dry-run forward-step points this at a throwaway buffer.
    pub next: &'a mut Vec<Entry>,
    pub has_physics: bool,
    pub has_subscriptions: bool,
    /// The shell's current asset-loading snapshot (`AssetCache::progress()`),
    /// `None` when the driver doesn't track assets (dry-run forward-step,
    /// headless tests). Compared against `delivered_asset_progress` each frame;
    /// a change fires the `Sub.assets` taggers through `update`.
    pub asset_progress: Option<AssetProgress>,
    /// The snapshot the game last saw (shell-owned so it survives frames; only
    /// advanced when a `Sub.assets` tagger actually received it, so a game
    /// that ADDS the sub later — hot reload — still gets the current state).
    pub delivered_asset_progress: &'a mut Option<AssetProgress>,
    /// Suppress OUTBOUND effects (physics command / timeline / send / http /
    /// audio / haptic) during a dry-run forward-step (docs/time-travel.md T6b): they
    /// still log and the model still evolves, but nothing escapes to the live
    /// world or the global queues. Always `false` on the live frame body.
    pub suppress_outbound: bool,
    pub reporter: &'a mut Reporter,
}

/// Replay's copy of live's last good `ui`/`webview` handler table. Replay
/// evaluates the table only at steps with its events, so it keeps the
/// step-top models since the last evaluation to find the newest good one.
struct LastGoodTable {
    /// The entry, when the program defines it.
    entry: Option<&'static str>,
    handlers: Vec<UiHandler>,
    unevaluated: Vec<Value>,
}

impl LastGoodTable {
    fn new(session: &Session, entry: &'static str) -> Self {
        LastGoodTable {
            entry: session.global(entry).is_some().then_some(entry),
            handlers: Vec::new(),
            unevaluated: Vec::new(),
        }
    }
}

/// Evaluate `entry(model)` (`"ui"` or `"webview"`) for its HANDLER TABLE only
/// (the view is discarded). A failed evaluation leaks no partial table.
fn eval_handler_table(
    session: &Session,
    entry: &'static str,
    model: Value,
) -> Result<Vec<UiHandler>, RunError> {
    let result = session.call(entry, vec![model], &mut FunctorHost);
    match result.as_ref().ok().and_then(html_node_value) {
        Some(webview) => Ok(take_webview_handlers(webview)),
        None => {
            let handlers = take_ui_handlers();
            result.map(|_| handlers)
        }
    }
}

/// Retry state for one still-declared `Sub.connect` endpoint. Deadlines use
/// game time (`tts`), so real, fake, and replay effects stay deterministic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConnectRetryState {
    failures: u32,
    phase: ConnectRetryPhase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ConnectRetryPhase {
    Pending,
    Connected(u64),
    WaitingUntil(f64),
}

impl ConnectRetryState {
    fn pending() -> Self {
        Self { failures: 0, phase: ConnectRetryPhase::Pending }
    }

    fn failed(&mut self, now: f64) {
        if self.phase != ConnectRetryPhase::Pending {
            return;
        }
        self.failures = self.failures.saturating_add(1);
        self.phase = ConnectRetryPhase::WaitingUntil(
            now + connect_retry_delay_seconds(self.failures),
        );
    }

    fn disconnected(&mut self, conn: u64, now: f64) {
        if self.phase != ConnectRetryPhase::Connected(conn) {
            return;
        }
        self.failures = 1;
        self.phase = ConnectRetryPhase::WaitingUntil(
            now + connect_retry_delay_seconds(self.failures),
        );
    }

    fn connected(&mut self, conn: u64) {
        self.failures = 0;
        self.phase = ConnectRetryPhase::Connected(conn);
    }

    /// Preserve the remaining game-time delay when a destructive timeline
    /// branch moves `tts`. Socket IO stays live and is never replayed, but its
    /// next deterministic retry must not inherit time discarded by the branch.
    fn rebase_deadline(&mut self, old_tts: f64, new_tts: f64) {
        if let ConnectRetryPhase::WaitingUntil(deadline) = &mut self.phase {
            *deadline += new_tts - old_tts;
        }
    }

    fn begin_retry_if_due(&mut self, now: f64) -> bool {
        let ConnectRetryPhase::WaitingUntil(deadline) = self.phase else {
            return false;
        };
        if now < deadline {
            return false;
        }
        self.phase = ConnectRetryPhase::Pending;
        true
    }
}

/// Preserve every pending retry's remaining delay when a destructive timeline
/// operation rebases game time. Socket IO itself stays outside replay.
pub fn rebase_connect_retry_deadlines(
    retries: &mut HashMap<String, ConnectRetryState>,
    old_tts: Option<f64>,
    new_tts: Option<f64>,
) {
    if let (Some(old_tts), Some(new_tts)) = (old_tts, new_tts) {
        for retry in retries.values_mut() {
            retry.rebase_deadline(old_tts, new_tts);
        }
    }
}

/// Infinite bounded exponential backoff: 250ms through 8s, then 8s forever.
pub fn connect_retry_delay_seconds(failed_attempts: u32) -> f64 {
    let exponent = failed_attempts.saturating_sub(1).min(5);
    0.25 * (1u32 << exponent) as f64
}

impl FrameCtx<'_> {
    /// One full MVU frame: scrub-commit → sampled input → subscriptions →
    /// tick+absorb → physics (step + query drain + events) → record. Used by
    /// shells that don't split the frame for perf timing (web). Desktop calls
    /// the three phases directly so it can time `tick` and `physics`
    /// separately.
    pub fn run_frame(
        &mut self,
        frame_time: FrameTime,
        sampled_input: Option<&crate::InputSnapshot>,
    ) {
        if self.before_physics(frame_time, sampled_input) {
            self.physics_phase(frame_time);
            self.record_frame(frame_time);
        }
    }

    /// The pre-physics phase: commit a resuming scrub, deliver what it
    /// parked, apply the shell's queued sample, pump subscriptions, then run
    /// `tick` and absorb its result. (Desktop times this as `tick_ns`.)
    /// `false`: the frame must not run — resuming was refused (an open
    /// connection, design-systems D4), so the scene stays scrubbed.
    #[must_use]
    pub fn before_physics(
        &mut self,
        frame_time: FrameTime,
        sampled_input: Option<&crate::InputSnapshot>,
    ) -> bool {
        // Committing a scrub (docs/time-travel.md T3): if play resumes (dts > 0)
        // while the draggable bar is parked on an earlier frame, branch the
        // timeline from there BEFORE this frame advances — and drop any in-flight
        // frame work so it doesn't cross the branch (the reload discipline).
        // Queries issued by input while parked are the branch's own: kept (a
        // seek already dropped the ones from before it).
        let retry_tts_before_scrub = *self.prev_tts;
        if frame_time.dts > 0.0 {
            // A branch replays physics; its cost is not this frame's stages.
            let _replay = frame_telemetry::Suspended::new();
            match self.recorder.commit_scrub_if_resuming(
                self.model,
                self.physics_rt,
                self.physics_frame,
                self.has_physics,
                self.prev_tts,
            ) {
                Ok(false) => {}
                Ok(true) => {
                    rebase_connect_retry_deadlines(
                        self.connect_retries,
                        retry_tts_before_scrub,
                        *self.prev_tts,
                    );
                    // Resume keeps the live model, and so its pending failure;
                    // without one, the scrubbed model is unchecked.
                    self.reporter.invariant_branched(self.recorder.shown_frame());
                    if !self.reporter.invariant_pending() {
                        self.resync_invariant();
                    }
                    self.pending_events.clear();
                    // The scrubbed model predates the current loading
                    // snapshot, so "what the game last saw" no longer holds —
                    // invalidate the marker so the branch's first frame
                    // redelivers current progress (a rewound loading screen
                    // must learn its assets already settled).
                    *self.delivered_asset_progress = None;
                }
                Err(refused) => {
                    // Not kept: they would be old by the next try.
                    self.recorder.take_releases();
                    self.reporter.report_once(format!("[functor-lang] {refused}"));
                    return false;
                }
            }
        }
        self.report_exposed();
        // A step begins, numbered as `/state.frame` will number it: a
        // zero-dt step records no frame.
        let recorded = self.recorder.current_scene_frame().map_or(0, |f| f + 1);
        self.reporter.begin_step(recorded + u64::from(frame_time.dts > 0.0));
        let update = frame_telemetry::span(SimStage::Update);
        let releases = match frame_time.dts > 0.0 {
            true => self.recorder.take_releases(),
            false => Vec::new(),
        };
        for event in &releases {
            let hook = match event {
                RecordedInput::Key { .. } => self.names.input,
                _ => self.names.mouse_button,
            };
            // As live input: only what a hook hears is logged.
            if self.session.global(hook).is_some() {
                self.replay_input(event.clone(), &[], &[]);
                self.next.push(Entry::Input(event.clone()));
            }
        }
        self.deliver_parked();
        self.deliver_job_results();
        if let Some(snapshot) = sampled_input {
            let mut snapshot = std::borrow::Cow::Borrowed(snapshot);
            if !releases.is_empty() {
                snapshot.to_mut().add_releases(&releases);
            }
            self.deliver_sampled_input(&snapshot, true);
        }
        self.pump_subscriptions(frame_time.tts as f64);
        drop(update);
        let _tick = frame_telemetry::span(SimStage::Tick);
        self.call_tick(frame_time);
        true
    }

    /// An outside arrival a shell pushed (an HTTP response, a completion, a
    /// connection event): delivered now through `update`, logged in Δ — even
    /// while paused, since pausing pins the clock, not the network
    /// (docs/mcp.md). While scrubbed it parks instead: a past model must not
    /// absorb the present. Resuming delivers it if its op is still pending
    /// on the branch.
    pub fn push_arrival(&mut self, arrival: Arrival) {
        self.recorder.note_arrival(&arrival);
        if let Arrival::Net { key, kind, conn, .. } = &arrival {
            self.note_connection_event(key, *kind, *conn);
        }
        if self.recorder.is_scrubbed() {
            self.recorder.park(arrival);
            return;
        }
        self.deliver_parked();
        self.deliver(arrival);
    }

    /// Coupled debug rewind, for every producer: restore every participant
    /// to `target` and branch the future away (in-flight requests follow the
    /// recorder's rule), then drop the frame work that must not cross it.
    pub fn rewind_scene_to(&mut self, target: u64) -> Result<String, String> {
        // Restoring replays physics; it is not a frame's stages.
        let _replay = frame_telemetry::Suspended::new();
        let retry_tts_before_rewind = *self.prev_tts;
        let result = self.recorder.rewind_scene_to(
            target,
            self.model,
            self.physics_rt,
            self.physics_frame,
            self.has_physics,
            self.prev_tts,
        );
        if result.is_ok() {
            rebase_connect_retry_deadlines(
                self.connect_retries,
                retry_tts_before_rewind,
                *self.prev_tts,
            );
            self.reporter.discard_invariant();
            self.reporter.show_frame(self.recorder.shown_frame());
            self.reporter.invariant_branched(self.recorder.shown_frame());
            self.reporter.invariant_told = self.reporter.told_of(self.model);
            self.resync_invariant();
            self.deferred_queries.clear();
            self.pending_events.clear();
            // The restored model predates the current loading snapshot —
            // redeliver it on the next frame (see `before_physics`).
            *self.delivered_asset_progress = None;
            // Input since the last frame is orphaned and must not record into
            // the branch.
            self.next.clear();
            // A clip recorded for the cut future is not sent from the past;
            // the next frame restarts it if the restored model records.
            self.cancel_mic();
        }
        result
    }

    /// Non-destructive scrub, for every producer: restore every participant
    /// to `target`; Δ (input since the frame, and the queries it issued) goes.
    pub fn seek_scene_to(&mut self, target: u64) -> Result<String, String> {
        let _replay = frame_telemetry::Suspended::new();
        // As for a rewind: a recording does not carry into the past.
        self.cancel_mic();
        let result = self.recorder.seek_scene_to(
            target,
            self.model,
            self.physics_rt,
            self.physics_frame,
            self.has_physics,
        );
        if result.is_ok() {
            self.next.clear();
            self.deferred_queries.clear();
            self.reporter.discard_invariant();
            self.reporter.show_frame(self.recorder.shown_frame());
            self.reporter.invariant_told = self.reporter.told_of(self.model);
            self.resync_invariant();
        }
        result
    }

    /// Job results finished since the last frame, in finishing order. They
    /// land at the start of a played frame (while paused they wait), parked
    /// if scrubbed like any arrival.
    fn deliver_job_results(&mut self) {
        let finished = self.recorder.requests().jobs().mailbox().take();
        for (ticket, value) in finished {
            self.push_arrival(Arrival::Job { ticket, value });
        }
    }

    /// Deliver the parked arrivals, oldest first, unless still scrubbed.
    fn deliver_parked(&mut self) {
        if self.recorder.is_scrubbed() {
            return;
        }
        for arrival in self.recorder.take_parked() {
            self.deliver(arrival);
        }
    }

    /// Deliver one arrival in Δ, logged so a replay delivers it again. An
    /// arrival whose op is no longer pending (a branch or seek discarded it,
    /// a reload cancelled it) is dropped.
    fn deliver(&mut self, arrival: Arrival) {
        match self.recorder.deliver(&arrival) {
            Delivered::Dropped => log::debug!("[functor-lang] dropped a late arrival: {arrival:?}"),
            Delivered::Unsolicited => {
                self.next.push(Entry::Delivery { op: None, arrival: arrival.clone() });
                self.deliver_unsolicited(&arrival);
            }
            Delivered::Op(op, continuation) => {
                self.next.push(Entry::Delivery { op: Some(op), arrival: arrival.clone() });
                self.apply_continuation(&arrival, continuation);
            }
        }
    }

    /// A replay's logged delivery, delivered again — its op's continuation
    /// from the fork's pending table.
    fn redeliver(&mut self, op: Option<crate::timetravel::OpId>, arrival: &Arrival) {
        let Some(op) = op else {
            return self.deliver_unsolicited(arrival);
        };
        match self.recorder.requests_mut().deliver_recorded(op, arrival) {
            Some(continuation) => self.apply_continuation(arrival, continuation),
            None => self.reporter.report_once(format!(
                "replay diverged at {op:?}: a logged delivery for an op the replay never issued"
            )),
        }
    }

    fn deliver_unsolicited(&mut self, arrival: &Arrival) {
        // An asset snapshot is read by the frame's subscriptions instead.
        match arrival {
            Arrival::Net { key, kind, conn, text } => self.deliver_net_event(key, *kind, *conn, text),
            Arrival::Mic { key, event } => self.deliver_mic_event(key, event),
            _ => {}
        }
    }

    /// Fold an arrival through its op's continuation: an HTTP tagger applied
    /// to the response, or a completion message delivered verbatim.
    fn apply_continuation(&mut self, arrival: &Arrival, continuation: Value) {
        let (msg, provenance) = match arrival {
            Arrival::Http(result) => match self.session.apply(
                continuation,
                vec![http_response_value(result)],
                "http response",
                &mut FunctorHost,
            ) {
                Ok(msg) => (msg, Provenance::HttpResponse),
                Err(err) => return self.reporter.frame_error("http response", &err),
            },
            Arrival::Job { value, .. } => match self.session.apply(
                continuation,
                vec![value.to_value()],
                "job result",
                &mut FunctorHost,
            ) {
                Ok(msg) => (msg, Provenance::JobResult),
                Err(err) => return self.reporter.frame_error("job result", &err),
            },
            Arrival::AudioFinished(_) => (continuation, Provenance::AudioFinished),
            Arrival::PreloadSettled(_) => (continuation, Provenance::PreloadSettled),
            Arrival::Net { .. }
            | Arrival::Mic { .. }
            | Arrival::Assets(_)
            | Arrival::JobProgress { .. } => return,
        };
        self.fold_update(msg, provenance);
    }

    fn fold_update(&mut self, msg: Value, provenance: Provenance) {
        let args = vec![self.model.clone(), msg];
        journal_push(self.names.update, &args, provenance);
        match self.session.call(self.names.update, args, &mut FunctorHost) {
            Ok(returned) => self.absorb(returned),
            Err(err) => self.reporter.frame_error(self.names.update, &err),
        }
    }

    /// Pump subscriptions then run `tick` and absorb its result — the pure body
    /// of the pre-physics phase, shared by the live frame (`before_physics`,
    /// after the scrub-commit) and the dry-run forward-step
    /// ([`Self::step_scene_forward`], which must NOT scrub-commit). Subscriptions
    /// run first, so `tick` sees a model that has absorbed this frame's messages
    /// (the F# executor's ordering).
    fn subscriptions_and_tick(&mut self, frame_time: FrameTime) {
        self.pump_subscriptions(frame_time.tts as f64);
        self.call_tick(frame_time);
    }

    /// Run `tick` and absorb its result.
    fn call_tick(&mut self, frame_time: FrameTime) {
        let args = vec![
            self.model.clone(),
            Value::Number(frame_time.dts as f64),
            Value::Number(frame_time.tts as f64),
        ];
        journal_push(self.names.tick, &args, Provenance::Tick);
        match self.session.call(self.names.tick, args, &mut FunctorHost) {
            Ok(returned) => self.absorb(returned),
            Err(err) => self.reporter.frame_error(self.names.tick, &err),
        }
    }

    /// The physics phase: reconcile + fixed-step the world, then drain deferred
    /// queries and deliver collision events against the just-stepped world.
    /// (Desktop times this as `physics_ns`.)
    pub fn physics_phase(&mut self, frame_time: FrameTime) {
        let _physics = frame_telemetry::span(SimStage::Physics);
        let before = self.model.clone();
        let physics_steps = self.step_physics(frame_time.dts as f32);
        // Post-step query drain: deferred raycasts answer against the world
        // just stepped; their messages fold through `update` before `draw`,
        // so this frame's render already reflects them.
        // On a ZERO-substep frame (the accumulator short of FIXED_DT — normal
        // right after load and at >60fps) queries stay deferred, like pending
        // commands, so they never answer against a world that hasn't
        // simulated. Games without a physics hook answer immediately (the
        // lazily-created empty world gives sane misses).
        // A query answers once the world has EVER stepped: normally this
        // frame's steps, but also while PAUSED (frozen mid-flight, frame > 0)
        // and on a short zero-substep frame — so a raycast fired while paused
        // answers against the frozen world instead of deferring forever.
        let world_ready = physics_steps > 0 || !self.has_physics || *self.physics_frame > 0;
        // Whether a query answer or collision event folded `update` — the
        // phase's only model writes, so the invariant re-checks just then.
        let mut wrote = false;
        if world_ready && !self.deferred_queries.is_empty() {
            wrote = true;
            let deferred = std::mem::take(self.deferred_queries);
            let mut reports: Vec<String> = Vec::new();
            perform_deferred_queries(
                self.session,
                self.names.update,
                self.model,
                deferred,
                self.effect_runner,
                self.next,
                self.recorder.requests_mut(),
                &mut |message| reports.push(message),
                self.suppress_outbound,
            );
            for message in reports {
                self.reporter.effect_report(message);
            }
        }
        // Collision events (docs/physics.md Phase 5): this frame's contact
        // transitions, delivered to the `Physics.events` taggers of the
        // CURRENT model's subscriptions — post-step, alongside query answers.
        let events = std::mem::take(self.pending_events);
        if !events.is_empty() && self.has_subscriptions {
            match self.session.call(
                self.names.subscriptions,
                vec![self.model.clone()],
                &mut FunctorHost,
            ) {
                Ok(subs) => match physics_event_taggers(&subs) {
                    Ok(taggers) if !taggers.is_empty() => {
                        wrote = true;
                        let mut reports: Vec<String> = Vec::new();
                        deliver_physics_events(
                            self.session,
                            self.names.update,
                            self.model,
                            &taggers,
                            &events,
                            self.effect_runner,
                            self.next,
                            self.recorder.requests_mut(),
                            &mut |message| reports.push(message),
                            self.suppress_outbound,
                        );
                        for message in reports {
                            self.reporter.effect_report(message);
                        }
                    }
                    Ok(_) => {}
                    Err(message) => self
                        .reporter
                        .report_once(format!("[functor-lang] {message}")),
                },
                Err(err) => self.reporter.frame_error(self.names.subscriptions, &err),
            }
        }
        // Query answers and collision events fold `update` outside `absorb`.
        self.warn_on_new_effect(&before);
        if wrote {
            self.check_invariant();
        }
    }

    /// Record the settled model of this rendered frame (docs/time-travel.md T1)
    /// plus the physics fixed-frame the world reached, in lockstep, so a coupled
    /// rewind can restore both.
    ///
    /// Skip a PAUSED frame (`dts == 0`, i.e. the clock pinned): the sim hasn't
    /// advanced, so recording would only pile up frozen duplicates — inflating
    /// the timeline and pushing a rewind target past the real history.
    /// `dts == 0` is exactly the pinned-and-not-stepping case (a one-shot step
    /// carries `dts > 0`).
    pub fn record_frame(&mut self, frame_time: FrameTime) {
        if frame_time.dts > 0.0 {
            // A failure seen this step lands in the frame recorded below.
            self.reporter.settle_invariant(self.recorder.next_frame() + 1);
            self.reporter.remember_told(self.model);
            // Record this frame's inputs FIRST (keyed at the recorder's current
            // `rendered_frame`), then the model — `record` advances the clock, so
            // both must land on the same frame (docs/time-travel.md T6b).
            self.recorder.record_entries(std::mem::take(self.next));
            let in_flight = if self.has_physics {
                self.physics_rt.pending_commands()
            } else {
                Vec::new()
            };
            self.recorder
                .record_timed(self.model, *self.physics_frame, in_flight, frame_time);
            self.reporter.end_step(true);
        } else {
            // The shell runs one zero-delta bootstrap before frame zero so the
            // model/physics hooks settle before first draw. It is not a visible
            // timeline frame, but it can mutate a valid model and must therefore
            // prefix an exact reconstruction. Later paused zero-delta renders
            // are not simulation history and are discarded by the recorder.
            self.recorder
                .record_replay_prefix(frame_time, std::mem::take(self.next));
            self.reporter.end_step(false);
        }
    }

    /// Deterministically step the whole scene forward from the CURRENT ctx
    /// state, snapshotting the stepped `(model, world-snapshot)` at each of
    /// `divisions` division boundaries — the headless forward-step that feeds
    /// forward-ghosting (docs/time-travel.md T6b). To keep velocity-integrated
    /// motion (e.g. `examples/platformer`'s Euler-integrated jump) FAITHFUL, the sim
    /// is advanced at a FINE `sub_dt` (`steps_per_division` sub-ticks per
    /// snapshot) but sampled only at the boundaries: `divisions` snapshots,
    /// `divisions * steps_per_division` fine ticks total, over a window of
    /// `divisions * steps_per_division * sub_dt`. It runs the frame body MINUS
    /// the scrub-commit (starts at `subscriptions_and_tick`, never
    /// `before_physics`, so it can't branch the throwaway recorder) and MINUS
    /// `record_frame` (nothing is committed to live history).
    ///
    /// This ctx MUST be a DRY-RUN one (see [`forward_step_scene`]): a cloned
    /// model, `suppress_outbound = true` (no effect escapes to the live world /
    /// global queues), a deterministic runner, and `physics_rt` pointed at a
    /// throwaway world — so the live producer state stays untouched.
    ///
    /// The forward-step computes its OWN fine-step time (it does NOT read the
    /// shell `GameClock`): fine step `s` (the running counter across all
    /// divisions) runs `FrameTime { dts: sub_dt, tts = start_tts +
    /// (s+1)*sub_dt }`. A division boundary lands after `steps_per_division`
    /// such steps, so division `div`'s snapshot has `tts = start_tts +
    /// (div+1)*steps_per_division*sub_dt`.
    ///
    /// The determinism boundary — where the projected model diverges from a
    /// live continuation (the physics WORLD snapshot is always exact):
    /// wall-clock `Now` / unseeded `Random` reads (the runner is deterministic
    /// here, so a game reading real time/entropy in the frame body won't
    /// match); a `tts`-driven / seeded game DOES match, since `tts` is
    /// supplied and the runner is deterministic. Physics is NOT a boundary:
    /// the caller scopes the throwaway world active
    /// ([`physics::ActiveWorldScope`]), so readback in the frame body
    /// (`Physics.position` / `Physics.transformed` / `Physics.raycast`)
    /// answers against the projected world and physics COMMANDS
    /// (`applyImpulse` / `teleport` / …) apply to it — a replayed kick kicks
    /// the ghost.
    ///
    /// `inputs` is the recorded input log, now indexed per FINE step (not per
    /// division): index `s` = fine step `s`'s events, i.e. fork frame
    /// `K + 1 + s` (each rendered frame is one fine step at `sub_dt = 1/60`). At
    /// the TOP of each fine step its recorded events are REPLAYED (mirroring the
    /// live order — input arrives before `tick`) so a recorded jump replays.
    /// Beyond the recorded window (`inputs` runs out) the step COASTS on held
    /// state.
    fn step_scene_forward<'a>(
        &mut self,
        divisions: usize,
        steps_per_division: usize,
        log_at: impl Fn(usize) -> StepLog<'a>,
        mut frame_time_at: impl FnMut(usize) -> FrameTime,
        capture_from_division: usize,
        mut sampled_input: Option<crate::InputSnapshot>,
    ) -> Vec<(Value, Option<physics::PhysicsSnapshot>)> {
        // A projection, not the live frame: keep it out of the frame's stages.
        let _projection = frame_telemetry::Suspended::new();
        let mut out = Vec::with_capacity(divisions.saturating_sub(capture_from_division));
        let mut step = 0usize;
        let mut ui_table = LastGoodTable::new(self.session, self.names.ui);
        let mut webview_table = LastGoodTable::new(self.session, self.names.webview);
        for div in 0..divisions {
            for _ in 0..steps_per_division {
                // A carried sample contributes levels only. Its transition
                // fields were consumed by the step that recorded/projected it.
                if let Some(sample) = sampled_input.as_mut() {
                    sample.clear_edges();
                }
                // Replay this fine step's recorded inputs before the frame body,
                // so the model absorbs them exactly as the live frame did.
                // After the recorded window ends, carry sampled levels/poses
                // through every projected tick; transient edges are cleared
                // after the one step that consumes them.
                let mut delivered_sample = false;
                let mut projected_edges = crate::InputEdges::default();
                let (events, recorded): (Option<Vec<Replayed>>, _) = match log_at(step) {
                    StepLog::Script(inputs) => (Some(inputs.iter().map(Replayed::Input).collect()), None),
                    StepLog::Inputs(entries) => (
                        Some(entries.iter().filter_map(Entry::input).map(Replayed::Input).collect()),
                        None,
                    ),
                    // Logged deliveries interleave with the input, in log order.
                    StepLog::Recorded(entries) => (
                        Some(entries.iter().filter_map(Replayed::of).collect()),
                        Some(entries),
                    ),
                    StepLog::Coast => (None, None),
                };
                // The step's recorded answers, consumed at its effect calls.
                self.effect_runner.begin_frame(recorded);
                // A logged asset snapshot reaches this step's subscriptions,
                // even one equal to the last (a branch re-delivers it live).
                self.asset_progress = recorded.and_then(|entries| {
                    entries.iter().find_map(|entry| match entry {
                        Entry::Delivery { arrival: Arrival::Assets(progress), .. } => {
                            Some(progress.clone())
                        }
                        _ => None,
                    })
                });
                if self.asset_progress.is_some() {
                    *self.delivered_asset_progress = None;
                }
                // Likewise its logged job progress.
                let job_progress = recorded.into_iter().flatten().filter_map(|entry| match entry {
                    Entry::Delivery { arrival: Arrival::JobProgress { op, fraction }, .. } => {
                        Some((*op, *fraction))
                    }
                    _ => None,
                });
                self.recorder.requests_mut().set_replayed_progress(job_progress.collect());
                let has = |kind: fn(&RecordedInput) -> bool| {
                    events
                        .as_ref()
                        .is_some_and(|e| e.iter().any(|e| matches!(e, Replayed::Input(i) if kind(i))))
                };
                // A recorded UiEvent resolved against the LAST RENDER's
                // handler table live — the tree the user saw, built from
                // the settled model BEFORE this step's inputs. Rebuild
                // that table once here, at the step top, so a step with
                // several inputs can't resolve later UiEvents against a
                // tree an earlier input already re-shaped (xreview).
                // Webview events carry their OWN table, from `webview(model)`.
                self.step_top_table(
                    &mut ui_table,
                    has(|e| matches!(e, RecordedInput::UiEvent(_))),
                );
                self.step_top_table(
                    &mut webview_table,
                    has(|e| matches!(e, RecordedInput::WebviewEvent(_))),
                );
                if let Some(events) = events {
                    for item in events {
                        let event = match item {
                            Replayed::Input(event) => event,
                            Replayed::Delivery(op, arrival) => {
                                self.redeliver(op, arrival);
                                continue;
                            }
                        };
                        match event {
                            RecordedInput::Snapshot(snapshot) => {
                                sampled_input = Some(snapshot.as_ref().clone());
                                delivered_sample = true;
                            }
                            RecordedInput::Key { code, is_down } => {
                                if let Some(key) = crate::Key::from_i32(*code)
                                    .filter(|key| *key != crate::Key::Unknown)
                                {
                                    let sample = sampled_input.get_or_insert_with(Default::default);
                                    crate::apply_key_transition_to_snapshot(
                                        sample,
                                        &mut projected_edges,
                                        key,
                                        *is_down,
                                        true,
                                    );
                                }
                            }
                            RecordedInput::MouseMove { x, y } => {
                                let sample = sampled_input.get_or_insert_with(Default::default);
                                sample.mouse.x = *x;
                                sample.mouse.y = *y;
                            }
                            RecordedInput::MouseButton { button, is_down } => {
                                if let Some(button) = crate::MouseButton::from_i32(*button) {
                                    let sample = sampled_input.get_or_insert_with(Default::default);
                                    crate::apply_mouse_transition_to_snapshot(
                                        sample,
                                        &mut projected_edges,
                                        button,
                                        *is_down,
                                        true,
                                    );
                                }
                            }
                            // `Touch` is never recorded as a sparse event —
                            // the web queue merely reuses this enum as its
                            // transport, and touch reaches the recorded log
                            // only inside `Snapshot` (which replaces the
                            // carried sample wholesale). Folding it here too
                            // would be a latent double-apply.
                            _ => {}
                        }
                        self.replay_input(
                            event.clone(),
                            &ui_table.handlers,
                            &webview_table.handlers,
                        );
                    }
                }
                if !delivered_sample {
                    if let Some(sample) = sampled_input.as_mut() {
                        projected_edges.apply_to(sample);
                        self.deliver_sampled_input(sample, false);
                    }
                }
                let frame_time = frame_time_at(step);
                self.subscriptions_and_tick(frame_time);
                self.physics_phase(frame_time);
                step += 1;
            }
            // Snapshot only at the division boundary — the strobe still has
            // `divisions` frames, but each is the result of accurate fine
            // integration over `steps_per_division` sub-ticks.
            if div >= capture_from_division {
                let world = if self.has_physics {
                    self.physics_rt.snapshot_world()
                } else {
                    None
                };
                out.push((self.model.clone(), world));
            }
        }
        out
    }

    /// Rebuild `table` from the step-top model when the step has events for
    /// it. Like live, a failed evaluation keeps the last
    /// table that evaluated: the newest earlier step-top model whose
    /// evaluation succeeds (live evaluates every frame), else the last table
    /// this replay built. Reports the failure (silenced under the dry-run
    /// reporter).
    fn step_top_table(&mut self, table: &mut LastGoodTable, wanted: bool) {
        let Some(entry) = table.entry else {
            return;
        };
        if !wanted {
            table.unevaluated.push(self.model.clone());
            return;
        }
        match eval_handler_table(self.session, entry, self.model.clone()) {
            Ok(handlers) => table.handlers = handlers,
            Err(err) => {
                self.reporter.frame_error(entry, &err);
                while let Some(model) = table.unevaluated.pop() {
                    if let Ok(handlers) = eval_handler_table(self.session, entry, model) {
                        table.handlers = handlers;
                        break;
                    }
                }
            }
        }
        table.unevaluated.clear();
    }

    /// Replay one recorded input event during the forward-step, mirroring the
    /// LIVE path (`key_event`/`mouse_move`/`mouse_wheel`): call the game's
    /// `input`/`mouseMove`/`mouseWheel` entry point with the SAME reconstructed
    /// args, then [`Self::absorb`] the result (which honors `suppress_outbound`,
    /// so nothing escapes). A `Key` re-runs `Key::from_i32` on the raw code just
    /// as the live path does; an unknown code is dropped, like live. An entry
    /// point removed by the edited program is ignored, exactly as the live
    /// shell would ignore that raw event. A `UiEvent` resolves against
    /// `ui_handlers` and a `WebviewEvent` against `webview_handlers` — the
    /// step-top tables the caller rebuilt (the live frame's last-render
    /// contract).
    fn replay_input(
        &mut self,
        event: RecordedInput,
        ui_handlers: &[UiHandler],
        webview_handlers: &[UiHandler],
    ) {
        let (from, entry, args) = match event {
            RecordedInput::Key { code, is_down } => {
                let Some(key_value) = crate::key_input_value(code) else {
                    return; // unrecognized code / Key::Unknown — dropped, like live.
                };
                (
                    Provenance::Input,
                    self.names.input,
                    vec![self.model.clone(), key_value, Value::Bool(is_down)],
                )
            }
            RecordedInput::MouseMove { x, y } => (
                Provenance::MouseMove,
                self.names.mouse_move,
                vec![
                    self.model.clone(),
                    Value::Number(x as f64),
                    Value::Number(y as f64),
                ],
            ),
            RecordedInput::MouseWheel { delta } => (
                Provenance::MouseWheel,
                self.names.mouse_wheel,
                vec![self.model.clone(), Value::Number(delta as f64)],
            ),
            RecordedInput::MouseButton { button, is_down } => {
                let Some(button_value) = crate::mouse_button_input_value(button) else {
                    return; // unrecognized code / Unknown — dropped, like live.
                };
                (
                    Provenance::MouseButton,
                    self.names.mouse_button,
                    vec![self.model.clone(), button_value, Value::Bool(is_down)],
                )
            }
            RecordedInput::Snapshot(snapshot) => {
                self.deliver_sampled_input(&snapshot, false);
                return;
            }
            // Touch has no event entry point and is never recorded as a
            // sparse event (it reaches the log only inside `Snapshot`); the
            // variant exists as the web input queue's transport.
            RecordedInput::Touch { .. } => return,
            RecordedInput::UiEvent(event) => {
                self.deliver_ui_event(ui_handlers, &event);
                return;
            }
            RecordedInput::WebviewEvent(event) => {
                self.deliver_ui_event(webview_handlers, &event);
                return;
            }
        };
        if self.session.global(entry).is_none() {
            return;
        }
        // A dry run is not part of the last real frame's trace.
        if !self.suppress_outbound {
            journal_push(entry, &args, from);
        }
        match self.session.call(entry, args, &mut FunctorHost) {
            Ok(returned) => self.absorb(returned),
            Err(err) => self.reporter.frame_error(entry, &err),
        }
    }

    /// Deliver one continuously sampled shell snapshot through the optional
    /// `sampledInput(model, snapshot)` hook. The live path records the
    /// snapshot beside edge events; dry-run replay calls the same body with
    /// `record = false`.
    pub fn deliver_sampled_input(&mut self, snapshot: &crate::InputSnapshot, record: bool) {
        if self.session.global(self.names.sampled_input).is_none() {
            return;
        }
        let args = vec![self.model.clone(), crate::input_snapshot_value(snapshot)];
        journal_push(self.names.sampled_input, &args, Provenance::SampledInput);
        match self
            .session
            .call(self.names.sampled_input, args, &mut FunctorHost)
        {
            Ok(returned) => self.absorb(returned),
            Err(err) => self.reporter.frame_error(self.names.sampled_input, &err),
        }
        if record {
            self.next
                .push(Entry::Input(RecordedInput::Snapshot(Box::new(
                    snapshot.clone(),
                ))));
        }
    }

    /// Take an entry point's return: split off any `(model, effect)` pair,
    /// adopt the model, and drain the effects to a fixed point through `update`
    /// (docs/functor-lang.md B6). Every producer path that runs game code funnels through
    /// here, so effects work uniformly from tick, input, mouse, and messages.
    ///
    /// It is therefore also the producer's single model ASSIGNMENT BY GAME
    /// LOGIC, and where `model_revision` is counted: a stepped `tick`, an
    /// injected input, or an inbound network message folding through `update`
    /// while the clock is paused. The producers' own replacements (reload,
    /// project load, timeline seek) go around it and deliberately do not
    /// count — see [`crate::protocol::GameProducer::model_revision`].
    pub fn absorb(&mut self, returned: Value) {
        let (model, effects) = split_model_effect(returned);
        let before = std::mem::replace(self.model, model);
        *self.model_revision = self.model_revision.saturating_add(1);
        self.warn_on_new_effect(&before);
        if let Some(effects) = effects {
            let adopted = self.model.clone();
            self.drain(effects);
            self.warn_on_new_effect(&adopted);
        }
        self.check_invariant();
    }

    /// `invariant`'s arguments: the live model, after the model the last step
    /// ended with (`init` until one has) if the hook takes two. A reload that
    /// restarts history restarts this from the live model too; one that
    /// recomputes it under pending input doesn't change it
    /// ([`SceneRecorder::step_base`]).
    fn invariant_args(&self) -> Vec<Value> {
        let after = self.model.clone();
        match self.session.global(self.names.invariant) {
            Some(Value::Closure(c)) if c.params.len() == 2 => {
                let shown = self.recorder.current_scene_frame();
                let before = match shown.and_then(|frame| self.recorder.step_base(frame)) {
                    Some(model) => Some(model.clone()),
                    None => self.session.global(self.names.init),
                };
                vec![before.unwrap_or_else(|| after.clone()), after]
            }
            _ => vec![after],
        }
    }

    /// Hold [`INVARIANT_CHANNEL`] iff the live model fails `invariant`,
    /// silently: after a seek, rewind or resume put a model on screen the
    /// channel never checked, so neither a still-broken one re-reports nor a
    /// healthy one hides the next failure.
    fn resync_invariant(&mut self) {
        if self.suppress_outbound {
            return;
        }
        let now = self.failing_alone();
        self.reporter.invariant_exposed =
            self.reporter.invariant_edited && now > self.reporter.invariant_told;
        self.reporter.hold_invariant(now);
    }

    /// The live model alone as `invariant`'s arguments (`before` too): input or
    /// a replay can part it from the frame shown, a difference no step made.
    fn invariant_args_alone(&self) -> Vec<Value> {
        let takes = match self.session.global(self.names.invariant) {
            Some(Value::Closure(c)) => c.params.len(),
            _ => 1,
        };
        vec![self.model.clone(); takes]
    }

    /// Whether the live model alone fails `invariant`, silently:
    /// `Some(broken_model)` as for [`Reporter::hold_invariant`].
    pub fn failing_alone(&self) -> Option<bool> {
        self.session.global(self.names.invariant)?;
        // Observation only: a `Debug.log` in the hook already printed live.
        let _mute = functor_lang::suppress_trace();
        let args = self.invariant_args_alone();
        match self.session.call(self.names.invariant, args, &mut FunctorHost) {
            Ok(Value::Bool(true)) => None,
            Ok(Value::Bool(false)) => Some(true),
            _ => Some(false),
        }
    }

    /// A step begins: report a failure an edit exposed on the model it starts
    /// from as the edit's, for this step to settle.
    fn report_exposed(&mut self) {
        self.reporter.invariant_edited = false;
        if std::mem::take(&mut self.reporter.invariant_exposed) {
            self.reporter.clear(INVARIANT_CHANNEL);
            self.check_invariant_of(Self::invariant_args_alone, EXPOSED);
            self.reporter.remember_told(self.model);
        }
    }

    /// A hot reload swapped in the new program. `branched`: it committed a
    /// scrub (keeping the live model); `delta_dropped`: it went back to the
    /// newest frame instead; `replayed`: a counterfactual replay rewrote the
    /// history, and the live model too unless Δ holds input it took since the
    /// frame shown. `failing`: [`Self::failing_alone`] under the old program,
    /// so a model that only the edit fails is reported ([`Self::report_exposed`]).
    pub fn invariant_reloaded(
        &mut self,
        failing: Option<bool>,
        branched: bool,
        delta_dropped: bool,
        replayed: bool,
    ) {
        if delta_dropped || (replayed && self.next.is_empty()) {
            self.reporter.discard_invariant();
        }
        if branched {
            self.reporter.invariant_branched(self.recorder.shown_frame());
        }
        if replayed {
            // Its frame was rewritten. A pending failure has none yet.
            self.reporter.invariant = None;
        }
        let has_invariant = self.session.global(self.names.invariant).is_some();
        // As the history was, so its models still match.
        if let Some(init) = self.session.global(self.names.init) {
            let told_of = self.reporter.invariant_told_of.iter_mut();
            functor_lang::fill_history(told_of.map(|(model, _)| model), &init);
        }
        let now = self.failing_alone();
        if delta_dropped || (replayed && self.next.is_empty()) {
            // Another model, unless a replay left it failing: the same failure.
            let same = failing.is_some() && now.is_some() && !delta_dropped;
            let kept = self.reporter.invariant_told.filter(|_| same);
            self.reporter.invariant_told = kept.max(self.reporter.told_of(self.model));
        }
        self.reporter.remember_told(self.model);
        // Worse than reported, or than before the edit unless that is still to
        // report: passing < raising < failing.
        let told = self.reporter.invariant_told;
        let was_exposed = std::mem::take(&mut self.reporter.invariant_exposed);
        let exposes = now > if was_exposed { told } else { failing.max(told) };
        if exposes || was_exposed {
            self.reporter.invariant_edited = exposes;
        }
        self.reporter.invariant_reloaded(has_invariant);
        if self.reporter.invariant_pending() {
            return;
        }
        // Otherwise a step's failure stays held: a changed model isn't judged alone.
        let settled = now != failing && (told == Some(true) || now.is_none());
        if delta_dropped || branched || replayed || exposes || was_exposed || settled {
            self.resync_invariant();
        }
    }

    /// A hot reload filled the kept model ([`functor_lang::fill_fields`]), to
    /// report after [`Reporter::reset`]. `replayed` as for
    /// [`Self::invariant_reloaded`]: a live model recomputed from the new
    /// `init` has its shapes, so conflicts are gone.
    pub fn model_filled(&mut self, mut report: functor_lang::FillReport, replayed: bool) {
        if replayed && self.next.is_empty() {
            report.conflicts.clear();
        }
        self.reporter.errors.note_filled(report);
    }

    /// Evaluate the game's optional `invariant(model)` on the model the logic
    /// just settled (an `update` mid-drain is not observed — only what `draw`
    /// and the timeline see). A violation reports once when the model ENTERS the failing
    /// state (with the model that broke it) and is left pending, for the
    /// recorded step or the frame's end to settle; it stays quiet while the
    /// model remains broken, and re-arms once the invariant holds. Dry-run replays
    /// (`suppress_outbound`) don't check: their frames aren't the live game.
    fn check_invariant(&mut self) {
        if self.suppress_outbound {
            return;
        }
        if self.session.global(self.names.invariant).is_none() {
            // Kept for the hook's return while the model is one reported.
            if self.reporter.invariant_told.is_some() {
                self.reporter.invariant_told = self.reporter.told_of(self.model);
            }
            return;
        }
        // Input repaired what an edit exposed: what fails now is its own.
        if self.reporter.invariant_exposed && self.failing_alone().is_none() {
            self.reporter.invariant_exposed = false;
            self.reporter.clear(INVARIANT_CHANNEL);
        }
        self.check_invariant_of(Self::invariant_args, "");
    }

    /// [`Self::check_invariant`] on `args`; `why` ends the report.
    fn check_invariant_of(&mut self, args: fn(&Self) -> Vec<Value>, why: &str) {
        let names = self.names;
        let result = self.session.call(names.invariant, args(self), &mut FunctorHost);
        if matches!(result, Ok(Value::Bool(true))) {
            self.reporter.clear(INVARIANT_CHANNEL);
            self.reporter.invariant_told = None;
            return;
        }
        // Still failing since it was reported: nothing to render.
        if self.reporter.reporting(INVARIANT_CHANNEL) {
            return;
        }
        self.reporter.invariant_told = self.failing_alone();
        let args = args(self);
        let model = &*self.model;
        let reporter = &mut *self.reporter;
        let model_failure = matches!(result, Ok(Value::Bool(false)));
        let mut message = match result {
            Ok(Value::Bool(_)) => format!(
                "[functor-lang] `{}` failed — model: {}",
                names.invariant,
                bounded_display(model, INVARIANT_MODEL_CHARS)
            ),
            Ok(other) => format!(
                "[functor-lang] `{}` must return a bool, got {}",
                names.invariant,
                other.kind_name()
            ),
            Err(err) => reporter.render_frame_error(names.invariant, &err),
        };
        message.push_str(why);
        reporter.invariant_held_broken = model_failure;
        reporter.report_keyed(INVARIANT_CHANNEL, message.clone());
        // The first broken model settles, though input repaired it since. Not
        // the first raise: a reload drops that, and must not hide this one.
        if reporter.invariant_pending.as_ref().is_some_and(|r| r.broken_model) {
            return;
        }
        // Now, while the model and the physics world are the ones that failed.
        let condition = model_failure.then(|| {
            // A `Debug.log` in the hook has already printed.
            let _mute = functor_lang::suppress_trace();
            let failed =
                self.session.failed_condition(names.invariant, args, &mut FunctorHost)?;
            let text = reporter.source.text(failed.span)?.to_string();
            Some((text, failed.sides.map(failure_caption::compared)))
        });
        reporter.invariant_pending = Some(InvariantReport {
            message,
            broken_model: model_failure,
            condition: condition.flatten(),
        });
    }

    /// Effects are commands, not data — one stored in the model would make
    /// the pair sniff ambiguous on a later return (see `split_model_effect`).
    /// Every game-logic model write ends here (absorb, the physics phase), so
    /// `before` was already checked and only what changed since is walked:
    /// the warning fires when an Effect lands, not again while it stays.
    fn warn_on_new_effect(&mut self, before: &Value) {
        if contains_new_effect(self.model, before) {
            self.reporter.report_once(
                "[functor-lang] the model contains an Effect value — Effects are commands, \
not data; return them beside the model as `(model, effect)` instead of storing them"
                    .to_string(),
            );
        }
    }

    /// Drain an entry point's effects to a fixed point through `update`.
    fn drain(&mut self, effects: EffectTree) {
        // Only MESSAGE-producing effects need an `update` to receive them —
        // tagger-less physics commands must not be dropped over a missing hook.
        if needs_update(&effects) && self.session.global(self.names.update).is_none() {
            self.reporter.report_once(format!(
                "[functor-lang] effects returned but there is no `let {} = (model, msg) => …` \
to receive their messages; dropping them",
                self.names.update
            ));
            return;
        }
        let mut reports: Vec<String> = Vec::new();
        let deferred = drain_effects(
            self.session,
            self.names.update,
            self.model,
            effects,
            self.effect_runner,
            self.next,
            self.recorder.requests_mut(),
            &mut |message| reports.push(message),
            self.suppress_outbound,
        );
        // Physics queries wait for the post-step drain (end of the frame), so
        // their taggers answer against THIS frame's stepped world.
        self.deferred_queries.extend(deferred);
        for message in reports {
            self.reporter.effect_report(message);
        }
    }

    /// Fire subscription timers over `(prev_tts, tts]` and fold their messages
    /// through `update`, before this frame's `tick` — the message drain seam
    /// (docs/functor-lang.md C4b-2). Subscriptions are recomputed from the current model
    /// each frame, so a model change can silence a timer. Errors report per
    /// message and processing continues.
    fn pump_subscriptions(&mut self, tts: f64) {
        // Advance the window even without subscriptions (or on frame one), so a
        // hot reload that ADDS subscriptions starts from a sane edge.
        let prev = self.prev_tts.replace(tts);
        if !self.has_subscriptions {
            // No subscriptions must not leave a previous program's connections
            // open (a hot reload that dropped them).
            if !self.live_conn_keys.is_empty() {
                self.close_all_connections();
            }
            self.cancel_mic();
            return;
        }
        let subs = match self.session.call(
            self.names.subscriptions,
            vec![self.model.clone()],
            &mut FunctorHost,
        ) {
            Ok(subs) => subs,
            Err(err) => return self.reporter.frame_error(self.names.subscriptions, &err),
        };
        // Reconcile connections EVERY frame — including frame one (before the
        // timer window exists), so a declared connection opens immediately.
        self.reconcile_connections(&subs, tts);
        self.reconcile_mic(&subs);
        // Asset progress also delivers on frame one: a loading screen wants
        // the initial snapshot, not the first change after it.
        self.deliver_asset_progress(&subs);
        self.deliver_job_progress(&subs);
        let Some(prev) = prev else {
            return;
        };
        let msgs = match sub_messages_for_frame(&subs, prev, tts) {
            Ok(msgs) => msgs,
            Err(message) => {
                return self
                    .reporter
                    .report_once(format!("[functor-lang] {message}"))
            }
        };
        for msg in msgs {
            self.fold_update(msg, Provenance::Subscription);
        }
    }

    /// Fire the `Sub.assets` taggers when the shell's loading snapshot changed
    /// since the game last saw it, folding `tagger({loaded, total, failed})`
    /// through `update` — the loading-screen seam. No taggers subscribed
    /// leaves `delivered` unmarked, so a game that adds `Sub.assets` later
    /// (hot reload) still receives the current state on its first frame.
    fn deliver_asset_progress(&mut self, subs: &Value) {
        let Some(progress) = self.asset_progress.clone() else {
            return;
        };
        if self.delivered_asset_progress.as_ref() == Some(&progress) {
            return;
        }
        let taggers = match assets_taggers(subs) {
            Ok(taggers) => taggers,
            Err(message) => {
                return self
                    .reporter
                    .report_once(format!("[functor-lang] {message}"))
            }
        };
        if taggers.is_empty() {
            return;
        }
        let record = asset_progress_value(&progress);
        let mut any_delivered = false;
        for tagger in taggers {
            let msg = match self.session.apply(
                tagger,
                vec![record.clone()],
                "Sub.assets tagger",
                &mut FunctorHost,
            ) {
                Ok(msg) => msg,
                Err(err) => {
                    self.reporter.frame_error("Sub.assets tagger", &err);
                    continue;
                }
            };
            any_delivered = true;
            self.fold_update(msg, Provenance::Subscription);
        }
        // Only mark delivered when a tagger actually received it — an
        // erroring tagger (usually a transient hot-reload state) must not
        // permanently swallow the snapshot.
        if any_delivered {
            // Logged once it lands (a replay reads it before the step's
            // subscriptions, so its place in the log doesn't matter).
            self.next.push(Entry::Delivery {
                op: None,
                arrival: Arrival::Assets(progress.clone()),
            });
            *self.delivered_asset_progress = Some(progress);
        }
    }

    /// Fold `tagger(fraction)` through `update` for each `Job.progress(key,
    /// tagger)` whose job reported a change (or, replaying, as logged), and
    /// log it. A job's result arrives earlier in the frame, so a result and
    /// a report in one frame deliver only the result.
    fn deliver_job_progress(&mut self, subs: &Value) {
        let taggers = match job_progress_taggers(subs) {
            Ok(taggers) => taggers,
            Err(message) => return self.reporter.report_once(format!("[functor-lang] {message}")),
        };
        let mut keys: Vec<&str> = Vec::new();
        for (key, _) in &taggers {
            if !keys.contains(&key.as_str()) {
                keys.push(key);
            }
        }
        let due = self.recorder.requests_mut().progress_due(&keys);
        for (op, key, fraction) in due {
            let mut delivered = false;
            for (_, tagger) in taggers.iter().filter(|(k, _)| *k == key) {
                // An earlier tagger's `update` may have cancelled it.
                if !self.recorder.requests().progress_live(op) {
                    break;
                }
                match self.session.apply(
                    tagger.clone(),
                    vec![Value::Number(fraction)],
                    "Job.progress tagger",
                    &mut FunctorHost,
                ) {
                    Ok(msg) => {
                        delivered = true;
                        self.fold_update(msg, Provenance::Subscription);
                    }
                    Err(err) => self.reporter.frame_error("Job.progress tagger", &err),
                }
            }
            // Like `Sub.assets`: an erroring tagger doesn't swallow it.
            if delivered {
                self.next.push(Entry::Delivery { op: None, arrival: Arrival::JobProgress { op, fraction } });
                let frame = self.recorder.next_frame();
                self.recorder.requests_mut().progress_shown(op, fraction, frame);
            }
        }
    }

    /// The frame's physics phase (docs/physics.md): ask the game what bodies
    /// should exist, reconcile the singleton world to match, and advance it in
    /// fixed substeps. Runs after `tick` so declarations come from the settled
    /// model, and before `render` so `Physics.position`/`Physics.transformed`
    /// in `draw` read the just-stepped world. Returns the number of fixed
    /// substeps taken (0 when there is no `physics` hook or the accumulator
    /// hasn't reached a full step yet).
    ///
    /// A hook that ERRORS (or returns something that is not a `Physics.scene`)
    /// DEGRADES rather than wedging the game: the world keeps the previous
    /// frame's declaration and keeps stepping, and the teaching error is
    /// logged, rate-limited — the same discipline as hot-reload's broken edit, which
    /// keeps the old program running. Wedging is the alternative this replaces:
    /// zero steps means the declaration is never reconciled, so every later
    /// read raises too, forever.
    fn step_physics(&mut self, dts: f32) -> u32 {
        if !self.has_physics {
            return 0;
        }
        let mut steps = None;
        let problem = self.with_physics_scene(|ctx, scene| {
            // The recorded drive (Phase 6): every fixed frame goes through the
            // Timeline, so pause/rewind/replay work.
            let advanced = ctx.physics_rt.advance(scene, dts);
            steps = Some(advanced);
        });
        if let Some(advanced) = steps {
            return self.absorb_advance(advanced);
        }
        // Degraded: keep the previous frame's declaration and keep stepping.
        // Not through `report_once`, a single slot: the command warnings a
        // broken hook provokes would alternate with this every frame.
        let (key, problem) = problem.expect("a frame that did not advance has a problem to report");
        self.reporter.log_gated(
            &key,
            &format!(
                "{problem} — keeping the previous frame's declared world and stepping it. \
The `physics` hook is a pure DECLARATION; physics reads inside it answer with the \
LAST stepped world, so a read of a tag this hook has never declared still raises."
            ),
        );
        let advanced = self.physics_rt.advance_undeclared(dts);
        self.absorb_advance(advanced)
    }

    /// Evaluate the `physics` hook on the current model and hand its declared
    /// scene to `f`. Returns `None` when the hook produced one, or the rendered
    /// problem behind its log key (a raised error, or a return value that is not a
    /// `Physics.scene`) when it did not — the CALLER decides how to report it,
    /// so the live frame and the cold-start prime can differ without the
    /// teaching text drifting apart.
    fn with_physics_scene(
        &mut self,
        f: impl FnOnce(&mut Self, &physics::PhysicsScene),
    ) -> Option<(String, String)> {
        let args = vec![self.model.clone()];
        match self
            .session
            .call(self.names.physics, args, &mut FunctorHost)
        {
            Ok(value) => match physics_scene_value(&value) {
                Some(scene) => {
                    f(self, scene);
                    None
                }
                None => {
                    let problem = format!(
                        "[functor-lang] physics must return Physics.scene(gravity, [body, …]), got {}",
                        value.kind_name()
                    );
                    Some((problem.clone(), problem))
                }
            },
            Err(err) => {
                let at = self.reporter.record_error(self.names.physics, &err);
                Some(gated_error(self.names.physics, &at, &err.message))
            }
        }
    }

    /// Take one [`physics::Advanced`]'s outputs into per-frame state, returning
    /// the substeps simulated. Command effects apply asynchronously (queued at
    /// perform time, applied at the step), so their problems — unknown tag,
    /// queue overflow — surface here, deduped.
    fn absorb_advance(&mut self, advanced: physics::Advanced) -> u32 {
        *self.pending_events = advanced.events;
        *self.physics_frame = advanced.frame;
        for warning in advanced.warnings {
            self.reporter
                .report_once(format!("[functor-lang] {warning}"));
        }
        advanced.steps
    }

    /// Prime the world from the INITIAL model — once, at session start and at
    /// every model reset (restart), never on hot reload (where the world, like
    /// the model, survives). The `physics` hook is evaluated on the current
    /// model and its declaration reconciled with ZERO simulation steps, so the
    /// first frame's `tick` / hook reads answer with the initial declared poses
    /// instead of raising against a world nothing has declared yet.
    ///
    /// The hook is evaluated TWICE, both times declaration-only:
    ///
    /// 1. under a [`PrimingScope`], where a body read answers the identity pose
    ///    instead of raising — the only way a hook that derives one body's
    ///    declaration from another's pose can bootstrap at all;
    /// 2. normally, now that pass 1's bodies exist, so any derived pose is
    ///    declared at its REAL value before the first frame. Without this a
    ///    derived body would be primed at the origin and then jump to its true
    ///    pose on frame 1 — which the divergence rule turns into a teleport (a
    ///    kinematic body would carry that jump into contacts as velocity).
    ///
    /// Neither pass REPORTS: a hook broken at startup surfaces on frame 1
    /// through the degraded path, with the full teaching text, exactly once.
    ///
    /// Deterministic: priming is a pure function of `init`, and it lands before
    /// the timeline's frame-0 keyframe is taken, so replays and rewinds
    /// reproduce it byte-identically with no change to the recording format.
    pub fn prime_physics(&mut self) {
        if !self.has_physics {
            return;
        }
        {
            let _priming = PrimingScope::enter();
            let _ = self.with_physics_scene(|ctx, scene| ctx.physics_rt.prime(scene));
        }
        let _ = self.with_physics_scene(|ctx, scene| ctx.physics_rt.prime(scene));
    }

    /// Close every connection this producer still has open (a reload that
    /// dropped `subscriptions`, or shutdown). CloseKey is queued for each; the
    /// live set is cleared.
    pub fn close_all_connections(&mut self) {
        for key in std::mem::take(self.live_conn_keys) {
            self.recorder.close_connection_key(&key);
            push_conn_command(ConnCommand::CloseKey { key });
        }
        self.connect_retries.clear();
    }

    /// Discard a recording in progress (the sub is gone, a rewind, or the
    /// game quit).
    pub fn cancel_mic(&mut self) {
        if let Some(key) = self.live_mic.take() {
            microphone::push_command(MicCommand::Cancel { key });
        }
    }

    /// Start, send, or discard the shell's recording to match the declared
    /// `Sub.microphone`: `recording` true starts it, false sends the clip,
    /// the sub gone discards it. The first declaration wins. Outbound only,
    /// so a dry run skips it, like connections.
    fn reconcile_mic(&mut self, subs: &Value) {
        if self.suppress_outbound {
            return;
        }
        let declared = match mic_subs(subs) {
            Ok(mics) => mics.into_iter().next(),
            Err(message) => {
                return self
                    .reporter
                    .report_once(format!("[functor-lang] {message}"))
            }
        };
        let declared_key = declared.as_ref().map(|mic| mic.key.clone());
        let wanted = declared.filter(|mic| mic.recording).map(|mic| mic.key);
        if *self.live_mic == wanted {
            return;
        }
        if let Some(key) = self.live_mic.take() {
            microphone::push_command(if declared_key.as_ref() == Some(&key) {
                MicCommand::Stop { key }
            } else {
                MicCommand::Cancel { key }
            });
        }
        if let Some(key) = &wanted {
            microphone::push_command(MicCommand::Start { key: key.clone() });
        }
        *self.live_mic = wanted;
    }

    /// Route a microphone event to the tagger of the `Sub.microphone` keyed
    /// `key` and fold the message through `update`. Taggers are read fresh;
    /// an event for a sub no longer declared is dropped.
    fn deliver_mic_event(&mut self, key: &str, event: &microphone::MicEvent) {
        if !self.has_subscriptions {
            return;
        }
        let subs = match self.session.call(
            self.names.subscriptions,
            vec![self.model.clone()],
            &mut FunctorHost,
        ) {
            Ok(subs) => subs,
            Err(err) => return self.reporter.frame_error(self.names.subscriptions, &err),
        };
        let Some(sub) = mic_subs(&subs)
            .ok()
            .and_then(|mics| mics.into_iter().find(|mic| mic.key == key))
        else {
            return;
        };
        let msg = match self.session.apply(
            sub.tagger,
            vec![mic_event_value(event)],
            "mic event",
            &mut FunctorHost,
        ) {
            Ok(msg) => msg,
            Err(err) => return self.reporter.frame_error("mic event", &err),
        };
        self.fold_update(msg, Provenance::MicEvent);
    }

    /// Open connections newly declared this frame and close ones no longer
    /// declared (keyed by endpoint). Commands go to the shell's connection
    /// manager, drained via `net_drain_conn_commands`. The physics-events
    /// pattern for connections.
    fn reconcile_connections(&mut self, subs: &Value, tts: f64) {
        // A dry-run forward-step (docs/time-travel.md T6b) must not open/close
        // live sockets: connection reconcile is purely OUTBOUND (it feeds
        // nothing back into the model), so suppress it wholesale — the same
        // rule as the drain's outbound arms, keeping the global queues untouched.
        if self.suppress_outbound {
            return;
        }
        let conns = match net_conn_subs(subs) {
            Ok(conns) => conns,
            Err(message) => {
                return self
                    .reporter
                    .report_once(format!("[functor-lang] {message}"))
            }
        };
        // Dedupe by key (first declaration wins its listen/connect role) so a
        // key is opened at most once even if declared twice in one frame.
        let mut declared: HashSet<String> = HashSet::new();
        for conn in &conns {
            if !declared.insert(conn.key.clone()) {
                continue; // already handled this key this frame
            }
            if !self.live_conn_keys.contains(&conn.key) {
                push_conn_command(if conn.listen {
                    ConnCommand::Listen {
                        key: conn.key.clone(),
                        addr: conn.key.clone(),
                    }
                } else {
                    ConnCommand::Connect {
                        key: conn.key.clone(),
                        url: conn.key.clone(),
                    }
                });
                if !conn.listen {
                    self.connect_retries
                        .insert(conn.key.clone(), ConnectRetryState::pending());
                }
            } else if !conn.listen
                && self
                    .connect_retries
                    .get_mut(&conn.key)
                    .is_some_and(|retry| retry.begin_retry_if_due(tts))
            {
                // Native retains failed keys for idempotency, so release the
                // old attempt before either shell opens the next one.
                push_conn_command(ConnCommand::CloseKey { key: conn.key.clone() });
                push_conn_command(ConnCommand::Connect {
                    key: conn.key.clone(),
                    url: conn.key.clone(),
                });
            }
        }
        for key in self.live_conn_keys.iter() {
            if !declared.contains(key) {
                self.recorder.close_connection_key(key);
                push_conn_command(ConnCommand::CloseKey { key: key.clone() });
                self.connect_retries.remove(key);
            }
        }
        *self.live_conn_keys = declared;
    }

    /// Connection upkeep for an event as it arrives (parked or not): the
    /// `Sub.connect` retry state.
    fn note_connection_event(&mut self, key: &str, kind: NetEventKind, conn: i32) {
        let now = self.prev_tts.unwrap_or(0.0);
        if let Some(retry) = self.connect_retries.get_mut(key) {
            match kind {
                NetEventKind::Connected => retry.connected(conn as u64),
                NetEventKind::Disconnected => retry.disconnected(conn as u64, now),
                NetEventKind::Error => retry.failed(now),
                NetEventKind::Message => {}
            }
        }
    }

    /// Route one inbound connection event to the matching key's tagger and fold
    /// the message through `update`. Taggers are read FRESH from the current
    /// `subscriptions(model)` (never cached — a reload rebinds them).
    fn deliver_net_event(&mut self, key: &str, kind: NetEventKind, conn: i32, text: &str) {
        if !self.has_subscriptions {
            return;
        }
        let subs = match self.session.call(
            self.names.subscriptions,
            vec![self.model.clone()],
            &mut FunctorHost,
        ) {
            Ok(subs) => subs,
            Err(err) => return self.reporter.frame_error(self.names.subscriptions, &err),
        };
        let conns = match net_conn_subs(&subs) {
            Ok(conns) => conns,
            Err(message) => {
                return self
                    .reporter
                    .report_once(format!("[functor-lang] {message}"))
            }
        };
        let Some(sub) = conns.into_iter().find(|c| c.key == key) else {
            return; // an event for a no-longer-declared connection: drop it
        };
        let value = net_event_value(kind, conn as u64, text)
            .to_functor_lang()
            .expect("decoded network events contain only JSON-finite map keys");
        let msg = match self
            .session
            .apply(sub.tagger, vec![value], "net event", &mut FunctorHost)
        {
            Ok(msg) => msg,
            Err(err) => return self.reporter.frame_error("net event", &err),
        };
        self.fold_update(msg, Provenance::NetEvent);
    }

    /// Route an interaction the shell detected on an interactive UI widget to
    /// its handler and fold the resulting message through `update`
    /// (docs/ui-interaction.md U2). `handlers` is the table the producer kept
    /// from the `ui(model)` evaluation that built the tree the shell rendered
    /// — slots resolve against exactly what the user saw. A verbatim-msg
    /// handler (a button) ignores the event's payload; a tagger handler is
    /// applied to it (a slider's new value, a text input's new text).
    pub fn deliver_ui_event(&mut self, handlers: &[UiHandler], event: &crate::ui::UiEvent) {
        use crate::ui::UiEventKind;
        // Check the receiver exists before doing any work (the `absorb` rule)
        // — a game with widgets but no `update` gets the teaching error, not
        // a wasted tagger application.
        if self.session.global(self.names.update).is_none() {
            return self.reporter.report_once(format!(
                "[functor-lang] a ui widget produced a message but there is no \
`let {} = (model, msg) => …` to receive it; dropping it",
                self.names.update
            ));
        }
        let Some(handler) = handlers.get(event.slot as usize) else {
            return self.reporter.report_once(format!(
                "[functor-lang] ui event for unknown widget slot {} (the view registered {}) — dropped",
                event.slot,
                handlers.len()
            ));
        };
        let msg = match (handler, &event.kind) {
            (UiHandler::Disabled, _) => {
                return self.reporter.report_once(format!(
                    "[functor-lang] ui event for slot {} refused: the widget is disabled",
                    event.slot
                ));
            }
            (UiHandler::Msg(msg), _) => msg.clone(),
            (UiHandler::Tagger(tagger), UiEventKind::SliderChanged(value)) => {
                match self.session.apply(
                    tagger.clone(),
                    vec![Value::Number(*value)],
                    "ui event tagger",
                    &mut FunctorHost,
                ) {
                    Ok(msg) => msg,
                    Err(err) => return self.reporter.frame_error("ui event tagger", &err),
                }
            }
            (UiHandler::Tagger(tagger), UiEventKind::TextChanged(text)) => {
                match self.session.apply(
                    tagger.clone(),
                    vec![Value::String(std::rc::Rc::from(text.as_str()))],
                    "ui event tagger",
                    &mut FunctorHost,
                ) {
                    Ok(msg) => msg,
                    Err(err) => return self.reporter.frame_error("ui event tagger", &err),
                }
            }
            (UiHandler::Tagger(_), UiEventKind::Clicked) => {
                return self.reporter.report_once(format!(
                    "[functor-lang] ui click for slot {} reached a tagger handler — a click \
carries no payload to tag; dropped",
                    event.slot
                ));
            }
        };
        self.fold_update(msg, Provenance::UiEvent);
    }
}

/// A silencing error sink for the dry-run forward-step's [`Reporter`]: its
/// per-frame errors are throwaway (the live frame already reports them), so
/// they go nowhere.
fn silent_emit(_: &str) {}

/// Where a forward-step's per-step input and effect answers come from.
enum ForwardInputs<'a> {
    /// Caller-supplied input (a ghost script, a test): nothing recorded, so
    /// effects answer with deterministic stand-ins.
    Script(&'a [Vec<RecordedInput>]),
    /// Origin replay (counterfactual rebuild): the bootstrap prefix, then frame
    /// zero onward. Inputs only: it runs edited code, and ops older than the
    /// retention window are pruned, so its effects answer with stand-ins.
    Origin(&'a SceneRecorder),
    /// Branch replay from the selected frame: step `s` is frame `from + s`.
    Log {
        recorder: &'a SceneRecorder,
        from: u64,
    },
}

/// One replayed log item: an input, or an arrival delivered again.
enum Replayed<'a> {
    Input(&'a RecordedInput),
    Delivery(Option<crate::timetravel::OpId>, &'a Arrival),
}

impl<'a> Replayed<'a> {
    /// An entry's replayed item; ops and asset snapshots are consumed
    /// elsewhere (at their effect calls, by the subscriptions).
    fn of(entry: &'a Entry) -> Option<Replayed<'a>> {
        match entry {
            Entry::Input(input) => Some(Replayed::Input(input)),
            Entry::Delivery { arrival: Arrival::Assets(_) | Arrival::JobProgress { .. }, .. } => None,
            Entry::Delivery { op, arrival } => Some(Replayed::Delivery(*op, arrival)),
            Entry::Answer { .. } | Entry::Issued { .. } => None,
        }
    }
}

/// One forward step's log.
enum StepLog<'a> {
    Script(&'a [RecordedInput]),
    /// Logged input, effect ops not checked.
    Inputs(&'a [Entry]),
    Recorded(&'a [Entry]),
    /// Past the input: coast on held state.
    Coast,
}

impl ForwardInputs<'_> {
    fn at(&self, step: usize) -> StepLog<'_> {
        match self {
            ForwardInputs::Script(inputs) => inputs
                .get(step)
                .map_or(StepLog::Coast, |inputs| StepLog::Script(inputs)),
            ForwardInputs::Origin(recorder) => {
                StepLog::Inputs(recorder.replay_entries_at_step(step))
            }
            ForwardInputs::Log { recorder, from } => recorder
                .logged(from + step as u64)
                .map_or(StepLog::Coast, StepLog::Recorded),
        }
    }
}

enum ForwardClock<'a> {
    Fixed { tts: f32, dts: f32 },
    /// Origin replay's recorded clock (prefix-aware).
    Origin(&'a SceneRecorder),
    /// The recorded clock from frame `from` (step `s` is frame `from + s`),
    /// then fixed `dts` steps past the log.
    Log {
        recorder: &'a SceneRecorder,
        from: u64,
        tts: f32,
        dts: f32,
    },
}

impl ForwardClock<'_> {
    fn next(&mut self, step: usize) -> FrameTime {
        match self {
            ForwardClock::Fixed { tts, dts } => {
                *tts += *dts;
                FrameTime {
                    tts: *tts,
                    dts: *dts,
                }
            }
            ForwardClock::Origin(recorder) => recorder
                .replay_frame_time_at_step(step)
                .expect("counterfactual replay clock range was validated"),
            ForwardClock::Log {
                recorder,
                from,
                tts,
                dts,
            } => {
                let time = recorder
                    .frame_time_at(*from + step as u64)
                    .unwrap_or(FrameTime {
                        tts: *tts + *dts,
                        dts: *dts,
                    });
                *tts = time.tts;
                time
            }
        }
    }
}

/// RAII guard for a throwaway dry-run physics world: removes it from the global
/// registry on drop, so a panic in the stepped game code (`session.call` runs the
/// Functor Lang interpreter) can't leak the world. `forward_step_scene` runs repeatedly
/// (every ghost rebuild), and a future `catch_unwind` caller would otherwise
/// accumulate leaked worlds.
struct DryWorld(physics::WorldId);

impl Drop for DryWorld {
    fn drop(&mut self) {
        physics::remove_world(self.0);
    }
}

/// The producer entry the shell / T6d call to run a deterministic headless
/// forward-step (docs/time-travel.md T6b, forward-ghosting). It assembles a
/// DRY-RUN [`FrameCtx`] over entirely THROWAWAY state — a cloned model, a
/// silencing reporter, fresh logs/queues, a [`ReplayEffects`] runner
/// (recorded answers where `inputs` is the log, deterministic stand-ins past it), `suppress_outbound = true`, and (when the game has physics) a
/// throwaway physics world seeded from a snapshot of the live
/// [`physics::DEFAULT_WORLD`], driven by a fresh [`SteppedPhysics::for_world`]
/// and scoped ACTIVE ([`physics::ActiveWorldScope`]) so game-code physics
/// readback and commands resolve against it — then steps the scene forward at
/// the fine `sub_dt` (`steps_per_division` sub-ticks per snapshot), returning
/// the stepped `(model, world-snapshot)` at each of the `divisions` division
/// boundaries.
///
/// The live producer state (model, world, recorder, clock, and the global
/// effect / net / audio queues) is COMPLETELY untouched: the throwaway world
/// is removed before returning, and nothing outbound escapes the suppressed
/// drain. `prev_tts` seeds the subscription-timer window so timers stay
/// continuous through the step; `start_tts` is the fork point's scene time.
#[allow(clippy::too_many_arguments)]
fn forward_step_scene_with_error(
    session: &Session,
    names: &EntryNames,
    model: &Value,
    has_physics: bool,
    has_subscriptions: bool,
    prev_tts: Option<f64>,
    clock: ForwardClock<'_>,
    divisions: usize,
    steps_per_division: usize,
    inputs: ForwardInputs<'_>,
    capture_from_division: usize,
    initial_sampled_input: Option<crate::InputSnapshot>,
) -> (
    Vec<(Value, Option<physics::PhysicsSnapshot>)>,
    Option<String>,
) {
    // Pause the paused-inspector journal for the whole dry run: the
    // forward-projection replays `tick`/`update` over throwaway state, and those
    // calls must NOT land in the live frame's journal (they are not real frame
    // executions). Restored on drop, including on an unwind from stepped game
    // code.
    let _journal_pause = JournalPause::enter();
    // Dry-run physics: snapshot the live world and restore it into a fresh
    // throwaway world, so stepping forward never touches the live world,
    // driver, or timeline. The `DryWorld` guard removes it on drop — including on
    // an unwind from the stepped game code (panic-safe cleanup). `None` when the
    // game has no physics — `step_physics` no-ops and no snapshot is taken.
    // (Caveat: for a physics game whose live world hasn't stepped yet, the
    // snapshot read lazily inserts an empty `DEFAULT_WORLD` — benign, and
    // ghosting only runs during live play when the world already exists.)
    let dry_world = if has_physics {
        physics::with_world(physics::DEFAULT_WORLD, |w| w.checkpoint()).map(|snapshot| {
            let id = physics::create_world([0.0, -9.81, 0.0]);
            physics::with_world(id, |w| {
                w.restore_checkpoint(&snapshot);
            });
            DryWorld(id)
        })
    } else {
        None
    };
    let mut physics_rt = match &dry_world {
        Some(dry) => SteppedPhysics::for_world(dry.0),
        None => SteppedPhysics::new(),
    };
    // Scope game-code physics to the throwaway world for the whole step:
    // readbacks (`Physics.position` / `Physics.transformed` / `Physics.raycast`)
    // in the stepped frame bodies answer against the PROJECTED world, and
    // replayed commands (a recorded kick) apply to it — never the live world.
    let _world_scope = dry_world
        .as_ref()
        .map(|dry| physics::ActiveWorldScope::enter(dry.0));

    let mut model = model.clone();
    let mut physics_frame = 0u64;
    let mut dry_recorder = SceneRecorder::new();
    // A log replay re-delivers logged arrivals to the ops pending where it
    // starts.
    if let ForwardInputs::Log { recorder, from } = &inputs {
        dry_recorder.fork_requests_from(recorder, from.saturating_sub(1));
    }
    let mut effect_runner = ReplayEffects::new();
    let mut deferred_queries: Vec<EffectTree> = Vec::new();
    let mut pending_events: Vec<PhysicsEvent> = Vec::new();
    let mut live_conn_keys: HashSet<String> = HashSet::new();
    let mut connect_retries: HashMap<String, ConnectRetryState> = HashMap::new();
    let mut live_mic: Option<String> = None;
    let mut prev_tts = prev_tts;
    // Throwaway Δ: the forward-step replays `inputs` directly and never
    // records it.
    let mut next: Vec<Entry> = Vec::new();
    // The dry run never tracks assets: no snapshot, throwaway delivered slot.
    let mut delivered_asset_progress: Option<AssetProgress> = None;
    let mut reporter = Reporter::new(
        SpanSource::Single {
            src: String::new(),
            path: String::new(),
        },
        silent_emit,
    );

    let mut result = {
        let mut clock = clock;
        let mut model_revision = 0u64;
        let mut ctx = FrameCtx {
            session,
            names,
            model: &mut model,
            model_revision: &mut model_revision,
            physics_rt: &mut physics_rt,
            physics_frame: &mut physics_frame,
            recorder: &mut dry_recorder,
            effect_runner: &mut effect_runner as &mut dyn EffectRunner,
            deferred_queries: &mut deferred_queries,
            pending_events: &mut pending_events,
            live_conn_keys: &mut live_conn_keys,
            connect_retries: &mut connect_retries,
            live_mic: &mut live_mic,
            prev_tts: &mut prev_tts,
            next: &mut next,
            has_physics,
            has_subscriptions,
            asset_progress: None,
            delivered_asset_progress: &mut delivered_asset_progress,
            suppress_outbound: true,
            reporter: &mut reporter,
        };
        ctx.step_scene_forward(
            divisions,
            steps_per_division,
            |step| inputs.at(step),
            |step| clock.next(step),
            capture_from_division,
            initial_sampled_input,
        )
    };

    // A divergence from the log outranks a game error: past it, nothing is
    // a replay. Divisions from the step where answers stopped lining up on
    // are dropped (a ghost ends there).
    let error = effect_runner
        .finish()
        .map(str::to_string)
        .or_else(|| reporter.last_error());
    if let Some(step) = effect_runner.lost_at() {
        result.truncate((step / steps_per_division).saturating_sub(capture_from_division));
    }
    // Natural drop order (declaration-reverse, also on unwind) restores the
    // world scope FIRST, then `dry_world`'s `Drop` removes the throwaway world
    // — so `active_world()` never points at a removed world.
    (result, error)
}

/// Deterministically project a scene over throwaway state. Runtime errors are
/// intentionally swallowed for visual previews, which simply omit/bound the
/// affected projection; authoritative history replay uses the checked internal
/// result instead.
#[allow(clippy::too_many_arguments)]
pub fn forward_step_scene(
    session: &Session,
    names: &EntryNames,
    model: &Value,
    has_physics: bool,
    has_subscriptions: bool,
    prev_tts: Option<f64>,
    start_tts: f32,
    sub_dt: f32,
    divisions: usize,
    steps_per_division: usize,
    inputs: &[Vec<RecordedInput>],
) -> Vec<(Value, Option<physics::PhysicsSnapshot>)> {
    forward_step_scene_with_error(
        session,
        names,
        model,
        has_physics,
        has_subscriptions,
        prev_tts,
        ForwardClock::Fixed {
            tts: start_tts,
            dts: sub_dt,
        },
        divisions,
        steps_per_division,
        ForwardInputs::Script(inputs),
        0,
        None,
    )
    .0
}

/// Branch replay on a fork (design-systems §3.2): from the selected frame `k`'s
/// recorded model, re-run the recorder's own log for frames `k+1..=k+n` over
/// throwaway state — recorded input, recorded clock, and recorded effect
/// answers consumed at their calls — and return each replayed frame's model
/// and world. The live producer is untouched; the fork's world starts from the
/// live one, so the caller must have just restored `k`. `Err` is the first
/// divergence from the log (or game error): past it, the result is not a
/// replay.
pub fn replay_frames(
    session: &Session,
    names: &EntryNames,
    recorder: &SceneRecorder,
    has_physics: bool,
    has_subscriptions: bool,
    frames: usize,
) -> Result<Vec<(Value, Option<physics::PhysicsSnapshot>)>, String> {
    let (Some(k), Some((_, hi))) = (recorder.current_scene_frame(), recorder.scene_frame_range())
    else {
        return Ok(Vec::new());
    };
    let Some((model, tts, _)) = recorder.recorded_frame(k) else {
        return Ok(Vec::new());
    };
    let n = frames.min((hi - k) as usize);
    let (stepped, error) = forward_step_scene_with_error(
        session,
        names,
        model,
        has_physics,
        has_subscriptions,
        Some(tts),
        ForwardClock::Log {
            recorder,
            from: k + 1,
            tts: tts as f32,
            dts: 1.0 / 60.0,
        },
        n,
        1,
        ForwardInputs::Log {
            recorder,
            from: k + 1,
        },
        0,
        recorder.sampled_input_at_or_before(k),
    );
    error.map_or(Ok(stepped), Err)
}

/// Rebuild the complete retained pure-model timeline under the currently loaded
/// program after a plain-data hot reload. Retained snapshots are old data: using
/// them directly would preserve derived state from the old program (the platformer's
/// already-launched `vy`, for example), so a changed constant could alter only
/// the beginning of a preview and then converge on the old outcome.
///
/// Replay starts from the edited program's actual `init` and is available only
/// while the complete frame-zero input history is retained. Games with an
/// `update` entry point are excluded for now because their model may depend on
/// effect results or UI/network/audio/asset events that the input log does not
/// yet capture. Physics games likewise need historical world replay.
pub fn materialize_counterfactual_history(
    session: &Session,
    names: &EntryNames,
    model: &mut Value,
    recorder: &mut SceneRecorder,
    has_physics: bool,
    has_subscriptions: bool,
    preserve_selected_model: bool,
) -> Result<Option<usize>, String> {
    if has_physics || session.global(names.update).is_some() {
        return Ok(None);
    }
    let Some((lo, _, hi)) = recorder.counterfactual_replay_span()? else {
        return Ok(None);
    };
    let Some(init) = session.global(names.init) else {
        return Ok(None);
    };
    let recorded_frames = hi as usize + 1;
    let prefix_len = recorder.replay_prefix_len();
    let steps = prefix_len + recorded_frames;
    let (stepped, replay_error) = forward_step_scene_with_error(
        session,
        names,
        &init,
        false,
        has_subscriptions,
        None,
        ForwardClock::Origin(recorder),
        steps,
        1,
        ForwardInputs::Origin(recorder),
        prefix_len + lo as usize,
        None,
    );
    if let Some(error) = replay_error {
        return Err(format!(
            "counterfactual history replay failed; retained old snapshots: {error}"
        ));
    }
    let rebuilt: Vec<Value> = stepped.into_iter().map(|(model, _)| model).collect();
    let selected_override = preserve_selected_model.then(|| model.clone());
    let Some(selected) =
        recorder.materialize_counterfactual_history(&rebuilt, selected_override.as_ref())?
    else {
        return Err(
            "counterfactual history replay produced an incomplete timeline; retained old snapshots"
                .to_string(),
        );
    };
    *model = selected;
    recorder.fill_step_base(&init);
    Ok(Some(recorded_frames))
}

/// Forward-ghosting (docs/time-travel.md T6d): the shared producer body behind
/// both shells' `GameProducer::ghost_frames`. Step the scene forward over a
/// window of `divisions` divisions, each `dt` wide, from `start_tts` (a dry run
/// over throwaway state via [`forward_step_scene`] — the live producer is
/// untouched), then `draw` each stepped model at its division-boundary time —
/// with that division's stepped WORLD snapshot scoped active, so
/// `Physics.transformed` / `Physics.position` in `draw` render the projected
/// poses — and return the frames, each PAIRED with the division-boundary
/// [`FrameTime`] it was drawn at (`dts = 0`: a still of the future), for the
/// shell to composite — each at its own time, so render-time animation (the
/// skinned-skeleton pose) advances through the strobe. To keep velocity-integrated
/// motion (the platformer's jump) faithful, each division is advanced in FINE
/// `sub_dt = 1/60` sub-steps (`steps_per_division ≈ dt / sub_dt`) and sampled
/// only at the boundary, so the strobe still has `divisions` frames but each is
/// accurate integration. Division `div` draws at
/// `tts = start_tts + (div+1)*steps_per_division*sub_dt`, matching the time
/// `forward_step_scene` stepped the model to (the same f32 arithmetic). The
/// projected frame retains its authored camera; pin/follow policy belongs to
/// the shell's compositor so frame introspection and camera-based culling stay
/// truthful. A draw that errors or doesn't return a Frame is skipped, so the
/// result may be shorter than `divisions`.
///
/// `script_inputs` selects the input source (docs/time-travel.md F2). When
/// `Some`, the ghost forward-steps from `model` (the live anchor — K is NOT
/// resolved from the recorder) replaying the caller-supplied SCRIPT slice, so the
/// strobe is the *scripted* trajectory under the current code. When `None`, the
/// T6d behavior: resolve K and replay the recorder's own log.
#[allow(clippy::too_many_arguments)]
pub fn ghost_frames(
    session: &Session,
    names: &EntryNames,
    model: &Value,
    recorder: &SceneRecorder,
    has_physics: bool,
    has_subscriptions: bool,
    prev_tts: Option<f64>,
    divisions: usize,
    dt: f32,
    start_tts: f64,
    script_inputs: Option<&[Vec<RecordedInput>]>,
) -> Vec<(Frame, FrameTime)> {
    // Replay the recorded inputs for the frames AFTER the fork point K, so a
    // recorded jump/run ghosts (docs/time-travel.md T6b). The input log is
    // per-rendered-frame = per-fine-step (both 1/60), so it feeds the fine
    // step index directly. Beyond the recorded window the step coasts. Under
    // F2 (`script_inputs = Some`) the caller's per-fine-step script slice is
    // used directly, forward-stepping from the current anchor model. The
    // recorded log carries its effect answers, so the ghost reproduces them.
    // Fine sub-step at 1/60; round the division width to a whole number of
    // sub-steps (≥1). At the default 8 divisions over a ~2s window that's
    // dt = 0.25 → ~15 fine steps per division. Inside the recorded log the
    // steps take its recorded clock, so recorded answers line up.
    let sub_dt = 1.0f32 / 60.0;
    let fixed = ForwardClock::Fixed {
        tts: start_tts as f32,
        dts: sub_dt,
    };
    let (inputs, clock) = match (script_inputs, recorder.current_scene_frame()) {
        (Some(slice), _) => (ForwardInputs::Script(slice), fixed),
        (None, Some(k)) => (
            ForwardInputs::Log {
                recorder,
                from: k + 1,
            },
            ForwardClock::Log {
                recorder,
                from: k + 1,
                tts: start_tts as f32,
                dts: sub_dt,
            },
        ),
        (None, None) => (ForwardInputs::Script(&[]), fixed),
    };
    let steps_per_division = ((dt / sub_dt).round() as usize).max(1);
    let sampled_input = recorder
        .current_scene_frame()
        .and_then(|frame| recorder.sampled_input_at_or_before(frame));
    let stepped = forward_step_scene_with_error(
        session,
        names,
        model,
        has_physics,
        has_subscriptions,
        // The projection starts at the selected frame's time. In particular,
        // a scrubbed preview must not seed subscription windows from the old
        // live tail's `prev_tts`.
        recorder.current_scene_frame_tts().or(prev_tts),
        clock,
        divisions,
        steps_per_division,
        inputs,
        0,
        sampled_input,
    )
    .0;
    // Ghost draws must read the PROJECTED world: `Physics.transformed` /
    // `Physics.position` in `draw` resolve against the active world, so each
    // division's stepped world snapshot is restored into a throwaway world
    // scoped active for that division's draw — otherwise every ghost frame
    // would render physics bodies at the paused LIVE pose. One throwaway world
    // is reused across divisions (each restore overwrites it); the `DryWorld`
    // guard removes it on every exit path.
    let draw_world = stepped
        .iter()
        .any(|(_, w)| w.is_some())
        .then(|| DryWorld(physics::create_world([0.0, -9.81, 0.0])));
    let mut frames = Vec::with_capacity(stepped.len());
    for (i, (model_i, world_i)) in stepped.iter().enumerate() {
        let _world_scope = match (&draw_world, world_i) {
            (Some(dry), Some(snapshot)) => {
                physics::with_world(dry.0, |w| {
                    w.restore_checkpoint(snapshot);
                });
                Some(physics::ActiveWorldScope::enter(dry.0))
            }
            _ => None,
        };
        // Match forward_step_scene's f32 division-boundary tts exactly, so
        // each redrawn frame's tts equals the tts its model was stepped at.
        let tts = start_tts as f32 + (i as f32 + 1.0) * steps_per_division as f32 * sub_dt;
        let args = draw_args(session, names.draw, model_i.clone(), tts as f64, 0.0);
        // A draw error or non-Frame return for a division is skipped, not fatal.
        if let Ok(value) = session.call(names.draw, args, &mut FunctorHost) {
            if let Some(frame) = frame_value(&value) {
                frames.push((frame.clone(), FrameTime { dts: 0.0, tts }));
            }
        }
        // Draw-eval handlers (Frame.withUiTarget widgets) are display-only;
        // an auxiliary draw must not leave them for the next live drain.
        let _ = take_ui_handlers();
    }
    frames
}

/// Backward-trailing (docs/time-travel.md T6e): the shared producer body behind
/// both shells' `GameProducer::history_frames`, and the mirror image of
/// [`ghost_frames`]. Where the forward side SIMULATES a projection, this side
/// simulates NOTHING — the past already happened, so it is *reconstructed* from
/// the recorder's rings: seek back over a window of `divisions` divisions, each
/// `dt` wide, from the selected frame, and `draw` each recorded model at ITS
/// recorded `tts` — with that frame's RECORDED physics world restored into a
/// throwaway world and scoped active for the draw, so `Physics.transformed` /
/// `Physics.position` in `draw` render the poses the bodies actually had, not
/// the live ones (the same `DryWorld` discipline `ghost_frames` uses for
/// projected worlds).
///
/// Frames come back NEAREST-PAST-FIRST (`[t-1, t-2, …]`), so index 0 is
/// adjacent to the anchor — the ordering [`crate::trajectory::frame_preview`]
/// needs to diff a backward track against the live frame. Each is paired with
/// the `FrameTime` it was drawn at (`dts = 0`: a still of the past).
///
/// The window is CLIPPED, never extrapolated: the walk stops at the ring's
/// oldest recorded frame (`lo`), so a 5-second window over 1 second of history
/// yields 1 second of trail. Frames whose `draw` errors, or that resolve to a
/// frame already emitted (a window finer than the recording cadence), are
/// skipped — so the result may be shorter than `divisions`.
#[allow(clippy::too_many_arguments)]
pub fn history_frames(
    session: &Session,
    names: &EntryNames,
    recorder: &SceneRecorder,
    physics: &SteppedPhysics,
    has_physics: bool,
    divisions: usize,
    dt: f32,
) -> Vec<(Frame, FrameTime)> {
    let Some(anchor) = recorder.current_scene_frame() else {
        return Vec::new();
    };
    let Some((lo, _hi)) = recorder.scene_frame_range() else {
        return Vec::new();
    };
    let Some((_, anchor_tts, _)) = recorder.recorded_frame(anchor) else {
        return Vec::new();
    };

    // Resolve each division boundary to the recorded frame whose `tts` is
    // closest at or before it, walking back from the anchor. The rings are
    // per-rendered-frame and `tts` is monotonic within a branch, so one
    // continuous backward scan visits each frame at most once.
    let mut picks: Vec<u64> = Vec::with_capacity(divisions);
    let mut cursor = anchor;
    for div in 1..=divisions {
        let target = anchor_tts - (div as f64) * dt as f64;
        // Walk back while the previous frame is still at or after the target,
        // so we land on the newest frame whose tts <= target.
        while cursor > lo {
            let Some((_, tts, _)) = recorder.recorded_frame(cursor) else {
                break;
            };
            if tts <= target {
                break;
            }
            cursor -= 1;
        }
        // A division that resolves to a frame we already emitted (or to the
        // anchor itself) adds a zero-length track segment; skip it.
        if cursor == anchor || picks.last() == Some(&cursor) {
            if cursor == lo {
                break; // clipped at the ring's floor — nothing older exists
            }
            continue;
        }
        picks.push(cursor);
        if cursor == lo {
            break;
        }
    }
    recorded_frames(session, names, recorder, physics, has_physics, &picks)
        .into_iter()
        .map(|(_, frame, time)| (frame, time))
        .collect()
}

/// The condition behind the latest failure, and the fields the step recorded
/// as `frame` changed, or that an edit exposed it.
pub fn failure_details(
    recorder: &SceneRecorder,
    reporter: &Reporter,
    frame: u64,
) -> FailureDetails {
    let condition = reporter.invariant_condition.clone();
    if reporter.invariant().is_some_and(|v| v.message.ends_with(EXPOSED)) {
        let said = EXPOSED.trim_matches([' ', '(', ')']).to_string();
        return FailureDetails { condition, changed: vec![said] };
    }
    let before = frame.checked_sub(1).and_then(|frame| recorder.step_base(frame));
    let changed = match (before, recorder.recorded_frame(frame).map(|(model, ..)| model)) {
        (Some(before), Some(after)) => {
            let condition = condition.as_ref().map_or("", |(text, _)| text);
            failure_caption::changed_fields(before, after, condition)
        }
        _ => Vec::new(),
    };
    FailureDetails { condition, changed }
}

/// Redraw exactly the recorded frames `picks`, NEWEST FIRST, each returned
/// with its number: one whose `draw` errors is skipped, and the first whose
/// physics world was pruned ends the list. Nothing is seeked or simulated.
pub fn recorded_frames(
    session: &Session,
    names: &EntryNames,
    recorder: &SceneRecorder,
    physics: &SteppedPhysics,
    has_physics: bool,
    picks: &[u64],
) -> Vec<(u64, Frame, FrameTime)> {
    // One throwaway world reused across divisions (each restore overwrites
    // it); the `DryWorld` guard removes it on every exit path. Built only when
    // the game has physics AND something is actually restorable.
    let physics_range = has_physics.then(|| physics.seekable_range()).flatten();
    let draw_world =
        physics_range.map(|_| DryWorld(physics::create_world([0.0, -9.81, 0.0])));

    let mut frames = Vec::with_capacity(picks.len());
    for &pick in picks {
        let Some((model, tts, world_frame)) = recorder.recorded_frame(pick) else {
            continue;
        };
        let _world_scope = match (&draw_world, physics_range) {
            (Some(dry), Some((flo, fhi))) => {
                if world_frame < flo {
                    // Pruned from the WORLD history even though the model ring
                    // still has this frame (the two rings count different
                    // units — rendered vs fixed frames — so they can disagree
                    // near the floor). Drawing it anyway would resolve
                    // `Physics.transformed` against the LIVE world and present
                    // the CURRENT pose as recorded fact. Refuse instead: every
                    // older pick is pruned too, so the window clips here — the
                    // same exact-or-refused rule the coupled seek uses.
                    break;
                }
                if world_frame > fhi {
                    // Nothing stepped after this frame, so its end-of-frame
                    // world IS the live world — no restore needed (the
                    // `physics_seek_target` "already the live append" case).
                    None
                } else {
                    physics
                        .restore_recorded_into(world_frame, dry.0)
                        .then(|| physics::ActiveWorldScope::enter(dry.0))
                }
            }
            _ => None,
        };
        let args = draw_args(session, names.draw, model.clone(), tts, 0.0);
        // Resolve `draw` through the ROLE's entry names, exactly as
        // `ghost_frames` does. A multi-entry project binds `clientDraw` /
        // `serverDraw`, so a hardcoded "draw" would fail every call — and
        // since a failed draw is deliberately skipped rather than fatal, the
        // backward trail would silently come back EMPTY instead of erroring.
        if let Ok(value) = session.call(names.draw, args, &mut FunctorHost) {
            if let Some(frame) = frame_value(&value) {
                frames.push((
                    pick,
                    frame.clone(),
                    FrameTime {
                        dts: 0.0,
                        tts: tts as f32,
                    },
                ));
            }
        }
        // Draw-eval handlers (Frame.withUiTarget widgets) are display-only;
        // an auxiliary draw must not leave them for the next live drain.
        let _ = take_ui_handlers();
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_retry_backoff_is_bounded_exponential_and_infinite() {
        let first_ten = (1..=10).map(connect_retry_delay_seconds).collect::<Vec<_>>();
        assert_eq!(first_ten, vec![0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 8.0, 8.0, 8.0, 8.0]);
        assert_eq!(connect_retry_delay_seconds(u32::MAX), 8.0);
    }

    #[test]
    fn successful_connect_resets_the_backoff() {
        let mut retry = ConnectRetryState::pending();
        retry.failed(10.0);
        assert!(!retry.begin_retry_if_due(10.249));
        assert!(retry.begin_retry_if_due(10.25));
        retry.failed(10.25);
        assert!(!retry.begin_retry_if_due(10.749));
        assert!(retry.begin_retry_if_due(10.75));
        retry.connected(42);
        retry.disconnected(42, 20.0);
        assert!(!retry.begin_retry_if_due(20.249));
        assert!(retry.begin_retry_if_due(20.25));
    }

    #[test]
    fn retry_deadline_preserves_remaining_delay_across_timeline_rebase() {
        let mut retries = HashMap::from([("endpoint".to_string(), ConnectRetryState::pending())]);
        let retry = retries.get_mut("endpoint").unwrap();
        retry.failed(10.0);
        rebase_connect_retry_deadlines(&mut retries, Some(10.0), Some(2.0));
        let retry = retries.get_mut("endpoint").unwrap();
        assert!(!retry.begin_retry_if_due(2.249));
        assert!(retry.begin_retry_if_due(2.25));
    }
    use crate::functor_lang_prelude::UiHandler;
    use crate::ui::{UiEvent, UiEventKind};

    /// A minimal MVU game with one message per widget shape: a verbatim msg
    /// (the button contract) and taggers over a number / a string (the
    /// slider / text-input contracts). The `expect*` globals are the models
    /// the tests assert against (compared via `Display`, so the expectation
    /// is built by the same evaluator as the result).
    const SRC: &str = "\
        type Msg = | Inc | SetN(n: Float) | SetS(s: String)\n\
        type Model = { count: Float, n: Float, s: String }\n\
        let init = { count: 0.0, n: 0.0, s: \"\" }\n\
        let update = (m: Model, msg: Msg) =>\n\
          match msg with\n\
          | Inc => { m with count: m.count + 1.0 }\n\
          | SetN(n) => { m with n: n }\n\
          | SetS(s) => { m with s: s }\n\
        let incMsg = Inc\n\
        let setN = (v) => SetN(v)\n\
        let setS = (v) => SetS(v)\n\
        let expectInc = { count: 1.0, n: 0.0, s: \"\" }\n\
        let expectSlider = { count: 0.0, n: 0.7, s: \"\" }\n\
        let expectText = { count: 0.0, n: 0.0, s: \"hi\" }\n";

    fn load_session() -> (Session, Value) {
        let project = functor_lang::project::load_single_source("game", SRC)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let model = session.global("init").expect("init");
        (session, model)
    }

    #[test]
    fn entry_names_resolve_the_prefix_as_camel_case() {
        let names = EntryNames::with_prefix("server");
        assert_eq!(names.init, "serverInit");
        assert_eq!(names.tick, "serverTick");
        assert_eq!(names.draw, "serverDraw");
        assert_eq!(names.update, "serverUpdate");
        assert_eq!(names.input, "serverInput");
        assert_eq!(names.sampled_input, "serverSampledInput");
        assert_eq!(names.mouse_move, "serverMouseMove");
        assert_eq!(names.mouse_wheel, "serverMouseWheel");
        assert_eq!(names.mouse_button, "serverMouseButton");
        assert_eq!(names.subscriptions, "serverSubscriptions");
        assert_eq!(names.physics, "serverPhysics");
        assert_eq!(names.sound_scape, "serverSoundScape");
        assert_eq!(names.ui, "serverUi");
        assert_eq!(names.webview, "serverWebview");
        // Empty/absent prefix = the classic unprefixed contract.
        assert_eq!(EntryNames::with_prefix(""), EntryNames::UNPREFIXED);
        // Interned: rebuilding the same prefix (every hot reload) reuses the
        // same leaked names instead of growing the table.
        assert!(std::ptr::eq(EntryNames::with_prefix("server").tick, names.tick));
    }

    /// The module form of the same rule: an inline-module role's bindings are
    /// the block's members, under its CANONICAL path — and interned just as
    /// the prefixed ones are, so hot reloads don't grow the table.
    #[test]
    fn entry_names_resolve_a_module_as_its_members() {
        let names = EntryNames::in_module("Server");
        assert_eq!(names.init, "Server.init");
        assert_eq!(names.tick, "Server.tick");
        assert_eq!(names.draw, "Server.draw");
        assert_eq!(names.sampled_input, "Server.sampledInput");
        assert_eq!(names.sound_scape, "Server.soundScape");
        // A sibling file's block canonicalizes file-qualified.
        assert_eq!(EntryNames::in_module("Utils.Grid").tick, "Utils.Grid.tick");
        assert!(std::ptr::eq(EntryNames::in_module("Server").tick, names.tick));
    }

    /// A module role resolves against the LINKED project, so the canonical
    /// path comes from the lowerer — and an unknown block is an error naming
    /// the file's real ones, not a pile of missing bindings.
    #[test]
    fn a_module_role_resolves_against_the_projects_blocks() {
        let src = "module Server {\n  let init = 0.0\n}\nmodule Client {\n  let init = 1.0\n}\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let names = EntryRole::Module("Server".to_string())
            .resolve("game.fun", &project)
            .expect("the block resolves");
        assert_eq!(names.init, "Server.init");
        let err = EntryRole::Module("Sever".to_string())
            .resolve("game.fun", &project)
            .expect_err("an unknown block is refused");
        assert!(err.contains("game.fun"), "{err}");
        assert!(err.contains("module Sever"), "{err}");
        assert!(err.contains("it declares: Server, Client"), "{err}");
        // A prefix role needs no project lookup.
        assert_eq!(
            EntryRole::Prefix("server".to_string())
                .resolve("game.fun", &project)
                .expect("a prefix always resolves"),
            EntryNames::with_prefix("server")
        );
    }

    /// Link `files` (entry first) under the engine prelude and validate the
    /// plain role's contract.
    fn contract_of(files: &[(&str, &str)]) -> Result<(EntryNames, GameContract), String> {
        let project = functor_lang::project::load_sources_with_bundled_modules(
            files
                .iter()
                .map(|(path, src)| (std::path::PathBuf::from(path), src.to_string()))
                .collect(),
            &functor_prelude::bundled_modules(),
        )
        .map_err(|e| e.render())?;
        let names = EntryRole::Prefix(String::new()).resolve("game.fun", &project)?;
        let session = Session::load(&project.module, &mut FunctorHost)
            .map_err(|f| f.error.message)?;
        let contract = validate_contract("game.fun", &session, &names)?;
        Ok((names, contract))
    }

    const GAME: &str = "let init = { level: 0.0 }\n\
        let tick = (m, dt, tts) => m\n\
        let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";

    const OPTIONS: &str = "let config = Config.create() |> Config.xr(Xr.create() |> \
Xr.refreshRate(90))\n\
        let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.foveation(if m.level > 0.0 then Xr.Low else Xr.High))\n";

    #[test]
    fn config_and_settings_are_read_at_load() {
        use crate::runtime_settings::FoveationLevel;
        let game = format!("{GAME}{OPTIONS}");
        let (names, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        assert_eq!((names.config, names.settings), ("config", "settings"));
        assert_eq!(contract.config.unwrap().xr.refresh_rate, Some(90.0));
        assert_eq!(
            contract.settings.unwrap().xr.foveation,
            Some(FoveationLevel::High)
        );
        // Both optional.
        let (_, bare) = contract_of(&[("game.fun", GAME)]).expect("loads");
        assert!(bare.config.is_none() && bare.settings.is_none());
    }

    /// `GAME` plus `hook`, loaded and contract-checked: its session, names,
    /// and a reporter that records step errors.
    fn pointing_game(hook: &str) -> (Session, EntryNames, Reporter) {
        let source = format!("{GAME}{hook}");
        let project = functor_lang::project::load_sources_with_bundled_modules(
            vec![(std::path::PathBuf::from("game.fun"), source.clone())],
            &functor_prelude::bundled_modules(),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let names = EntryNames::UNPREFIXED;
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("{}", f.error.message));
        validate_contract("game.fun", &session, &names).expect("valid");
        let reporter = Reporter::new(
            SpanSource::Single { src: source, path: "game.fun".into() },
            |_| {},
        );
        (session, names, reporter)
    }

    fn level(n: f64, name: &str) -> Value {
        Value::Record(std::rc::Rc::new(vec![
            ("level".to_string(), Value::Number(n)),
            ("name".to_string(), Value::String(name.into())),
        ]))
    }

    /// `pointingAt` answers on demand: nothing without the hook, `None` or
    /// the game's name for the target, cut to the capsule's cap.
    #[test]
    fn pointing_at_names_the_games_target() {
        let (session, names, mut reporter) = pointing_game("");
        assert_eq!(pointing_at(&session, &names, &level(1.0, "x"), 7, &mut reporter), None);

        let hook = "let pointingAt = (m) => if m.level > 0.0 then Option.Some(m.name) else \
Option.None\n";
        let (session, names, mut reporter) = pointing_game(hook);
        assert_eq!(pointing_at(&session, &names, &level(0.0, "x"), 7, &mut reporter), None);
        assert_eq!(
            pointing_at(&session, &names, &level(1.0, "panel:tasks"), 7, &mut reporter).as_deref(),
            Some("panel:tasks")
        );
        // 3-byte chars: cut at the char boundary below the cap.
        let long = "€".repeat(100);
        let cut = pointing_at(&session, &names, &level(1.0, &long), 7, &mut reporter).unwrap();
        assert_eq!(cut.len(), MAX_POINTING_AT - 1);
        assert!(long.starts_with(&cut));
        assert_eq!(reporter.errors().state().count, 0);
    }

    /// A failing hook (raising, or answering the wrong type) answers `None`
    /// and is a step error at the frame shown, but fails no step: reading
    /// `/state` can't make a game fail.
    #[test]
    fn a_failing_pointing_at_is_a_step_error_that_fails_no_step() {
        let hook = "let pointingAt = (m) => if m.level > 1.0 then Option.Some(m.level) else if \
m.level > 0.0 then Option.Some(m.name) else Option.None\n";
        let (session, names, mut reporter) = pointing_game(hook);
        reporter.begin_step(1);
        let unnamed = Value::Record(std::rc::Rc::new(vec![(
            "level".to_string(),
            Value::Number(1.0),
        )]));
        assert_eq!(pointing_at(&session, &names, &unnamed, 7, &mut reporter), None);
        assert_eq!(pointing_at(&session, &names, &level(2.0, "x"), 7, &mut reporter), None);
        let errors = reporter.errors().state();
        assert_eq!((errors.count, errors.failing), (2, false));
        assert_eq!(errors.last[0].entry, "pointingAt");
        assert_eq!(errors.last[0].frame, 7, "the frame shown, not the step's");
        assert!(errors.last[0].at.starts_with("game.fun:"), "{:?}", errors.last[0]);
        assert!(errors.last[1].message.contains("Option.t<string>"), "{:?}", errors.last[1]);
        assert_eq!(reporter.errors().first_step_ok(), Some(true));
    }

    /// The contract checks the hook at load: one parameter, and an
    /// `Option.t<string>` answer on `init` when it answers.
    #[test]
    fn pointing_at_is_checked_at_load() {
        let err = contract_of(&[("game.fun", &format!("{GAME}let pointingAt = (m, x) => Option.None\n"))])
            .err()
            .unwrap();
        assert!(err.contains("`pointingAt` must take 1 parameter"), "{err}");
        let err = contract_of(&[("game.fun", &format!("{GAME}let pointingAt = (m) => \"crate\"\n"))])
            .err()
            .unwrap();
        assert!(err.contains("`pointingAt` must return an Option.t<string>"), "{err}");
        assert!(err.contains("crate"), "{err}");
        let err = contract_of(&[(
            "game.fun",
            &format!("{GAME}let pointingAt = (m) => Option.Some(m.level)\n"),
        )])
        .err()
        .unwrap();
        assert!(err.contains("Option.t<string>"), "{err}");
        // Raising on `init` is left to the reads: it loads.
        contract_of(&[("game.fun", &format!("{GAME}let pointingAt = (m) => m.missing\n"))])
            .expect("loads");
    }

    /// Role forms resolve it like every other entry point.
    #[test]
    fn pointing_at_resolves_through_a_role() {
        assert_eq!(EntryNames::with_prefix("client").pointing_at, "clientPointingAt");
        assert_eq!(EntryNames::in_module("Client").pointing_at, "Client.pointingAt");
        assert!(EntryNames::UNPREFIXED.hooks().contains(&"pointingAt"));
    }

    #[test]
    fn a_misplaced_knob_is_a_teaching_error_at_load() {
        let config_foveation = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> Xr.foveation(Xr.Low))\n"
        );
        let err = contract_of(&[("game.fun", &config_foveation)]).err().unwrap();
        assert!(err.contains("`Xr.foveation`") && err.contains("settings"), "{err}");
        let settings_rate = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.refreshRate(90))\n"
        );
        let err = contract_of(&[("game.fun", &settings_rate)]).err().unwrap();
        assert!(err.contains("`Xr.refreshRate`") && err.contains("config"), "{err}");
        let config_toggle = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> \
Xr.passthroughEnabled(true))\n"
        );
        let err = contract_of(&[("game.fun", &config_toggle)]).err().unwrap();
        assert!(err.contains("`Xr.passthroughEnabled`") && err.contains("settings"), "{err}");
        let settings_request = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.passthrough(true))\n"
        );
        let err = contract_of(&[("game.fun", &settings_request)]).err().unwrap();
        assert!(err.contains("`Xr.passthrough`") && err.contains("config"), "{err}");
        let settings_scene = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.scene(true))\n"
        );
        let err = contract_of(&[("game.fun", &settings_scene)]).err().unwrap();
        assert!(err.contains("`Xr.scene`") && err.contains("config"), "{err}");
        let settings_floor = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.floorLocked(true))\n"
        );
        let err = contract_of(&[("game.fun", &settings_floor)]).err().unwrap();
        assert!(err.contains("`Xr.floorLocked`") && err.contains("config"), "{err}");
    }

    #[test]
    fn scene_is_requested_in_config() {
        let game = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> Xr.scene(true))\n"
        );
        let (_, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        assert!(crate::runtime_settings::scene_requested(contract.config));
        let (_, bare) = contract_of(&[("game.fun", GAME)]).expect("loads");
        assert!(!crate::runtime_settings::scene_requested(bare.config));
    }

    #[test]
    fn msaa_is_requested_in_config() {
        let config = |samples: &str| {
            format!(
                "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> \
Xr.msaa({samples}))\n"
            )
        };
        let (_, contract) = contract_of(&[("game.fun", &config("4"))]).expect("loads");
        assert_eq!(contract.config.unwrap().xr.msaa, Some(4));
        let err = contract_of(&[("game.fun", &config("3"))]).err().unwrap();
        assert!(err.contains("1, 2 or 4"), "{err}");
        let settings = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.msaa(4))\n"
        );
        let err = contract_of(&[("game.fun", &settings)]).err().unwrap();
        assert!(err.contains("`Xr.msaa`") && err.contains("config"), "{err}");
    }

    #[test]
    fn floor_locked_is_requested_in_config() {
        let game = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> Xr.floorLocked(true))\n"
        );
        let (_, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        assert!(crate::runtime_settings::floor_locked_requested(contract.config));
        let (_, bare) = contract_of(&[("game.fun", GAME)]).expect("loads");
        assert!(!crate::runtime_settings::floor_locked_requested(bare.config));
    }

    #[test]
    fn passthrough_is_requested_in_config_and_toggled_in_settings() {
        let game = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> Xr.passthrough(true))\n\
            let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.passthroughEnabled(m.level > 0.0))\n"
        );
        let (_, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        assert!(contract.config.unwrap().xr.passthrough);
        assert_eq!(contract.settings.as_ref().unwrap().xr.passthrough, Some(false));
        assert!(!crate::runtime_settings::passthrough_wanted(
            contract.config,
            contract.settings.as_ref()
        ));
    }

    #[test]
    fn stream_depth_is_a_live_setting() {
        let settings = |options: &str| {
            format!(
                "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.streamDepth({options}))\n"
            )
        };
        let game = settings("{ url: \"http://127.0.0.1:9000/frames\", hz: 15.0 }");
        let (_, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        assert_eq!(
            contract.settings.unwrap().xr.stream_depth,
            Some(crate::runtime_settings::SensorStreamSettings {
                url: "http://127.0.0.1:9000/frames".to_string(),
                hz: 15.0,
            })
        );
        let err = contract_of(&[("game.fun", &settings("{ url: \"http://h/\", hz: 0.0 }"))])
            .err()
            .unwrap();
        assert!(err.contains("hz must be a positive number"), "{err}");
        let err = contract_of(&[("game.fun", &settings("{ url: \"https://h/\", hz: 5.0 }"))])
            .err()
            .unwrap();
        assert!(err.contains("http:// URL"), "{err}");
        let config = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> \
Xr.streamDepth({{ url: \"http://h/\", hz: 5.0 }}))\n"
        );
        let err = contract_of(&[("game.fun", &config)]).err().unwrap();
        assert!(err.contains("`Xr.streamDepth`") && err.contains("settings"), "{err}");
    }

    #[test]
    fn stream_camera_is_a_live_setting() {
        let game = format!(
            "{GAME}let settings = (m) => Settings.create() |> Settings.xr(Xr.create() |> \
Xr.streamCamera({{ url: \"http://127.0.0.1:9001/camera\", hz: 5.0 }}))\n"
        );
        let (_, contract) = contract_of(&[("game.fun", &game)]).expect("loads");
        let settings = contract.settings.unwrap();
        assert_eq!(
            settings.xr.stream_camera,
            Some(crate::runtime_settings::SensorStreamSettings {
                url: "http://127.0.0.1:9001/camera".to_string(),
                hz: 5.0,
            })
        );
        assert!(stream_camera_warning(None, &settings).unwrap().contains("Xr.passthrough(true)"));
        let config = format!(
            "{GAME}let config = Config.create() |> Config.xr(Xr.create() |> \
Xr.streamCamera({{ url: \"http://h/\", hz: 5.0 }}))\n"
        );
        let err = contract_of(&[("game.fun", &config)]).err().unwrap();
        assert!(err.contains("`Xr.streamCamera`") && err.contains("settings"), "{err}");
    }

    #[test]
    fn config_is_a_value_and_settings_a_function_of_the_model() {
        let err = contract_of(&[("game.fun", &format!("{GAME}let config = 3.0\n"))])
            .err()
            .unwrap();
        assert!(err.contains("`config` must be a Config value"), "{err}");
        let err = contract_of(&[(
            "game.fun",
            &format!("{GAME}let settings = Settings.create()\n"),
        )])
        .err()
        .unwrap();
        assert!(err.contains("`settings` must be a function"), "{err}");
        let err = contract_of(&[("game.fun", &format!("{GAME}let settings = (m) => 1.0\n"))])
            .err()
            .unwrap();
        assert!(err.contains("must return a Settings value"), "{err}");
    }

    /// file = module: a sibling supplies both for a game that defines
    /// neither; the entry's own definition wins; two siblings are ambiguous.
    #[test]
    fn a_sibling_module_supplies_config_and_settings() {
        let (names, contract) =
            contract_of(&[("game.fun", GAME), ("adapter.fun", OPTIONS)]).expect("loads");
        assert_eq!(
            (names.config, names.settings),
            ("Adapter.config", "Adapter.settings")
        );
        assert_eq!(contract.config.unwrap().xr.refresh_rate, Some(90.0));
        assert!(contract.settings.is_some());

        let own = format!("{GAME}let config = Config.create()\n");
        let (names, contract) =
            contract_of(&[("game.fun", &own), ("adapter.fun", OPTIONS)]).expect("loads");
        assert_eq!((names.config, names.settings), ("config", "Adapter.settings"));
        assert_eq!(contract.config.unwrap().xr.refresh_rate, None);

        let err = contract_of(&[
            ("game.fun", GAME),
            ("adapter.fun", OPTIONS),
            ("quest.fun", OPTIONS),
        ])
        .err()
        .unwrap();
        assert!(
            err.contains("several sibling modules") && err.contains("adapter.fun, quest.fun"),
            "{err}"
        );

        // Another role's entry file (it defines `init`) is not an adapter.
        let other_role = format!("{GAME}{OPTIONS}");
        let (names, _) =
            contract_of(&[("game.fun", GAME), ("server.fun", &other_role)]).expect("loads");
        assert_eq!((names.config, names.settings), ("config", "settings"));
    }

    thread_local! {
        static EMITTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn capture(message: &str) {
        EMITTED.with(|e| e.borrow_mut().push(message.to_string()));
    }

    /// `settings` follows the model each frame and keeps its last good value
    /// on error; a reload keeps the launch `config` and warns if it changed.
    #[test]
    fn shell_options_track_the_model_and_warn_on_a_config_edit() {
        use crate::runtime_settings::{FoveationLevel, GameConfig, XrConfig};
        let project = functor_lang::project::load_sources_with_bundled_modules(
            vec![(
                std::path::PathBuf::from("game.fun"),
                format!("{GAME}{OPTIONS}"),
            )],
            &functor_prelude::bundled_modules(),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost).unwrap_or_else(|f| panic!("{}", f.error.message));
        let names = EntryNames::UNPREFIXED;
        let contract = validate_contract("game.fun", &session, &names).expect("valid");
        let mut options = ShellOptions::new(contract.config, contract.settings.clone());
        let mut reporter = Reporter::new(
            SpanSource::Single {
                src: String::new(),
                path: "game.fun".into(),
            },
            capture,
        );
        let level = |n: f64| Value::Record(std::rc::Rc::new(vec![("level".into(), Value::Number(n))]));
        let foveation = |o: &ShellOptions| o.settings().unwrap().xr.foveation;

        options.evaluate(&session, &names, &level(1.0), &mut reporter);
        assert_eq!(foveation(&options), Some(FoveationLevel::Low));
        // A model the hook cannot read keeps the last good value.
        options.evaluate(&session, &names, &Value::Number(0.0), &mut reporter);
        assert_eq!(foveation(&options), Some(FoveationLevel::Low));
        assert_eq!(EMITTED.with(|e| e.borrow().len()), 1);

        // An unchanged reload is silent; a changed config warns and is kept.
        options.reload(contract.config, contract.settings.clone(), &mut reporter);
        assert_eq!(EMITTED.with(|e| e.borrow().len()), 1);
        let edited = GameConfig {
            xr: XrConfig {
                refresh_rate: Some(72.0),
                passthrough: false,
                scene: false,
                floor_locked: false,
                msaa: None,
            },
            ..GameConfig::default()
        };
        options.reload(Some(edited), contract.settings.clone(), &mut reporter);
        assert!(EMITTED.with(|e| e.borrow()[1].contains("restart to apply")));
        assert_eq!(options.config(), contract.config);
        // Removing the hook drops the settings.
        options.reload(contract.config, None, &mut reporter);
        assert_eq!(options.settings(), None);
    }

    #[test]
    fn failed_counterfactual_replay_keeps_the_old_history_atomically() {
        let src = "\
            let init = 0.0\n\
            let tick = (m, dt, tts) => match m with | 0.0 => 1.0\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));

        let mut recorder = SceneRecorder::new();
        for model in [10.0, 20.0, 30.0] {
            recorder.record_inputs(Vec::new());
            recorder.record(&Value::Number(model), 0, model / 60.0);
        }
        let mut model = Value::Number(30.0);
        let mut physics = SteppedPhysics::new();
        let mut physics_frame = 0;
        recorder
            .seek_scene_to(0, &mut model, &mut physics, &mut physics_frame, false)
            .expect("scrub to a historical frame");
        recorder.finish_reload(&model, physics_frame, true);

        let error =
            materialize_counterfactual_history(
                &session,
                &EntryNames::UNPREFIXED,
                &mut model,
                &mut recorder,
                false,
                false,
                false,
            )
                .expect_err("the second replayed tick has no matching arm");
        assert!(error.contains("retained old snapshots"), "{error}");

        recorder
            .seek_scene_to(1, &mut model, &mut physics, &mut physics_frame, false)
            .expect("old future remains seekable");
        assert_eq!(model.to_string(), "20");
    }

    #[test]
    fn same_source_counterfactual_replay_matches_cumulative_game_clock_tts() {
        let src = "let init = 0.0\nlet tick = (m, dt, tts) => m + dt + tts\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));

        let mut recorder = SceneRecorder::new();
        let mut recorded = Vec::new();
        let mut tts = 0.0f32;
        let mut live_model = 0.0f64;
        let sub_dt = 1.0f32 / 60.0;
        for frame in 0..1_000 {
            let dts = if frame == 400 { 0.25 } else { sub_dt };
            tts += dts;
            live_model += dts as f64 + tts as f64;
            let value = Value::Number(live_model);
            recorded.push(value.to_string());
            recorder.record_inputs(Vec::new());
            recorder.record_timed(&value, 0, Vec::new(), FrameTime { dts, tts });
        }
        let (lo, hi) = recorder.scene_frame_range().expect("retained history");
        assert!(lo > 0, "exercise replay after model-ring pruning");

        let mut model = Value::Number(0.0);
        let mut physics = SteppedPhysics::new();
        let mut physics_frame = 0;
        recorder
            .seek_scene_to(lo, &mut model, &mut physics, &mut physics_frame, false)
            .expect("scrub retained history");
        recorder.finish_reload(&model, physics_frame, true);
        materialize_counterfactual_history(
            &session,
            &EntryNames::UNPREFIXED,
            &mut model,
            &mut recorder,
            false,
            false,
            false,
        )
            .expect("replay succeeds")
            .expect("historical reload replays");

        for frame in lo..=hi {
            recorder
                .seek_scene_to(frame, &mut model, &mut physics, &mut physics_frame, false)
                .expect("seek rebuilt history");
            assert_eq!(
                model.to_string(),
                recorded[frame as usize],
                "same-source replay diverged at frame {frame}"
            );
        }
    }

    #[test]
    fn counterfactual_replay_preserves_paused_input_and_ignores_removed_handlers() {
        let src = "let init = 0.0\nlet tick = (m, dt, tts) => m + 1.0\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));

        let mut recorder = SceneRecorder::new();
        recorder.record_replay_prefix(FrameTime { dts: 0.0, tts: 0.0 }, Vec::new());
        for frame in 0..3 {
            let inputs = (frame == 1)
                .then(|| {
                    vec![RecordedInput::Key {
                        code: crate::Key::Right as i32,
                        is_down: true,
                    }]
                })
                .unwrap_or_default();
            recorder.record_inputs(inputs);
            recorder.record_timed(
                &Value::Number((frame + 2) as f64),
                0,
                Vec::new(),
                FrameTime {
                    dts: 1.0 / 60.0,
                    tts: (frame + 1) as f32 / 60.0,
                },
            );
        }
        let mut model = Value::Number(0.0);
        let mut physics = SteppedPhysics::new();
        let mut physics_frame = 0;
        recorder
            .seek_scene_to(1, &mut model, &mut physics, &mut physics_frame, false)
            .expect("scrub into history");
        // A live input while paused has already updated the authoritative model
        // but is not part of the recorded future until Resume.
        model = Value::Number(99.0);
        recorder.finish_reload(&model, physics_frame, true);

        assert_eq!(
            materialize_counterfactual_history(
                &session,
                &EntryNames::UNPREFIXED,
                &mut model,
                &mut recorder,
                false,
                false,
                true,
            )
            .expect("removed input handler is not a replay error"),
            Some(3)
        );
        assert_eq!(
            model.to_string(),
            "99",
            "rebuild must not overwrite the authoritative paused-input model"
        );
        recorder
            .seek_scene_to(2, &mut model, &mut physics, &mut physics_frame, false)
            .expect("seek rebuilt recorded future");
        assert_eq!(model.to_string(), "4", "other snapshots are reconstructed");
        recorder
            .seek_scene_to(1, &mut model, &mut physics, &mut physics_frame, false)
            .expect("seek the rebuilt selected frame");
        assert_eq!(model.to_string(), "3", "the selected snapshot holds no paused input");
    }

    /// Live keeps the last good `ui` table when `ui(model)` fails, so a click
    /// on the retained view lands. Replay resolves it against the same table:
    /// the newest earlier frame whose `ui` evaluated (`t = 2`, so `Add(2)`).
    #[test]
    fn forward_step_resolves_a_click_after_a_failed_ui_against_the_last_good_table() {
        let src = r#"
type Msg = | Add(k: float)
let init = { t: 0.0, n: 0.0 }
let tick = (model, dt, tts) => { model with t: model.t + 1.0 }
let update = (model, msg) =>
  match msg with
  | Add(k) => { model with n: model.n + k }
let ui = (model) =>
  if model.t >= 3.0 then Ui.text(Text.join("", Text.split("", "x")))
  else Ui.button("add", Add(model.t))
"#;
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let init = session.global("init").unwrap();
        let click = vec![RecordedInput::UiEvent(UiEvent {
            slot: 0,
            kind: UiEventKind::Clicked,
        })];
        let stepped = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &init,
            false,
            false,
            None,
            0.0,
            1.0 / 60.0,
            5,
            1,
            &[Vec::new(), Vec::new(), Vec::new(), click.clone(), click],
        );
        let n = |i: usize| stepped[i].0.to_string();
        assert_eq!(n(3), "{ t: 4, n: 2 }", "ui(t = 3) failed: frame t = 2's table");
        assert_eq!(n(4), "{ t: 5, n: 4 }", "still failing: the same table");
    }

    /// A ghost/fork projection runs `ReplayEffects` with outbound suppressed:
    /// the projected ticks' pulses never reach the shell.
    #[test]
    fn forward_step_offers_no_haptics() {
        let _guard = crate::haptics::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::haptics::take();
        let src = "let init = 0.0\n\
                   let tick = (m, dt, tts) => (m + 1.0, Effect.haptic(Xr.Right, 1.0, Time.millis(50.0)))\n";
        let project = functor_lang::project::load_sources_with_bundled_modules(
            vec![(std::path::PathBuf::from("game.fun"), src.to_string())],
            &functor_prelude::bundled_modules(),
        )
        .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let stepped = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &Value::Number(0.0),
            false,
            false,
            None,
            0.0,
            1.0 / 60.0,
            3,
            1,
            &[],
        );
        assert_eq!(stepped[2].0.to_string(), "3", "the projection ticked");
        assert!(crate::haptics::take().is_empty(), "no pulse escaped the dry run");
    }

    #[test]
    fn forward_step_replays_sampled_input_before_tick() {
        let src = "let init = 0.0\n\
                   let sampledInput = (m, snapshot) => snapshot.mouse.x\n\
                   let tick = (m, dt, tts) => m + 0.5\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let sample = |x| {
            vec![RecordedInput::Snapshot(Box::new(crate::InputSnapshot {
                mouse: crate::MouseSnapshot {
                    x,
                    y: 0,
                    ..Default::default()
                },
                ..crate::InputSnapshot::default()
            }))]
        };
        let stepped = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &Value::Number(0.0),
            false,
            false,
            None,
            0.0,
            1.0 / 60.0,
            3,
            1,
            &[sample(10), Vec::new(), sample(20)],
        );
        assert_eq!(stepped[0].0.to_string(), "10.5");
        assert_eq!(
            stepped[1].0.to_string(),
            "10.5",
            "level state carries through an unsampled projected tick"
        );
        assert_eq!(stepped[2].0.to_string(), "20.5");

        let carried = crate::InputSnapshot {
            mouse: crate::MouseSnapshot {
                x: 30,
                y: 0,
                ..Default::default()
            },
            ..crate::InputSnapshot::default()
        };
        let (from_live_tail, error) = forward_step_scene_with_error(
            &session,
            &EntryNames::UNPREFIXED,
            &Value::Number(0.0),
            false,
            false,
            None,
            ForwardClock::Fixed {
                tts: 0.0,
                dts: 1.0 / 60.0,
            },
            2,
            1,
            ForwardInputs::Script(&[]),
            0,
            Some(carried),
        );
        assert_eq!(error, None);
        assert_eq!(from_live_tail[0].0.to_string(), "30.5");
        assert_eq!(from_live_tail[1].0.to_string(), "30.5");
    }

    #[test]
    fn forward_step_replays_edges_once_then_coasts_on_levels_only() {
        let src = "let init = 0.0\n\
                   let sampledInput = (m, snapshot) =>\n\
                   \x20 List.length(snapshot.pressedKeys) * 10.0 +\n\
                   \x20 List.length(snapshot.releasedKeys)\n\
                   let tick = (m, dt, tts) => m\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let pressed = crate::InputSnapshot {
            held_keys: vec![crate::Key::Space],
            pressed_keys: vec![crate::Key::Space],
            ..crate::InputSnapshot::default()
        };
        let inputs = vec![
            vec![RecordedInput::Snapshot(Box::new(pressed))],
            Vec::new(),
            vec![RecordedInput::Key {
                code: crate::Key::Space as i32,
                is_down: false,
            }],
            Vec::new(),
        ];

        let stepped = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &Value::Number(0.0),
            false,
            false,
            None,
            0.0,
            1.0 / 60.0,
            4,
            1,
            &inputs,
        );
        assert_eq!(stepped[0].0.to_string(), "10");
        assert_eq!(
            stepped[1].0.to_string(),
            "0",
            "recorded pressed edge must not repeat while coasting"
        );
        assert_eq!(
            stepped[2].0.to_string(),
            "1",
            "a sparse raw release projects into one sampled edge"
        );
        assert_eq!(
            stepped[3].0.to_string(),
            "0",
            "projected release edge must be consumed after one step"
        );
    }

    /// Regression: a replayed `MouseMove` must update only x/y, never replace
    /// the whole `MouseSnapshot`. Assigning a fresh snapshot resets `buttons`,
    /// so moving the cursor while holding a button would silently release it on
    /// replay and diverge from the live run (where the button stays down).
    #[test]
    fn replayed_mouse_move_preserves_held_mouse_buttons() {
        let src = "let init = 0.0\n\
                   let sampledInput = (m, snapshot) =>\n\
                   \x20 if snapshot.mouse.buttons.left then snapshot.mouse.x else 0.0 - 1.0\n\
                   let tick = (m, dt, tts) => m\n";
        let project = functor_lang::project::load_single_source("game", src)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));

        let press = vec![RecordedInput::MouseButton {
            button: crate::MouseButton::Left as i32,
            is_down: true,
        }];
        let drag = vec![RecordedInput::MouseMove { x: 7, y: 3 }];
        let release = vec![RecordedInput::MouseButton {
            button: crate::MouseButton::Left as i32,
            is_down: false,
        }];

        let stepped = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &Value::Number(0.0),
            false,
            false,
            None,
            0.0,
            1.0 / 60.0,
            4,
            1,
            &[press, drag, Vec::new(), release],
        );
        // Held at press (cursor still at the origin), then still held THROUGH
        // the move — which is the bug this pins — and across the quiet step.
        assert_eq!(stepped[0].0.to_string(), "0");
        assert_eq!(
            stepped[1].0.to_string(),
            "7",
            "a mouse move keeps the held button and applies the new position"
        );
        assert_eq!(
            stepped[2].0.to_string(),
            "7",
            "the held button carries through a step with no input"
        );
        assert_eq!(stepped[3].0.to_string(), "-1", "the release is honored");
    }

    /// Drive one `deliver_ui_event` through a throwaway [`FrameCtx`] (the
    /// dry-run construction of `forward_step_scene`, minus physics).
    fn deliver(session: &Session, model: &mut Value, handlers: &[UiHandler], event: &UiEvent) {
        let mut physics_rt = SteppedPhysics::new();
        let mut physics_frame = 0u64;
        let mut recorder = SceneRecorder::new();
        let mut effect_runner = ReplayEffects::new();
        let mut deferred_queries: Vec<EffectTree> = Vec::new();
        let mut pending_events: Vec<PhysicsEvent> = Vec::new();
        let mut live_conn_keys: HashSet<String> = HashSet::new();
        let mut connect_retries: HashMap<String, ConnectRetryState> = HashMap::new();
        let mut live_mic: Option<String> = None;
        let mut prev_tts: Option<f64> = None;
        let mut next: Vec<Entry> = Vec::new();
        let mut delivered_asset_progress: Option<AssetProgress> = None;
        let mut reporter = Reporter::new(
            SpanSource::Single {
                src: String::new(),
                path: String::new(),
            },
            silent_emit,
        );
        let mut model_revision = 0u64;
        let mut ctx = FrameCtx {
            session,
            names: &EntryNames::UNPREFIXED,
            model,
            model_revision: &mut model_revision,
            physics_rt: &mut physics_rt,
            physics_frame: &mut physics_frame,
            recorder: &mut recorder,
            effect_runner: &mut effect_runner as &mut dyn EffectRunner,
            deferred_queries: &mut deferred_queries,
            pending_events: &mut pending_events,
            live_conn_keys: &mut live_conn_keys,
            connect_retries: &mut connect_retries,
            live_mic: &mut live_mic,
            prev_tts: &mut prev_tts,
            next: &mut next,
            has_physics: false,
            has_subscriptions: false,
            asset_progress: None,
            delivered_asset_progress: &mut delivered_asset_progress,
            suppress_outbound: false,
            reporter: &mut reporter,
        };
        ctx.deliver_ui_event(handlers, event);
    }

    fn assert_model(session: &Session, model: &Value, expected_global: &str) {
        let expected = session.global(expected_global).expect(expected_global);
        assert_eq!(model.to_string(), expected.to_string());
    }

    #[test]
    fn ui_click_delivers_the_msg_through_update() {
        let (session, mut model) = load_session();
        let handlers = vec![UiHandler::Msg(session.global("incMsg").unwrap())];
        deliver(
            &session,
            &mut model,
            &handlers,
            &UiEvent {
                slot: 0,
                kind: UiEventKind::Clicked,
            },
        );
        assert_model(&session, &model, "expectInc");
    }

    #[test]
    fn ui_slider_applies_the_tagger_to_the_new_value() {
        let (session, mut model) = load_session();
        // Slot 1: also proves slot addressing picks the right handler.
        let handlers = vec![
            UiHandler::Msg(session.global("incMsg").unwrap()),
            UiHandler::Tagger(session.global("setN").unwrap()),
        ];
        deliver(
            &session,
            &mut model,
            &handlers,
            &UiEvent {
                slot: 1,
                kind: UiEventKind::SliderChanged(0.7),
            },
        );
        assert_model(&session, &model, "expectSlider");
    }

    #[test]
    fn ui_text_change_applies_the_tagger_to_the_new_text() {
        let (session, mut model) = load_session();
        let handlers = vec![UiHandler::Tagger(session.global("setS").unwrap())];
        deliver(
            &session,
            &mut model,
            &handlers,
            &UiEvent {
                slot: 0,
                kind: UiEventKind::TextChanged("hi".to_string()),
            },
        );
        assert_model(&session, &model, "expectText");
    }

    #[test]
    fn ui_event_for_an_unknown_slot_is_dropped() {
        let (session, mut model) = load_session();
        let handlers = vec![UiHandler::Msg(session.global("incMsg").unwrap())];
        deliver(
            &session,
            &mut model,
            &handlers,
            &UiEvent {
                slot: 9,
                kind: UiEventKind::Clicked,
            },
        );
        assert_model(&session, &model, "init"); // unchanged
    }

    #[test]
    fn ui_events_on_a_disabled_slot_are_refused() {
        let (session, mut model) = load_session();
        let handlers = vec![UiHandler::Disabled];
        for kind in [
            UiEventKind::Clicked,
            UiEventKind::SliderChanged(0.7),
            UiEventKind::TextChanged("hi".to_string()),
        ] {
            deliver(&session, &mut model, &handlers, &UiEvent { slot: 0, kind });
        }
        assert_model(&session, &model, "init"); // unchanged
    }

    #[test]
    fn ui_click_on_a_tagger_handler_is_dropped() {
        let (session, mut model) = load_session();
        let handlers = vec![UiHandler::Tagger(session.global("setN").unwrap())];
        deliver(
            &session,
            &mut model,
            &handlers,
            &UiEvent {
                slot: 0,
                kind: UiEventKind::Clicked,
            },
        );
        assert_model(&session, &model, "init"); // unchanged
    }

    // ---- Paused-inspector replay journal (visual-debugger PR2) --------------

    use crate::functor_lang_prelude::FakeEffects;

    /// A game with a per-second subscription whose `update` returns an
    /// `Effect.now` — one subscription firing drives TWO `update` calls in a
    /// frame (the timer message, then its effect result), so the journal proves
    /// count > 1 and both provenance kinds.
    const INSPECTOR_SRC: &str = "\
        type Msg = | Tick | GotTime(t: Float)\n\
        type Model = { ticks: Float, lastTime: Float }\n\
        let init = { ticks: 0.0, lastTime: 0.0 }\n\
        let update = (m: Model, msg: Msg) =>\n\
          match msg with\n\
          | Tick => ({ m with ticks: m.ticks + 1.0 }, Effect.now((t) => GotTime(t)))\n\
          | GotTime(t) => { m with lastTime: t }\n\
        let subscriptions = (m: Model) => Sub.every(Time.seconds(1.0), Tick)\n\
        let tick = (m: Model, dt: Float, tts: Float) => m\n\
        let draw = (m: Model, tts: Float) =>\n\
          Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";

    fn inspector_session() -> (Session, Value) {
        let project = functor_lang::project::load_single_source("game", INSPECTOR_SRC)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let model = session.global("init").expect("init");
        (session, model)
    }

    /// Run one live frame (subscriptions + tick) with the journal armed, driving
    /// the model with `FakeEffects` so `Effect.now` is deterministic.
    fn run_inspector_frame(session: &Session, model: &mut Value) {
        let mut physics_rt = SteppedPhysics::new();
        let mut physics_frame = 0u64;
        let mut recorder = SceneRecorder::new();
        let mut effect_runner = FakeEffects::new(42.0, vec![0.0]);
        let mut deferred_queries: Vec<EffectTree> = Vec::new();
        let mut pending_events: Vec<PhysicsEvent> = Vec::new();
        let mut live_conn_keys: HashSet<String> = HashSet::new();
        let mut connect_retries: HashMap<String, ConnectRetryState> = HashMap::new();
        let mut live_mic: Option<String> = None;
        // prev_tts just below a period boundary so this frame crosses 1.0s and
        // fires the `Sub.every` timer.
        let mut prev_tts: Option<f64> = Some(0.9);
        let mut next: Vec<Entry> = Vec::new();
        let mut delivered_asset_progress: Option<AssetProgress> = None;
        let mut reporter = Reporter::new(
            SpanSource::Single {
                src: INSPECTOR_SRC.to_string(),
                path: "game".to_string(),
            },
            silent_emit,
        );
        let mut model_revision = 0u64;
        let mut ctx = FrameCtx {
            session,
            names: &EntryNames::UNPREFIXED,
            model,
            model_revision: &mut model_revision,
            physics_rt: &mut physics_rt,
            physics_frame: &mut physics_frame,
            recorder: &mut recorder,
            effect_runner: &mut effect_runner as &mut dyn EffectRunner,
            deferred_queries: &mut deferred_queries,
            pending_events: &mut pending_events,
            live_conn_keys: &mut live_conn_keys,
            connect_retries: &mut connect_retries,
            live_mic: &mut live_mic,
            prev_tts: &mut prev_tts,
            next: &mut next,
            has_physics: false,
            has_subscriptions: true,
            asset_progress: None,
            delivered_asset_progress: &mut delivered_asset_progress,
            suppress_outbound: false,
            reporter: &mut reporter,
        };
        assert!(ctx.before_physics(FrameTime { dts: 0.2, tts: 1.1 }, None));
    }

    /// An Effect an effect-result `update` stores (a drained fold, after the
    /// tick's own model was checked) is still reported, once.
    #[test]
    fn a_drained_update_storing_an_effect_is_reported() {
        const SRC: &str = "\
            type Msg = | GotTime(t: Float)\n\
            let init = { stash: [] }\n\
            let update = (m, msg) => match msg with | GotTime(t) => { stash: [Effect.none()] }\n\
            let tick = (m, dt: Float, tts: Float) => (m, Effect.now((t) => GotTime(t)))\n\
            let draw = (m, tts: Float) =>\n\
              Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let project = functor_lang::project::load_single_source("game", SRC)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let mut model = session.global("init").expect("init");
        let mut physics_rt = SteppedPhysics::new();
        let mut physics_frame = 0u64;
        let mut recorder = SceneRecorder::new();
        let mut effect_runner = FakeEffects::new(42.0, vec![0.0]);
        let mut deferred_queries: Vec<EffectTree> = Vec::new();
        let mut pending_events: Vec<PhysicsEvent> = Vec::new();
        let mut live_conn_keys: HashSet<String> = HashSet::new();
        let mut connect_retries: HashMap<String, ConnectRetryState> = HashMap::new();
        let mut live_mic: Option<String> = None;
        let mut prev_tts: Option<f64> = None;
        let mut next: Vec<Entry> = Vec::new();
        let mut delivered_asset_progress: Option<AssetProgress> = None;
        let mut reporter = Reporter::new(
            SpanSource::Single { src: SRC.to_string(), path: "game".to_string() },
            capture,
        );
        let mut model_revision = 0u64;
        let mut ctx = FrameCtx {
            session: &session,
            names: &EntryNames::UNPREFIXED,
            model: &mut model,
            model_revision: &mut model_revision,
            physics_rt: &mut physics_rt,
            physics_frame: &mut physics_frame,
            recorder: &mut recorder,
            effect_runner: &mut effect_runner as &mut dyn EffectRunner,
            deferred_queries: &mut deferred_queries,
            pending_events: &mut pending_events,
            live_conn_keys: &mut live_conn_keys,
            connect_retries: &mut connect_retries,
            live_mic: &mut live_mic,
            prev_tts: &mut prev_tts,
            next: &mut next,
            has_physics: false,
            has_subscriptions: false,
            asset_progress: None,
            delivered_asset_progress: &mut delivered_asset_progress,
            suppress_outbound: false,
            reporter: &mut reporter,
        };
        let warned = || {
            EMITTED.with(|e| e.borrow().iter().filter(|m| m.contains("the model contains an Effect")).count())
        };
        for tts in [0.1, 0.2] {
            assert!(ctx.before_physics(FrameTime { dts: 0.1, tts }, None));
        }
        assert_eq!(warned(), 1);
    }

    const ASSETS_SRC: &str = "\
        let init = { count: 0.0, loaded: 99.0, total: 99.0, failedCount: 99.0 }\n\
        let update = (m, p) =>\n\
          { count: m.count + 1.0, loaded: p.loaded, total: p.total,\n\
            failedCount: List.length(p.failed) }\n\
        let subscriptions = (m) => Sub.assets((p) => p)\n\
        let tick = (m, dt, tts) => m\n\
        let expectedFirst = { count: 1.0, loaded: 1.0, total: 3.0, failedCount: 1.0 }\n\
        let expectedSettled = { count: 2.0, loaded: 3.0, total: 3.0, failedCount: 1.0 }\n\
        let expectedFirstSettled = { count: 1.0, loaded: 3.0, total: 3.0, failedCount: 1.0 }\n";

    /// Run one frame (subscriptions + tick) with the given shell snapshot,
    /// the way a shell drives the producer.
    fn run_assets_frame(
        session: &Session,
        model: &mut Value,
        progress: Option<AssetProgress>,
        delivered: &mut Option<AssetProgress>,
        tts: f64,
    ) {
        let mut physics_rt = SteppedPhysics::new();
        let mut physics_frame = 0u64;
        let mut recorder = SceneRecorder::new();
        let mut effect_runner = ReplayEffects::new();
        let mut deferred_queries: Vec<EffectTree> = Vec::new();
        let mut pending_events: Vec<PhysicsEvent> = Vec::new();
        let mut live_conn_keys: HashSet<String> = HashSet::new();
        let mut connect_retries: HashMap<String, ConnectRetryState> = HashMap::new();
        let mut live_mic: Option<String> = None;
        let mut prev_tts: Option<f64> = Some(tts - 0.1);
        let mut next: Vec<Entry> = Vec::new();
        let mut reporter = Reporter::new(
            SpanSource::Single {
                src: ASSETS_SRC.to_string(),
                path: "game".to_string(),
            },
            silent_emit,
        );
        let mut model_revision = 0u64;
        let mut ctx = FrameCtx {
            session,
            names: &EntryNames::UNPREFIXED,
            model,
            model_revision: &mut model_revision,
            physics_rt: &mut physics_rt,
            physics_frame: &mut physics_frame,
            recorder: &mut recorder,
            effect_runner: &mut effect_runner as &mut dyn EffectRunner,
            deferred_queries: &mut deferred_queries,
            pending_events: &mut pending_events,
            live_conn_keys: &mut live_conn_keys,
            connect_retries: &mut connect_retries,
            live_mic: &mut live_mic,
            prev_tts: &mut prev_tts,
            next: &mut next,
            has_physics: false,
            has_subscriptions: true,
            asset_progress: progress,
            delivered_asset_progress: delivered,
            suppress_outbound: false,
            reporter: &mut reporter,
        };
        assert!(ctx.before_physics(
            FrameTime {
                dts: 0.1,
                tts: tts as f32,
            },
            None,
        ));
    }

    /// `Sub.assets` delivers the snapshot through `update` exactly when it
    /// changes: on the first sighting, NOT on an identical frame, and again
    /// when loading settles.
    #[test]
    fn asset_progress_flows_to_update_once_per_change() {
        let project = functor_lang::project::load_single_source("game", ASSETS_SRC)
            .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let mut model = session.global("init").expect("init");
        let mut delivered: Option<AssetProgress> = None;

        let loading = AssetProgress {
            loaded: 1,
            total: 3,
            failed: vec![("a.glb".to_string(), "404".to_string())],
        };
        run_assets_frame(
            &session,
            &mut model,
            Some(loading.clone()),
            &mut delivered,
            1.1,
        );
        assert_model(&session, &model, "expectedFirst");

        // Same snapshot: no redelivery (count stays 1).
        run_assets_frame(&session, &mut model, Some(loading), &mut delivered, 1.2);
        assert_model(&session, &model, "expectedFirst");

        // Loading settles: the change delivers once more.
        let settled = AssetProgress {
            loaded: 3,
            total: 3,
            failed: vec![("a.glb".to_string(), "404".to_string())],
        };
        run_assets_frame(
            &session,
            &mut model,
            Some(settled.clone()),
            &mut delivered,
            1.3,
        );
        assert_model(&session, &model, "expectedSettled");

        // A time-travel branch restores an older model and INVALIDATES the
        // delivered marker (before_physics / rewind_scene_to): the next frame
        // redelivers the unchanged current snapshot, so a rewound loading
        // screen learns its assets already settled.
        let mut rewound = session.global("init").expect("init");
        delivered = None;
        run_assets_frame(&session, &mut rewound, Some(settled), &mut delivered, 1.4);
        assert_model(&session, &rewound, "expectedFirstSettled");
    }

    #[test]
    fn journal_records_a_frame_with_provenance_and_replay_matches() {
        journal_disarm(); // this thread may be reused across tests
        journal_arm();
        let (session, model) = inspector_session();

        let mut m = model.clone();
        run_inspector_frame(&session, &mut m);
        let journal = journal_swap().expect("journaling armed");

        // Subscription `update` (Tick), its effect-result `update` (GotTime),
        // then `tick` — the frame's model-updating calls, in order.
        assert_eq!(journal.len(), 3, "tick + two updates");
        assert_eq!(journal[0].entry, "update");
        assert_eq!(
            journal[0].provenance.render(&journal[0].args),
            "subscription: Tick"
        );
        assert_eq!(journal[1].entry, "update");
        assert_eq!(
            journal[1].provenance.render(&journal[1].args),
            "effect result: GotTime(42)"
        );
        assert_eq!(journal[2].entry, "tick");
        assert_eq!(
            journal[2].provenance.render(&journal[2].args),
            "tick dt=0.2"
        );

        // Replaying each journaled call through the PR1 recorder reproduces the
        // exact result of a direct `call` (entry points are pure), and records
        // binding sites (the seam the desktop trace serializes).
        for e in &journal {
            let direct = session
                .call(e.entry, e.args.clone(), &mut FunctorHost)
                .expect("direct call");
            let (replayed, inv) = session
                .call_recorded(e.entry, e.args.clone(), &mut FunctorHost)
                .expect("recorded call");
            assert_eq!(replayed.to_string(), direct.to_string());
            assert_eq!(inv.result, direct.to_string());
            // Each call binds its params (`m`, `msg`/`dt`/`tts`) — non-empty.
            assert!(!inv.bindings.is_empty(), "recorded some binding sites");
        }

        journal_disarm();
    }

    #[test]
    fn journal_survives_a_paused_frame_and_excludes_ghost_calls() {
        journal_disarm();
        journal_arm();
        let (session, model) = inspector_session();

        // A real frame fills the journal; swap it out (the producer's frame-end
        // move into `last_frame_journal`).
        let mut m = model.clone();
        run_inspector_frame(&session, &mut m);
        let last_frame = journal_swap().expect("armed");
        assert_eq!(last_frame.len(), 3);

        // A dry-run forward-step (the `ghost_frames` projection) calls
        // tick/update over throwaway state — and must NOT touch the live
        // journal. After it, the freshly-armed journal is still empty.
        let _ = forward_step_scene(
            &session,
            &EntryNames::UNPREFIXED,
            &m,
            false, // has_physics
            true,  // has_subscriptions
            Some(0.9),
            1.1,
            1.0 / 60.0,
            3, // divisions
            1, // steps per division
            &[],
        );
        let after_ghost = journal_swap().expect("still armed");
        assert!(
            after_ghost.is_empty(),
            "ghost forward-projection calls must not be journaled, got {}",
            after_ghost.len()
        );

        journal_disarm();
    }

    #[test]
    fn journaling_off_by_default_is_a_noop() {
        // With no `journal_arm` (the web / plain-frame path), running a frame
        // journals nothing — the perf gate: no collection, no Display rendering.
        journal_disarm();
        let (session, model) = inspector_session();
        let mut m = model.clone();
        run_inspector_frame(&session, &mut m);
        assert!(
            journal_swap().is_none(),
            "journaling must stay off until explicitly armed"
        );
    }

    // ---- The `physics` hook: degradation, read timing, primed cold start ----
    //
    // The three rules of docs/physics.md's "Reading inside the hook" section,
    // driven headlessly through the same `FrameCtx` the shells use.

    /// The reporter sink for the physics-hook tests: `Reporter::emit` is a
    /// plain `fn(&str)`, so collect into a thread-local (each test thread has
    /// its own — as it does its own physics world).
    thread_local! {
        static PHYSICS_REPORTS: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn collect_emit(message: &str) {
        PHYSICS_REPORTS.with(|r| r.borrow_mut().push(message.to_string()));
    }

    /// A game driven one fixed frame at a time through the real frame body,
    /// with a physics hook and a collecting reporter.
    struct PhysicsHarness {
        session: Session,
        model: Value,
        model_revision: u64,
        physics_rt: SteppedPhysics,
        physics_frame: u64,
        recorder: SceneRecorder,
        effect_runner: crate::functor_lang_prelude::FakeEffects,
        deferred_queries: Vec<EffectTree>,
        pending_events: Vec<PhysicsEvent>,
        live_conn_keys: HashSet<String>,
        connect_retries: HashMap<String, ConnectRetryState>,
        live_mic: Option<String>,
        prev_tts: Option<f64>,
        next: Vec<Entry>,
        delivered_asset_progress: Option<AssetProgress>,
        reporter: Reporter,
        tts: f32,
    }

    impl PhysicsHarness {
        fn new(src: &str) -> PhysicsHarness {
            physics::remove_world(physics::DEFAULT_WORLD);
            PHYSICS_REPORTS.with(|r| r.borrow_mut().clear());
            let session = PhysicsHarness::load(src);
            let model = session.global("init").expect("init");
            PhysicsHarness {
                session,
                model,
                model_revision: 0,
                physics_rt: SteppedPhysics::new(),
                physics_frame: 0,
                recorder: SceneRecorder::new(),
                effect_runner: crate::functor_lang_prelude::FakeEffects::new(0.0, vec![0.0]),
                deferred_queries: Vec::new(),
                pending_events: Vec::new(),
                live_conn_keys: HashSet::new(),
                connect_retries: HashMap::new(),
                live_mic: None,
                prev_tts: None,
                next: Vec::new(),
                delivered_asset_progress: None,
                reporter: Reporter::new(
                    SpanSource::Single {
                        src: src.to_string(),
                        path: "game.fun".to_string(),
                    },
                    collect_emit,
                ),
                tts: 0.0,
            }
        }

        fn load(src: &str) -> Session {
            let project = functor_lang::project::load_single_source("game", src)
                .unwrap_or_else(|e| panic!("load: {}", e.render()));
            Session::load(&project.module, &mut FunctorHost)
                .unwrap_or_else(|f| panic!("session: {}", f.error.message))
        }

        fn ctx(&mut self) -> FrameCtx<'_> {
            FrameCtx {
                session: &self.session,
                names: &EntryNames::UNPREFIXED,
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
                has_physics: true,
                has_subscriptions: false,
                asset_progress: None,
                delivered_asset_progress: &mut self.delivered_asset_progress,
                suppress_outbound: false,
                reporter: &mut self.reporter,
            }
        }

        /// One rendered frame at exactly one fixed substep.
        fn frame(&mut self) {
            self.frame_at(physics::FIXED_DT, None);
        }

        /// One rendered frame of `dt`, with `snapshot` as its sampled input.
        fn frame_at(&mut self, dt: f32, snapshot: Option<&crate::InputSnapshot>) {
            self.tts += dt;
            let frame_time = FrameTime { dts: dt, tts: self.tts };
            self.ctx().run_frame(frame_time, snapshot);
            self.render();
        }

        /// The producers' frame end (`render_at`).
        fn render(&mut self) {
            self.reporter.settle_invariant_shown(&self.recorder);
        }

        /// A body's live world-space height, `None` when no such body exists.
        fn height(&self, tag: &str) -> Option<f32> {
            physics::with_world(physics::DEFAULT_WORLD, |w| {
                w.body_transform(tag).map(|(pos, _)| pos[1])
            })
            .flatten()
        }

        fn reports() -> Vec<String> {
            PHYSICS_REPORTS.with(|r| r.borrow().clone())
        }
    }

    /// `invariant` is checked after every model write: it reports once when
    /// the model enters a failing state (naming that model), stays quiet
    /// while it stays broken, and re-arms once it holds again.
    #[test]
    fn a_broken_invariant_reports_on_entry_and_rearms() {
        let mut h = PhysicsHarness::new(
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => if m.n >= 5.0 then { n: 0.0 } else { n: m.n + 1.0 }\n\
             let invariant = (m) => m.n < 3.0\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
             Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        );
        let failures = || {
            PhysicsHarness::reports()
                .into_iter()
                .filter(|r| r.contains("`invariant` failed"))
                .collect::<Vec<_>>()
        };
        for _ in 0..3 {
            h.frame();
        }
        // n = 3: entered the failing state.
        assert_eq!(failures().len(), 1, "{:?}", PhysicsHarness::reports());
        assert!(failures()[0].contains("n: 3"), "{:?}", failures());
        h.frame(); // n = 4: still failing, silent
        h.frame(); // n = 5
        assert_eq!(failures().len(), 1);
        h.frame(); // n = 0: holds again, re-armed
        for _ in 0..3 {
            h.frame();
        }
        assert_eq!(failures().len(), 2, "re-armed after holding: {:?}", failures());
    }

    /// Each report records `{frame, message}` once, numbered as `/state`'s
    /// `frame`: the recorded frame holding the failing model.
    #[test]
    fn a_broken_invariant_records_the_frame_it_entered_on() {
        let mut h = PhysicsHarness::new(
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => if m.n >= 5.0 then { n: 0.0 } else { n: m.n + 1.0 }\n\
             let invariant = (m) => m.n < 3.0\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
             Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        );
        for _ in 0..2 {
            h.frame();
        }
        assert!(h.reporter.invariant().is_none());
        h.frame(); // n = 3
        let first = h.reporter.invariant().cloned().expect("recorded");
        assert_eq!(first.frame, h.recorder.current_scene_frame().unwrap() + 1);
        assert_eq!(h.recorder.recorded_frame(first.frame - 1).unwrap().0.to_string(), "{ n: 3 }");
        assert!(first.message.contains("`invariant` failed") && first.message.contains("n: 3"));
        assert_eq!(h.reporter.invariant_failures(), 1);
        h.frame(); // n = 4: still failing, not re-recorded
        h.frame();
        assert_eq!(h.reporter.invariant(), Some(&first));
        assert_eq!(h.reporter.invariant_failures(), 1);
        h.frame(); // n = 0: re-armed
        for _ in 0..3 {
            h.frame();
        }
        let second = h.reporter.invariant().cloned().expect("recorded again");
        assert_eq!(second.frame, first.frame + 6);
        assert_eq!(h.reporter.invariant_failures(), 2);
        // A hot reload keeps the failure (the model survives it), and the
        // count a shell pauses on never resets.
        h.reporter.reset();
        assert_eq!(h.reporter.invariant(), Some(&second));
        h.frame(); // n = 4: still failing, still one report
        assert_eq!(h.reporter.invariant_failures(), 2);
        h.reporter.forget_invariant();
        assert!(h.reporter.invariant().is_none());
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    /// A game counting up from `init` whose invariant is `n < limit`.
    fn counting_harness(init: f64, limit: f64) -> PhysicsHarness {
        invariant_harness(init, "{ n: m.n + 1.0 }", limit)
    }

    /// `tick` returns `step` (over `m`); `broken` is a model past any limit.
    fn invariant_harness(init: f64, step: &str, limit: f64) -> PhysicsHarness {
        invariant_game(init, step, &format!("m.n < {limit:?}"))
    }

    /// `tick` returns `step` and `invariant` is `holds` (both over `m`);
    /// `broken` fails any limit used here and `harmless` (n = 1) none.
    fn invariant_game(init: f64, step: &str, holds: &str) -> PhysicsHarness {
        PhysicsHarness::new(&format!(
            "let init = {{ n: {init:?} }}\n\
             let broken = {{ n: 50.0 }}\n\
             let harmless = {{ n: 1.0 }}\n\
             let tick = (m, dt, tts) => {step}\n\
             let invariant = (m) => {holds}\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
             Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
        ))
    }

    /// Rewinding to a healthy frame re-arms: replaying into the failure
    /// reports (and so pauses) again, and the cut future's record is dropped.
    #[test]
    fn a_rewind_before_the_failure_rearms_it() {
        let mut h = counting_harness(0.0, 3.0);
        for _ in 0..3 {
            h.frame(); // n = 1, 2, 3: fails at frame 3
        }
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        h.ctx().rewind_scene_to(1).expect("rewinds"); // state frame 2, n = 2
        assert_eq!(h.reporter.invariant(), None, "frame 3 was discarded");
        h.frame(); // n = 3 again
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    /// A failing `init` is seen on the zero-delta bootstrap, which records
    /// nothing: the frame is the one shown, 0.
    #[test]
    fn a_failure_on_an_unrecorded_step_names_the_frame_shown() {
        let mut h = counting_harness(5.0, 3.0);
        h.frame_at(0.0, None);
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(0));
        assert_eq!(h.recorder.current_scene_frame(), None);
        h.frame(); // still failing: unchanged
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(0));
        assert_eq!(h.reporter.invariant_failures(), 1);
    }

    fn failure_reports() -> usize {
        PhysicsHarness::reports()
            .iter()
            .filter(|r| r.contains("`invariant` failed"))
            .count()
    }

    /// Seeking before the failure, then resuming, branches it away: replaying
    /// into it settles (and so pauses) again.
    #[test]
    fn resuming_from_a_scrub_before_the_failure_counts_it_again() {
        let mut h = counting_harness(0.0, 3.0);
        for _ in 0..3 {
            h.frame();
        }
        h.ctx().seek_scene_to(1).expect("seeks"); // state frame 2
        h.frame();
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    /// Resuming from a scrub that keeps the failing frame keeps the failure:
    /// a model still broken doesn't count (or pause) again.
    #[test]
    fn resuming_from_a_scrub_after_the_failure_keeps_it() {
        let mut h = counting_harness(0.0, 3.0);
        for _ in 0..4 {
            h.frame(); // fails at 3
        }
        h.ctx().seek_scene_to(3).expect("seeks"); // the newest, state frame 4
        h.frame();
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        assert_eq!(h.reporter.invariant_failures(), 1);
        assert_eq!(failure_reports(), 1);
    }

    /// Input injected while parked on a scrubbed frame is one failure, with
    /// its own message, whether the resumed `tick` keeps the model broken or
    /// repairs it.
    #[test]
    fn a_failure_injected_while_scrubbed_settles_once() {
        for (step, after) in [("{ n: m.n + 1.0 }", "{ n: 51 }"), ("if m.n >= 10.0 then { n: 0.0 } else { n: m.n + 1.0 }", "{ n: 0 }")] {
            let mut h = invariant_harness(0.0, step, 10.0);
            for _ in 0..5 {
                h.frame();
            }
            h.ctx().seek_scene_to(1).expect("seeks"); // state frame 2
            let broken = h.session.global("broken").expect("broken");
            h.ctx().absorb(broken);
            h.render(); // scrubbed: doesn't settle
            assert_eq!(h.reporter.invariant_failures(), 0, "observed, not settled");
            h.frame(); // resume: branch at 1, then tick
            assert_eq!(h.recorder.recorded_frame(2).unwrap().0.to_string(), after);
            let failure = h.reporter.invariant().cloned().expect("settled");
            assert_eq!(failure.frame, 3, "{step}");
            assert!(failure.message.contains("n: 50"), "{}", failure.message);
            // The model that failed, not the one the step recorded.
            let details = failure_details(&h.recorder, &h.reporter, 2);
            assert_eq!(details.condition.unwrap().1.unwrap(), "50 < 10", "{step}");
            assert_eq!(h.reporter.invariant_failures(), 1, "{step}");
            h.frame();
            assert_eq!(h.reporter.invariant_failures(), 1, "{step}");
            assert_eq!(failure_reports(), 1, "{step}");
        }
    }

    /// A failure no fixed step recorded settles at the frame's end, at the
    /// frame shown; only then does the count a shell pauses on move.
    #[test]
    fn a_failure_between_steps_settles_at_the_frame_shown() {
        let mut h = counting_harness(0.0, 10.0);
        for _ in 0..3 {
            h.frame();
        }
        let broken = h.session.global("broken").expect("broken");
        h.ctx().absorb(broken);
        assert_eq!((h.reporter.invariant_failures(), h.reporter.invariant()), (0, None));
        h.render();
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        assert_eq!(h.reporter.invariant_failures(), 1);
    }

    /// Seeking away from a model broken by injected input discards the
    /// failure: it never settles, and the channel re-arms.
    #[test]
    fn seeking_away_discards_a_pending_failure() {
        let mut h = counting_harness(0.0, 10.0);
        for _ in 0..5 {
            h.frame();
        }
        let broken = h.session.global("broken").expect("broken");
        h.ctx().seek_scene_to(1).expect("seeks");
        h.ctx().absorb(broken.clone());
        h.render(); // as the shell does between requests
        h.ctx().seek_scene_to(4).expect("seeks");
        h.render();
        h.frame(); // resume from frame 5: healthy
        assert_eq!((h.reporter.invariant_failures(), h.reporter.invariant()), (0, None));
        h.ctx().absorb(broken);
        assert_eq!(failure_reports(), 2, "re-armed");
    }

    /// Paused on a failing newest frame: an input injected on an earlier,
    /// healthy frame and seeked away from neither counts nor re-arms.
    #[test]
    fn a_harmless_input_on_a_scrubbed_frame_leaves_the_failure_alone() {
        let mut h = counting_harness(0.0, 3.0);
        for _ in 0..5 {
            h.frame(); // fails at 3
        }
        h.ctx().seek_scene_to(1).expect("seeks"); // healthy
        let model = h.session.global("harmless").expect("harmless");
        h.ctx().absorb(model);
        h.render();
        h.ctx().seek_scene_to(4).expect("seeks"); // newest, still failing
        h.render();
        h.frame(); // resume
        assert_eq!(h.reporter.invariant_failures(), 1);
        assert_eq!(failure_reports(), 1);
    }

    /// The silent re-check after a seek doesn't re-print the hook's logs.
    #[test]
    fn a_resync_prints_no_debug_log() {
        let label = "resync-trace-probe";
        let mut h = invariant_game(
            0.0,
            "{ n: m.n + 1.0 }",
            &format!("Debug.log(\"{label}\", m.n) < 3.0"),
        );
        for _ in 0..5 {
            h.frame();
        }
        let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = captured.clone();
        functor_lang::set_trace_sink(Box::new(move |line| sink.lock().unwrap().push(line)));
        h.ctx().seek_scene_to(1).expect("seeks");
        let printed = captured.lock().unwrap().iter().filter(|l| l.contains(label)).count();
        assert_eq!(printed, 0);
    }

    /// Resuming from a failing frame inside an earlier failure, after the
    /// model healed at the head, continues the failure: no new report.
    #[test]
    fn resuming_inside_an_earlier_failure_does_not_report_it_again() {
        let mut h = invariant_game(0.0, "{ n: m.n + 1.0 }", "m.n < 5.0 || m.n > 7.0");
        for _ in 0..10 {
            h.frame(); // fails at 5, holds again from 8
        }
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(5));
        h.ctx().seek_scene_to(4).expect("seeks"); // state frame 5, failing
        h.render();
        h.frame();
        assert_eq!(h.reporter.invariant_failures(), 1);
        assert_eq!(failure_reports(), 1);
    }

    /// A failing input injected before a later failure, resumed into a
    /// `tick` that repairs it, still counts: the later record was cut away.
    #[test]
    fn an_injected_failure_before_a_later_one_counts() {
        let mut h = invariant_harness(0.0, "if m.n >= 50.0 then { n: 0.0 } else { n: m.n + 1.0 }", 10.0);
        for _ in 0..10 {
            h.frame(); // fails at 10
        }
        h.ctx().seek_scene_to(4).expect("seeks"); // state frame 5
        let model = h.session.global("broken").expect("broken");
        h.ctx().absorb(model);
        h.render();
        h.frame(); // resume: the tick repairs it
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(6));
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    /// A failure settled at the frame's end, with no step recorded since, is
    /// dropped by a seek: the input that caused it goes with it.
    #[test]
    fn seeking_away_drops_an_unrecorded_failure() {
        let mut h = counting_harness(0.0, 10.0);
        for _ in 0..3 {
            h.frame();
        }
        let model = h.session.global("broken").expect("broken");
        h.ctx().absorb(model);
        h.render(); // paused at the newest frame: settles at frame 3
        assert_eq!(h.reporter.invariant().map(|v| (v.frame, v.recorded)), Some((3, false)));
        h.ctx().seek_scene_to(1).expect("seeks");
        assert_eq!(h.reporter.invariant(), None);
        assert_eq!(h.reporter.invariant_failures(), 1, "the count never falls");
    }

    /// A non-bool answer or a runtime error in `invariant` is reported once,
    /// on the same channel, without breaking the frame.
    #[test]
    fn a_non_bool_or_erroring_invariant_reports_once() {
        for (body, expected) in [
            ("m.n", "must return a bool, got a number"),
            ("m.missing > 0.0", "invariant error at"),
        ] {
            let mut h = PhysicsHarness::new(&format!(
                "let init = {{ n: 0.0 }}\n\
                 let tick = (m, dt, tts) => {{ n: m.n + 1.0 }}\n\
                 let invariant = (m) => {body}\n\
                 let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
                 Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
            ));
            for _ in 0..3 {
                h.frame();
            }
            let hits: Vec<String> = PhysicsHarness::reports()
                .into_iter()
                .filter(|r| r.contains(expected))
                .collect();
            assert_eq!(hits.len(), 1, "{body}: {:?}", PhysicsHarness::reports());
            assert_eq!(h.model.to_string(), "{ n: 3 }", "the game keeps running");
        }
    }

    #[test]
    fn a_reported_model_is_bounded() {
        let big = Value::List(std::rc::Rc::new((0..10_000).map(|n| Value::Number(n as f64)).collect()));
        let text = bounded_display(&big, 50);
        assert!(text.len() <= 50 + "…".len() && text.ends_with('…'), "{text}");
        assert_eq!(bounded_display(&Value::Number(1.5), 50), "1.5");
    }

    /// A game over `{ n }`, from `init`, whose invariant is of each step's change.
    fn change_harness(init: f64, step: &str, holds: &str) -> PhysicsHarness {
        PhysicsHarness::new(&format!(
            "let init = {{ n: {init:?} }}\n\
             let pushed = {{ n: 3.0 }}\n\
             let tick = (m, dt, tts) => {{ n: {step} }}\n\
             let invariant = (before, after) => {holds}\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
             Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        ))
    }

    /// A score that goes 1, 2, 0, 1, 2, 0…, and must never drop.
    fn dropping_harness() -> PhysicsHarness {
        change_harness(0.0, "if m.n >= 2.0 then 0.0 else m.n + 1.0", "after.n >= before.n")
    }

    /// With two parameters, `before` is the model the last step ended with.
    #[test]
    fn an_invariant_can_compare_a_step_with_the_last() {
        let mut h = dropping_harness();
        for _ in 0..2 {
            h.frame();
        }
        assert_eq!(h.reporter.invariant(), None);
        h.frame(); // 2 → 0
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        let condition = ("after.n >= before.n".to_string(), Some("0 >= 2".to_string()));
        assert_eq!(h.reporter.invariant_condition(), Some(&condition));
        for _ in 0..3 {
            h.frame(); // each step holds until the next drop
        }
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(6));
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    /// The first step is compared with `init`.
    #[test]
    fn an_invariant_can_compare_the_first_step_with_init() {
        let mut h = change_harness(5.0, "m.n - 1.0", "after.n >= before.n");
        h.frame();
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(1));
        let condition = ("after.n >= before.n".to_string(), Some("4 >= 5".to_string()));
        assert_eq!(h.reporter.invariant_condition(), Some(&condition));
    }

    /// Resuming after an input on a scrubbed frame still reports the step it
    /// resumes with.
    #[test]
    fn a_resumed_step_is_compared_with_the_frame_it_leaves() {
        let mut h = change_harness(0.0, "m.n + 1.0", "after.n - before.n <= 1.0");
        for _ in 0..4 {
            h.frame();
        }
        h.ctx().seek_scene_to(1).expect("seeks"); // n: 2
        let pushed = h.session.global("pushed").expect("pushed");
        h.ctx().absorb(pushed); // 2 → 3 holds
        assert!(!h.reporter.invariant_pending());
        h.frame(); // 2 → 4 doesn't
        assert_eq!(h.reporter.invariant_failures(), 1);
        let condition = ("after.n - before.n <= 1.0".to_string(), Some("2 <= 1".to_string()));
        assert_eq!(h.reporter.invariant_condition(), Some(&condition));
    }

    /// A change a physics answer makes is compared with the last step too, not
    /// with the model `tick` left.
    #[test]
    fn a_physics_answers_change_is_compared_with_the_last_step() {
        let mut h = PhysicsHarness::new(
            "let ballTag = Physics.tag(\"ball\")\n\
             type Msg<'h> = | Hit(hit: 'h)\n\
             let init = 10.0\n\
             let tick = (m, dt, tts) =>\n\
             \x20 (m + 1.0, Physics.raycast(Vec3.make(0.0, 20.0, 0.0), Vec3.make(0.0, 0.0 - 1.0, 0.0), 40.0, Hit))\n\
             let update = (m, msg) => if m > 11.0 then m - 3.0 else m\n\
             let invariant = (before, after) => after >= before\n\
             let physics = (m) =>\n\
             \x20 Physics.scene(Vec3.make(0.0, 0.0, 0.0),\n\
             \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 3.0, 0.0)) ])\n\
             let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0), \
             Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        );
        h.ctx().prime_physics();
        h.frame(); // 10 → 11
        assert_eq!(h.reporter.invariant_failures(), 0);
        h.frame(); // 11 → 12, then the answer: 9
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(2));
        let condition = ("after >= before".to_string(), Some("9 >= 11".to_string()));
        assert_eq!(h.reporter.invariant_condition(), Some(&condition));
    }

    /// A seek or rewind is not a step: nothing is compared across the jump.
    #[test]
    fn a_rewind_is_not_a_step_of_a_two_model_invariant() {
        let mut h = dropping_harness();
        for _ in 0..5 {
            h.frame(); // 1, 2, 0 (fails), 1, 2
        }
        h.ctx().rewind_scene_to(3).expect("rewinds"); // from 2 back to 1
        h.frame(); // 1 → 2
        assert_eq!(h.reporter.invariant_failures(), 1);
        // Back to before the drop: stepping into it fails again.
        h.ctx().seek_scene_to(1).expect("seeks");
        h.frame();
        assert_eq!(h.reporter.invariant_failures(), 2);
        assert_eq!(h.reporter.invariant().map(|v| v.frame), Some(3));
        // Onto the drop itself: not a failure again, nor one the next hides behind.
        h.ctx().seek_scene_to(2).expect("seeks");
        assert!(!h.reporter.reporting(INVARIANT_CHANNEL));
        h.frame(); // 0 → 1
        assert_eq!(h.reporter.invariant_failures(), 2);
    }

    #[test]
    fn invariant_must_take_one_model_or_two() {
        let project = functor_lang::project::load_single_source(
            "game",
            &format!("{GAME}let invariant = (a, b, c) => true\n"),
        )
        .unwrap_or_else(|e| panic!("load: {}", e.render()));
        let session = Session::load(&project.module, &mut FunctorHost)
            .unwrap_or_else(|f| panic!("session: {}", f.error.message));
        let Err(err) = validate_contract("game.fun", &session, &EntryNames::UNPREFIXED) else {
            panic!("a three-parameter invariant is a contract error");
        };
        assert!(err.contains("`invariant` must take 1 parameter `(model)` or 2"), "{err}");
    }

    /// A ball falling in vacuum, plus:
    ///
    /// * `probe` — a body the HOOK parks at whatever height its own
    ///   `Physics.position(ballTag)` read answered, so the probe's height after
    ///   frame N is exactly what the in-hook read saw on frame N;
    /// * `seen` in the model — what a `tick` read answered, so the same rule
    ///   can be checked from the pre-step side.
    ///
    /// Both reads are UNGUARDED — this is the program shape that used to wedge
    /// the runtime forever (the hook's read raised, so nothing was ever
    /// declared, so it raised again).
    const HOOK_READ_SRC: &str = "\
        let ballTag = Physics.tag(\"ball\")\n\
        let probeTag = Physics.tag(\"probe\")\n\
        let init = { n: 0.0, seen: 0.0 }\n\
        let tick = (m, dt, tts) =>\n\
        \x20 { n: m.n + 1.0, seen: Physics.position(ballTag).y }\n\
        let physics = (m) =>\n\
        \x20 Physics.scene(Vec3.make(0.0, 0.0 - 10.0, 0.0),\n\
        \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
        \x20       |> Physics.at(Vec3.make(0.0, 10.0, 0.0)),\n\
        \x20     Physics.fixed(probeTag, Physics.box(0.2, 0.2, 0.2))\n\
        \x20       |> Physics.at(Vec3.make(0.0, Physics.position(ballTag).y, 0.0)) ])\n\
        let draw = (m, tts) =>\n\
        \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
        \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";

    /// The caption keeps the body's height `invariant` saw, though the world
    /// has moved on by the time it is asked for.
    #[test]
    fn a_failed_condition_keeps_the_physics_it_read() {
        let mut h = PhysicsHarness::new(&format!(
            "{HOOK_READ_SRC}let invariant = (m) => m.n < 0.0 || Physics.position(ballTag).y != m.seen\n"
        ));
        h.ctx().prime_physics();
        h.frame();
        let failed = h.reporter.invariant_condition.clone().expect("failed").0;
        assert_eq!(failed, "m.n < 0.0 || Physics.position(ballTag).y != m.seen");
        for _ in 0..5 {
            h.frame();
        }
        let details = failure_details(&h.recorder, &h.reporter, 0);
        assert_eq!(details.condition.expect("kept").0, failed);
    }

    /// Cold start: the hook is evaluated once on `init` — declaration only,
    /// zero simulation steps — so the very first frame's reads (in `tick`, and
    /// in the hook) answer with the INITIAL DECLARED poses instead of raising.
    /// This is what the examples' `started` flags used to work around.
    #[test]
    fn the_hook_is_primed_at_init_so_the_first_frames_reads_answer() {
        let mut h = PhysicsHarness::new(HOOK_READ_SRC);
        h.ctx().prime_physics();
        // Priming declares, it does not simulate: the ball is exactly where
        // `init`'s declaration put it and no fixed frame has been recorded.
        assert_eq!(h.height("ball"), Some(10.0));
        assert_eq!(h.physics_frame, 0);
        assert_eq!(h.physics_rt.seekable_range(), None);
        // The prime's own read had no stepped world behind it, so pass 1
        // answered the identity pose and pass 2 re-declared the derived body at
        // the ball's primed height — either way the hook did not raise.
        assert_eq!(h.height("probe"), Some(10.0));

        h.frame();
        // `tick` ran BEFORE this frame's step, so its read is the primed pose.
        assert_eq!(field(&h.model, "seen"), 10.0);
        // …and so is the hook's, which runs after `tick` and before the step.
        assert_eq!(
            h.height("probe"),
            Some(10.0),
            "frame 1's in-hook read must see the primed initial pose"
        );
        assert!(
            PhysicsHarness::reports().is_empty(),
            "{:?}",
            PhysicsHarness::reports()
        );
    }

    /// Reads inside the hook are LAST frame's stepped world — the same rule
    /// `tick` follows, one frame of read latency, no error. Only `draw` sees
    /// the freshly stepped world.
    #[test]
    fn a_read_inside_the_hook_sees_last_frames_world() {
        let mut h = PhysicsHarness::new(HOOK_READ_SRC);
        h.ctx().prime_physics();
        h.frame();
        let after_first = h.height("ball").expect("ball");
        assert!(
            after_first < 10.0,
            "the ball must have fallen: {after_first}"
        );

        h.frame();
        let probe = h.height("probe").expect("probe");
        assert!(
            (probe - after_first).abs() < 1e-6,
            "the hook's read must answer with the previous frame's stepped pose \
             (probe {probe} vs previous ball {after_first})"
        );
        // `tick`, the other pre-step reader, answered the same pose…
        assert!((field(&h.model, "seen") as f32 - after_first).abs() < 1e-6);
        // …and the world `draw` reads has already moved on.
        assert!(h.height("ball").expect("ball") < after_first);
        assert!(
            PhysicsHarness::reports().is_empty(),
            "{:?}",
            PhysicsHarness::reports()
        );
    }

    /// A body whose declared pose is DERIVED from another body's is primed at
    /// its real pose, not the identity pose pass 1 read — the prime evaluates
    /// the hook a second time once pass 1's bodies exist. Otherwise frame 1's
    /// first real declaration would be a pose CHANGE, which the divergence rule
    /// turns into a teleport (and a kinematic body would carry it as velocity).
    #[test]
    fn a_derived_body_is_primed_at_its_real_pose() {
        let mut h = PhysicsHarness::new(HOOK_READ_SRC);
        h.ctx().prime_physics();
        assert_eq!(h.height("ball"), Some(10.0));
        assert_eq!(
            h.height("probe"),
            Some(10.0),
            "the second prime pass must re-declare the derived body at the \
             pose the first pass established"
        );
        assert!(PhysicsHarness::reports().is_empty());
    }

    /// A top-level `Physics.trimesh` re-declared by the hook every frame: the
    /// ball lands on it, and neither the frames nor a rewind rebuild its
    /// collider.
    #[test]
    fn a_trimesh_redeclared_every_frame_builds_once() {
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            let floor = Physics.trimesh({\n\
            \x20 positions: Bytes.fromF32le([0.0 - 5.0, 0.0, 0.0 - 5.0, 5.0, 0.0, 0.0 - 5.0,\n\
            \x20                             5.0, 0.0, 5.0, 0.0 - 5.0, 0.0, 5.0]),\n\
            \x20 triangles: Bytes.fromU32le([0.0, 2.0, 1.0, 0.0, 3.0, 2.0]) })\n\
            let init = 0.0\n\
            let tick = (m, dt, tts) => m\n\
            let physics = (m) =>\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 9.81, 0.0),\n\
            \x20   [ Physics.fixed(Physics.tag(\"floor\"), floor),\n\
            \x20     Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
            \x20       |> Physics.at(Vec3.make(0.0, 3.0, 0.0)) ])\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        let before = physics::trimesh_builds();
        h.ctx().prime_physics();
        for _ in 0..120 {
            h.frame();
        }
        let y = h.height("ball").expect("ball");
        assert!((y - 0.5).abs() < 0.02, "the ball rests on the floor: {y}");
        assert!(h.physics_rt.rewind_to_frame(30).is_empty());
        for _ in 0..30 {
            h.frame();
        }
        assert_eq!(physics::trimesh_builds() - before, 1);
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());
    }

    /// The `examples/character` game, scripted headless: holding W walks the
    /// capsule up its stairs onto the 0.75 m landing; letting go stops it
    /// there, grounded. Seeking back replays the walk bit-exact.
    #[test]
    fn the_character_example_climbs_its_stairs() {
        const SRC: &str = include_str!("../../../examples/character/game.fun");
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        let walk = crate::InputSnapshot {
            held_keys: vec![crate::Key::W],
            ..crate::InputSnapshot::default()
        };
        let idle = crate::InputSnapshot::default();
        let pos = || {
            physics::with_world(physics::DEFAULT_WORLD, |w| w.body_transform("player"))
                .flatten()
                .unwrap()
                .0
        };
        let snapshot = || physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()).unwrap();
        // Pre-step snapshots of fixed frames 45 and 100 (one step per frame).
        let mut seen = Vec::new();
        for frame in 0..120 {
            if frame == 45 || frame == 100 {
                seen.push((frame, snapshot()));
            }
            h.frame_at(physics::FIXED_DT, Some(if frame < 90 { &walk } else { &idle }));
        }
        let p = pos();
        assert!(p[0] > 3.5 && p[0] < 6.0, "on the landing: {p:?}");
        assert!((p[1] - (0.75 + 0.92)).abs() < 0.02, "standing on it: {p:?}");
        assert!((p[2] + 5.0).abs() < 0.01, "walked straight: {p:?}");
        let grounded = physics::with_world(physics::DEFAULT_WORLD, |w| w.grounded("player"));
        assert_eq!(grounded.flatten(), Some(true));
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());

        // Seeking replays the recorded moves from a keyframe, bit-exact.
        for (frame, expected) in seen {
            assert!(h.physics_rt.seek_to_frame(frame).is_empty());
            assert!(snapshot() == expected, "frame {frame} replays bit-exact");
        }
    }

    /// Scrubbing back, then back to the newest frame (the desktop scrubber's
    /// "drag past the end" path), must restore the live world too: that frame
    /// ended at the live tail, but the earlier scrub parked the world
    /// mid-history. Resuming then records consecutively.
    #[test]
    fn the_character_example_resumes_after_scrubbing_back_to_the_newest_frame() {
        const SRC: &str = include_str!("../../../examples/character/game.fun");
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        let walk = crate::InputSnapshot {
            held_keys: vec![crate::Key::W],
            ..crate::InputSnapshot::default()
        };
        let snapshot = || physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()).unwrap();
        for _ in 0..60 {
            h.frame_at(physics::FIXED_DT, Some(&walk));
        }
        let tail = snapshot();
        let (_, newest) = h.recorder.scene_frame_range().unwrap();

        let seek = |h: &mut PhysicsHarness, frame| {
            h.recorder
                .seek_scene_to(frame, &mut h.model, &mut h.physics_rt, &mut h.physics_frame, true)
                .unwrap();
        };
        seek(&mut h, newest - 23);
        assert!(snapshot() != tail, "the scrub parks the world mid-history");
        seek(&mut h, newest);
        assert!(snapshot() == tail, "the newest frame restores the live tail");

        // Resume: commits the scrub at the newest frame and keeps recording.
        for _ in 0..30 {
            h.frame_at(physics::FIXED_DT, Some(&walk));
        }
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());
    }

    /// A raycast answers after the step, and its `update` queues an impulse
    /// for the NEXT step: the frame ends with that command in flight. Seeking,
    /// rewinding, or resuming from a scrub must restore it, or the branch
    /// drops the kick.
    #[test]
    fn restoring_a_frame_keeps_its_in_flight_physics_commands() {
        // The kick grows each frame, so every frame's in-flight command differs.
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            type Msg<'h> = | Hit(hit: 'h)\n\
            let init = 0.0\n\
            let tick = (m, dt, tts) =>\n\
            \x20 (m + 1.0, Physics.raycast(Vec3.make(0.0, 20.0, 0.0), Vec3.make(0.0, 0.0 - 1.0, 0.0), 40.0, Hit))\n\
            let update = (m, msg) =>\n\
            \x20 match msg with\n\
            \x20 | Hit(h) => (m, Physics.applyImpulse(ballTag, Vec3.make(0.0, 0.01 * m, 0.0)))\n\
            let physics = (m) =>\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 9.81, 0.0),\n\
            \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 3.0, 0.0)) ])\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        let snapshot = || physics::with_world(physics::DEFAULT_WORLD, |w| w.snapshot()).unwrap();
        let mut ends = Vec::new();
        for _ in 0..40 {
            h.frame();
            ends.push(snapshot());
        }
        assert!(!h.physics_rt.pending_commands().is_empty(), "the kick is in flight");

        // A rewind straight from the live tail.
        h.recorder
            .rewind_scene_to(
                20,
                &mut h.model,
                &mut h.physics_rt,
                &mut h.physics_frame,
                true,
                &mut h.prev_tts,
            )
            .unwrap();
        assert!(snapshot() == ends[20], "the rewind restores frame 20 as it ended");
        h.frame();
        assert!(snapshot() == ends[21], "the branch replays frame 21 exactly");

        // A scrub, then Resume: the commit branches from the scrubbed frame.
        h.recorder
            .seek_scene_to(10, &mut h.model, &mut h.physics_rt, &mut h.physics_frame, true)
            .unwrap();
        assert!(snapshot() == ends[10], "the scrub shows frame 10 as it ended");
        h.frame();
        assert!(snapshot() == ends[11], "resuming replays frame 11 exactly");
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());
    }

    /// A `Physics.reset` returned on a frame too short to step stays queued
    /// through a hot reload that rebuilds the body, and through a rewind to
    /// that frame. Every `draw` sees the old throw or the whole reset.
    #[test]
    fn a_reset_queued_across_a_hot_reload_and_a_rewind_applies_whole() {
        let src = |mass: &str| {
            format!(
                "let ballTag = Physics.tag(\"ball\")\n\
                 let still = Vec3.make(0.0, 0.0, 0.0)\n\
                 let tee = {{ position: {{ x: 9.0, y: 1.0, z: 0.0 }}, forward: {{ x: 0.0, y: 0.0, z: 1.0 }}, up: {{ x: 0.0, y: 1.0, z: 0.0 }} }}\n\
                 let init = 0.0\n\
                 let tick = (m, dt, tts) =>\n\
                 \x20 if m == 10.0 then (m + 1.0, Physics.reset(ballTag, {{ pose: tee, velocity: still, angularVelocity: still }}))\n\
                 \x20 else (m + 1.0, Effect.none())\n\
                 let physics = (m) =>\n\
                 \x20 Physics.scene(still, [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
                 \x20   |> Physics.mass({mass}) |> Physics.velocity(Vec3.make(2.0, 0.0, 0.0)) ])\n\
                 let draw = (m, tts) =>\n\
                 \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), still), Scene.cube())\n"
            )
        };
        let state = || {
            physics::with_world(physics::DEFAULT_WORLD, |w| {
                (w.body_transform("ball").unwrap().0[0], w.body_velocity("ball").unwrap()[0])
            })
            .unwrap()
        };
        let mut h = PhysicsHarness::new(&src("1.0"));
        h.ctx().prime_physics();
        for _ in 0..10 {
            h.frame();
        }
        let thrown = state();
        assert!(thrown.0 < 1.0 && thrown.1 == 2.0, "{thrown:?}");
        h.frame_at(physics::FIXED_DT * 0.25, None);
        assert_eq!(h.physics_rt.pending_commands().len(), 1);
        assert_eq!(state(), thrown, "no step yet, so nothing of it shows");

        // The reload: a new session over the same model and world.
        h.session = PhysicsHarness::load(&src("5.0"));
        h.frame();
        assert_eq!(state(), (9.0, 0.0));
        for _ in 0..5 {
            h.frame();
            assert_eq!(state(), (9.0, 0.0));
        }
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());

        // Back to the short frame (the eleventh): the reset is in flight again.
        h.ctx().rewind_scene_to(10).unwrap();
        assert_eq!(state(), thrown);
        h.frame();
        assert_eq!(state(), (9.0, 0.0));
    }

    /// At 90 Hz most ticks run without a physics step after the last, so they
    /// read a stale `grounded`: the example's jump must still leave the ground.
    #[test]
    fn the_character_example_jumps_at_90_hz() {
        const SRC: &str = include_str!("../../../examples/character/game.fun");
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        let dt = 1.0 / 90.0;
        let idle = crate::InputSnapshot::default();
        let jump = crate::InputSnapshot {
            held_keys: vec![crate::Key::Space],
            ..crate::InputSnapshot::default()
        };
        let height = |h: &PhysicsHarness| h.height("player").unwrap();
        for _ in 0..60 {
            h.frame_at(dt, Some(&idle));
        }
        let rest = height(&h);
        let mut top = rest;
        for frame in 0..120 {
            h.frame_at(dt, Some(if frame < 3 { &jump } else { &idle }));
            top = top.max(height(&h));
        }
        // 4.5 m/s under 9.81 m/s² peaks about 1 m up.
        assert!(top - rest > 0.9, "jumped {} m", top - rest);
        assert!((height(&h) - rest).abs() < 0.01, "landed again");
        assert!(PhysicsHarness::reports().is_empty(), "{:?}", PhysicsHarness::reports());
    }

    /// Priming declares; it does not simulate — and rapier's broad phase
    /// ingests colliders at the step, so a synchronous ray query still misses
    /// on frame 1 while body reads answer. Pinning the caveat the docs state.
    #[test]
    fn a_primed_world_answers_body_reads_but_not_casts_until_it_steps() {
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            let init = { y: 0.0 - 1.0, hit: false }\n\
            let tick = (m, dt, tts) =>\n\
            \x20 { y: Physics.position(ballTag).y,\n\
            \x20   hit: Physics.cast(Vec3.make(0.0, 12.0, 0.0),\n\
            \x20                     Vec3.make(0.0, 0.0 - 1.0, 0.0), 20.0).hit }\n\
            let physics = (m) =>\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 10.0, 0.0),\n\
            \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
            \x20       |> Physics.at(Vec3.make(0.0, 10.0, 0.0)) ])\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        h.frame();
        assert_eq!(field(&h.model, "y"), 10.0, "the body read answers");
        assert_eq!(
            h.model.to_string().contains("hit: true"),
            false,
            "a cast against a primed-but-unstepped world misses (documented)"
        );
        h.frame();
        assert!(
            h.model.to_string().contains("hit: true"),
            "once a step has run the cast answers: {}",
            h.model
        );
        assert!(PhysicsHarness::reports().is_empty());
    }

    /// The degraded notice has its OWN dedupe channel, so a broken hook that
    /// also provokes a per-frame command warning does not make the two
    /// alternate through `report_once`'s single slot and flood at 60 Hz.
    #[test]
    fn a_degraded_frame_does_not_flood_alongside_command_warnings() {
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            let ghostTag = Physics.tag(\"ghost\")\n\
            let init = { n: 0.0 }\n\
            let tick = (m, dt, tts) =>\n\
            \x20 ({ n: m.n + 1.0 },\n\
            \x20  Physics.applyImpulse(ghostTag, Vec3.make(0.0, 1.0, 0.0)))\n\
            let physics = (m) =>\n\
            \x20 let boom = Physics.position(ghostTag) in\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 10.0, 0.0),\n\
            \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
            \x20       |> Physics.at(Vec3.make(0.0, 10.0, 0.0)) ])\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        // The hook reads `ghost`, which it never declares: the prime tolerates
        // it (identity pose) and declares the ball; every later frame degrades,
        // while `tick` commands the same unknown tag once per frame.
        h.ctx().prime_physics();
        for _ in 0..6 {
            h.frame();
        }
        let reports = PhysicsHarness::reports();
        assert_eq!(
            reports.len(),
            2,
            "one degraded notice + one command warning, not one pair per frame: {reports:?}"
        );
        assert!(reports.iter().any(|r| r.contains("physics error")), "{reports:?}");
        assert!(
            reports.iter().any(|r| r.contains("ghost")),
            "the command warning still surfaces: {reports:?}"
        );
        // …and the world the prime declared keeps stepping through all of it.
        assert!(h.height("ball").expect("ball") < 10.0);
    }

    /// The prime's identity-pose read is scoped to the prime ALONE: a tag the
    /// hook never declares (a typo) still raises from frame 1 on — loudly,
    /// once, with the world kept and stepping.
    #[test]
    fn an_undeclared_tag_still_raises_after_the_prime() {
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            let init = { n: 0.0 }\n\
            let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
            let physics = (m) =>\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 10.0, 0.0),\n\
            \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
            \x20       |> Physics.at(Vec3.make(0.0, 10.0 + Physics.position(Physics.tag(\"bal\")).y, 0.0)) ])\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        assert!(
            PhysicsHarness::reports().is_empty(),
            "the prime read answers"
        );
        assert_eq!(h.height("ball"), Some(10.0));

        h.frame();
        h.frame();
        let reports = PhysicsHarness::reports();
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert!(reports[0].contains("no body tagged \"bal\""), "{reports:?}");
        // Degraded, not wedged: the primed declaration is kept and stepping.
        assert!(h.height("ball").expect("ball") < 10.0);
    }

    /// One number field out of a record model.
    fn field(model: &Value, name: &str) -> f64 {
        match model {
            Value::Record(fields) => match fields.iter().find(|(f, _)| f == name) {
                Some((_, Value::Number(n))) => *n,
                _ => panic!("no number field `{name}` in {model}"),
            },
            other => panic!("not a record: {other}"),
        }
    }

    /// A broken contract names its values: a hook that fails with new ones
    /// each frame still logs once.
    #[test]
    fn a_contract_broken_with_new_values_each_frame_logs_once() {
        for hook in ["tick", "physics"] {
            let physics = if hook == "physics" { "check(m.n)" } else { "m" };
            let tick = if hook == "tick" { "check(m.n + tts)" } else { "m.n + 1.0" };
            let mut h = PhysicsHarness::new(&format!(
                "let check = (x: float): float requires x < 0.0 => x\n\
                 let init = {{ n: 0.0 }}\n\
                 let tick = (m, dt, tts) => {{ n: {tick} }}\n\
                 let physics = (m) => let ignored = {physics} in\n\
                 \x20 Physics.scene(Vec3.make(0.0, 0.0, 0.0), [])\n\
                 let draw = (m, tts) => m\n"
            ));
            for _ in 0..5 {
                h.frame();
            }
            let reports = PhysicsHarness::reports();
            assert_eq!(reports.len(), 1, "{hook}: {reports:?}");
            assert!(reports[0].contains("contract of `check` failed"), "{reports:?}");
            let errors = h.reporter.errors().state();
            assert_eq!((errors.last.len(), errors.last[0].count), (1, 5), "{hook}: {errors:?}");
        }
    }

    /// Two broken clauses in one hook are two errors, though they alternate.
    #[test]
    fn a_physics_hook_failing_in_two_places_logs_both() {
        let mut h = PhysicsHarness::new(
            "let a = (x: float): float requires x < 0.0 => x\n\
             let b = (x: float): float requires x < 0.0 => x\n\
             let init = { n: 0.0, odd: false }\n\
             let tick = (m, dt, tts) => { n: m.n + 1.0, odd: m.odd == false }\n\
             let physics = (m) => let ignored = if m.odd then a(m.n) else b(m.n) in\n\
             \x20 Physics.scene(Vec3.make(0.0, 0.0, 0.0), [])\n\
             let draw = (m, tts) => m\n",
        );
        for _ in 0..6 {
            h.frame();
        }
        let reports = PhysicsHarness::reports();
        assert_eq!(reports.len(), 2, "{reports:?}");
        assert!(reports[0].contains("contract of `a`") && reports[1].contains("contract of `b`"), "{reports:?}");
    }

    /// A hook that starts erroring must not wedge the world: the previous
    /// frame's declaration is kept, the world keeps stepping, and the teaching
    /// error is surfaced ONCE.
    #[test]
    fn a_hook_error_degrades_loudly_instead_of_wedging_the_world() {
        const SRC: &str = "\
            let ballTag = Physics.tag(\"ball\")\n\
            let ghostTag = Physics.tag(\"ghost\")\n\
            let init = { n: 0.0 }\n\
            let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
            let world = (m) =>\n\
            \x20 Physics.scene(Vec3.make(0.0, 0.0 - 10.0, 0.0),\n\
            \x20   [ Physics.dynamic(ballTag, Physics.sphere(0.5))\n\
            \x20       |> Physics.at(Vec3.make(0.0, 10.0, 0.0)) ])\n\
            let physics = (m) =>\n\
            \x20 if m.n > 2.0 then\n\
            \x20   let boom = Physics.position(ghostTag) in\n\
            \x20   world(m)\n\
            \x20 else world(m)\n\
            let draw = (m, tts) =>\n\
            \x20 Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0 - 5.0),\n\
            \x20                              Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n";
        let mut h = PhysicsHarness::new(SRC);
        h.ctx().prime_physics();
        // Two healthy frames, then the hook starts raising on every call.
        h.frame();
        h.frame();
        assert!(PhysicsHarness::reports().is_empty());
        let healthy = h.height("ball").expect("ball");
        let healthy_frame = h.physics_frame;

        let mut last = healthy;
        for _ in 0..5 {
            h.frame();
            let now = h
                .height("ball")
                .expect("the world must survive the hook error");
            assert!(
                now < last,
                "the world must keep stepping through a broken hook ({now} vs {last})"
            );
            last = now;
        }
        assert!(
            h.physics_frame > healthy_frame + 4,
            "every frame must still simulate: {} -> {}",
            healthy_frame,
            h.physics_frame
        );
        let reports = PhysicsHarness::reports();
        assert_eq!(reports.len(), 1, "the error must surface ONCE: {reports:?}");
        assert!(reports[0].contains("physics error"), "{reports:?}");
        assert!(
            reports[0].contains("keeping the previous frame"),
            "the error must teach what the runtime did instead: {reports:?}"
        );
    }
}
