// examples/liminal — four garden sheds in a field at night, and what is in them
// (`Frame.withPortal`): a road tunnel, a warehouse, a room with the shed in it,
// and a hole in a floor that comes out of the ceiling above it. In the grass,
// a door frame that leads out of another one, behind you (`Frame.withPortalTo`).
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
let moved = (m: Model, x: float, z: float): Model =>
  let at = { m with x: x, z: z, space: entered(m.space, m.x, m.z, x, z) } in
  if free(at.space, x, z) then { at with clear: { x: x, y: z } } else at
// The thumbstick stops at walls. Your feet may have put you in one: then only back out.
let step = (m: Model, x: float, z: float): Model =>
  let off = (x: float, z: float): float => Math.hypot(x - m.clear.x, z - m.clear.y) in
  if free(entered(m.space, m.x, m.z, x, z), x, z) || off(x, z) < off(m.x, m.z) then moved(m, x, z) else m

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
// `m`, who was at `was`: at the other gate, if the way here went through one.
let gated = (was: Model, m: Model): Model =>
  match if was.space == InYard then Gate.crossed(eyeOf(was), eyeOf(m)) else Option.None with
  | Option.None => m
  | Option.Some(g) =>
    let to = (x: float, z: float): Vec3.t => Frame.through(Gate.opening(g.from), Gate.opening(g.to), v(x, 0.0, z)) in
    let (at, clear) = (to(m.x, m.z), to(m.clear.x, m.clear.y)) in
    { m with x: Vec3.x(at), z: Vec3.z(at), yaw: m.yaw + g.to.yaw - g.from.yaw, clear: { x: Vec3.x(clear), y: Vec3.z(clear) } }
// Walking in the room: nothing can stop your feet. A leap is a recentred view, not a step.
let follow = (m: Model, head: Option.t<Input.pose>): Model =>
  let (was, now) = (headFrom(m.yaw, m.head), headFrom(m.yaw, head)) in
  let (dx, dz) = (now.x - was.x, now.z - was.z) in
  let seen = { m with head: head } in
  if Option.isSome(m.head) && Math.hypot(dx, dz) < 0.5 then gated(m, moved(seen, m.x + dx, m.z + dz)) else seen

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

let walk = (m: Model, dt: float): Model =>
  let yaw = m.yaw + 1.6 * m.turn * dt in
  let turned = { m with yaw: yaw, pitch: Math.clamp(-1.5, 1.5, m.pitch + 1.2 * m.nod * dt) } in
  // Forward is (sin yaw, cos yaw); right is (-cos yaw, sin yaw).
  let dx = 2.2 * dt * (m.walk * Math.sin(yaw) - m.strafe * Math.cos(yaw)) in
  let dz = 2.2 * dt * (m.walk * Math.cos(yaw) + m.strafe * Math.sin(yaw)) in
  let along = step(turned, m.x + dx, m.z) in
  gated(turned, step(along, along.x, along.z + dz))

let ballTag = (b: Ball): Physics.tag => Physics.tag($"ball-{b.id}")
let most = 12.0
let tick = (m: Model, dt: float, tts: float) =>
  // A ball past the hole is in at the other: `Physics.teleport` keeps its speed.
  let through = m.balls |> List.concatMap((b) =>
    let p = Physics.position(ballTag(b)) in
    let y = Shaft.wrapped(p.y) in if y == p.y then [] else [Physics.teleport(ballTag(b), v(p.x, y, p.z))]) in
  let balls = List.append(m.thrown, m.balls) in
  let kept = if List.length(balls) > most then [falling, ..List.drop(List.length(balls) - most + 1.0, balls)] else balls in
  ({ walk(m, dt) with balls: kept, thrown: [] }, Effect.batch(through))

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
// The gates to draw: those before you, or close enough to be stepping through.
let facing = (m: Model): Vec3.t => match m.head with
  | Option.Some(pose) => point(Camera3D.mapTrackedPose(cameraAt(0.0, 0.0, 0.0, m.yaw, 0.0), pose).forward)
  | Option.None => ahead(m)
let gatesSeen = (m: Model): List<Gate.Gate> => Gate.gates |> List.filter((g) =>
  let (dx, dz) = (g.from.x - m.x, g.from.z - m.z) in
  let (_, past) = Gate.within(g.from, m.x, m.z) in
  past <= 0.0 && (Math.hypot(dx, dz) < 2.0 || dx * Vec3.x(facing(m)) + dz * Vec3.z(facing(m)) > 0.0))
