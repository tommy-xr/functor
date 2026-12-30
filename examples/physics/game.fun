// physics — the reference physics example (docs/physics.md, Phase 2c+3+4+5).
// Crates and a ball tumble onto a slab, drawn at their live simulated poses
// via Physics.transformed. Press SPACE to re-drop everything: the changed
// declared spawn poses teleport the bodies (the divergence rule) and the
// pile falls again. Press K to KICK the ball — a Physics.applyImpulse
// effect, returned beside the model, applied at the next physics step.
// Press B to put the BALL back at the top, dropped afresh: Physics.reset sets
// its pose and both velocities in one command, so it never keeps its roll.
// Press R to fire a RAY straight down over the pile: the raycast's result
// record folds through `update`, which kicks whatever the ray hit — a query
// chaining into a command, answered against this frame's stepped world.
// The TUB the ball lands in is one body with five parts (Physics.compound):
// it slides and tips as a piece, and the ball is really inside it.
// The BANK behind them is a grid of heights, drawn by Scene.heightmap and
// collided with by Physics.heightmap: a kicked ball rolls up it and back.
// Collision events (Physics.events) flash whatever the ball touches: the
// touched crate glows until the ball's next contact. Time travel is the
// SHELL's job, not the game's: open the scrubber overlay (`~` on the
// desktop runner) to pause, scrub, and rewind the whole scene — model and
// physics world together (docs/time-travel.md).
// Run with:
//
//   functor -d examples/physics run native
//
// The physics world lives host-side: edit this file while it runs and (as
// long as tags and declarations are unchanged) the bodies stay exactly
// where they were — hot reload keeps model + world.

let crateCount = 5.0

// Pseudo-scatter: a deterministic hash of crate index + drop generation, so
// every SPACE press declares fresh spawn poses without any RNG. Within a
// generation the declarations are byte-identical each frame, so the
// divergence rule leaves settled bodies alone (they can sleep).
let scatterX = (drop, i) => Math.sin(i * 12.9898 + drop * 3.7) * 1.6
let scatterZ = (drop, i) => Math.cos(i * 78.2330 + drop * 1.3) * 1.6

// Branded body identities — declared once, used as the VALUE at every site
// (declaration, reads, commands, event comparisons). noTag is the "ball not
// involved" sentinel matching the engine's zeroed-miss convention.
let groundTag = Physics.tag("ground")
let ballTag = Physics.tag("ball")
let tubTag = Physics.tag("tub")
let bankTag = Physics.tag("bank")
let noTag = Physics.tag("")
let crateTag = (i) => Physics.tag(Text.concat("crate-", Text.fromFloat(i)))

let crateBody = (drop, i) =>
  Physics.dynamic(crateTag(i), Physics.box(1.0, 1.0, 1.0))
    |> Physics.at(Vec3.make(scatterX(drop, i), 3.0 + i * 1.3, scatterZ(drop, i)))
    |> Physics.friction(0.6)
    |> Physics.restitution(0.2)

// The tub's floor and walls, about the middle of its underside: each a size
// and a pose, which `physics` makes a box part and `draw` a cube.
type TubPart = { w: float, h: float, d: float, pose: Camera3D.mappedPose }
let tubPart = (w, h, d, x, y, z): TubPart => {
  w: w, h: h, d: d, pose: Quat.toMappedPose({ x: x, y: y, z: z }, Quat.identity)
}
let tub = [
  tubPart(2.2, 0.1, 2.2, 0.0, 0.05, 0.0),
  tubPart(0.1, 0.8, 2.2, 1.05, 0.5, 0.0),
  tubPart(0.1, 0.8, 2.2, -1.05, 0.5, 0.0),
  tubPart(2.0, 0.8, 0.1, 0.0, 0.5, 1.05),
  tubPart(2.0, 0.8, 0.1, 0.0, 0.5, -1.05),
]
let tubShape =
  Physics.compound(tub |> List.map((p: TubPart) => { shape: Physics.box(p.w, p.h, p.d), pose: p.pose }))

