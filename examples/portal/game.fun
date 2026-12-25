// examples/portal — a garden shed with a 24 m hall in it (`Frame.withPortal`).
// The garden and the hall share one set of coordinates and overlap; the
// doorway, at z = 0, joins them. Walk in: nothing jumps. Walk round the back:
// it's a shed.
//
//   W/S walk, A/D strafe, left/right arrows turn; on a headset, the thumbsticks.

let v = Vec3.make

// ---- The two spaces --------------------------------------------------------------

let doorway = { half: 0.45, h: 2.0 }
let shed = { half: 1.2, depth: 2.4, h: 2.3 }
let hall = { half: 1.6, depth: 24.0, h: 2.7 }
let wall = 0.08
// How close to a wall you can stand.
let reach = 0.25

// Counter-clockwise as seen from the garden (z < 0).
let door = [v(doorway.half, 0.0, 0.0), v(-doorway.half, 0.0, 0.0), v(-doorway.half, doorway.h, 0.0), v(doorway.half, doorway.h, 0.0)]

type Solid = { x0: float, x1: float, y0: float, y1: float, z0: float, z1: float }
let box = (color: Color.t, s: Solid): Scene.t =>
  Scene.cube()
    |> Scene.scaleXYZ(s.x1 - s.x0, s.y1 - s.y0, s.z1 - s.z0)
    |> Scene.translate(v((s.x0 + s.x1) / 2.0, (s.y0 + s.y1) / 2.0, (s.z0 + s.z1) / 2.0))
    |> Scene.lit(color)

// Four walls `half` either side, `h` high, with the doorway in the near one.
let walls = (color: Color.t, half: float, depth: float, h: float): List<Scene.t> => [
  { x0: -half, x1: -doorway.half, y0: 0.0, y1: h, z0: 0.0, z1: wall },
  { x0: doorway.half, x1: half, y0: 0.0, y1: h, z0: 0.0, z1: wall },
  { x0: -doorway.half, x1: doorway.half, y0: doorway.h, y1: h, z0: 0.0, z1: wall },
  { x0: -half - wall, x1: -half, y0: 0.0, y1: h, z0: 0.0, z1: depth },
  { x0: half, x1: half + wall, y0: 0.0, y1: h, z0: 0.0, z1: depth },
  { x0: -half, x1: half, y0: 0.0, y1: h, z0: depth - wall, z1: depth },
] |> List.map((s) => box(color, s))

let gardenScene: Scene.t = Scene.group(List.flatten([
  walls(Color.rgb(0.42, 0.26, 0.15), shed.half, shed.depth, shed.h),
  [Scene.plane() |> Scene.scale(80.0) |> Scene.lit(Color.rgb(0.16, 0.34, 0.12)),
   box(Color.rgb(0.20, 0.20, 0.23), { x0: -shed.half - 0.2, x1: shed.half + 0.2, y0: shed.h, y1: shed.h + 0.12, z0: -0.25, z1: shed.depth + 0.2 }),
   // The door, stood open.
   box(Color.rgb(0.50, 0.32, 0.19), { x0: doorway.half, x1: doorway.half + 0.05, y0: 0.02, y1: doorway.h, z0: -2.0 * doorway.half, z1: 0.0 })],
]))

let lamps = [3.0, 9.0, 15.0, 21.0]
let hallScene: Scene.t = Scene.group(List.flatten([
  walls(Color.rgb(0.78, 0.70, 0.42), hall.half, hall.depth, hall.h),
  [box(Color.rgb(0.42, 0.30, 0.16), { x0: -hall.half, x1: hall.half, y0: -0.1, y1: 0.0, z0: 0.0, z1: hall.depth }),
   box(Color.rgb(0.80, 0.78, 0.70), { x0: -hall.half, x1: hall.half, y0: hall.h, y1: hall.h + 0.1, z0: 0.0, z1: hall.depth }),
   // Another door at the far end, shut.
   box(Color.rgb(0.50, 0.32, 0.19), { x0: -doorway.half, x1: doorway.half, y0: 0.0, y1: doorway.h, z0: hall.depth - wall - 0.05, z1: hall.depth - wall })],
  lamps |> List.map((z) =>
    Scene.cube() |> Scene.scaleXYZ(0.6, 0.04, 1.2) |> Scene.translate(v(0.0, hall.h - 0.02, z)) |> Scene.emissive(Color.rgb(1.0, 0.96, 0.80))),
]))

// ---- Walking ---------------------------------------------------------------------

type Model = { x: float, z: float, yaw: float, inside: bool, walk: float, strafe: float, turn: float }
let init: Model = { x: -1.3, z: -4.5, yaw: 0.28, inside: false, walk: 0.0, strafe: 0.0, turn: 0.0 }

