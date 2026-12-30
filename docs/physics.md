# Physics design

Status: **the core roadmap is shipped** (Phases 1a–6, on the Functor Lang surface). This
is the design doc *and* the record of what landed; it builds on the same seams
as `docs/multiplayer.md` (effect queue, subs, the multi-instance test
harness) and supersedes the `Physics` stub in `docs/todo.md`.

### What shipped (as of 2026-07-05)

Rigid-body physics is live in `runtime/functor-runtime-common/src/physics/`
(pure Rust: `scene`/`world`/`timeline`/`driver`/`registry`), driven from the
**Functor Lang** game surface (`functor_lang_prelude.rs` `Physics.*`; the `functor-lang` skill is
the vocabulary reference). Every phase below is annotated **Shipped** in the
roadmap table; the highlights:

- **Declarative bodies** (`Physics.scene`/`dynamic`/`kinematic`/`fixed` +
  body-centered `rotateX`/`rotateY`/`rotateZ` + the
  divergence rule), **live reads** (`Physics.position`/`transformed`),
  **commands** (impulse/force/velocity/teleport), **raycast queries**, and
  **collision events** (`Physics.events`) — all on the Functor Lang prelude,
  native + wasm.
- **Determinism goldens**, the `Simulatable`/`Timeline` rewind seam, and a
  `--debug-render physics` collider-wireframe overlay (native).
- **Pause/rewind/replay is shell-owned**: the recorded drive powers the
  whole-game scrubber (docs/time-travel.md), which restores model + world
  together. The game-authored timeline effects this doc originally sketched
  (`Physics.pause`/`resume`/`stepOnce`/`rewindTo`/`timelineFrame`) shipped in
  Phase 6 and were later REMOVED once the scrubber superseded them — the
  F#-era sketches below are the archival design, not the live surface.
- `examples/physics` exercises the whole surface (K kick, R raycast,
  contact-flash; scrub time with the shell scrubber overlay).

**Not yet built:** the model-layer `Entities`/`Archetype` abstraction (5b),
networked physics (7a/7b — the `examples/orbs` demo), and cross-target
determinism (8, likely unneeded). See the roadmap table.

**Design-doc note:** the surface shipped on **Functor Lang**, so the F#-shaped API
sketches below (`physicsScape`, `DrawContext`/`Physics.View`, the token-keyed
query registry) are the **retained reference design**, not what runs — the
`## Surface: Functor Lang-first` section explains the pivot. Types and semantics map
one-for-one to the Rust engine; an F# surface would just need the boundary
plumbing Functor Lang's in-process interpreter made unnecessary.

## Goal

Add **rigid-body physics** to Functor in a way that fits the functional-core /
imperative-shell architecture, backed by **Rapier3d**. Three hard requirements
shape every decision:

1. **Functional surface.** Physics is described, not commanded: a pure
   `physicsScape : model -> PhysicsScene` declares the bodies that *should* exist,
   reconciled against a live world each frame — the same shape as `draw3d`
   (`Scene3D`) and `soundScape` (`AudioScene`).
2. **Local determinism.** Same binary, same inputs → same simulation,
   byte-for-byte — so we can rewind, replay, and (once the coordinator delivers
   on step time) verify in the multi-instance harness. *Local* (single-binary)
   determinism is sufficient for every scenario
   we target — replay, time-travel debugging, and both netcode modes (there is
   only single ownership at any time) — and Rapier provides it with default
   features. Cross-platform determinism is a **non-goal** (see Determinism).
   This still forces a fixed timestep and deterministic body ordering from day
   one.
3. **Rewindable + networkable.** Pause / rewind / replay locally, and — the north
   star — client-side prediction + server reconciliation for the multiplayer
   target (`docs/multiplayer.md`'s netcode epic). Both are the *same machinery*:
   restore an earlier state, re-simulate forward with recorded inputs.

Like rendering and audio, physics must be **drivable and observable headlessly**
(no GPU window) — it runs CPU-side in the shell and dumps to text/JSON.

## Design constraints (from the architecture)

- **Physics-as-shell, model-as-truth.** A Rapier world is a large mutable bag of
  solver state; it is *not* stored in the Functor Lang model. It lives runtime-side in
  `functor-runtime-common` as a cache/accelerator — exactly like the renderer and
  the audio voice registry. The model holds plain, serializable data; the live
  world is reconstructible from a snapshot or an input replay.
- **The effect queue is no longer persisted across hot reload** (see
  `multiplayer.md` / `effects-plain-data-invariant`). So physics *commands*
  (impulse/force/teleport — plain data) and *queries* (raycast/shapecast, which
  carry a `tagger`) are effects, not persisted state. *(This bullet describes
  the F# design where the tagger would ride a thread-local, dylib-bound token
  registry like HTTP. What shipped is simpler: Functor Lang runs in-process, so a query
  defers within the frame and its tagger is applied post-step directly — no
  token registry, no cross-reload dangling. See `## Surface: Functor Lang-first`.)*
- **Subs are recomputed each frame and not persisted.** Collision/contact events
  and the per-frame step read-back are delivered as `Sub`s, matched across
  recomputations by their decoder identity.
- **Fixed timestep, always.** The game `tick` receives a variable `FrameTime.dts`.
  Physics must **never** step Rapier with variable dt (nondeterministic +
  unstable). The shell accumulates real dt and steps the world in fixed
  substeps, carrying the remainder.

## Architecture

```
        ┌──────────────────────── F# functional core ────────────────────────┐
        │  physicsScape : model -> PhysicsScene   (WHAT bodies should exist)   │
        │  update/tick  -> effect                 (impulse/force/teleport,     │
        │                                          raycast tagger, rewindTo)   │
        │  subscriptions-> Sub                     (collisions, step read-back)│
        │  draw3d : model -> DrawContext -> Frame  (C: ctx.physics view query) │
        └─────────────────────────────────┬───────────────────────────────────┘
                                           │  (thin Emit shims, JSON over boundary)
        ┌──────────────────────────────────▼──────────────── imperative shell ─┐
        │  WorldRegistry      — WorldId -> live Rapier world (singleton = id 0)  │
        │  reconcile()        — diff PhysicsScene vs live bodies, keyed by tag   │
        │  fixed-step driver  — accumulator; step(dt, cmds) -> events            │
        │  Timeline (trait)   — TimelineLog: keyframes(n) | snapshot_ring | replay_only │
        │  Simulatable (trait)— snapshot / restore / step  (Rapier serde)        │
        └───────────────────────────────────────────────────────────────────────┘
            native: functor (in-process)      │   wasm: web-runtime bundle
```

- **`physicsScape` → `reconcile`** is `audio::reconcile` with a feedback edge:
  spawn new tags, despawn gone tags, update changed declarations. Deterministic
  order (sort by tag), not hash-map order.
- **Read-back is "C with A"** (below): `draw3d` queries the stepped world via an
  explicit `Physics.View`; a `Physics.synced` sub is the opt-in path to fold
  specific tags back into the model when gameplay needs them.
- **The `Simulatable` / `Timeline` seam** keeps the rewind strategy swappable and
  is the same machinery client prediction uses.

## Surface: Functor Lang-first

**The game-facing surface lands in Functor Lang, not F#** (decided 2026-07-03; see
`docs/functor-lang.md` — Functor Lang is now Functor's only game-logic layer). The design below is unchanged — declarative scene, divergence rule,
commands, subs — but the shipping vocabulary is the Functor Lang prelude
(`functor_runtime_common::functor_lang_prelude`, documented in the `functor-lang`
skill):

```functor
let crateTag = Physics.tag("crate")            // branded identity: declared once,
                                               // the VALUE used at every site

let physics = (model) =>                       // OPTIONAL game hook
  Physics.scene(Vec3.make(0.0, -9.81, 0.0), [
    Physics.fixed(Physics.tag("ground"), Physics.box(20.0, 0.2, 20.0)),
    Physics.dynamic(crateTag, Physics.box(1.0, 1.0, 1.0))
      |> Physics.rotateY(Angle.degrees(30.0))
      |> Physics.at(Vec3.make(0.0, 5.0, 0.0)),
  ])

let draw = (model, tts) =>
  Frame.create(camera,
    Scene.cube() |> Scene.lit(Color.rgb(0.8, 0.5, 0.2)) |> Physics.transformed(crateTag))
```

Body transforms are subject-last. `body |> Physics.rotateX(x) |>
Physics.rotateY(y)` stores `qY * qX`: the outer pipe applies last in world
space, matching the `Scene.rotate*` rule. Rotation is around the body's center
and boxes use their local axes, so fixed ramps and rotating kinematic obstacles
need no special shape. `Physics.cylinder(h, r)` is a flat-capped cylinder of
half-height `h` and radius `r` along the body's local Y axis, parameterised like
`Physics.capsule`; it covers the volume of `Scene.cylinder() |>
Scene.scaleXYZ(2.0 * r, 2.0 * h, 2.0 * r)` (the unit `Scene.cylinder` is 1
tall, radius 0.5). Rotate the body to lay it on its
side as a wheel or log. Angles are branded values—bare numbers are rejected.
`Physics.heightfield` remains translation-only because `Scene.terrain`
rendering cannot rotate; applying any `Physics.rotate*` modifier to one is a
teaching error. `Physics.fusedRoom(tag)` — the mixed-reality room fused from
the headset's depth, as colliders (see `docs/vr.md`) — is already in world
space, so `Physics.at` and the rotations are errors on it.

Functor Lang dissolves the read-back boundary problem outright: the interpreter runs in
the **shell's own process**, sharing the crate statics that hold the physics
world — so `Physics.position(tag)` / `Physics.transformed(scene, tag)` are
direct reads of the live stepped world (frame order: `tick` → `physics`
reconcile+step → `draw`). The dylib producers could never have this: the game
dylib links its own copy of `functor_runtime_common`, so its statics are not
the shell's, and a view would have to cross as per-frame data. The F# sketch
below is retained as the reference design (types/semantics match the Rust
engine one-for-one); an F# surface would need that data-crossing `DrawContext`
plumbing and is deferred indefinitely.

Because these are direct reads and not a `draw`-only view, they are valid in
**any** entry point — the `physics` hook included. One rule covers all of
them: **a physics read answers with the LAST stepped world**. Everything that
runs before this frame's step — `tick`, `input`, a pre-step `update`, and the
`physics` hook itself — sees the previous step; only `draw` (and the post-step
`update`s driven by a `Physics.raycast` tagger or a `Physics.events` message)
sees the world this frame just stepped. That one step of read latency is
inherent to read → decide → step.

Alongside `position` the
same class provides `Physics.linearVelocity(tag)` and the synchronous ray
queries `Physics.cast` / `Physics.castExcluding` — together the
read-decide-write triple a character controller needs, all inside one frame:
`tick` reads, returns a command effect beside the model, the drain queues it,
and the next step applies it — normally this frame's, though a frame whose 60 Hz
accumulator is short of a full step does not step at all, and the command lands
on the following one.

Read semantics worth knowing: physics reads of a missing tag are **loud
spanned errors** — games read only tags their `physics` hook declares
(`Physics.pose` alone answers `Option.None`). (An
Option-shaped variant return is possible now that Functor Lang has `match`; loud
remains the default because a missing declared body is a bug, not a case.)

### Static worlds: `Physics.memo`

`Physics.memo(key, deps, builder)` builds a group of fixed/kinematic bodies
once, under `Scene.memo`'s rules (plain-data deps, builder reads only deps,
runtime-owned cache, rebuilt once after a hot reload). The group is one
`Arc`-shared `BodyGroup` in the declared scene, so an unchanged group costs:

