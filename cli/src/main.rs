use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::time::Instant;
use std::{env, io, process};

mod commands;
mod output;

pub mod util;

use output::{emit, Event};

/// Baked-in CLI version. The release pipeline sets `FUNCTOR_RELEASE_VERSION` at
/// build time to the release tag; every other build (local dev, CI dispatch)
/// falls back to the crate's `0.0.0-dev`, so an unreleased binary says so.
const VERSION: &str = match option_env!("FUNCTOR_RELEASE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Functor — a functional toolkit for building 3D games in Functor Lang.
///
/// Operates on a project directory (a `functor.json` with
/// `"language": "functor-lang"`). Add `--json` to any command for a newline-delimited
/// JSON event stream instead of human text (see `docs/cli-output.md`). Data
/// commands (`inspect`, `docs`) own stdout and expose their own format flags.
#[derive(Parser, Debug)]
#[command(author, version = VERSION, about, long_about = None)]
struct Args {
    /// Project directory (defaults to the current working directory).
    #[arg(short, long, global = true)]
    dir: Option<PathBuf>,

    /// Which named entry to use when functor.json declares an `entries` map
    /// (e.g. `--entry server`; defaults to `client`, or the sole entry, and
    /// for `run vr` / `develop vr` to an entry named `vr` when there is one).
    /// Accepted anywhere on the line — a late `--entry` lands in `run`'s
    /// trailing runner args and is extracted there (see `take_flag_arg`).
    #[arg(long, global = true)]
    entry: Option<String>,

    /// Map a `Source.mount` name to a folder or zip on this machine
    /// (`--mount ss2=~/ss2/sshock2.kpf!data/res/`), over
    /// `~/.config/functor/mounts.json`. Repeatable.
    #[arg(long = "mount", value_name = "NAME=PATH", global = true)]
    mounts: Vec<String>,

    /// Emit newline-delimited JSON (one event per line) instead of human text.
    #[arg(long, global = true)]
    json: bool,

    /// Emit JSON events with a primary span for located diagnostics and errors
    /// on check, test and build. Related spans identify the underlying cause.
    #[arg(long, global = true, value_parser = ["json"])]
    diagnostic_format: Option<String>,

    /// Print only errors and the final status.
    #[arg(long, global = true)]
    quiet: bool,

    /// Disable ANSI color even on an interactive terminal.
    #[arg(long, global = true)]
    no_color: bool,

    /// Use ASCII-only glyphs (auto-detected on a dumb / non-UTF-8 terminal).
    #[arg(long, global = true)]
    ascii: bool,

    /// Show debug/info logs (default: warnings + errors only). `RUST_LOG=<level>`
    /// overrides.
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(ValueEnum, Clone, Debug)]
enum Environment {
    Wasm,
    Native,
    /// A headset running the functor VR runtime APK, attached over adb —
    /// launches the app, pushes the project, and re-pushes on save.
    Vr,
}

#[derive(ValueEnum, Clone, Debug)]
enum DocsFormat {
    Markdown,
    Json,
}

impl From<&DocsFormat> for functor_docgen::OutputFormat {
    fn from(value: &DocsFormat) -> Self {
        match value {
            DocsFormat::Markdown => Self::Markdown,
            DocsFormat::Json => Self::Json,
        }
    }
}

impl Environment {
    fn default(maybe_env: &Option<Environment>) -> Environment {
        maybe_env.clone().unwrap_or(Environment::Native)
    }

    fn as_str(&self) -> &'static str {
        match self {
            Environment::Wasm => "wasm",
            Environment::Native => "native",
            Environment::Vr => "vr",
        }
    }
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Generate the Functor API reference from the embedded sources: the
    /// engine's `.funi` prelude plus the Functor Lang standard library.
    /// Writes Markdown to stdout by default.
    Docs {
        /// Generated representation.
        #[arg(long, value_enum, default_value = "markdown")]
        format: DocsFormat,

        /// Write the generated reference to this path instead of stdout.
        #[arg(short, long, conflicts_with = "check")]
        output: Option<PathBuf>,

        /// Verify that this file matches the generated reference.
        #[arg(long, value_name = "PATH", conflicts_with = "output")]
        check: Option<PathBuf>,
    },
    /// Scaffold a new Functor Lang project from a template (defaults to 3d).
    /// `init --list` prints the templates; with `--json`, as a JSON array.
    Init {
        #[arg(default_value = commands::init::DEFAULT, value_parser = commands::init::parser())]
        template: &'static commands::init::Template,
        /// Print the templates instead of creating a project.
        #[arg(long, conflicts_with = "template")]
        list: bool,
    },
    /// Check types and read permissions for the selected entry without
    /// running game code, updating assets or verifying asset locations.
    Check,
    /// Typecheck the Functor Lang project (the strict build gate — diagnostics are
    /// errors). `build wasm` also exports a self-contained static web bundle
    /// to `dist/web/` (zip it for itch.io, or serve from any static host).
    /// E.g. `functor -d examples/primitives build`.
    Build {
        #[arg(value_enum)]
        environment: Option<Environment>,
    },
    /// Typecheck, then run all inline `expect` tests headlessly. Without
    /// --play, also run the project's replays/*.json in filename order
    /// against the selected entry. Any failure exits non-zero.
    Test {
        /// Then play the game headlessly with random input (the keys and
        /// mouse it reads), missing saves, delayed preloads, worker failures,
        /// connection refusals and faulty HTTP responses. Stop when an invariant
        /// fails or an entry point raises an error. Print the shortest input found that
        /// causes the failure and write a GIF of the steps up to it. The same games are played every time.
        #[arg(long)]
        play: bool,
        /// Games to play, of 30 seconds each.
        #[arg(long, default_value_t = 20, requires = "play", value_parser = clap::value_parser!(u64).range(1..))]
        games: u64,
        /// Play the input in this file, which a failure wrote, instead of
        /// random input: does it still fail?
        #[arg(long, value_name = "FILE", requires = "play", conflicts_with = "games")]
        replay: Option<PathBuf>,
        /// Save PNG and GIF views of failing inline expects that call Debug.view.
        /// Requires a graphics display. Paths are relative to the calling directory.
        #[arg(long, value_name = "DIR", conflicts_with = "play")]
        media: Option<PathBuf>,
        /// Only draw the replay's failure, to this path plus `.gif` and
        /// `.png`: how a failure's GIF is made, in a process of its own.
        #[arg(long, hide = true, requires = "replay")]
        gif: Option<PathBuf>,
    },
    /// Fuzz time travel headlessly (no GPU): seeded random play, pause,
    /// step, seek, rewind, in-memory hot reload and replay over the entry,
    /// checking after every op that model, physics, clock and every recorder
    /// participant agree and that a seek restores what the frame recorded.
    /// Input is what the game reads (keys it names, mouse, XR sticks). A
    /// failure prints its shrunk ops and a `--replay` command, and exits
    /// non-zero. Never writes project files. E.g. `functor -d examples/physics fuzz`.
    Fuzz {
        /// Seeds to run (1..=N).
        #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u64).range(1..))]
        seeds: u64,
        /// Ops per seed.
        #[arg(long, default_value_t = 100)]
        ops: usize,
        /// Run only this seed.
        #[arg(long, conflicts_with_all = ["replay", "seeds"])]
        seed: Option<u64>,
        /// Run exactly these ops (a failure's printed repro) instead of seeds.
        #[arg(long, value_name = "OPS")]
        replay: Option<String>,
    },
    /// Print each top-level definition's inferred `impure[…]` read classes
    /// (report only: the runtime's read tracking is the authority), with the
    /// path to each built-in. E.g. `functor -d examples/lightmap-bake reads`.
    Reads,
    /// Export the project's printable part headlessly (no GPU): the entry's
    /// `let part = …` Solid, in millimetres. `.stl` writes one mesh; `.3mf`
    /// writes each `--part` as a named part on its own filament, in order, so
    /// a multi-colour print opens ready to slice. E.g.
    /// `functor -d examples/bookmark export -o bookmark.3mf --part base --part relief`.
    /// `--views sheet.png` instead renders the parts' 8-view review sheet
    /// (`PartViews.sheet`) in a hidden window: every top-level Solid, or the
    /// `--part`s given. Needs a GPU. `--html viewer.html` writes the same
    /// parts as one self-contained web page (orbit + the 8 views, sizes and
    /// volumes); its only scripts are pinned three.js CDN builds.
    Export {
        /// The file to write (`.stl` or `.3mf`).
        #[arg(short, long, required_unless_present_any = ["views", "html"])]
        output: Option<PathBuf>,

        /// A top-level Solid binding to export; repeat for several parts
        /// (default `part`).
        #[arg(long = "part")]
        parts: Vec<String>,

        /// A part function `(params) => Solid` to export instead, called with
        /// `--params`. E.g. `export --function plate --params p.json -o p.stl`.
        #[arg(long, value_name = "NAME", requires = "params", conflicts_with_all = ["parts", "views", "html", "model"])]
        function: Option<String>,

        /// With `--function`: its params record, a JSON object of numbers (mm).
        #[arg(long, value_name = "FILE", requires = "function")]
        params: Option<PathBuf>,

        /// Write the 8-view sheet as this `.png` (2304x2304: 720 px views).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["output", "model"])]
        views: Option<PathBuf>,

        /// Write a self-contained HTML viewer of the parts to this `.html`.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["output", "model", "views"])]
        html: Option<PathBuf>,

        /// Export a glTF model (`.glb`) as a printable solid instead — no
        /// project needed. E.g. `functor export --model fox.glb --height 60 -o fox.stl`.
        #[arg(long, value_name = "FILE", conflicts_with = "parts")]
        model: Option<PathBuf>,

        /// With `--model`: the printed height in mm.
        #[arg(long, default_value_t = 80.0, requires = "model")]
        height: f64,

        /// With `--model`: nozzle width in mm; thinner features are thickened to it.
        #[arg(long, default_value_t = 0.4, requires = "model")]
        nozzle: f64,

        /// With `--model`: remesh voxel size in mm (default: half the nozzle,
        /// coarser if the model is too large for that).
        #[arg(long, requires = "model")]
        voxel: Option<f64>,

        /// With `--model`: pose skinned meshes at `[ANIMATION@]SECONDS`
        /// (animation by name or index; the first when omitted).
        #[arg(long, requires = "model")]
        pose: Option<String>,

        /// With `--model`: decimate, moving the surface at most this many mm
        /// (far fewer triangles). Off by default: only coplanar triangles are
        /// merged, which never changes the shape. Decimated meshes slice fine
        /// but may self-intersect in thin regions.
        #[arg(long, value_name = "MM", requires = "model")]
        simplify: Option<f64>,
    },
    /// Bake lightmaps headlessly (no GPU): evaluates the project's top-level
    /// `let bakes : List<Lightmap.bakeJob>`, unwraps each mesh, lights it
    /// (direct light, shadows, ambient occlusion, bounced light) and writes
    /// `<name>.png` and `<name>.mesh.bin`. The same flags give the same bytes,
    /// and a job whose files already hold its bake is skipped.
    /// E.g. `functor -d examples/lightmap-bake bake room`.
    Bake {
        /// The jobs to bake, by name (default: all).
        #[arg(value_name = "JOB")]
        jobs: Vec<String>,

        /// The folder to write (default: `baked/` beside the entry file).
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Lightmap resolution, the same on every surface.
        #[arg(long, default_value_t = 16.0)]
        texels_per_meter: f64,

        /// Ambient-occlusion rays per texel (0: ambient light unoccluded).
        #[arg(long, default_value_t = 64)]
        ao_samples: u32,

        /// How far occlusion rays look for geometry, in world units.
        #[arg(long, default_value_t = 1.0)]
        ao_distance: f32,

        /// Times light bounces off lit surfaces (0: direct light only).
        #[arg(long, default_value_t = 1)]
        bounces: u32,

        /// Rays per texel per bounce.
        #[arg(long, default_value_t = 32)]
        gi_samples: u32,

        /// The sampling seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,

        /// The largest lightmap side: a power of two up to 4096.
        #[arg(long, default_value_t = 2048)]
        max_size: u32,
    },
    /// Run the game (default `native`, an OpenGL window; `wasm` serves a dev
    /// server; `vr` runs it on an adb-attached headset, re-pushing on save).
    /// E.g. `functor -d examples/primitives run native`.
    Run {
        #[arg(value_enum)]
        environment: Option<Environment>,

        /// Extra arguments forwarded to the in-process desktop runtime (native
        /// only). E.g. `run native --fixed-time 2 --capture-frame f.png`. A
        /// leading `--` is also accepted. `--arg key=value` (repeatable) is
        /// what the game reads with `Launch.args()`. On wasm these are ignored except
        /// `--no-open`, which keeps the dev server but skips launching the browser.
        /// On vr only `--refresh-rate <hz>` (the headset display rate to request,
        /// one it offers, e.g. 90 or 120) and the push caps `--max-file-mb <n>`
        /// (default 64) and `--max-push-mb <n>` (default 512) are used.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        runner_args: Vec<String>,
    },
    /// Run with hot-reload (same as `run`; Functor Lang reloads on save). On
    /// native it also serves the debug runtime on http://127.0.0.1:8077 so an
    /// agent or script can attach (docs/debug-runtime.md, docs/mcp.md) without
    /// being told a port (`--no-debug` to skip; wasm serves pages, not the
    /// control port). E.g. `functor -d examples/lighting develop native`.
    #[command(visible_alias = "dev")]
    Develop {
        #[arg(value_enum)]
        environment: Option<Environment>,

        /// Start no debug server at all (skip the default port). Accepted
        /// before or after the environment.
        #[arg(long)]
        no_debug: bool,

        /// Extra arguments forwarded to the in-process desktop runtime (native
        /// only). E.g. `develop native --debug-port 9001` to override the
        /// default debug port, or `--no-debug` to start no debug server at
        /// all. A leading `--` is also accepted. `--arg key=value`
        /// (repeatable) is what the game reads with `Launch.args()`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        runner_args: Vec<String>,
    },
    /// Serve the debug runtime as MCP (Model Context Protocol) tools over
    /// stdio (or loopback HTTP with `--http`), so a coding agent can launch, observe, and drive Functor games
    /// through the standard interface (see `docs/mcp.md`). Register it with
    /// `claude mcp add functor -- functor mcp`. Each game names its own
    /// directory when it is launched, so the global `-d` flag is ignored.
    Mcp {
        /// Serve over streamable HTTP at `http://127.0.0.1:<PORT>/mcp` instead
        /// of stdio (`0` = any free port; the URL is printed on stderr).
        /// Requires a bearer token in `FUNCTOR_MCP_TOKEN`.
        #[arg(long, value_name = "PORT")]
        http: Option<u16>,

        /// Register an already-running debug runtime (e.g.
        /// `http://127.0.0.1:8077`) as an attached session at startup.
        /// One not answering yet keeps its session, checked on first use.
        /// Repeatable.
        #[arg(long, value_name = "URL")]
        attach: Vec<String>,

        /// Leave out `run_game_code_unsafe` (arbitrary Node.js code) and
        /// `node_runtime`, and refuse calls to them, for a host that sandboxes its agent.
        #[arg(long)]
        no_unsafe_code: bool,

        /// Add the view tools (`show_view`, `present`), forwarding to the
        /// embedding app at this loopback URL with the secret in
        /// `FUNCTOR_MCP_APP_TOKEN`.
        #[arg(long, value_name = "URL", requires = "http")]
        app_url: Option<String>,

        /// Serve a review's tools instead: read-only ones, `task_change`
        /// returning this file (the change to present), and `report`
        /// forwarding to `--app-url`. No game can be attached.
        #[arg(long, value_name = "BRIEF", requires = "app_url", conflicts_with = "attach")]
        review: Option<std::path::PathBuf>,
    },

    /// Time each `.fun` function of a running game over its next frames, through
    /// its debug server: calls, and the time in it alone and with what it called,
    /// per frame. E.g. `functor profile` for a `functor develop` session,
    /// `functor profile 127.0.0.1:8123` for one `run vr` started on a headset.
    /// `--json` prints the whole answer.
    Profile {
        /// The game's debug server, host:port.
        #[arg(default_value = "127.0.0.1:8077")]
        addr: String,

        /// How many frames to record, up to 600.
        #[arg(long, default_value_t = functor_runtime_common::function_profile::DEFAULT_FRAMES)]
        frames: u32,

        /// How many functions to list.
        #[arg(long, default_value_t = 30)]
        top: usize,

        /// Most time in the function alone first, or with what it called.
        #[arg(long, value_enum, default_value = "self")]
        sort: commands::profile::Sort,
    },
    /// Connect a coding agent to the game in a browser tab: `code` is on the
    /// line the site's sandbox gives you. Prints how the agent reads, changes
    /// and plays that game, then serves until stopped.
    Connect {
        code: commands::connect::Pair,
        /// The site the tab is on, when developing it.
        #[arg(long, value_name = "ORIGIN", default_value = "https://functor.games")]
        origin: String,
    },
    /// Open the desktop app (preview) on the project, with this `functor` for
    /// its game sessions: in this process when built with the app (`npm run
    /// build:cli` on macOS), else the `functor-app` next to this `functor`,
    /// `FUNCTOR_APP_BIN`, or on PATH. Arguments after `--` go to the app
    /// (e.g. `functor app -- --headless`).
    App {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        app_args: Vec<String>,
    },
    /// Print what this CLI offers the desktop app, as JSON (`app_protocol`,
    /// `version`, `debug_protocol`): the app's check before it runs it.
    #[command(hide = true)]
    AppCompat,
    /// Inspect assets headlessly (no GPU/GL context).
    Inspect {
        #[command(subcommand)]
        target: InspectTarget,
    },
    /// Generate the typed asset manifest: scans the project dir's models
    /// (`*.glb`/`*.gltf`), textures (`*.png`/`*.jpg`/`*.jpeg`/`*.hdr`), and
    /// sounds (`*.wav`/`*.ogg`/`*.mp3`) and writes `assets.fun` (module
    /// `Assets`) — one branded constant per asset (`Scene.model(Assets.xbot)`)
    /// plus `<name>Clips` and `<name>Joints` records per model, so
    /// `Anim.clip(Assets.xbotClips.walk.name, tts)` and
    /// `Anim.rotate(Assets.xbotJoints.mixamorig_Head, ...)` can't silently
    /// drift from the asset. Check the generated file in; `run`/`build`
    /// refresh it automatically when assets are added or change
    /// (removals/renames need a rerun). E.g.
    /// `functor -d examples/animation import`.
    Import,
    /// Push the game's Functor Lang source to a running runtime over the network
    /// (POST /reload-source on its debug server) — the remote develop loop.
    /// The runtime can be on another machine or device; reloads preserve the
    /// model. Functor Lang projects only.
    Push {
        /// The runtime's debug server, host:port. Start it with
        /// `--debug-port <PORT>` (plus `--debug-bind 0.0.0.0` when remote).
        addr: String,

        /// Keep watching the entry file and re-push on every save,
        /// instead of pushing once and exiting.
        #[arg(long)]
        watch: bool,
    },
}

