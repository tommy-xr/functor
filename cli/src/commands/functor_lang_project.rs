//! CLI support for Functor Lang projects (docs/functor-lang.md Track C4): a
//! `functor.json` with `"language": "functor-lang"` routes `build`/`run`/`develop` to
//! the interpreter instead of the Fable→cargo pipeline.
//!
//! - `build` is the strict gate: parse + lower + typecheck, with `functor-lang check`
//!   diagnostics as **errors** (the runner treats them as warnings so the
//!   dev loop stays permissive; the build command is where they block).
//! - `run` drives the desktop runtime's run loop IN-PROCESS on the entry file
//!   (cwd = the game dir, so asset paths resolve as usual) — post-E3 there is a
//!   single `functor` binary, no separate runner child process.
//! - `develop` is `run`: the Functor Lang producer hot-reloads on save by itself — no
//!   external file watcher, no rebuild. State is preserved across edits.
//! - `run wasm` serves the project with the Functor Lang index page (docs/functor-lang.md C5):
//!   nothing compiles — the `.fun` source ships as text, fetched and
//!   interpreted by the embedded web runtime. Hot reload is native-only;
//!   reload the page to pick up edits.

use std::collections::BTreeSet;
use std::io::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use clap::Parser;
use functor_lang::Code;
use functor_runtime_common::data_watch::DataWatch;
use functor_runtime_common::debug_protocol::DEFAULT_DEVELOP_PORT;
use functor_runtime_common::runtime_settings::ExternalPrefix;
use functor_runtime_common::storage::ProjectReader;

use super::project_files;
use crate::output::{emit, CodedError, Event, Severity};
// `util` (the shell-command runner + wasm dev server) is only used by the
// `web`-gated `run wasm` path.
#[cfg(feature = "web")]
use crate::util::{self, ShellCommand, WasmDevServer};
use crate::Environment;

/// The Functor Lang project settings read from `functor.json`.
#[derive(Debug)]
pub struct FunctorLangProject {
    /// The game source, relative to the project dir (default `game.fun`).
    pub entry: String,
    /// The role's entry-point binding prefix (same-file entries): every
    /// canonical entry binding resolves through it as camelCase (`"server"`
    /// → `serverInit`/`serverTick`/…). Empty = the classic unprefixed
    /// contract. Declared per role as `{ "file": "game.fun", "prefix":
    /// "server" }` so two roles can share one file.
    pub prefix: String,
    /// The role's inline entry MODULE (same-file entries): the role's entry
    /// bindings are that `module` block's members (`"Server"` →
    /// `Server.init`/`Server.tick`/…). Declared per role as `{ "file":
    /// "game.fun", "module": "Server" }` — the PREFERRED same-file form
    /// (`prefix` is the transitional one, and the two are mutually
    /// exclusive). Empty = not a module role.
    pub module: String,
    /// The role's name in `entries` (`server`), or empty for a project with a
    /// single `entry` — config errors name the role.
    pub role: String,
    /// Host ports `run vr` bridges with `adb reverse tcp:P tcp:P`, so the
    /// headset's `http://127.0.0.1:P` reaches this machine. Declared per role
    /// as `{ "file": "game.fun", "reverse": [9000] }`; other shells ignore it.
    pub reverse: Vec<u16>,
    /// Whether physical relative mouse input is captured and routed to the game.
    pub mouse_capture: bool,
    /// Whether the shell exposes an absolute pointer to the game.
    pub cursor: CursorPolicy,
    /// `--mount name=PATH` overrides of this machine's mounts.
    pub mounts: Vec<String>,
}

/// Shell pointer behavior declared by `functor.json`'s `cursor` field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorPolicy {
    /// Keep the system cursor in its ordinary shell/UI mode.
    #[default]
    Captured,
    /// Keep the system cursor visible and deliver absolute pointer input.
    Visible,
}

impl CursorPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Captured => "captured",
            Self::Visible => "visible",
        }
    }
}

/// The entry layout `functor.json` declares: the classic single `entry`, or a
/// named `entries` map for projects whose roles share one directory of modules
/// (e.g. `{"client": "client.fun", "server": "server.fun"}` beside a shared
/// `protocol.fun`). Selection happens in [`FunctorLangConfig::select`] so every
/// command resolves the same way.
enum FunctorLangEntries {
    Single(String),
    Named(Vec<(String, serde_json::Value)>),
    /// Both `entry` and `entries` were declared — ambiguous, refused at selection.
    Conflicting,
    /// `entries` was declared but is not an object — refused at selection.
    Malformed,
}

/// What `detect` reads from `functor.json`, before an entry is selected.
pub struct FunctorLangConfig {
    entries: FunctorLangEntries,
    mouse_capture: Result<Option<bool>, String>,
    cursor: Option<serde_json::Value>,
}

