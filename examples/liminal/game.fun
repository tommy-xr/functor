// examples/liminal — four garden sheds in a field at night, and what is in them
// (`Frame.withPortal`): a road tunnel, a warehouse, a room with the shed in it,
// and a hole in a floor that comes out of the ceiling above it. In the grass,
// a door frame that leads out of another one (`Frame.withPortalTo`).
//
//   W/A/S/D walk, the mouse or arrows look, Space throws a ball (in the fourth);
//   1 to 5 jump: the yard, then into each shed. On a headset, the thumbsticks or
//   your own feet, and the right trigger throws.
//
// Every space shares the world's coordinates with the yard: what changes on
// the way through a shed's door is which one you are in. A door frame in the
// grass changes where you are instead.

let v = Vec3.make
let door = Kit.door

// ---- The spaces, and the doors between them ------------------------------------------

// `InRoom(n)` is `n` sheds deep.
type Space =
  | InYard
  | InTunnel
  | InWarehouse
  | InRoom(n: float)
  | InShaft

let sheds = List.zip([InTunnel, InWarehouse, InRoom(0.0), InShaft], Yard.sheds)
let xOf = (space: Space): float => match space with
  | InYard => 0.0
  | InTunnel => Yard.at.tunnel
  | InWarehouse => Yard.at.warehouse
  | InRoom(_) => Yard.at.room
  | InShaft => Yard.at.shaft

// A doorway about (x, z), `inward` if you go through it to the north.
type Door = { x: float, z: float, inward: bool, to: Space }
let doorsOf = (space: Space): List<Door> => match space with
  | InYard => sheds |> List.map((e) => let (x, to) = e in { x: x, z: 0.0, inward: true, to: to })
  | InRoom(n) => [{ x: xOf(space), z: Room.apart * (n + 1.0), inward: true, to: InRoom(n + 1.0) }, { x: xOf(space), z: Room.apart * n, inward: false, to: if n == 0.0 then InYard else InRoom(n - 1.0) }]
  | _ => [{ x: xOf(space), z: 0.0, inward: false, to: InYard }]
// Its corners, counter-clockwise from the side you come from.
let opening = (d: Door): List<Vec3.t> =>
  let corners = [(1.0, 0.0), (-1.0, 0.0), (-1.0, door.h), (1.0, door.h)] |> List.map((e) => let (s, y) = e in v(d.x + s * door.half, y, d.z)) in
  if d.inward then corners else List.reverse(corners)

let solidsOf = (space: Space): List<Kit.Solid> =>
  let (solids, z) = (match space with
    | InYard => (Yard.solids, 0.0)
    | InTunnel => (Tunnel.solids, 0.0)
    | InWarehouse => (Warehouse.solids, 0.0)
    | InRoom(n) => (Room.solids, n * Room.apart)
    | InShaft => (Shaft.solids, 0.0)) in
  let x = xOf(space) in solids |> List.map((s) => Kit.shifted(x, z, s))

// ---- Walking -------------------------------------------------------------------------

type Look =
  | Fresh
  | MouseAt(x: float, y: float)
type Ball = { id: float, from: Vec3.t, velocity: Vec3.t }
// (x, z) is where the player's head is, and `clear` where it last was clear of
// the walls; on a headset `head` is its pose in the room.
type Model = { x: float, z: float, yaw: float, pitch: float, space: Space, walk: float, strafe: float, turn: float, nod: float, look: Look,
  head: Option.t<Input.pose>, clear: Input.point2, balls: List<Ball>, thrown: List<Ball>, next: float, trigger: bool }
// One ball falls for ever.
let falling: Ball = { id: 0.0, from: v(xOf(InShaft), 2.4, Shaft.hole.z), velocity: v(0.0, 0.0, 0.0) }
let init: Model = { x: 0.0, z: -9.5, yaw: 0.0, pitch: 0.0, space: InYard, walk: 0.0, strafe: 0.0, turn: 0.0, nod: 0.0, look: Fresh,
  head: Option.None, clear: { x: 0.0, y: -9.5 }, balls: [], thrown: [falling], next: 1.0, trigger: false }