#[derive(Subcommand, Debug)]
enum InspectTarget {
    /// Load a glTF/glb model and print a CPU-side text report.
    Model {
        /// Path to the .glb / .gltf file.
        #[arg()]
        path: String,

        /// Sample the skinned AABB at this time (seconds) for animated models.
        #[arg(long)]
        time: Option<f32>,

        /// Animation to sample for the skinned AABB, by name or index. Defaults
        /// to the first animation. Implies sampling even without --time (at t=0).
        #[arg(long)]
        animation: Option<String>,

        /// Output format for the report.
        #[arg(long, value_enum, default_value_t = commands::inspect::OutputFormat::Text)]
        format: commands::inspect::OutputFormat,
    },
}

fn main() -> process::ExitCode {
    let started = Instant::now();
    // No subcommand opens the desktop app when it is installed; else clap's help.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let args = match Args::try_parse_from(&argv) {
        Ok(args) => args,
        // A nested command missing its own subcommand (`functor inspect`)
        // does not parse with `app` added either: its own help stands.
        Err(e) if no_subcommand(&e) && commands::app::installed() => {
            Args::try_parse_from(argv.into_iter().chain(["app".into()]))
                .unwrap_or_else(|_| e.exit())
        }
        Err(e) => e.exit(),
    };
    if let Err(message) = validate_args(&args) {
        eprintln!("error: {message}");
        process::exit(2);
    }
    // A handshake: its JSON line is all of stdout.
    if let Command::AppCompat = &args.command {
        println!("{}", commands::app::compat_json(VERSION));
        return process::ExitCode::SUCCESS;
    }
    // The app in-process: before any runtime or thread exists, as it owns
    // the main thread (its window) and starts its own runtime.
    #[cfg(feature = "app")]
    if let Command::App { app_args } = &args.command {
        return match commands::app::run_in_process(args.dir.as_deref(), app_args) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("error: {error}");
                process::ExitCode::FAILURE
            }
        };
    }
    // What `#[tokio::main]` on an `io::Result` main did, for everything else.
    //
    // Must stay the default MULTI-THREAD runtime: `run native` drives the desktop
    // runtime's GLFW loop in-process by BLOCKING this (main-thread) `block_on`
    // future, while the debug server / HTTP / WebSocket work runs on `tokio::spawn`
    // worker threads. A `current_thread` flavor would starve those tasks while the
    // GL loop blocks (headless `--debug-port` would hang). See
    // `functor_runtime_desktop::run`.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed building the Runtime");
    let result = runtime.block_on(run_command(args, started));
    drop(runtime);
    match result {
        Ok(()) => process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:?}");
            process::ExitCode::FAILURE
        }
    }
}

