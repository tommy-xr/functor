# Time-travel tooling

Status: **the whole-game scrubber is shipped** (T1–T3); the authoring
experiences (T4–T6) are not yet built. This is the design doc *and* the record
of what landed: **generic time-travel tooling across the whole game** — pause,
scrub, rewind, replay, branch — plus the authoring experiences those unlock. It
generalizes the physics `Timeline` (`docs/physics.md` Phase 6 / #215) from the
Rapier world to the entire MVU model.

## What shipped (as of 2026-07-13)

You can pause a running Functor Lang game and **drag a timeline scrubber to any recorded
frame** — the whole scene (MVU `model` *and* physics world) restores together —
on both the desktop runner and the web/VSCode preview. Exercised by
`examples/physics`.

- **The coupled recorder** (`functor_runtime_common::timetravel`): a bounded
  per-frame snapshot ring `History<T>` and a `SceneRecorder` over it. Each
  rendered frame it records the settled `model` (an `Rc`-cheap `functor_lang::Value`
  clone) and, in lockstep, the physics fixed-frame the world reached. **Shared
  by both shells** — one tested impl; the producer hands in its `model` /
  `SteppedPhysics` / status.
- **Coupled seek, exact-or-refused** (`rewind_scene_to` / `seek_scene_to` on the
  `GameProducer` trait): restores model + world to a rendered frame, refusing
  (touching nothing) rather than landing them on different times when the two
  retention windows disagree. Non-destructive scrubbing (`seek_scene_to`) lets
  you drag back *and* forth; the future is branched only when play resumes.
- **Live triggers.** Desktop debug server `POST /rewind {"frame":N}` (#225) and
  the non-destructive `POST /seek {"frame":N}` with `/state.clock` (debug
  protocol v37, which the desktop app's transport bar drives); an egui
  scrubber overlay on desktop (`~` console toggle, hidden by default); a
  custom DOM/SVG timeline on web (index-functor-lang.html, outside the canvas —
  see the design note below).
- **PRs:** `History` primitive #218, per-frame model recording #219, coupled
  seek #222, `POST /rewind` #225, the scrubber + web parity #226.
- **Fuzzed.** `functor fuzz` (and `runtime/functor-runtime-common/tests/timetravel_fuzz.rs`
  over the examples) drives a game through seeded random play, pause, scrub,
  branch, and hot reload, checking after every step that model, physics, and
  clock agree on the frame, that a seek restores exactly what the frame
  recorded, and that replaying the input log from a branch reproduces the
  recorded future. See [Fuzzing](#fuzzing).

### Design decisions that emerged (diverged from the original plan)

- **Two rings, one clock — not a single frame-level `Simulatable`.** The model
  is `Rc`-cheap, so it uses a plain **snapshot-ring** (`History<Value>`, snapshot
  every frame, no replay → **scrubbing backward needs no determinism**). The
  physics world is expensive, so it keeps its existing keyframe+replay
  `TimelineLog`. They're coupled by a **shared rendered-frame clock**:
  `world_frame_history` maps each rendered frame to the fixed frame the world
  ended at. The master clock is the **rendered frame** (every game has one, even
  with no physics hook).
- **Reload is conditionally a history boundary.** Plain-data model snapshots
  carry no module IR, so their coupled model/physics/time history remains
  seekable under the new program — the common constant-tweak workflow keeps its
  full rewind window. Before swapping code, a scrubbed reload whose history
  contains a callable or opaque host value commits the selected frame as a
  conservative boundary. If the unsafe values existed only in the discarded
  future, the remaining plain-data prefix stays seekable; if an unsafe value
  remains at or before the selected frame, the rebound live scene seeds a new
  one-frame generation there and the UI marks the rest unavailable. Preserved
  snapshots are **new code over old data**, not
  a replay: a draw-only constant changes the whole retained past immediately,
  while a constant used by `tick` changes state evolution only after playback
  resumes. When the retained history and authoritative live model are entirely
  reload-safe plain data, reloading while scrubbed is non-destructive: the
  selected frame and recorded future both remain seekable. Resume is still the
  explicit branch point that discards that future, while the slider keeps its
  prior visual span as the new branch fills it.
  **Extrapolation is the deliberate exception for input-only model games:**
  after a safe reload at a scrubbed historical frame, it replays the
  plain-data input and exact frame-clock logs from the edited program's `init`
  through the newest retained frame once. Sparse edge input remains available
  from frame zero. Dense sampled snapshots record `pressedKeys`/`releasedKeys`
  and `mouse.pressed`/`mouse.released` exactly; a replay delivers them on their
  original fixed step, then future projection clears them while carrying only
  held levels and poses. Raw projected key/mouse events synthesize an edge for
  one projected step. Continuously sampled coeffects share the 900-frame
  model/world retention horizon; after their session origin ages out, reload
  deliberately keeps selected-snapshot semantics instead of replaying an
  incomplete prefix. The selected counterfactual model
  becomes the visible anchor and Resume branch; every later scrub is then an
  ordinary O(1) snapshot restore, and extrapolation projects from new-code
  history only. The reload status reports the rebuilt frame count and elapsed
  time; a broken replay-origin invariant reports a diagnostic instead of
  silently falling back to old-data semantics. Derived state from the old program (for example the platformer's
  already-launched vertical velocity) therefore cannot pull the edited
  trajectory back toward the recorded failure. Games with `update` or physics
  keep the selected-snapshot behavior; exact
  reconstruction there needs the fuller T7–T8 event/coeffect log.
  "Rewind shows the earlier *code* version" (the harder frontier
  where code-bearing snapshots retain or replay old code) remains deferred.
- **Input while paused belongs to the next frame.** The shells ignore window
  input while paused, but debug `POST /input` still delivers it — at the tail
  or parked on a scrubbed frame. It updates the live model at once and the
  input log records it on the next recorded frame, so Resume keeps it (sampled
  input arrives with that frame); a plain-data reload keeps it in the live
  model, not the paused frame's snapshot (an unsafe reload seeds its new
  generation from the live model). A seek or rewind discards it.
- **Playing on lets go of what is no longer held.** Before the first step after
  a pause, seek or rewind, the shell releases every key and mouse button the
  game was last told is down but that isn't held now
  (`protocol::release_stale_input`). The releases are logged like any input. A
  key pressed again while paused carries on.
- **`tts` is a game clock, not a wall clock.** Both shells own a shared
  `GameClock` (`functor_runtime_common::game_clock`) that produces each frame's
  `FrameTime`. Live, it ACCUMULATES the real frame delta (`game_time += dts`);
  paused (scrubber / debug `POST /time`), it FREEZES (`dts = 0`, `tts` held) so
  resuming continues from the freeze point instead of jumping forward by the
  paused wall-clock span; and it REBASES to a scrubbed frame's recorded `tts`
  when a time-travel branch resumes — on a resume-from-scrub, after a seek, and
  after `POST /rewind` — so `tts`-driven visuals (orbiting lights, `sin(tts)`
  motion) continue from the scrubbed scene time rather than snapping to "now".
  The shell reads the rebase target from `GameProducer::current_scene_tts`
  (the recorder's `current_scene_frame_tts`). `--fixed-time` / `?fixed-time` is
  an unconditional pin (every frame `{ dts: 0, tts: <const> }`) that bypasses
  accumulation, pause, and rebase — the deterministic golden-capture path.
- **Shared logic, platform-native UI.** The `SceneRecorder` (the hard part) is
  shared; the *UI surface* is per-platform: egui-in-canvas on desktop (no DOM
  there), a custom SVG timeline with accessible DOM handles on web
  (`functor_lang_scrub_*` wasm exports drive it). The web scrubber sits *outside*
  the game canvas, so its widgets never fight the canvas's pointer-lock.
- **Viewport is not history extent.** Web keeps recorded extent, visible
  viewport, selected frame, and extrapolation endpoint as separate values. A
  pause freezes the viewport; moving either handle never resizes it. A logical
  future beyond the viewport is clipped at the edge and reported as overflow.

It builds directly on three existing threads and should be read alongside them:
`docs/physics.md` (the `Simulatable`/`Timeline` seam this generalizes),
`docs/llm-native-editor.md` (which already frames rewind as an *authoring*
primitive, not just a debugging one), and `docs/debug-runtime.md` (the
frame-clock control that already exists). The surface is **Functor Lang-only** — the
F#/Fable pipeline has been removed (`docs/functor-lang.md`).

Inspiration: the [Tomorrow Corporation tech
demo](https://www.youtube.com/watch?v=72y2EC5fkcE) (whole-program time travel as
a first-class part of the runtime) and Bret Victor's *Inventing on Principle*
(tweak a constant, see the consequence across time immediately).

## The core idea

**Today's rewind rewinds physics, not the game.** Phase 6's `SteppedPhysics`
recorder records and replays only the Rapier `World` through a
`TimelineLog<World>`. The MVU `model` — which in a Functor game *is* the game
state (score, AI, spawn generation, animation timers, UI state, everything
non-physics) — is never snapshotted. Scrub back in `examples/physics` today
and the crate *poses* move, but any model-resident state stays pinned at "now."
That is correct for a physics demo and insufficient for a whole-game scrubber.

"Generic tooling across the scene" therefore has a precise meaning: **rewind the
model too.** The good news is that the codebase already anticipated exactly this.
The `Simulatable` trait carries the comment *"Physics is the first impl; the
whole game model (serializable + input-driven) could be a second later,"* and the
entire `Timeline` / `TimelineLog` / hybrid-keyframe machinery is already generic
over `S: Simulatable`. The only coupling to physics is the single `impl
Simulatable for World` plus `SteppedPhysics` being hard-typed to it.

### Why Functor Lang makes this nearly free

The Functor Lang model is an `functor_lang::Value` that derives `Clone`, is `Rc`-shared, and is
cheap to clone. Snapshotting the entire model every frame is `model.clone()`
into a ring buffer — and because Functor Lang values are immutable and structurally
shared, adjacent frames share every unchanged sub-tree, so the memory cost is
close to "what changed this frame," not "the whole model, 900 times."

The F#/Fable path could never do this cleanly: its hot-reload state is a `Box<dyn
Any>` (`OpaqueState`) bound to one dylib generation, opaque to the runtime and
not clonable-as-data from the shell. The in-process interpreter is the enabling
fact — the shell *owns* the model value and can version it directly. Whole-game
rewind is one of the concrete payoffs of the Functor Lang pivot
(`docs/functor-lang.md`).

### One frame, one clock

The clean north-star framing is a single **frame-level `Simulatable`** whose
`Snapshot` is `(model, worldSnapshot)` and whose `Command` is the frame's input
events. Its `step` runs one full MVU frame: drain inputs → `update` → `tick` →
physics reconcile + fixed-step → subscriptions/read-back. The model's evolution
is not independent of physics (game code reads `Physics.position` in `update` /
`draw`), so they must advance and seek together under **one frame index**. Today
physics owns its own frame counter and the model has none — unifying that clock
is a required step (Phase 1 below).

Cadence is an implementation choice the existing `TimelineLog` already supports:
the model half is cheap (`Value` clone → could snapshot every frame), the world
half is expensive (serde-JSON of the whole Rapier world → keyframe every N +
input-log replay, exactly as physics does today). A seek restores the nearest
keyframe ≤ target and re-steps forward replaying recorded commands — the same
path a live frame takes, so live and replayed frames stay identical by
construction (the invariant physics already proves with goldens).

## What exists vs. what's missing

| Piece | Status |
| --- | --- |
| Generic `Timeline`/`Simulatable`/`TimelineLog` (keyframe + input-log hybrid, `truncate_from` branch, bounded history) | **Shipped**, already generic (`physics/timeline.rs`) |
| Physics world as a `Simulatable` | **Shipped** (`impl Simulatable for World`) |
| **Model as a `Simulatable`** (snapshot = `Value::clone`, command = frame inputs) | *Missing — the core piece* |
| **Unified frame clock** coupling model + world (seek both to frame N) | *Missing — physics owns its counter; model has none* |
| Whole-game frame-clock pause/step/resume | **Shipped** as debug server `POST /time` (pins `dts=0`) — desktop only |
| egui backend in both shells (real `Context` + `Painter`, v0.34) | **Shipped** (`ui.rs`, both runners) |
| **egui receiving pointer input / clicks** | *Missing — `RawInput` is empty, every element `.interactable(false)`* |
| **Mouse clicks reaching game/overlay at all** | **Shipped** as the `mouseButton` hook (`Mouse.Left`/`Right`/`Middle`) plus held `mouse.buttons` on the sampled snapshot; projects explicitly choose captured free-look or visible absolute pointer input |
| Interactive UI (buttons with actions) | *Missing — `View` is `Empty/Text/Row/Column/Panel`, not parameterized over a message* |
| Web debug server / control channel | *Missing — but egui itself runs on web* |
| Serializable model (disk/wire) | *Missing (`Closure`/`HostData` aren't `Serialize`) — **not needed** for in-session rewind* |

Beyond the physics pieces in #215, the load-bearing gaps are exactly three:
**(1)** a `Simulatable` over the model, **(2)** a unified frame clock, **(3)**
pointer/click input plumbing. Everything else is already present or optional.

## Architecture: a shell-owned tool

**The scrubber is runtime-owned, not game-authored.** It is tempting to build the
overlay out of Functor's own UI primitives (dogfooding the interactive-UI
feature), but that couples shipping the tool to shipping a general UI-actions
capability. Instead:

- **The scrubber is shell-owned** — an egui panel on desktop and the shared
  DOM/SVG timeline on web. Both drive the generic `Timeline` directly, need no
  game-facing API, and require no game to opt in. "Always exposed in the browser
  / VSCode plugin" comes for free: the VSCode live preview is `functor run wasm`
  in a webview, so the shared web component serves both surfaces.
- **Interactive Functor Lang UI (buttons with actions) is a separate feature.** Functor Lang
  closures are storable, so a `Button { label, onClick }` `View` variant is
  natural; it needs egui fed real pointer input and a return channel into
  `update`. It is independently valuable and the scrubber is a good *second*
  consumer to dogfood it — but the tool must not block on it.

The shared substrate both want is the *same one thing*: **wire pointer position +
click into the runtime and into egui.** Do it once (Phase 2) and the shell
scrubber lights up immediately; game-facing interactive UI becomes a follow-on
that reuses the same plumbing.

**Toggle:** `~` (tilde) opens/closes the overlay natively — the Quake-console
convention devs already expect; TAB stays free for in-game use. On web / VSCode
the overlay defaults to visible.

```
        ┌───────────── Functor Lang game (functional core) ─────────────┐
        │  init / update / tick / draw / physics / ui  (pure)   │
        └───────────────────────────┬───────────────────────────┘
                                     │  inputs (Command)  +  Value model
        ┌────────────────────────────▼──────────── imperative shell ─┐
        │  FrameTimeline : Simulatable                                │
        │    Snapshot = (Value model, World snapshot)                 │
        │    Command  = frame input events                            │
        │    step     = drain→update→tick→physics step→read-back      │
        │  TimelineLog<FrameTimeline>  (keyframe + input log, bounded) │
        │  one frame clock  ·  seek(N) restores model AND world       │
        │                                                             │
        │  egui scrubber overlay ── drives ─► rewind/seek_to_frame    │
        │   (shell-owned; `~` toggle; default-on web/VSCode)          │
        └─────────────────────────────────────────────────────────────┘
            native: functor (in-process)  │   wasm: web-runtime (= VSCode preview)
```

## The determinism boundary

State it up front, because it decides how much of the tool needs the pure-replay
discipline:

- **Scrubbing backward needs no determinism.** Restoring a stored snapshot (model
  clone + world restore) is exact by construction. Plain pause + scrub-back works
  even for games that read the wall clock or do IO.
- **Replay-forward, branching, and the trajectory predictor need pure model
  evolution** — the model must be a function of `(prev model, inputs, physics
  read-back)` with no wall-clock, no unseeded RNG, no Http-dependent state. This
  is the same rule physics already enforces (`docs/physics.md` Determinism); the
  model must adopt it for those features.
- **Side-effecting effects during replay** (Http, Audio) must be suppressed or
  replayed-from-log, exactly as physics commands already are — a replayed frame
  must not re-fire a network request. Physics commands are already plain-data and
  recorded; the generic recorder extends the same treatment to the rest.
- **Replays are per-build, in-session.** Snapshots are live in-process values
  (`Value` + Rapier world), not serialized artifacts — fine for time-travel
  debugging and authoring, out of scope for persisting a timeline to disk or
  sending it over the wire. A data-native, serializable model (needed for that,
  and already flagged in `docs/debug-runtime.md` and `protocol.rs`) is a separate,
  larger effort and explicitly **not** required for anything here.

## Fuzzing

`functor fuzz` runs the time-travel fuzzer over any project, headless:

```sh
functor -d examples/physics fuzz                      # 4 seeds x 100 ops
functor -d . fuzz --entry walk --seeds 1 --ops 50 --mount 'ss2=~/ss2/sshock2.kpf!data/res/'
functor -d examples/physics fuzz --seed 3             # one seed
functor -d examples/physics fuzz --replay 'play:40:7 seek:back:32 rewind:oldest'
```

It loads the entry like `run` (external mounts included), then plays seeded op
sequences: play with random input, pause, resume, step, seek (back, oldest,
newest, past the end), drag past the end, debug rewind, hot reload, and
branch-and-replay (on a fork with recorded answers, then live). Input is what
the game reads: the `Key.*` constants its source names, mouse moves if it
defines `mouseMove`, XR sticks if its sampled input mentions `xr`. A hot reload
pushes an in-memory copy of the entry, either with an unused binding appended
(no-op) or with its first float constant nudged up by 1, 2 or 3. If the program
rejects the nudged value, the fuzzer checks that the old program and state stay.
Each run starts from an empty scratch save store, and `Effect.random` is seeded,
so a repro depends on its ops alone (`Effect.now` stays live). Project files are
never written, not even the generated `assets.fun`.

After every op it checks:

- no panic;
- each recorded frame is the selected frame + 1, with one physics step;
- model, physics, and clock agree on the selected frame;
- the input log holds what was fed;
- a seek or rewind restores the frame's model, world bytes, in-flight physics
  commands, and drawn frame (or, if its `draw` failed, a failing draw);
- a branch replay reproduces the recorded frames;
- a no-op reload changes nothing;
- with HTTP answered by a seeded fake transport (any game that calls
  `Effect.httpGet`/`httpPost`): no request is dispatched twice or without its
  op, none hangs (pending with nothing in flight or parked), a reload keeps
  every request in flight, and a fork replay dispatches nothing;
- with jobs on a seeded fake pool (any game that calls `File.load`,
  `Nav.path` or `Job.run`): no job is dispatched twice or runs without its
  op, none hangs, a re-dispatch never runs an op whose answer is parked, and
  a fork replay dispatches nothing (the pool also reports progress from held
  jobs, so replays must reproduce it);
- **every recorder participant**, after each record, seek and rewind: its range
  equals the seekable window (so a rewind truncates it to the target), and its
  live digest equals the digest it recorded for the frame. A new participant
  gets these checks by implementing `Participant::recorded_digest` and
  `live_digest`.

A failure is shrunk to a minimal op list. The command prints that list and a
`functor … fuzz --replay '<ops>'` line that reproduces it, then exits
non-zero.

## The event log: one spine, two directions

The pieces above keep collapsing into each other because they are one structure:
a **frame-indexed event log** where expensive state is sampled as **keyframes**
and everything cheap is an **event stream**. Snapshots are just a keyframe
optimization on top of an event-sourced timeline — the physics `TimelineLog` is
*already* keyframe + command-log, and the model's snapshot ring (T1) is about to
grow an input log (T6); those aren't two subsystems that rhyme, they're the same
pattern on two payloads. The "unified frame clock" is really "one event log, two
keyframe tracks."

What goes on the log follows a single rule — **record only the non-reproducible
inbound; recompute everything reproducible; suppress everything outbound**:

| Class | Examples | Timeline treatment |
| --- | --- | --- |
| Reproducible inbound | timers / `Sub.every` (from the frame clock), **seeded** RNG | recompute — don't record |
| Non-reproducible inbound | user input, http/ws **responses**, wall clock, unseeded RNG | **record + replay** |
| Outbound | the effects a frame issued (http / ws / audio) | **suppress + log** (never re-fire) |

Seeding RNG is what moves it from the record column to the recompute column (the
seed becomes one more plain-data timeline entry). **Direction is the whole rule:**
inputs and effect *responses* are inbound and get replayed; effects are outbound
and get suppressed. Because the log is plain data it **survives a hot reload**,
even though code-bearing model snapshots do not — which is exactly
what lets "tweak a constant, replay my recorded inputs, see if the jump now
clears the chasm" work.

**Responses** — HTTP, `playThen`/`preloadThen` completions, connection events —
are logged as deliveries, and a branch replay delivers them again (an origin
rebuild after a reload replays input only). A request's continuation waits in
the recorder's pending table, keyed by its occurrence (`OpId`), and an arrival
is delivered only if its op is still pending on the current branch. While
scrubbed, arrivals park and land on the branch's first frame; paused at the
newest frame they fold in at once (pausing pins the clock, not the network). A
pinned clock's zero-delta frames (`--fixed-time`) are not logged, so a replay
leaves their deliveries out, but a branch still re-parks them. A branch re-parks
the cut future's responses for the requests it keeps, and a reload rebinds the
waiting continuations. A branch is refused while a connection is open: the peer
does not rewind with us.

**Jobs** (`File.load`, `Nav.path`) are requests to a process-wide worker pool, and their
results are deliveries like responses: logged, so a replay or scrub hands back
the recorded bytes and never reads again. Results land at the start of a
played frame (while paused they wait); each producer has its own mailbox, and
a job reads through the project reader captured when it was dispatched. Every result carries its op's attempt, and one from an earlier
attempt drops. While a job with a key (for `File.load`, the path; for `Nav.path`, the
caller's key) is in flight, another of that kind with that key is dropped;
`File.cancel` or `Nav.cancel` first to replace it. Admission
and cancels see the frame Δ belongs to: while scrubbed, the shown frame. A
seek or branch that undoes a cancel restores the op, and one whose worker
stopped runs again from its saved request: the only re-run, sound because a
job is pure. A branch from before an answer re-parks it instead. History keeps
at most 256 MB of job results (each buffer counted once); past that, the window
starts at the delivery that crossed it. On the web jobs run inline at dispatch
(the page blocks), and `File.load` answers `Unsupported`.

**`Job.run(key, f, input, tagger)`** runs Functor code as a job. `f` must be a
top-level function (the checker says so; a closure built at run time is
answered with `Failed`). Values are `Rc`, so nothing of the session crosses: the
worker compiles the producer's current project itself (once per revision),
evaluates only the defs `f` reaches, calls it, and sends the result back as a
`Shareable` (an input or result holding a function is `NotShareable`). Job
code runs like a top-level value: file reads are fine, physics and UI reads
fail the job (the checker flags them too). `Job.cancel` stops evaluation within a few thousand calls. A hot
reload that changes the code `f` reaches stops the job and runs it again on the
new program, as the op's next attempt; otherwise (or once its result has
arrived) it is kept, and its result is delivered only if every file it read
still reads the same (else it runs again). A worker caches each function's
evaluated dependencies per revision; a data-file edit reloads, which starts a
new one. A panic is `Crashed`, and the worker thread is replaced.

**Progress.** Inside a job, `Job.report(fraction, value)` stores the attempt's
latest fraction in a slot (no messages, so a tight loop can't flood anything);
`Job.progress(key, tagger)` reads it once a frame with the other subscriptions
and delivers `tagger(fraction)` when it changed since the taggers last saw it.
Only a committed op in flight reports: a result lands earlier in the frame, so
progress never follows it, and a cancel stops it. Each delivery is logged, so a
replay or fork hands back the same messages and never reads a slot. A new
attempt (a reload, a restored cancel) gets a fresh slot, so the old attempt's
reports drop; a branch that cuts the progress last shown delivers the latest
again on its first frame.

**The load job.** A shell's first load (desktop startup, a Quest
`/load-project`) evaluates the top-level values on a loader thread while the
frame thread draws the loading screen: the game's `loading(progress, tts)`, or
the engine's spinner. Progress is defs started over all defs, or a
`Job.report` inside one, and the screen never shows it going back. The frame
thread links the project itself, then adopts each value that crossed (a
`Shareable`) and evaluates the rest the program reaches (functions, mostly; a slow one warns). The
loader keeps its last load, so the next reuses what it can. `loading` reads
nothing (the checker says so, and a read falls back to the spinner): it draws
before the values exist. A load that reads the physics world or UI slots at
top level runs on the frame thread instead. A failure keeps the running
program; on desktop, with none yet, the screen shows the error until an edit
fixes it. Runs that need fixed frame numbers (scripted input, captures, a fixed
clock) load before their first frame, and the web loads inline.

**A heavy hot reload keeps playing.** In an interactive shell (a windowed
desktop run, the Quest), a reload that would evaluate a heavy top-level value
(one that took over 50 ms last time, or one that reads files: a decode), or
that has spent 50 ms, stops before it and runs on the loader instead, which
reuses from its own last load. It reads no file on the frame thread: a value
that read files counts as changed there (the loader re-checks it), and a file
read defers the reload too.
The old program keeps ticking and committing frames meanwhile, so Δ at the swap
is one frame; when the load lands, it swaps in between frames like any reload,
model kept. Its push is answered then (pushes wait up to 180 s). A newer edit
or push supersedes it; a failure keeps the old program and reports. A push
during a new game's load restarts that load with the pushed files. Everything else reloads inline, as
before.

Two fidelity tiers follow, and they are why coeffect replay (T8) is a separate
phase from the input log (T6):

- **Pure replay** (same code) reissues the identical effect stream, so recorded
  responses replay **positionally** — exact and cheap.
- **Replay under a tweak** (the point of T6) can diverge: the changed model may
  issue a different request, so a recorded response must be **matched by identity**
  (method+URL+body / channel+payload) and a miss is marked **diverged** on the
  timeline, not fired live — firing live would break replay purity and can
  double-charge / duplicate-send. Divergence-as-a-visible-marker is the right
  LLM-native behavior, not a cop-out.

## The authoring experiences it unlocks

These are the reason to build it — and both reduce to the same primitive: *you
can snapshot and deterministically step the whole game forward.*

### Forked timelines, overlaid

Snapshot a frame, then let play continue two ways and show both at once. Once a
frame snapshot is `(model, world)`, a fork is just *keeping* the old future
instead of `truncate_from`-ing it, holding two model+world states, and calling
the pure `draw` on each. The only new **engine** capability is a render pass that
composites a second scene at reduced opacity (~50%). Everything else is already
there: two models, one pure `draw`, one blend.

### Trajectory preview — forward-ghosting (Inventing on Principle)

Tweak a constant, see the whole future at once. From the paused snapshot, step
the whole scene forward over a window (~2s by default) and show every division at
once: a **trail** of direction-of-travel arrowheads per mover, and/or
**chronophotography** — real-geometry copies of each mover at its future poses,
faded by age. It needs **no new scene-description API** — you call the existing
`draw` on each stepped state — and it derives every mover from the rendered
scene rather than one hand-picked entity. What it depicts is *transform* motion
across matching scene nodes: non-geometry change (animated lighting, materials)
and camera movement are outside it.

A screen-space variant (composite N whole frames at `1/N` weight, so static
geometry averages to itself and movers smear) was the original prototype. It was
removed: it pinned every copy at `1/N` opacity, capped divisions at the
compositor's 8 targets, and froze the camera — the scene-space overlays below
read better at every window, and the debug camera covers the "see the future from
elsewhere" case it was uniquely good at.

The scene-diff trail/strobe modes follow the same rule for both render families:
they traverse `Frame.scene` and every anchor `Frame.sprite_layers` scene, then
draw trail marks or faded copies back into the matching tree. Sprite layers match by
declaration index and nodes by structural path. When a list shifts, as scenery
scrolls out of view, a leaf whose place still holds its like counts as still. (So
do identical things that step exactly one spacing per sample; animated scenery
in a shifting list still reads as moving.) A mover's own path ends where its list
changes length. A future layer-count change
truncates every 2D track rather than cross-wiring it; same-count layer reordering
remains a positional-identity limitation until layers have stable ids. Sprite
copies use each future frame's art/material and fade by alpha, while marker size
scales with the anchor camera's visible world height. These overlays stay in the
anchor `Camera2D`'s world coordinates, so future *camera* movement is not itself
depicted — detach the debug camera to watch the projection from elsewhere.

One implementation point decides whether it looks right:

- **Replay recorded inputs, freeze the camera.** Forward-stepping replays the
  frame-indexed input log (see "The event log") for frames it has, then coasts;
  all divisions render with the *paused* camera so only world motion smears, not
  the view. If the future changes a pure-2D layer count, the preview truncates
  every track at that boundary rather than cross-wiring it. After a safe hot reload,
  an input-only model game with complete
  retained history first replays from the edited program's `init` to rebuild the
  complete retained timeline and adopt the selected frame; otherwise that
  snapshot can carry old derived state into every future sample even though the
  future loop itself is recomputed. Reconstruction is exact: a recorded key-up
  still lands on its original frame, so a character may stop over a gap under
  every edited constant. Pressing Resume branches at the selected frame and
  discards those future inputs. An optional **coast from here** / replay-cutoff
  control is deferred so authors can preview that branch without first resuming.

The "tweak a constant" half rides existing hot-reload: swap the `.fun` with the
model preserved, re-run the window, the preview redraws — so you can tweak a jump
impulse until the arc clears a chasm and *see* it clear before you resume. This is
the single most compelling demo in the set and it is within reach.

The screen-space compositor that the removed presentation used still ships for
**fork+overlay** (T5): it renders K scenes to K offscreen targets and averages
them with weights (K=2 at 0.5/0.5 from two branches). Forward-stepping and
compositing remain independent — the forward-sim (`ghost_frames`) feeds the
scene-space overlays directly.

### Both directions at once — the backward trail (T6e)

Extrapolation is **bidirectional**. With 🔮 on, the preview shows one
**symmetric window**: the same number of seconds *behind* the playhead as ahead
of it. The two halves are not the same kind of thing, and the UI says so:

- **Forward is projection.** The future half is simulated by `ghost_frames`, and
  it is a guess — right only as far as the replayed inputs and the current code
  are.
- **Backward is fact.** The past half is *reconstructed*, never simulated, by
  `history_frames`: it seeks the recorder's rings, and re-`draw`s each recorded
  model at its own recorded `tts` with that frame's recorded physics world
  scoped active. Nothing is re-stepped, so the marks land exactly where the game
  actually was — the same `DryWorld` discipline forward-ghosting uses for
  projected worlds, restoring recorded snapshots instead of stepped ones.

**Color carries the direction.** Past marks and strobe copies are **cyan**
(the scrubber rail's accent), future ones **pink** (the rail's future segment) —
so the scene and the timeline agree about which way is which. Trail arrowheads
are flat emissive in the exact side color, and they are the *authoritative*
direction signal.

Strobe copies are only approximately those colors, because a copy keeps its
source material: on a **textured** mover (notably 2D sprite copies, which fade by
alpha) the side color lands as a colour *multiply* over the texture rather than a
replacement, so the hue shifts toward the side instead of becoming it — an orange
sprite reads olive in the past and red in the future. The two directions stay
clearly distinguishable, which is the requirement, but don't expect exact cyan and
pink there, and don't rely on the strobe alone to tell direction apart on a
textured 2D game — that is what the arrows are for. Strobe copies are real geometry in the *mover's own*
material, so the direction tint has to **dominate** — at a light tint, past and
future copies of one object are indistinguishable and the two directions read as
a single muddy cloud. The tint keeps only a small fraction of the source color
(weight 0.8), enough to hint at what the copy is a copy of. Arrowheads on the
past side point along the *direction of travel* (i.e. toward the playhead), so
past and future read as one continuous flow through the present rather than two
trails pointing away from each other.

The backward window **clips, it does not extrapolate**: it stops at the oldest
recorded frame, and at the striped region an unsafe reload left unavailable. A
5-second window over 1 second of history simply shows 1 second, with the clipped
frame count surfaced on the handle exactly as the forward side already does at
the right edge.

Both scrubbers grow a mirrored endpoint handle, and **either handle sets the one
shared window** — drag one side and both resize. The seam is unchanged:
`setPreview({ enabled, seconds, rate, mode, presence })` still takes one
`seconds`, now read as the per-side window. `past: false` or `future: false`
leaves that side out.

**Cost.** The past half runs one `draw` per division and never advances the
*model* — but for a physics game it is not free: restoring a recorded world seeks
the physics `TimelineLog`, which replays from the nearest keyframe, so a pick can
re-step up to `KEYFRAME_INTERVAL - 1` fixed frames. Per division that is bounded
and independent of how far back the window reaches, but it means the backward half
can cost *more* than the forward half on a physics-heavy scene, not less.

The policy that makes this fine is caching, not cheapness. Both directions share
one cache keyed on the selected frame, window, rate, program revision, and timeline
generation. **Paused scrubbing — the hot case — recomputes only when one of those
actually changes**, so holding a paused frame costs nothing. Live play refreshes
both directions together on the same ~10 Hz cadence, never per frame. If the
backward half ever shows up in a profile, the fix is to restore once at the oldest
pick and walk *forward* through the picks (re-stepping only between consecutive
picks) instead of seeking each independently — deliberately not done here, since it
trades real complexity for a cost the cache already hides.

### The bar's grammar, and what a host page may say through it

The bar reads left to right as **transport, then ways to look**. Left of the rail
are the controls that move time (⏸ and ⏭); right of it are the two that change
how you see the frame time landed on — 📷 (the debug camera) and 🔮
(extrapolation). All three bars over the seam order it that way — the web
scrubber, the native egui one, and the sandbox's own chrono bar — so every
surface teaches the same layout.

Two affordances answer moments the bar previously left silent:

- **Paused input says so.** Pressing a game key against a paused clock used to do
  nothing at all, which reads as a broken page rather than a stopped one. The web
  bar raises a transient notice — *"Paused — ⏸ resume · 🔮 preview"* — naming the
  two controls that *do* respond. It is a scrubber-level `keydown` listener, not a
  runtime change, and it mirrors the host page's own delivery rule: a key counts
  only when it would have reached the game, so the bar's own chrome (arrow nudges
  on a handle, Enter on a button), focused text fields, the webview overlay, and
  shell-owned debug-camera navigation raise nothing. A pause that began under
  300 ms ago is silent too, so a host staging a moment programmatically doesn't
  flash it.
- **A host may point at 🔮 once.** `__scrub.setAttention({ extrapolate: true })`
  breathes a soft glow on the button (a static ring under
  `prefers-reduced-motion`). It retires permanently the first time 🔮 is used —
  an invitation, not a nag. The landing hero enables it at exactly one moment:
  when its staged pre-jump frame is parked and waiting for that click.

**Reset is a host action, not a scrubber feature.** `__scrub.setReset(handler)`
swaps ⏭ for ↺ and calls the handler; passing `null` restores ⏭. The scrubber
owns the button, never the meaning of "reset" — on the landing hero the handler
re-parks *that* demo's staged anchor (pause, then seek), which is knowledge only
the host has. It re-seeks the timeline and never touches the visitor's edits, so
↺ works the same over an edited or a broken program. The recorded ring is
bounded, so after a long resumed run the anchor is simply gone and `seek` would
clamp silently onto an arbitrary late frame; the hero checks the recorded range
first and re-records the jump when the anchor has aged out. The click latches
while that is in flight, since a second pause toggle would leave the demo
running. The sandbox and IDE pass no
handler and keep ⏭ unchanged.

### The presence ramp — the overlay arrives, it doesn't pop

Toggling 🔮 used to swap a dense field of marks and copies in or out between two
consecutive frames. That reads as a glitch rather than a state change, and it
gives no sense that the overlay is *additional* to the scene. So the whole
preview now fades: presence eases 0 → 1 (and back) over **0.28 s**, smoothstep
shaped, driving a multiply on every overlay material's alpha.

**Where presence lives is the load-bearing decision.** Both shells cache a
*built* `FramePreview` downstream of the forward sim and clone it per frame.
Presence is therefore:

- **not** in `PreviewOptions`, and **not** in either shell's cache key — it
  applies to the per-frame clone at apply time (`FramePreview::apply_all_with_presence`),
  so animating it never re-runs `ghost_frames` / `history_frames`;
- **not** in the overlay *builders* — a trail mark is still built at alpha 1.0
  and the walk scales it afterwards, for the same reason;
- runtime-*loop* state in each shell (`preview_presence` + the last on-mode).
  The wanted-flags don't move during a fade — the shell keeps computing and
  applying the **last on-mode** while presence is still above zero, because
  fading out needs geometry after the toggle already flipped — so the cache
  stays warm across the whole ramp.

At presence 0 the overlay is *absent*, not transparent: an alpha-0 subtree would
still write depth and occlude the scene behind it.

**Translucent 3D materials.** The 3D forward pass is otherwise fully opaque, so
fading needed a blend. A material whose constant color alpha is below 1 enables
straight-alpha blending for its own subtree and restores after; passes that
already own the blend state (2D sprites — which have always blended — and the
transparent-debug mode) are left alone. This is safe to key on because the
Functor Lang prelude *cannot express* a translucent 3D material (`Color.rgb` has
no alpha channel), so a translucent 3D material means the runtime's own overlay.

Two known limits are accepted at this tier:

1. **Overlapping overlay parts double-blend.** There is no depth prepass or
   back-to-front sort, so a mark's crossed arrowheads and its sphere core read
   slightly denser where they overlap.
2. **3D marks still cast shadows while fading.** Overlays ride the shared shadow
   pass, which has no notion of presence.

Both have the same fix, deferred as a follow-up: give the overlay its own
**constant-alpha pass** after the scene, modeled on the transparent-debug recipe
(depth prepass with the color mask off, then blend the nearest surface at a
constant alpha), and exclude the overlay subtree from the shadow pass. That
removes the double-blend and the shadows together, and makes presence a single
`glBlendColor` instead of a material walk.

**Overrides.** Tooling can PIN presence and skip the ease, for deterministic
mid-fade captures: `--preview-presence <f32>` natively and
`window.__scrub.setPreview({ presence })` on the web. In both, a **negative**
value means "no pin — resume the runtime's easing".

The ease itself runs on WALL-CLOCK delta and is deliberately *not* suppressed by
`--fixed-time` / `?fixed-time`, which pin the game's **pose**, not real time.
Captures stay reproducible anyway: the ramp is 0.28s and `--capture-time`
defaults to 2s, so the fade is long finished when the shot is taken. Keeping the
two independent is what makes the ease observable headlessly — sweeping
`--capture-time` across the ramp with `--fixed-time` held constant renders the
fade curve against a frozen pose.

## Deferred follow-ups: keep and reconstruct the old future

Today's stripe after Resume has a specific meaning: the selected frame became a
branch point, so the old suffix is no longer part of the authoritative run. The
slider keeps its old scale while new cyan history replaces that suffix, but the
old suffix itself is discarded. Two follow-ups can turn that honest placeholder
into a more powerful authoring tool:

1. **Persistent forks / ghost history (T5).** Instead of truncating the old
   suffix, retain it as an immutable alternative branch identified by its fork
   frame and code generation. Keep one branch authoritative, render alternatives
   dimmed or as ghosts, and let the user inspect, compare, switch to, or delete a
   branch explicitly. The ordinary linear scrubber should remain simple; branch
   controls appear only after a fork exists.
2. **Full event and effect record/replay (T7–T8).** Extend the frame log beyond
   keyboard/pointer input to include every non-reproducible inbound value and
   every outbound effect: subscription deliveries, HTTP/WebSocket requests and
   responses, audio commands/completions, random/time results, and physics query
   results. Replay supplies recorded inbound results and suppresses real outbound
   work, so scrubbing or rebuilding history never repeats a purchase, request,
   message, or sound. *Done:* the frame log records `Effect.now` / `random` /
   `Persistence.load` answers and every outbound intent (save, HTTP, sends,
   sounds, preloads) per occurrence; branch replay, ghosts and counterfactual
   rebuilds consume them positionally and report a divergence. Raycasts are
   recomputed against the restored world. Inbound deliveries (HTTP/WS
   responses, completions) remain.

Together these enable **reconstruction under edited code**: restore a keyframe
(or `init`), replay recorded inputs and effect results through the new program,
and retain the former run as a comparison branch. Same-code replay can consume
results positionally. Replay after an edit must match effects by stable identity
and place a visible divergence marker when the new program asks for a result the
log cannot supply; it must never silently fall back to performing the live
effect. Replaying literally from frame zero additionally requires retaining the
initial model/code revision and all environmental inputs, so keyframe-based
reconstruction is the incremental first step.

Today a safe scrubbed reload irreversibly replaces the retained old-code model
snapshots with the reconstructed timeline. That matches Resume's existing
"discard the future" philosophy, but it also removes the old outcome an author
might want beside the new one; T5 persistent forks are the intended comparison
and retention mechanism.

Reconstruction currently interprets the session log synchronously, so its time
is O(session frames); the reload status exposes the measured frame count and
elapsed time. Chunking/yielding long replays off the browser's interaction turn
is a follow-up once real-session telemetry shows the appropriate threshold.

The functional core should expose branch/event-log transitions as pure data and
tests; shells own persistence, actual effect execution, branch selection, and
the overlay/compositor. Required headless tests are: no duplicate side effects,
byte-identical same-code replay, deterministic branch reconstruction from a
keyframe, explicit divergence under a changed effect stream, and bounded branch
retention.

## LLM-native angle

The same machinery is an **authoring/observation primitive**, not just a player
toy — `docs/llm-native-editor.md` already makes this argument. Capture a session,
rewind to frame K, change game logic, replay, and diff the outcome is
*time-travel authoring / what-if iteration*; the golden-image tests are the
regression half of the same loop. Every phase below is buildable and verifiable
headlessly (pure Rust + Functor Lang, no GPU window) up to the point where pixels are
actually required (the overlay render and the screen-space compositor pass) — matching
the project's "design for agent verifiability" rule.

## Roadmap (small, stacked PRs)

| Phase | Scope | Status |
| --- | --- | --- |
| **T1. Coupled model+world recorder** | `History<T>` snapshot ring + `SceneRecorder`; per-frame model + physics-fixed-frame recording; `rewind_scene_to`/`seek_scene_to` exact-or-refused; live `POST /rewind`. Landed as a snapshot-ring + shared rendered-frame clock rather than a single frame `Simulatable` (see the design note). Headless integration tests. | **Shipped** (#218/#219/#222/#225) |
| **T2. Pointer/click input plumbing** | Feed real pointer `RawInput` to egui (desktop); DOM mouse for the web scrubber. `.interactable(false)` dropped for the scrubber panel. | **Shipped** (#226) |
| **T3. Scrubber overlay** | Draggable timeline (non-destructive scrub + branch-on-resume) + Pause/Step. **Desktop:** egui-in-canvas, `~` console toggle (hidden by default). **Web:** custom DOM/SVG timeline with two accessible handles, a frozen paused viewport, and input/reload markers. Game-owned mouse capture defaults on when captured hooks exist (`"mouseCapture": false` opts out). Independently, every project has a runtime-owned debug view while playing or paused: FPS/orbit for 3D/mixed frames, pan/zoom for pure 2D, plus a capability-filtered contextual drawer for transparent/normal/tangent materials, physics, authored-frustum, FOV, and game-UI diagnostics. Debug navigation never mutates game state/history or replaces the authored culling/portal camera. | **Shipped** (#226 + follow-ups) |
| **T4. Interactive Functor Lang `View`** | `View` gains an action-carrying node (`Button { label, onClick }`, storable Functor Lang closure); egui hit-tests and dispatches back into `update`. Independent of the scrubber (which is shell-owned) — a general game-UI capability. | Not started |
| **T5. Fork + overlay** | Keep-the-branch instead of truncate; hold two model+world states; a **screen-space compositor** (new fullscreen average pass at the tail of `render_frame`, reusing the double-buffered `RenderTargetBuffers`) renders each scene to its own target and averages them (K=2, weights 0.5/0.5). | Not started |
| **T6. Forward-ghosting (trajectory preview)** | A frame-indexed **input log** in the recorder (plain data, survives reload) + a headless deterministic forward-step (replay inputs, suppress effects) + scene-space trail/strobe overlays derived by diffing the stepped frames; wire to hot-reload for the tweak-a-constant loop. The *Inventing on Principle* demo. (The screen-space `1/N` compositor presentation was prototyped and then removed in favor of the scene-space overlays.) | Not started |
| **T7. Event timeline** | Record inputs *and* effects as one plain-data event log keyed by frame (inputs in / effects out); render them as markers on the scrubber; use the log to suppress-on-replay. Web now renders recorded inputs and reload boundaries; effect/coeffect markers and a unified cross-shell protocol remain. | **In progress** |
| **T8. Coeffect record/replay** | Record & replay effect *responses* (http/ws) so a recorded window re-runs faithfully. Pure replay is positional/exact; replay-under-a-tweak needs identity-matching + a visible **divergence marker** when a changed model asks for an un-recorded response (never fire live). | Later |

T1–T3 (the whole-game scrubber) are shipped. T5–T6 are the showstopper authoring
experiences — both now reachable because `SceneRecorder` can snapshot and
deterministically step the whole scene, and the renderer already has the FBO
machinery a compositor needs. T7–T8 generalize the timeline into an event log
(and make cross-tweak outcome-diffing — the LLM-native regression loop —
possible). The other recurring dependency, behind schema-migration across a
reload and richer `/state`, is a **structured / serializable / versioned model
state** (today the model isn't `Serialize`; `/state` is `Debug` text) — the
highest-leverage non-visual foundation.

## Prior art

- **Whole-program time travel**: the [Tomorrow Corporation tech
  demo](https://www.youtube.com/watch?v=72y2EC5fkcE) — time travel, live editing,
  and inspection as first-class runtime features, the north star for this doc.
- **Reactive authoring**: Bret Victor, *Inventing on Principle* (2012) — editing a
  value and seeing its effect across time immediately; the trajectory-preview
  target.
- **Deterministic rollback** (the engine lineage this reuses): GGPO / `ggrs` /
  `bevy_ggrs`, and the `Simulatable`/`Timeline` seam in `docs/physics.md` — the
  same restore-and-replay machinery, here generalized from the physics world to
  the whole frame.
- **Immediate-mode debug UI**: egui (already integrated in both shells) — the
  scrubber's rendering substrate; the work is feeding it input, not adopting it.
