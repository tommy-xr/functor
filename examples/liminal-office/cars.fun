// Parked saloons: 4.8 m long, standing on y = 0, their noses to the north
// (z). Plain colours only, so any number of them, in any paint, merge into
// one draw (`Model.fromScene`).

let v = Vec3.make
let c = Color.rgb
let grey = (k: float) => c(k, k, k * 1.04)

// ---- Lofts -----------------------------------------------------------------------

// A skin through `rings`, closed at both ends. Each ring has as many points,
// turning counterclockwise as seen from the last ring's side.
let loft = (rings: List<List<Vec3.t>>): Scene.t =>
  let n = rings |> List.head |> Option.map((r) => List.length(r)) |> Option.defaultValue(0.0) in
  let last = (List.length(rings) - 1.0) * n in
  // `Mesh` is z up; its scene turns that to y up.
  let positions = Bytes.fromF32le(List.flatten(rings) |> List.concatMap((p) => [Vec3.x(p), 0.0 - Vec3.z(p), Vec3.y(p)])) in
  let around = (k: float) => Math.mod(k + 1.0, n) in
  let sides = List.range(List.length(rings) - 1.0) |> List.concatMap((i) => List.range(n) |> List.map((k) =>
    [i * n + k, i * n + around(k), (i + 1.0) * n + around(k), (i + 1.0) * n + k])) in
  Mesh.fromPolygons(positions, List.append(sides, [List.range(n) |> List.reverse, List.range(n) |> List.map((k) => last + k)])) |> Mesh.toScene

// The body's section at z: a sill at `low`, a waist, and shoulders at `belt`.
let shell = (z: float, low: float, belt: float, w: float): List<Vec3.t> =>
  let waist = low + (belt - low) * 0.55 in
  let right = [v(w * 0.9, low, z), v(w, low + 0.1, z), v(w, waist, z), v(w * 0.965, belt - 0.05, z), v(w * 0.88, belt, z)] in
  List.flatten([right, [v(0.0, belt + 0.025, z)], right |> List.reverse |> List.map((p) => v(0.0 - Vec3.x(p), Vec3.y(p), z))])
let body = loft([shell(-2.38, 0.42, 0.86, 0.80), shell(-2.30, 0.30, 0.93, 0.87), shell(-1.9, 0.27, 0.95, 0.90), shell(-1.2, 0.25, 0.95, 0.91),
                 shell(0.9, 0.25, 0.93, 0.91), shell(1.6, 0.26, 0.88, 0.90), shell(2.2, 0.30, 0.80, 0.86), shell(2.40, 0.40, 0.72, 0.78)])
// The glass, from the belt up to `y`, and the roof over it.
let glass = loft([(-1.62, 0.90, 0.72), (-1.05, 1.36, 0.63), (-0.55, 1.42, 0.62), (0.25, 1.40, 0.62), (1.02, 0.90, 0.74)] |> List.map((e) =>
  let (z, y, w) = e in
  [v(0.0 - w, 0.86, z), v(w, 0.86, z), v(w * 0.98, y - 0.02, z), v(w * 0.8, y, z), v(0.0 - w * 0.8, y, z), v(0.0 - w * 0.98, y - 0.02, z)]))
let roof = loft([(-1.08, 1.375, 0.60), (-0.6, 1.445, 0.62), (0.0, 1.45, 0.62), (0.28, 1.415, 0.60)] |> List.map((e) =>
  let (z, y, w) = e in
  [v(0.0 - w, y - 0.05, z), v(w, y - 0.05, z), v(w * 0.96, y - 0.005, z), v(0.0, y + 0.015, z), v(0.0 - w * 0.96, y - 0.005, z)]))
// A disc of radius `r` across x, `x0` to `x1`, about (y, z).
let disc = (x0: float, x1: float, r: float, y: float, z: float): Scene.t =>
  loft([x0, x1] |> List.map((x) => List.range(12.0) |> List.map((k) =>
    let a = 2.0 * Math.pi * k / 12.0 in v(x, y + r * Math.cos(a), z + r * Math.sin(a)))))

// ---- A car -------------------------------------------------------------------------

let hands = [-1.0, 1.0]
let axles = [-1.42, 1.48]
let boxes = (tint: Color.t, bs: List<Parks.Turned>): Scene.t =>
  Scene.cube() |> Scene.lit(tint) |> Scene.instanced(bs |> List.map(Parks.instanceOf))
