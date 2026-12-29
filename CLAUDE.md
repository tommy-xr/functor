# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Functor is a functional toolkit for building games in **Functor Lang** — Functor's own interpreted,
F#-inspired game-logic language (roadmap and design: `docs/functor-lang.md`; syntax/semantics source of
truth: the **`functor-lang` skill**, `.claude/skills/functor-lang/`). You write a game as a `.fun`
file. There is **no transpile or compile step for game logic**: the Rust runtime *interprets* the
`.fun` directly, on one of two targets:

- **native** — the desktop runtime (GLFW + OpenGL), now built into the single `functor` binary
  (the desktop crate is a library the CLI drives in-process), loads and runs your `.fun`,
  with hot-reloading on save.
- **wasm** — the web runtime (WebGL2) ships the `.fun` source as text and interprets it in the
  browser.

The same tree-walking interpreter runs everywhere Rust runs. (Functor formerly used F# + Fable →
Rust; that pipeline was deleted in roadmap **E3** — see `docs/functor-lang.md`.)

## Design principles

These shape how features should be built. Weigh changes against them.

1. **Functional-core, imperative shell.** Push as much logic as possible into the pure functional
   core (the Functor Lang game logic: `init`/`update`/`tick`/`draw` are pure functions of `model`). Keep
   side effects (rendering, GLFW/window, file IO, the interpreter/wasm boundary) in the thin
   imperative shell — the Rust runtimes under `runtime/`.
2. **LLM-native.** Functor functionality must be introspectable by LLMs at runtime — favor live
   evaluation, a text-only runtime path, and serializable/inspectable state over opaque binary
   state. When adding runtime capabilities, preserve the ability to drive and observe the game
   without a GPU window.
3. **Simplicity and incrementality.** Prefer small, incremental PRs; use stacked PRs where
   applicable. Recent history (see `git log`) is a series of tightly scoped changes — match that.
4. **Fast inner loop.** Iterating and experimenting must be extremely fast for both humans and
   LLMs. Protect hot-reload, keep build steps minimal, and don't regress dev-loop latency.

## Repository layout

| Path | What it is |
| --- | --- |
| `functor-lang/` | The Functor Lang language crate — parser, IR, interpreter, typechecker (`functor-lang parse`/`ir`/`run`/`trace`/`check`) |
| `runtime/functor-runtime-common/` | Shared Rust runtime: rendering, assets, geometry, materials, the Functor Lang prelude (`FunctorHost`) |
| `runtime/functor-runtime-desktop/` | Desktop runtime (native/GLFW), including the Functor Lang producer — a library the `functor` CLI links in and runs in-process |
| `runtime/functor-runtime-web/` | Web runtime (WebGL2); built into a wasm bundle, interprets the `.fun` in the browser |
| `cli/` | The `functor` CLI (`init` / `build` / `run` / `develop`) |
| `tools/` | Editor tooling: `functor-lang-vscode` (extension), `functor-lang-lsp` (language server), `functor-sdk` (TS debug-runtime SDK) |
| `examples/*/` | Sample games — e.g. `hello` (a lineup of glTF sample models with a WASD + mouse free-look camera), `primitives`, `lighting` |

## Pull requests

Prefix every PR title with a Conventional Commits-style type, optionally followed by a scope:
`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `perf:`, `build:`, `ci:`, or `chore:`. For example,
`fix: preserve the timeline across hot reloads` or `feat(web): add timeline event markers`.

Open PRs as **drafts** (`gh pr create --draft`) and mark them ready (`gh pr ready <N>`) only
once the PR is actually complete: verification re-run after any review fixes, review findings
dispositioned in the body, and — for visual changes — the pr-visuals GIF/PNG embedded. Draft
status is the signal that captures/review are still landing, so an in-flight PR doesn't get
merged before its media and dispositions do. The flip side is equally binding: **marking a PR
ready is part of finishing it** — once the bar above is met, run `gh pr ready <N>` yourself
(whoever completes the verification flips it; don't leave a fully-verified PR parked in draft
waiting for someone else to notice).

## Architecture

**The MVU loop (Elm-style).** A game is a set of top-level Functor Lang bindings the runner looks up by
name (contract in the `functor-lang` skill; reference: `examples/hello/game.fun`):

- `init` — the initial model, a plain Functor Lang value
- `input = (model, key, isDown) => model'` — OPTIONAL; keyboard events, keys as the built-in
  `Key` module's variants (`Key.W`, `Key.Up`, `Key.Space`, `Key.Num0`..`Key.Num9`).
  `mouseMove`/`mouseWheel`/`mouseButton` are the analogous optional entry points. Captured
  game mouse input defaults on; `"mouseCapture": false` opts out. Absolute pointer-led games
  use `"cursor": "visible"` instead, which also disables capture.
