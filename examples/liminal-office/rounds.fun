// Round things: drums and pipes along a beam, balls, and shapes turned about
// y. One mesh each, instanced, so any number of a finish merge into one draw.

let v = Vec3.make
let sidesOf = 14.0
// `n` points `r` out, turning as `Cars.skin` wants them, `at` placing each.
let ring = (n: float, at: (float, float) => Vec3.t): List<Vec3.t> =>
  List.range(n) |> List.map((k) => let a = 2.0 * Math.pi * k / n in at(Math.cos(a) / 2.0, Math.sin(a) / 2.0))
// One across and one long, along z, as a `Parks.beam` is.
let drum: Scene.t = Cars.loft([-0.5, 0.5] |> List.map((z) => ring(sidesOf, (x, y) => v(x, y, z))))
let ballOf = (n: float, rings: float): Scene.t => Cars.loft(List.range(rings) |> List.map((k) =>
  let t = Math.pi * (k + 0.4) / (rings - 0.2) in ring(n, (x, y) => v(Math.sin(t) * x, Math.sin(t) * y, 0.0 - Math.cos(t) / 2.0))))
let ball = ballOf(12.0, 7.0)
// Turned about y: (radius, height) from the bottom up, closed at both ends.
let turned = (n: float, profile: List<(float, float)>): Scene.t =>
  Cars.loft(profile |> List.map((e) => let (r, y) = e in ring(n, (x, z) => v(2.0 * r * x, y, 0.0 - 2.0 * r * z))))

let clad = (shape: Scene.t, tint: Color.t, bs: List<Parks.Turned>): Scene.t => Kit.covered(shape, Kit.steelTexture, 3.0, tint, bs)
let drums = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => clad(drum, tint, bs)
let balls = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => clad(ball, tint, bs)
// Neighbours, in order.
let pairs = (xs) => List.zip(List.drop(1.0, xs), List.take(List.length(xs) - 1.0, xs))
// Two directions square to the unit `d`, and to each other.
let across = (d: Vec3.t): (Vec3.t, Vec3.t) =>
  let u = (if Math.abs(Vec3.z(d)) < 0.9 then Vec3.make(0.0, 0.0, 1.0) else Vec3.make(1.0, 0.0, 0.0)) |> Vec3.cross(d) |> Vec3.normalize in
  (u, d |> Vec3.cross(u))
// A pipe `w` across through `points`, a ball filling each turn.
let run = (w: float, points: List<Vec3.t>): List<Parks.Turned> =>
  pairs(points) |> List.map((e) => let (a, b) = e in Kit.bar(w, a, b))
let turns = (w: float, points: List<Vec3.t>): List<Parks.Turned> =>
  points |> List.map((p) => Kit.box(Vec3.x(p), Vec3.y(p) - w / 2.0, Vec3.z(p), w * 1.03, w * 1.03, w * 1.03))
// `n` even bearings (0 is north, +z), and a point `r` out on one, at `y`.
let around = (n: float): List<float> => List.range(n) |> List.map((k) => 2.0 * Math.pi * k / n)
let out = (r: float, y: float, a: float): Vec3.t => v(r * Math.sin(a), y, r * Math.cos(a))
// A box on each bearing from (x, z), `r` out and facing it: `w` along it, `d`
// through it; and `n` of them, a ring.
let facing = (bearings: List<float>, x: float, z: float, r: float, y0: float, y1: float, w: float, d: float): List<Parks.Turned> =>
  bearings |> List.map((a) => Parks.turned(x + r * Math.sin(a), z + r * Math.cos(a), y0, y1, w, d, a))
let segments = (n: float, x: float, z: float, r: float, y0: float, y1: float, w: float, d: float): List<Parks.Turned> => facing(around(n), x, z, r, y0, y1, w, d)
// `b`, laid out facing north about the middle, turned to bearing `a` and moved `r` out on it.
let set = (a: float, r: float, b: Parks.Turned): Parks.Turned =>
  let (s, k) = (Math.sin(a), Math.cos(a)) in
  { b with x: b.x * k + (b.z + r) * s, z: (b.z + r) * k - b.x * s, yaw: b.yaw + a }
// What you'd bump into of one standing at (x, z), `r` out and `h` high: four
// boxes, an eighth of a turn apart.
let standing = (x: float, z: float, r: float, h: float): List<Parks.Turned> =>
  List.range(4.0) |> List.map((k) => Parks.turned(x, z, 0.0, h, 2.0 * r, 0.83 * r, k * Math.pi / 4.0))
