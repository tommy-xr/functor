[![Release](https://img.shields.io/github/v/release/tommy-xr/functor?include_prereleases&label=release&color=41d8e6)](https://github.com/tommy-xr/functor/releases) [![Build Native](https://github.com/tommy-xr/functor/actions/workflows/build-native.yml/badge.svg)](https://github.com/tommy-xr/functor/actions/workflows/build-native.yml) [![Build WebAssembly](https://github.com/tommy-xr/functor/actions/workflows/build-wasm.yml/badge.svg)](https://github.com/tommy-xr/functor/actions/workflows/build-wasm.yml)

# functor

> **Note: alpha software.** Functor is early software under active development — the
> language, the prelude, and file formats can all change between releases without a
> deprecation path. Binaries and changelogs are published on the
> [releases page](https://github.com/tommy-xr/functor/releases).

![A 2D sprite platformer: the character runs up and jumps the chasm, the timeline rewinds to the moment of takeoff, extrapolation projects the jump's future arc, and lowering jumpVelocity in the live code editor hot-reloads with the model preserved so the predicted arc falls short](docs/media/readme-hero.gif)

## Core Principles

- __Instant Feedback:__ changes made are instantly applied and visualized - whether that's a code change, an asset change, or the state of a test. You should always be able to tweak and play with the running code.
- __Understandable State:__ the state of the program should be understandable and easily accessible. Many bugs - or complexity - stem from not fully understanding the state.
- __For Humans and Coding Agents:__ the first two bullet points are for _humans._ However, coding agents are here... and they are powerful - functor games are introspectable by coding agents at runtime and headlessly runnable.

## Features

### Time-travel / extrapolation

Use the scrubber bar to move backward and forward in time, and use the extrapolate button to project state forward (replaying key events / other effects in the process) 

![Rewinding a physics scene on the timeline and extrapolating its future](site/media/feature-time-travel.gif)

> try it yourself at https://functor.games/sandbox?example=platformer

### Live evaluation

When a scene is paused, see live values flowing through the system - visualize what code paths were hit and with what values

![Live values from the running game appearing inline in the code as time scrubs](site/media/feature-introspective.gif)

> Try it yourself at https://functor.games/sandbox?example=orbit

### Batteries included

Asset management, animation, physics, and spatial audio — in the box. Stream a rigged model straight from a URL and the runtime skins and blends its clips; there's no asset pipeline to set up.

![A rigged character streamed from a CDN, animating with an idle/walk/run blend](site/media/feature-batteries.gif)

> Try it yourself at https://functor.games/sandbox?example=batteries

### Multiplayer

Client and server are just roles of the same game, running side by side in the browser — and the network view makes the wire itself visible: every intent and every snapshot is a real packet flying at its real delay, decoded as `Steer` and `Snapshot` values rather than bytes. Degrade a client's link to `mobile` and watch that wire fall behind while the LAN client keeps pace.

![The sandbox network view: an authoritative server hub wired to two client panes, with intent and snapshot packets flying along the wires, one client's link degraded to mobile so its packets visibly lag, and the wire log showing decoded Steer and Snapshot values](site/media/feature-multiplayer.gif)

> try it yourself at https://functor.games/sandbox?example=orbs#clients=2

### AI native

Games run and respond headlessly. Drive and inspect a running game entirely over HTTP — read its live state and render tree, inject input, capture frames — the way a coding agent would.

![A terminal driving a headless game over HTTP: pausing it and inspecting its render tree](site/media/feature-llm-native.gif)

`functor mcp` serves that same runtime as [MCP](https://modelcontextprotocol.io) tools over stdio, so
any coding agent can build, run, inspect, and rewind your game — real Functor code, deterministic
(pin the clock, inject input, step frame by frame), on the runtime that ships to native and web. An agent can
scaffold a project, launch it, iterate on it, and save it to disk entirely through the server, with
no filesystem of its own.

![An MCP client launching examples/platformer, pausing it, injecting a keypress, and stepping the jump four frames at a time while reading the model back as JSON](site/media/feature-mcp-drive.gif)

```sh
claude mcp add functor -- functor mcp
```

Any other MCP client registers it as an ordinary stdio server (`command: "functor"`, `args: ["mcp"]`) —
see [docs/mcp.md](docs/mcp.md) for the full tool surface, or
[Driving games with agents](https://functor.games/manual/#agents) in the manual.

### Platform support

- __Browser:__ WebAssembly
- __Native Platforms:__ Windows, MacOS, Linux
- __VR/XR__: Quest3, XReal One (planned, not supported yet)

## Try it in the browser

No install needed:

- **[functor.games](https://functor.games)** — the landing page is a live game:
  point at the gap, ask for a ramp, and watch the code change.
- **[functor.games/sandbox](https://functor.games/sandbox)** — a full
  in-browser sandbox: edit a `.fun`, watch it hot-reload, and scrub the timeline.

## Quick start

**Install a prebuilt binary** — no toolchain needed.

```sh
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/tommy-xr/functor/main/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/tommy-xr/functor/main/install.ps1 | iex
```

This downloads the right binary for your platform into `~/.functor/bin` and prints
the line to add it to your `PATH`. 

> (Prefer to grab it by hand? Download the archive
for your platform from the
[releases page](https://github.com/tommy-xr/functor/releases) and extract the
single `functor` binary)

Then scaffold a game and run it — a window opens; edit `my-game/game.fun` and save
to hot-reload with the model preserved:

```sh
functor -d my-game init         # scaffold a starter project
functor -d my-game run native   # open a window and run it
```

Prefer to build from source? See [DEVELOPMENT.md](DEVELOPMENT.md).

## Technology

Functor is:
- A __language__: a tiny, interpreted, F#/Elm inspired language (`.fun`)
- A __runtime__: a Rust runtime that interprets the `.fun` file and accommodates hot-reload
- An __editor__: at least, a VSCode extension (or editor on the web)

Ultimately, Functor is an _experiment_ - what is game development like with functional programming? And namely if we impose some additional constraints - like pure functions and determinism - can we _improve_ the development experience?

The functor runtime runs in both WebAssembly and native code - you write your game as pure Model-View-Update functions in a `.fun` file. 

None of the ideas in functor are new, every idea here can be traced back to a particular [source of inspiration](INSPIRATION.md)


## Writing a game

Games follow an Elm-style MVU loop: your model is an immutable value, and
`input`/`tick`/`update` are pure functions that return a new model (optionally
paired with an `effect`, whose result is folded back through `update`). `draw`
describes a frame — a camera plus a scene — from the model. A runner-hosted game
defines these top-level Functor Lang bindings:

```functor
let init = { … }                        // the initial model (a value)
let tick = (model, dt, tts) => model'   // fixed 60 Hz step
let draw = (model, tts) => Frame.create(camera, scene)
let input = (model, key, isDown) => model'         // OPTIONAL; key: Key.t (Key.W, Key.Up, …)
let sampledInput = (model, snapshot: Input.snapshot) => model' // OPTIONAL levels + deterministic edges
let update = (model, msg) => model'                // OPTIONAL; msgs are ADT variants
let subscriptions = (model) => Sub.every(Time.seconds(1.0), Beat)  // OPTIONAL timers
let physics = (model) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [body, …]) // OPTIONAL
let soundScape = (model) => AudioScene.create([source, …])         // OPTIONAL looping audio
let invariant = (model) => model.health >= 0.0                     // OPTIONAL contract, checked live; or (before, after)
```

Tests sit next to the code: `expect` checks an example, `expect forall` checks a property over
generated inputs (`Gen.float`, `Gen.int`, `Gen.bool`, `Gen.list`, or every element of a list) and reports
a simple input that breaks it. `functor -d my-game test` runs them all headlessly — see
[Tests and contracts](https://functor.games/manual/#testing) in the manual. Add `--play` to have it
also play the game with random input and failing, late or garbled HTTP answers, looking for a way to
break its `invariant`. A top-level function can state its own contract, checked on every call:
`requires amt >= 0.0` on what it is given and `ensures result.balance >= 0.0` on what it returns,
before its `=>`.

```functor
expect forall (x in Gen.float(-100.0, 100.0)) => clamp(x) >= 0.0
expect invariant(init)
```

Because the model is a plain, cheap-to-clone value the host holds between frames,
the runtime can **hot-reload your edits with the model preserved** and **record the
model every rendered frame** — that's what powers the live editing and whole-game
time-travel scrubber you see at [functor.games](https://functor.games) (design notes:
`docs/time-travel.md`).

## Running a sample

The bundled sample games live in this repo, so clone it to run them. Some samples
reference glTF model assets that aren't checked in (they download from
[BabylonJS Assets](https://github.com/BabylonJS/Assets/)); fetch them first:

```sh
npm run fetch:assets
```

The CLI operates on a directory containing a `functor.json`
(`{"language": "functor-lang", "entry": "game.fun"}`). Point it at the example with `-d`.
The `run` command interprets the game's `.fun` and launches it — no build step:

```sh
# Native — opens a window
functor -d examples/hello run native

# A primitives-only sample (no assets needed)
functor -d examples/primitives run native

# A 4×4 km, 16-bit heightmap terrain with LOD, collision, and instanced grass
functor -d examples/terrain run native

# The same scale at night: biome terrain, a camera-mounted flashlight, ~370 instanced props
functor -d examples/night-terrain run native

# A garden shed with a 24 m hall in it: two overlapping spaces joined by its doorway
functor -d examples/portal run native

# Four sheds at night: a tunnel, a warehouse, a room inside itself, and a hole in the
# floor that is the hole in the ceiling (Space throws a ball); and a door frame in the
# grass that you never get past
functor -d examples/liminal run native

# A procedural synthwave city at night: thousands of instanced towers and neon signs
functor -d examples/neon-city run native

# Printable parts at true scale on your desk, in mixed reality (also runs on desktop)
functor -d examples/parts-mr run vr

# A grid shaded onto your real room's surfaces from the headset's depth (Quest 3)
functor -d examples/scene-grid run vr

# Bouncy balls off your real room, fused from the headset's depth as you look around (Quest 3)
functor -d examples/room-bounce run vr

# Aim at your real room and pin markers flush on its walls, tables and floor (Quest 3)
functor -d examples/room-place run vr

# Web — serves the .fun + wasm bundle at http://127.0.0.1:8080
functor -d examples/primitives run wasm
```

`native` is the default environment, so `... run` is equivalent to `... run native`.
Games capture relative mouse input by default when they implement captured
mouse hooks. Set `mouseCapture` to `false` only when such a game should keep
the pointer free:

```json
{
  "language": "functor-lang",
  "entry": "game.fun",
  "mouseCapture": false
}
```

With capture enabled (the default), native offers click-to-capture and the web
player shows its mouse-capture button, routing captured motion/buttons to the
game’s `mouseMove`/`mouseButton` hooks. On native, a non-UI click enters
capture; Escape or focus loss releases it. Projects without captured mouse
hooks show no game-capture control.
Pointer-led 2D games use `"cursor": "visible"` instead to receive absolute
motion/buttons without capture; this also overrides the implicit capture
default.

Every project also has a shell-owned **Debug camera** in the timeline controls,
available while playing or paused. It snapshots the current authored view and
never changes the model, input log, replay, `GET /scene`, or the camera used by
game-driven culling and render-target/portal passes:

- 3D and mixed frames start in an FPS view: mouse look, WASD movement, Q/E
  down/up, and wheel-adjusted FOV. The contextual **Debug Camera** drawer can
  switch to orbit navigation, adjust FOV, make authored materials transparent,
  replace them with normal or tangent visualization, overlay live physics and
  the authored camera frustum, and hide game-authored UI.
- Pure 2D frames use mouse/WASD panning and wheel zoom. Their drawer omits the
  3D-only view, material, physics, and frustum controls.

Activating it is an explicit capture click. Escape releases the pointer while
preserving the debug view; click the viewport to recapture. **Exit debug view**
returns to the latest game-authored camera. Resuming playback does not discard
the view, so the same alternate viewpoint can inspect a live or paused game.
This debug camera is runtime state, not a manifest setting, and is independent
of `mouseCapture`.

XR games can use the Quest-isomorphic desktop adapter with
`... run native --emulate-xr`; see [the VR guide](docs/vr.md#desktop-xr-emulation)
for its mouse/keyboard controls and deterministic `--input-script` path.
(These commands assume `functor` is on your `PATH`; when running from a source build,
use `./target/release/functor` instead — see [DEVELOPMENT.md](DEVELOPMENT.md).)

### CLI commands

| Command | Description |
| --- | --- |
| `functor -d <dir> init [<template>]` | Scaffold a new Functor Lang project from a template (`3d` is the default; `functor init --list` lists them all: starters such as `blank`, `2d`, `fps`, `vr` and `multiplayer`, plus complete example games) |
| `functor -d <dir> build [native\|wasm]` | Typecheck the `.fun` project (diagnostics are errors) |
| `functor -d <dir> run [native\|wasm]` | Interpret and run the game (native window / browser) |
| `functor -d <dir> develop [native\|wasm]` | Same as `run` — Functor Lang hot-reload is built into the runtime — plus, on native, the debug runtime on `localhost:8077` (`--no-debug` to skip it) |
| `functor docs [--format markdown\|json]` | Generate the API reference — the embedded engine prelude plus the language standard library |

For build-from-source instructions and what `build`/`run` do under the hood, see
[DEVELOPMENT.md](DEVELOPMENT.md).

## Open Questions

__Is this actually a good idea or not?__ 

I'm not sure yet. I'm interested to see what a full game looks like in this environment. There are several benefits to the constraints (ie, immutability + determinism = time-travel + extrapolation), but the ergonomics may still be challenging for writing a full game. Remains to be seen!

Makes me think of John Carmack's comments in this [gamasutra article about functional programming](http://www.gamasutra.com/view/news/169296/Indepth_Functional_programming_in_C.php):
> If you are in circumstances where you can undertake significant development work in a non-mainstream language, I'll cheer you on, but be prepared to take some hits in the name of progress.

## Credits

- Demo 3D assets are from [BabylonJS Assets](https://github.com/BabylonJS/Assets/)
  (CC-BY 4.0). `Xbot.glb` (`examples/hello`, `examples/animation`, `examples/crossfade`, `examples/crowd`) is Adobe
  Mixamo's "X Bot" character, distributed via BabylonJS Assets.
- The hand model in `examples/glove` (`vr_glove_model.glb`) is from Valve's
  [SteamVR Unity Plugin](https://github.com/ValveSoftware/steamvr_unity_plugin)
  (© Valve Corporation, BSD-3-Clause — notice at `examples/glove/LICENSE.steamvr`),
  converted to glTF with FBX2glTF.
- Demo audio (`examples/*/*.wav`) is procedurally synthesized — original/CC0, no
  third-party samples. Regenerate with `npm run generate:audio`
  (`scripts/generate-audio.mjs`).
- `examples/asteroids` uses [Kenney](https://kenney.nl) assets (CC0): sounds from
  the [Sci-Fi Sounds](https://kenney.nl/assets/sci-fi-sounds) pack and the ship
  model (`craft_racer`) from the [Space Kit](https://kenney.nl/assets/space-kit)
  (fetched by `npm run fetch:assets`, not checked in). Thanks, Kenney! Details
  per file in `examples/asteroids/ASSETS.md`.