- `mouseButton = (model, button, isDown) => model'` — OPTIONAL; mouse-button edges, buttons as
  the built-in `Mouse` module's variants (`Mouse.Left`, `Mouse.Right`, `Mouse.Middle`).
  Captured delivery enables click-to-shoot under free-look; visible delivery supports absolute
  2D picking. A held button is swept released on focus loss
- `sampledInput = (model, snapshot: Input.snapshot) => model'` — OPTIONAL; per-fixed-step
  held/device state plus deterministic keyboard/mouse transitions.
  `pressedKeys`/`releasedKeys` and `mouse.pressed`/`.released` are de-duplicated edges consumed
  by the next fixed step; `heldKeys` and `mouse.buttons` are levels for continuous behavior.
  Typed device domains (`xr` first; gamepad and mobile touch extend it as siblings) sit beside them.
- `tick = (model, dt, tts) => model'` — fixed-step simulation: 60 Hz with a constant `dt` of 1/60 s,
  zero or more steps per rendered frame (at most 8)
- `update = (model, msg) => model'` — OPTIONAL; handles messages (ADT variants) from subscriptions/effects
- `subscriptions = (model) => Sub.every(...)` — OPTIONAL declarative timers, polled each frame (requires `update`)
- `draw = (model, tts) => Frame.create(camera, scene)` — pure frame description: a `Camera3D` plus a scene
  (or `(model, tts, alpha)`: `alpha` in [0,1) is how far the frame sits between fixed steps, for
  interpolating prev→cur poses; 0 when paused/stepped/scripted/`--fixed-time`)
- `physics = (model) => Physics.scene(...)`, `soundScape = (model) => AudioScene.create(...)`,
  `ui = (model) => …` — OPTIONAL hooks