/// Every command but the handshake and the in-process app, on the runtime.
async fn run_command(args: Args, started: Instant) -> tokio::io::Result<()> {
    // `mcp` owns stdout: it speaks JSON-RPC there. It therefore dispatches
    // BEFORE the output stream is initialized — a single event line (or a live
    // region's ANSI) written to that stdout would corrupt the protocol. It also
    // ignores `-d`, since each launched game names its own directory.
    if let Command::Mcp {
        http,
        attach,
        no_unsafe_code,
        app_url,
        review,
    } = &args.command
    {
        let (app_url, review) = (app_url.as_deref(), review.clone());
        let serve = commands::mcp::execute(*http, attach, *no_unsafe_code, app_url, review);
        return finish_inspect(serve.await);
    }
    // `connect` prints its guide plainly, for the agent to read.
    if let Command::Connect { code, origin } = &args.command {
        return finish_inspect(commands::connect::execute(code.clone(), origin.clone()).await);
    }
    // `app` hands the terminal to another process: no output stream here.
    if let Command::App { app_args } = &args.command {
        return finish_inspect(Err(commands::app::execute(
            args.dir.as_deref(),
            app_args,
        )));
    }

    output::init(
        args.json,
        args.diagnostic_format.is_some(),
        args.quiet,
        args.no_color,
        args.ascii,
        args.verbose,
    );

    // When the live (ink-style) renderer is up, a Ctrl-C would otherwise kill
    // the process mid-draw and leave the sticky live region stranded on screen.
    // Arm a handler that wipes it and restores the terminal first. Only the live
    // path is affected — the plain/json signal behavior is unchanged.
    if output::live_active() {
        tokio::spawn(async {
            if tokio::signal::ctrl_c().await.is_ok() {
                output::cleanup();
                process::exit(130);
            }
        });
    }

    // `inspect` is a DATA command: it prints a report (its own `--format
    // text|json` is its dual mode) to stdout, so it bypasses the event stream
    // to keep that stdout payload pure. It also runs before functor.json
    // validation, since it operates on an arbitrary asset path.
    if let Command::Inspect { target } = &args.command {
        let res = match target {
            InspectTarget::Model {
                path,
                time,
                animation,
                format,
            } => {
                commands::inspect::execute_model(path, *time, animation.as_deref(), format.clone())
                    .await
            }
        };
        return finish_inspect(res);
    }
    // Data too, from a running game rather than a project.
    if let Command::Profile { addr, frames, top, sort } = &args.command {
        return finish_inspect(commands::profile::execute(addr, *frames, *top, *sort, args.json));
    }
    if let Command::Docs {
        format,
        output,
        check,
    } = &args.command
    {
        let res = commands::docs::execute(
            functor_docgen::OutputFormat::from(format),
            output.as_deref(),
            check.as_deref(),
        );
        return finish_inspect(res);
    }

    // `init --list` is a data command like `docs`: its listing is the payload.
    if let Command::Init { list: true, .. } = &args.command {
        print!("{}", commands::init::list(args.json));
        return Ok(());
    }

    finish(run(&args).await, started)
}

