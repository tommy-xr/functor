// What e2e/physics-web.mjs compares between the native and the web runtime:
// the bodies' poses and velocities, recorded step by step into the model.

let v = Vec3.make
let still = v(0.0, 0.0, 0.0)

// Thrown and tumbling, then put back on its tee at step `resetAt`.
let brickTag = Physics.tag("brick")
let resetAt = 30.0
let tee = {
  position: { x: 8.0, y: 5.0, z: 0.0 },
  forward: { x: 1.0, y: 0.0, z: 0.0 },
  up: { x: 0.0, y: 1.0, z: 0.0 }
}

// A body as `tick` reads it: step N's is what step N - 1 left.
type Seen = {
  step: float,
  tag: string,
  at: Input.point3,
  forward: Input.point3,
  up: Input.point3,
  velocity: Input.point3
}
// `now` is this step's, `seen` those of `kept`.
type Model = { step: float, now: List<Seen>, seen: List<Seen> }
let init: Model = { step: 0.0, now: [], seen: [] }

// Two parts in one body, thrown to tumble across the floor.
let hammerTag = Physics.tag("hammer")
let hammerPart = (x: float, shape: Physics.shape): Physics.part => {
  shape: shape,
  pose: { position: { x: x, y: 0.0, z: 0.0 }, forward: { x: 0.0, y: 1.0, z: 0.0 }, up: { x: 1.0, y: 0.0, z: 0.0 } }
}
let hammer = Physics.compound([
  hammerPart(0.0, Physics.cylinder(0.5, 0.05)),
  hammerPart(0.5, Physics.box(0.2, 0.2, 0.5)),
])

// A marble rolling to the bottom of a dish.
let marbleTag = Physics.tag("marble")
let dish = List.range(9.0) |> List.map((row) => List.range(9.0) |> List.map((col) =>
  (Math.pow(row - 4.0, 2.0) + Math.pow(col - 4.0, 2.0)) / 16.0))
let dishShape = dish |> Physics.heightmap(4.0, 1.0, 4.0)

let watched = [("brick", brickTag), ("hammer", hammerTag), ("marble", marbleTag)]
let kept = [29.0, 30.0, 31.0, 32.0, 33.0, 45.0, 60.0]

let look = (step: float): List<Seen> =>
  watched |> List.map((entry) =>
    let (name, tag) = entry in
    match Physics.pose(tag) with
    | Option.None => []
    | Option.Some(pose) =>
      [{ step: step, tag: name, at: pose.position, forward: pose.forward, up: pose.up, velocity: Physics.linearVelocity(tag) }])
    |> List.flatten

let tick = (m: Model, dt: float, tts: float) =>
  let now = look(m.step) in
  let next = {
    step: m.step + 1.0,
    now: now,
    seen: if kept |> List.any((s) => s == m.step) then m.seen |> List.append(now) else m.seen
  } in
  if m.step == 1.0 then
    (next, Effect.batch([
      Physics.setVelocity(brickTag, v(3.0, 4.0, 0.0)),
      Physics.setAngularVelocity(brickTag, v(2.0, 5.0, 1.0)),
    ]))
  else if m.step == resetAt then
    (next, Physics.reset(brickTag, { pose: tee, velocity: still, angularVelocity: still }))
  else next

let physics = (m: Model) =>
  Physics.scene(v(0.0, -9.81, 0.0), [
    Physics.dynamic(brickTag, Physics.box(0.4, 0.2, 0.8)) |> Physics.at(v(0.0, 5.0, 0.0)),
    Physics.dynamic(hammerTag, hammer) |> Physics.at(v(0.0, 1.5, 5.0)) |> Physics.velocity(v(2.0, 0.0, 0.0)),
    // Clear of the brick, which only ever falls.
    Physics.fixed(Physics.tag("floor"), Physics.box(20.0, 1.0, 4.0)) |> Physics.at(v(0.0, -0.5, 6.0)),
    Physics.fixed(Physics.tag("dish"), dishShape) |> Physics.at(v(0.0, 0.0, -6.0)),
    Physics.dynamic(marbleTag, Physics.sphere(0.2)) |> Physics.at(v(1.2, 1.2, -5.2))
      |> Physics.linearDamping(3.0) |> Physics.angularDamping(3.0),
  ])

let draw = (m: Model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(v(4.0, 4.0, -14.0), v(4.0, 3.0, 0.0)),
    Scene.cube() |> Scene.scaleXYZ(0.4, 0.2, 0.8) |> Physics.transformed(brickTag))