// How close to a wall you can stand.
let reach = 0.25
let free = (space: Space, x: float, z: float): bool =>
  not (solidsOf(space) |> List.any((s) => x > s.x0 - reach && x < s.x1 + reach && z > s.z0 - reach && z < s.z1 + reach))
// On a doorway's plane is through it, going in, and still in, coming out.
// The space someone in `space` is in after going straight from (x0, z0) to (x1, z1).
let entered = (space: Space, x0: float, z0: float, x1: float, z1: float): Space =>
  doorsOf(space) |> List.find((d) =>
    let (from, to) = (z0 - d.z, z1 - d.z) in
    (if d.inward then from < 0.0 && to >= 0.0 else from >= 0.0 && to < 0.0) && Math.abs(Math.lerp(x1, from / (from - to), x0) - d.x) < door.half)
    |> Option.map((d) => d.to) |> Option.defaultValue(space)
// `m` after going straight to (x, z), walls or not; through a gate, to the other one.
let gone = (m: Model, x: float, z: float): Model =>
  match if m.space == InYard then Gate.crossed(m.x, m.z, x, z) else Option.None with
  | Option.Some(g) =>
    let p = Frame.through(Gate.opening(g.from), Gate.opening(g.to), v(x, 0.0, z)) in
    { m with x: Vec3.x(p), z: Vec3.z(p), yaw: m.yaw + g.to.yaw - g.from.yaw, clear: { x: g.to.x, y: g.to.z } }
  | Option.None => { m with x: x, z: z, space: entered(m.space, m.x, m.z, x, z) }
let moved = (m: Model, x: float, z: float): Model =>
  let at = gone(m, x, z) in
  if free(at.space, at.x, at.z) then { at with clear: { x: at.x, y: at.z } } else at
// The thumbstick stops at walls. Your feet may have put you in one: then only back out.
let step = (m: Model, x: float, z: float): Model =>
  let off = (x: float, z: float): float => Math.hypot(x - m.clear.x, z - m.clear.y) in
  let at = gone(m, x, z) in
  if free(at.space, at.x, at.z) || off(x, z) < off(m.x, m.z) then moved(m, x, z) else m

// On a headset the camera stands on the floor where the view was last centred,
// and the head is wherever the player has walked to from there.
let config = Config.create() |> Config.xr(Xr.create() |> Xr.floorLocked(true))
let eyeHeight = 1.6
let cameraAt = (x: float, y: float, z: float, yaw: float, pitch: float): Camera3D.t =>
  Camera3D.firstPerson(v(x, y, z), Angle.radians(yaw), Angle.radians(pitch), 70deg) |> Camera3D.clip(0.05, 170.0)
let headFrom = (yaw: float, head: Option.t<Input.pose>): Input.point3 => match head with
  | Option.Some(pose) => Camera3D.mapTrackedPose(cameraAt(0.0, 0.0, 0.0, yaw, 0.0), pose).position
  | Option.None => { x: 0.0, y: 0.0, z: 0.0 }
// The camera that puts the head at (x, z).
let cameraOf = (m: Model): Camera3D.t =>
  let head = headFrom(m.yaw, m.head) in
  if Option.isSome(m.head) then cameraAt(m.x - head.x, 0.0, m.z - head.z, m.yaw, 0.0) else cameraAt(m.x, eyeHeight, m.z, m.yaw, m.pitch)
let eyeOf = (m: Model): Vec3.t => v(m.x, if Option.isSome(m.head) then headFrom(m.yaw, m.head).y else eyeHeight, m.z)
// Walking in the room: nothing can stop your feet. A leap is a recentred view, not a step.
let follow = (m: Model, head: Option.t<Input.pose>): Model =>
  let (was, now) = (headFrom(m.yaw, m.head), headFrom(m.yaw, head)) in
  let (dx, dz) = (now.x - was.x, now.z - was.z) in
  let seen = { m with head: head } in
  if Option.isSome(m.head) && Math.hypot(dx, dz) < 0.5 then moved(seen, m.x + dx, m.z + dz) else seen