fn validate_args(args: &Args) -> Result<(), &'static str> {
    if args.diagnostic_format.is_some()
        && !matches!(args.command, Command::Check | Command::Test { .. } | Command::Build { .. })
    {
        return Err("`--diagnostic-format` is available on check, test and build");
    }
    if args.json && matches!(&args.command, Command::Docs { .. }) {
        Err(
            "`--json` selects the CLI event stream and is not valid for `docs`; \
use `functor docs --format json`",
        )
    } else {
        Ok(())
    }
}

/// Emit `CommandStarted`, validate the project, dispatch, and return the
/// command's result. All user-facing output flows through [`emit`].
async fn run(args: &Args) -> io::Result<()> {
    let working_directory = get_working_directory(args);
    let working_directory_str = working_directory
        .clone()
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("project directory path is not valid UTF-8"))?;

    emit(Event::CommandStarted {
        command: command_name(&args.command).to_string(),
        project: Some(working_directory_str.clone()),
        env: command_env(&args.command),
    });

    // `init` creates the metadata file, so it is the one project command that
    // must run before functor.json validation.
    if let Command::Init { template, .. } = &args.command {
        commands::init::execute(&working_directory, template)?;
        emit(Event::Info {
            message: format!(
                "initialized {} Functor Lang project in {} ({})",
                template.name,
                working_directory.display(),
                template.file_names().join(", ")
            ),
        });
        return Ok(());
    }

    // `export --model` reads a model file, not a project, so it needs no
    // functor.json.
    if let Command::Export {
        model: Some(model),
        output: Some(output),
        height,
        nozzle,
        voxel,
        pose,
        simplify,
        ..
    } = &args.command
    {
        return commands::model_export::execute(&commands::model_export::ModelExport {
            model,
            output,
            height: *height,
            nozzle: *nozzle,
            voxel: *voxel,
            pose: pose.as_deref(),
            simplify: *simplify,
        });
    }

    validate_metadata_path(&working_directory)?;

    // `import` is language-independent codegen over the project's model files
    // (headless, like `inspect`), so it dispatches before language routing.
    if let Command::Import = &args.command {
        return commands::import::execute(&working_directory);
    }

    // An Functor Lang project (functor.json: `"language": "functor-lang"`) routes build/run/
    // develop/push to the interpreter — no Fable, no cargo, hot reload built
    // in. Only those are language-routed; Init was handled above.
    let is_routed = matches!(
        &args.command,
        Command::Check
            | Command::Build { .. }
            | Command::Test { .. }
            | Command::Fuzz { .. }
            | Command::Reads
            | Command::Export { .. }
            | Command::Bake { .. }
            | Command::Run { .. }
            | Command::Develop { .. }
            | Command::Push { .. }
    );
    if let Some(config) =
        commands::functor_lang_project::detect(&working_directory_str).filter(|_| is_routed)
    {
        // `--entry` is a global flag, but `run`/`develop` capture everything
        // after the environment positional into runner_args verbatim
        // (trailing_var_arg) — including a late `--entry server`. Honor it
        // here rather than forwarding it to the runtime's clap, which would
        // reject it with a confusing runtime-level error.
        let (trailing_entry, mut runner_args) = match &args.command {
            Command::Run { runner_args, .. } | Command::Develop { runner_args, .. } => {
                take_flag_arg(runner_args, "--entry")?
            }
            _ => (None, Vec::new()),
        };
        // `develop --no-debug` (before the environment) and `develop native
        // --no-debug` (captured into runner_args) mean the same thing: fold the
        // flag form into the args the runner-arg resolution already handles.
        if matches!(&args.command, Command::Develop { no_debug: true, .. })
            && !runner_args.iter().any(|arg| arg == "--no-debug")
        {
            runner_args.push("--no-debug".to_string());
        }
        // `--mount` after the environment lands in runner_args too.
        let (trailing_mounts, runner_args) = take_flag_args(&runner_args, "--mount")?;
        // `run vr` / `develop vr` without `--entry` run an entry named `vr`
        // when there is one, so a project with a desktop `client` and a
        // headset view needs no flag.
        let vr_default = matches!(
            &args.command,
            Command::Run { environment: Some(Environment::Vr), .. }
                | Command::Develop { environment: Some(Environment::Vr), .. }
                | Command::Build { environment: Some(Environment::Vr) }
        ) && config.has_entry("vr");
        let requested = args
            .entry
            .as_deref()
            .or(trailing_entry.as_deref())
            .or(vr_default.then_some("vr"));
        let mut project = config.select(requested)?;
        project.mounts = [args.mounts.clone(), trailing_mounts].concat();
        return match &args.command {
            Command::Docs { .. }
            | Command::Init { .. }
            | Command::Inspect { .. }
            | Command::Profile { .. }
            | Command::Mcp { .. }
            | Command::Connect { .. }
            | Command::App { .. }
            | Command::AppCompat
            | Command::Import => {
                unreachable!("is_routed excludes")
            }
            Command::Check => project.check_only(&working_directory_str),
            // The typecheck gate runs first so an `expect` failure is
            // unambiguously a RUNTIME failure, never a type error in disguise.
            Command::Test { play, games, replay, gif, media } => {
                // Playing, like fuzzing, never writes the project or goes online.
                let loaded = match play {
                    true => project.build_without_refresh(&working_directory_str, false)?,
                    false => project.build(&working_directory_str, false)?,
                };
                // A replay's exit code is about the replay alone.
                if replay.is_none() {
                    project.test(&loaded, &working_directory_str, media.as_deref())?;
                }
                match play {
                    true => commands::play_test::execute(
                        &project,
                        &loaded,
                        &working_directory_str,
                        *games,
                        replay.as_deref(),
                        gif.as_deref(),
                        &project_flags(args, &working_directory_str),
                    ),
                    false => commands::play_test::committed(&project, &loaded, &working_directory_str),
                }
            }
            Command::Fuzz {
                seeds,
                ops,
                seed,
                replay,
            } => {
                // Fuzzing never writes the project, generated manifest included.
                project.build_without_refresh(&working_directory_str, false)?;
                commands::fuzz::execute(
                    &project,
                    &working_directory_str,
                    &commands::fuzz::Options {
                        seeds: *seeds,
                        ops: *ops,
                        seed: *seed,
                        replay: replay.as_deref(),
                        command: repro_command(args, &working_directory_str),
                    },
                )
            }
            Command::Reads => {
                let loaded = project.build(&working_directory_str, false)?;
                let (_, types) = loaded.check_with_types();
                let inferred = functor_lang::reads::infer(&loaded.module, &types);
                print!("{}", functor_lang::reads::report(&loaded, &inferred));
                Ok(())
            }
            Command::Export {
                views: Some(png),
                parts,
                ..
            } => {
                let loaded = project.build(&working_directory_str, false)?;
                project.export_views(&working_directory_str, &loaded, parts, png)
            }
            Command::Export {
                html: Some(html),
                parts,
                ..
            } => {
                let loaded = project.build(&working_directory_str, false)?;
                project.export_html(&working_directory_str, &loaded, parts, html)
            }
            Command::Export {
                output: Some(output),
                function: Some(function),
                params: Some(params),
                ..
            } => {
                let loaded = project.build(&working_directory_str, false)?;
                project.export_function(loaded, function, params, output)
            }
            Command::Export { output, parts, .. } => {
                let loaded = project.build(&working_directory_str, false)?;
                let output = output.as_ref().expect("clap requires -o without --views or --html");
                let default = ["part".to_string()];
                let parts = if parts.is_empty() {
                    &default[..]
                } else {
                    parts
                };
                project.export(&loaded, parts, output)
            }
            Command::Bake {
                jobs,
                output,
                texels_per_meter,
                ao_samples,
                ao_distance,
                bounces,
                gi_samples,
                seed,
                max_size,
            } => {
                let loaded = project.build(&working_directory_str, false)?;
                commands::bake::execute(
                    &loaded,
                    // `File.*` paths are relative to the entry's folder.
                    &output.clone().unwrap_or_else(|| {
                        functor_runtime_common::storage::project_dir().join("baked")
                    }),
                    jobs,
                    &commands::bake::Settings {
                        texels_per_meter: *texels_per_meter,
                        ao_samples: *ao_samples,
                        ao_distance: *ao_distance,
                        bounces: *bounces,
                        gi_samples: *gi_samples,
                        seed: *seed,
                        max_size: *max_size,
                    },
                )
            }
            // `build` is the strict typecheck gate — nothing compiles for
            // either target (native interprets the file; wasm ships it as
            // text). `build wasm` then also writes the static web bundle.
            Command::Build { environment } => {
                // The strict gate validates EVERY declared role, not just the
                // selected one: the sibling-module set is shared, so asset
                // verification runs once (the first role), while each role
                // re-roots the typecheck at its own entry.
                //
                // The contract gate on top of that is scoped to named
                // `entries`: it EVALUATES the role's top-level defs to resolve
                // its — possibly prefixed — entry points
                // (`serverInit`/`serverTick`/… for a `{ "file", "prefix" }`
                // role; see check_contract), which is the feature there. A
                // classic single `entry` keeps the old boundary: `build`
                // typechecks and runs no game code beyond `config` (read for
                // its external prefixes).
                let named = config.is_named();
                let mut roles = config.all()?;
                for (i, role) in roles.iter_mut().enumerate() {
                    role.mounts = project.mounts.clone();
                    let loaded = role.build(&working_directory_str, i == 0)?;
                    if named {
                        role.check_contract(&loaded)?;
                    }
                    // The role `run <environment>` would launch.
                    if let Some(environment) = environment.as_ref().filter(|_| role.role == project.role) {
                        commands::functor_lang_project::warn_unsupported(role, &loaded, environment);
                    }
                }
                match environment {
                    Some(Environment::Wasm) => project.export_wasm(&working_directory_str),
                    _ => Ok(()),
                }
            }
            Command::Run { environment, .. } => {
                let loaded = project.build(&working_directory_str, false)?;
                commands::functor_lang_project::warn_unsupported(&project, &loaded, &Environment::default(environment));
                project
                    .run(
                        &working_directory_str,
                        &Environment::default(environment),
                        &runner_args,
                        false,
                    )
                    .await
            }
            Command::Develop { environment, .. } => {
                let loaded = project.build(&working_directory_str, false)?;
                commands::functor_lang_project::warn_unsupported(&project, &loaded, &Environment::default(environment));
                project
                    .run(
                        &working_directory_str,
                        &Environment::default(environment),
                        &runner_args,
                        true,
                    )
                    .await
            }
            Command::Push { addr, watch } => {
                project.push(&working_directory_str, addr, *watch).await
            }
        };
    }

    match &args.command {
        Command::Init { .. } => unreachable!("init is handled before metadata validation"),
        Command::Docs { .. } => unreachable!("docs is handled before metadata validation"),
        // The F#/Fable pipeline was removed in E3: every Functor project is now
        // Functor Lang (functor.json `"language": "functor-lang"`), routed above. A project that
        // isn't Functor Lang has no build/run/develop/push path.
        Command::Check
        | Command::Build { .. }
        | Command::Test { .. }
        | Command::Fuzz { .. }
        | Command::Reads
        | Command::Export { .. }
        | Command::Bake { .. }
        | Command::Run { .. }
        | Command::Develop { .. } => {
            Err(io::Error::other(
                "not a Functor Lang project: functor.json needs \"language\": \"functor-lang\" \
(the F#/Fable pipeline was removed in E3)",
            ))
        }
        Command::Push { .. } => Err(io::Error::other(
            "push requires a Functor Lang project (functor.json with \"language\": \"functor-lang\")",
        )),
        // Handled earlier (before functor.json validation).
        Command::Inspect { .. } | Command::Profile { .. } => unreachable!(),
        // Handled earlier (before the output stream is initialized).
        Command::Mcp { .. }
        | Command::Connect { .. }
        | Command::App { .. }
        | Command::AppCompat => unreachable!(),
        // Handled earlier (right after functor.json validation).
        Command::Import => unreachable!(),
    }
}