// One body per slot: 0 = ground, 1 = ball, the rest = crates — built with a
// literal match because Functor Lang has no List.append yet. The ball's scatter seed
// (9.0) is just a value disjoint from the crate indices 0..4. The slab sits
// with its TOP face at y = 0, so visuals on the ground plane line up with
// resting bodies.
let bodyAt = (drop, i) =>
  match i with
  | 0.0 => Physics.fixed(groundTag, Physics.box(24.0, 0.4, 24.0)) |> Physics.at(Vec3.make(0.0, -0.2, 0.0))
  | 1.0 =>
    // Nearly-vertical drop beside the crates (the small drop-dependent wobble
    // keeps SPACE's re-drop teleport firing), so the ball settles in frame.
    (Physics.dynamic(ballTag, Physics.sphere(0.6))
      |> Physics.at(Vec3.make(3.2 + scatterX(drop, 9.0) * 0.2, 5.5, 0.5 + scatterZ(drop, 9.0) * 0.2))
      |> Physics.restitution(0.55))
  | n => crateBody(drop, n - 2.0)

// The bank curves up towards -X, higher in the middle; both sides of it size
// the one grid the same way.
let bankGrid = List.range(17.0) |> List.map((row) =>
  List.range(17.0) |> List.map((col) =>
    let up = 1.0 - col / 16.0 in
    up * up * (0.7 + 0.3 * Math.sin(row / 16.0 * Math.pi))))
let bankShape = bankGrid |> Physics.heightmap(6.0, 3.0, 10.0)
let bankAt = Vec3.make(-6.5, 0.0, 0.0)

// Under the ball's drop; its place shifts with `drop`, so SPACE brings it back there.
let tubBody = (drop) =>
  Physics.dynamic(tubTag, tubShape)
    |> Physics.at(Vec3.make(3.2 + scatterX(drop, 9.0) * 0.1, 0.0, 0.5))
    |> Physics.friction(0.6)

// Where B puts the ball: unturned and at rest, wherever and however fast it was.
let still = Vec3.make(0.0, 0.0, 0.0)
let ballTop = {
  position: { x: 3.2, y: 5.5, z: 0.5 },
  forward: { x: 0.0, y: 0.0, z: 1.0 },
  up: { x: 0.0, y: 1.0, z: 0.0 }
}
let dropBall = Physics.reset(ballTag, { pose: ballTop, velocity: still, angularVelocity: still })

let physics = (model) =>
  Physics.scene(Vec3.make(0.0, -9.81, 0.0),
    [tubBody(model.drop), Physics.fixed(bankTag, bankShape) |> Physics.at(bankAt), ..List.range(crateCount + 2.0) |> List.map((i) => bodyAt(model.drop, i))])

let tubVisual =
  Scene.group(tub |> List.map((p: TubPart) => Scene.cube() |> Scene.scaleXYZ(p.w, p.h, p.d) |> Scene.atPose(p.pose)))
    |> Scene.lit(Color.rgb(0.25, 0.5, 0.62))

// Tints stay in 0..1 for any crateCount thanks to clamp01; the ball's
// latest touch glows (a Physics.events Contact set `hot`).
let crateVisual = (model, i) =>
  (match crateTag(i) == model.hot with
   | true => Scene.cube() |> Scene.emissive(Color.rgb(1.0, 0.45, 0.15))
   | false =>
     Scene.cube()
       |> Scene.lit(Color.rgb(Math.clamp01(0.55 + 0.09 * i), Math.clamp01(0.42 - 0.04 * i), 0.28)))
    |> Physics.transformed(crateTag(i))

