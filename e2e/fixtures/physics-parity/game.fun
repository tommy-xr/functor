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

type Seen = { step: float, tag: string, at: Input.point3, forward: Input.point3, velocity: Input.point3 }
type Model = { step: float, seen: List<Seen> }
let init: Model = { step: 0.0, seen: [] }

let watched = [("brick", brickTag, [29.0, 30.0, 31.0, 32.0, 33.0, 60.0])]

// `tick` runs before the step, so step N's reads are what step N - 1 left.
let look = (step: float): List<Seen> =>
  watched |> List.map((entry) =>
    let (name, tag, steps) = entry in
    if not (steps |> List.any((s) => s == step)) then []
    else
      match Physics.pose(tag) with
      | Option.None => []
      | Option.Some(pose) =>
        [{ step: step, tag: name, at: pose.position, forward: pose.forward, velocity: Physics.linearVelocity(tag) }])
    |> List.flatten

let tick = (m: Model, dt: float, tts: float) =>
  let next = { step: m.step + 1.0, seen: m.seen |> List.append(look(m.step)) } in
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
  ])

let draw = (m: Model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(v(4.0, 4.0, -14.0), v(4.0, 3.0, 0.0)),
    Scene.cube() |> Scene.scaleXYZ(0.4, 0.2, 0.8) |> Physics.transformed(brickTag))