// ---- Input ---------------------------------------------------------------------------

let mouseMove = (m: Model, x: float, y: float): Model => match m.look with
  | Fresh => { m with look: MouseAt(x, y) }
  | MouseAt(x0, y0) => { m with yaw: m.yaw - 0.003 * (x - x0), pitch: Math.clamp(-1.5, 1.5, m.pitch - 0.003 * (y - y0)), look: MouseAt(x, y) }
let throwing = (m: Model, from: Vec3.t, along: Vec3.t): Model =>
  if m.space != InShaft then m
  else { m with next: m.next + 1.0, thrown: List.append([{ id: m.next, from: Shaft.within(xOf(InShaft), from |> Vec3.add(along |> Vec3.scale(0.4))), velocity: along |> Vec3.scale(4.0) }], m.thrown) }
let ahead = (m: Model): Vec3.t => v(Math.sin(m.yaw) * Math.cos(m.pitch), Math.sin(m.pitch), Math.cos(m.yaw) * Math.cos(m.pitch))
// The yard; then just inside each shed.
let views = [(Key.Num1, init), ..List.zip([Key.Num2, Key.Num3, Key.Num4, Key.Num5], sheds) |> List.map((e) => let (shed, key) = e in let (x, space) = shed in (key, { init with x: x, z: 0.4, space: space }))]
let jump = (m: Model, to: Model): Model => { m with x: to.x, z: to.z, yaw: 0.0, pitch: 0.0, space: to.space, clear: { x: to.x, y: to.z } }
let point = (p: Input.point3): Vec3.t => v(p.x, p.y, p.z)

let axis = (less: Key.t, more: Key.t, keys: List<Key.t>): float =>
  let on = (k: Key.t): float => if List.any((h) => h == k, keys) then 1.0 else 0.0 in on(more) - on(less)
let sampledInput = (m: Model, snap: Input.snapshot): Model =>
  let keys = snap.heldKeys in
  let m = { m with walk: axis(Key.S, Key.W, keys), strafe: axis(Key.A, Key.D, keys), turn: axis(Key.Right, Key.Left, keys), nod: axis(Key.Down, Key.Up, keys) } in
  let m = snap.pressedKeys |> List.fold((m, k) => views |> List.find((e) => let (key, _) = e in key == k) |> Option.map((e) => let (_, to) = e in jump(m, to)) |> Option.defaultValue(m), m) in
  let m = if List.any((k) => k == Key.Space, snap.pressedKeys) then throwing(m, eyeOf(m), ahead(m)) else m in
  match snap.xr with
  | Option.None => m
  | Option.Some(xr) =>
    let m = { follow(m, if Option.isSome(xr.head) then xr.head else m.head) with walk: m.walk + xr.left.thumbstick.y, strafe: m.strafe + xr.left.thumbstick.x, turn: m.turn - xr.right.thumbstick.x } in
    let pulled = xr.right.trigger > 0.5 in
    let thrown = if pulled && not m.trigger then xr.right.aim |> Option.map((aim) => let p = Camera3D.mapTrackedPose(cameraOf(m), aim) in throwing(m, point(p.position), point(p.forward))) |> Option.defaultValue(m) else m in
    { thrown with trigger: pulled }