- **interpreter:** the memo hit, no builder run;
- **reconcile:** a pointer compare against `World.groups[key]`, no per-body
  diff (`World::reconcile_stats`);
- **command log:** one `Arc` per recorded `DeclareScene`, not a copy of every
  body;
- **keyframes:** the declared cache and tag maps are copy-on-write, so
  keyframes share them while declarations hold still;
- **rapier:** the group's fixed bodies are fused (below), as flat ones are.

`World.groups` is world state, so checkpoints, rewinds and seeks restore it with
the bodies; a seek can't leave a stale fast path. A changed group diffs its
bodies by tag; a rebuilt-but-equal one (after a reload) does no rapier work.

**Fusing:** still, solid, convex fixed bodies (box, sphere, capsule or
cylinder; no velocity, not a sensor), flat or in a group, become parts of one
compound collider per material and 16 m grid cell (of the declared position) instead of
a rigid body each. Fixed–fixed pairs then never reach rapier's broad phase,
which otherwise re-checks every overlapping pair each step, and they add no
per-body rapier state to keyframes. Reads, raycasts, shape casts (`exclude`
included), contact and sensor events and `teleport` still address each body by
tag. Within a compound, unrotated boxes that share a whole face or overlap
with the same cross-section (a tiled floor or wall) collide as one larger box,
so a body sliding across them meets no seam; a contact on such a box reaches
the tiles its contact patch meets. Cell edges stay seams (as between two
separate boxes). Changing, adding or removing one (or a `teleport`) rebuilds
its cell's compound, so a fixed body that moves every frame belongs kinematic.
Kinematic, sensor and mesh bodies stay bodies. Fusing depends only on the declarations,
so a memoized world stays byte-identical to the same bodies declared flat.
A compound orders its contacts differently from separate bodies, so a scene's
trajectories differ slightly from an unfused run. A `snapshot`/`restore` round trip of
a body touching several parts is equal in value, not bytes: parry keeps a
compound's per-part contact cache in a hash map, whose order the round trip
may change (lookups only, so the simulation is unaffected). Checkpoints clone
the map, so in-process restores stay byte-exact.

**Tag ownership:** a tag belongs to one flat body or one group. `Physics.scene`
rejects a flat body reusing a group's tag, two groups sharing a tag, and a key
used twice. Commands and reads address group bodies by tag.

### Cold start: the world is primed from `init`

At session start — and at every model reset (restart), but **not** on hot
reload, where the world survives with the model — the runtime evaluates the
`physics` hook once on the INITIAL model and reconciles that declaration with
**zero simulation steps**. So frame 1's pre-step readers (`tick`, and the hook
itself) answer with the initial declared poses instead of raising against a
world nothing has declared yet. This is what games used to hand-roll as a
`started: bool` first-frame guard; those guards are now dead weight
(`examples/terrain` and `examples/physics-controller` lost theirs).

The prime is the ONE hook evaluation with no stepped world behind it, so it has
its own small rule: **inside the prime, a body read answers the identity pose**
(the origin, zero velocity) rather than raising — a hook that derives one
body's declaration from another's pose can therefore bootstrap. The hook is
then evaluated a SECOND time, outside that rule, so a derived pose is declared
at its real value before the first frame (otherwise it would be primed at the
origin and jump on frame 1, which the divergence rule would turn into a
teleport). Both passes are declaration-only and neither reports: a hook broken
at startup surfaces on frame 1 through the degraded path below. From frame 1 on
reads answer the real world, and an unknown tag (a typo, an undeclared body)
raises exactly as it always did — with one exception for drawing: while the
world hasn't stepped since a seek, rewind or hot reload (a scrubbed frame from
before a reload added the body), `Physics.transformed` draws the node
translucent at the origin instead, warning once per tag. Pose reads still raise.

⚠️ **Priming answers body reads, not ray queries.** `Physics.position` /
`linearVelocity` / `transformed` read the primed poses on frame 1, but rapier's
broad phase ingests colliders **at the step**, so `Physics.cast` /
`castExcluding` still report a miss until the first substep has run — a
grounding probe therefore answers from frame 2. That is one frame of "not
grounded" at spawn, which is what a character in the air reads anyway; forcing
a broad-phase update outside the pipeline would risk the determinism the
Timeline depends on, so priming deliberately does not.

Priming is deterministic — a pure function of `init` — and it lands *before*
the timeline records anything, so the frame-0 keyframe already contains the
primed world: rewind, seek, and replay reproduce it byte-identically, with **no
new entry in the recording format** (`physics/driver.rs`'s
`SteppedPhysics::prime`).

### When the hook errors: degrade, don't wedge

An error raised inside the `physics` hook (or a return value that is not a
`Physics.scene`) used to stop reconciliation permanently: zero steps, so the
declaration was never reconciled, so the next frame's read raised the same way
— forever, taking `draw`'s `Physics.transformed` down with it.