// In the doorway, clear of its jambs.
let between = (x: float): bool => Math.abs(x) < doorway.half - reach
let byDoor = (x: float, z: float): bool => // its open leaf
  Math.abs(x - doorway.half) < reach && z > -2.0 * doorway.half - reach && z < 0.0
let free = (m: Model, x: float, z: float): bool =>
  if m.inside then Math.abs(x) < hall.half - reach && z < hall.depth - reach && (z > reach || between(x))
  else not byDoor(x, z) && (Math.abs(x) > shed.half + reach || z < -reach || z > shed.depth + reach || (between(x) && z < reach))
// A step from `m`, and the space it ends in: the door's plane, z = 0, is where they swap.
let step = (m: Model, x: float, z: float): Model =>
  if not free(m, x, z) then m
  else { m with x: x, z: z, inside: if m.inside then z >= 0.0 else between(x) && m.z < 0.0 && z >= 0.0 }

let axis = (less: Key.t, more: Key.t, keys: List<Key.t>): float =>
  let on = (k: Key.t): float => if List.any((h) => h == k, keys) then 1.0 else 0.0 in on(more) - on(less)
let sampledInput = (m: Model, snap: Input.snapshot): Model =>
  let (walk, strafe, turn) = (match snap.xr with
    | Option.Some(xr) => (xr.left.thumbstick.y, xr.left.thumbstick.x, 0.0 - xr.right.thumbstick.x)
    | Option.None => (0.0, 0.0, 0.0)) in
  { m with walk: walk + axis(Key.S, Key.W, snap.heldKeys), strafe: strafe + axis(Key.A, Key.D, snap.heldKeys), turn: turn + axis(Key.Right, Key.Left, snap.heldKeys) }

let tick = (m: Model, dt: float, tts: float): Model =>
  let yaw = m.yaw + 1.6 * m.turn * dt in
  // Forward is (sin yaw, cos yaw); right is (-cos yaw, sin yaw).
  let dx = 1.8 * dt * (m.walk * Math.sin(yaw) - m.strafe * Math.cos(yaw)) in
  let dz = 1.8 * dt * (m.walk * Math.cos(yaw) + m.strafe * Math.sin(yaw)) in
  let along = step({ m with yaw: yaw }, m.x + dx, m.z) in
  step(along, along.x, along.z + dz)

// ---- Drawing ---------------------------------------------------------------------

let draw = (m: Model, tts: float) =>
  let camera = Camera3D.firstPerson(v(m.x, 1.6, m.z), Angle.radians(m.yaw), 0deg, 70deg) |> Camera3D.clip(0.05, 100.0) in
  let garden = Frame.createLit(camera, gardenScene, [
      Light.ambient(Color.rgb(0.35, 0.40, 0.50)),
      Light.directional(v(0.5, -1.0, 0.7), Color.rgb(1.0, 0.95, 0.85), 0.9)])
    |> Frame.withClearColor(Color.rgb(0.62, 0.74, 0.86)) |> Frame.withSkyGradient(Color.rgb(0.20, 0.42, 0.75)) in
  let room = Frame.createLit(camera, hallScene, List.append(
      lamps |> List.map((z) => Light.point(v(0.0, hall.h - 0.5, z), Color.rgb(1.0, 0.93, 0.72), 0.9, 7.0)),
      [Light.ambient(Color.rgb(0.22, 0.20, 0.15))])) in
  if m.inside then room |> Frame.withPortal(List.reverse(door), garden)
  else garden |> Frame.withPortal(door, room)

// ---- Tests -----------------------------------------------------------------------

// Walks from `m` straight along z.
let walkZ = (m: Model, by: float): Model => List.range(40.0) |> List.fold((at, _) => step(at, at.x, at.z + by / 40.0), m)
let atDoor = { init with x: 0.0, z: -1.0 }
let deep = walkZ(atDoor, 10.0)
expect deep.inside && Math.abs(deep.z - 9.0) < 0.001
expect let out = walkZ(deep, -10.0) in not out.inside && Math.abs(out.z + 1.0) < 0.001
// Not through the shed's back or front wall, nor past the hall's end.
expect let m = walkZ({ init with x: 0.0, z: 4.0 }, -10.0) in not m.inside && m.z > shed.depth
expect let m = walkZ({ init with x: 1.0, z: -1.0 }, 10.0) in not m.inside && m.z < 0.0
expect walkZ(deep, 40.0).z < hall.depth
// Nor through the open door.
expect List.range(40.0) |> List.fold((at, _) => step(at, at.x - 0.05, at.z), { init with x: 1.5, z: -0.5 }) |> ((m) => m.x > doorway.half)