let ballTag = (b: Ball): Physics.tag => Physics.tag($"ball-{b.id}")
let most = 12.0
let tick = (m: Model, dt: float, tts: float) =>
  let yaw = m.yaw + 1.6 * m.turn * dt in
  let turned = { m with yaw: yaw, pitch: Math.clamp(-1.5, 1.5, m.pitch + 1.2 * m.nod * dt) } in
  // Forward is (sin yaw, cos yaw); right is (-cos yaw, sin yaw).
  let dx = 2.2 * dt * (m.walk * Math.sin(yaw) - m.strafe * Math.cos(yaw)) in
  let dz = 2.2 * dt * (m.walk * Math.cos(yaw) + m.strafe * Math.sin(yaw)) in
  let along = step(turned, m.x + dx, m.z) in
  // Through a gate, `dz` points the old way.
  let walked = if along.yaw == yaw then step(along, along.x, along.z + dz) else along in
  // A ball past the hole is in at the other: `Physics.teleport` keeps its speed.
  let through = m.balls |> List.concatMap((b) =>
    let p = Physics.position(ballTag(b)) in
    let y = Shaft.wrapped(p.y) in if y == p.y then [] else [Physics.teleport(ballTag(b), v(p.x, y, p.z))]) in
  let balls = List.append(m.thrown, m.balls) in
  let kept = if List.length(balls) > most then [falling, ..List.drop(List.length(balls) - most + 1.0, balls)] else balls in
  ({ walked with balls: kept, thrown: [] }, Effect.batch(through))

let physics = (m: Model) => Physics.scene(v(0.0, -9.8, 0.0), List.append(m.balls |> List.map((b) =>
  let body = Physics.dynamic(ballTag(b), Physics.sphere(Shaft.ball)) |> Physics.at(b.from) |> Physics.velocity(b.velocity) |> Physics.restitution(0.75) |> Physics.continuous in
  // The endless one has drag, to settle at a speed you can watch, and is a
  // sensor: a ball thrown at it would knock it off the hole.
  if b.id == 0.0 then body |> Physics.linearDamping(2.6) |> Physics.sensor else body |> Physics.linearDamping(0.6)), Shaft.bodies(xOf(InShaft))))

// ---- Drawing -------------------------------------------------------------------------

// How many rooms on, or back, you can see.
let far = 7.0
let ballsAt = (m: Model): List<Vec3.t> => m.balls |> List.map((b) => Physics.position(ballTag(b)) |> point)
let alone = (m: Model, camera: Camera3D.t, space: Space): Frame.t => match space with
  | InYard => Yard.frame(camera, ballsAt(m) |> List.filter((p) => Vec3.z(p) < Shaft.ball))
  | InTunnel => Tunnel.frame(camera, xOf(space), if m.space == InTunnel then m.z else 0.0)
  | InWarehouse => Warehouse.frame(camera, xOf(space))
  | InRoom(n) => Room.frame(camera, xOf(space), n)
  | InShaft => Shaft.frame(camera, xOf(space), ballsAt(m))
// `space`, and what its doors lead on to: those going the way `inward`, `more` of them deep.
let onward = (m: Model, camera: Camera3D.t, space: Space, inward: bool, more: float): Frame.t =>
  if more == 0.0 then alone(m, camera, space)
  else doorsOf(space) |> List.filter((d) => d.inward == inward) |> List.fold((frame, d) => frame |> Frame.withPortal(opening(d), onward(m, camera, d.to, inward, more - 1.0)), alone(m, camera, space))
let draw = (m: Model, tts: float) =>
  let camera = cameraOf(m) in
  let here = doorsOf(m.space) |> List.fold((frame, d) => frame |> Frame.withPortal(opening(d), onward(m, camera, d.to, d.inward, far)), alone(m, camera, m.space)) in
  // Through a gate: the yard again, and one shed deep.
  (if m.space == InYard then Gate.gates |> List.fold((frame, g) => frame |> Frame.withPortalTo(Gate.opening(g.from), Gate.opening(g.to), onward(m, camera, InYard, true, 1.0)), here) else here)
    |> Frame.withPortalsFrom(eyeOf(m))

// ---- Tests ---------------------------------------------------------------------------