Now the frame **degrades**: the world KEEPS the previous frame's declaration
and keeps stepping (the frame records no `DeclareScene`, which replays exactly
as it ran), and the teaching error is surfaced ONCE — the same discipline as
hot reload's broken edit, which keeps the old program running. A hook that is
broken from the very first evaluation has no previous declaration to keep, so
its world stays empty; it is still loud, and the rest of the game still runs.

Capture gotcha: `--fixed-time` pins the clock with `dts = 0`, so physics never
steps under it — a physics golden captures a *settled* scene via plain
`--capture-time` (rest poses are reproducible) rather than the fixed-time path.

### Triangle meshes: `Physics.trimesh`

`Physics.trimesh({ positions, triangles })` is a `shape` for level geometry
(floors, walls, ramps), in `Model.skinned`'s byte layout: f32 `x, y, z` per
vertex and u32 index triples. It composes with `Physics.at` and the rotations
like `box`, and works only on `fixed` and `kinematic` bodies — a dynamic one is
a teaching error. Rays and contacts report the body's tag.

- **Built once per value.** The shape holds the validated data in an `Arc`,
  and the rapier BVH is built lazily on first spawn and kept there. Re-declaring
  the same value every frame is a pointer compare; keyframes, rewinds and seeks
  clone the world, whose colliders share that BVH. A hot reload re-evaluates the
  data into an equal value, which reconcile treats as unchanged. Build it in a
  top-level `let`: each call copies and validates the bytes.
- **Validation** names the field: an out-of-range index, a non-finite position,
  or no triangle with any area. Zero-area triangles are dropped.
- **Surfaces, not a solid; contacts are one-sided.** Internal edges are fixed
  (`FIX_INTERNAL_EDGES`) so a ball rolls across shared edges without hopping.
  That makes a face collide only from its front, the side its triangle winds
  counter-clockwise: a body behind it passes through. Rays hit both sides, so a
  ray from inside a closed mesh hits the far wall. Without edge fixing contacts
  would be two-sided, but a 25 cm ball rolling at 6 m/s hops ~3 cm at every
  shared edge.
- **Tunnelling.** A fast, small body can end a step past a thin surface.
  Continuous collision detection (`Physics.continuous`) is a follow-up.
- **`rayHit.triangle`** is the hit triangle's index in the source
  `triangles` data (dropped degenerate triangles don't shift it), or -1 off a
  trimesh, so a game can look up per-triangle data such as a material.
- **`Physics.shapeCast(shape, origin, dir, maxDist)`** sweeps an unrotated box,
  sphere, capsule or cylinder and answers with the same `rayHit`: `distance` is how far
  the shape travelled, the point and normal are on the surface it touched. Like
  rays, shape casts hit both sides of a face; only contacts are one-sided. For
  a trimesh, `triangle` is the face under the contact point (on a shared edge,
  either neighbour). A sweep that starts overlapping something hits it at
  distance 0 unless it moves out of it. `Physics.shapeCastExcluding(tag, …)`
  ignores one body, for sweeps from a character's own position.
- **`Physics.sweep(shape, fromPose, toPose, filter)`** sweeps a box, sphere,
  capsule or cylinder between two `Camera3D.mappedPose`s (the basis `Scene.atPose` draws
  with), turning at a steady rate about its centre on the way: rapier's
  nonlinear shape cast over the step. It answers `Option.t<sweepHit>`, the
  `fraction` of the motion at the first touch plus point, normal and tag.
  `filter` is `SweepFixed`, `SweepNotKinematic` or `SweepAll` (sensors
  never). A start overlap hits at fraction 0 only when the motion presses
  deeper at the contact (rapier on its own lets a shape press up to its
  thickness in, a CCD tolerance), and a motionless sweep is an overlap test.
  Rapier has no turning cast against a heightfield or the fused room's floor,
  so there the motion is a chain of linear casts, each holding its start
  rotation: a turn is followed to within 5 mm (at most 256 steps, so coarser
  for a long prop turning far), not exactly.

### One grid to draw and collide with: `Physics.heightmap`

`grid |> Physics.heightmap(w, h, d)` is a shape with exactly the triangles of
`Scene.heightmap(grid) |> Scene.scaleXYZ(w, h, d)`: both build their mesh from
one index and sample function, so a ball rests on what is drawn. It is a
`Physics.trimesh` underneath, so the section above applies: fixed or kinematic,
one-sided, built once per value, reused by rewinds and re-declarations. Being
one-sided, ground that rises past a body's centre (an edit to the heights, say)
leaves the body below it, falling: lift the body too, with `Physics.reset`.

`Physics.heightfield` is the other source of heights: an image, through a
`Terrain.t`, streamed and drawn with levels of detail. A grid the game computes
has no image to load, so it takes this road instead.

`examples/physics` has a curved bank made this way: kick the ball and it rolls
up the bank and back.

### Several shapes in one body: `Physics.compound`

`Physics.compound([{ shape, pose }, …])` is a shape made of boxes, spheres,
capsules and cylinders, each at a pose in the body's own axes
(`Quat.toMappedPose(position, Quat.identity)` for an unturned one). A dynamic cup,
hammer or table needs it: `Physics.trimesh` has no volume, and separate bodies
don't move together. (Level geometry doesn't: fixed bodies already fuse, and a
cup that never moves can be five of them.)

| | |
| --- | --- |
| Identity | one body, one tag; queries, commands and events never name a part |
| Mass | parts by volume at one density, an overlap counted twice; `Physics.mass` sets the total and keeps the balance |
| Centre | `Physics.at` places the origin, wherever the centre of mass is; it turns about its centre of mass |
| Material | friction and restitution are the body's |
| Sensor | the body's; every part detects, a gap between parts doesn't |
| Contacts | one per pair of bodies, in `Physics.events` and in `GET /physics`, however many parts touch |
| `GET /physics` | one body, at its origin's pose |
| Changing it | rebuilds the body where it is, moving as it was; the same parts from a fresh list change nothing |

It is one rapier compound collider, so pairs of bodies cost one broad-phase
entry each and only the parts near a contact are tested. An empty list, a
trimesh part and a nested compound are teaching errors, and `Physics.shapeCast`,
`Physics.sweep` and `Physics.character` still take a single solid.

`examples/physics` has one: a tub that catches the ball, drawn from the same
list as its shape.

### Held props: full poses and spin

A body can sit at the same `Camera3D.mappedPose` its visual draws at, read
that pose back, and be thrown spinning:

- **`body |> Physics.atPose(pose)`** sets position and full orientation in
  `Scene.atPose`'s basis (the shared `MappedTrackingPose` helper; local `+Z`
  along `forward`, `+Y` along `up`). It replaces `Physics.at` and any rotation
  piped before it. The declared quaternion is canonical (`w ≥ 0`); a
  kinematic target is flipped onto the live pose's hemisphere, so a held prop
  turning past 180° takes the short arc.
- **Divergence, as for `Physics.at`:** a dynamic body takes the pose as its
  spawn pose and is teleported only when the declared pose changes; a
  kinematic body redeclared at a new pose each frame gets it as its
  next-step target, so it shoves what it sweeps through with its linear and
  angular velocity. A released prop is therefore declared at a pose kept in
  the model (where it was let go), never one read back each frame.
- **`Physics.pose(tag)`** reads the live stepped pose as an
  `Option.t<Camera3D.mappedPose>` (`impure[physics]`), `None` for a tag not
  in the world: drawing `Scene.atPose` at its `Some` pose puts a visual where the body is, and
  `pose(t)` after `atPose(p)` is `p` within float error.
- **`Physics.setAngularVelocity(tag, w)`** is a command like `setVelocity`
  (world-space axis × rad/s), applied after reconcile. Spin has no
  declaration field, so nothing in reconcile reverts it; a structural rebuild
  keeps it. Dynamic bodies only: an upright one warns rather than turn
  forever.

A release is one frame: declare the held prop `dynamic |> atPose(released)`
and return `Effect.batch([setVelocity(t, v), setAngularVelocity(t, w)])`.
Without the commands the body keeps the kinematic velocities it had.

### Putting a body back: `Physics.reset`

`Physics.reset(tag, { pose, velocity, angularVelocity })` is one command that
writes a dynamic body's pose (a `Camera3D.mappedPose`) and both velocities: a
respawn, a re-tee, a new throw.