/// Pull `<flag> <value>` / `<flag>=<value>` (e.g. `--entry server`) out of
/// `run`/`develop`'s trailing runner args (clap's trailing_var_arg captures it
/// before a global flag can see it), returning the value and the remaining
/// args to forward. A dangling flag with no value is an error, not a silent
/// default.
pub(crate) fn take_flag_arg(
    runner_args: &[String],
    flag: &str,
) -> io::Result<(Option<String>, Vec<String>)> {
    let (mut found, rest) = take_flag_args(runner_args, flag)?;
    Ok((found.pop(), rest))
}

/// Every `flag <value>` / `flag=<value>` in `runner_args`, in order, and the
/// rest ([`take_flag_arg`] keeps the last).
fn take_flag_args(runner_args: &[String], flag: &str) -> io::Result<(Vec<String>, Vec<String>)> {
    let mut found = Vec::new();
    let mut rest = Vec::with_capacity(runner_args.len());
    let mut iter = runner_args.iter();
    while let Some(arg) = iter.next() {
        if let Some(value) = arg
            .strip_prefix(flag)
            .and_then(|tail| tail.strip_prefix('='))
        {
            found.push(value.to_string());
        } else if arg == flag {
            match iter.next() {
                Some(value) => found.push(value.clone()),
                None => return Err(io::Error::other(format!("{flag} requires a value"))),
            }
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((found, rest))
}

/// Clap's error for a command line that names no subcommand.
fn no_subcommand(e: &clap::Error) -> bool {
    use clap::error::ErrorKind::*;
    matches!(
        e.kind(),
        MissingSubcommand | DisplayHelpOnMissingArgumentOrSubcommand
    )
}

fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Init { .. } => "init",
        Command::Docs { .. } => "docs",
        Command::Check => "check",
        Command::Build { .. } => "build",
        Command::Test { .. } => "test",
        Command::Fuzz { .. } => "fuzz",
        Command::Reads => "reads",
        Command::Export { .. } => "export",
        Command::Bake { .. } => "bake",
        Command::Run { .. } => "run",
        Command::Develop { .. } => "develop",
        Command::Mcp { .. } => "mcp",
        Command::Connect { .. } => "connect",
        Command::App { .. } => "app",
        Command::AppCompat => "app-compat",
        Command::Inspect { .. } => "inspect",
        Command::Import => "import",
        Command::Push { .. } => "push",
        Command::Profile { .. } => "profile",
    }
}

