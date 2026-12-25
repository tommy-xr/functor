// The fourth shed: a tiled room with a hole in its floor and one in its
// ceiling, and they are the same hole. What falls out at the bottom falls in
// at the top, no slower.
//
// Physics knows one room. A ball that sinks past the floor is put back
// `high` metres up, at the speed it had; it draws a room above and a room below
// itself as well, so it shows on both sides of the hole while it passes.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box

let half = 2.8
let deep = 6.0
let high = 3.2
let hole = { half: 0.8, z: 3.1 }
let ball = Kit.ball
let teal = c(0.60, 0.84, 0.80)

// A floor `t` thick on `y`, with the hole in it.
let holed = (y: float, t: float): List<Kit.Box> =>
  let (near, far) = (hole.z - hole.half, hole.z + hole.half) in
  List.append([box(0.0, y, near / 2.0, 2.0 * half, t, near), box(0.0, y, (far + deep) / 2.0, 2.0 * half, t, deep - far)],
    Kit.sides |> List.map((s) => box(s * (half + hole.half) / 2.0, y, hole.z, half - hole.half, t, 2.0 * hole.half)))
// A steel lip round it.
let lip = (y: float): List<Kit.Box> => Kit.sides |> List.concatMap((s) =>
  [box(s * (hole.half + 0.04), y, hole.z, 0.08, 0.03, 2.0 * hole.half + 0.16), box(0.0, y, hole.z + s * (hole.half + 0.04), 2.0 * hole.half, 0.03, 0.08)])
let still: Scene.t = Scene.group([
  Kit.clad(Kit.tiles, teal, List.flatten([Kit.walls(half, deep, high), holed(-0.1, 0.1), holed(high, 0.1)])),
  Kit.clad(Kit.steel, Kit.grey(0.45), List.append(lip(0.0), lip(high - 0.03))),
  Kit.glowing(c(0.86, 1.0, 0.96), Kit.sides |> List.map((s) => box(s * 1.9, high - 0.03, hole.z, 0.22, 0.03, 2.4)))])
let solids: List<Kit.Solid> = [Kit.under(box(0.0, 0.0, hole.z, 2.0 * hole.half - 0.2, 1.0, 2.0 * hole.half - 0.2)), ..Kit.enclosing(half, deep)]

// The hole's corners in the plane `y`, seen from above or from below.
let rim = (x: float, y: float, fromAbove: bool): List<Vec3.t> =>
  let corners = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)] |> List.map((e) => let (s, t) = e in v(x + s * hole.half, y, hole.z + t * hole.half)) in
  if fromAbove then corners else List.reverse(corners)
// The room `up` rooms above, the balls at `at`, for a shed at `x`.
let plain = (camera: Camera3D.t, x: float, at: List<Vec3.t>, up: float): Frame.t =>
  let rise = up * high in
  let balls = at |> List.concatMap((p) => [-1.0, 0.0, 1.0] |> List.map((k) => p |> Vec3.add(v(0.0, (up + k) * high, 0.0)))) in
  Frame.createLit(camera, Scene.group([still |> Scene.translate(v(x, rise, 0.0)), Kit.balls(balls)]),
    [Light.ambient(c(0.22, 0.27, 0.27)), ..Kit.sides |> List.map((s) => Light.point(v(x + 1.7 * s, rise + high - 0.4, hole.z), c(0.86, 1.0, 0.96), 0.9, 6.0))])
// And through its hole the next, `more` of them.
let onward = (camera: Camera3D.t, x: float, at: List<Vec3.t>, step: float, up: float, more: float): Frame.t =>
  let here = plain(camera, x, at, up) in
  if more == 0.0 then here
  else here |> Frame.withPortal(rim(x, if step < 0.0 then up * high else (up + 1.0) * high, step < 0.0), onward(camera, x, at, step, up + step, more - 1.0))
let rooms = 5.0
let frame = (camera: Camera3D.t, x: float, at: List<Vec3.t>): Frame.t =>
  plain(camera, x, at, 0.0)
    |> Frame.withPortal(rim(x, 0.0, true), onward(camera, x, at, -1.0, -1.0, rooms))
    |> Frame.withPortal(rim(x, high, false), onward(camera, x, at, 1.0, 1.0, rooms))

// ---- Physics -----------------------------------------------------------------------

// The room about the hole, the walls about the doorway, and its door and the grass outside,
// where a ball can roll out.
let bodies = (x: float): List<Physics.body> =>
  let t = 0.5 in
  List.flatten([holed(0.0 - t, t), holed(high, t), Kit.sides |> List.map((s) => box(s * (half + t / 2.0), 0.0, deep / 2.0, t, high, deep)),
    Kit.front(half, high),
    [Shed.ajar(Yard.hinge(x)), box(0.0, 0.0 - t, -40.0, 80.0, t, 80.0), box(0.0, 0.0, deep + t / 2.0, 2.0 * half, high, t)]])
    |> List.indexedMap((k, b) => Physics.fixed(Physics.tag($"shaft-{k}"), Physics.box(b.w, b.h, b.d)) |> Physics.at(v(x + b.x, b.y, b.z)) |> Physics.restitution(0.7))
// The nearest place to `p` for a ball let go in the room at `x`, clear of its walls.
let within = (x: float, p: Vec3.t): Vec3.t =>
  let dx = Math.clamp(ball - half, half - ball, Vec3.x(p) - x) in
  let inner = Kit.thick + ball in
  let z = Math.clamp(if Math.abs(dx) < Kit.door.half - ball then -1.0 else inner, deep - ball, Vec3.z(p)) in
  v(x + dx, Math.clamp(ball, (if z < inner then Kit.door.h else high) - ball, Vec3.y(p)), z)
// Where a ball at height `y` belongs: past one hole, it is in at the other.
let wrapped = (y: float): float => if y < 0.0 then y + high else if y > high then y - high else y
expect wrapped(-0.1) == high - 0.1 && wrapped(1.0) == 1.0 && wrapped(high + 0.5) == 0.5