- **Whole or not at all.** It applies after reconcile, before the first
  substep, so a frame shows the old motion or the reset, never a moved body
  that still carries its old velocity or spin. It is one entry in the recorded
  command list, so replay and rewind land the same way.
- **On a frame that takes no step** it stays queued, through a hot reload too
  (queued commands belong to the world). A declaration changed in the same
  frame, or a body the reload rebuilt, takes the reset last.
- **It drops what was queued before it** for that body: a force or impulse from
  earlier in the frame goes with the old motion. Commands queued after it apply
  on top.
- **The declaration is untouched**, as with `teleport`, so redeclaring the body
  unchanged doesn't move it back.
- **Dynamic bodies only.** On any other it warns and does nothing. An upright
  body takes the pose and velocity; a non-zero `angularVelocity` warns.

`Effect.batch([teleport, setVelocity, setAngularVelocity])` lands in one step
as well, but keeps the body's rotation and any force queued before it.

### Characters: `Physics.character`

`Physics.character(tag, capsule, { stepHeight, maxSlope, snap, offset })` is a
kinematic capsule body, and `Physics.move(tag, v)` walks it by up to `v`
metres at the next step, using rapier's character controller:

- **Collide and slide** against every other body except sensors, of any shape
  (trimesh, box, heightfield). Every move is swept, so a character can't
  tunnel through a thin wall at any speed, from either side of a trimesh face.
- **Slopes** up to `maxSlope` are climbed and held; steeper ones slide the
  character down.
- **Steps** up to `stepHeight` are climbed by a probe: when a grounded move is
  mostly blocked, lift by the headroom, move past the riser, and drop onto a
  walkable tread the capsule fits on. Rapier's own autostep isn't used: it
  needs a wall-like hit, and a capsule meets a step's edge with its rounded
  bottom. The probe moves the capsule forward by its radius plus a margin, more
  than one frame's walk (a visible hop, and a one-step velocity spike against
  dynamic bodies): a shorter hop leaves the rounded bottom on the edge, and the
  capsule slides back off.
- Each move runs as a horizontal pass then a vertical one: one combined move
  stalls whenever the capsule sits just inside its `offset` gap. A grounded
  move that isn't upward then follows the ground down by up to `snap`
  (rapier's own snap is per pass, and the walk pass never moves down).
- **Grounded** means the last move wasn't upward and ended resting on an
  upward-facing contact whose face is no steeper than `maxSlope` (found by a
  short ray at the contact, so a capsule rolling off a ledge's edge stays
  grounded). It updates only when a step runs, so at 90 Hz a tick can read the
  previous step's value: reset the vertical speed only when it isn't rising.
- **Query latency.** Moves run before the step, against the broad phase the
  last step built, like `Physics.cast`: a body declared this frame is invisible
  to this frame's moves, including the level on the very first frame.

**State.** The character's position and `grounded` flag are world state, so
keyframes, rewinds and seeks restore them, and moves are recorded commands, so
replay is bit-exact. `Physics.grounded(tag)` is whether the last move ended on
walkable ground. The game keeps intent and vertical speed in its model:

```functor
let vy = (if grounded && model.jump then jumpSpeed
          else if grounded && model.vy <= 0.0 then 0.0
          else model.vy) - gravity * dt in
(next, Physics.move(playerTag, Vec3.make(vx * dt, vy * dt, vz * dt)))
```

`examples/character` is the worked level (stairs, a ledge too tall, ramps, a
wall; keyboard and VR thumbsticks).

A character needn't walk. `examples/hoverbike` hovers one: four downward
`Physics.castExcluding` probes feed a spring/damper controller that owns the
whole velocity, vertical included. Its capsule rides well above the ground, so
`grounded`, `snap` and the step-up never engage (it sets `snap` and
`stepHeight` to 0 anyway), and `Physics.move` only collides and slides it
against walls and props. Where a move comes up short, the game adopts the
velocity the move achieved, so the bike slides along a wall instead of pushing
into it. It rides a `Physics.heightfield` dune course and holds still after
each spawn until every probe has hit: a heightfield's collider appears only
once its heightmap decodes, so on a cold load the first probes miss.

### Explosions and force volumes

`Physics.explode(center, radius, strength)` is one command effect that pushes
every dynamic body whose collider comes within `radius` of `center`.
`Physics.explodeWith(center, radius, strength, { falloff, lift })` picks the
falloff and an upward bias.

- **Range and push.** The distance is to the body's nearest collider point,
  and the impulse lands there: a face-on hit pushes, an off-centre one also
  spins. The direction is from the centre to the body's centre of mass, plus
  `lift` up, renormalized, so lift redirects the push without adding to it.
- **Falloff.** `strength` (N·s) at the centre fades to zero at `radius`.
  `Linear` (`1 − d/r`, the default) makes the radius read as the radius:
  bodies near the edge still visibly move. `Quadratic` (`(1 − d/r)²`) keeps
  the edge nearly still and concentrates the blast close in.
- **Who moves.** Dynamic bodies only, so kinematic characters and fixed level
  geometry are untouched, and sleeping bodies wake. There is no tag filter: the
  body kinds already exclude players and the level, and `Physics.applyImpulse`
  covers a hand-picked set.
- **Determinism.** It is a `PhysicsCommand`, recorded in the frame's command
  log like `applyImpulse`, and bodies are visited in tag order. Seeks and
  replays repeat it exactly.

`Physics.forceVolume(tag, { center, size, force, turbulence, drag })` is a
scene entry, not an effect: declared in `Physics.scene`'s list, reconciled
with the bodies, and world state, so a degraded frame keeps it and a seek
restores it. Every fixed step it gives each dynamic body whose centre of mass
is inside the world-axis box `force × FIXED_DT` of impulse, plus a gust, minus
`drag × velocity × mass × FIXED_DT`.

- **Force, not acceleration.** Mass is the body factor: one draft slides a
  0.03 kg card and leaves an 8 kg chair alone. No per-body wind attribute.
- **Turbulence** is the peak gust per axis in newtons: two sines per axis at
  0.4–2 Hz, phases and rates hashed from the volume's and the body's tags.
  Smooth rather than per-step noise, so cards sway instead of buzzing, and a
  pure function of the world's frame number, so replays gust identically.
- **Drag** is linear damping that applies only inside the volume, independent
  of mass: an updraft that slows a falling card.
- **Paper** is mostly the game's job: a light, flat box with
  `linearDamping` (~1) and `angularDamping` (~0.6) drifts and settles. True
  aerodynamic lift is out of scope.
- **Sleep.** Only awake bodies are pushed, so a crate the draft can't move
  settles and sleeps; gusting paper keeps itself awake. Declaring, changing or
  removing a volume wakes the sleeping bodies in its box, so a fan switching
  on blows what was resting there, and one switching off drops what it held.
- **Cost.** O(volumes × bodies) per step, zero without a volume.

`examples/blast` is the demo: E blasts a crate pile, and a fan volume blows
paper cards down a lane.

## API (F# — reference design, deferred)

**Per-frame draw context.** `draw3d` takes a `DrawContext` record (not a bare
`FrameTime`), destructured at the call site. This is the per-frame *extension
point*: physics arrives as a field, and future per-frame reads (the backlog's
polling `Input.State`, etc.) slot in as new fields with no further signature
churn. The view is a live handle, not serializable, so it rides in the context
record assembled at the draw call site — not inside `FrameTime`, which is
marshalled through `JsValue` on wasm.

```fsharp
type DrawContext = {
    time:    Time.FrameTime
    physics: Physics.View      // read handle to the frame's stepped world (world 0)
}

draw3d : ('model -> DrawContext -> Graphics.Frame) -> Game<'model,'msg> -> Game<'model,'msg>
```

**Description — `physicsScape`** (new hook on the `Game` record / `GameBuilder` /
`GameRunner`, mirroring `soundScape`; supersedes the `physics : model ->
PhysicsScene` stub in `todo.md`):

```fsharp
[<Erase; Emit("functor_runtime_common::physics::Body")>]         type Body = | Noop
[<Erase; Emit("functor_runtime_common::physics::PhysicsScene")>] type PhysicsScene = | Noop

module Body =
    let dynamic   (tag: string) (shape: Shape) : Body   // simulated (Local authority)
    let kinematic (tag: string) (shape: Shape) : Body   // position-driven (great for Remote)
    let fixedBody (tag: string) (shape: Shape) : Body   // static ('fixed' — 'static' is reserved)
    let at        (pos: Vector3)    (b: Body) : Body
    let facing    (rot: Quaternion) (b: Body) : Body
    let velocity  (v: Vector3)      (b: Body) : Body
    let mass / friction / restitution / sensor : ... -> Body -> Body
    let authority (a: Authority)    (b: Body) : Body    // Local | Remote of source

module PhysicsScene =
    let create (gravity: Vector3) (bodies: Body[]) : PhysicsScene
    let empty  () : PhysicsScene
```

**Commands — plain-data effects.** *Shipped (Phase 3) on the Functor Lang surface as B6
effect variants* — `Physics.applyImpulse(tag, Vec3.make(x, y, z))` etc. (tags are branded
`Physics.tag("name")` values), returned beside
the model; tagger-less (outcomes are observed via the physics reads). Commands
queue at perform time and apply **after the frame's reconcile, before its first
substep** (so same-frame declare+command works); `applyForce` lasts exactly one
stepped frame; they are the Timeline's `Command::Apply` replay input. The F#
sketch (operate on the default singleton world; later
overloads take an explicit world):

```fsharp
module Physics =
    let applyImpulse (tag: string) (impulse: Vector3) : effect<'msg>
    let applyForce   (tag: string) (force: Vector3)   : effect<'msg>
    let setVelocity  (tag: string) (v: Vector3)       : effect<'msg>
    let teleport     (tag: string) (pos: Vector3)     : effect<'msg>
    // Per-axis writes: the Y-up engine's natural partition, so a game can
    // steer one part of the velocity and leave the rest to the solver.
    let setVelocityXZ (tag: string) (x: float) (z: float) : effect<'msg>
    let setVelocityY  (tag: string) (v: float)            : effect<'msg>
```

`setVelocityXZ` / `setVelocityY` write only the axes they name and read the
rest from the live body **at apply time** — after reconcile, and after any
command already applied from the same frame's queue. Several velocity commands
in one frame therefore compose as **last-write-wins per axis**, with every
axis nobody wrote left exactly as the solver left it. The two masks partition
all three axes, so issuing both in one frame equals a whole-vector
`setVelocity`.

**Queries — tagger effects.** *Shipped (Phase 4) on the Functor Lang surface*:
`Physics.raycast(Vec3.make(ox, oy, oz), Vec3.make(dx, dy, dz), maxDist, tagger)` — the tagger
receives `{hit: Bool, x, y, z, nx, ny, nz, distance, tag}`. Queries are
**deferred**: held through the frame's pre-step effect drains and performed
right after the physics step, their messages folding through a second
`update` pass before `draw` — "commands apply at the step; queries answer
after it" — so results are same-frame **fresh** (the staleness the original
frame order implied is designed out). Results ride the B6.5 structured effect
log, so the fake/replay runners can can/replay raycasts — physics-query logic
is testable without a world. `shapeCast` follows the same seam later.