/// `s` as one shell word.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `functor -d DIR [--entry E] [--mount M]…`: the prefix that re-runs this
/// project the same way.
fn repro_command(args: &Args, working_directory: &str) -> String {
    command_line(&project_flags(args, working_directory))
}

/// `functor <flags>` for a shell, each flag's value quoted.
fn command_line(flags: &[(&str, String)]) -> String {
    let flags = flags.iter().map(|(flag, value)| format!(" {flag} {}", quote(value)));
    format!("functor{}", flags.collect::<String>())
}

/// The flags that select this project again, with their values.
fn project_flags(args: &Args, working_directory: &str) -> Vec<(&'static str, String)> {
    let entry = args.entry.iter().map(|entry| ("--entry", entry.clone()));
    let mounts = args.mounts.iter().map(|mount| ("--mount", mount.clone()));
    std::iter::once(("-d", working_directory.to_string())).chain(entry).chain(mounts).collect()
}

fn command_env(command: &Command) -> Option<String> {
    match command {
        Command::Run { environment, .. } | Command::Develop { environment, .. } => {
            Some(Environment::default(environment).as_str().to_string())
        }
        _ => None,
    }
}

/// Terminal handler for the routed commands: emit the final status through the
/// event stream, and exit non-zero on error.
fn finish(res: io::Result<()>, started: Instant) -> tokio::io::Result<()> {
    let duration_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(()) => {
            emit(Event::CommandFinished {
                ok: true,
                duration_ms,
            });
            Ok(())
        }
        Err(error) => {
            let hint = hint_for(&error.to_string());
            emit(Event::fatal(&error, hint));
            emit(Event::CommandFinished {
                ok: false,
                duration_ms,
            });
            process::exit(1);
        }
    }
}