// The message ADT: ctor taggers wrap each async result in its own arm —
// raycast answers and contact events share one `update` without ambiguity.
type Msg<'h, 'e> =
  | GotHit(hit: 'h)
  | Contact(ev: 'e)

let init = { drop: 0.0, spaceHeld: false, hot: noTag }

let tick = (model, dt, tts) => model

// Rising-edge detection: GLFW delivers key REPEATS as `isDown = true` too,
// so holding SPACE would re-drop every repeat without the spaceHeld latch.
// The kick fires on K's RELEASE instead — key-ups never repeat, so no latch
// is needed; arms mix plain-model and (model, effect) returns freely.
let input = (model, key, isDown) =>
  match key with
  | Key.Space =>
    (match isDown with
     | false => { model with spaceHeld: false }
     | true =>
       (match model.spaceHeld with
        | true => model
        | false => { model with drop: model.drop + 1.0, spaceHeld: true }))
  | Key.K =>
    (match isDown with
     | true => model
     | false => (model, Physics.applyImpulse(ballTag, Vec3.make(-2.6, 5.0, -0.4))))
  | Key.B => if isDown then model else (model, dropBall)
  | Key.R =>
    (match isDown with
     | true => model
     | false =>
       // Aim straight down over THIS generation's crate-0 spawn — effect
       // arguments are ordinary expressions of the model. The tagger is the
       // GotHit constructor: the result record arrives wrapped in Msg.
       (model,
        Physics.raycast(Vec3.make(scatterX(model.drop, 0.0), 8.0, scatterZ(model.drop, 0.0)),
                        Vec3.make(0.0, -1.0, 0.0), 20.0, GotHit)))
  | _ => model

// Contact events name both tags in rapier's pair order — find the ball's
// partner (or noTag when the ball isn't involved).
let otherOf = (e) =>
  match e.a == ballTag with
  | true => e.b
  | false =>
    (match e.b == ballTag with
     | true => e.a
     | false => noTag)

// A `Physics.tag` is a brand over a STRING, so it compares structurally —
// the whole contact router above rests on that, and on nothing else.
expect ballTag == Physics.tag("ball")
expect ballTag != groundTag
expect otherOf({ started: true, a: ballTag, b: crateTag(2.0), sensor: false }) == crateTag(2.0)
expect otherOf({ started: true, a: groundTag, b: crateTag(0.0), sensor: false }) == noTag

let subscriptions = (model) => Physics.events(Contact)

// One update, two message kinds. GotHit: the raycast result, post-step
// fresh ("commands apply at the step; queries answer after it") — kick
// whatever the ray hit (the slab excluded: kicking a fixed body warns).
// Contact: flash the ball's latest touch (crates glow via `hot`).
let update = (model, msg) =>
  match msg with
  | GotHit(hit) =>
    (match hit.hit with
     | false => model
     | true =>
       (match hit.tag == groundTag with
        | true => model
        | false => (model, Physics.applyImpulse(hit.tag, Vec3.make(0.0, 6.0, 0.0)))))
  | Contact(e) =>
    (match e.started with
     | false => model
     | true =>
       let other = otherOf(e) in
       // Touching the slab, the tub or the bank isn't interesting — only crates glow.
       if [noTag, groundTag, tubTag, bankTag] |> List.any((t) => t == other) then model
       else { model with hot: other })

let draw = (model, tts) =>
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(10.5, 7.5, -10.5), Vec3.make(0.0, 0.8, 0.0)),
    Scene.group([
      Scene.plane() |> Scene.scale(24.0) |> Scene.lit(Color.rgb(0.55, 0.58, 0.62)),
      Scene.sphere() |> Scene.scale(0.6) |> Scene.lit(Color.rgb(0.95, 0.35, 0.25)) |> Physics.transformed(ballTag),
      Scene.heightmap(bankGrid) |> Scene.scaleXYZ(6.0, 3.0, 10.0)
        |> Scene.lit(Color.rgb(0.42, 0.55, 0.4)) |> Physics.transformed(bankTag),
      tubVisual |> Physics.transformed(tubTag),
      Scene.group(List.range(crateCount) |> List.map((i) => crateVisual(model, i))),
    ]),
    [
      Light.ambient(Color.rgb(0.12, 0.12, 0.15)),
      Light.directional(Vec3.make(0.5, -1.0, 0.35), Color.rgb(1.0, 0.98, 0.95), 0.9) |> Light.castShadows,
    ])