**Queries — synchronous reads.** `Physics.cast(origin, dir, maxDist)` and
`Physics.castExcluding(tag, origin, dir, maxDist)` return the same `rayHit`
record *in place*, as world reads in the `Physics.position` class rather than
effects: not routed through the `EffectRunner`, not logged, and therefore not
canned under `FakeEffects`. That is sound because the physics world is
deterministic state the Timeline reconstructs from recorded declarations and
commands — a read of it is not an environment read. Use the synchronous form
when the decision happens where the read happens (a controller in `tick`); use
the deferred effect when you want this frame's post-step world. `castExcluding`
skips one body's collider so a probe fired from inside a character's own capsule
finds the ground instead of itself; excluding an absent tag excludes nothing.

The F#
sketch (the `Effect.httpGet` shape: token-keyed registry,
result delivered as a message next drain):

```fsharp
    let raycast   (origin: Vector3) (dir: Vector3) (maxDist: float32)
                  (tagger: RayHit option -> 'msg) : effect<'msg>
    let shapeCast (shape: Shape) (origin: Vector3) (dir: Vector3) (maxDist: float32)
                  (tagger: ShapeHit option -> 'msg) : effect<'msg>
```

**Events + read-back — subs** (`Sub<'msg>` DU variants, drained in the executor
like net events / audio completions):

```fsharp
    let events  (decode: PhysicsEvent -> 'msg) : Sub<'msg>  // CollisionStarted/Ended, Sensor, ContactForce
    let synced  (decode: BodyState[]   -> 'msg) : Sub<'msg>  // per-frame read-back: tag -> transform/velocity
```

**Timeline controls — effects** (drive the runtime-side history; see Rewind):

```fsharp
    let pause   : effect<'msg>
    let resume  : effect<'msg>
    let stepOnce: effect<'msg>            // advance exactly one fixed frame while paused
    let rewindTo (frame: int) : effect<'msg>
```

### Singleton now, explicit worlds later — for free

The `physicsScape`-driven world is **world 0** in a `WorldId`-keyed registry.
Every reconcile/step/query/effect in Rust is world-parameterized from day one; the
F# functions above just default the world argument. Adding an explicit
`PhysicsWorld.t` value with its own `step`/`sub`/`effect` later requires **no
engine refactor** — the singleton calls are literally `PhysicsWorld.applyImpulse
world0 …` with `world0` filled in.

```fsharp
// later, with zero engine change:
let sandbox = PhysicsWorld.create gravity
PhysicsWorld.step dt sandbox
PhysicsWorld.applyImpulse sandbox "x" impulse
```

## Read-back: "C with A"

The physics world produces transforms every step; `draw3d` needs them to render.
We use **C** (query the world) with **A** (sync into model) as an opt-in escape
hatch:

```fsharp
// C — ergonomic query at draw time, no model boilerplate, explicit (not ambient).
//     Destructure exactly what the frame needs out of the context record:
draw3d (fun model { time = _; physics = phys } ->
    let t = Physics.View.transform phys "crate-3"     // reads the just-stepped world
    Frame.create camera (crateMesh |> Transform.apply t))

// A — opt-in: fold specific tags back into the model when logic needs them
//     (AI, triggers, scoring, hot-reload persistence)
Physics.synced (fun states -> PhysicsTick states)     // Sub<'msg>
```

The `Physics.View` is a cheap read handle to the frame's stepped snapshot, reached
through the explicit `DrawContext` argument so rewind and networked play still treat
**model + snapshot** as the whole truth (it is not ambient global state). Changing
`draw3d` to take the context record is a small migration across the existing
examples (`hello`, `examples/orbs`) — they destructure `{ time }` and are
otherwise untouched.

### Authority + divergence

`dynamic` bodies (`Local` authority) integrate freely; the model reads them.
`kinematic` / `fixedBody` / `Remote` bodies are driven *from* the declared state
(`set_next_kinematic_translation`). Per tag, `reconcile` stores the last-declared
value:

- **declared value changed since last frame** → game code set it (spawn, teleport,
  authoritative correction) → write it into the body.
- **unchanged** → leave the body alone; physics integrates; `synced` feeds the
  result back.

Because the model field is normally updated *from* physics output, declared ==
last-output in steady state (no spurious overrides). A teleport of a *dynamic*
body is just `physicsScape` declaring a position physics didn't produce →
divergence → overwrite. This generalizes citadel-xr's `mass == 0` heuristic to
allow correcting dynamic bodies — which is exactly what netcode reconciliation
needs.

## Entity lifecycle (model-layer abstraction)

`physicsScape`'s reconcile-by-tag is right for **identity-bearing** bodies the
model reasons about individually (player, doors, crates). It is clumsy for
**high-churn** bodies (bullets, debris, particles): the model would hand-enumerate
hundreds of them and carry per-instance string-tag bookkeeping.

The fix is a **pure, model-resident collection** — citadel-xr's `EntityManager`
rebuilt as a *value that projects into physics and rendering*, instead of a
stateful object that syncs them. It lives in your model, so model-as-truth holds,
rewind/snapshots are automatic, and it needs **no engine hooks** — only the public
physics/graphics primitives. (The "C" read-back already removes the worst of the
old EntityManager's mess: entities don't store transforms; `draw3d` reads them
live from the `Physics.View`.)