/// An actionable hint for the common, recognizable CLI failures — matched on the
/// (locally-defined) error message. Targeted on purpose: most errors have no
/// useful generic advice, so they get none.
fn hint_for(message: &str) -> Option<String> {
    if message.contains("functor.json not found") {
        Some(
            "point -d at a Functor Lang project directory (one containing a functor.json), \
e.g. `functor -d examples/primitives build`"
                .to_string(),
        )
    } else if message.contains("not a Functor Lang project") {
        Some("add `\"language\": \"functor-lang\"` to the project's functor.json".to_string())
    } else if message.contains("functor-lang entry not found") {
        Some("check the `entry` field in functor.json (defaults to game.fun)".to_string())
    } else {
        None
    }
}

/// Terminal handler for `inspect` — a data command that owns stdout with its
/// report, so it stays off the event stream. Errors go to stderr.
fn finish_inspect(res: io::Result<()>) -> tokio::io::Result<()> {
    match res {
        Ok(()) => Ok(()),
        Err(error) => {
            eprintln!("error: {error}");
            process::exit(1);
        }
    }
}

/// Validate that the project directory has a `functor.json`.
fn validate_metadata_path(working_directory: &PathBuf) -> io::Result<()> {
    if working_directory.join("functor.json").exists() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "functor.json not found in {}",
            working_directory.display()
        )))
    }
}

