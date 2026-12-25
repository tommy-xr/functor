// examples/portal — a garden shed with a 24 m hall in it (`Frame.withPortal`).
// The garden and the hall share one set of coordinates and overlap; the
// doorway, at z = 0, joins them. Walk in: nothing jumps. Walk round the back:
// it's a shed.
//
//   W/S walk, A/D strafe, left/right arrows turn; on a headset, the thumbsticks,
//   or your own feet.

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

// (x, z) is where the player's head is, and `clear` where it last was clear of
// the walls; on a headset `head` is its pose in the room.
type Model = { x: float, z: float, yaw: float, inside: bool, walk: float, strafe: float, turn: float, head: Option.t<Input.pose>, clear: Input.point2 }
let init: Model = { x: -1.3, z: -4.5, yaw: 0.28, inside: false, walk: 0.0, strafe: 0.0, turn: 0.0, head: Option.None, clear: { x: -1.3, y: -4.5 } }

// In the doorway, clear of its jambs.
let between = (x: float): bool => Math.abs(x) < doorway.half - reach
let byDoor = (x: float, z: float): bool => // its open leaf
  Math.abs(x - doorway.half) < reach && z > -2.0 * doorway.half - reach && z < 0.0
let free = (m: Model, x: float, z: float): bool =>
  if m.inside then Math.abs(x) < hall.half - reach && z < hall.depth - reach && (z > reach || between(x))
  else not byDoor(x, z) && (Math.abs(x) > shed.half + reach || z < -reach || z > shed.depth + reach || (between(x) && z < reach))
// `m` at (x, z), in the other space if it went through the doorway, at z = 0.
let moved = (m: Model, x: float, z: float): Model =>
  let through = m.inside == (m.z >= 0.0) && m.inside != (z >= 0.0) && Math.abs(Math.lerp(x, (0.0 - m.z) / (z - m.z), m.x)) < doorway.half in
  let at = { m with x: x, z: z, inside: m.inside != through } in
  if free(at, x, z) then { at with clear: { x: x, y: z } } else at
// The thumbstick stops at walls. Your feet may have put you in one: then only back out.
let step = (m: Model, x: float, z: float): Model =>
  let off = (x: float, z: float): float => Math.hypot(x - m.clear.x, z - m.clear.y) in
  if free(m, x, z) || off(x, z) < off(m.x, m.z) then moved(m, x, z) else m

// On a headset the camera stands on the floor where the view was last centred,
// and the head is wherever the player has walked to from there.
let config = Config.create() |> Config.xr(Xr.create() |> Xr.floorLocked(true))
let eyeHeight = 1.6
let cameraAt = (x: float, y: float, z: float, yaw: float): Camera3D.t =>
  Camera3D.firstPerson(v(x, y, z), Angle.radians(yaw), 0deg, 70deg) |> Camera3D.clip(0.05, 100.0)
// The head from the camera, in the world.
let headFrom = (yaw: float, head: Option.t<Input.pose>): Input.point3 => match head with
  | Option.Some(pose) => Camera3D.mapTrackedPose(cameraAt(0.0, 0.0, 0.0, yaw), pose).position
  | Option.None => { x: 0.0, y: 0.0, z: 0.0 }
// The camera that puts the head at (x, z).
let cameraOf = (m: Model): Camera3D.t =>
  let head = headFrom(m.yaw, m.head) in
  cameraAt(m.x - head.x, if Option.isSome(m.head) then 0.0 else eyeHeight, m.z - head.z, m.yaw)
// Walking in the room: nothing can stop your feet. A leap is a recentred view, not a step.
let follow = (m: Model, head: Option.t<Input.pose>): Model =>
  let (was, now) = (headFrom(m.yaw, m.head), headFrom(m.yaw, head)) in
  let (dx, dz) = (now.x - was.x, now.z - was.z) in
  let seen = { m with head: head } in
  if Option.isSome(m.head) && Math.hypot(dx, dz) < 0.5 then moved(seen, m.x + dx, m.z + dz) else seen

let axis = (less: Key.t, more: Key.t, keys: List<Key.t>): float =>
  let on = (k: Key.t): float => if List.any((h) => h == k, keys) then 1.0 else 0.0 in on(more) - on(less)
let sampledInput = (m: Model, snap: Input.snapshot): Model =>
  let (walk, strafe, turn, head) = (match snap.xr with
    | Option.Some(xr) => (xr.left.thumbstick.y, xr.left.thumbstick.x, 0.0 - xr.right.thumbstick.x, if Option.isSome(xr.head) then xr.head else m.head)
    | Option.None => (0.0, 0.0, 0.0, m.head)) in
  { follow(m, head) with walk: walk + axis(Key.S, Key.W, snap.heldKeys), strafe: strafe + axis(Key.A, Key.D, snap.heldKeys), turn: turn + axis(Key.Right, Key.Left, snap.heldKeys) }