An **archetype** is the per-kind bundle — the EntityManager's entity-definition as
plain data + pure functions:

```fsharp
type Archetype<'e> = {
    shape:  Shape
    body:   BodyKind
    visual: 'e -> Transform -> Scene3D     // pure; transform comes from the view
    until:  Despawn list                   // OnCollision | AfterSeconds | BelowY | WhenSleeping
}

type Entities<'e>   // Map<EntityId,'e> + a deterministic id counter (in the model)
module Entities =
    val spawn   : 'e -> Entities<'e> -> Entities<'e> * EntityId
    val despawn : EntityId -> Entities<'e> -> Entities<'e>
    val update  : (EntityId -> 'e -> 'e option) -> Entities<'e> -> Entities<'e>   // None = reap
    val toBodies  : Archetype<'e> -> Entities<'e> -> Body[]
    val toScene3d : Archetype<'e> -> Physics.View -> Entities<'e> -> Scene3D       // instanced
```

`physicsScape` and `draw3d` just project the collection; deterministic ids come
from the counter *inside* `Entities`, so replay reproduces them with zero engine
support.

### Replication is structural: separate collections, not a per-entity flag

The replication boundary is cleanest as **structure in the model** — separate
entity collections by role — rather than a flag on each archetype:

```fsharp
type Model = {
    server: Entities<GameplayEntity>   // the replicated, authoritative world
    client: Entities<Cosmetic>         // this client's local-only entities
    // ... player, camera, etc.
}
```

- **`server`** — the shared authoritative world. On the server it's owned and
  simulated; on a client it's a predicted replica, reconciled against snapshots.
- **`client`** — local-only (cosmetic debris, prediction-only UI, debug markers).
  Never sent over the wire — but still in the model, so still in the local Timeline.

Two independent axes fall out of *which collection an entity lives in*, with no
per-archetype flag:

- **Replication** = structural: `server` replicates, `client` does not.
- **Local timeline** = always in — the whole model is snapshotted locally, so a
  client rewind/replay shows cosmetic debris too (exactly what you want for
  debugging). Cosmetics are excluded from *the network*, never from *history*.

This supersedes both the per-archetype `replication` flag and the earlier
"engine-owned fx world": everything is model-resident, and the boundary is a field.

### Snapshot partition + reconciliation — now trivial

Because the partition is structural, the snapshot and reconciliation are just field
operations:

- **Local Timeline snapshot** = the whole model (`server` + `client`).
- **Network snapshot** = the `server` collection only.
- **Reconciliation** = `{ model with server = authoritativeSnapshot }`, then resim
  — `client` is untouched by construction. A correction can't wipe cosmetics, and
  cosmetics can't desync (they were never authoritative).

The model's *type* now documents the netcode topology — you can read off what's
authoritative vs. local from the field list. (Split ownership — a client that
*owns* some replicated entities, like its own ball — is the one wrinkle: those live
in the replicated collection but carry `Authority = Local`, so this instance
simulates and broadcasts them while peers render them kinematic. `server`/`client`
are just the two common collections; a model can carry as many as its netcode needs
— Functor imposes none.)

### Committed vs. recommended

- **Committed engine primitives** (what makes the model-resident collection cheap):
  **instanced rendering** (`Scene3D.instances mesh transforms` → one draw call),
  **reconcile bail-out + tag interning** (steady-state diff is near-free), and the
  **`Physics.events` sub** (despawn-on-collision).
- **`Entities` is a recommended pattern, not a mandate.** It would ship as a
  default Functor Lang module, but a game can swap in its own entity model
  (ECS-ish, hierarchical) on the same primitives — Functor doesn't impose one.

## Determinism