- `invariant = (model) => bool`, or `(before, after) => bool` where `before` is the model the last
  step ended with (`init` during the first) — OPTIONAL contract, checked on each settled model (after an
  entry point's effects drain in `absorb`, and after the physics phase folds `update`); a violation
  reports once on entering the failing state and pauses the dev clock there (`PausedBy::Invariant`);
  a clock already pinned (paused, stepping, `--fixed-time`) records it without changing `paused_by`.
  `/state.invariant` is the latest settled failure and the frame it was observed in; a desktop dev
  run also writes a GIF of the steps up to it (`failure_recorder.rs`; path in `.gif`). Resuming
  continues; it pauses again only after the invariant held in between. A hot reload keeps it while
  the new program still has `invariant` and the report was a failing model (an erroring or deleted
  hook is forgotten), and an edit the live model fails is reported as the edit's by the next step,
  if the model it starts from still fails; a project load clears it; a branch or rewind before its
  frame drops and re-arms it (a rewind out of the pause leaves `paused_by: invariant` with no `/state.invariant`)
- `pointingAt = (model) => Option.t<string>` — OPTIONAL; what the user points at, by the game's
  name for it (`"panel:tasks"`). Evaluated on demand, never per frame: in the same sim call as the
  frame a Quest voice capsule records, and per `/state` (`pointing_at`; not under `?model=0`)

The model-updating entry points (`tick`, `input`, `sampledInput`, `mouseMove`, `mouseWheel`,
`mouseButton`, `update`) may return
a `(model', effect)` tuple instead of a bare model, whose effect result folds back through
`update`. `init` is a plain value (an Effect in it is rejected at load); `draw`/`physics`/
`soundScape`/`ui`/`subscriptions` return their own specific values. The model is a plain
`functor_lang::Value` the host holds between frames.

**Coordinates: Y-up, right-handed** (like OpenGL / glTF / Unity / Godot; *not* Unreal's Z-up). +Y
is up, +X is right, and the ground is the XZ plane. The camera's up is `[0,1,0]` and view uses
`look_at_rh`; `Camera3D.firstPerson` treats yaw = 0 / pitch = 0 as looking down **+Z**, with positive
pitch looking up. glTF models are authored Y-up, so this matches imported assets with no conversion.
By convention, `plane` geometry lies in XZ (ground) and `quad` in XY (screen/wall-facing).

**The effect broker drains to a fixed point.** Each frame the producer folds subscription
messages and effect results through `update`, **draining the effect queue to a fixed point**
(capped at 1000 effects/frame to avoid hangs) before running `tick` on the settled state. The
frame order is `sampledInput → subscriptions → update → tick → physics → draw`. Sampled
input—including its one-step pressed/released sets—is recorded as plain data for deterministic
forward replay; projection clears consumed edges while carrying held levels. This machinery is shared,
prelude-level Rust in `functor_runtime_common::functor_lang_prelude` (`drain_effects`, an `EffectRunner`:
`RealEffects` / `FakeEffects` / `ReplayEffects`), consumed by both producers — every effect
answer and outbound intent lands in the recorder's frame log, so a replay (fork, ghost) hands back
the recorded answers and the same program is exactly deterministic (the test seam).

**Sim/render pipelining (experimental, default off).** The desktop and Quest loops reach the
producer only through `SimDriver` (`functor_runtime_common::sim_driver`): ordered `post`/`call`
messages plus a per-frame `SimSnapshot` (an `Arc<Frame>`, drained effects, timeline reads).
Pipelined, the producer runs on a sim thread that steps frame N while the shell renders N-1; the
shell keeps the clock, so the call stream is unchanged. Feedback derived from a rendered frame
(asset progress, preloads, terrain hydration) runs in lockstep while it is active, so scripted
captures stay byte-identical (`npm run test:golden` checks this). Opt in with `run native --
--pipelined` on desktop (the sim thread gets user-interactive QoS on macOS;
`FUNCTOR_THREAD_QOS=off` skips it) and `adb shell setprop debug.functor.pipelined 1` plus a restart
on Quest (threads tagged via `XR_KHR_android_thread_settings`; see `docs/vr.md`). `/state.sim_thread`
reports the mode and scheduling class.

**The Functor Lang producer is the seam between game logic and the shells.** `functor_lang_game.rs` (desktop) and
its wasm sibling in `runtime/functor-runtime-web/` run `.fun` logic through an `functor_lang::Session` with
the **Functor prelude** (`FunctorHost` in `functor_runtime_common::functor_lang_prelude`): the host-provided
externals that make `Scene.*` / `Camera3D.*` / `Frame.*` / `Light.*` / `Physics.*` / `Effect.*` /
`Sub.*` resolve to real protocol values. Both producers implement the shared
`functor_runtime_common::protocol::GameProducer` trait the runtime loop consumes; the versioned
logic↔runtime boundary is enumerated in `functor_runtime_common::protocol`. When you add or change
a prelude surface, the real implementation lives in `functor_lang_prelude.rs` and both producers must wire it —
prefer REGISTERING it in the typed external registry (`host_registry.rs` + `register_*` in
`functor_lang_prelude.rs`: one typed closure, arity/usage/conversion errors derived) over adding a
legacy `match path` arm; a drift test pins `.funi` signatures ≡ (registry ∪ legacy `PATHS`).

**Hot-reload and state persistence.** Functor Lang hot-reload is built into the producer: it polls the
project files' mtime each frame and on change reparses → rechecks → builds a new `Session` with
**the model preserved** (it is a plain value the host holds). Closures stored *inside* the model
rebind to the edited code, carrying their captured values over (matched by the enclosing def's
name; a renamed/deleted def keeps its old body with a loud `[functor-lang]` warning). Record fields the
kept model (and each recorded frame) lacks are filled from the new `init`, never changed or dropped
(`functor_lang::fill_fields`; not inside lists, maps, tuples or variants). A broken edit prints
once and keeps the old program running. The new `Session` keeps each top-level value whose code,
type, referenced defs (transitively) and project-file reads are unchanged, so an edit to a constant
doesn't re-run an expensive decode (`functor_lang::reuse`; plain-data values only, never one that
read the live physics world). **A host function that reads host state at call time must declare
`impure[class]` above its `.funi` signature and call `note_read(class)`** (classes: `file`,
`physics`, `ui`; side effects stay `Effect.t` values) — or reload reuse keeps stale values. A drift
test and a debug assertion check the two agree. The physics world (like the model) survives reload. Pending
effects are reset on reload (an in-flight HTTP tagger would dangle). Native watches every project
`.fun`; on wasm, hot-reload is native-only (reload the page, or push source via a
`{ type: "functor-lang-set-source", source }` postMessage). See the `functor-lang` skill for the exact rules.

### Layout

| Path | What it is |
| --- | --- |
| `functor-lang/` | The Functor Lang language crate — parser, IR, interpreter (`Session`), typechecker; `functor-lang parse/ir/run/trace/check` |
| `runtime/functor-runtime-common/` | Shared Rust runtime: rendering, assets, geometry, materials, the effect broker, and the Functor Lang prelude (`functor_lang_prelude::FunctorHost`) |
| `runtime/functor-runtime-desktop/` | Desktop runtime (GLFW/OpenGL) — a library the `functor` CLI drives in-process (no separate binary); the native Functor Lang producer (`functor_lang_game.rs`) |
| `runtime/functor-runtime-web/` | Web runtime (WebGL2) → wasm bundle; the wasm Functor Lang producer (`functor_lang_game.rs`) |
| `cli/` | The `functor` CLI (`build`/`run`/`develop`/`init`); Functor Lang projects route through `cli/src/commands/functor_lang_project.rs` |
| `tools/` | Editor tooling: `functor-lang-vscode` (extension), `functor-lang-lsp` (language server), `functor-sdk` (TS debug-runtime SDK) |
| `examples/*/` | Sample games (each a dir with `functor.json` + `game.fun`) — e.g. `hello`, `primitives`, `lighting`, `physics` |

Functor Lang files use `file = module`: every sibling `.fun` in the entry's directory loads with it. The
language, prelude, and semantics are documented in the **`functor-lang` skill** — treat it and
`docs/functor-lang.md` as the source of truth, and keep the skill in sync when you change the language.

## Commands

**Prerequisites:** Rust stable + `wasm32-unknown-unknown` target, Node 22 / npm 10, and
`wasm-pack`.

**Three commands** cover building (details and the parts: `DEVELOPMENT.md`):

```sh
npm run build                          # everything, release: ./target/release/functor works with nothing else
npm run app [-- -d <project> …]        # the app loop: build what changed, open the app (release; app:debug)
npm run package:app                    # macOS: target/package/Functor.app
```

`npm run build` builds, in order, the web runtime bundle, the app UI bundle (macOS), the release
`functor` (on macOS with the desktop app and speech-to-text built in, D40), the editor's language
wasm and the site. Reach for it when you don't know which pieces a change touches. The parts are
silently order-dependent, and getting the order wrong fails at runtime rather than at build time:
a site built against a stale `runtime/functor-runtime-web/pkg` looks fine but its sandbox hangs at
`loading…` with a missing-export error in the console, and without `build:lang-wasm` the editor's
`/pkg/functor_lang_wasm.js` 404s so its "0 problems" indicator isn't checking anything.

`npm run app` rebuilds the UI bundle when it changed and the combined binary (incremental), then
opens the app in it; the app and every game and tool it starts are that one executable, so they
never mismatch. It builds the web runtime bundle only when missing.

**Parts**, for CI, scripts and a lighter build. The CLI embeds the web runtime bundle at compile
time via `include_bytes!`, so the wasm bundle must exist before the `functor` binary is built:

```sh
npm run build:cli           # the wasm bundle, then the functor CLI (RELEASE) → target/release/functor
npm run build:cli:debug     # a debug build of the CLI alone → target/debug/functor
```

On macOS `build:cli` also builds the app in (`scripts/build-cli.mjs`: the UI bundle when its
sources changed, then `--features whisper`, which turns on the CLI's `app` feature);
`npm run build:cli -- --cli-only`, `build:cli:debug` and plain `cargo build` leave the app out
(lighter; CI builds the CLI that way). The standalone `functor-app` (`npm run build:app`) remains
for the app's tests.

(The human-facing docs mirror this split: `README.md` covers installing and using
Functor; `DEVELOPMENT.md` covers building the CLI from source.)

Produces `target/release/functor` (or `target/debug/functor` via `build:cli:debug`) — a single binary with the
desktop runtime built in. **Use the RELEASE binary for interactive native testing** — the
debug build is fine for headless checks and captures, but its CPU-bound paths are unusably
slow live: the webview overlay's CPU raster is ~200× slower (~0.6s per repaint at a retina
window — feels like a hang), and rapier physics steps are similarly far off release speed.
The wasm bundle is unaffected either way: `wasm-pack build` is release by default, so
`run wasm` and the site always ship optimized wasm.

**Generate the API reference.** The lightweight generator reads the exact Functor
Lang sources embedded in Functor — the engine's `.funi` prelude AND the language
standard library (`functor-lang/stdlib/`, rendered as its own group) — and recreates
gitignored local Markdown + JSON artifacts; it does not build the GL-linked CLI or
the wasm runtime. The check command validates both renderers without requiring
generated files to exist. Generation and checking fails if a module, type, or
signature lacks explicit `//!` / `///` public documentation — or if a module is
missing from `CATEGORIES` in `tools/functor-docgen`, the one table that says
which category ("Scene & rendering", "Collections", …) each module renders
under, so a new module cannot land uncategorized:

```sh
npm run generate:docs
npm run check:docs
```

The released CLI exposes the same generator as `functor docs` (Markdown to stdout
by default; `--format json`, `--output <path>`, and `--check <path>` are available).

**Scaffold a game.** `init` creates a project from an embedded template without overwriting any
file the template writes; `3d` is the default. `init --list` prints the templates (`--json`: a JSON
array). A template is a directory with a `template.json` manifest: starters under `cli/templates/`
(`3d`, `blank`, `2d`, `fps`, `multiplayer`, `vr`) and complete examples embedded from `examples/`
(`netpong`, `tetris`); the table is in `cli/src/commands/init.rs`:

```sh
./target/debug/functor init --list
./target/debug/functor -d my-game init [<template>]
```

**Run / build a game.** The CLI operates on a directory with a `functor.json`
(`{"language": "functor-lang", "entry": "game.fun"}`); `-d` points to it:

```sh
./target/debug/functor -d examples/primitives run native   # opens a window (native is the default env)
./target/debug/functor -d examples/primitives run wasm      # serves the .fun + wasm at http://127.0.0.1:8080
./target/debug/functor -d examples/primitives run vr        # runs it on an adb-attached headset (see runtime/functor-runtime-oculus/README.md), re-pushing on save
./target/debug/functor -d examples/primitives build [native|wasm]
./target/debug/functor -d examples/primitives develop [native|wasm]   # = run; Functor Lang hot-reload is built in
```

For Quest build/install, XR-session recovery, live push, raw stereo capture, and
on-device benchmarking, use the **`vr-device-loop` skill**
(`.claude/skills/vr-device-loop/`). In particular, recreate `adb forward` after
every reconnect and wait for `/state`'s `rendered_frames` to advance before capturing; the
debug server remains reachable while a dozing XR session correctly returns 503
for `/capture`.

Instead of one `entry`, a project may declare named **`entries`**
(`{"entries": {"client": "client.fun", "server": "server.fun"}}`) — roles sharing one
directory of sibling modules (file = module). `--entry <name>` picks the role
(default: `client`, or the sole entry), anywhere on the line:
`functor -d examples/orbs run native --entry server`. A role may also be an
object pointing at a **shared file**, so two roles live in ONE file and an edit
hot-reloads both atomically. The preferred form on native names an **inline module** —
`"server": {"file": "game.fun", "module": "Server"}` — whose members are that role's
contract (`Server.init`/`Server.tick`/`Server.draw`/…; an unknown block is a load/build
error listing the file's blocks). The transitional form names a binding **prefix** —
`"server": {"file": "game.fun", "prefix": "server"}` — resolving every canonical entry
binding through the prefix as camelCase (`serverInit`/`serverTick`/…); a role declares at
most one of the two. `build` validates every declared role's contract with its resolved
names. Both forms run on every shell — `run wasm`/`build wasm` bake the role into the
served/exported page's boot config, the site player takes `?module=<Ident>` or
`?prefix=<ident>`, and `run vr` DECLARES the role in each device push's query string
(`POST /load-project?module=Server`), which the APK's embedded producer re-resolves on
every push. **`examples/orbs`** is the multiplayer
reference and the SAME-FILE shape — one `game.fun` whose `client` and `server` roles are
both inline modules of it (`module Client { … }` / `module Server { … }`, with the
protocol, the world step and the renderer shared bare above them), so one buffer
hot-reloads both roles atomically and the sandbox runs the two panes off the same source.
**`examples/netpong`** is the roles-as-FILES counterpart — authoritative multiplayer Pong
whose `client.fun` and `server.fun` are separate entry files over a shared `protocol.fun`
and a shared `game.fun` renderer. Reach for that shape once roles outgrow one buffer or
want independent deploy units. (`examples/lobby` is the same shape applied to discovery:
a client, a game server, and a master server.)

Under the hood: `build` typechecks the whole `.fun` project (diagnostics are errors) and
**verifies every literal `Asset.*` locator**: a relative path must exist on disk (error — with
the fetch/reimport hints), a URL verifies via the remote disk cache then a HEAD request
(provably-404 = error; offline/unverifiable = warning, so offline builds stay usable). Bare
strings at asset consumers are check-time errors since the flag day (B.6). `build wasm`
then also exports a **self-contained static web bundle** to `<project>/dist/web` — the rendered
host page + the embedded web runtime + a copy of the project directory (hidden files and `dist/`
excluded), with a warn-only lint for string-literal asset references that won't be in the bundle.
Zip that folder for itch.io (HTML5) or serve it from any static host. `run native`
drives the built-in desktop runtime in-process from the game dir; it **interprets** the
`.fun` each frame — nothing compiles. `run wasm` serves the project directory: the `.fun` ships as
text and is interpreted by the embedded web runtime. `develop` is `run` (hot-reload is built in; on
wasm, reload the page).

**Generate the typed asset manifest.** `import` scans the project dir's assets — models
(`*.glb`/`*.gltf`), textures (`*.png`/`*.jpg`/`*.jpeg`/`*.hdr`), sounds (`*.wav`/`*.ogg`/`*.mp3`;
non-recursive, so `golden/` subdirs are excluded) — inspecting models headlessly (no GPU), and
writes a generated `assets.fun` module of branded constants: `let xbot = Asset.model("Xbot.glb")`
plus per-model clip records (`Assets.xbotClips.walk.name` / `.duration`) and exact joint-name
records (`Assets.xbotJoints.mixamorig_Head`). Games write `Scene.model(Assets.xbot)`,
`Anim.clip(Assets.xbotClips.walk.name, tts)`, and
`Anim.rotate(Assets.xbotJoints.mixamorig_Head, ...)` — a typo is a check-time error instead of a
silent fallback/bind pose or ignored joint. Joint fields use the same deterministic sanitizer as
assets/clips (`mixamorig:Head` → `mixamorig_Head`), with suffixes for collisions. Check the
generated file in: it typechecks without the gitignored models. `run`/`build` **auto-regenerate**
it when assets are added or change (mtime/set check against the header's `// files:` inventory) —
but never when listed assets are merely missing from disk (unfetched clones/CI must not lose
constants), so deleting or renaming an asset needs an explicit rerun:

```sh
./target/debug/functor -d examples/animation import   # writes examples/animation/assets.fun
```

The generator core is shared Rust (`functor_runtime_common::manifest`, IO-free) so future
tooling (the browser IDE's wasm build) emits byte-identical manifests; the CLI command owns
scanning, model inspection, and file IO.

**The flag day (B.6) has landed**: asset consumers (`Scene.model`, `Effect.play/playAt/
playThen`, `AudioSource.ambient/at` sound args) take branded `Asset` values ONLY — the
generated manifest's `Assets.*`, or `Asset.model/texture/sound(…)` at a data boundary. A bare
path string is a check-time error and a runtime teaching error. (`Texture.file`, `Skybox.files`,
`Anim.clip` names, and AudioSource KEYS are not asset coercion and keep their strings.)

**Remote (CDN) assets** are declared with a **sidecar**: `<name>.asset.json` containing
`{ "url": "https://…", "kind"?: "model"|"texture"|"sound" }` (`kind` only when the url's
extension can't infer it; unknown keys warn). The manifest then carries the URL locator
(`let shark = Asset.model("https://…/shark.glb")`), and `import` inspects remote models for
clips and joints by fetching ONCE through the same content-addressed disk cache the runtime uses
(`~/.functor/cache`, `FUNCTOR_ASSET_CACHE` override) — so import warms exactly the entry the
game later loads, and reruns are offline-safe. A sidecar named after a local file is that
asset's (future) per-asset config seat; if both declare (`url` + local file), the local file
wins with a warning. Auto-reimport watches sidecar mtimes too, and a failed remote fetch
during auto-reimport keeps the existing manifest (offline must not strip clip/joint constants).

**Run a game's inline `expect` tests.** `test` typechecks the project (the `build` gate), then
evaluates every `expect` in the entry and its siblings under the ENGINE prelude — headlessly, no
GPU/window/game loop. Failures print at their `file:line:col` with the source line and both sides
of a failed comparison; exit is non-zero if any expect failed. Prefer this over
`cargo run -p functor-lang -- test` for anything in a game directory: the language crate's command
runs under the plain prelude, so `file = module` makes it fail on the first `Scene.*`/`Color.*` in
ANY sibling.

```sh
./target/debug/functor -d examples/counter test
```

`--entry` picks which entry is typechecked in a multi-entry project; it does NOT
narrow the tests, since `file = module` loads every sibling either way — the
whole directory's expects run whichever role you name.

`test --play` then plays the entry headlessly with random keyboard and mouse input
and a random fault per HTTP request (failure, error status, empty or garbled body, late)
(`functor_runtime_common::play_test`; `--games N`, default 20 of 30 s) until its `invariant` fails or
an entry point raises an error, and prints the shortest input and faults found that cause it, with a
`test --play --replay <file>` command that plays it again and a GIF of the steps up to it.

**Verify the language without a GPU:** `cargo run -q -p functor-lang -- run|check|trace|test|parse|ir <file.fun>`
drives the interpreter/typechecker headlessly (the plain-`functor-lang` prelude, no engine host). See the
`functor-lang` skill.

**Drive a game as an MCP client.** `functor mcp` serves the debug runtime
(`docs/debug-runtime.md`) as MCP tools over stdio — launch/attach N game sessions, read
the structured `model`, pause/step the clock, inject input, capture frames, hot-reload source. Register
it with `claude mcp add functor -- functor mcp`; see `docs/mcp.md`. It ignores `-d` (each
launched game names its own directory) and owns stdout for JSON-RPC.

**Capture a frame to PNG** (no OS screen-recording permission needed — the runner reads back its
own framebuffer; ideal for verifying rendering changes). The CLI forwards extra args to
the built-in desktop runtime (a leading `--` is optional):

```sh
./target/debug/functor -d examples/primitives run native \
  --capture-frame /tmp/frame.png --capture-time 3        # capture after 3s of wall-clock, then exit
```

Add `--fixed-time T` to pin the game's frame time to a constant `T`, making the rendered pose
deterministic (byte-identical PNGs) for reproducible captures and golden images.

`--capture-frame` implies `--hidden`: the GL window is created invisible and never takes focus
or captures the cursor, so capture runs don't steal input from the user. For debug-server
sessions (`--debug-port`) prefer passing `--hidden` explicitly — or `--headless` when no pixels
are needed at all (see `docs/debug-runtime.md`).

**Golden-image test:** `npm run test:golden` renders the scenarios in each example's
`examples/<sample>/goldens.json` (format: `docs/goldens.md`) at a
fixed time and compares each capture to a committed reference
(`runtime/functor-runtime-desktop/tests/golden.rs`). It's `#[ignore]`d (needs a GL display), so it
runs locally/manually, not in CI. Goldens are renderer/display-specific — the regeneration command
is in the test's doc comment.

**Tests** are Rust: the runtime in `functor-runtime-common`
(`cargo test -p functor_runtime_common`, includes the Functor Lang prelude) and the language in the `functor_lang`
crate (`cargo test -p functor-lang`; `UPDATE_GOLDENS=1` regenerates its snapshots).
The SDK's debug-protocol TS types (`tools/functor-sdk/src/generated/protocol.ts`) are
generated from the Rust wire structs; after changing one, regenerate with
`UPDATE_TS=1 cargo test -p functor_runtime_common --features ts ts_bindings` (CI fails if stale).

## Visual changes

Whenever a change adds or alters something **visible** (a new example/scene, a
rendering/material/lighting/camera feature, a shader), capture a short looping
**GIF** *and* a still **PNG** of it and embed them in the PR — this is part of the
definition of done for visual work, so reviewers (human and LLM) can see the
result. When the change *modifies* an existing visual, include a **before/after**
too (capture the base ref at the same fixed time). This includes **docs/site content
changes**: a manual or docs page is a rendered surface, so a PR that edits it embeds
before/after screenshots of the affected page(s) (build the site at the base ref and
at the change; desktop width minimum, mobile too if layout is affected) — not just
the source diff. Use the **`pr-visuals` skill**
(`.claude/skills/pr-visuals/`): it drives
the headless `--capture-frame` / `--fixed-time` path (no screen, deterministic),
assembles the GIF, hosts the binaries in a gist, and embeds them in the PR body —
and it runs the capture in a subagent so the image-heavy work stays out of the
main context.

## The marketing site (`site/`)

When working on the marketing site (`site/` — the landing page, sandbox, and docs;
static HTML/CSS/JS built by `site/build.mjs`, served with `npm run site:serve`),
**use the `frontend-design` skill** for any visual/layout/copy work. It calibrates the
design toward a distinctive, intentional aesthetic and away from generic defaults —
load it before editing markup or styles. The site has an established look (synthwave:
dark-violet base, cyan primary + pink accent, Orbitron display / JetBrains Mono body,
a shared spacing scale in `:root`); extend that system rather than inventing a new one,
and verify changes by building and screenshotting (headless Chrome via Playwright works)
across desktop **and** mobile widths.

**Site demo GIFs** (the feature showcases on the landing page) are generated by
**reproducible scripts in `site/demos/`** — e.g. `npm run demo:time-travel` builds the
site, serves it, drives the web player through its `window.__scrub` time-travel seam
(`runtime/functor-runtime-web/scrubber.js`), and renders a looping GIF with ffmpeg. Add
new feature captures there as committed scripts (never one-off ad-hoc captures) so any
GIF can be regenerated deterministically. They need the web runtime wasm bundle,
`@playwright/test`'s chromium, and `ffmpeg` on PATH.

## Performance-sensitive changes

Whenever a change touches a **per-frame hot path** — the interpreter/evaluator
(`functor-lang` core), the prelude/host bridge (`functor_lang_prelude.rs`,
`host_registry.rs`), the producers, or rendering internals — run the benchmarks
**before and after** (base ref vs. change, release builds, back-to-back on the
same machine) and include the comparison in the PR. This is part of the
definition of done for perf-sensitive work:

```sh
cargo run -q --release -p functor_runtime_common --example frame_bench
```

`frame_bench` is the honest macro number: a synthwave-shaped frame under the
REAL engine prelude, headless. Compare **`allocs/frame` and `bytes/frame`
first** — they are deterministic, so any delta is real; a regression there
needs a justification in the PR. Wall-clock `us/frame` is DVFS/load-noisy
(same-commit runs vary a few percent) — run each side 2–3×, compare the
**min** column, and treat deltas inside run-to-run spread as noise. Never
benchmark a debug build (the harness warns), and never use the windowed
runtime's `draw_us` telemetry for perf claims (it inflates ~2× on
sub-saturated scenes).

**`frame_bench` cannot see GPU cost — profile the device too.** It runs
headless, so it measures CPU allocations and per-frame work and is blind to
shading, texture sampling, filtering, and fill rate. A change to shaders,
materials, textures, or sampler state can show *exact* `frame_bench` parity and
still be a large GPU regression. This is not hypothetical: #477 requested 8×
anisotropy for every mipmapped texture with byte-identical `allocs/frame` and
`bytes/frame` against main — and it cost **8.9 ms of a 13.8 ms Quest frame**,
dropping `examples/terrain` to 44 fps. Nothing on desktop could have caught it.

So for changes touching **rendering internals, shaders, materials, or texture
sampling**, the definition of done is both:

1. **Desktop** — `frame_bench` before/after for CPU parity, plus goldens
   (`npm run test:golden`) for visual correctness.
2. **Device, whenever a Quest is attached** — `npm run bench:quest` for frame
   time and stale frames, and `ovrgpuprofiler` when you need to know *why*
   (see the **`oculus-profiling` skill**). State explicitly in the PR when no
   device was available, so the gap is visible rather than assumed absent.

For language-only changes, `functor-lang/benches` (see its README) isolates
interpreter micro-ops under the plain prelude — useful for pinpointing, but a
frame_bench run is still the acceptance number: micro-derived estimates have
misjudged real per-frame cost before.

For changes to the **native webview overlay** (blitz parse/resolve/paint —
`webview_overlay.rs` or its blitz dependency pins), the analogous number is:

```sh
cargo run -q --release -p functor-runtime-desktop --example webview_bench
```

It times per-re-render parse+resolve (shared FontContext — a fresh one
re-scans system fonts, the ~30ms regression it exists to catch), per-repaint
CPU raster at three framebuffer sizes, and the press-time hit-test. Same
rules: release only, compare the **min** column.

## Gotchas

- **The `functor-lang` skill is the source of truth for Functor Lang.** Functor Lang is a small, custom language —
  do NOT guess syntax/semantics from F#/OCaml intuition (e.g. `if cond then a else b` exists
  as an EXPRESSION — both branches required, `else if` chains, no `elif` — alongside the
  equally-valid bool-literal `match`; assignment is `:=`; pipelines *append* the subject
  (thread-last: `x |> f(a)` == `f(a, x)`)).
  When a change touches the language or the prelude, update the skill in the same PR.
- **`file = module`.** Every `.fun` in the entry's directory loads with the project — an
  unreferenced (or stray scratch) sibling still parses and checks. Keep scratch `.fun`
  files in their own directory, and don't leave a broken sibling next to a game.
- **The engine prelude only exists under the host.** `Scene.*`/`Camera3D.*`/`Frame.*`/`Physics.*`
  etc. resolve only in runner-hosted Functor Lang (and tests via `functor_runtime_common::functor_lang_prelude`), NOT
  in a plain `cargo run -p functor-lang -- run`. Branded values (`Angle`, `Time`/`Duration`, `Fog`, render
  targets) refuse bare numbers/strings with a teaching error — pass `Angle.degrees(60.0)`, not `60`.
- **`functor run` does not rebuild the runtimes.** It only (re)loads the *game* `.fun`, which the
  runner interprets. The asset pipeline and rendering execute in the shells, which are prebuilt:
  natively in the desktop runtime built into the `functor` binary, and on wasm in the web-runtime
  bundle that is `include_bytes!`-embedded into the `functor` CLI. After changing `runtime/` crates (including the
  Functor Lang prelude), run `npm run build:cli` first or the running shell silently won't have your change.
- **Sample glTF assets vary wildly in units.** The demo assets come from
  [BabylonJS/Assets](https://github.com/BabylonJS/Assets/) (`meshes/*.glb`): `ExplodingBarrel.glb`
  is ~72 units tall, Mixamo-style humanoids (`Xbot.glb`) are centimeter scale, and `fish.glb` is an
  entire multi-fish scene — hence the per-model `Scene.scale` values in `examples/hello`.
  No models are checked in (`*.glb` is gitignored there); fetch them with `npm run fetch:assets`. A
  missing asset logs an error and renders as the fallback (empty) asset.
- `AGENTS.md` is a symlink to this file — edit `CLAUDE.md` only.