fn get_working_directory(args: &Args) -> PathBuf {
    args.dir
        .clone()
        .unwrap_or_else(|| env::current_dir().expect("Failed to get current directory"))
}

#[cfg(test)]
mod tests {
    use super::{run, take_flag_arg, validate_args, Args};
    use clap::Parser;
    use std::fs;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn take_entry_arg_extracts_both_forms_and_forwards_the_rest() {
        let (entry, rest) = take_flag_arg(
            &strings(&["--entry", "server", "--fixed-time", "2"]),
            "--entry",
        )
        .unwrap();
        assert_eq!(entry.as_deref(), Some("server"));
        assert_eq!(rest, strings(&["--fixed-time", "2"]));

        let (entry, rest) = take_flag_arg(&strings(&["--entry=server"]), "--entry").unwrap();
        assert_eq!(entry.as_deref(), Some("server"));
        assert!(rest.is_empty());
    }

    #[test]
    fn take_entry_arg_leaves_unrelated_args_alone() {
        let (entry, rest) = take_flag_arg(
            &strings(&["--capture-frame", "f.png", "--entryx"]),
            "--entry",
        )
        .unwrap();
        assert_eq!(entry, None);
        assert_eq!(rest, strings(&["--capture-frame", "f.png", "--entryx"]));
    }

    #[test]
    fn take_entry_arg_rejects_a_dangling_flag() {
        let err = take_flag_arg(&strings(&["--entry"]), "--entry").unwrap_err();
        assert!(err.to_string().contains("requires a value"), "{err}");
    }

    #[test]
    fn docs_rejects_the_global_event_json_flag() {
        let args = Args::try_parse_from(["functor", "--json", "docs"]).unwrap();
        let error = validate_args(&args).unwrap_err();
        assert!(error.contains("docs --format json"), "{error}");
    }

    #[test]
    fn dev_is_an_alias_of_develop() {
        let args = Args::try_parse_from(["functor", "dev", "native", "--no-debug"]).unwrap();
        assert!(matches!(
            args.command,
            crate::Command::Develop { no_debug: true, .. }
        ));
    }

    #[tokio::test]
    async fn init_dispatches_before_metadata_validation_and_defaults_to_3d() {
        let directory =
            std::env::temp_dir().join(format!("functor-init-dispatch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        let args = Args::try_parse_from(["functor", "--dir", directory.to_str().unwrap(), "init"])
            .unwrap();

        let result = run(&args).await;

        assert!(result.is_ok(), "init failed: {result:?}");
        assert!(directory.join("functor.json").is_file());
        assert!(fs::read_to_string(directory.join("game.fun"))
            .unwrap()
            .contains("A small Functor scene"));
        let _ = fs::remove_dir_all(directory);
    }
}