**The requirement is local (single-binary) determinism, and Rapier provides it
with default features**: the same simulation, on the same machine, with the same
Rapier and rustc versions, produces bit-identical results
([Rapier docs](https://rapier.rs/docs/user_guides/rust/determinism/)). This tier
covers everything we're building:

- **Rewind / replay / time-travel debugging** — re-simulation happens in the same
  process that recorded the history.
- **Mode A (server-authoritative + prediction)** — the client replays *its own*
  inputs on *its own* machine, starting from a server snapshot that arrives *as
  data*; it never has to bit-match the server's simulation. Float divergence
  between client and server just means slightly larger corrections, which
  converge.
- **Mode B (split ownership, state-sync)** — each entity is simulated by exactly
  one owner, who broadcasts its state; peers render it kinematically. Nobody
  re-simulates anyone else's entities, so nothing needs to match across machines.

**Cross-platform determinism (native ↔ wasm, x86 ↔ ARM) is a non-goal.** It is
only needed for *input-only lockstep* — everyone simulates everything from
inputs, no state on the wire — a mode we don't plan to build. Rapier's
`enhanced-determinism` flag provides it, but it is mutually exclusive with
`simd-stable` / `simd-nightly` / `parallel`, so it trades solver performance for
a guarantee we don't need. It stays documented here as the escape hatch if
lockstep ever becomes real, with fixed-point as the further fallback if
cross-target goldens won't converge (Photon Quantum's path). One consequence
worth naming: recording a repro on desktop and replaying it in the browser is
out of scope — a replay is bound to the binary that recorded it.

What local determinism requires from us (the fine print):

- **Fixed-step accumulator** in the shell (never variable dt), fed **only** by
  the harness's `FrameTime.dts` — physics has no clock of its own. This is the
  shock2quest lesson (tommy-xr/shock2quest#298: debug-paused game, physics kept
  integrating on wall-clock): here the debug server's `POST /time` pause/step
  controls physics for free because pausing pins `dts = 0` and the accumulator
  consumes nothing. Verified empirically: a paused scene is byte-identical
  across wall-clock time; `advance` steps it exactly.
- Rapier feature **`serde-serialize`** (snapshots); otherwise **default
  features** — no `enhanced-determinism`. (If we later enable `parallel`, first
  verify it is deterministic run-to-run on one machine — the Phase 1 golden
  catches this.)
- **Deterministic reconcile order across the whole world history, removals
  included.** Rapier arena handles depend on the full insert/*remove* sequence,
  not just the final set of bodies — so the reconcile diff (sort by tag) must be
  fully deterministic for despawns too. Snapshot-based seeks (`keyframes(n)`,
  `snapshot_ring`) are safe by construction (serde restores the arenas exactly);
  `replay_only` re-executes the history and leans on this.
- **Replays are valid per-build only.** Fine for time-travel debugging (same
  session) and netcode (ephemeral); don't persist replays as long-lived
  artifacts. Hot-reloading the *game dylib* is safe — Rapier lives in the
  runtime shell, which is unchanged — but rebuilding the *runtime* invalidates
  recorded history.
- No wall-clock / unseeded RNG leakage (`VirtualNet` already uses a seeded SplitMix64).
- **Validate with goldens; never assume** (Phase 1).

## Rewind: the `Simulatable` / `Timeline` seam

The **command/input log is the invariant** — server-authoritative prediction needs
it regardless. The only thing that varies between rewind strategies is **snapshot
cadence** and therefore how `seek` reconstructs a frame. So the design collapses to
two small traits, runtime-side:

```rust
/// Anything rewindable. Physics is the first impl; the whole game model
/// (serializable + input-driven) could be a second later.
trait Simulatable {
    type Snapshot;   // full serializable state (Rapier serde blob)
    type Command;    // per-frame inputs: impulses, spawns, declared-scene delta
    type Event;
    fn snapshot(&self) -> Self::Snapshot;
    fn restore(&mut self, s: &Self::Snapshot);
    // The timestep is a fixed property of the sim (FIXED_DT), not a parameter —
    // variable dt can't sneak in through this seam.
    fn step(&mut self, cmds: &[Self::Command]) -> Vec<Self::Event>;
}

/// The SWAPPABLE part. The sim loop and netcode name only this trait.
trait Timeline<S: Simulatable> {
    fn record(&mut self, frame: Frame, sim: &S, cmds: &[S::Command]);
    fn seek(&mut self, frame: Frame, sim: &mut S);          // restore exactly `frame`
    fn commands_since(&self, frame: Frame) -> &[Vec<S::Command>];
    fn prune(&mut self, before: Frame);                     // memory bound / server-confirmed
}
```

The three strategies turned out to differ in *snapshot cadence only*, so they
are one impl (`TimelineLog`, in `physics/timeline.rs`) with three constructors
rather than three types:

- **`TimelineLog::keyframes(n)`** (default, the hybrid) — snapshot every N
  frames + always log commands; `seek` restores nearest keyframe ≤ frame then
  `step`s forward. Bounded memory *and* seek.
- **`TimelineLog::snapshot_ring()`** — full snapshot every frame; `seek` is one
  restore. O(1) seek, heavy memory. (The oracle in the strategy-equivalence
  golden.)
- **`TimelineLog::replay_only()`** — one snapshot at the first frame; `seek`
  restores it and replays 0→frame. Lightest memory, leans hardest on
  determinism. (`prune` is a documented no-op — the base snapshot is the only
  restore point.)

Reconciliation is written **once, against the trait**, and never changes when the
strategy is swapped:

```rust
fn reconcile<S, T: Timeline<S>>(tl: &mut T, sim: &mut S,
                                k: Frame, authoritative: &S::Snapshot, now: Frame) {
    sim.restore(authoritative);          // server truth at frame K
    tl.overwrite(k, authoritative);      // correct recorded history at K (lands in 7b)
    for cmds in tl.commands_since(k) {
        sim.step(cmds);                  // replay OUR local inputs K+1..now
    }
}
```

The trait contract — `seek(K)` equals restoring a valid earlier state and stepping
forward with recorded commands — *is* the determinism invariant the netcode rests
on. The F# surface stays thin (`Physics.rewindTo`, `pause`, `resume`, `stepOnce`);
strategy choice is runtime config, defaulting to `keyframes(n)`. Two pieces are
deliberately deferred to their consuming phases: `overwrite` (7b, server history
correction) and truncate-on-record-after-seek (Phase 6, rewind-then-*branch* —
until then a seek is resumed by replaying `commands_since`, not re-recording).

## Netcode (server-authoritative first)

`Authority = Local | Remote of source` covers both target modes:

- **Mode A — server-authoritative + client prediction** (build first; needs only
  single-binary replay determinism). Server declares gameplay bodies `Local`;
  client declares its own player `Local` (predicted) and everything else `Remote`
  (kinematic, interpolated from snapshots). On an authoritative snapshot for frame
  K, `reconcile` restores K and replays stored local inputs K→now.
- **Mode B — split ownership** (deferred). Each entity's `Authority` decides who
  simulates it; peers render others as kinematic, driven from broadcast state.
  Owner-is-truth, so this needs **no cross-machine determinism at all** — see
  Determinism.

**Authority boundaries have a consistency problem that no determinism tier
solves:** when two differently-owned dynamic bodies collide (my ball hits your
ball), each owner resolves the contact seeing the other body as kinematic
(infinite mass), and the two outcomes can disagree physically. This is resolved
by design — ownership handoff on contact, or routing contested interactions
through the server — not by determinism. Deferring Mode B defers this too, but
any split-ownership scene (including the `examples/orbs` demo below) hits
it as soon as owned bodies can touch.

**Target topology (networked VR): client-owned player movement, server-owned
everything else.** Each client is authoritative over its own player pose —
head/hands are tracked input; there is nothing sensible for a server to
"correct" — declared `Local` and broadcast as state; peers render it
`Remote`/kinematic. Every other physics body (props, projectiles, grabbed
objects) is server-owned, so all contested interactions resolve in one place
(the Source model — see Prior art). This is a small, fixed instance of the
authority machinery above: pure state-sync, no cross-machine determinism, and
the boundary problem reduces to player-touches-prop, which the server
arbitrates (the player body is kinematic to the server's world, so props can't
push the player — the usual VR choice).

## Culmination: pause / rewind / replay via keyboard — SHIPPED

The user-visible payoff, and the proof the `Timeline` works at runtime. The
shell-side `SteppedPhysics` recorder (`physics/driver.rs`) replaces the
drivers' direct `reconcile + step_frame` with per-fixed-frame recording
through `TimelineLog`: each substep is recorded with exactly the `Command`s
that produce it (the frame's `DeclareScene` + any queued `PhysicsCommand`s),
then run through `Simulatable::step` — the **same path a `seek` replays**, so
live and replayed frames are byte-identical by construction (the recorder
tests assert this).

**Control is shell-owned** (this changed after Phase 6 shipped): the recorder
is driven by the whole-game scrubber (docs/time-travel.md) through
`SteppedPhysics::rewind_to_frame` / `seek_to_frame`, which restore the world
together with the MVU model. The original game-facing control effects
(`Physics.pause`/`resume`/`stepOnce`/`rewindTo`/`timelineFrame`) and
`examples/physics`'s P/Left/Right/G bindings were removed once the scrubber
superseded them — a game no longer scripts its own timeline. Rewind-then-
resume still **branches** (`TimelineLog::truncate_from` discards the old
future). History is bounded (~15s at 60Hz, pruned each frame); rewind clamps
to it. Frame 0's pre-step state is the empty world, so the rewind floor is
frame 1 (the world's first stepped state) — reads never hit an empty world.
(Frame 0's keyframe is snapshotted after the cold-start prime, so it is the
*primed* world, not an empty one; priming adds no `Command` of its own.)

## Debug visualization (wireframes via Rapier's debug renderer)

**Shipped (Phase 2b).** Rapier ships its own debug renderer behind the
**`debug-render`** feature: `DebugRenderPipeline` walks the live world and
emits colored line segments — collider wireframes, contacts, joints,
rigid-body frames — through a one-method `DebugRenderBackend` trait. We adopt
it rather than writing our own:

- **Engine side**: `World::debug_lines() -> Vec<DebugLine>` (a tiny backend
  impl collecting segments into plain RGBA'd data). Render-only,
  world-untouched — zero determinism impact — and being plain serializable
  data it is *also text-dumpable*, the line-set sibling of `World::dump()`.
- **Shell side**: `--debug-render physics` renders the frame with normal
  shading, then `render_debug_lines` draws the collected segments as a
  depth-tested GL line pass (`LEQUAL`, so lines coincident with collider
  surfaces don't z-fight) — works in mono and stereo, and in captures
  (`--capture-frame`) with no game-code changes. The overlay pass is wired
  natively only (the wasm shell steps physics since C5, but its renderer
  doesn't draw the line pass yet).

This is the visual proof of reconcile correctness (declared scene vs what the
solver actually holds) and makes divergence bugs — a body the renderer draws in
one place and physics has in another — visible immediately.

## Test harness (extends the multi-instance harness)

The multi-instance harness (`docs/multiplayer.md` Phase 3 — panes routed by the
host coordinator) is the verification tool.
The first three goldens are **shipped** (pure Rust, no GL, in
`physics/goldens.rs`, run under `cargo test`); the last two are the netcode
phase (7):

- **Determinism golden** *(shipped)*: step an identical scene + identical
  command log in two fresh worlds for N frames; assert byte-identical snapshots
  each frame.
- **Strategy-equivalence golden** *(shipped)*: run the same `Simulatable` +
  command log through `TimelineLog::keyframes(n)` and `snapshot_ring()`; assert
  `seek(K)` is byte-identical for every K. Both rewind-correctness and a
  determinism check.
- **Replay golden** *(shipped)*: `replay_only()`-seek to the end, assert it
  matches a live run.
- **Convergence under latency/loss** (extends `e2e/net-coordinator.mjs`): server + 2 clients
  with a physics scene under `LinkProfile { latency, jitter, loss }`; assert each
  client's read-back converges to the server within tolerance after reconcile.
  Sweep profiles; add a partition→heal case (predict through, snap back on heal).
  The coordinator now applies latency and jitter per link; loss, partitions, and
  step-time delivery are still outstanding, so the latency half of this sweep is
  writable today and the loss half is not.
- **Multi-pane overlays**: render the authoritative server transform as a
  translucent **ghost** beside the client's predicted body (see prediction error +
  the reconcile snap); per-client metrics (max prediction error, rewinds/sec,
  resim depth); wire the existing pause/step controls to the snapshot ring for
  **backward** scrubbing.

### Networked-physics demo: `examples/orbs`

The concrete vehicle for Phase 7 — grown directly from the existing examples
(today its `module Server` broadcasts the whole world as a typed `Snapshot` and
its `module Client` renders the last one it was sent). The scene: **each client owns a bouncing ball; the server owns the
moving objects** (e.g. drifting platforms / bumpers the balls collide with). This
puts both authority directions in one scene, so a client's `physicsScape` declares:

- **its own ball** — `dynamic` + `Local`: simulated locally, its state broadcast.
- **other clients' balls** — `kinematic` + `Remote`: driven from snapshots, interpolated.
- **server objects** — `kinematic` + `Remote`: driven from the server snapshot.

It's worth building in two steps, because they exercise different machinery:

1. **State-sync split ownership** (no prediction). Each owner is authoritative over
   its entities and broadcasts pos/vel; everyone renders remotes as kinematic with
   dead-reckoning interpolation. This needs **no determinism** (owner is truth) and
   validates authority + `Remote`/kinematic + interpolation — the existing text
   protocol just grows to carry ball/object states alongside players.
2. **Server-authoritative ball + prediction** (the Timeline capstone). Flip the
   ball so the *server* is authoritative: the client sends **input** (impulses),
   predicts its ball locally, and `reconcile`s against server snapshots via the
   `Timeline`. This is the path that needs replay determinism and proves the
   prediction/reconciliation loop end-to-end — verified in the multi-instance
   harness under latency/loss, with multi-pane ghosts showing predicted vs.
   authoritative.

## Roadmap (small, stacked PRs)

| Phase | Scope | Targets |
| --- | --- | --- |
| **1a. World spine** | Rapier dep (`serde-serialize`, default features), `physics` module (`PhysicsScene`/`Body`/`reconcile`/`WorldId` registry), fixed-step accumulator, snapshot + text/JSON dump. Determinism + restore-replay goldens. No game surface. **Shipped.** | native+wasm (Rust) |
| **1b. Timeline seam** | `Simulatable` + `Timeline` traits, `TimelineLog` with the three cadences (`keyframes(n)` default / `snapshot_ring` / `replay_only`), strategy-equivalence + replay goldens. **Shipped.** | native+wasm (Rust) |
| **2. Functor Lang surface + read-back** | `Physics.*` prelude (shape/body/scene builders, `position`/`transformed` live reads), optional `physics` hook in the Functor Lang driver (tick → reconcile+fixed-step → draw), prelude tests. **Shipped (Functor Lang).** | native+wasm (Functor Lang) |
| **2c. `examples/physics`** | Crates settling on a ground slab, hot-reload demo, PR GIF/PNG. **Shipped (Functor Lang).** | native (Functor Lang) |
| **2b. Debug visualization** | Rapier `debug-render` feature, `World::debug_lines()`, depth-tested line pass, `--debug-render physics` mode. **Shipped.** | native |
| **3. Commands** | `Physics.applyImpulse`/`applyForce`/`setVelocity`/`teleport` as B6 effect variants: queued at perform time, applied after the frame's reconcile before its first substep; forces last one stepped frame; recorded as `timeline::Command::Apply` in the goldens. **Shipped (Functor Lang).** | native+wasm (Functor Lang) |
| **4. Queries** | `Physics.raycast` as a deferred tagger effect over the B6.5 structured-payload broker (`EffectValue`); performed post-step for same-frame freshness; fake/replay runners can raycasts. `shapeCast` deferred until a game needs it. **Shipped (Functor Lang).** | native+wasm (Functor Lang) |
| **5. Collision events** | `Physics.events(tagger)` sub: contact begin/end as `{started, a, b, sensor}` records, collected per fixed substep (rapier `ActiveEvents::COLLISION_EVENTS` on every collider), delivered post-step through `update`; `Simulatable::step` now returns the frame's events (the doc's original seam). **Shipped (Functor Lang).** | native+wasm (Functor Lang) |
| **5b. Entity abstraction** | `Entities<'e>` + `Archetype` model-layer library, `Scene3D.instances` primitive, reconcile bail-out + tag interning, despawn-on-collision; `physics` grows a bullet/debris archetype. | both |
| **6. Pause/rewind/replay** | `SteppedPhysics` recorder over the 1b `Timeline`: per-fixed-frame recording (byte-identical to replay by construction), rewind-then-branch via `TimelineLog::truncate_from`, bounded history. **Shipped**; the game-facing control effects (`Physics.pause`/`resume`/`stepOnce`/`rewindTo`/`timelineFrame`) and the example's keyboard scrub shipped here too but were later **removed** — the recorder now drives the shell-owned whole-game scrubber (docs/time-travel.md) via `rewind_to_frame`/`seek_to_frame`. | native+wasm (Functor Lang) |
| **7a. Networked physics (state-sync)** | `Authority`, `examples/orbs` grown to client-owned balls + server-owned objects, kinematic `Remote` + interpolation. No prediction. | both |
| **7b. Prediction + reconciliation** | Server-authoritative ball, client input + prediction, structural `server`/`client` collections (network snapshot = `server`; reconcile = field swap), `Timeline` reconcile, multi-pane ghosts + divergence metrics, latency-sweep convergence tests. | both |

(No cross-target determinism phase: neither netcode mode needs it — see
Determinism. `enhanced-determinism` + cross-target goldens is the documented
escape hatch if input-only lockstep is ever pursued.)

## Prior art

- **Declarative / functional physics**: `@react-three/rapier` (React reconciler
  diffing declarative bodies against a live Rapier world — the mature version of
  this exact pattern); **elm-physics** (`w0rm/elm-physics`, a pure-Elm rigid-body
  engine with an immutable `World.simulate : Duration -> World -> World` — the
  reference for the future explicit-`PhysicsWorld.t`); Unity DOTS `Unity.Physics`
  (deliberately stateless, rebuilt from component data each step).
- **Deterministic + rollback**: GGPO and its Rust ports `ggrs` / `bevy_ggrs`
  (`bevy_ggrs` + Avian/`bevy_rapier` is a working deterministic-rollback physics
  stack — the closest living reference); Photon Quantum (commercial deterministic
  ECS + **fixed-point** physics — the proof that cross-platform determinism pushes
  you to fixed-point).
- **Authority models in shipped games**: **Source / HL2** — the server owns
  *all* VPhysics; props are never client-predicted, only interpolated ~100 ms in
  the past. The one predicted subsystem is the hand-written, deterministic
  shared player-movement code, replayed against the input buffer on each
  authoritative update (Mode A restricted to a tiny engine-free state). The
  gravity gun is a server-side shadow controller velocity-steering the held prop
  toward a view attachment — so the prop visibly lags the predicted view in
  HL2DM; ragdolls/gibs are client-only cosmetics (our `client` collection).
  Ownership conflicts are *defined away* by never splitting ownership; the
  budget goes to hiding latency (prediction, interpolation, lag compensation).
  **Rocket League** — also server-authoritative, but the client predicts the
  *entire* Bullet world at a fixed 120 Hz tick and resimulates on correction:
  the closest shipped proof of Mode A / Phase 7b over a whole physics world.
- **Networked-physics literature**: Gabriel Gambetta, *Fast-Paced Multiplayer*
  (prediction / reconciliation / interpolation — read first); Glenn Fiedler,
  *Networked Physics* (lockstep vs. snapshot vs. state-sync, for physics
  specifically); Overwatch GDC 2017 (server-auth prediction on an ECS); Valve /
  Yahn Bernier (Source prediction + lag compensation); "dead reckoning"
  (extrapolate-and-correct remote entities).
- **Engine philosophy**: XPBD / position-based dynamics (Müller et al.),
  implemented in Rust as **Avian** — less hidden solver state than impulse-based
  Rapier, so snapshot/rewind/determinism are structurally easier; a fallback if
  Rapier determinism or rewind fidelity becomes painful.

## Our two repos (treated as evidence, not optimal)

`tommy-xr/citadel-xr` (OCaml + Ammo + a `reactify` scene reconciler) confirms the
declarative-state → reconcile → read-back → effect-with-dispatch loop works.
`tommy-xr/shock2quest` (Rust + Rapier 0.31, Shipyard ECS) shows the explicit
`synchronize_physics_positions()` sync and entity↔handle mapping via collider
`user_data`. Improvements over both: **fixed** timestep (shock2quest used
variable = nondeterministic), stable **tag** identity (citadel-xr keyed by list
index), explicit **authority + divergence** (vs `mass == 0`), and **serde
snapshots** (neither had).