// `w` × `h` × `d`, standing on `y`.
let box = (x: float, y: float, z: float, w: float, h: float, d: float): Parks.Turned => Parks.turned(x, z, y, y + h, w, d, 0.0)
let bar = (w: float, a: Vec3.t, b: Vec3.t): Parks.Turned => Parks.beam(a, b, w, w)
let discs = (tint: Color.t, x0: float, x1: float, r: float, y: float): Scene.t =>
  Scene.group(axles |> List.concatMap((z) => [disc(x0, x1, r, y, z), disc(0.0 - x1, 0.0 - x0, r, y, z)])) |> Scene.lit(tint)

let carOf = (paint: Color.t): Scene.t => Scene.group([
  Scene.group([body, roof]) |> Scene.lit(paint), glass |> Scene.lit(c(0.004, 0.004, 0.006)),
  // Pillars and mirrors.
  boxes(paint, hands |> List.concatMap((s) => [
    bar(0.055, v(s * 0.735, 0.90, 1.0), v(s * 0.62, 1.41, 0.26)), bar(0.055, v(s * 0.72, 0.90, -0.42), v(s * 0.625, 1.42, -0.46)),
    bar(0.07, v(s * 0.715, 0.90, -1.55), v(s * 0.62, 1.38, -1.06)), box(s * 0.98, 0.9, 0.78, 0.16, 0.12, 0.1)])),
  // Door seams and a rubbing strip; then handles and bumpers.
  boxes(grey(0.015), hands |> List.concatMap((s) => List.append([box(s * 0.912, 0.52, 0.0, 0.02, 0.05, 3.9)],
    [(0.98, 0.32, 0.58), (-0.44, 0.30, 0.62), (-1.2, 0.42, 0.5)] |> List.map((e) => let (z, y, h) = e in box(s * 0.906, y, z, 0.02, h, 0.015))))),
  boxes(grey(0.5), List.append(hands |> List.concatMap((s) => [box(s * 0.92, 0.76, -0.28, 0.025, 0.035, 0.16), box(s * 0.92, 0.76, -1.08, 0.025, 0.035, 0.14)]),
    [box(0.0, 0.40, 2.42, 1.70, 0.13, 0.1), box(0.0, 0.40, -2.41, 1.72, 0.13, 0.1)])),
  // Wheels: a dark arch, a tyre standing out of it, a hub.
  discs(grey(0.006), 0.68, 0.917, 0.40, 0.36), discs(grey(0.014), 0.70, 0.925, 0.33, 0.33), discs(grey(0.33), 0.80, 0.932, 0.18, 0.33),
  // Lamps, all out, and a plate with nothing on it.
  boxes(c(0.16, 0.010, 0.008), hands |> List.map((s) => box(s * 0.60, 0.62, -2.35, 0.40, 0.14, 0.06))),
  boxes(c(0.30, 0.11, 0.02), hands |> List.map((s) => box(s * 0.84, 0.62, -2.33, 0.08, 0.14, 0.06))),
  boxes(c(0.42, 0.42, 0.36), [box(0.0, 0.58, -2.385, 0.34, 0.16, 0.02), box(-0.6, 0.56, 2.38, 0.36, 0.13, 0.05), box(0.6, 0.56, 2.38, 0.36, 0.13, 0.05)]),
])

let paints = [c(0.066, 0.009, 0.008), c(0.023, 0.051, 0.096), c(0.235, 0.191, 0.106), c(0.028, 0.062, 0.038), c(0.191, 0.198, 0.212), c(0.008, 0.008, 0.012)]
let fleet = paints |> List.map(carOf)

// ---- Parking one -------------------------------------------------------------------

// Its middle at (x, y, z), turned `yaw` radians about y; `paint` picks from
// `paints`, repeating.
type Parked = { x: float, y: float, z: float, yaw: float, paint: float }
let sceneOf = (p: Parked): Scene.t =>
  List.nth(Math.mod(p.paint, List.length(fleet)), fleet) |> Option.defaultValue(Scene.group([]))
    |> Scene.rotateY(Angle.radians(p.yaw)) |> Scene.translate(v(p.x, p.y, p.z))
// What you'd bump into, and how much ground its shadow darkens (w × d).
let solidOf = (p: Parked): Parks.Turned => Parks.turned(p.x, p.z, p.y, p.y + 1.45, 1.84, 4.84, p.yaw)
let shadow = { w: 2.7, d: 5.7 }