fn manifest_mouse_capture(json: &serde_json::Value) -> Result<Option<bool>, String> {
    if json.get("viewer").is_some() {
        return Err(
            "functor.json `viewer.camera.control` was removed; remove `viewer` \
for the default captured game input, or use top-level `\"mouseCapture\": false` \
to keep the pointer free"
                .to_string(),
        );
    }
    match json.get("mouseCapture") {
        None => Ok(None),
        Some(serde_json::Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err("functor.json `mouseCapture` must be true or false".to_string()),
    }
}

/// Read `functor.json` and return the Functor Lang project settings when
/// `"language": "functor-lang"` — `None` (the F#/Fable pipeline) otherwise, including
/// for projects whose `functor.json` is empty or has no `language` field.
pub fn detect(working_directory: &str) -> Option<FunctorLangConfig> {
    let path = Path::new(working_directory).join("functor.json");
    let content = std::fs::read_to_string(path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;
    if json.get("language").and_then(|v| v.as_str()) != Some("functor-lang") {
        return None;
    }
    let entries = match (json.get("entry"), json.get("entries")) {
        (Some(_), Some(_)) => FunctorLangEntries::Conflicting,
        (None, Some(serde_json::Value::Object(map))) => {
            FunctorLangEntries::Named(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        // A non-object `entries` is shaped wrong; carry that so selection
        // reports it instead of silently running the default entry.
        (None, Some(_)) => FunctorLangEntries::Malformed,
        (entry, None) => FunctorLangEntries::Single(
            entry
                .and_then(|v| v.as_str())
                .unwrap_or("game.fun")
                .to_string(),
        ),
    };
    Some(FunctorLangConfig {
        entries,
        mouse_capture: manifest_mouse_capture(&json),
        cursor: json.get("cursor").cloned(),
    })
}

impl FunctorLangConfig {
    fn cursor_policy(&self) -> Result<CursorPolicy, Error> {
        match self.cursor.as_ref() {
            None => Ok(CursorPolicy::Captured),
            Some(value) if value.as_str() == Some("visible") => Ok(CursorPolicy::Visible),
            Some(value) if value.as_str() == Some("captured") => Err(Error::other(
                "functor.json `cursor: \"captured\"` was removed; remove `cursor` \
because capture is now the default",
            )),
            Some(_) => Err(Error::other(
                "functor.json `cursor` only supports \"visible\"",
            )),
        }
    }

    /// Resolve which entry this invocation runs. `requested` is the CLI's
    /// `--entry <name>`; a `Named` project with no request defaults to
    /// `client`, or the sole entry.
    pub fn select(&self, requested: Option<&str>) -> Result<FunctorLangProject, Error> {
        let requested_mouse_capture = *self
            .mouse_capture
            .as_ref()
            .map_err(|message| Error::other(message.clone()))?;
        let cursor = self.cursor_policy()?;
        if requested_mouse_capture == Some(true) && cursor == CursorPolicy::Visible {
            return Err(Error::other(
                "functor.json cannot combine `\"mouseCapture\": true` with \
`\"cursor\": \"visible\"` — choose captured or absolute mouse input",
            ));
        }
        // Games capture relative mouse input by default. An absolute-pointer
        // project opts into `cursor: "visible"`, which naturally disables
        // capture unless the manifest explicitly asks for the contradictory
        // combination above.
        let mouse_capture = requested_mouse_capture.unwrap_or(cursor != CursorPolicy::Visible);
        let project = |role: &str, entry: String, prefix: String, module: String, reverse| {
            FunctorLangProject {
                entry,
                prefix,
                module,
                role: role.to_string(),
                reverse,
                mouse_capture,
                cursor,
                mounts: Vec::new(),
            }
        };
        match &self.entries {
            FunctorLangEntries::Conflicting => Err(CodedError::new(
                Code::EntryContract,
                "functor.json declares both `entry` and `entries` — keep one".to_string(),
            )),
            FunctorLangEntries::Malformed => Err(CodedError::new(
                Code::EntryContract,
                "functor.json `entries` must be a map of name → .fun path (or \
{ \"file\": …, \"module\": … }) — e.g. {\"client\": \"client.fun\", \"server\": \"server.fun\"}"
                    .to_string(),
            )),
            FunctorLangEntries::Single(entry) => match requested {
                None => Ok(project(
                    "",
                    entry.clone(),
                    String::new(),
                    String::new(),
                    Vec::new(),
                )),
                Some(name) => Err(Error::other(format!(
                    "--entry {name}: this project has a single `entry` — `--entry` picks from \
an `entries` map in functor.json"
                ))),
            },
            FunctorLangEntries::Named(map) => {
                let names = || {
                    map.iter()
                        .map(|(k, _)| k.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let pick = |name: &str, value: &serde_json::Value| {
                    pick_entry(name, value)
                        .map(|(entry, prefix, module, reverse)| {
                            project(name, entry, prefix, module, reverse)
                        })
                        .map_err(|e| CodedError::new(Code::EntryContract, e.to_string()))
                };
                match requested {
                    Some(name) => match map.iter().find(|(k, _)| k == name) {
                        Some((k, v)) => pick(k, v),
                        None => Err(Error::other(format!(
                            "no entry named `{name}` in functor.json (available: {})",
                            names()
                        ))),
                    },
                    None => match map.as_slice() {
                        [] => Err(CodedError::new(
                            Code::EntryContract,
                            "functor.json `entries` must be a non-empty map of \
name → .fun path (e.g. {\"client\": \"client.fun\", \"server\": \"server.fun\"})"
                                .to_string(),
                        )),
                        [(k, v)] => pick(k, v),
                        _ => match map.iter().find(|(k, _)| k == "client") {
                            Some((k, v)) => pick(k, v),
                            None => Err(Error::other(format!(
                                "functor.json declares multiple entries ({}) — pick one with \
--entry <name>",
                                names()
                            ))),
                        },
                    },
                }
            }
        }
    }

    /// Does `entries` declare one named `name`?
    pub fn has_entry(&self, name: &str) -> bool {
        matches!(&self.entries, FunctorLangEntries::Named(map) if map.iter().any(|(k, _)| k == name))
    }

    /// Does this project use the named-`entries` form? `build`'s contract
    /// gate — which EVALUATES the role's top-level defs to resolve its
    /// (possibly prefixed) bindings — is scoped to it, so a classic single
    /// `entry` keeps the old "typecheck only, run nothing" build semantics.
    pub fn is_named(&self) -> bool {
        matches!(self.entries, FunctorLangEntries::Named(_))
    }

    /// Every declared entry, resolved — `build` validates each role's
    /// contract, and the example-sweep test typechecks each.
    pub fn all(&self) -> Result<Vec<FunctorLangProject>, Error> {
        match &self.entries {
            FunctorLangEntries::Named(map) => {
                map.iter().map(|(k, _)| self.select(Some(k))).collect()
            }
            _ => self.select(None).map(|p| vec![p]),
        }
    }
}

/// Resolve one `entries` value: the classic string form (`"client.fun"`), or
/// the object form for same-file entries — `{ "file": "game.fun", "module":
/// "Server" }`, whose entry bindings ARE that inline module's members
/// (`Server.init`/`Server.tick`/…), and the transitional `{ "file":
/// "game.fun", "prefix": "server" }`, which resolves them through the prefix
/// as camelCase (`serverInit`/`serverTick`/…). The two name bindings
/// differently, so a role declares at most one. Malformed shapes get teaching
/// errors naming the exact fix. The object form may also list `reverse`
/// ports (see [`reverse_ports`]). Returns `(entry, prefix, module, reverse)`;
/// the caller folds in the project-wide settings.
fn pick_entry(
    name: &str,
    value: &serde_json::Value,
) -> Result<(String, String, String, Vec<u16>), Error> {
    match value {
        serde_json::Value::String(entry) if !entry.is_empty() => {
            Ok((entry.clone(), String::new(), String::new(), Vec::new()))
        }
        serde_json::Value::Object(map) => {
            if let Some(unknown) = map
                .keys()
                .find(|k| !matches!(k.as_str(), "file" | "prefix" | "module" | "reverse"))
            {
                return Err(Error::other(format!(
                    "functor.json entry `{name}`: unknown key \"{unknown}\" — the object form \
takes \"file\", one of \"module\" / \"prefix\", and optionally \"reverse\""
                )));
            }
            let entry = match map.get("file") {
                Some(serde_json::Value::String(file)) if !file.is_empty() => file.clone(),
                _ => {
                    return Err(Error::other(format!(
                        "functor.json entry `{name}`: the object form needs a \"file\" — \
{{ \"file\": \"game.fun\", \"module\": \"{}\" }}",
                        capitalized(name)
                    )))
                }
            };
            let prefix = match map.get("prefix") {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(prefix)) => prefix.clone(),
                Some(_) => {
                    return Err(Error::other(format!(
                        "functor.json entry `{name}`: \"prefix\" must be a string — the \
camelCase binding prefix (e.g. \"server\" resolves serverInit/serverTick/…)"
                    )))
                }
            };
            // A prefix concatenates into binding NAMES, so it must itself be a
            // valid identifier — refuse `"my server"` here, not as a baffling
            // "has no top-level `let my serverInit`" later. The rule is the
            // shared one every role carrier validates with.
            if !functor_runtime_common::functor_lang_producer::EntryRole::is_valid_prefix(&prefix) {
                return Err(Error::other(format!(
                    "functor.json entry `{name}`: \"prefix\" must be a valid identifier \
(it becomes the binding prefix: `{prefix}Init`, `{prefix}Tick`, …)"
                )));
            }
            let module = match map.get("module") {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(module)) => module.clone(),
                Some(_) => {
                    return Err(Error::other(format!(
                        "functor.json entry `{name}`: \"module\" must be a string — the inline \
module holding this role's entry bindings (e.g. \"Server\" resolves Server.init/Server.tick/…)"
                    )))
                }
            };
            // The two same-file forms name bindings differently, so a role
            // declaring both is ambiguous — refused like `entry` + `entries`.
            if !module.is_empty() && !prefix.is_empty() {
                return Err(Error::other(format!(
                    "functor.json entry `{name}`: keep one of \"module\" and \"prefix\" — \
\"module\" resolves {module}.init/{module}.tick/…, \"prefix\" resolves \
{prefix}Init/{prefix}Tick/…"
                )));
            }
            // A module role names a `module Server { … }` block, so it must be
            // spelled like one — refuse `"my server"` (or a lowercase name,
            // which the parser rejects at the declaration) here, not as a
            // baffling missing-block error later.
            if !functor_runtime_common::functor_lang_producer::EntryRole::is_valid_module(&module) {
                return Err(Error::other(format!(
                    "functor.json entry `{name}`: \"module\" must be a Capitalized inline \
module name (it is the block's own name: `module {module} {{ … }}`)"
                )));
            }
            let reverse = reverse_ports(name, map.get("reverse"))?;
            Ok((entry, prefix, module, reverse))
        }
        _ => Err(Error::other(format!(
            "functor.json entry `{name}` must be a path to a .fun file, or \
{{ \"file\": \"game.fun\", \"module\": \"{}\" }} for a same-file role",
            capitalized(name)
        ))),
    }
}

/// A role's `reverse` list: distinct TCP ports (1–65535) that `run vr`
/// `adb reverse`s, so a game's `http://127.0.0.1:9000` on the headset reaches
/// a server on this machine, as it does on desktop.
fn reverse_ports(name: &str, value: Option<&serde_json::Value>) -> Result<Vec<u16>, Error> {
    let shape = || {
        Error::other(format!(
            "functor.json entry `{name}`: \"reverse\" must be a list of TCP ports \
(1–65535), e.g. [9000]"
        ))
    };
    let items = match value {
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Array(items)) => items,
        Some(_) => return Err(shape()),
    };
    let mut ports = Vec::new();
    for item in items {
        let port = item
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p != 0)
            .ok_or_else(shape)?;
        if ports.contains(&port) {
            return Err(Error::other(format!(
                "functor.json entry `{name}`: \"reverse\" lists port {port} twice"
            )));
        }
        // `run vr` forwards this port to the headset; reversing it too loops.
        if port == VR_PORT {
            return Err(Error::other(format!(
                "functor.json entry `{name}`: \"reverse\" can't list {VR_PORT} — \
`run vr` already uses it for the headset's debug endpoint"
            )));
        }
        ports.push(port);
    }
    Ok(ports)
}

/// A role name spelled as an inline module name (`server` → `Server`) — used
/// only to make the config errors' suggestions concrete.
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

impl FunctorLangProject {
    pub(crate) fn entry_path(&self, working_directory: &str) -> Result<PathBuf, Error> {
        let path = Path::new(working_directory).join(&self.entry);
        if !path.exists() {
            return Err(CodedError::new(
                Code::LoadUnreadable,
                format!("functor-lang entry not found: {}", path.display()),
            ));
        }
        Ok(path)
    }

    /// The `external` folders (never pushed or bundled), relative to the
    /// project root: `"ss2/"`, or `"src/ss2/"` for an entry in `src/`.
    fn external_dirs(&self, externals: &[ExternalPrefix]) -> Vec<String> {
        let base = entry_dir(&self.entry);
        externals
            .iter()
            .map(|external| format!("{base}{}", external.prefix))
            .collect()
    }

    /// `config`'s `Config.external` declarations, from the project on disk
    /// (see [`Self::config_externals`]).
    fn externals(&self, working_directory: &str) -> Result<Vec<ExternalPrefix>, Error> {
        let project = functor_lang::project::load_with_bundled_modules_in(
            &self.entry_path(working_directory)?,
            &std::collections::HashMap::new(),
            &functor_prelude::bundled_modules(),
            Some(Path::new(working_directory)),
        )
        .map_err(CodedError::located)?;
        self.config_externals(&project)
    }

    /// `config`'s `Config.external` declarations, read before anything runs:
    /// only `config` and the definitions it uses are evaluated, and they may
    /// not read files (the external prefixes say where files come from).
    fn config_externals(
        &self,
        project: &functor_lang::project::Project,
    ) -> Result<Vec<ExternalPrefix>, Error> {
        use functor_lang::ir::ExprKind;
        use functor_runtime_common::functor_lang_prelude::{externals_of, FunctorHost};
        let names = self
            .entry_role()
            .resolve(&self.entry, project)
            .map_err(|e| CodedError::new(Code::EntryContract, e))?;
        let defs: std::collections::HashMap<&str, &functor_lang::ir::Def> = project
            .module
            .defs
            .iter()
            .map(|def| (def.name.as_str(), def))
            .collect();
        if !defs.contains_key(names.config) {
            return Ok(Vec::new());
        }
        // The `impure[file]` built-ins. Every def `config` names is
        // evaluated now, data values too, so any read among them counts.
        let file_readers: std::collections::HashSet<&str> = project
            .module
            .signatures
            .iter()
            .filter(|sig| sig.reads.contains(&functor_lang::reads::ReadClass::File))
            .map(|sig| sig.name.as_str())
            .collect();
        // The names `expr` uses, and its first read of what isn't there yet
        // (a file, the launch args), with why not.
        let scan = |expr: &functor_lang::ir::Expr, pending: &mut Vec<String>| {
            let mut reads = None;
            crate::util::asset_verify::walk(expr, &mut |expr| match &expr.kind {
                ExprKind::Global(name) => pending.push(name.clone()),
                ExprKind::External(path) => {
                    let api = path.join(".");
                    let why = if file_readers.contains(api.as_str()) {
                        ("files", "it's read first, to learn which paths are external")
                    } else if api == "Launch.args" {
                        ("launch args", "it's read before the game is launched")
                    } else {
                        return;
                    };
                    reads.get_or_insert((api, why, expr.span));
                }
                _ => {}
            });
            reads
        };
        let mut needed = std::collections::HashSet::new();
        let mut pending = vec![names.config.to_string()];
        // `unit` constructors and operators run implicitly (a suffixed
        // literal, a branded `+`), so they count as used too.
        let units = project.module.units.iter().map(|unit| &unit.target);
        let mut roots: Vec<&functor_lang::ir::Expr> = units
            .chain(project.module.unit_ops.iter().map(|op| &op.target))
            .collect();
        loop {
            let expr = match roots.pop() {
                Some(expr) => expr,
                None => {
                    let Some(name) = pending.pop() else { break };
                    match defs.get(name.as_str()) {
                        Some(def) if needed.insert(name) => &def.value,
                        _ => continue,
                    }
                }
            };
            if let Some((api, (what, why), span)) = scan(expr, &mut pending) {
                return Err(CodedError::located(project.sources.error(
                    Code::ReadPhase,
                    span,
                    format!(
                        "`config` can't read {what} ({api}): {why} — read it in a top-level \
value `config` doesn't use"
                    ),
                )));
            }
        }
        let session = functor_lang::Session::load_only(
            &project.module,
            &|name| needed.contains(name),
            &mut FunctorHost,
        )
        .map_err(|f| {
            let error = project.sources.error(Code::RunError, f.error.span, f.error.message);
            CodedError::located(error)
        })?;
        let value = session.global(names.config).expect("config was evaluated");
        externals_of(&value).ok_or_else(|| {
            let message = format!(
                "`{}` must be a Config value (Config.create() |> …), got {}",
                names.config,
                value.kind_name()
            );
            CodedError::new(Code::EntryContract, message)
        })
    }

    /// Load the project (B8: the entry plus every sibling `.fun` file —
    /// file = module) and typecheck the whole program; `functor-lang check`
    /// diagnostics are build errors here (see the module doc).
    /// `verify_assets` gates the B.3 locator checks: true only for the BUILD
    /// command (the strict/ship gate). `run`/`develop` pass false — a missing
    /// gitignored model must not abort the dev loop (the runtime's fallback +
    /// logged error covers it), and cold-URL HEAD probes must not delay
    /// launch (the fast-inner-loop rule).
    pub fn build(
        &self,
        working_directory: &str,
        verify_assets: bool,
    ) -> Result<functor_lang::project::Project, Error> {
        refresh_manifest(working_directory);
        self.build_without_refresh(working_directory, verify_assets)
    }

    /// Stop at the static gate, before evaluating even `config`.
    pub fn check_only(&self, working_directory: &str) -> Result<(), Error> {
        let (_, project) = self.load_checked(working_directory)?;
        self.finish_build(project).map(|_| ())
    }

    fn load_checked(
        &self,
        working_directory: &str,
    ) -> Result<(PathBuf, functor_lang::project::Project), Error> {
        let path = self.entry_path(working_directory)?;
        let display = path.display().to_string();
        // A load failure (parse error, bad module name, cycle) is a positioned
        // diagnostic too — surface its file:line:col structurally, like a check
        // error, rather than flattening it into the final text-only error.
        // Inject the engine's bundled `.fun` modules and `.funi` interfaces
        // so reusable modules such as `Animator` execute and host externals
        // such as `Scene.*` typecheck against their real types.
        let project = match functor_lang::project::load_with_bundled_modules_in(
            &path,
            &std::collections::HashMap::new(),
            &functor_prelude::bundled_modules(),
            Some(Path::new(working_directory)),
        ) {
            Ok(project) => project,
            Err(e) => {
                // A load error (parse / bad module / cycle) carries only its
                // position; re-read the file to recover the offending line for
                // the caret. Missing/short file → no source line (fail soft).
                let source_line = std::fs::read_to_string(&e.path)
                    .ok()
                    .and_then(|src| nth_line(&src, e.line));
                emit(Event::located(Severity::Error, e, source_line));
                return Err(Error::other(format!("cannot load the {display} project")));
            }
        };
        let diags = self.check(&project)?;
        for diag in &diags {
            emit_at(&project, diag.span, Severity::Error, diag.code, diag.message.clone());
        }
        if !diags.is_empty() {
            return Err(Error::other(format!(
                "{} check error(s) in the {display} project",
                diags.len()
            )));
        }
        Ok((path, project))
    }

    /// [`Self::build`] without regenerating `assets.fun`: writes nothing.
    pub fn build_without_refresh(
        &self,
        working_directory: &str,
        verify_assets: bool,
    ) -> Result<functor_lang::project::Project, Error> {
        let (path, project) = self.load_checked(working_directory)?;
        // Project files (`Typeface.file`) and saves resolve from the entry's
        // folder, as in the native runner.
        functor_runtime_common::storage::set_project_root(path.clone());
        // `external` prefixes resolve through this machine's mounts.
        let externals = self.config_externals(&project)?;
        let mounts = match externals.is_empty() {
            true => project_files::Mounts::default(),
            false => project_files::Mounts::load(&self.mounts)?,
        };
        let files = project_files::Resolver::load(
            path.parent().unwrap_or(Path::new(".")),
            &externals,
            &mounts,
        )?;
        functor_runtime_common::storage::set_project_reader(Some(std::sync::Arc::new(files)));

        // B.3: the strict gate also PROVES the typed asset surface — every
        // literal Asset.* locator exists (file on disk, or a verifiable
        // URL). Findings carry spans, so they render exactly like type
        // diagnostics. (Bare-string consumer args are check-time type
        // errors since the flag day — no lint needed.)
        if !verify_assets {
            return self.finish_build(project);
        }
        let findings = crate::util::asset_verify::verify_assets(
            &project.module,
            Path::new(working_directory),
            &self.external_dirs(&externals),
            &mut crate::util::asset_verify::probe_url_live,
        );
        for (finding, severity, code) in findings
            .errors
            .iter()
            .map(|f| (f, Severity::Error, Code::AssetMissing))
            .chain(findings.warnings.iter().map(|f| (f, Severity::Warning, Code::AssetUnverified)))
        {
            emit_at(&project, finding.span, severity, code, finding.message.clone());
        }
        if !findings.errors.is_empty() {
            return Err(Error::other(format!(
                "{} missing asset(s) in the {} project",
                findings.errors.len(), path.display()
            )));
        }
        self.finish_build(project)
    }

    /// The project's check errors: types, then (once they check) where this
    /// role's reads may run ([`functor_lang::reads::phase_errors`]).
    fn check(
        &self,
        project: &functor_lang::project::Project,
    ) -> Result<Vec<functor_lang::CheckError>, Error> {
        let (errors, types) = project.check_with_types();
        if !errors.is_empty() {
            return Ok(errors);
        }
        let names = self
            .entry_role()
            .resolve(&self.entry, project)
            .map_err(|e| CodedError::new(Code::EntryContract, e))?;
        let hooks = names.hooks();
        let entry = functor_lang::reads::Entry {
            hooks: &hooks,
            init: names.init,
            config: names.config,
            loading: names.loading,
        };
        let mut errors = functor_lang::reads::phase_errors(&project.module, &types, &entry);
        errors.extend(pointing_at_error(project, &types, names.pointing_at));
        Ok(errors)
    }

    /// The successful-build tail: report what loaded.
    fn finish_build(
        &self,
        project: functor_lang::project::Project,
    ) -> Result<functor_lang::project::Project, Error> {
        // The user's own sibling `.fun` files: exclude the entry and the
        // prelude-injected builtin (`<builtin>/Net.fun`).
        let sibling_count = project
            .sources
            .files()
            .iter()
            .filter(|f| !f.path.starts_with("<builtin>"))
            .count()
            .saturating_sub(1);
        emit(Event::FunctorLangLoaded {
            entry: self.entry.clone(),
            role: self.role.clone(),
            sibling_count,
        });
        Ok(project)
    }

    /// This role's binding-name scheme, as the runtimes' shared resolver
    /// takes it: an inline `module` block (the preferred same-file form) or a
    /// binding prefix. The config refuses both at once, so the choice is
    /// unambiguous here.
    pub(crate) fn entry_role(&self) -> functor_runtime_common::functor_lang_producer::EntryRole {
        functor_runtime_common::functor_lang_producer::EntryRole::from_parts(
            &self.module,
            &self.prefix,
        )
    }

    /// `build`'s per-role contract gate (same-file entries): load a Session
    /// under the ENGINE prelude from the project [`Self::build`] already
    /// typechecked, and validate THIS role's entry-point contract — its
    /// resolved names (prefixed, or the inline module's members) at their
    /// required arities. A project declaring a server role whose `serverTick`
    /// / `Server.tick` is missing or misarityed fails here with an error
    /// naming that binding, instead of at launch.
    /// The validation body is the exact one the runtimes use at load
    /// (`functor_runtime_common::functor_lang_producer::validate_contract`).
    pub fn check_contract(
        &self,
        project: &functor_lang::project::Project,
    ) -> Result<(), Error> {
        use functor_runtime_common::functor_lang_prelude::FunctorHost;
        use functor_runtime_common::functor_lang_producer::validate_contract;
        // A module role resolves against the linked project (the block's
        // CANONICAL path); an unknown block is a build error naming the role.
        let names = self.entry_role().resolve(&self.entry, project).map_err(|e| {
            let message = match self.role.as_str() {
                "" => e,
                role => format!("functor.json entry `{role}`: {e}"),
            };
            CodedError::new(Code::EntryContract, message)
        })?;
        let session = functor_lang::Session::load(&project.module, &mut FunctorHost)
            .map_err(|f| {
                let error = project.sources.error(Code::RunError, f.error.span, f.error.message);
                CodedError::located_in(error, &format!("cannot load the {} project: ", self.entry))
            })?;
        validate_contract(&self.entry, &session, &names)
            .map(|_| ())
            .map_err(|e| CodedError::new(Code::EntryContract, e))
    }

    /// Run the project's inline `expect` tests headlessly under the ENGINE
    /// prelude (no GL context, no window, no game loop) — the thin CLI shell
    /// over [`functor_runtime_common::functor_lang_test::run_expects_in`].
    ///
    /// Takes the project [`Self::build`] already loaded and typechecked, so
    /// the bytes evaluated are exactly the bytes verified (re-loading would
    /// let an editor save land in between). A failure here is therefore a
    /// *runtime* one, rendered as a positioned diagnostic at the `expect`
    /// that produced it.
    pub fn test(&self, project: &functor_lang::project::Project, directory: &str, media: Option<&Path>) -> Result<(), Error> {
        let run = match functor_runtime_common::functor_lang_test::run_with_media(project, media.is_some()) {
            Ok(run) => run,
            Err(e) => {
                let source_line = std::fs::read_to_string(&e.path)
                    .ok()
                    .and_then(|src| nth_line(&src, e.line));
                emit(Event::located(Severity::Error, e, source_line));
                return Err(Error::other(format!("cannot run the {} tests", self.entry)));
            }
        };

        for case in &run.cases {
            if let Some(steps) = case.max_case_steps {
                emit(Event::Info {
                    message: format!("{}:{}: max observed steps per case: {steps}", case.file.display(), case.line),
                });
            }
            if let Some(failure) = &case.failure {
                let event = Event::located(Severity::Error, failure.clone(), case.source_line.clone());
                emit(match &case.cause {
                    Some(cause) => event.caused_by(cause),
                    None => event,
                });
            }
        }

        let (total, passed, failed) = (run.total(), run.passed(), run.failed());
        if let Some(dir) = media {
            self.write_views(directory, dir, run.cases)?;
        }
        if total == 0 {
            emit(Event::Info {
                message: "no `expect` tests found".to_string(),
            });
            return Ok(());
        }
        if failed > 0 {
            return Err(Error::other(format!(
                "{total} expect(s): {passed} passed, {failed} failed"
            )));
        }
        emit(Event::Info {
            message: format!("{total} expect(s): {passed} passed"),
        });
        Ok(())
    }

    fn write_views(
        &self,
        directory: &str,
        output: &Path,
        cases: Vec<functor_runtime_common::functor_lang_test::ExpectCase>,
    ) -> Result<(), Error> {
        use functor_runtime_common::{play_test::Picture, FrameTime};
        let cwd = std::env::current_dir()?;
        // Keep prior evidence separate, even when every test now passes.
        let output = cwd.join(output);
        std::fs::create_dir_all(&output)?;
        let run = tempfile::Builder::new().prefix("run-").tempdir_in(output)?;
        for (index, case) in cases.into_iter().enumerate() {
            let Some(failure) = case.failure else { continue };
            if case.frames.is_empty() {
                continue;
            }
            let path = run.path().join(format!("expect-{}", index + 1));
            let picture = Picture {
                step: case.frames.len() as u32 - 1,
                heading: format!("EXPECT FAILED AT LINE {}", case.line),
                message: failure.message,
                details: Default::default(),
                frames: case.frames.into_iter().enumerate().map(|(i, frame)| {
                    (frame, FrameTime { tts: i as f32 / 20.0, dts: 0.05 })
                }).collect(),
            };
            std::env::set_current_dir(directory)?;
            functor_runtime_desktop::write_failure(&self.entry, picture, path.clone());
            std::env::set_current_dir(&cwd)?;
            if !path.with_extension("png").is_file() || !path.with_extension("gif").is_file() {
                return Err(Error::other(format!("could not draw {}", path.display())));
            }
        }
        emit(Event::Info { message: format!("Test media in {}", run.keep().display()) });
        Ok(())
    }

    /// Evaluate the project headlessly and write its Solid bindings as STL (one
    /// mesh) or 3MF (one named part per binding, each on its own filament).
    /// Refuses a mesh slicers would not read as a closed solid.
    pub fn export(
        &self,
        project: &functor_lang::project::Project,
        bindings: &[String],
        output: &Path,
    ) -> Result<(), Error> {
        let three_mf = export_format(output)?;
        let session = load_session(project)?;
        reject_repeated_parts(bindings)?;
        let mut parts = Vec::new();
        for binding in bindings {
            let mesh = part_mesh(&session, binding)?;
            check_printable(binding, &mesh)?;
            parts.push((binding.as_str(), mesh));
        }
        // STL stores positions, not parts: merged parts must be one valid
        // solid too (touching parts would be welded by the slicer).
        if !three_mf && parts.len() > 1 {
            let mut merged = functor_solid::Mesh::default();
            for (_, mesh) in &parts {
                merged.extend(mesh);
            }
            check_printable(&bindings.join(" + "), &merged).map_err(|e| {
                Error::other(format!("{e} — export separate parts as .3mf instead"))
            })?;
        }
        let name = Path::new(&self.entry)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("part");
        let refs: Vec<_> = parts.iter().map(|(name, mesh)| (*name, mesh)).collect();
        write_parts(output, three_mf, name, &refs)?;
        for (binding, mesh) in &parts {
            emit(Event::Info {
                message: format!(
                    "exported `{binding}` to {}: {} triangles, {}",
                    output.display(),
                    mesh.triangles.len(),
                    size_label(mesh)
                ),
            });
        }
        Ok(())
    }

    /// Call the part function `function` with the params record in the JSON
    /// file `params`, and write its Solid as [`Self::export`] does.
    pub fn export_function(
        &self,
        project: functor_lang::project::Project,
        function: &str,
        params: &Path,
        output: &Path,
    ) -> Result<(), Error> {
        use functor_runtime_common::part_eval::{parse_params, Evaluator};
        let three_mf = export_format(output)?;
        let text = std::fs::read_to_string(params)
            .map_err(|e| Error::other(format!("cannot read {}: {e}", params.display())))?;
        let params = parse_params(&text)
            .map_err(|e| Error::other(format!("{}: {e}", params.display())))?;
        let mesh = Evaluator::from_project(project)
            .and_then(|evaluator| evaluator.evaluate(function, &params))
            .map_err(Error::other)?;
        check_printable(function, &mesh)?;
        let name = Path::new(&self.entry)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("part");
        write_parts(output, three_mf, name, &[(function, &mesh)])?;
        emit(Event::Info {
            message: format!(
                "exported `{function}` to {}: {} triangles, {}",
                output.display(),
                mesh.triangles.len(),
                size_label(&mesh)
            ),
        });
        Ok(())
    }

    /// The parts to show: `bindings`, or (when empty) the entry file's own
    /// top-level Solids in source order. Errors list the available parts.
    fn entry_parts(
        &self,
        project: &functor_lang::project::Project,
        session: &functor_lang::Session,
        bindings: &[String],
    ) -> Result<Vec<String>, Error> {
        use functor_runtime_common::functor_lang_prelude::solid::solid_global;

        reject_repeated_parts(bindings)?;
        let entry_len = project.sources.files()[0].src.len();
        let mut defs: Vec<_> = project
            .module
            .defs
            .iter()
            .filter(|d| d.span.start < entry_len && !d.name.contains('.'))
            .collect();
        defs.sort_by_key(|d| d.span.start);
        let solids: Vec<&str> = defs
            .iter()
            .map(|d| d.name.as_str())
            .filter(|name| solid_global(session, name).is_ok())
            .collect();
        if solids.is_empty() {
            return Err(Error::other(format!(
                "{} has no parts to view: define a top-level Solid, e.g. `let part = Solid.box(…)`",
                self.entry
            )));
        }
        if let Some(missing) = bindings.iter().find(|b| !solids.contains(&b.as_str())) {
            let names: Vec<_> = solids.iter().map(|s| format!("`{s}`")).collect();
            return Err(Error::other(format!(
                "no part `{missing}`: the parts are {}",
                names.join(", ")
            )));
        }
        Ok(if bindings.is_empty() {
            solids.into_iter().map(String::from).collect()
        } else {
            bindings.to_vec()
        })
    }

    /// Write the entry's Solid parts (all, or `bindings`) as one
    /// self-contained HTML viewer (see `part_page`), titled after the
    /// project directory.
    pub fn export_html(
        &self,
        working_directory: &str,
        project: &functor_lang::project::Project,
        bindings: &[String],
        output: &Path,
    ) -> Result<(), Error> {
        if !output
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("html"))
        {
            return Err(Error::other(format!(
                "cannot write a viewer to {}: use a .html file",
                output.display()
            )));
        }
        let session = load_session(project)?;
        let names = self.entry_parts(project, &session, bindings)?;
        let meshes = names
            .iter()
            .map(|name| part_mesh(&session, name))
            .collect::<Result<Vec<_>, _>>()?;
        let parts: Vec<_> = names.iter().map(String::as_str).zip(&meshes).collect();
        let title = std::fs::canonicalize(working_directory)
            .ok()
            .and_then(|d| d.file_name()?.to_str().map(String::from))
            .unwrap_or_else(|| self.entry.clone());
        let page = super::part_page::render(&title, &parts).map_err(Error::other)?;
        std::fs::write(output, &page)?;
        let triangles: usize = meshes.iter().map(|m| m.triangles.len()).sum();
        emit(Event::Info {
            message: format!(
                "wrote {}: {} part(s), {triangles} triangles, {} kB",
                output.display(),
                names.len(),
                page.len().div_ceil(1000)
            ),
        });
        Ok(())
    }

    /// Render the entry's Solid parts (all, or `bindings`) as a
    /// `PartViews.sheet` PNG: a generated entry, beside the real one and
    /// naming its parts, runs through the runtime's `--capture-frame`.
    pub fn export_views(
        &self,
        working_directory: &str,
        project: &functor_lang::project::Project,
        bindings: &[String],
        output: &Path,
    ) -> Result<(), Error> {
        if !output
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            return Err(Error::other(format!(
                "cannot write views to {}: use a .png file",
                output.display()
            )));
        }
        let parts = self.entry_parts(project, &load_session(project)?, bindings)?;

        // The generated entry sees the real one as a sibling module.
        let colored: Vec<_> = parts.iter().zip(PART_COLORS.iter().cycle()).collect();
        let pieces = colored
            .iter()
            .map(|(part, (_, [r, g, b]))| {
                format!(
                    "{{ solid: {}.{part}, color: Color.rgb({r:?}, {g:?}, {b:?}) }}",
                    project.entry
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        // The sheet is the model, so a part that fails to mesh fails the
        // load (exit 1) instead of drawing a blank frame.
        let source = format!(
            "let init = PartViews.sheet([{pieces}])\nlet tick = (m, dt, tts) => m\nlet draw = (m, tts) => m\n"
        );
        let entry = Path::new(&self.entry).with_file_name("functorExportViews.fun");
        if Path::new(working_directory).join(&entry).exists() {
            return Err(Error::other(format!(
                "{} is reserved for `export --views`; rename it",
                entry.display()
            )));
        }
        // The runtime runs from the project directory (see `run`), so resolve
        // the output against the caller's directory first.
        let output = std::env::current_dir()?.join(output);
        let size = PART_VIEWS_SIZE;
        let argv = [
            "functor",
            "--functor-lang",
            "--game-path",
            &entry.to_string_lossy(),
            "--capture-frame",
            output
                .to_str()
                .ok_or_else(|| Error::other("non-UTF-8 output path"))?,
            "--capture-size",
            &format!("{size}x{size}"),
        ];
        let mut runtime_args = functor_runtime_desktop::Args::parse_from(argv);
        runtime_args.entry_source = Some(source);
        std::env::set_current_dir(working_directory)?;
        functor_runtime_common::events::set_sink(Box::new(|ev| {
            crate::output::emit(ev.into());
        }));
        functor_runtime_desktop::run(runtime_args);
        // A window the OS shrank (larger than the screen) captures smaller.
        let png = png::Decoder::new(std::fs::File::open(&output)?)
            .read_info()
            .map_err(Error::other)?;
        let (width, height) = (png.info().width, png.info().height);
        if (width, height) != (size, size) {
            return Err(Error::other(format!(
                "the views rendered at {width}x{height}, not {size}x{size}: the window was resized"
            )));
        }
        let key: Vec<_> = colored
            .iter()
            .map(|(part, (name, _))| format!("`{part}` {name}"))
            .collect();
        emit(Event::Info {
            message: format!("views: {}", key.join(", ")),
        });
        Ok(())
    }

    /// Spawn the runner on the entry (`run` and `develop` — hot reload is
    /// built into the producer, so there is no separate watch loop).
    pub async fn run(
        &self,
        working_directory: &str,
        environment: &Environment,
        runner_args: &[String],
        develop: bool,
    ) -> Result<(), Error> {
        refresh_manifest(working_directory);
        // Where `external` sources resolve: `dev` (this machine's mounts,
        // sent to a headset by `run vr`) or `device` (`Source.device`).
        let (target, runner_args) = crate::take_flag_arg(runner_args, "--target")?;
        let runner_args = &runner_args[..];
        match target.as_deref() {
            None | Some("dev") => {}
            Some("device") => {
                return Err(Error::other(
                    "--target device (reading `Source.device` paths on the headset) isn't \
implemented yet: the runner can't read headset storage. Use the default, `--target dev`: this \
machine's mounts, which `run vr` sends to the headset",
                ))
            }
            Some(other) => {
                return Err(Error::other(format!(
                    "--target is `dev` (default) or `device`, got `{other}`"
                )))
            }
        }
        if matches!(environment, Environment::Vr) {
            let (refresh_rate, runner_args) = take_refresh_rate_arg(runner_args)?;
            let (limits, runner_args) = take_push_limit_args(&runner_args)?;
            let (device, runner_args) = take_device_url_arg(&runner_args)?;
            if !runner_args.is_empty() {
                emit(Event::Warning {
                    message: "runner args are ignored on vr except --refresh-rate, --max-file-mb, \
--max-push-mb and --device-url (they configure the desktop runtime)"
                        .to_string(),
                });
            }
            return self
                .run_vr(working_directory, refresh_rate, limits, device)
                .await;
        }
        if matches!(environment, Environment::Wasm) {
            return self.run_wasm(working_directory, runner_args, develop).await;
        }
        self.entry_path(working_directory)?; // existence validated up front
        if develop {
            emit(Event::Info {
                message: format!(
                    "develop: hot reload is built in — edit {} and save",
                    self.entry
                ),
            });
        }

        // Post-E3 there is one binary: drive the desktop runtime's run loop
        // IN-PROCESS instead of spawning a separate runner child. GLFW/Cocoa
        // needs the main thread, and `run` blocks on the game loop; the CLI's
        // `#[tokio::main]` drives this future on the main thread (block_on), so
        // the call lands on the main thread and inside a tokio runtime context
        // (net dispatch uses `tokio::spawn`).
        //
        // The former child ran with cwd = the project dir so the relative
        // `--game-path` and asset paths resolve; replicate that by chdir-ing
        // here (this is the terminal action, and `run` never returns for a
        // long-lived game, so the process cwd change is safe).
        std::env::set_current_dir(working_directory)?;

        // Build the runner argv (identical to what was passed to the child) and
        // parse it with the runtime's own clap `Args`, preserving the exact
        // arg-forwarding contract (`--capture-frame`, `--fixed-time`,
        // `--debug-port`, `--headless`, `--hidden`, …). argv[0] is a
        // placeholder program name for clap.
        let mut argv: Vec<String> = vec![
            "functor".to_string(),
            "--functor-lang".to_string(),
            "--game-path".to_string(),
            self.entry.clone(),
            "--cursor".to_string(),
            self.cursor.as_str().to_string(),
        ];
        if !self.prefix.is_empty() {
            // The role's entry-point prefix (same-file entries): the runtime
            // resolves `serverInit`/`serverTick`/… through it.
            argv.push("--entry-prefix".to_string());
            argv.push(self.prefix.clone());
        }
        if !self.module.is_empty() {
            // The role's inline entry module (same-file entries): the runtime
            // resolves `Server.init`/`Server.tick`/… as its members.
            argv.push("--entry-module".to_string());
            argv.push(self.module.clone());
        }
        if self.mouse_capture {
            argv.push("--mouse-capture".to_string());
        }
        let (runner_args, debug_warning) = resolve_debug_args(develop, runner_args);
        if let Some(message) = debug_warning {
            emit(Event::Warning { message });
        }
        argv.extend(runner_args.iter().cloned());
        let runtime_args = functor_runtime_desktop::Args::parse_from(argv);

        // Route the in-process runtime's output through the CLI's event stream
        // instead of letting it `println!` raw lines (which would corrupt
        // `--json` ndjson and bypass the renderer). The runtime emits typed
        // `RuntimeEvent`s; we map each onto an `output::Event` and render it.
        // Dependency direction stays clean: the CLI knows the runtime, never
        // the reverse (see docs/cli-output.md).
        functor_runtime_common::events::set_sink(Box::new(|ev| {
            crate::output::emit(ev.into());
        }));
        functor_runtime_desktop::run(runtime_args);
        Ok(())
    }

    /// Push the entry source to a running runner's `POST /reload-source`
    /// (its debug server) — once, or on every save with `watch`. The runner
    /// validates the pushed source and keeps its old program on a broken
    /// push, so errors come back as the 400 body and the watch loop just
    /// keeps watching. A transport failure (runner not up yet, cable out)
    /// retries on the next poll rather than losing the edit.
    pub async fn push(
        &self,
        working_directory: &str,
        addr: &str,
        watch: bool,
    ) -> Result<(), Error> {
        let path = self.entry_path(working_directory)?;
        if !watch {
            let src = std::fs::read_to_string(&path)?;
            return match post_reload_source(addr, &src).map_err(|e| {
                Error::other(format!(
                    "cannot reach http://{addr}/reload-source: {e} — is the runner up \
with --debug-port (and --debug-bind 0.0.0.0 if remote)?"
                ))
            })? {
                (200, body) => {
                    emit(Event::Info { message: body });
                    Ok(())
                }
                (status, body) => Err(Error::other(format!("push rejected ({status}): {body}"))),
            };
        }

        emit(Event::Info {
            message: format!(
                "watching {} — pushing to http://{addr}/reload-source on save (Ctrl-C to stop)",
                self.entry
            ),
        });
        // Track the last content ATTEMPTED, not the file mtime: coarse-mtime
        // filesystems can miss rapid saves, and atomic-save editors briefly
        // unlink the file mid-save (a failed read here just waits for the
        // next poll). A rejected push records its content too — that
        // revision's verdict is in; wait for the next edit.
        let mut attempted: Option<String> = None;
        loop {
            if let Ok(src) = std::fs::read_to_string(&path) {
                if attempted.as_deref() != Some(src.as_str()) {
                    match post_reload_source(addr, &src) {
                        Ok((200, body)) => {
                            emit(Event::Info { message: body });
                            attempted = Some(src);
                        }
                        Ok((status, body)) => {
                            emit(Event::Warning {
                                message: format!("push rejected ({status}): {body}"),
                            });
                            attempted = Some(src);
                        }
                        // Transport failure: leave `attempted` unset so the
                        // same content retries on the next poll.
                        Err(e) => emit(Event::Warning {
                            message: format!("push failed ({e}); retrying…"),
                        }),
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    }

    /// `run vr` over the cable: launch the app, forward its debug port and
    /// declared `reverse` ports, stream its log. The forwarded address.
    async fn adb_vr(&self) -> Result<(String, Option<LogReader>), Error> {
        let serial = adb_device().await?;
        adb_require_runtime(&serial).await?;
        // `am start` on the running singleTask activity is a no-op resume —
        // idempotent, so no need to check whether the app is already up.
        adb_run(&serial, &["shell", "am", "start", "-n", VR_COMPONENT]).await?;
        let forward = format!("tcp:{VR_PORT}");
        adb_run(&serial, &["forward", &forward, &forward]).await?;
        // Declared host ports: the game's loopback URLs reach this machine.
        // Like the forward, adb drops these when the device disconnects.
        for port in &self.reverse {
            let tcp = format!("tcp:{port}");
            adb_run(&serial, &["reverse", &tcp, &tcp])
                .await
                .map_err(|e| {
                    Error::other(format!(
                        "{e} — functor.json `reverse` lists {port}: is the headset still \
connected (`adb devices`) and the port free on it? (`adb reverse --list` shows existing rules)"
                    ))
                })?;
            emit(Event::Info {
                message: format!(
                    "adb reverse {tcp}: headset 127.0.0.1:{port} → this machine's port {port}"
                ),
            });
        }
        Ok((format!("127.0.0.1:{VR_PORT}"), spawn_logcat(&serial)))
    }

    /// `run vr` / `develop vr`: run the game on an adb-attached headset
    /// running the functor VR runtime (a tool APK built once — see
    /// runtime/functor-runtime-oculus/README.md). One command: launch the
    /// app, forward the push port, push the whole project, then keep
    /// watching and re-pushing on save (hot reload is built in, like
    /// native — `run` and `develop` are the same here too), streaming the
    /// headset's runtime log into this terminal. `refresh_rate` (Hz) is
    /// requested once, after the initial load.
    ///
    /// With `device` (`--device-url`: a paired headset's tunnel in the
    /// desktop app, `http://127.0.0.1:<port>`), everything goes through the
    /// device link instead and adb is never run: no launch, forward,
    /// `reverse` or log.
    async fn run_vr(
        &self,
        working_directory: &str,
        refresh_rate: Option<f32>,
        limits: PushLimits,
        device: Option<String>,
    ) -> Result<(), Error> {
        let entry_path = self.entry_path(working_directory)?;
        let project_root = Path::new(working_directory);
        // The device has no command line: every push DECLARES this entry's
        // same-file role, so the APK's producer resolves the same contract
        // `run native` and `run wasm` do (and re-resolves it on each re-push).
        let role = self.entry_role();
        let externals = self.externals(working_directory)?;
        let external = self.external_dirs(&externals);
        // Refuse an over-cap project before touching the device (the
        // readiness probe below clears its uploads).
        let scan = project_asset_files(project_root, &external)?;
        let mut escaped = Vec::new();
        warn_escaped_links(&scan.escaped, &mut escaped);
        check_push_limits(&scan.files, limits)?;
        let linked = device.is_some();
        // `_log` streams the headset's log until this run ends.
        let (addr, via, _log) = match device {
            Some(addr) => (addr, "through the device link", None),
            None => {
                let (addr, log) = self.adb_vr().await?;
                (addr, "via adb forward", log)
            }
        };
        if linked && !self.reverse.is_empty() {
            emit(Event::Warning {
                message: "functor.json `reverse` needs the cable (`adb reverse`): over the device \
link the headset's loopback ports stay its own"
                    .to_string(),
            });
        }

        // Probe without clearing the running game's assets. An initial sync
        // can still fail or be superseded before the new game loads.
        // Through the link, a headset that is away (502/503/504) is waited
        // for as long as it takes.
        let mut ready = false;
        let mut version = None;
        let mut tries = 0;
        let mut told = false;
        while tries < 60 {
            match http_request(&addr, "GET", "/", "text/plain", &[], std::time::Duration::from_secs(5)) {
                Ok((200, body)) => {
                    version = serde_json::from_str::<serde_json::Value>(&body).ok()
                        .and_then(|v| v["protocol_version"].as_u64());
                    if version.is_none() {
                        return Err(Error::other("missing debug protocol version"));
                    }
                    ready = true;
                    break;
                }
                Ok((502..=504, _)) if linked => {
                    if !told {
                        emit(Event::Info {
                            message: "waiting for the headset to link (Ctrl-C to stop)".into(),
                        });
                        told = true;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Ok((status, body)) => {
                    return Err(Error::other(format!(
                        "asset sync rejected ({status}): {body}"
                    )))
                }
                Err(_) => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await
                }
            }
        }
        let hint = match linked {
            true => "is the desktop app still running, and the tunnel its Devices card lists?",
            false => {
                "is the functor VR runtime running? (`adb logcat -s functor` for its startup log)"
            }
        };
        if !ready {
            return Err(Error::other(format!(
                "cannot reach the headset's debug endpoint (http://{addr} {via}) — {hint}"
            )));
        }
        // Through the link, an asset must fit a frame: parts need v40. A
        // v40 headset also learns the project's name.
        let parts = version.is_some_and(|v| v >= ASSET_PARTS_PROTOCOL_VERSION);
        let manifests = version.is_some_and(|v| v >= PUSH_MANIFEST_PROTOCOL_VERSION);
        if linked && !parts {
            return Err(Error::other(format!(
                "the headset's functor runtime speaks debug protocol v{}; running over the device \
link needs v{ASSET_PARTS_PROTOCOL_VERSION} — update the Functor app on the headset (over the \
cable: npm run build:oculus:apk && adb install -r \
target-android/debug/apk/functor_runtime_oculus.apk)",
                version.unwrap_or(0)
            )));
        }

        // The tool APK installs separately from this CLI, so a headset can be
        // running an older build — and a pre-v9 runtime IGNORES the role query
        // and boots the unprefixed contract, i.e. silently the wrong game. A
        // declared role therefore requires a runtime that speaks the form; the
        // plain contract runs on any of them.
        use functor_runtime_common::functor_lang_producer::EntryRole;
        if !matches!(&role, EntryRole::Prefix(prefix) if prefix.is_empty()) {
            if version.is_some_and(|version| version < ENTRY_ROLE_PROTOCOL_VERSION) {
                return Err(Error::other(format!(
                    "the headset's functor runtime is too old for an entry role (it speaks debug \
protocol v{}, and roles need v{ENTRY_ROLE_PROTOCOL_VERSION}) — it would ignore the role and boot \
the unprefixed contract. Reinstall the tool APK (npm run build:oculus:apk && adb install -r \
target-android/debug/apk/functor_runtime_oculus.apk), or run this role with `run native` / \
`run wasm`.",
                    version.unwrap_or(0)
                )));
            }
        }

        // A v24 runtime asks this machine for files it lacks (`external`
        // prefixes, anything not pushed), resolved as on desktop.
        let mounts = match externals.is_empty() {
            true => project_files::Mounts::default(),
            false => project_files::Mounts::load(&self.mounts)?,
        };
        let mut proxy = match version {
            Some(version) if version >= FILE_PROXY_PROTOCOL_VERSION => Some(FileProxy::new(
                project_files::Resolver::load(
                    entry_path.parent().unwrap_or(project_root),
                    &externals,
                    &mounts,
                )?,
                &self.entry,
                version >= DATA_UPDATE_PROTOCOL_VERSION,
            )),
            _ if externals.is_empty() => None,
            version => {
                emit(Event::Warning {
                    message: format!(
                        "the headset's functor runtime speaks debug protocol v{}; getting files \
it lacks from this machine (`external` prefixes) needs v{FILE_PROXY_PROTOCOL_VERSION} — reinstall \
the tool APK",
                        version.unwrap_or(0)
                    ),
                });
                None
            }
        };
        // Desktop resolves `File.bytes` from the entry's folder; without the
        // folder, the headset resolves from the project root.
        if let Some(dir) = Path::new(&self.entry)
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty() && *dir != Path::new("."))
            .filter(|_| proxy.is_none())
        {
            emit(Event::Warning {
                message: format!(
                    "the entry is in {}/: on the headset, File.bytes paths resolve from the \
project root, not from {}/",
                    dir.display(),
                    dir.display()
                ),
            });
        }
        let mut load_query = proxy.as_ref().map_or(String::new(), FileProxy::load_query);
        // The headset reports it over its device link.
        if parts {
            load_query.push_str(&project_name_query(project_root));
        }

        let stage = proxy.as_ref().filter(|_| version.is_some_and(|v| v >= 79)).map(|p| p.session);
        if stage.is_some() {
            load_query.push_str("&staged=1");
        } else {
            // Older runtimes install uploads immediately.
            let (status, body) = post_asset_manifest(&addr, &[], "")?;
            if status != 200 {
                return Err(Error::other(format!("asset sync rejected ({status}): {body}")));
            }
        }
        let mut attempted_assets = scan.files;
        let report = sync_project_assets(&addr, &attempted_assets, None, parts, manifests, stage)?;
        let mut observed_assets = attempted_assets.clone();
        emit(Event::Info {
            message: report.synced("project"),
        });

        // Load only after every initial file is resident, so top-level
        // `File.bytes` sees the data. Keep retries for a cable reconnect
        // between the readiness probe and this request.
        let files = read_project_json(&entry_path, project_root)?;
        let mut attempted = None;
        let mut fetch_rounds = 0;
        for _ in 0..20 {
            match post_project(&addr, "/load-project", &files, &role, &load_query) {
                Ok((200, body)) => {
                    emit(Event::Info { message: body });
                    attempted = Some(files.clone());
                    break;
                }
                // A load that failed on a file the headset lacks (top-level
                // `File.bytes`) loads again once this machine has sent it.
                Ok((status, body)) => {
                    let fetched = match &mut proxy {
                        Some(proxy) if fetch_rounds < 16 => proxy.serve(&addr)?,
                        _ => false,
                    };
                    if !fetched {
                        return Err(Error::other(format!("push rejected ({status}): {body}")));
                    }
                    fetch_rounds += 1;
                }
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(500)).await,
            }
        }
        let mut attempted = attempted.ok_or_else(|| {
            Error::other(format!(
                "cannot reach the headset's reload endpoint (http://{addr} {via}) — {hint}"
            ))
        })?;
        // What a headset that restarted loads again: never a rejected edit.
        let mut loaded = attempted.clone();
        if let Some(hz) = refresh_rate {
            // An unoffered rate (120 Hz disabled in headset settings) or a
            // pre-v15 APK (404) fails the run: the user asked for a rate.
            match post_display_refresh_rate(&addr, hz)? {
                (200, body) => emit(Event::Info { message: body }),
                (status, body) => {
                    return Err(Error::other(format!(
                        "refresh rate {hz} Hz rejected ({status}): {body}"
                    )))
                }
            }
        }
        // The same line a native runtime's debug server prints, so a desktop
        // app that launched this run polls and drives the headset there.
        eprintln!("[debug-server] listening on http://{addr}");
        emit(Event::Info {
            message: format!(
                "watching {} + siblings + project assets — edit and save to hot-reload on the headset \
(Ctrl-C to stop)",
                self.entry
            ),
        });

        // Later misses (a `File.exists` fallback, a texture) are served off
        // the watch loop; it reloads once they've arrived.
        let fetched = Arc::new(AtomicBool::new(false));
        if let Some(proxy) = proxy {
            proxy.spawn(addr.clone(), fetched.clone());
        }

        // The watch loop, shaped like `push --watch`: poll contents (not
        // mtimes), track the last ATTEMPTED file set, and re-push the WHOLE
        // set on any change (file = module — a sibling edit must ship too).
        // `reload_pending`: a synced or fetched file still owes a reload.
        let mut reload_pending = false;
        // Through the link, the headset's frame count: one that starts again
        // means its app restarted while away, so the game loads again.
        let mut frames = linked.then(|| rendered_frames(&addr)).flatten();
        let mut probed = std::time::Instant::now();
        let mut restarted = false;
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            if fetched.swap(false, Ordering::SeqCst) {
                reload_pending = true;
            }
            if linked && probed.elapsed() >= RESTART_PROBE {
                probed = std::time::Instant::now();
                if let Some(now) = rendered_frames(&addr) {
                    restarted |= frames.is_some_and(|before| now < before);
                    frames = Some(now);
                }
            }
            // The files as they are now, and the source that last loaded.
            if restarted {
                let pushed = project_asset_files(project_root, &external).and_then(|scan| {
                    sync_project_assets(&addr, &scan.files, None, parts, manifests, stage)?;
                    attempted_assets = scan.files;
                    post_project(&addr, "/load-project", &loaded, &role, &load_query)
                });
                match pushed {
                    Ok((200, body)) => {
                        emit(Event::Info {
                            message: format!("the headset restarted; loaded the game again: {body}"),
                        });
                        // The rate asked for, which the restart dropped.
                        if let Some(hz) = refresh_rate {
                            let _ = post_display_refresh_rate(&addr, hz);
                        }
                    }
                    Ok((status, body)) => emit(Event::Warning {
                        message: format!("the headset restarted; load rejected ({status}): {body}"),
                    }),
                    Err(e) => {
                        emit(Event::Warning {
                            message: format!("the headset restarted; load failed ({e}); retrying…"),
                        });
                        tokio::time::sleep(RESTART_PROBE).await;
                        continue;
                    }
                }
                restarted = false;
                frames = rendered_frames(&addr);
                continue;
            }
            // Atomic-save editors briefly unlink files mid-save; wait for
            // the next poll rather than failing the loop.
            let Ok(current) = read_project_json(&entry_path, project_root) else {
                continue;
            };
            let Ok(ProjectFiles {
                files: current_assets,
                ..
            }) = project_asset_files(project_root, &external)
            else {
                continue;
            };
            let assets_changed = current_assets != observed_assets;
            if current == attempted && !assets_changed && !reload_pending {
                continue;
            }
            // The same check gate `run native` uses — structured file:line
            // diagnostics beat the device's rendered 400 body, and a broken
            // edit never mutates either source OR assets on the headset.
            match self.build(working_directory, false) {
                Ok(loaded) => warn_unsupported(self, &loaded, &Environment::Vr),
                Err(e) => {
                    emit(Event::Warning {
                        message: format!("check failed ({e}) — the headset keeps the previous program"),
                    });
                    attempted = current;
                    observed_assets = current_assets;
                    continue;
                }
            }
            // An asset add/rename can regenerate assets.fun during `build`.
            // Sync and push the exact post-build snapshots, in that order.
            let current = read_project_json(&entry_path, project_root)?;
            let scan = project_asset_files(project_root, &external)?;
            warn_escaped_links(&scan.escaped, &mut escaped);
            let current_assets = scan.files;
            if let Err(e) = check_push_limits(&current_assets, limits) {
                emit(Event::Warning {
                    message: format!("{e} — the headset keeps the previous program"),
                });
                attempted = current;
                observed_assets = current_assets;
                reload_pending = false;
                continue;
            }
            if current_assets != attempted_assets {
                match sync_project_assets(&addr, &current_assets, Some(&attempted_assets), parts, manifests, stage) {
                    Ok(report) => {
                        emit(Event::Info {
                            message: report.synced("changed"),
                        });
                        attempted_assets = current_assets.clone();
                        observed_assets = current_assets;
                        // Top-level `File.bytes` bindings re-read files
                        // only when the session reloads.
                        reload_pending = true;
                    }
                    // Leave the last synchronized inventory in place so the
                    // same bytes retry after a cable reconnect/runtime restart.
                    Err(e) => {
                        emit(Event::Warning {
                            message: format!("asset sync failed ({e}); retrying…"),
                        });
                        continue;
                    }
                }
            } else {
                observed_assets = current_assets;
            }
            if current == attempted && !reload_pending {
                continue;
            }
            match post_project(&addr, "/reload-project", &current, &role, "") {
                Ok((200, body)) => {
                    emit(Event::Info { message: body });
                    loaded = current.clone();
                    attempted = current;
                    reload_pending = false;
                }
                Ok((status, body)) => {
                    emit(Event::Warning {
                        message: format!("push rejected ({status}): {body}"),
                    });
                    attempted = current;
                    reload_pending = false;
                }
                // Transport failure (cable out, app restarting): leave
                // `attempted` alone so the same content retries next poll.
                Err(e) => emit(Event::Warning {
                    message: format!("push failed ({e}); retrying…"),
                }),
            }
        }
    }

    /// `build wasm`, after the typecheck gate: write the project as a
    /// self-contained static web bundle in `dist/web/` — the same file set
    /// the wasm dev server serves (see `util::wasm_export`). Zip the folder
    /// for itch.io (HTML5) or serve it from any static host.
    pub fn export_wasm(&self, working_directory: &str) -> Result<(), Error> {
        #[cfg(not(feature = "web"))]
        {
            let _ = working_directory;
            Err(Error::other(
                "the web runtime is not bundled in this build — rebuild with the `web` feature \
                 (`npm run build:cli`) to `build wasm`",
            ))
        }
        #[cfg(feature = "web")]
        {
            self.entry_path(working_directory)?;
            // Same constraint as `run wasm`: the bundle carries the project
            // directory, so the entry must live inside it.
            if entry_escapes_project(&self.entry) {
                return Err(CodedError::new(Code::EntryContract, format!(
                    "functor-lang on wasm ships the project directory, so `entry` must be a \
relative path inside it (got {})",
                    self.entry
                )));
            }
            let export = util::export_functor_lang_wasm(
                working_directory,
                &self.entry,
                self.mouse_capture,
                self.cursor.as_str(),
                &self.prefix,
                &self.module,
                &self.external_dirs(&self.externals(working_directory)?),
            )?;
            for name in &export.shadowed {
                emit(Event::Warning {
                    message: format!(
                        "project file `{name}` was not copied — that name is reserved for the \
bundle's runtime files"
                    ),
                });
            }
            for link in &export.skipped_symlinks {
                emit(Event::Warning {
                    message: format!(
                        "symlinked directory `{link}` was not copied into the bundle \
(following it could recurse or pull in files outside the project)"
                    ),
                });
            }
            for asset in &export.missing_assets {
                emit(Event::Warning {
                    message: format!(
                        "asset \"{asset}\" is referenced in the source but won't be in the bundle \
(missing from the project dir, or an absolute/`..` path) — it would load as the empty fallback"
                    ),
                });
            }
            emit(Event::Info {
                message: format!(
                    "exported static web bundle to {} ({} project files, {:.1} MB + {:.1} MB runtime) \
— zip the folder for itch.io (HTML5), or serve it from any static host",
                    export.out_dir.display(),
                    export.file_count,
                    export.project_bytes as f64 / 1e6,
                    export.runtime_bytes as f64 / 1e6,
                ),
            });
            Ok(())
        }
    }

    /// Serve the project at 127.0.0.1:8080 with the Functor Lang index page (docs/
    /// docs/functor-lang.md C5). The `.fun` entry ships as text — the dev server's
    /// filesystem route serves it from the project dir and the embedded web
    /// runtime fetches + interprets it. Mirrors the F# wasm arm of
    /// `commands::run` (`--no-open` handling included).
    async fn run_wasm(
        &self,
        working_directory: &str,
        runner_args: &[String],
        develop: bool,
    ) -> Result<(), Error> {
        #[cfg(not(feature = "web"))]
        {
            let _ = (working_directory, runner_args, develop);
            return Err(Error::other(
                "the web runtime is not bundled in this build — rebuild with the `web` feature \
                 (`npm run build:cli`) to `run wasm`",
            ));
        }
        #[cfg(feature = "web")]
        {
            self.entry_path(working_directory)?; // fail before serving, not per fetch

            // The dev server can only serve files INSIDE the project dir — an
            // entry that escapes it (absolute, or `..`) is readable natively but
            // unfetchable by the page. Fail loud here, not as a browser 404.
            if entry_escapes_project(&self.entry) {
                return Err(Error::other(format!(
                    "functor-lang on wasm serves the project directory over HTTP, so `entry` must be a \
relative path inside it (got {})",
                    self.entry
                )));
            }
            if develop {
                emit(Event::Info {
                message: "develop (wasm): hot reload is native-only — reload the page to pick up edits".to_string(),
            });
            }
            let no_open = runner_args.iter().any(|a| a == "--no-open");
            let ignored: Vec<&str> = runner_args
                .iter()
                .filter(|a| a.as_str() != "--no-open")
                .map(|s| s.as_str())
                .collect();
            if !ignored.is_empty() {
                emit(Event::Warning {
                    message: format!(
                        "ignoring runner args (not supported for wasm): {}",
                        ignored.join(" ")
                    ),
                });
            }

            let wasm_server_start = WasmDevServer::start_functor_lang(
                working_directory,
                &self.entry,
                self.mouse_capture,
                self.cursor.as_str(),
                &self.prefix,
                &self.module,
            );
            if no_open {
                emit(Event::Info {
                    message: "--no-open: skipping browser launch".to_string(),
                });
            } else {
                let cmd = if std::env::consts::OS == "windows" {
                    "start"
                } else {
                    "open"
                };
                let commands = vec![ShellCommand {
                    prefix: "[Open Browser]",
                    cmd,
                    cwd: working_directory,
                    env: vec![],
                    args: vec!["http://127.0.0.1:8080"],
                }];
                util::ShellCommand::run_sequential(commands).await?;
            }
            wasm_server_start.await
        }
    }
}

/// Resolve the debug-server args the desktop runtime is invoked with, and
/// strip the CLI-only `--no-debug` (the runtime's clap would reject it).
///
/// `develop` serves the debug runtime on the well-known localhost port
/// [`DEFAULT_DEVELOP_PORT`] by default, so an agent can attach to a human's
/// live session without being told a port. `run` stays opt-in — only a session
/// the developer explicitly called `develop` gets a listener for free. An
/// explicit `--debug-port` (or `--debug-port=P`) always wins, `--no-debug`
/// suppresses the default, and the added default carries
/// `--debug-port-optional` so a second concurrent session degrades to "no
/// debug server" instead of dying on the bind.
///
/// The default is LOCALHOST-ONLY by construction: `--debug-bind` (the flag that
/// widens the server to the LAN, where it is an unauthenticated remote-code
/// channel) suppresses it too, so a wide bind still takes an explicit
/// `--debug-port`. Nothing here ever widens a bind implicitly.
///
/// Returns the args to forward plus an optional warning to emit.
fn resolve_debug_args(develop: bool, runner_args: &[String]) -> (Vec<String>, Option<String>) {
    let has = |name: &str| {
        let prefix = format!("{name}=");
        runner_args
            .iter()
            .any(|arg| arg == name || arg.starts_with(&prefix))
    };
    let explicit = has("--debug-port");
    let bind = has("--debug-bind");
    let no_debug = runner_args.iter().any(|arg| arg == "--no-debug");
    // `--debug-port-optional` is internal to the injected develop default: an
    // EXPLICIT --debug-port that cannot bind must stay an error, so a
    // user-supplied copy is stripped rather than forwarded.
    let internal = runner_args.iter().any(|arg| arg == "--debug-port-optional");
    let mut args: Vec<String> = runner_args
        .iter()
        .filter(|arg| *arg != "--no-debug" && *arg != "--debug-port-optional")
        .cloned()
        .collect();
    let internal_warning = internal.then(|| {
        "--debug-port-optional is internal to the develop default and was ignored \
(an explicit --debug-port that cannot bind is an error)"
            .to_string()
    });

    if !develop || explicit || no_debug || bind {
        let warning = match (no_debug, explicit, bind) {
            (true, true, _) => {
                Some("--no-debug ignored: --debug-port was given explicitly".to_string())
            }
            (false, false, true) if develop => Some(
                "--debug-bind without --debug-port: no debug server started (a non-localhost \
bind is never implicit — pass --debug-port <PORT> to start one)"
                    .to_string(),
            ),
            _ => None,
        };
        return (args, warning.or(internal_warning));
    }

    args.push("--debug-port".to_string());
    args.push(DEFAULT_DEVELOP_PORT.to_string());
    args.push("--debug-port-optional".to_string());
    (args, internal_warning)
}

/// Auto-reimport (B.2): regenerate a stale GENERATED `assets.fun` before the
/// project loads, so its constants match the on-disk assets (see
/// `commands::import::ensure_fresh` — projects opt in by running
/// `functor import` once; hand-written files are never touched). Never blocks
/// the command — a scan/inspect failure degrades to a warning.
fn refresh_manifest(working_directory: &str) {
    if let Err(e) = crate::commands::import::ensure_fresh(Path::new(working_directory)) {
        emit(Event::Warning {
            message: format!("asset-manifest refresh failed: {e}"),
        });
    }
}

// --- `run vr` plumbing -------------------------------------------------------

/// The functor VR runtime tool APK (runtime/functor-runtime-oculus).
const VR_PACKAGE: &str = functor_device_link::adb::PACKAGE;
const VR_COMPONENT: &str = "dev.functor.runner/android.app.NativeActivity";
/// Its device-loopback push port (`adb forward` bridges it to this machine).
const VR_PORT: u16 = 8123;

/// The debug protocol version that added the project push's entry-role query.
/// Older device runtimes ignore it, so a declared role must not be pushed to
/// one — see the check in `run_vr`.
const ENTRY_ROLE_PROTOCOL_VERSION: u64 = 9;

/// Run one adb command to completion; stdout on success, a rendered error
/// (including the "adb isn't installed" case) otherwise.
async fn adb_output(serial: Option<&str>, args: &[&str]) -> Result<String, Error> {
    let mut cmd = tokio::process::Command::new("adb");
    if let Some(serial) = serial {
        cmd.args(["-s", serial]);
    }
    cmd.args(args);
    let out = cmd.output().await.map_err(|e| {
        Error::other(format!(
            "cannot run adb ({e}) — install Android platform-tools and ensure `adb` is on PATH"
        ))
    })?;
    if !out.status.success() {
        return Err(Error::other(format!(
            "adb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// adb, success/failure only.
async fn adb_run(serial: &str, args: &[&str]) -> Result<(), Error> {
    adb_output(Some(serial), args).await.map(|_| ())
}

/// The attached device's serial: `ANDROID_SERIAL` when set (adb's own
/// convention), else the single `adb devices` entry — zero or several is an
/// error with the fix in the message.
async fn adb_device() -> Result<String, Error> {
    if let Ok(serial) = std::env::var("ANDROID_SERIAL") {
        return Ok(serial);
    }
    let out = adb_output(None, &["devices"]).await?;
    let entries = functor_device_link::adb::devices(&out);
    let devices: Vec<String> = entries
        .iter()
        .filter(|e| e.state == "device")
        .map(|e| e.serial.clone())
        .collect();
    match devices.as_slice() {
        [one] => Ok(one.clone()),
        [] => {
            // The common first-connect states deserve their real diagnosis,
            // not "none": `unauthorized` = the USB-debugging prompt hasn't
            // been accepted; `offline` = a wedged connection.
            let stuck = entries
                .iter()
                .find(|e| e.state == "unauthorized" || e.state == "offline")
                .map(|e| format!("{} is {}", e.serial, e.state));
            Err(Error::other(match stuck {
                Some(stuck) => format!(
                    "device attached but not ready ({stuck}) — put the headset on and \
accept the USB-debugging prompt (unauthorized), or reconnect the cable (offline)"
                ),
                None => "no device attached (`adb devices` lists none) — connect the \
headset over USB and accept its debugging prompt"
                    .to_string(),
            }))
        }
        _ => Err(Error::other(
            "multiple devices attached — set ANDROID_SERIAL to pick one",
        )),
    }
}

/// The tool APK ships separately from games (games are text, pushed live) —
/// require it up front with the install pointer, instead of a connection
/// error after launch.
async fn adb_require_runtime(serial: &str) -> Result<(), Error> {
    let out = adb_output(
        Some(serial),
        &["shell", "pm", "list", "packages", VR_PACKAGE],
    )
    .await?;
    if functor_device_link::adb::installed(&out) {
        Ok(())
    } else {
        Err(Error::other(format!(
            "the functor VR runtime isn't installed on {serial} — build + install the tool APK \
(see runtime/functor-runtime-oculus/README.md): npm run build:oculus:apk && \
adb install -r target-android/debug/apk/functor_runtime_oculus.apk"
        )))
    }
}

/// The adb streaming the headset's log, stopped when this is dropped: left
/// alone, it outlives this process.
type LogReader = std::sync::Arc<std::sync::Mutex<tokio::process::Child>>;

/// Stream the headset's runtime log (`adb logcat -s functor`) into the CLI's
/// event stream, so on-device `[functor-lang]` errors and `Debug.log` traces read
/// like `run native`'s console. `-T 1` starts at now (no history replay).
fn spawn_logcat(serial: &str) -> Option<LogReader> {
    use tokio::io::AsyncBufReadExt;
    let mut cmd = tokio::process::Command::new("adb");
    cmd.args([
        "-s", serial, "logcat", "-T", "1", "-v", "brief", "-s", "functor",
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    let Ok(mut child) = cmd.spawn() else {
        emit(Event::Warning {
            message: "cannot stream the headset log (adb logcat failed to start)".to_string(),
        });
        return None;
    };
    let mut lines = tokio::io::BufReader::new(child.stdout.take()?).lines();
    tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            // brief format: `I/functor (12345): <message>` — keep the
            // message, drop the logcat framing (separator lines have no
            // "): " and are skipped).
            if let Some((_, message)) = line.split_once("): ") {
                emit(Event::Info {
                    message: format!("headset: {message}"),
                });
            }
        }
    });
    let reader = std::sync::Arc::new(std::sync::Mutex::new(child));
    // SIGTERM ends a process without dropping anything. In its own task: a
    // push blocks the run's.
    #[cfg(unix)]
    if let Ok(mut terminated) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        let reader = std::sync::Arc::downgrade(&reader);
        tokio::spawn(async move {
            terminated.recv().await;
            // None: the run has ended, and is stopping it.
            let Some(reader) = reader.upgrade() else { return };
            let _ = reader.lock().unwrap().start_kill();
            crate::output::cleanup();
            std::process::exit(143);
        });
    }
    Some(reader)
}

/// One synchronizable project asset and the cheap metadata fingerprint used by
/// the 300ms watch loop. Bytes are read only for the initial push or when this
/// fingerprint changes, so large models are not re-read continuously.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProjectAssetFile {
    locator: String,
    disk_path: PathBuf,
    len: u64,
    modified_ns: u128,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AssetSyncReport {
    files: usize,
    bytes: u64,
    /// Files the headset already held (its pushed-file cache), not sent.
    held: usize,
}

impl AssetSyncReport {
    /// `synced 3 project file(s) (1.2 MB) to the headset`, and what it
    /// already held.
    fn synced(&self, what: &str) -> String {
        let sent = format!(
            "synced {} {what} file(s) ({:.1} MB) to the headset",
            self.files,
            self.bytes as f64 / (1024.0 * 1024.0)
        );
        match self.held {
            0 => sent,
            held => format!("{sent}; reused {held}"),
        }
    }
}

/// The debug protocol with `POST /push-manifest`.
const PUSH_MANIFEST_PROTOCOL_VERSION: u64 = 51;

/// `POST /push-manifest` for `files` (hashed as `hashes`): the hashes the
/// headset lacks, or `None` from a runtime without the route (send all).
fn post_push_manifest(
    addr: &str,
    files: &[&ProjectAssetFile],
    hashes: &[String],
    suffix: &str,
) -> Result<Option<Vec<String>>, Error> {
    use functor_runtime_common::push_cache::{Manifest, ManifestAnswer, ManifestFile};
    let manifest = Manifest {
        files: files
            .iter()
            .zip(hashes)
            .map(|(asset, hash)| ManifestFile { path: asset.locator.clone(), size: asset.len, hash: hash.clone() })
            .collect(),
    };
    let body = serde_json::to_vec(&manifest).map_err(Error::other)?;
    // The headset reads what it holds from its storage before answering.
    let timeout = std::time::Duration::from_secs(60);
    match http_post_bytes(addr, &format!("/push-manifest{suffix}"), "application/json", &body, timeout)? {
        (200, answer) => {
            let answer: ManifestAnswer = serde_json::from_str(&answer).map_err(Error::other)?;
            Ok(Some(answer.missing))
        }
        // Never fall back to live writes on a failed staged push.
        (status, error) if !suffix.is_empty() => Err(Error::other(format!("staging assets ({status}): {error}"))),
        // No such route, or it could not install what it holds: send everything.
        _ => Ok(None),
    }
}

/// Where the hashes of pushed files are remembered.
fn push_hashes_path() -> Option<PathBuf> {
    let dir = match std::env::var("FUNCTOR_ASSET_CACHE") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => {
            let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).ok()?;
            Path::new(&home).join(".functor").join("cache")
        }
    };
    Some(dir.join("push-hashes.json"))
}

/// Content hashes of pushed files, remembered by path, size and modified
/// time so an unchanged file is hashed once.
#[derive(Default)]
struct PushHashes {
    path: Option<PathBuf>,
    /// Disk path → (size, modified ns, changed ns, sha256).
    known: std::collections::BTreeMap<String, (u64, u128, i128, String)>,
    changed: bool,
}

impl PushHashes {
    fn load(path: Option<PathBuf>) -> PushHashes {
        let known = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        PushHashes { path, known, changed: false }
    }

    fn of(&mut self, asset: &ProjectAssetFile) -> Result<String, Error> {
        let key = asset.disk_path.to_string_lossy().to_string();
        // The inode's change time moves on every write and cannot be set
        // back, unlike the modified time (a copy that keeps it, a coarse
        // filesystem clock).
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            let meta = std::fs::metadata(&asset.disk_path)?;
            i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = 0;
        if let Some((len, modified, at, hash)) = self.known.get(&key) {
            if (*len, *modified, *at) == (asset.len, asset.modified_ns, changed) {
                return Ok(hash.clone());
            }
        }
        let hash = functor_runtime_common::push_cache::sha256_hex(&std::fs::read(&asset.disk_path)?);
        self.known.insert(key, (asset.len, asset.modified_ns, changed, hash.clone()));
        self.changed = true;
        Ok(hash)
    }

    /// Best effort: without it, files are hashed again next run.
    fn save(&mut self) {
        let Some(path) = self.path.as_ref().filter(|_| std::mem::take(&mut self.changed)) else { return };
        if let (Some(dir), Ok(json)) = (path.parent(), serde_json::to_vec(&self.known)) {
            // Whole or not at all: another `run vr` may read it meanwhile.
            let partial = path.with_extension(format!("{}.partial", std::process::id()));
            let _ = std::fs::create_dir_all(dir);
            if std::fs::write(&partial, json).is_ok() {
                let _ = std::fs::rename(&partial, path);
            }
        }
    }
}

/// Caps on what `run vr` pushes into the headset's memory, in bytes
/// (`--max-file-mb`, `--max-push-mb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PushLimits {
    file: u64,
    total: u64,
}

impl Default for PushLimits {
    fn default() -> Self {
        PushLimits {
            file: 64 * 1024 * 1024,
            total: 512 * 1024 * 1024,
        }
    }
}

/// The project files to push, plus file symlinks skipped because they
/// resolve outside the project (or to a file that isn't pushed).
#[derive(Debug, Default)]
struct ProjectFiles {
    files: Vec<ProjectAssetFile>,
    escaped: Vec<String>,
}

/// Recursively collect every project file the headset may read: assets for
/// the renderer, data for `File.bytes`. Skipped: hidden entries (`.git`,
/// `.functor`), the generated `dist/` at the root, `target/`, `node_modules/`,
/// symlinked directories, multi-file `.gltf` (its URIs don't resolve against
/// the cache yet), and `external` folders (root-relative, like `"src/ss2/"`).
fn project_asset_files(root: &Path, external: &[String]) -> Result<ProjectFiles, Error> {
    fn visit(
        root: &Path,
        canonical_root: &Path,
        directory: &Path,
        external: &[String],
        out: &mut ProjectFiles,
    ) -> Result<(), Error> {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|_| Error::other(format!("asset escaped project: {}", path.display())))?;
            if is_unpushed(relative, external) {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                visit(root, canonical_root, &path, external, out)?;
                continue;
            }
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("gltf"))
            {
                continue;
            }
            // Follow symlinked files whose target is itself pushable, but
            // never recurse through symlinked directories.
            let metadata = if file_type.is_symlink() {
                match (std::fs::metadata(&path), std::fs::canonicalize(&path)) {
                    (Ok(metadata), Ok(target)) if metadata.is_file() => {
                        let pushable = target
                            .strip_prefix(canonical_root)
                            .is_ok_and(|inside| !is_unpushed(inside, external));
                        if !pushable {
                            out.escaped.push(relative.display().to_string());
                            continue;
                        }
                        metadata
                    }
                    _ => continue,
                }
            } else if file_type.is_file() {
                entry.metadata()?
            } else {
                continue;
            };
            let locator = relative
                .components()
                .map(|component| {
                    component.as_os_str().to_str().ok_or_else(|| {
                        Error::other(format!("non-UTF8 asset path: {}", relative.display()))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            // A name `File.bytes` couldn't ask for anyway (e.g. a backslash).
            if functor_runtime_common::debug_protocol::validate_project_asset_path(&locator).is_err()
            {
                continue;
            }
            let modified_ns = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos());
            out.files.push(ProjectAssetFile {
                locator,
                disk_path: path,
                len: metadata.len(),
                modified_ns,
            });
        }
        Ok(())
    }

    let mut out = ProjectFiles::default();
    visit(
        root,
        &std::fs::canonicalize(root)?,
        root,
        external,
        &mut out,
    )?;
    out.files.sort_by(|a, b| a.locator.cmp(&b.locator));
    out.escaped.sort();
    Ok(out)
}

/// Whether `run vr` never pushes this root-relative path: under a hidden
/// entry, the generated root `dist/`, a build/dependency tree or an
/// `external` folder (`"ss2/"`).
fn is_unpushed(relative: &Path, external: &[String]) -> bool {
    let Some(names) = relative
        .iter()
        .map(|name| name.to_str())
        .collect::<Option<Vec<_>>>()
    else {
        return true; // a non-UTF8 name `File.bytes` can't ask for
    };
    let locator = names.join("/");
    names.iter().enumerate().any(|(depth, name)| {
        name.starts_with('.')
            || (depth == 0 && *name == "dist")
            || *name == "target"
            || *name == "node_modules"
    }) || external
        .iter()
        .any(|dir| format!("{locator}/").starts_with(dir.as_str()))
}

/// Refuse a push over `limits`, naming the file (or total) and the flag.
fn check_push_limits(files: &[ProjectAssetFile], limits: PushLimits) -> Result<(), Error> {
    let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    const UNPUSHED: &str = "hidden folders, dist/, target/ and node_modules/ aren't pushed";
    if let Some(big) = files.iter().find(|file| file.len > limits.file) {
        return Err(Error::other(format!(
            "{} is {:.1} MB, over the {:.0} MB per-file push limit — raise it with \
`--max-file-mb`, or keep the file out of the project ({UNPUSHED})",
            big.locator,
            mb(big.len),
            mb(limits.file)
        )));
    }
    let total: u64 = files.iter().map(|file| file.len).sum();
    if total > limits.total {
        return Err(Error::other(format!(
            "the project's files total {:.1} MB, over the {:.0} MB push limit — raise it with \
`--max-push-mb`, or keep big files out of the project ({UNPUSHED})",
            mb(total),
            mb(limits.total)
        )));
    }
    Ok(())
}

/// Push added/changed files individually, then finalize with the complete path
/// manifest so assets deleted on the host disappear from the runtime cache.
fn sync_project_assets(
    addr: &str,
    current: &[ProjectAssetFile],
    previous: Option<&[ProjectAssetFile]>,
    parts: bool,
    manifests: bool,
    stage: Option<u64>,
) -> Result<AssetSyncReport, Error> {
    let mut report = AssetSyncReport::default();
    let unchanged = |asset: &ProjectAssetFile| {
        previous.is_some_and(|files| {
            files.iter().any(|old| {
                old.locator == asset.locator
                    && old.len == asset.len
                    && old.modified_ns == asset.modified_ns
            })
        })
    };
    // What this push will send, for the headset's progress.
    let mut sending: Vec<&ProjectAssetFile> = current.iter().filter(|asset| !unchanged(asset)).collect();
    // A headset that keeps pushed files by content is asked what it lacks.
    // A deletion-only edit also needs a new (empty) staging area.
    let mut suffix = stage.map_or_else(String::new, |id| format!("?stage={id}"));
    if stage.is_some() && previous.is_some() {
        suffix.push_str("&live=1");
    }
    if manifests && (!sending.is_empty() || stage.is_some()) {
        let mut hashes = PushHashes::load(push_hashes_path());
        let hashed: Vec<String> = sending.iter().map(|asset| hashes.of(asset)).collect::<Result<_, _>>()?;
        hashes.save();
        if let Some(missing) = post_push_manifest(addr, &sending, &hashed, &suffix)? {
            let all = sending.len();
            let mut hashed = hashed.iter();
            let mut missing: BTreeSet<_> = missing.into_iter().collect();
            sending.retain(|_| {
                let hash = hashed.next().unwrap();
                // Staged devices install every alias from one copy of the content.
                if stage.is_some() { missing.remove(hash) } else { missing.contains(hash) }
            });
            report.held = all - sending.len();
        }
    }
    let announce = format!(
        "push_files={}&push_bytes={}{}",
        sending.len(),
        sending.iter().map(|asset| asset.len).sum::<u64>(),
        suffix.replace('?', "&")
    );
    for asset in sending {
        let bytes = std::fs::read(&asset.disk_path)?;
        let body =
            functor_runtime_common::debug_protocol::encode_project_asset(&asset.locator, &bytes)
                .map_err(Error::other)?;
        let (status, response) = post_asset(addr, &body, parts, &announce)?;
        if status != 200 {
            return Err(Error::other(format!(
                "asset {} rejected ({status}): {response}",
                asset.locator
            )));
        }
        report.files += 1;
        report.bytes += bytes.len() as u64;
    }

    let paths: Vec<&str> = current.iter().map(|asset| asset.locator.as_str()).collect();
    let (status, response) = post_asset_manifest(addr, &paths, &suffix)?;
    if status != 200 {
        return Err(Error::other(format!(
            "asset manifest rejected ({status}): {response}"
        )));
    }
    Ok(report)
}

/// The debug protocol that takes `/reload-asset` in parts and a load's `name`.
const ASSET_PARTS_PROTOCOL_VERSION: u64 = 40;

/// Largest `/reload-asset` body sent at once: half a device link's 16 MiB
/// frame, so an envelope part always fits one.
const ASSET_PART_BYTES: usize = 8 * 1024 * 1024;

/// `POST /reload-asset` with one asset envelope; with `parts`, one larger
/// than [`ASSET_PART_BYTES`] goes in order in parts of that size. The last
/// answer.
fn post_asset(
    addr: &str,
    envelope: &[u8],
    parts: bool,
    announce: &str,
) -> Result<(u16, String), Error> {
    let post = |path: &str, body: &[u8]| {
        let timeout = std::time::Duration::from_secs(30);
        http_post_bytes(addr, path, "application/octet-stream", body, timeout)
    };
    if !parts || envelope.len() <= ASSET_PART_BYTES {
        return post(&format!("/reload-asset?{announce}"), envelope);
    }
    // Unique enough: one upload at a time per session, and a stale one is
    // replaced by the next part at offset 0.
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
        ^ u64::from(std::process::id());
    let total = envelope.len();
    let mut answer = (0, String::new());
    for (i, part) in envelope.chunks(ASSET_PART_BYTES).enumerate() {
        let offset = i * ASSET_PART_BYTES;
        answer = post(
            &format!("/reload-asset?upload={id}&offset={offset}&total={total}&{announce}"),
            part,
        )?;
        if answer.0 != 200 {
            break;
        }
    }
    Ok(answer)
}

/// `&name=<the project folder's name>` for `/load-project`.
fn project_name_query(root: &Path) -> String {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let name: String = root
        .file_name()
        .map(|n| n.to_string_lossy().chars().filter(|c| !c.is_control()).collect())
        .unwrap_or_default();
    let mut end = name.len().min(functor_runtime_common::debug_protocol::MAX_PROJECT_NAME_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    match &name[..end] {
        "" => String::new(),
        name => format!(
            "&name={}",
            functor_runtime_common::debug_protocol::percent_encode(name)
        ),
    }
}

/// Pull `--device-url <url>` out of `run vr`'s trailing args: a paired
/// headset's tunnel in the desktop app, on loopback. The `host:port`.
fn take_device_url_arg(runner_args: &[String]) -> Result<(Option<String>, Vec<String>), Error> {
    let (value, rest) = crate::take_flag_arg(runner_args, "--device-url")?;
    let addr = value
        .map(|url| {
            let addr = url.strip_prefix("http://").unwrap_or("").trim_end_matches('/');
            // An address, not a name: `localhost` may resolve to `::1` first.
            let loopback = addr
                .parse::<std::net::SocketAddr>()
                .is_ok_and(|a| a.ip().is_loopback());
            match loopback {
                true => Ok(addr.to_string()),
                false => Err(Error::other(format!(
                    "--device-url expects a headset's tunnel on this machine, \
http://127.0.0.1:<port> (got `{url}`)"
                ))),
            }
        })
        .transpose()?;
    Ok((addr, rest))
}

fn post_asset_manifest(addr: &str, paths: &[&str], suffix: &str) -> Result<(u16, String), Error> {
    let manifest = serde_json::to_vec(paths).map_err(Error::other)?;
    http_post_bytes(
        addr,
        &format!("/sync-assets{suffix}"),
        "application/json",
        &manifest,
        std::time::Duration::from_secs(5),
    )
}

/// The project's `.fun`/`.funi` files as the `/reload-project` wire body — a
/// JSON array of `[file name, source]` pairs, entry FIRST (`file = module`,
/// so names are enough). Serialized once: the watch loop's change-compare
/// and the POST body are the same string.
fn read_project_json(entry_path: &Path, root: &Path) -> Result<String, Error> {
    serde_json::to_string(&read_project_files(entry_path, root)?).map_err(Error::other)
}

/// The project's `.fun`/`.funi` files as `(file name, source)`, entry FIRST.
pub(crate) fn read_project_files(entry_path: &Path, root: &Path) -> Result<Vec<(String, String)>, Error> {
    let mut files = Vec::new();
    for path in functor_lang::project::project_files_in(entry_path, Some(root))? {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Error::other(format!("non-UTF8 file name: {}", path.display())))?
            .to_string();
        files.push((name, std::fs::read_to_string(&path)?));
    }
    Ok(files)
}

/// The entry's folder relative to the project root: `""`, or `"src/"`
/// (`./` and `..` parts dropped).
fn entry_dir(entry: &str) -> String {
    Path::new(entry)
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy() + "/"),
            _ => None,
        })
        .collect()
}

/// The debug protocol version whose runtime asks the host for files it lacks.
const FILE_PROXY_PROTOCOL_VERSION: u64 = 24;
/// ... and takes changed files unasked.
const DATA_UPDATE_PROTOCOL_VERSION: u64 = 26;

/// Bytes sent per round of requests; the rest wait for the next poll.
const PROXY_ROUND_BYTES: u64 = 64 * 1024 * 1024;

/// The bytes a reply carries.
fn reply_len(reply: &functor_runtime_common::debug_protocol::ProjectFileReply) -> u64 {
    match &reply.status {
        functor_runtime_common::debug_protocol::ProjectFileStatus::Bytes { bytes, .. } => {
            bytes.len() as u64
        }
        _ => 0,
    }
}

/// `run vr` serving the files the headset lacks (`GET`/`POST
/// /project-files`), from the project folder or an `external` mapping, and
/// re-sending the ones that change here.
struct FileProxy {
    files: project_files::Resolver,
    /// Replies from an earlier `run vr` are refused as stale.
    session: u64,
    /// The entry's folder for `/load-project` (`None`: the project root).
    entry_dir: Option<String>,
    /// What the headset got, by the version it got.
    sent: DataWatch,
    /// Changed files not yet delivered (the connection dropped).
    unsent: BTreeSet<String>,
    /// The headset takes changed files unasked (debug protocol v26).
    updates: bool,
}

impl FileProxy {
    fn new(files: project_files::Resolver, entry: &str, updates: bool) -> FileProxy {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let dir = entry_dir(entry);
        FileProxy {
            files,
            session: (now ^ std::process::id() as u64).max(1),
            entry_dir: Some(dir.trim_end_matches('/').to_string()).filter(|dir| !dir.is_empty()),
            sent: DataWatch::new(),
            unsent: BTreeSet::new(),
            updates,
        }
    }

    fn load_query(&self) -> String {
        match &self.entry_dir {
            // Percent-encoded, so any folder name fits the query.
            Some(dir) => format!(
                "&session={}&dir={}",
                self.session,
                functor_runtime_common::debug_protocol::percent_encode(dir)
            ),
            None => format!("&session={}", self.session),
        }
    }

    /// Answer this session's queued requests once; whether new data arrived
    /// (so the game should reload).
    fn serve(&mut self, addr: &str) -> Result<bool, Error> {
        use functor_runtime_common::debug_protocol::{
            encode_project_file_reply, ProjectFileReply, ProjectFileRequests, ProjectFileStatus,
        };
        let timeout = std::time::Duration::from_secs(5);
        let (status, body) =
            http_request(addr, "GET", &format!("/project-files?session={}", self.session), "text/plain", &[], timeout)?;
        if status != 200 {
            return Err(Error::other(format!("project files ({status}): {body}")));
        }
        let requests: ProjectFileRequests = serde_json::from_str(&body).map_err(Error::other)?;
        // No session: the app restarted and lost ours (only a load sets one).
        if requests.session == 0 {
            return Err(Error::other(
                "the headset app restarted, so it no longer asks this machine for files — \
restart `functor run vr`",
            ));
        }
        // Another `run vr`'s session: not ours to answer.
        if requests.session != self.session {
            return Ok(false);
        }
        let (mut sent, mut confirmed, mut bytes, mut changed) = (0, 0, 0, false);
        for request in &requests.requests {
            if bytes >= PROXY_ROUND_BYTES {
                break;
            }
            let (reply, posted) = self.send(addr, request);
            let len = reply_len(&reply);
            let ready = !matches!(reply.status, ProjectFileStatus::Missing { .. });
            match posted {
                Ok((200, _)) => {
                    // Watch a mounted file from the version the headset now
                    // has (the push keeps project files current).
                    if self.updates && self.files.is_external(&reply.path) {
                        let version = match &reply.status {
                            ProjectFileStatus::Bytes { version, .. }
                            | ProjectFileStatus::Current { version }
                                if !version.is_empty() =>
                            {
                                Some(version.clone())
                            }
                            _ => self.files.version(&reply.path).ok().flatten(),
                        };
                        self.sent.insert(reply.path.clone(), version);
                    }
                    changed |= ready;
                    sent += (len > 0) as usize;
                    confirmed += matches!(reply.status, ProjectFileStatus::Current { .. }) as usize;
                    bytes += len;
                }
                // Stale or already answered: the device moved on.
                Ok((409, _)) => {}
                // Refused (e.g. too big): say so instead, so it isn't asked
                // for forever and later requests get their turn.
                Ok((status, body)) => {
                    let refused = ProjectFileReply {
                        session: self.session,
                        path: request.path.clone(),
                        status: ProjectFileStatus::Missing {
                            message: format!("the headset refused it ({status}: {body})"),
                        },
                    };
                    let body = encode_project_file_reply(&refused);
                    let _ = http_post_bytes(
                        addr,
                        "/project-files",
                        "application/octet-stream",
                        &body,
                        timeout,
                    );
                }
                // The reply may have landed with its response lost: reload
                // anyway (harmless if not; it's asked for again).
                Err(_) => {
                    changed |= ready;
                    break;
                }
            }
        }
        if changed {
            emit(Event::Info {
                message: format!(
                    "sent the headset {sent} file(s) ({:.1} MB) it asked for, confirmed \
{confirmed} it kept; reloading",
                    bytes as f64 / (1024.0 * 1024.0)
                ),
            });
        }
        Ok(changed)
    }

    /// Answer `request` from this machine's files, posting it to the headset.
    fn send(
        &self,
        addr: &str,
        request: &functor_runtime_common::debug_protocol::ProjectFileRequest,
    ) -> (
        functor_runtime_common::debug_protocol::ProjectFileReply,
        Result<(u16, String), Error>,
    ) {
        use functor_runtime_common::debug_protocol::encode_project_file_reply;
        let reply = self.files.reply(self.session, request);
        let body = encode_project_file_reply(&reply);
        let upload = std::time::Duration::from_secs(30);
        let posted = http_post_bytes(
            addr,
            "/project-files",
            "application/octet-stream",
            &body,
            upload,
        );
        (reply, posted)
    }

    /// Re-send the mounted files the headset got that have changed here (settled;
    /// see `DataWatch`): new bytes, or `missing` once deleted. Whether any
    /// arrived (so the game should reload).
    fn update(&mut self, addr: &str, now: std::time::Instant) -> Result<bool, Error> {
        use functor_runtime_common::data_watch::describe;
        use functor_runtime_common::debug_protocol::ProjectFileRequest;
        let files = &self.files;
        let mut changed: BTreeSet<String> = std::mem::take(&mut self.unsent);
        changed.extend(self.sent.poll(now, |path| files.version(path)));
        let changed: Vec<String> = changed.into_iter().collect();
        if changed.is_empty() {
            return Ok(false);
        }
        let (mut sent, mut bytes, mut failed) = (0, 0, None);
        for (at, path) in changed.iter().enumerate() {
            // Mid-write (a retry skips the settle): send once it's readable.
            if self.files.version(path).is_err() {
                self.unsent.insert(path.clone());
                continue;
            }
            let request = ProjectFileRequest {
                path: path.clone(),
                have: None,
            };
            let (reply, posted) = self.send(addr, &request);
            let len = reply_len(&reply);
            match posted {
                Ok((200, _)) => {
                    sent += 1;
                    bytes += len;
                }
                // Another session, or no longer held (evicted): the device
                // asks again when it needs it.
                Ok((409, _)) => {}
                Ok((status, body)) => emit(Event::Warning {
                    message: format!("the headset refused the changed {path} ({status}: {body})"),
                }),
                // A cable reconnect: send the rest again next time.
                Err(e) => {
                    self.unsent.extend(changed[at..].iter().cloned());
                    failed = Some(e);
                    break;
                }
            }
        }
        if sent > 0 {
            emit(Event::Info {
                message: format!(
                    "{} data changed: {} → sent {sent} file(s) ({:.1} MB); reloading",
                    crate::output::g_reload(),
                    describe(&changed),
                    bytes as f64 / (1024.0 * 1024.0)
                ),
            });
        }
        match failed {
            Some(e) if sent == 0 => Err(e),
            _ => Ok(sent > 0),
        }
    }

    /// Serve requests and re-send changed files off the watch loop until the
    /// process ends; `fetched` tells it to reload. Errors retry (a cable
    /// reconnect), warning once.
    fn spawn(mut self, addr: String, fetched: Arc<AtomicBool>) {
        std::thread::spawn(move || {
            let mut warned = None;
            loop {
                let served = self.serve(&addr).and_then(|changed| {
                    Ok(self.update(&addr, std::time::Instant::now())? | changed)
                });
                match served {
                    Ok(changed) => {
                        warned = None;
                        if changed {
                            fetched.store(true, Ordering::SeqCst);
                        }
                    }
                    Err(e) => {
                        let message = e.to_string();
                        if warned.as_ref() != Some(&message) {
                            emit(Event::Warning {
                                message: format!("serving the headset's files: {message}"),
                            });
                            warned = Some(message);
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
    }
}

/// POST the whole project file set (the `read_project_json` body) to one of
/// the runtime's project routes, DECLARING this entry's same-file role in the
/// query string. A device session takes its role from the push (no command
/// line reaches it), and every push re-declares it, so the plain contract
/// travels as an explicit empty prefix rather than as silence.
///
/// `/load-project` starts a new game, taking its model from `init`;
/// `/reload-project` (the watch loop's route) preserves that live model.
fn post_project(
    addr: &str,
    route: &str,
    files_json: &str,
    role: &functor_runtime_common::functor_lang_producer::EntryRole,
    extra_query: &str,
) -> Result<(u16, String), Error> {
    let path = format!(
        "{route}{}{extra_query}",
        functor_runtime_common::debug_protocol::encode_entry_role_query(role)
    );
    // Answered when the load lands, which a heavy one takes a while to do.
    match http_post_bytes(addr, &path, "application/json", files_json.as_bytes(), LOAD_TIMEOUT)? {
        // A device link's tunnel with the headset away or slow: not an
        // answer from the runtime, so the push is retried like a lost cable.
        (status @ 502..=504, body) => Err(Error::other(format!(
            "the headset did not answer ({status}): {body}"
        ))),
        answer => Ok(answer),
    }
}

/// Between `run vr --device-url`'s checks that the headset did not restart.
const RESTART_PROBE: std::time::Duration = std::time::Duration::from_secs(2);

/// `GET /state`'s `rendered_frames`, or `None` when it does not answer.
fn rendered_frames(addr: &str) -> Option<u64> {
    let timeout = std::time::Duration::from_secs(5);
    match http_request(addr, "GET", "/state?model=0", "text/plain", &[], timeout) {
        Ok((200, body)) => serde_json::from_str::<serde_json::Value>(&body).ok()?["rendered_frames"]
            .as_u64(),
        _ => None,
    }
}

/// How long a push waits for its load: the runtime's own reply limit.
const LOAD_TIMEOUT: std::time::Duration = functor_runtime_common::debug_http::LOAD_REPLY_TIMEOUT;

/// Ask the headset for a display refresh rate (`POST /display-refresh-rate`).
fn post_display_refresh_rate(addr: &str, hz: f32) -> Result<(u16, String), Error> {
    let body = serde_json::json!({ "hz": hz }).to_string();
    http_post(addr, "/display-refresh-rate", "application/json", &body)
}

/// Pull `--max-file-mb <n>` / `--max-push-mb <n>` out of `run vr`'s
/// trailing args (defaults: [`PushLimits::default`]).
fn take_push_limit_args(runner_args: &[String]) -> Result<(PushLimits, Vec<String>), Error> {
    let mut limits = PushLimits::default();
    let mut rest = runner_args.to_vec();
    for (flag, limit) in [
        ("--max-file-mb", &mut limits.file),
        ("--max-push-mb", &mut limits.total),
    ] {
        let (value, remaining) = crate::take_flag_arg(&rest, flag)?;
        rest = remaining;
        if let Some(value) = value {
            *limit = match value.parse::<u64>() {
                Ok(mb) if mb > 0 => mb.saturating_mul(1024 * 1024),
                _ => {
                    return Err(Error::other(format!(
                        "{flag} expects a size in MB, e.g. 128 (got `{value}`)"
                    )))
                }
            };
        }
    }
    // One upload can't exceed what the runtime accepts.
    let protocol_max = functor_runtime_common::debug_protocol::MAX_ASSET_BYTES as u64;
    if limits.file > protocol_max {
        return Err(Error::other(format!(
            "--max-file-mb is at most {} (the headset's per-upload limit)",
            protocol_max >> 20
        )));
    }
    Ok((limits, rest))
}

/// Warn about file symlinks the push skips (see [`ProjectFiles`]), once each.
fn warn_escaped_links(escaped: &[String], warned: &mut Vec<String>) {
    for link in escaped.iter().filter(|link| !warned.contains(link)) {
        emit(Event::Warning {
            message: format!(
                "{link} links outside the project (or to an ignored file), so it isn't pushed \
to the headset — copy the file in instead"
            ),
        });
    }
    *warned = escaped.to_vec();
}

/// Pull `--refresh-rate <hz>` / `--refresh-rate=<hz>` out of `run vr`'s
/// trailing args, returning the rate and the remaining args.
fn take_refresh_rate_arg(runner_args: &[String]) -> Result<(Option<f32>, Vec<String>), Error> {
    let (value, rest) = crate::take_flag_arg(runner_args, "--refresh-rate")?;
    let rate = value
        .map(|value| match value.parse::<f32>() {
            Ok(hz) if hz.is_finite() && hz > 0.0 => Ok(hz),
            _ => Err(Error::other(format!(
                "--refresh-rate expects a rate in Hz, e.g. 90 (got `{value}`)"
            ))),
        })
        .transpose()?;
    Ok((rate, rest))
}

/// Minimal HTTP POST over std::net — one dependency-free request to the
/// runner's shared debug HTTP server. Returns (status, body). `Connection: close`
/// keeps the read side trivial (read to EOF, split headers off).
fn post_reload_source(addr: &str, source: &str) -> Result<(u16, String), Error> {
    http_post_bytes(addr, "/reload-source", "text/plain", source.as_bytes(), LOAD_TIMEOUT)
}

fn http_post(
    addr: &str,
    path: &str,
    content_type: &str,
    body: &str,
) -> Result<(u16, String), Error> {
    http_post_bytes(
        addr,
        path,
        content_type,
        body.as_bytes(),
        std::time::Duration::from_secs(5),
    )
}

pub(super) fn http_post_bytes(
    addr: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
    timeout: std::time::Duration,
) -> Result<(u16, String), Error> {
    http_request(addr, "POST", path, content_type, body, timeout)
}

fn http_request(
    addr: &str,
    method: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
    timeout: std::time::Duration,
) -> Result<(u16, String), Error> {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;
    // connect_timeout, not connect: a blackholed host must fail on our
    // request budget, not the OS's ~75s TCP give-up.
    let sockaddr = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| Error::other(format!("cannot resolve {addr}")))?;
    let mut stream = std::net::TcpStream::connect_timeout(&sockaddr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: {content_type}\r\n\
Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let response = String::from_utf8_lossy(&response);
    let status = response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| Error::other(format!("malformed HTTP response: {response:.80}")))?;
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.trim().to_string())
        .unwrap_or_default();
    Ok((status, body))
}

/// Warn at each built-in this role reaches that `environment`'s shell cannot
/// perform ([`util::shell_support`]). A role whose entry points don't
/// resolve is skipped: its build or launch reports that itself.
pub fn warn_unsupported(
    role: &FunctorLangProject,
    project: &functor_lang::project::Project,
    environment: &Environment,
) {
    let Ok(names) = role.entry_role().resolve(&role.entry, project) else { return };
    let mut roots = names.hooks().to_vec();
    roots.extend([names.init, names.config, names.loading]);
    for finding in crate::util::shell_support::check(project, &roots, environment) {
        emit_at(project, finding.span, Severity::Warning, Code::ShellUnsupported, finding.message);
    }
}

/// A `pointingAt` hook whose inferred type is not `(model) => Option.t<string>`.
/// The runtime checks only `init`'s answer, so this catches what inference
/// knows; an answer read off the unannotated model is a type variable here.
fn pointing_at_error(
    project: &functor_lang::project::Project,
    types: &functor_lang::ExprTypes,
    name: &str,
) -> Option<functor_lang::CheckError> {
    use functor_lang::types::{compatible, Type};
    let def = project.module.defs.iter().find(|def| def.name == name)?;
    let found = types.expr(def.value.id)?;
    let hook = Type::Fn(
        vec![Type::Unknown],
        Box::new(Type::Variant("Option.t".to_string(), vec![Type::String])),
    );
    (!compatible(found, &hook)).then(|| functor_lang::CheckError {
        code: Code::EntryContract,
        message: format!("`{name}` must be (model) => Option.t<string>, is {found}"),
        span: def.span,
    })
}

/// Emit a diagnostic at a project-wide span, with its first source line for
/// the caret (already in memory: no extra IO).
fn emit_at(
    project: &functor_lang::project::Project,
    span: functor_lang::Span,
    severity: Severity,
    code: Code,
    message: String,
) {
    let error = project.sources.error(code, span, message);
    let source_line = nth_line(&project.sources.file_at(span.start).src, error.line);
    emit(Event::located(severity, error, source_line));
}

/// The 1-based `line`th line of `src`, without its newline — `None` when the
/// line is out of range (a defensive fail-soft: the caret is a nicety, never a
/// hard dependency of surfacing the diagnostic).
fn nth_line(src: &str, line: usize) -> Option<String> {
    line.checked_sub(1)
        .and_then(|idx| src.lines().nth(idx))
        .map(str::to_string)
}

/// True when `entry` can't be served by the wasm dev server, which roots at
/// the project directory: absolute paths and any `..` component escape it.
#[cfg(feature = "web")]
fn entry_escapes_project(entry: &str) -> bool {
    Path::new(entry).is_absolute() || entry.split(['/', '\\']).any(|seg| seg == "..")
}

/// `export --views` image side: `PartViews`' sheet is `2 * sheetHalfHeight`
/// (3.2) tiles tall, so each view is `tilePixels` (720), its target's size.
const PART_VIEWS_SIZE: u32 = 2304;

/// Part colours for `export --views` and `--html`, cycled in part order.
pub(crate) const PART_COLORS: [(&str, [f32; 3]); 6] = [
    ("orange", [0.8, 0.5, 0.2]),
    ("blue", [0.3, 0.55, 0.8]),
    ("green", [0.45, 0.7, 0.35]),
    ("red", [0.8, 0.35, 0.45]),
    ("purple", [0.6, 0.45, 0.8]),
    ("grey", [0.7, 0.7, 0.7]),
];

/// Evaluate the project headlessly, for its Solid bindings.
fn load_session(project: &functor_lang::project::Project) -> Result<functor_lang::Session, Error> {
    use functor_runtime_common::functor_lang_prelude::FunctorHost;
    functor_lang::Session::load(&project.module, &mut FunctorHost).map_err(|failure| {
        Error::other(
            project
                .sources
                .render(failure.error.span.start, &failure.error.message),
        )
    })
}

/// Mesh the top-level Solid `name`.
fn part_mesh(session: &functor_lang::Session, name: &str) -> Result<functor_solid::Mesh, Error> {
    use functor_runtime_common::functor_lang_prelude::solid::solid_global;
    solid_global(session, name)
        .map_err(Error::other)?
        .mesh()
        .map_err(|e| Error::other(format!("`{name}`: {e}")))
}

/// Refuse `--part a --part a`.
fn reject_repeated_parts(bindings: &[String]) -> Result<(), Error> {
    match bindings
        .iter()
        .enumerate()
        .find_map(|(i, b)| bindings[..i].contains(b).then_some(b))
    {
        Some(dup) => Err(Error::other(format!("`--part {dup}` is given twice"))),
        None => Ok(()),
    }
}

/// Whether `output` names a 3MF (else STL); any other extension is an error.
pub(crate) fn export_format(output: &Path) -> Result<bool, Error> {
    let extension = output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("stl") => Ok(false),
        Some("3mf") => Ok(true),
        _ => Err(Error::other(format!(
            "cannot export {}: use a .stl or .3mf file",
            output.display()
        ))),
    }
}

/// Write `parts` as one 3MF (a part each) or one STL (merged).
pub(crate) fn write_parts(
    output: &Path,
    three_mf: bool,
    name: &str,
    parts: &[(&str, &functor_solid::Mesh)],
) -> Result<(), Error> {
    use std::io::Write;
    let mut file = std::io::BufWriter::new(std::fs::File::create(output)?);
    if three_mf {
        functor_solid::threemf::write(name, parts, &mut file)?;
    } else if let [(_, mesh)] = parts {
        functor_solid::stl::write_binary(mesh, &mut file)?;
    } else {
        let mut merged = functor_solid::Mesh::default();
        for (_, mesh) in parts {
            merged.extend(mesh);
        }
        functor_solid::stl::write_binary(&merged, &mut file)?;
    }
    file.flush()
}

/// `W x D x H mm`, or `empty`.
pub(crate) fn size_label(mesh: &functor_solid::Mesh) -> String {
    mesh.bounds()
        .map(|b| {
            format!(
                "{:.2} x {:.2} x {:.2} mm",
                b.max[0] - b.min[0],
                b.max[1] - b.min[1],
                b.max[2] - b.min[2]
            )
        })
        .unwrap_or_else(|| "empty".to_string())
}

/// Refuse a part slicers would not read as one closed solid.
pub(crate) fn check_printable(binding: &str, mesh: &functor_solid::Mesh) -> Result<(), Error> {
    match mesh.print_problems(&format!("`{binding}`")).as_slice() {
        [] => Ok(()),
        problems => Err(Error::other(problems.join("; "))),
    }
}

#[cfg(test)]
mod tests {
    /// `--device-url` names a tunnel on this machine, nothing else.
    #[test]
    fn device_url_arg_is_a_loopback_tunnel() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let take = |list: &[&str]| super::take_device_url_arg(&args(list));
        assert_eq!(
            take(&["--device-url", "http://127.0.0.1:5123/", "--x"]).unwrap(),
            (Some("127.0.0.1:5123".into()), args(&["--x"]))
        );
        assert_eq!(
            take(&["--device-url=http://[::1]:9"]).unwrap().0,
            Some("[::1]:9".into())
        );
        assert_eq!(take(&[]).unwrap(), (None, vec![]));
        for bad in [
            "http://192.168.1.4:8123",
            "https://127.0.0.1:1",
            "127.0.0.1:1",
            "http://127.0.0.1",
            "http://localhost:9",
        ] {
            assert!(take(&["--device-url", bad]).is_err(), "{bad}");
        }
    }

    /// The project folder's own name, escaped for the query.
    #[test]
    fn a_load_names_the_project_folder() {
        let root = std::env::temp_dir().join(format!("functor-vr-name {}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let query = super::project_name_query(&root);
        assert_eq!(
            query,
            format!("&name=functor-vr-name%20{}", std::process::id())
        );
        let (host, _) =
            functor_runtime_common::debug_protocol::take_load_host(&query[1..]).unwrap();
        assert_eq!(
            host.name,
            Some(format!("functor-vr-name {}", std::process::id()))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    // Both loopback tests use the process-wide cache and legacy upload slot.
    static ASSET_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// An asset over a device link's frame goes in parts the runtime puts
    /// back together; a small one, or one to a pre-v40 runtime, goes whole.
    #[test]
    fn a_large_asset_is_pushed_in_parts() {
        let _guard = ASSET_TEST.lock().unwrap();
        use functor_runtime_common::debug_protocol::{
            encode_project_asset, DebugRequest, MAX_ASSET_BYTES,
        };
        let (bound, rx) = functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)).unwrap();
        let (got, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for request in rx {
                match request {
                    DebugRequest::ReloadAsset(asset, _, response) => {
                        let _ = got.send(asset);
                        let _ = response.send(Ok("reloaded".into()));
                    }
                    _ => panic!("unexpected request"),
                }
            }
        });
        let addr = bound.to_string();
        let bytes: Vec<u8> = (0..super::ASSET_PART_BYTES * 2 + 5)
            .map(|i| (i % 251) as u8)
            .collect();
        assert!(bytes.len() < MAX_ASSET_BYTES);
        let envelope = encode_project_asset("models/big.glb", &bytes).unwrap();
        assert_eq!(
            super::post_asset(&addr, &envelope, true, "").unwrap(),
            (200, "reloaded".into())
        );
        let asset = received.recv().unwrap();
        assert_eq!(asset.path, "models/big.glb");
        assert!(asset.bytes == bytes, "the parts make the whole file");
        assert!(received.try_recv().is_err(), "one upload");

        let small = encode_project_asset("a.png", &[1, 2, 3]).unwrap();
        for parts in [true, false] {
            assert_eq!(super::post_asset(&addr, &small, parts, "").unwrap().0, 200);
            assert_eq!(received.recv().unwrap().bytes, vec![1, 2, 3]);
        }
    }

    /// A headset with a pushed-file cache is sent only what it lacks: all of
    /// a first push, none of a repeat (it installs its own copies), one file
    /// after an edit; a runtime without manifests gets everything; and an
    /// upload that is not the bytes its manifest named is not kept.
    #[test]
    fn a_push_sends_only_what_the_headset_lacks() {
        let _guard = ASSET_TEST.lock().unwrap();
        use functor_runtime_common::debug_protocol::{encode_project_asset, DebugRequest};
        use functor_runtime_common::push_cache;
        let store = tempfile::tempdir().unwrap();
        push_cache::install(&store.path().join("push"), 1 << 20);
        let (bound, rx) = functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)).unwrap();
        let (staged, batches) = std::sync::mpsc::channel();
        let (got, installed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for request in rx {
                match request {
                    DebugRequest::ReloadAsset(asset, _, response) => {
                        let _ = got.send(asset.path);
                        let _ = response.send(Ok("reloaded".into()));
                    }
                    DebugRequest::StageAssets(assets, response) => {
                        staged.send(assets).unwrap();
                        let _ = response.send(Ok("staged".into()));
                    }
                    DebugRequest::SyncAssets(_, _, response) => {
                        let _ = response.send(Ok("synced".into()));
                    }
                    _ => panic!("unexpected request"),
                }
            }
        });
        let addr = bound.to_string();
        let project = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let disk_path = project.path().join(name);
            std::fs::write(&disk_path, bytes).unwrap();
            let modified_ns = std::fs::metadata(&disk_path).unwrap().modified().unwrap();
            let modified_ns = modified_ns.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            super::ProjectAssetFile { locator: name.into(), disk_path, len: bytes.len() as u64, modified_ns }
        };
        let hashes = tempfile::tempdir().unwrap();
        std::env::set_var("FUNCTOR_ASSET_CACHE", hashes.path());
        let files = vec![file("fish.glb", &[7u8; 4096]), file("game.fun", b"let init = 0")];
        let installs = || installed.try_iter().collect::<Vec<String>>();
        // (The only test that reads the process's push in flight.)
        let announced = || {
            functor_runtime_common::debug_http::push_announced()
                .map(|push| (push.files, push.bytes, push.held_bytes, push.from_manifest))
        };

        // A sender's own totals reach the runtime, whole and in parts.
        let big = encode_project_asset("big.bin", &vec![1u8; super::ASSET_PART_BYTES + 9]).unwrap();
        assert_eq!(super::post_asset(&addr, &big, true, "push_files=3&push_bytes=99").unwrap().0, 200);
        assert_eq!(announced(), Some((3, 99, 0, false)));
        let small = encode_project_asset("small.bin", &[1, 2, 3]).unwrap();
        assert_eq!(super::post_asset(&addr, &small, false, "push_files=1&push_bytes=3").unwrap().0, 200);
        assert_eq!(announced(), Some((1, 3, 0, false)));
        assert_eq!(installs(), ["big.bin", "small.bin"]);

        let first = super::sync_project_assets(&addr, &files, None, true, true, None).unwrap();
        assert_eq!((first.files, first.held), (2, 0));
        assert_eq!(first.synced("project"), "synced 2 project file(s) (0.0 MB) to the headset");
        assert_eq!(installs(), ["fish.glb", "game.fun"]);

        push_cache::installed().unwrap().settle();
        // The same project again: nothing crosses, and the headset still
        // installs both from what it holds.
        let again = super::sync_project_assets(&addr, &files, None, true, true, None).unwrap();
        assert_eq!(announced(), None, "a finished push announces nothing");
        assert_eq!((again.files, again.bytes, again.held), (0, 0, 2));
        assert_eq!(again.synced("project"), "synced 0 project file(s) (0.0 MB) to the headset; reused 2");
        assert_eq!(installs(), ["fish.glb", "game.fun"]);

        // One file edited: one file sent.
        let edited = vec![files[0].clone(), file("game.fun", b"let init = 1")];
        let edit = super::sync_project_assets(&addr, &edited, None, true, true, None).unwrap();
        assert_eq!((edit.files, edit.held), (1, 1));

        // A runtime without manifests is sent everything.
        let old = super::sync_project_assets(&addr, &edited, None, true, false, None).unwrap();
        assert_eq!((old.files, old.held), (2, 0));

        // Bytes that are not the ones the manifest named are refused.
        let named = [&edited[0]];
        let wrong = [push_cache::sha256_hex(b"something else")];
        assert_eq!(super::post_push_manifest(&addr, &named, &wrong, "").unwrap(), Some(wrong.to_vec()));
        // The device counted what that push will send; the sender's own count does not replace it.
        assert_eq!(announced(), Some((1, 4096, 0, true)));
        let envelope = encode_project_asset("fish.glb", &[7u8; 4096]).unwrap();
        assert_eq!(super::post_asset(&addr, &envelope, true, "").unwrap().0, 200);
        let cache = push_cache::installed().unwrap();
        cache.settle();
        assert!(cache.get(&wrong[0], 4096).is_none(), "not kept under a hash it does not have");

        // A cold push sends shared content once. B uses it under another
        // path, with its own version of loop.wav. Returning to A sends no bytes.
        let a = [file("loop.wav", b"first"), file("copy.wav", b"first")];
        let mut b = [file("other.wav", b"first"), file("second.wav", b"second")];
        b[1].locator = "loop.wav".into();
        for (id, project, bytes) in [(11, &a, 5), (12, &b, 6), (13, &a, 0)] {
            let result = super::sync_project_assets(&addr, project, None, true, true, Some(id)).unwrap();
            assert_eq!(result.bytes, bytes);
            let batch = batches.try_recv().unwrap();
            assert_eq!(batch.session, id);
            assert_eq!(batch.changed.len(), 2);
            assert_eq!(&**batch.changed["loop.wav"], if id == 12 { &b"second"[..] } else { b"first" });
            cache.settle();
        }
        let legacy = encode_project_asset("old.wav", b"older").unwrap();
        let legacy_part = |offset| {
            let query = format!("upload=8&total={}&offset={offset}", legacy.len());
            let slice = if offset == 0 { &legacy[..14] } else { &legacy[offset..] };
            super::post_asset(&addr, slice, true, &query).unwrap().0
        };
        // A wrong final part consumes the envelope. A new partial may
        // subsequently stall while a legacy sender takes over from boot.
        let partial = |offset, bytes: &[u8]| {
            let query = format!("stage=10&upload=3&total=17&offset={offset}");
            super::post_asset(&addr, bytes, true, &query).unwrap().0
        };
        super::post_push_manifest(&addr, &[&a[0], &a[1]], &[push_cache::sha256_hex(b"other"), push_cache::sha256_hex(b"first")], "?stage=10").unwrap();
        let envelope = encode_project_asset("loop.wav", b"otbad").unwrap();
        assert_eq!(partial(0, &envelope[..14]), 200);
        assert_eq!(cache.progress().unwrap().bytes, 2);
        assert_eq!(partial(14, &envelope[14..]), 409);
        assert!(cache.progress().is_none());
        assert_eq!(partial(0, &envelope[..14]), 200);
        let before = functor_runtime_common::debug_http::asset_bytes_received();
        let active = cache.progress().unwrap();
        assert_eq!(super::post_asset(&addr, b"bad", true, "push_files=1&push_bytes=3").unwrap().0, 400);
        assert_eq!(super::post_asset(&addr, &[255; 4], true, "upload=4&offset=0&total=32").unwrap().0, 400);
        assert_eq!(cache.progress(), Some(active));
        assert_eq!(functor_runtime_common::debug_http::upload_progress().3, Some(active));
        assert_eq!(functor_runtime_common::debug_http::asset_bytes_received(), before);
        let oversized = super::post_asset(&addr, &envelope[..14], true, "stage=10&upload=4&offset=0&total=32").unwrap().0;
        assert_eq!(partial(0, &[255; 4]), 400);
        // Neither a split header nor a retry of a cached sibling may evict loop.wav.
        let split = partial(0, &[255; 2]);
        let duplicate = encode_project_asset("copy.wav", b"first").unwrap();
        let retry = partial(0, &duplicate[..14]);
        let continued = partial(14, b"her");
        assert_eq!((split, retry, continued), (409, 409, 200));
        assert_eq!((oversized, continued), (409, 200));
        assert_eq!(partial(0, &envelope[..14]), 200);
        let retried = cache.progress().unwrap();
        assert_eq!((retried.files, retried.bytes), (1, 5));
        assert_eq!(legacy_part(0), 200);
        assert!(cache.progress().is_none(), "legacy upload hidden by stale progress");
        assert_eq!(partial(14, b"her"), 200);
        assert!(cache.progress().is_none(), "duplicate displaced current transfer");
        assert_eq!(super::post_asset(&addr, &[255; 4], true, "upload=4&offset=0&total=32").unwrap().0, 400);
        assert_eq!(super::post_asset(&addr, &[255; 2], true, "upload=4&offset=0&total=32").unwrap().0, 409);
        assert_eq!(legacy_part(14), 200);
        assert_eq!(legacy_part(0), 200);
        cache.set_running(Some(13));
        let removed = super::sync_project_assets(&addr, &a[..1], Some(&a), true, true, Some(13)).unwrap();
        assert_eq!(removed.bytes, 0);
        let batch = batches.try_recv().unwrap();
        assert!(batch.live && batch.changed.is_empty());
        assert_eq!(batch.paths.len(), 1);

        // Both hosts use the same upload ID, path and size. Finishing one
        // must leave the other host's partial envelope intact.
        let part = |id, data: &[u8], offset| {
            let live = if id == 14 { "&live=1" } else { "" };
            let suffix = format!("?stage={id}{live}");
            if offset == 0 {
                let hash = push_cache::sha256_hex(data);
                super::post_push_manifest(&addr, &[&a[0]], &[hash], &suffix).unwrap();
            }
            let body = encode_project_asset("loop.wav", data).unwrap();
            let query = format!("stage={id}{live}&upload=7&total={}&offset={offset}", body.len());
            let slice = if offset == 0 { &body[..14] } else { &body[offset..] };
            assert_eq!(super::post_asset(&addr, slice, true, &query).unwrap().0, 200);
            if offset != 0 {
                assert_eq!(super::post_asset_manifest(&addr, &["loop.wav"], &suffix).unwrap().0, 200);
                let batch = batches.try_recv().unwrap();
                assert_eq!(batch.session, id);
                assert_eq!(&**batch.changed["loop.wav"], data);
            }
        };
        cache.set_running(Some(14));
        part(14, b"alpha", 0);
        let conflict = super::post_push_manifest(&addr, &[], &[], "?stage=14");
        assert!(conflict.is_err(), "replacement cannot reuse the watcher ID");
        let watcher = cache.progress().unwrap();
        assert_eq!((watcher.total.files, watcher.total.bytes, watcher.bytes), (1, 5, 2));
        part(16, b"abort", 0); // replacement disconnects mid-file
        let abandoned = cache.progress().unwrap();
        part(15, b"bravo", 0);
        let replacement = cache.progress().unwrap();
        assert_ne!(replacement.sequence, abandoned.sequence);
        assert_eq!(replacement.bytes, 2);
        // A delayed first part cannot evict the winning replacement.
        let stale = encode_project_asset("loop.wav", b"abort").unwrap();
        let query = format!("stage=16&upload=7&total={}&offset=0", stale.len());
        assert_eq!(super::post_asset(&addr, &stale[..14], true, &query).unwrap().0, 409);
        part(14, b"alpha", 14);
        assert!(cache.progress().is_none(), "do not revive a stalled replacement");
        let late = format!("stage=15&upload=7&total={}&offset=13", stale.len());
        assert_eq!(super::post_asset(&addr, &stale[13..], true, &late).unwrap().0, 409);
        assert!(cache.progress().is_none(), "a rejected continuation is not progress");
        part(15, b"bravo", 14);
        assert!(cache.progress().is_none());
        drop(batch);
        // Pause A's live manifest on a separate listener. B commits, then C
        // starts uploading before the rest of A's body arrives.
        use std::io::{Read as _, Write as _};
        let (other, _rx) = functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)).unwrap();
        // The listener holds a weak reference from admission until the body
        // is complete. Observe it before crossing the ownership boundary.
        let wait_for_body = |ticket: &std::sync::Weak<()>| {
            let start = std::time::Instant::now();
            while ticket.weak_count() < 2 {
                assert!(start.elapsed().as_secs() < 5);
                std::thread::yield_now();
            }
        };
        let body = br#"{"files":[]}"#;
        // Two listeners for the same watcher. Neither a delayed manifest
        // nor a second queued edit can overtake the current edit.
        let suffix = "?stage=14&live=1";
        let mut older = std::net::TcpStream::connect(other).unwrap();
        write!(older, "POST /push-manifest{suffix} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        older.write_all(&body[..1]).unwrap();
        wait_for_body(&cache.lifetime());
        part(14, b"newer", 0);
        older.write_all(&body[1..]).unwrap();
        let mut response = String::new();
        older.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        part(14, b"newer", 14);
        super::post_push_manifest(&addr, &[], &[], suffix).unwrap();
        assert_eq!(super::post_asset_manifest(&addr, &[], suffix).unwrap().0, 200);
        let queued = batches.try_recv().unwrap();
        assert!(super::post_push_manifest(&other.to_string(), &[], &[], suffix).is_err());
        drop(queued);
        super::post_push_manifest(&other.to_string(), &[], &[], suffix).unwrap();

        let mut delayed = std::net::TcpStream::connect(other).unwrap();
        write!(delayed, "POST /push-manifest?stage=14&live=1 HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        delayed.write_all(&body[..1]).unwrap();
        wait_for_body(&cache.lifetime());
        part(14, b"ended", 0);
        cache.set_running(Some(15));
        assert!(cache.finish(cache.transfer(14), true, vec!["loop.wav".into()]).unwrap_err().contains("stale"));
        part(18, b"fresh", 0);
        delayed.write_all(&body[1..]).unwrap();
        let mut response = String::new();
        delayed.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        part(18, b"fresh", 14);
        // Delay the first part until its session switches from replacement
        // to watcher. It must not displace the watcher's first part.
        let hash = push_cache::sha256_hex(b"abort");
        super::post_push_manifest(&addr, &[&a[0]], &[hash], "?stage=14").unwrap();
        let mut late = std::net::TcpStream::connect(other).unwrap();
        write!(late, "POST /reload-asset?stage=14&upload=7&total={}&offset=0 HTTP/1.1\r\nHost: localhost\r\nContent-Length: 14\r\n\r\n", stale.len()).unwrap();
        late.write_all(&stale[..1]).unwrap();
        wait_for_body(&cache.transfer(14));
        cache.set_running(Some(14));
        // A second replacement transfer cannot turn into a watcher edit.
        assert_eq!(super::post_asset_manifest(&addr, &[], "?stage=14&live=1").unwrap().0, 409);
        part(14, b"alpha", 0);
        late.write_all(&stale[1..14]).unwrap();
        let mut response = String::new();
        late.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        part(14, b"alpha", 14);
        part(17, b"abort", 0);
        assert_eq!(super::post_asset(&addr, &stale, true, "").unwrap().0, 409);
        assert_eq!(super::post_asset_manifest(&addr, &[], "").unwrap().0, 409);
        let mut pending = std::net::TcpStream::connect(other).unwrap();
        write!(pending, "POST /push-manifest?stage=20 HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        pending.write_all(&body[..1]).unwrap();
        wait_for_body(&cache.lifetime());
        cache.set_running(None);
        assert!(cache.progress().is_none());
        pending.write_all(&body[1..]).unwrap();
        let mut response = String::new();
        pending.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        assert_eq!(legacy_part(14), 409);
        // A completed HTTP batch can still be waiting in the shell queue.
        use functor_runtime_common::{asset::AssetCache, device_files::{Candidate, DeviceFiles}};
        let active = DeviceFiles::new(std::sync::Arc::new(AssetCache::new()), None, 0);
        let sync = |id| {
            let suffix = format!("?stage={id}");
            super::post_push_manifest(&addr, &[], &[], &suffix).unwrap();
            assert_eq!(super::post_asset_manifest(&addr, &[], &suffix).unwrap().0, 200);
            batches.try_recv().unwrap()
        };
        let before = functor_runtime_common::debug_http::asset_bytes_received();
        assert_eq!(super::post_asset(&addr, &stale[..14], true, &query).unwrap().0, 409);
        assert!(cache.progress().is_none());
        assert_eq!(functor_runtime_common::debug_http::asset_bytes_received(), before);
        let waiting = sync(19);
        cache.set_running(None);
        assert!(Candidate::new(waiting, &active).is_err());
        // Deliver an older completed batch after the newer sync was acknowledged.
        let ready = Candidate::new(sync(24), &active).unwrap();
        let retry = || ready.start(functor_runtime_common::debug_protocol::ProjectSession {
            id: 24, entry_dir: String::new(),
        });
        let hold = cache.hold_replacements();
        retry().unwrap();
        let contender = "?stage=25";
        super::post_push_manifest(&other.to_string(), &[], &[], contender).unwrap();
        let status = super::post_asset_manifest(&addr, &[], contender).unwrap().0;
        assert_eq!(status, 409);
        drop(hold);
        retry().unwrap();
        let delayed = sync(20);
        assert!(ready.start(functor_runtime_common::debug_protocol::ProjectSession {
            id: 24, entry_dir: String::new(),
        }).is_err());
        // Pause another replacement before 21 takes ownership and 22 starts.
        let mut early = std::net::TcpStream::connect(other).unwrap();
        write!(early, "POST /push-manifest?stage=23 HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        early.write_all(&body[..1]).unwrap();
        wait_for_body(&cache.lifetime());
        let winner = Candidate::new(sync(21), &active).unwrap();
        assert!(Candidate::new(delayed, &active).is_err());
        winner.start(functor_runtime_common::debug_protocol::ProjectSession {
            id: 21, entry_dir: String::new(),
        }).unwrap();
        winner.commit(&active);
        assert_eq!(active.session().unwrap().id, 21);
        part(22, b"later", 0);
        early.write_all(&body[1..]).unwrap();
        let mut response = String::new();
        early.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        part(22, b"later", 14);

        // Legacy requests sent just before the new game took ownership.
        for (route, body) in [
            ("sync-assets", b"[]".as_slice()),
            ("push-manifest", br#"{"files":[]}"#.as_slice()),
            ("reload-asset?upload=17&total=100&offset=0", b"abcd".as_slice()),
        ] {
            let mut pending = std::net::TcpStream::connect(other).unwrap();
            write!(pending, "POST /{route} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            pending.write_all(&body[..1]).unwrap();
            wait_for_body(&cache.lifetime());
            cache.set_running(Some(19));
            cache.set_running(None);
            pending.write_all(&body[1..]).unwrap();
            let mut response = String::new();
            pending.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 409"), "{response}");
            cache.set_running(None);
        }
        let query = format!("stage=17&upload=7&total={}&offset=14", stale.len());
        assert_eq!(super::post_asset(&addr, &stale[14..], true, &query).unwrap().0, 409);
        assert_eq!(super::post_asset(&addr, &stale, true, "").unwrap().0, 200);

        // Hashes are remembered by path, size and modified time.
        let mut known = super::PushHashes::load(super::push_hashes_path());
        assert_eq!(known.of(&files[0]).unwrap(), push_cache::sha256_hex(&[7u8; 4096]));
        assert!(!known.changed, "an unchanged file is not read again");
        let touched = super::ProjectAssetFile { modified_ns: files[0].modified_ns + 1, ..files[0].clone() };
        known.of(&touched).unwrap();
        assert!(known.changed);
        std::env::remove_var("FUNCTOR_ASSET_CACHE");
    }

    #[test]
    fn refresh_rate_arg_is_extracted_in_both_forms_and_validated() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (rate, rest) =
            super::take_refresh_rate_arg(&args(&["--refresh-rate", "120", "--x"])).unwrap();
        assert_eq!((rate, rest), (Some(120.0), args(&["--x"])));
        let (rate, rest) = super::take_refresh_rate_arg(&args(&["--refresh-rate=90"])).unwrap();
        assert_eq!((rate, rest), (Some(90.0), vec![]));
        assert_eq!(super::take_refresh_rate_arg(&[]).unwrap(), (None, vec![]));
        assert!(super::take_refresh_rate_arg(&args(&["--refresh-rate"])).is_err());
        assert!(super::take_refresh_rate_arg(&args(&["--refresh-rate", "fast"])).is_err());
        assert!(super::take_refresh_rate_arg(&args(&["--refresh-rate", "0"])).is_err());
    }

    #[cfg(feature = "web")]
    use super::entry_escapes_project;
    use super::{
        check_push_limits, manifest_mouse_capture, nth_line, project_asset_files, project_files,
        resolve_debug_args, take_push_limit_args, Arc, CursorPolicy, FileProxy, FunctorLangConfig,
        FunctorLangEntries, FunctorLangProject, ProjectAssetFile, PushLimits,
    };
    use std::path::{Path, PathBuf};

    fn resolve(develop: bool, args: &[&str]) -> (Vec<String>, Option<String>) {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        resolve_debug_args(develop, &args)
    }

    #[test]
    fn develop_defaults_to_the_well_known_debug_port() {
        let (args, warning) = resolve(true, &["--hidden"]);
        assert_eq!(
            args,
            ["--hidden", "--debug-port", "8077", "--debug-port-optional"]
        );
        assert_eq!(warning, None);
    }

    #[test]
    fn run_stays_opt_in() {
        assert_eq!(resolve(false, &["--hidden"]).0, ["--hidden"]);
    }

    #[test]
    fn an_explicit_debug_port_wins() {
        assert_eq!(
            resolve(true, &["--debug-port", "9001"]).0,
            ["--debug-port", "9001"]
        );
        assert_eq!(
            resolve(true, &["--debug-port=9001"]).0,
            ["--debug-port=9001"]
        );
    }

    #[test]
    fn no_debug_suppresses_the_default_and_never_reaches_the_runtime() {
        assert_eq!(resolve(true, &["--no-debug", "--hidden"]).0, ["--hidden"]);
        assert_eq!(resolve(false, &["--no-debug"]).0, Vec::<String>::new());
    }

    #[test]
    fn a_user_supplied_debug_port_optional_is_stripped() {
        // The flag is internal to the injected default: forwarded alongside an
        // explicit --debug-port it would silently degrade the fatal-bind
        // contract, so it never survives the CLI in any combination.
        let (args, warning) = resolve(true, &["--debug-port", "9001", "--debug-port-optional"]);
        assert_eq!(args, ["--debug-port", "9001"]);
        assert!(warning.is_some_and(|w| w.contains("--debug-port-optional")));
        let (args, warning) = resolve(true, &["--debug-port-optional"]);
        assert_eq!(
            args,
            ["--debug-port", "8077", "--debug-port-optional"],
            "the DEFAULT still carries the internal flag it injects itself"
        );
        assert!(warning.is_some_and(|w| w.contains("--debug-port-optional")));
    }

    #[test]
    fn a_bind_is_never_widened_implicitly() {
        // The default listener has no auth, so `--debug-bind` (which exists to
        // expose it) must not be handed a port it never asked for.
        for args in [
            vec!["--debug-bind", "0.0.0.0"],
            vec!["--debug-bind=0.0.0.0"],
        ] {
            let (resolved, warning) = resolve(true, &args);
            assert_eq!(resolved, args);
            assert!(warning.is_some_and(|w| w.contains("--debug-bind")));
        }
        // …but an explicit port with a wide bind is still exactly what was asked.
        assert_eq!(
            resolve(true, &["--debug-bind", "0.0.0.0", "--debug-port", "9001"]).0,
            ["--debug-bind", "0.0.0.0", "--debug-port", "9001"]
        );
    }

    #[test]
    fn no_debug_with_an_explicit_port_warns() {
        let (args, warning) = resolve(true, &["--no-debug", "--debug-port", "9001"]);
        assert_eq!(args, ["--debug-port", "9001"]);
        assert!(warning.is_some_and(|w| w.contains("--no-debug ignored")));
    }

    fn single(entry: &str) -> FunctorLangConfig {
        FunctorLangConfig {
            entries: FunctorLangEntries::Single(entry.to_string()),
            mouse_capture: Ok(None),
            cursor: None,
        }
    }

    fn named(pairs: &[(&str, &str)]) -> FunctorLangConfig {
        FunctorLangConfig {
            entries: FunctorLangEntries::Named(
                pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), serde_json::Value::from(*v)))
                    .collect(),
            ),
            mouse_capture: Ok(None),
            cursor: None,
        }
    }

    #[test]
    fn mouse_capture_is_a_top_level_boolean_that_defaults_on_for_games() {
        let defaults = manifest_mouse_capture(&serde_json::json!({
            "language": "functor-lang",
            "entry": "game.fun"
        }))
        .unwrap();
        assert_eq!(defaults, None);

        let enabled = manifest_mouse_capture(&serde_json::json!({
            "mouseCapture": true
        }))
        .unwrap();
        assert_eq!(enabled, Some(true));

        let disabled = manifest_mouse_capture(&serde_json::json!({
            "mouseCapture": false
        }))
        .unwrap();
        assert_eq!(disabled, Some(false));

        assert!(manifest_mouse_capture(&serde_json::json!({
            "mouseCapture": "yes"
        }))
        .unwrap_err()
        .contains("true or false"));
    }

    #[test]
    fn removed_viewer_camera_settings_point_to_mouse_capture() {
        for json in [
            serde_json::json!({ "viewer": { "camera": { "control": "game" } } }),
            serde_json::json!({ "viewer": { "camera": { "control": "orbit" } } }),
            serde_json::json!({ "viewer": { "camera": { "detached": "fps" } } }),
            serde_json::json!({ "viewer": { "debugCamera": "fps" } }),
            serde_json::json!({ "viewer": { "camera": { "controls": "game" } } }),
            serde_json::json!({ "viewer": { "camrea": { "control": "game" } } }),
            serde_json::json!({ "viewer": { "control": "game" } }),
            serde_json::json!({ "viewer": { "camera": "game" } }),
            serde_json::json!({ "viewer": "game" }),
        ] {
            let error = manifest_mouse_capture(&json).unwrap_err();
            assert!(error.contains("was removed"), "{error}");
            assert!(error.contains("mouseCapture"), "{error}");
        }
    }

    #[test]
    fn single_entry_selects_by_default_and_rejects_the_flag() {
        let project = single("game.fun").select(None).unwrap();
        assert_eq!(project.entry, "game.fun");
        assert!(project.mouse_capture);
        assert_eq!(project.cursor, CursorPolicy::Captured);
        let err = single("game.fun").select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("single `entry`"), "{err}");
    }

    #[test]
    fn cursor_policy_is_explicit_and_validated() {
        let visible = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(None),
            cursor: Some(serde_json::Value::from("visible")),
        };
        let visible = visible.select(None).unwrap();
        assert_eq!(visible.cursor, CursorPolicy::Visible);
        assert!(!visible.mouse_capture);

        let invalid = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(None),
            cursor: Some(serde_json::Value::from("free")),
        };
        let err = invalid.select(None).unwrap_err();
        assert!(err.to_string().contains("visible"), "{err}");

        let non_string = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(None),
            cursor: Some(serde_json::Value::Bool(true)),
        };
        assert!(non_string
            .select(None)
            .unwrap_err()
            .to_string()
            .contains("visible"));

        let captured = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(None),
            cursor: Some(serde_json::Value::from("captured")),
        };
        let err = captured.select(None).unwrap_err();
        assert!(err.to_string().contains("was removed"), "{err}");
        assert!(err.to_string().contains("capture is now the default"), "{err}");
    }

    #[test]
    fn named_entries_select_by_name() {
        let config = named(&[("client", "client.fun"), ("server", "server.fun")]);
        assert_eq!(config.select(Some("server")).unwrap().entry, "server.fun");
        assert_eq!(config.select(Some("client")).unwrap().entry, "client.fun");
    }

    #[test]
    fn visible_pointer_and_explicit_mouse_capture_are_mutually_exclusive() {
        let config = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(Some(true)),
            cursor: Some(serde_json::Value::from("visible")),
        };
        let err = config.select(None).unwrap_err();
        assert!(err.to_string().contains("cannot combine"), "{err}");
    }

    #[test]
    fn has_entry_names_only_declared_entries() {
        let config = named(&[("client", "tv.fun"), ("vr", "mr.fun")]);
        assert!(config.has_entry("vr") && config.has_entry("client"));
        assert!(!config.has_entry("server"));
        assert!(!single("game.fun").has_entry("vr"));
    }

    #[test]
    fn mouse_capture_false_is_the_free_pointer_exception() {
        let config = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(Some(false)),
            cursor: None,
        };
        let project = config.select(None).unwrap();
        assert!(!project.mouse_capture);
        assert_eq!(project.cursor, CursorPolicy::Captured);
    }

    #[test]
    fn named_entries_default_to_client_or_the_sole_entry() {
        let config = named(&[("server", "server.fun"), ("client", "client.fun")]);
        assert_eq!(config.select(None).unwrap().entry, "client.fun");
        assert_eq!(
            named(&[("server", "server.fun")])
                .select(None)
                .unwrap()
                .entry,
            "server.fun"
        );
    }

    #[test]
    fn multiple_entries_without_client_need_the_flag() {
        let err = named(&[("alpha", "a.fun"), ("beta", "b.fun")])
            .select(None)
            .unwrap_err();
        assert!(err.to_string().contains("--entry"), "{err}");
        assert!(err.to_string().contains("alpha, beta"), "{err}");
    }

    #[test]
    fn unknown_entry_name_lists_the_available_ones() {
        let err = named(&[("client", "client.fun")])
            .select(Some("sever"))
            .unwrap_err();
        assert!(err.to_string().contains("no entry named `sever`"), "{err}");
        assert!(err.to_string().contains("client"), "{err}");
    }

    fn named_json(pairs: &[(&str, serde_json::Value)]) -> FunctorLangConfig {
        FunctorLangConfig {
            entries: FunctorLangEntries::Named(
                pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ),
            mouse_capture: Ok(None),
            cursor: None,
        }
    }

    #[test]
    fn reverse_ports_are_read_per_role() {
        let config = named_json(&[
            (
                "vr",
                serde_json::json!({ "file": "vr.fun", "reverse": [9000, 9001] }),
            ),
            ("client", serde_json::json!({ "file": "client.fun" })),
        ]);
        assert_eq!(config.select(Some("vr")).unwrap().reverse, [9000, 9001]);
        // Absent (object or string form, or a single `entry`) = none.
        assert!(config.select(Some("client")).unwrap().reverse.is_empty());
        assert!(named(&[("client", "c.fun")])
            .select(None)
            .unwrap()
            .reverse
            .is_empty());
        assert!(single("game.fun").select(None).unwrap().reverse.is_empty());
    }

    #[test]
    fn invalid_reverse_ports_are_refused() {
        for bad in [
            serde_json::json!([0]),
            serde_json::json!([65536]),
            serde_json::json!([-1]),
            serde_json::json!(["9000"]),
            serde_json::json!(9000),
        ] {
            let config = named_json(&[(
                "vr",
                serde_json::json!({ "file": "vr.fun", "reverse": bad }),
            )]);
            let err = config.select(Some("vr")).unwrap_err();
            assert!(
                err.to_string().contains("list of TCP ports (1–65535)"),
                "{bad}: {err}"
            );
        }
        let config = named_json(&[(
            "vr",
            serde_json::json!({ "file": "vr.fun", "reverse": [9000, 9000] }),
        )]);
        let err = config.select(Some("vr")).unwrap_err();
        assert!(err.to_string().contains("port 9000 twice"), "{err}");
        let config = named_json(&[(
            "vr",
            serde_json::json!({ "file": "vr.fun", "reverse": [8123] }),
        )]);
        let err = config.select(Some("vr")).unwrap_err();
        assert!(err.to_string().contains("can't list 8123"), "{err}");
    }

    #[test]
    fn an_object_entry_resolves_file_and_prefix() {
        let config = named_json(&[
            ("client", serde_json::json!("game.fun")),
            (
                "server",
                serde_json::json!({ "file": "game.fun", "prefix": "server" }),
            ),
        ]);
        let client = config.select(Some("client")).unwrap();
        assert_eq!((client.entry.as_str(), client.prefix.as_str()), ("game.fun", ""));
        let server = config.select(Some("server")).unwrap();
        assert_eq!(
            (server.entry.as_str(), server.prefix.as_str()),
            ("game.fun", "server")
        );
    }

    #[test]
    fn an_object_entry_without_prefix_is_unprefixed() {
        let config = named_json(&[("client", serde_json::json!({ "file": "client.fun" }))]);
        let client = config.select(None).unwrap();
        assert_eq!(
            (client.entry.as_str(), client.prefix.as_str()),
            ("client.fun", "")
        );
    }

    #[test]
    fn an_object_entry_without_file_is_refused() {
        let config = named_json(&[("server", serde_json::json!({ "prefix": "server" }))]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("needs a \"file\""), "{err}");
        assert!(err.to_string().contains("server"), "{err}");
    }

    #[test]
    fn a_non_string_prefix_is_refused() {
        let config = named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "prefix": 3 }),
        )]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("must be a string"), "{err}");
    }

    #[test]
    fn a_non_identifier_prefix_is_refused() {
        let config = named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "prefix": "my server" }),
        )]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("valid identifier"), "{err}");
    }

    /// Every shell boots either same-file ROLE now. Native and wasm take it
    /// from a command line / the page's boot config; vr has neither, so the
    /// device push DECLARES it — this pins the query string `run vr` appends
    /// to `/load-project` and `/reload-project` for each form, including the
    /// plain contract's explicit empty prefix (silence would mean "keep the
    /// role already in force", which cannot switch a live session back).
    #[test]
    fn every_role_form_declares_itself_on_the_vr_push() {
        use functor_runtime_common::debug_protocol::{
            encode_entry_role_query, parse_entry_role_query,
        };
        let config = named_json(&[
            (
                "client",
                serde_json::json!({ "file": "game.fun", "module": "Client" }),
            ),
            (
                "legacy",
                serde_json::json!({ "file": "game.fun", "prefix": "legacy" }),
            ),
            ("plain", serde_json::json!("game.fun")),
        ]);
        for (role, expected) in [
            ("client", "?module=Client"),
            ("legacy", "?prefix=legacy"),
            ("plain", "?prefix="),
        ] {
            let declared = config.select(Some(role)).unwrap().entry_role();
            let query = encode_entry_role_query(&declared);
            assert_eq!(query, expected, "`{role}` push query");
            // What the device parses back is the role the CLI resolved.
            assert_eq!(
                parse_entry_role_query(query.trim_start_matches('?')).unwrap(),
                Some(declared),
                "`{role}` round trip"
            );
        }
    }

    #[test]
    fn an_object_entry_resolves_file_and_module() {
        let config = named_json(&[
            ("client", serde_json::json!("game.fun")),
            (
                "server",
                serde_json::json!({ "file": "game.fun", "module": "Server" }),
            ),
        ]);
        let client = config.select(Some("client")).unwrap();
        assert_eq!(
            (client.entry.as_str(), client.module.as_str()),
            ("game.fun", "")
        );
        let server = config.select(Some("server")).unwrap();
        assert_eq!(
            (
                server.entry.as_str(),
                server.module.as_str(),
                server.prefix.as_str(),
                server.role.as_str()
            ),
            ("game.fun", "Server", "", "server")
        );
    }

    /// The two same-file forms name bindings differently, so one role cannot
    /// declare both (the `entry` + `entries` rule, one level down).
    #[test]
    fn a_role_declaring_both_module_and_prefix_is_refused() {
        let config = named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "module": "Server", "prefix": "server" }),
        )]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(
            err.to_string()
                .contains("keep one of \"module\" and \"prefix\""),
            "{err}"
        );
    }

    #[test]
    fn a_non_string_module_is_refused() {
        let config = named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "module": 3 }),
        )]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("must be a string"), "{err}");
    }

    /// An inline module's name is Capitalized (the parser refuses anything
    /// else at the declaration), so the config refuses it too — up front,
    /// instead of as a missing-block error at load.
    #[test]
    fn a_non_module_shaped_name_is_refused() {
        for name in ["server", "my Server"] {
            let config = named_json(&[(
                "server",
                serde_json::json!({ "file": "game.fun", "module": name }),
            )]);
            let err = config.select(Some("server")).unwrap_err();
            assert!(
                err.to_string().contains("Capitalized inline module name"),
                "{err}"
            );
        }
    }

    #[test]
    fn an_unknown_object_key_is_refused() {
        let config = named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "prefx": "server" }),
        )]);
        let err = config.select(Some("server")).unwrap_err();
        assert!(err.to_string().contains("unknown key \"prefx\""), "{err}");
    }

    #[test]
    fn conflicting_entry_and_entries_are_refused() {
        let config = FunctorLangConfig {
            entries: FunctorLangEntries::Conflicting,
            mouse_capture: Ok(None),
            cursor: None,
        };
        let err = config.select(None).unwrap_err();
        assert!(
            err.to_string().contains("both `entry` and `entries`"),
            "{err}"
        );
    }

    #[test]
    fn empty_or_non_string_entries_are_refused() {
        let err = named(&[]).select(None).unwrap_err();
        assert!(err.to_string().contains("non-empty"), "{err}");
        let config = FunctorLangConfig {
            entries: FunctorLangEntries::Named(vec![(
                "client".to_string(),
                serde_json::Value::from(3),
            )]),
            mouse_capture: Ok(None),
            cursor: None,
        };
        let err = config.select(None).unwrap_err();
        assert!(err.to_string().contains("must be a path"), "{err}");
    }

    /// Load a one-file project in a scratch dir — the input `build`'s
    /// contract gate takes.
    fn loaded_project(tag: &str, src: &str) -> (String, functor_lang::project::Project) {
        let root = std::env::temp_dir().join(format!(
            "functor-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("game.fun"), src).unwrap();
        let project = functor_lang::project::load_with_bundled_modules(
            &root.join("game.fun"),
            &std::collections::HashMap::new(),
            &functor_prelude::bundled_modules(),
        )
        .unwrap_or_else(|e| panic!("the scratch project loads: {}", e.message));
        (root.to_string_lossy().into_owned(), project)
    }

    #[test]
    fn shared_modules_update_the_quest_source_payload_on_edit() {
        let (root, _) = loaded_project("shared-push", "let init = 0");
        let root = std::path::PathBuf::from(root);
        let entry = root.join("game.fun");
        std::fs::create_dir(root.join("shared")).unwrap();
        std::fs::write(root.join("functor.json"), r#"{"sources":["shared"]}"#).unwrap();
        for n in [1, 2] {
            let source = format!("let x = {n}");
            std::fs::write(root.join("shared/common.fun"), &source).unwrap();
            let payload = super::read_project_json(&entry, &root).unwrap();
            let files: Vec<(String, String)> = serde_json::from_str(&payload).unwrap();
            assert_eq!(files, [("game.fun".into(), "let init = 0".into()), ("common.fun".into(), source)]);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    const MODULE_ROLE_SRC: &str = "let init = { n: 0.0 }\n\
let tick = (m, dt, tts) => m\n\
let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 5.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n\
module Server {\n\
  let init = { n: 1.0 }\n\
  let tick = (m, dt, tts) => { n: m.n + dt }\n\
  let draw = (m, tts) => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 5.0), \
Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n\
}\n";

    fn module_role(name: &str) -> FunctorLangProject {
        named_json(&[(
            "server",
            serde_json::json!({ "file": "game.fun", "module": name }),
        )])
        .select(Some("server"))
        .unwrap()
    }

    /// A module role's contract is the BLOCK's members: the same file whose
    /// top level satisfies the plain contract also satisfies `Server.*`.
    #[test]
    fn a_module_role_validates_its_blocks_contract() {
        let (_, project) = loaded_project("module-role", MODULE_ROLE_SRC);
        module_role("Server").check_contract(&project).unwrap();
    }

    /// …and a missing binding is reported as the RESOLVED name, so the error
    /// points at the block, not at a top-level `tick` that exists.
    #[test]
    fn a_module_role_names_its_missing_binding() {
        let src = MODULE_ROLE_SRC.replace("let tick = (m, dt, tts) => { n: m.n + dt }\n", "");
        let (_, project) = loaded_project("module-role-missing", &src);
        let err = module_role("Server")
            .check_contract(&project)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Server.tick"), "{err}");
    }

    /// `build`'s typecheck refuses a `pointingAt` that can't be
    /// `(model) => Option.t<string>`, at the top level or in a module role.
    #[test]
    fn pointing_at_must_answer_an_optional_string() {
        let single = FunctorLangConfig {
            entries: FunctorLangEntries::Single("game.fun".to_string()),
            mouse_capture: Ok(None),
            cursor: None,
        }
        .select(None)
        .unwrap();
        let errors = |hook: &str| {
            let src = format!("{}let pointingAt = {hook}\n", MODULE_ROLE_SRC);
            let (_, project) = loaded_project("pointing-at", &src);
            single
                .check(&project)
                .unwrap()
                .into_iter()
                .map(|e| e.message)
                .collect::<Vec<_>>()
        };
        assert!(errors("(m) => Option.Some(\"panel:tasks\")").is_empty());
        assert!(errors("(m) => Option.None").is_empty());
        // Read off the model, the answer's type is unknown until load.
        assert!(errors("(m) => Option.Some(m.n)").is_empty());
        let wrong = errors("(m) => Option.Some(1.0)");
        assert_eq!(
            wrong,
            ["`pointingAt` must be (model) => Option.t<string>, is ('k) => Option.t<float>"],
        );
        assert_eq!(errors("(m) => \"crate\"").len(), 1);
        assert_eq!(errors("(m, x) => Option.None").len(), 1);
        assert_eq!(errors("42.0").len(), 1);
        // A module role's hook is its block's member.
        let src = MODULE_ROLE_SRC.replace(
            "let init = { n: 1.0 }\n",
            "let init = { n: 1.0 }\nlet pointingAt = (m) => Option.Some(1.0)\n",
        );
        let (_, project) = loaded_project("pointing-at-module", &src);
        let errors = module_role("Server").check(&project).unwrap();
        assert!(errors[0].message.contains("`Server.pointingAt` must be"), "{:?}", errors[0].message);
    }

    /// An unknown block name names the role and lists what the file declares.
    #[test]
    fn an_unknown_role_module_lists_the_files_blocks() {
        let (_, project) = loaded_project("module-role-unknown", MODULE_ROLE_SRC);
        let err = module_role("Sever")
            .check_contract(&project)
            .unwrap_err()
            .to_string();
        assert!(err.contains("functor.json entry `server`"), "{err}");
        assert!(err.contains("module Sever"), "{err}");
        assert!(err.contains("it declares: Server"), "{err}");
    }

    #[test]
    fn vr_file_scan_is_recursive_and_skips_ignored_files() {
        let root = std::env::temp_dir().join(format!("functor-vr-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for directory in [
            "models",
            "textures/walls",
            ".cache",
            "dist/web",
            "target/debug",
            "lib/node_modules",
        ] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
        }
        for (path, bytes) in [
            ("models/ship.glb", b"model".as_slice()),
            ("models/ship.bin", b"external buffer"),
            ("models/ship.gltf", b"external model"),
            ("textures/walls/grid.PNG", b"texture"),
            ("theme.ogg", b"audio"),
            ("notes.txt", b"data"),
            (".cache/hidden.png", b"hidden"),
            ("dist/web/stale.glb", b"generated"),
            ("target/debug/out.bin", b"build output"),
            ("lib/node_modules/x.js", b"dependency"),
        ] {
            std::fs::write(root.join(path), bytes).unwrap();
        }

        let scan = project_asset_files(&root, &[]).unwrap();
        let locators: Vec<&str> = scan
            .files
            .iter()
            .map(|asset| asset.locator.as_str())
            .collect();
        assert_eq!(
            locators,
            vec![
                "models/ship.bin",
                "models/ship.glb",
                "notes.txt",
                "textures/walls/grid.PNG",
                "theme.ogg",
            ]
        );
        assert!(scan.escaped.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A file symlink is pushed only when its target stays inside the project.
    #[cfg(unix)]
    #[test]
    fn vr_file_scan_skips_symlinks_out_of_the_project() {
        let base = std::env::temp_dir().join(format!("functor-vr-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (outside, root) = (base.join("outside"), base.join("project"));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(outside.join("secret.bin"), b"secret").unwrap();
        std::fs::write(root.join("data.bin"), b"data").unwrap();
        let link = |target: &Path, name: &str| {
            std::os::unix::fs::symlink(target, root.join(name)).unwrap()
        };
        link(&outside.join("secret.bin"), "out.bin");
        link(&root.join("data.bin"), "in.bin");
        link(&outside, "outdir");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), b"hidden").unwrap();
        link(&root.join(".git/config"), "hidden.txt");
        std::fs::write(root.join("back\\slash.bin"), b"unaskable").unwrap();

        let scan = project_asset_files(&root, &[]).unwrap();
        let locators: Vec<&str> = scan
            .files
            .iter()
            .map(|file| file.locator.as_str())
            .collect();
        assert_eq!(locators, vec!["data.bin", "in.bin"]);
        assert_eq!(scan.escaped, vec!["hidden.txt", "out.bin"]);
        let _ = std::fs::remove_dir_all(base);
    }

    /// `config`'s external folders (from the entry's folder, `./` or not)
    /// and symlinks into them are never pushed. A sibling may declare them.
    #[cfg(unix)]
    #[test]
    fn vr_file_scan_skips_the_folders_config_declares_external() {
        let root = std::env::temp_dir().join(format!("functor-vr-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src/ss2/deep")).unwrap();
        std::fs::write(root.join("src/game.fun"), "let init = 0.0\n").unwrap();
        std::fs::write(
            root.join("src/files.fun"),
            "let config = Config.create() |> Config.external(\"ss2/\", Source.mount(\"ss2\"))\n",
        )
        .unwrap();
        std::fs::write(root.join("src/ss2/deep/a.bin"), b"external").unwrap();
        std::fs::write(root.join("src/data.bin"), b"data").unwrap();
        std::os::unix::fs::symlink(root.join("src/ss2/deep/a.bin"), root.join("alias.bin"))
            .unwrap();
        let wd = root.to_string_lossy().into_owned();
        for entry in ["./src/game.fun", "src/game.fun"] {
            let project = single(entry).select(None).unwrap();
            let externals = project.externals(&wd).unwrap();
            assert_eq!(project.external_dirs(&externals), ["src/ss2/"], "{entry}");
        }
        let scan = project_asset_files(&root, &["src/ss2/".to_string()]).unwrap();
        let locators: Vec<&str> = scan.files.iter().map(|f| f.locator.as_str()).collect();
        assert_eq!(locators, ["src/data.bin", "src/files.fun", "src/game.fun"]);
        assert_eq!(scan.escaped, ["alias.bin"]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// `build wasm` leaves out the folders `config` declares external.
    #[cfg(feature = "web")]
    #[test]
    fn wasm_bundles_leave_out_config_external_folders() {
        let dir = std::env::temp_dir().join(format!("functor-wasm-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ss2")).unwrap();
        std::fs::write(dir.join("ss2/a.bin"), b"external").unwrap();
        std::fs::write(
            dir.join("game.fun"),
            "let config = Config.create() |> Config.external(\"ss2/\", Source.mount(\"ss2\"))\n",
        )
        .unwrap();
        let project = single("game.fun").select(None).unwrap();
        project.export_wasm(&dir.to_string_lossy()).unwrap();
        assert!(dir.join("dist/web/game.fun").is_file());
        assert!(!dir.join("dist/web/ss2").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `config` is read on its own, before anything runs: only it and what it
    /// uses are evaluated, and it may not read files.
    #[test]
    fn config_is_read_alone_and_without_files() {
        let dir = std::env::temp_dir().join(format!("functor-config-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wd = dir.to_string_lossy().into_owned();
        let build = |src: &str| {
            std::fs::write(dir.join("game.fun"), src).unwrap();
            let project = single("game.fun").select(None).unwrap();
            project.build(&wd, false)?;
            project
                .externals(&wd)
                .map(|externals| project.external_dirs(&externals))
        };
        // `heavy` would fail if run (no such file); `config` doesn't use it.
        let ok = build(
            "let prefix = \"ss2/\"\n\
             let heavy = File.bytes(Path.of(\"missing.bin\"))\n\
             let config = Config.create() |> Config.external(prefix, Source.mount(\"ss2\"))\n",
        );
        assert_eq!(ok.unwrap(), ["ss2/"]);
        let err = build(
            "let data = File.bytes(Path.of(\"x.bin\"))\n\
             let config = Config.create() |> Config.external(if Bytes.length(data) > 0.0 then \
\"a/\" else \"b/\", Source.mount(\"ss2\"))\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("`config` can't read files (File.bytes)"),
            "{err}"
        );
        // Nor the launch args: the runtime would read a different `config`.
        let err = build(
            "let config = Config.create() |> Config.external(Launch.args() |> Map.get(\"data\") \
|> Option.defaultValue(\"a/\"), Source.mount(\"ss2\"))\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("`config` can't read launch args (Launch.args)"),
            "{err}"
        );
        let err =
            build("let config = Config.create() |> Config.external(\"x\", Source.mount(\"m\"))\n")
                .unwrap_err()
                .to_string();
        assert!(err.contains("ending in `/`"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The `run vr` file proxy against a real debug server whose runtime is
    /// a headset's `DeviceFiles` (no headset): a miss is fetched from an
    /// external zip mapping and then reads; after an app restart the stored
    /// copy is confirmed rather than resent; another session's requests
    /// aren't answered.
    #[test]
    fn the_file_proxy_serves_a_headsets_misses() {
        use functor_runtime_common::debug_protocol::{DebugRequest, ProjectSession};
        use functor_runtime_common::device_files::DeviceFiles;
        use functor_runtime_common::storage::ProjectReader;

        let root = std::env::temp_dir().join(format!("functor-vr-proxy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("store")).unwrap();
        std::fs::write(root.join("mounts.json"), r#"{"ss2": "game.zip!res/"}"#).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(root.join("game.zip")).unwrap());
        zip.start_file("res/mesh/a.bin", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"mesh").unwrap();
        zip.finish().unwrap();
        let resolver = || {
            let external = functor_runtime_common::runtime_settings::ExternalPrefix {
                prefix: "ss2/".to_string(),
                mount: "ss2".to_string(),
                device: None,
                ignore_case: false,
            };
            let mounts = project_files::Mounts::read(&root.join("mounts.json")).unwrap();
            project_files::Resolver::load(&root, &[external], &mounts).unwrap()
        };

        // A debug server whose runtime answers from `device` (swappable, to
        // restart the app).
        let device = Arc::new(std::sync::Mutex::new(Arc::new(DeviceFiles::new(
            Arc::new(functor_runtime_common::asset::AssetCache::new()),
            Some(root.join("store")),
            1 << 20,
        ))));
        let (bound, rx) = functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)).unwrap();
        let runtime = device.clone();
        std::thread::spawn(move || {
            for request in rx {
                let files = runtime.lock().unwrap().clone();
                match request {
                    DebugRequest::ProjectFileRequests(_, response) => {
                        let _ = response.send(Ok(files.requests()));
                    }
                    DebugRequest::ProjectFileReply(reply, response) => {
                        let _ = response.send(files.accept(reply).map(|(status, _)| status));
                    }
                    _ => panic!("unexpected request"),
                }
            }
        });
        let addr = bound.to_string();
        let mut proxy = FileProxy::new(resolver(), "game.fun", true);
        assert_eq!(proxy.entry_dir, None);
        proxy.session = 11;
        let begin = |files: &DeviceFiles, id| {
            files.begin(Some(ProjectSession {
                id,
                entry_dir: String::new(),
            }))
        };

        let files = device.lock().unwrap().clone();
        begin(&files, 11);
        assert!(files.read("ss2/mesh/a.bin").is_err(), "a miss, queued");
        assert!(proxy.serve(&addr).unwrap(), "fetched: reload");
        assert_eq!(
            files.read("ss2/mesh/a.bin").ok().as_deref(),
            Some(&b"mesh"[..])
        );
        assert!(!proxy.serve(&addr).unwrap(), "nothing left to send");

        // The app restarts; a new `run vr` confirms the stored copy.
        let files = Arc::new(DeviceFiles::new(
            Arc::new(functor_runtime_common::asset::AssetCache::new()),
            Some(root.join("store")),
            1 << 20,
        ));
        *device.lock().unwrap() = files.clone();
        let lost = proxy.serve(&addr).unwrap_err().to_string();
        assert!(lost.contains("restart `functor run vr`"), "{lost}");
        begin(&files, 12);
        assert!(!files.exists("ss2/mesh/a.bin"));
        assert!(!proxy.serve(&addr).unwrap(), "another session's requests");
        proxy.session = 12;
        let have = files.requests().requests[0].have.clone();
        assert!(
            have.is_some_and(|v| v.starts_with("zip:")),
            "offers its stored copy"
        );
        assert!(proxy.serve(&addr).unwrap());
        assert_eq!(
            files.read("ss2/mesh/a.bin").ok().as_deref(),
            Some(&b"mesh"[..])
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// `run vr` data reload against the same headless device: a repacked
    /// mount re-sends only the entry that changed and asks for a reload; a
    /// deleted one is sent as missing; unchanged entries are never re-sent.
    #[test]
    fn the_file_proxy_resends_changed_mounted_files() {
        use functor_runtime_common::debug_protocol::{DebugRequest, ProjectSession};
        use functor_runtime_common::device_files::DeviceFiles;
        use functor_runtime_common::storage::ProjectReader;

        let root = std::env::temp_dir().join(format!("functor-vr-resend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("mounts.json"), r#"{"ss2": "game.zip!res/"}"#).unwrap();
        let archive = root.join("game.zip");
        let pack = |entries: &[(&str, &[u8])], secs: u64| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
            for (name, bytes) in entries {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut zip, bytes).unwrap();
            }
            let file = zip.finish().unwrap();
            let mtime = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
            file.set_modified(mtime).unwrap();
        };
        pack(&[("res/a.bin", b"a1"), ("res/b.bin", b"b1")], 0);
        let external = functor_runtime_common::runtime_settings::ExternalPrefix {
            prefix: "ss2/".to_string(),
            mount: "ss2".to_string(),
            device: None,
            ignore_case: false,
        };
        let mounts = project_files::Mounts::read(&root.join("mounts.json")).unwrap();
        let resolver = project_files::Resolver::load(&root, &[external], &mounts).unwrap();

        // The device, recording which paths the host sent.
        let files = Arc::new(DeviceFiles::new(
            Arc::new(functor_runtime_common::asset::AssetCache::new()),
            None,
            1 << 20,
        ));
        let replies = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (bound, rx) = functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)).unwrap();
        let (runtime, log) = (files.clone(), replies.clone());
        std::thread::spawn(move || {
            for request in rx {
                match request {
                    DebugRequest::ProjectFileRequests(_, response) => {
                        let _ = response.send(Ok(runtime.requests()));
                    }
                    DebugRequest::ProjectFileReply(reply, response) => {
                        log.lock().unwrap().push(reply.path.clone());
                        let _ = response.send(runtime.accept(reply).map(|(status, _)| status));
                    }
                    _ => panic!("unexpected request"),
                }
            }
        });
        let addr = bound.to_string();
        let mut proxy = FileProxy::new(resolver, "game.fun", true);
        proxy.session = 21;
        files.begin(Some(ProjectSession {
            id: 21,
            entry_dir: String::new(),
        }));
        let read = |path: &str| files.read(path).ok().map(|bytes| bytes.to_vec());
        assert!(read("ss2/a.bin").is_none() && read("ss2/b.bin").is_none());
        assert!(proxy.serve(&addr).unwrap());
        assert_eq!(read("ss2/a.bin").as_deref(), Some(&b"a1"[..]));
        replies.lock().unwrap().clear();

        let t = std::time::Instant::now();
        let at = |ms: u64| t + std::time::Duration::from_millis(ms);
        assert!(!proxy.update(&addr, at(0)).unwrap());
        assert!(!proxy.update(&addr, at(200)).unwrap(), "nothing changed");

        // Repacked: a changed, b intact. The first send finds the cable out.
        pack(&[("res/a.bin", b"a2"), ("res/b.bin", b"b1")], 2);
        assert!(!proxy.update(&addr, at(300)).unwrap(), "settling");
        assert!(proxy.update("127.0.0.1:1", at(500)).is_err());
        assert!(
            proxy.update(&addr, at(550)).unwrap(),
            "sent once back: reload"
        );
        assert_eq!(*replies.lock().unwrap(), ["ss2/a.bin"]);
        assert_eq!(read("ss2/a.bin").as_deref(), Some(&b"a2"[..]));
        assert_eq!(read("ss2/b.bin").as_deref(), Some(&b"b1"[..]));

        // a deleted: the headset hears it's gone.
        pack(&[("res/b.bin", b"b1")], 4);
        proxy.update(&addr, at(700)).unwrap();
        assert!(proxy.update(&addr, at(900)).unwrap());
        assert_eq!(*replies.lock().unwrap(), ["ss2/a.bin", "ss2/a.bin"]);
        assert!(read("ss2/a.bin").is_none() && !files.exists("ss2/a.bin"));
        assert!(!proxy.update(&addr, at(1100)).unwrap());

        // A repack in place, caught mid-write: nothing is sent until it's whole.
        let whole = std::fs::read(&archive).unwrap();
        std::fs::write(&archive, &whole[..whole.len() / 2]).unwrap();
        proxy.update(&addr, at(1200)).unwrap();
        assert!(!proxy.update(&addr, at(1400)).unwrap(), "can't tell yet");
        std::fs::write(&archive, &whole).unwrap();
        proxy.update(&addr, at(1500)).unwrap();
        assert!(!proxy.update(&addr, at(1700)).unwrap(), "b intact");
        assert_eq!(replies.lock().unwrap().len(), 2);

        // An unsent change waits out a rewrite rather than sending `missing`.
        pack(&[("res/b.bin", b"b2")], 6);
        proxy.update(&addr, at(1800)).unwrap();
        assert!(proxy.update("127.0.0.1:1", at(2000)).is_err());
        let whole = std::fs::read(&archive).unwrap();
        std::fs::write(&archive, &whole[..whole.len() / 2]).unwrap();
        assert!(!proxy.update(&addr, at(2100)).unwrap(), "held");
        std::fs::write(&archive, &whole).unwrap();
        assert!(proxy.update(&addr, at(2200)).unwrap());
        assert_eq!(read("ss2/b.bin").as_deref(), Some(&b"b2"[..]));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_file_proxy_names_the_entry_folder() {
        let files = || {
            let dir = std::env::temp_dir();
            project_files::Resolver::load(&dir, &[], &project_files::Mounts::default()).unwrap()
        };
        let dir = |entry: &str| FileProxy::new(files(), entry, true).entry_dir;
        assert_eq!(dir("game.fun"), None);
        assert_eq!(dir("./game.fun"), None);
        assert_eq!(dir("src/game.fun"), Some("src".to_string()));
        assert_eq!(dir("./src/v1.2/game.fun"), Some("src/v1.2".to_string()));
        assert_eq!(dir("my src/game.fun"), Some("my src".to_string()));
        let proxy = FileProxy::new(files(), "my src/game.fun", true);
        assert_eq!(
            proxy.load_query(),
            format!("&session={}&dir=my%20src", proxy.session)
        );
    }

    #[test]
    fn vr_push_limits_name_the_file_and_flag() {
        let file = |locator: &str, len: u64| ProjectAssetFile {
            locator: locator.to_string(),
            disk_path: PathBuf::from(locator),
            len,
            modified_ns: 0,
        };
        let limits = PushLimits {
            file: 10,
            total: 15,
        };
        assert!(check_push_limits(&[file("a.bin", 10), file("b.bin", 5)], limits).is_ok());
        let err = check_push_limits(&[file("a.bin", 11)], limits)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("a.bin") && err.contains("--max-file-mb"),
            "{err}"
        );
        let err = check_push_limits(&[file("a.bin", 10), file("b.bin", 6)], limits)
            .unwrap_err()
            .to_string();
        assert!(err.contains("--max-push-mb"), "{err}");

        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (parsed, rest) =
            take_push_limit_args(&args(&["--max-file-mb", "2", "--max-push-mb=3", "--x"])).unwrap();
        assert_eq!((parsed.file, parsed.total), (2 << 20, 3 << 20));
        assert_eq!(rest, args(&["--x"]));
        assert_eq!(take_push_limit_args(&[]).unwrap().0, PushLimits::default());
        assert!(take_push_limit_args(&args(&["--max-file-mb", "0"])).is_err());
        assert!(take_push_limit_args(&args(&["--max-file-mb", "257"])).is_err());
    }

    /// Every shipped example typechecks against the engine prelude — the
    /// game-level half of the `.funi` ↔ implementation sync story: the drift
    /// tests (functor_runtime_common) pin interface ≡ registrations, and this
    /// sweep pins that the interface still describes what real games write.
    /// It runs `build`'s exact gate (prelude-injected load + whole-program
    /// check) minus the manifest/emit side effects, so it needs no fetched
    /// assets, GPU, or network. A prelude signature change that breaks any
    /// example now fails `cargo test` instead of waiting for a manual sweep.
    #[test]
    fn every_shipped_example_typechecks() {
        let examples: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "examples"]
            .iter()
            .collect();
        let mut dirs: Vec<std::path::PathBuf> = std::fs::read_dir(&examples)
            .expect("examples directory")
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|dir| dir.join("functor.json").is_file())
            .collect();
        dirs.sort();
        assert!(
            dirs.len() >= 20,
            "expected the full example set, found {} project dirs — did the \
examples move?",
            dirs.len()
        );

        let mut failures = Vec::new();
        for dir in &dirs {
            let name = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let dir_str = dir.to_string_lossy().into_owned();
            let Some(config) = super::detect(&dir_str) else {
                failures.push(format!("{name}: functor.json did not parse as a project"));
                continue;
            };
            let projects = match config.all() {
                Ok(projects) => projects,
                Err(e) => {
                    failures.push(format!("{name}: {e}"));
                    continue;
                }
            };
            // A multi-entry project typechecks once PER entry: each entry is
            // its own program root over the same sibling modules.
            for project in &projects {
                let label = format!("{name}[{}]", project.entry);
                let entry = match project.entry_path(&dir_str) {
                    Ok(entry) => entry,
                    Err(e) => {
                        failures.push(format!("{label}: {e}"));
                        continue;
                    }
                };
                match functor_lang::project::load_with_bundled_modules(
                    &entry,
                    &std::collections::HashMap::new(),
                    &functor_prelude::bundled_modules(),
                ) {
                    Ok(loaded) => {
                        let diags = match project.check(&loaded) {
                            Ok(diags) => diags,
                            Err(e) => {
                                failures.push(format!("{label}: {e}"));
                                continue;
                            }
                        };
                        for diag in diags {
                            let (file, line, col) = loaded.sources.resolve(diag.span.start);
                            failures.push(format!(
                                "{label}: {}:{line}:{col}: {}",
                                file.path.display(),
                                diag.message
                            ));
                        }
                    }
                    Err(e) => failures.push(format!(
                        "{label}: {}:{}:{}: {}",
                        e.path.display(),
                        e.line,
                        e.col,
                        e.message
                    )),
                }
            }
        }
        assert!(
            failures.is_empty(),
            "shipped examples no longer typecheck against the prelude:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn nth_line_returns_the_1_based_line_without_newline() {
        let src = "one\ntwo\nthree";
        assert_eq!(nth_line(src, 1).as_deref(), Some("one"));
        assert_eq!(nth_line(src, 3).as_deref(), Some("three"));
    }

    #[test]
    fn nth_line_fails_soft_out_of_range() {
        // Line 0 (never valid, 1-based) and past-the-end → None, not a panic.
        assert_eq!(nth_line("only\n", 0), None);
        assert_eq!(nth_line("only\n", 5), None);
        assert_eq!(nth_line("", 1), None);
    }

    #[cfg(feature = "web")]
    #[test]
    fn entries_inside_the_project_are_servable() {
        assert!(!entry_escapes_project("game.fun"));
        assert!(!entry_escapes_project("src/game.fun"));
    }

    #[cfg(feature = "web")]
    #[test]
    fn escaping_entries_are_rejected() {
        assert!(entry_escapes_project("../shared/game.fun"));
        assert!(entry_escapes_project("src/../../game.fun"));
        assert!(entry_escapes_project("/tmp/game.fun"));
    }

    /// The shipped `examples/parts` project, built.
    fn parts_example() -> (super::FunctorLangProject, functor_lang::project::Project) {
        let dir: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "examples", "parts"]
            .iter()
            .collect();
        let dir = dir.to_string_lossy().into_owned();
        let project = super::detect(&dir).unwrap().select(None).unwrap();
        let loaded = project.build(&dir, false).unwrap();
        (project, loaded)
    }

    /// Part examples check their geometry with `expect`s (dimensions, walls,
    /// fits); `verify` only typechecks `game.fun` examples, so run them here.
    #[test]
    fn part_examples_expects_pass() {
        for name in ["bolt", "hardware", "split"] {
            let dir: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "examples", name]
                .iter()
                .collect();
            let dir = dir.to_string_lossy().into_owned();
            let project = super::detect(&dir).unwrap().select(None).unwrap();
            let loaded = project.build(&dir, false).unwrap();
            let run = functor_runtime_common::functor_lang_test::run_expects_in(&loaded)
                .unwrap_or_else(|e| panic!("{name}: {}", e.message));
            assert!(run.total() > 0, "{name}: no expects");
            assert_eq!(run.failed(), 0, "{name}: {} expect(s) failed", run.failed());
        }
    }

    /// Duplicate parts are refused; so are parts that only an STL would weld.
    #[test]
    fn export_rejects_duplicate_parts() {
        let (project, loaded) = parts_example();
        let out =
            std::env::temp_dir().join(format!("functor-export-dup-{}.3mf", std::process::id()));
        let parts = ["plate".to_string(), "plate".to_string()];
        let err = project
            .export(&loaded, &parts, &out)
            .unwrap_err()
            .to_string();
        assert!(err.contains("given twice"), "{err}");
        assert!(!out.exists());
    }

    /// `export` evaluates the entry headlessly and writes `part` as binary
    /// STL — here the shipped parts example, sized from its own header.
    #[test]
    fn export_writes_the_parts_example_as_binary_stl() {
        let (project, loaded) = parts_example();
        let out = std::env::temp_dir().join(format!("functor-export-{}.stl", std::process::id()));
        project
            .export(&loaded, &["part".to_string()], &out)
            .unwrap();
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).ok();
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        assert!(count > 100, "{count} triangles");
        assert_eq!(bytes.len(), 84 + 50 * count);
    }

    /// `.3mf` writes each `--part` as a named part: a zip whose end record
    /// lists the package's six entries.
    #[test]
    fn export_writes_named_parts_as_3mf() {
        let (project, loaded) = parts_example();
        let out = std::env::temp_dir().join(format!("functor-export-{}.3mf", std::process::id()));
        let parts = ["plate".to_string(), "relief".to_string()];
        project.export(&loaded, &parts, &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).ok();
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        let end = bytes.len() - 22;
        assert_eq!(u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]), 6);
    }

    /// The split example's halves and pins each export as a printable part.
    #[test]
    fn export_writes_split_halves_and_pins_as_3mf() {
        let dir: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "examples", "split"]
            .iter()
            .collect();
        let dir = dir.to_string_lossy().into_owned();
        let project = super::detect(&dir).unwrap().select(None).unwrap();
        let loaded = project.build(&dir, false).unwrap();
        let out =
            std::env::temp_dir().join(format!("functor-export-split-{}.3mf", std::process::id()));
        let parts = ["top", "bottom", "pins"].map(String::from);
        project.export(&loaded, &parts, &out).unwrap();
        assert!(std::fs::metadata(&out).unwrap().len() > 1000);
        std::fs::remove_file(&out).ok();
    }

    /// `export --function --params` writes the library evaluator's mesh, byte
    /// for byte; a bad params file writes nothing.
    #[test]
    fn export_function_matches_the_library() {
        use functor_runtime_common::part_eval::{parse_params, Evaluator};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("functor.json"),
            r#"{"language":"functor-lang","entry":"part.fun"}"#,
        )
        .unwrap();
        let entry = dir.path().join("part.fun");
        std::fs::write(
            &entry,
            "let plate = (p) => Solid.box(p.w, p.d, p.h) |> Solid.subtract(Solid.cylinder(4.0, 20.0))\n\
             let part = plate({ w: 40.0, d: 30.0, h: 4.0 })\n",
        )
        .unwrap();
        let json = r#"{"w": 41.5, "d": 30, "h": 6}"#;
        std::fs::write(dir.path().join("p.json"), json).unwrap();
        let dir_str = dir.path().to_string_lossy().into_owned();
        let project = super::detect(&dir_str).unwrap().select(None).unwrap();
        let export = |params: &str, out: &str| {
            let loaded = project.build(&dir_str, false).unwrap();
            let out = dir.path().join(out);
            project
                .export_function(loaded, "plate", &dir.path().join(params), &out)
                .map(|()| std::fs::read(&out).unwrap())
        };

        let mesh = Evaluator::load(&entry)
            .unwrap()
            .evaluate("plate", &parse_params(json).unwrap())
            .unwrap();
        let mut library = Vec::new();
        functor_solid::stl::write_binary(&mesh, &mut library).unwrap();
        assert_eq!(export("p.json", "cli.stl").unwrap(), library);
        let three_mf = export("p.json", "cli.3mf").unwrap();
        assert_eq!(&three_mf[..4], b"PK\x03\x04");

        std::fs::write(dir.path().join("bad.json"), r#"{"w": 41.5, "d": 30}"#).unwrap();
        let err = export("bad.json", "bad.stl").unwrap_err().to_string();
        assert!(err.contains("no field `h`"), "{err}");
        assert!(!dir.path().join("bad.stl").exists());
    }

    /// A `part` that is not a Solid gets a teaching error, and nothing is written.
    #[test]
    fn export_rejects_a_part_that_is_not_a_solid() {
        let dir = std::env::temp_dir().join(format!("functor-export-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("functor.json"),
            r#"{"language":"functor-lang","entry":"part.fun"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("part.fun"),
            "let part = Solid.box(1.0, 1.0, 1.0)\nlet lid = 3.0\n",
        )
        .unwrap();
        let dir_str = dir.to_string_lossy().into_owned();
        let project = super::detect(&dir_str).unwrap().select(None).unwrap();
        let loaded = project.build(&dir_str, false).unwrap();
        let out = dir.join("part.stl");
        let err = project
            .export(&loaded, &["lid".to_string()], &out)
            .unwrap_err()
            .to_string();
        assert!(err.contains("must be a Solid"), "{err}");
        assert!(!out.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