// The yard through a gate, and through the same gate there, `more` times over, one shed deep.
let through = (m: Model, camera: Camera3D.t, more: float, g: Gate.Gate, yard: Frame.t): Frame.t =>
  if more == 0.0 then yard
  else yard |> Frame.withPortalTo(Gate.opening(g.from), Gate.opening(g.to), through(m, camera, more - 1.0, g, onward(m, camera, InYard, true, 1.0)))
let draw = (m: Model, tts: float) =>
  let camera = cameraOf(m) in
  let whole = (space: Space, frame: Frame.t): Frame.t => if space == InYard then gatesSeen(m) |> List.fold((frame, g) => through(m, camera, 2.0, g, frame), frame) else frame in
  doorsOf(m.space) |> List.fold((frame, d) => frame |> Frame.withPortal(opening(d), whole(d.to, onward(m, camera, d.to, d.inward, far))), whole(m.space, alone(m, camera, m.space)))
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
// Holding W for `n` steps from `off` to the left of a gate's middle, 0.3 m before it.
let walked = (w: Gate.Way, off: float, n: float): Model =>
  let p = Gate.left(w, off, 0.0) in
  let from = jump(init, { init with x: Vec3.x(p) - 0.3 * Math.sin(w.yaw), z: Vec3.z(p) - 0.3 * Math.cos(w.yaw) }) in
  List.range(n) |> List.fold((m, _) => walk(m, 1.0 / 60.0), { from with walk: 1.0, yaw: w.yaw })
let past = (w: Gate.Way, off: float, by: float, m: Model): bool => let (left, along) = Gate.within(w, m.x, m.z) in near(left, off) && near(along, by) && near(Math.sin(m.yaw - w.yaw), 0.0) && Math.cos(m.yaw - w.yaw) > 0.0
// Through either gate and out of the other, anywhere between the posts; beside it, straight on.
let on = 30.0 * 2.2 / 60.0 - 0.3
expect Gate.gates |> List.all((g) => [-0.18, 0.0, 0.18] |> List.all((off) => walked(g.from, off, 30.0) |> past(g.to, off, on)))
expect Gate.gates |> List.all((g) => [-1.0, 1.0] |> List.all((off) => walked(g.from, off, 30.0) |> past(g.from, off, on)))
// Only one you face shows, on or back.
expect List.length(gatesSeen({ init with x: Gate.near.x, z: Gate.near.z - 0.1 })) == 1.0 && List.length(gatesSeen({ init with x: Gate.near.x, z: Gate.near.z + 1.0 })) == 0.0
expect (gatesSeen({ init with yaw: Math.pi }) |> List.map((g) => g.to.z)) == [Gate.near.z]
// Balls fly only where the hole is.
expect List.length(throwing(init, eyeOf(init), ahead(init)).thrown) == 1.0
expect List.length(throwing({ init with space: InShaft }, eyeOf(init), ahead(init)).thrown) == 2.0
// On your own feet, the view centred outside the door: in, and out again.
let pose = (ahead: float): Option.t<Input.pose> => Option.Some({ position: { x: 0.0, y: 1.7, z: 0.0 - ahead }, orientation: { x: 0.0, y: 0.0, z: 0.0, w: 1.0 } })
let onFoot = (from: float, to: float, m: Model): Model => List.range(21.0) |> List.fold((m, k) => follow(m, pose(Math.lerp(to, k / 20.0, from))), m)
let inside = { before(-3.0) with z: -1.0 } |> onFoot(0.0, 2.0)
expect inside.space == InRoom(0.0) && near(inside.z, 1.0) && (inside |> onFoot(2.0, 0.5)).space == InYard
// Rising or ducking through a gate: over its lintel isn't through it.
let ducked = (y0: float, y1: float): float =>
  let head = (ahead: float, y: float): Option.t<Input.pose> => pose(ahead) |> Option.map((p) => { p with position: { p.position with y: y } }) in
  follow({ jump(init, { init with x: Gate.near.x, z: Gate.near.z - 0.05 }) with head: head(0.0, y0) }, head(0.1, y1)).z
expect near(ducked(2.06, 1.99), Gate.near.z + 0.05) && near(ducked(1.99, 2.06), Gate.near.z + 0.05)
expect near(ducked(2.02, 1.9), Gate.far.z + 0.05) && near(ducked(1.9, 2.02), Gate.far.z + 0.05)
