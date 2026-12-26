// Two door frames standing in the grass, each the other side of the other:
// `Frame.withPortalTo` shows the way through and `Frame.through` takes you.
// The way in at the near one is out of the far one, facing the near one again:
// walk on, and you never get past it.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box
let door = Kit.door

// The middle of a doorway, and the way you're facing as you go through it.
type Way = { x: float, z: float, yaw: float }
type Gate = { from: Way, to: Way }
let back = (w: Way): Way => { w with yaw: w.yaw + Math.pi }
let near: Way = { x: 3.2, z: -4.5, yaw: 0.0 }
let far: Way = { x: 3.2, z: -14.0, yaw: 0.0 }
let gates: List<Gate> = [{ from: near, to: far }, { from: back(far), to: back(near) }]

// How far (x, z) is to the left of the middle, and past the doorway.
let within = (w: Way, x: float, z: float): (float, float) =>
  let (dx, dz, s, k) = (x - w.x, z - w.z, Math.sin(w.yaw), Math.cos(w.yaw)) in (dx * k - dz * s, dx * s + dz * k)
let left = (w: Way, by: float, y: float): Vec3.t => v(w.x + by * Math.cos(w.yaw), y, w.z - by * Math.sin(w.yaw))
// Its corners, counter-clockwise from the side you come from.
let opening = (w: Way): List<Vec3.t> => [left(w, door.half, 0.0), left(w, -door.half, 0.0), left(w, -door.half, door.h), left(w, door.half, door.h)]
// The gate an eye goes through on the way from `a` to `b`.
let crossed = (a: Vec3.t, b: Vec3.t): Option.t<Gate> => gates |> List.find((g) =>
  let (from, before) = within(g.from, Vec3.x(a), Vec3.z(a)) in
  let (to, after) = within(g.from, Vec3.x(b), Vec3.z(b)) in
  let at = before / (before - after) in
  before <= 0.0 && after > 0.0 && Math.abs(Math.lerp(to, at, from)) < door.half && Math.lerp(Vec3.y(b), at, Vec3.y(a)) < door.h)

let post = 0.09
let frame = Kit.painted(c(0.62, 0.60, 0.55), List.append([box(0.0, door.h, 0.0, 2.0 * (door.half + post), post, post)],
  Kit.sides |> List.map((s) => box(s * (door.half + post / 2.0), 0.0, 0.0, post, door.h, post))))
let scene: Scene.t = Scene.group([near, far] |> List.map((w) => frame |> Scene.rotateY(Angle.radians(w.yaw)) |> Scene.translate(v(w.x, 0.0, w.z))))
let solids: List<Kit.Solid> = [near, far] |> List.concatMap((w) => Kit.sides |> List.map((s) =>
  let p = left(w, s * (door.half + post / 2.0), 0.0) in Kit.under(box(Vec3.x(p), 0.0, Vec3.z(p), post, 1.0, post))))