let tick = (m: Model, dt: float, tts: float): Model =>
  let yaw = m.yaw + 1.6 * m.turn * dt in
  // Forward is (sin yaw, cos yaw); right is (-cos yaw, sin yaw).
  let dx = 1.8 * dt * (m.walk * Math.sin(yaw) - m.strafe * Math.cos(yaw)) in
  let dz = 1.8 * dt * (m.walk * Math.cos(yaw) + m.strafe * Math.sin(yaw)) in
  let along = step({ m with yaw: yaw }, m.x + dx, m.z) in
  step(along, along.x, along.z + dz)

// ---- Drawing ---------------------------------------------------------------------

let draw = (m: Model, tts: float) =>
  let camera = cameraOf(m) in
  let garden = Frame.createLit(camera, gardenScene, [
      Light.ambient(Color.rgb(0.35, 0.40, 0.50)),
      Light.directional(v(0.5, -1.0, 0.7), Color.rgb(1.0, 0.95, 0.85), 0.9)])
    |> Frame.withClearColor(Color.rgb(0.62, 0.74, 0.86)) |> Frame.withSkyGradient(Color.rgb(0.20, 0.42, 0.75)) in
  let room = Frame.createLit(camera, hallScene, List.append(
      lamps |> List.map((z) => Light.point(v(0.0, hall.h - 0.5, z), Color.rgb(1.0, 0.93, 0.72), 0.9, 7.0)),
      [Light.ambient(Color.rgb(0.22, 0.20, 0.15))])) in
  (if m.inside then room |> Frame.withPortal(List.reverse(door), garden)
   else garden |> Frame.withPortal(door, room))
    |> Frame.withPortalsFrom(v(m.x, if Option.isSome(m.head) then headFrom(m.yaw, m.head).y else eyeHeight, m.z))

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
// On your own feet, the view centred at `start`: in at the door and out, the
// camera staying outside; aslant too, but not through a wall.
let pose = (right: float, ahead: float): Option.t<Input.pose> =>
  Option.Some({ position: { x: right, y: 1.7, z: 0.0 - ahead }, orientation: { x: 0.0, y: 0.0, z: 0.0, w: 1.0 } })
let start = follow({ atDoor with yaw: 0.0 }, pose(0.0, 0.0))
// Walks to (x, z), facing north, where right is -x.
let onFoot = (m: Model, x: float, z: float): Model =>
  let (x0, z0) = (m.x, m.z) in
  let from = headFrom(0.0, m.head) in
  List.range(40.0) |> List.fold((at, k) => let t = (k + 1.0) / 40.0 in follow(at, pose(0.0 - from.x - t * (x - x0), from.z + t * (z - z0))), m)
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.001
let headOf = (m: Model): Input.point3 => match m.head with
  | Option.Some(p) => Camera3D.mapTrackedPose(cameraOf(m), p).position
  | Option.None => { x: m.x, y: eyeHeight, z: m.z }
let gone = onFoot(start, 0.0, 0.7)
expect gone.inside && near(gone.z, 0.7) && near(headFrom(0.0, gone.head).z, 1.7)
expect let m = onFoot(gone, 0.0, -0.1) in not m.inside && near(m.z, -0.1)
expect not onFoot(onFoot(start, 0.9, -0.5), 0.9, 0.7).inside
expect follow({ start with x: 0.3, z: -0.05 }, pose(-0.3, 0.2)).inside && not follow({ start with x: 0.6, z: -0.05 }, pose(0.3, 0.2)).inside
// The camera puts the head where the player is, and turning is about it.
expect let m = tick({ gone with turn: 1.0 }, 0.5, 0.0) in let h = headOf(m) in m.yaw > 0.5 && near(h.x, gone.x) && near(h.z, gone.z) && near(h.y, 1.7)
// Recentring, or a headset waking up across the room, moves nobody.
expect let m = follow(gone, pose(0.0, 0.0)) in m.inside && near(m.z, 0.7) && near(headOf(m).z, 0.7)
expect let m = follow({ init with head: Option.None }, pose(2.0, 3.0)) in near(m.x, init.x) && near(headOf(m).z, init.z)
// Leant into a wall, the thumbstick takes you back out, and no farther in.
expect let m = onFoot(gone, 1.5, 0.7) in step(m, 1.53, 0.7).x == m.x && step(m, 1.47, 0.7).x < 1.48