// Walks straight to (x, z) in small steps.
let walkTo = (x: float, z: float, m: Model): Model =>
  let n = Math.ceil(Math.hypot(x - m.x, z - m.z) / 0.05) in
  let (dx, dz) = ((x - m.x) / n, (z - m.z) / n) in List.range(n) |> List.fold((at, _) => step(at, at.x + dx, at.z + dz), m)
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.001
let before = (x: float): Model => jump(init, { init with x: x, z: -2.0 })
// Into each shed, farther than it is deep, and out again.
expect sheds |> List.all((e) => let (x, space) = e in let m = before(x) |> walkTo(x, 2.0) in m.space == space && near(m.z, 2.0) && (m |> walkTo(x, -2.0)).space == InYard)
expect (before(9.0) |> walkTo(9.0, 100.0)).z > 99.0
// A room in a room in a room; and as many doors back.
let deep = before(-3.0) |> walkTo(-3.0, 17.0)
expect deep.space == InRoom(3.0) && near(deep.z, 17.0)
expect (deep |> walkTo(-3.0, 1.0)).space == InRoom(0.0) && (deep |> walkTo(-3.0, -1.0)).space == InYard
// Nor through walls, into the hole, or out of the back.
expect let m = before(4.0) |> walkTo(4.0, 2.0) in m.space == InYard && m.z < 0.0
expect (before(-9.0) |> walkTo(-9.0, 5.0)).z < Shaft.hole.z - Shaft.hole.half
expect (before(3.0) |> walkTo(3.0, 60.0)).z < Warehouse.deep
// Stopping right on a doorway, either way.
expect let m = step(before(-9.0), -9.0, 0.0) in m.space == InShaft && step(m, -9.0, -0.05).space == InYard
expect let m = step({ before(-9.0) with z: 0.05, space: InShaft }, -9.0, 0.0) in m.space == InShaft && step(m, -9.0, 0.05).space == InShaft
// Balls start inside the walls, or in the doorway.
expect let p = Shaft.within(-9.0, v(-9.0 + Shaft.half, 9.0, -0.3)) in near(Vec3.x(p), -9.0 + Shaft.half - Shaft.ball) && Vec3.y(p) < Shaft.high && near(Vec3.z(p), Kit.thick + Shaft.ball)
expect let p = Shaft.within(-9.0, v(-9.0, 2.1, 0.04)) in near(Vec3.z(p), 0.04) && near(Vec3.y(p), Kit.door.h - Shaft.ball)
// Through a gate, and back; past one, not.
let past = (w: Gate.Way, by: float, m: Model): bool => let (left, along) = Gate.within(w, m.x, m.z) in near(left, 0.0) && near(along, by)
let gated = step({ init with x: Gate.near.x, z: Gate.near.z - 0.1 }, Gate.near.x, Gate.near.z + 0.1)
expect past(Gate.far, 0.1, gated) && near(gated.yaw, Gate.far.yaw)
let returned = step(gated, Gate.far.x - 0.1 * Math.sin(Gate.far.yaw), Gate.far.z - 0.1 * Math.cos(Gate.far.yaw))
expect past(Gate.near, -0.1, returned) && near(returned.yaw, 0.0)
expect near((before(1.5) |> walkTo(1.5, -4.0)).x, 1.5)
// Balls fly only where the hole is.
expect List.length(throwing(init, eyeOf(init), ahead(init)).thrown) == 1.0
expect List.length(throwing({ init with space: InShaft }, eyeOf(init), ahead(init)).thrown) == 2.0
// On your own feet, the view centred outside the door: in, and out again.
let pose = (ahead: float): Option.t<Input.pose> => Option.Some({ position: { x: 0.0, y: 1.7, z: 0.0 - ahead }, orientation: { x: 0.0, y: 0.0, z: 0.0, w: 1.0 } })
let onFoot = (from: float, to: float, m: Model): Model => List.range(21.0) |> List.fold((m, k) => follow(m, pose(Math.lerp(to, k / 20.0, from))), m)
let inside = { before(-3.0) with z: -1.0 } |> onFoot(0.0, 2.0)
expect inside.space == InRoom(0.0) && near(inside.z, 1.0) && (inside |> onFoot(2.0, 0.5)).space == InYard
