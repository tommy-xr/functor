// What stands along the island's loop (highways.fun): street lamps that light
// only just ahead of you, and only one way round; signs for home, each farther
// from it than the last; and a bus stop.

let v = Vec3.make
let grey = Kit.grey
let loop: List<Vec3.t> = Highways.roads |> List.filter((r) => r.name == "loop") |> List.concatMap((r) => r.points) |> List.map(Highways.lifted)
// The loop's point `k` (they're 4 m apart), as a place: z on along the road, x to its left.
let placeAt = (name: string, k: float): Kit.Placement =>
  let at = (n: float): Vec3.t => List.nth(n, loop) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  let p = at(k) in
  { name: name, x: Vec3.x(p), y: Vec3.y(p), z: Vec3.z(p), yaw: Pylons.headingTo(at(k - 1.0), at(k + 1.0)) * 180.0 / Math.pi }

// ---- Lamps ---------------------------------------------------------------------------

let every = 9.0 // points
let spacing = 4.0 * every
let kerb = 4.3
let lens = v(1.9, 7.02, 0.0)
let lampBars = [Kit.box(kerb, -0.6, 0.0, 0.34, 1.1, 0.34), Kit.bar(0.13, v(kerb, 0.4, 0.0), v(kerb, 6.6, 0.0)),
  Kit.bar(0.09, v(kerb, 6.5, 0.0), v(kerb - 0.7, 7.1, 0.0)), Kit.bar(0.09, v(kerb - 0.7, 7.1, 0.0), v(2.2, 7.18, 0.0)), Kit.box(1.9, 7.08, 0.0, 0.86, 0.16, 0.3)]
let glass = Kit.box(1.9, 7.04, 0.0, 0.62, 0.05, 0.22)
// Lit, the glass is a deeper bowl round the dark one, so it still shows from far down the road.
let bowl = Kit.box(1.9, 6.96, 0.0, 0.66, 0.14, 0.26)
let lamp: Model.t = Model.fromScene(Scene.group([Kit.steel(grey(0.34), lampBars), Kit.painted(grey(0.16), [glass])]))
let solids: List<Parks.Turned> = [Kit.box(kerb, 0.0, 0.0, 0.34, 4.0, 0.34)]

// `s` is how far round the loop it stands, metres; `middle`, the road's there;
// `past`, the road's points either side; whether it `stands`: not in the mouth of a side road.
type Lamp = { s: float, at: Kit.Placement, middle: Vec3.t, past: List<(float, Vec3.t)>, stands: bool }
let reach = 7.0 // points
let lamps: List<Lamp> = List.range(Math.floor((List.length(loop) - 8.0) / every)) |> List.map((n) =>
  let k = 4.0 + every * n in
  let at = placeAt($"way/{n}", k) in
  let from = Math.max(0.0, k - reach) in
  { s: 4.0 * k, at: at, middle: v(at.x, at.y, at.z), past: loop |> List.drop(from) |> List.take(k + reach + 1.0 - from) |> List.indexedMap((i, p) => (4.0 * (from + i), p)),
    stands: Highways.mouths |> List.all((m) => Vec3.distance(Site.toWorld(at, v(kerb, 0.0, 0.0)), m.at) > m.half + 2.5) })
// Eight at a time, to find those at hand.
type Run = { middle: Vec3.t, lamps: List<Lamp> }
let run = 8.0
let runs: List<Run> = List.range(Math.ceil(List.length(lamps) / run)) |> List.map((k) =>
  let ls = lamps |> List.drop(run * k) |> List.take(run) in
  { middle: List.nth(Math.floor(List.length(ls) / 2.0), ls) |> Option.map((l) => l.middle) |> Option.defaultValue(v(0.0, 0.0, 0.0)), lamps: ls })
let among = (eye: Vec3.t, reach: float): List<Lamp> =>
  runs |> List.filter((r) => Vec3.distance(r.middle, eye) < reach + spacing * (run / 2.0 + 1.0)) |> List.concatMap((r) => r.lamps)
    |> List.filter((l) => Vec3.distance(l.middle, eye) < reach)

// Where you are on the road by lamp `l`: how far round, and how far off its middle.
let whereBy = (l: Lamp, eye: Vec3.t): (float, float) =>
  Rounds.pairs(l.past) |> List.fold((best, e) =>
    let (from, to) = e in
    let (s, a) = from in
    let (_, b) = to in
    let (dx, dz) = (Vec3.x(b) - Vec3.x(a), Vec3.z(b) - Vec3.z(a)) in
    let (x, z) = (Vec3.x(eye) - Vec3.x(a), Vec3.z(eye) - Vec3.z(a)) in
    let t = Math.clamp(0.0, 1.0, (x * dx + z * dz) / (dx * dx + dz * dz)) in
    let off = Math.hypot(x - t * dx, z - t * dz) in
    let (_, least) = best in
    if off < least then (s + 4.0 * t, off) else best, (l.s, 1000.0))
// The three ahead of you are lit: one comes up as you pass one. Behind you it's dark, and so is it all from off the road.
let ahead = 3.0 * spacing
let fade = 12.0
let offRoad = { from: 8.0, by: 14.0 }
let ramp = (from: float, to: float, x: float): float => Math.clamp(0.0, 1.0, (x - from) / (to - from))
let litFrom = (eye: Vec3.t): List<(Lamp, float)> =>
  let near = among(eye, ahead + spacing) in
  match near |> List.minBy((l) => Vec3.distance(l.middle, eye)) with
  | Option.None => []
  | Option.Some(by) =>
    let (s, off) = whereBy(by, eye) in
    let there = ramp(offRoad.by, offRoad.from, off) in
    if there == 0.0 then [] else
    near |> List.filter((l) => l.stands) |> List.map((l) => let d = l.s - s in (l, there * ramp(ahead - fade / 2.0, ahead - 1.5 * fade, d) * ramp(0.0 - fade / 2.0, fade / 2.0, d)))
      |> List.filter((e) => let (_, on) = e in on > 0.02)

let tint = { r: 1.0, g: 0.74, b: 0.42 }
let lightsOf = (lamps: float, lit: List<(Lamp, float)>): List<Light.t> => lit |> List.map((e) =>
  let (l, on) = e in Light.point(Site.toWorld(l.at, lens |> Vec3.sub(v(0.0, 0.5, 0.0))), Color.rgb(tint.r, tint.g, tint.b), 3.2 * on * lamps, 26.0))

// ---- Signs ---------------------------------------------------------------------------

// How far HOME is (wayHome.mjs paints each), and the point of the loop it's said at.
let signs = [("2", 30.0), ("6", 140.0), ("14", 250.0), ("26", 360.0), ("61", 470.0), ("120", 580.0), ("240", 690.0), ("610", 800.0), ("2000", 910.0), ("6000", 1015.0)]
let signPosts: List<Parks.Turned> = [-6.0, -4.6] |> List.map((x) => Kit.box(x, -1.2, 0.06, 0.09, 4.3, 0.09))
let signScene = (far: string): Scene.t => Scene.group([
  Kit.steel(grey(0.5), List.append(signPosts, [Kit.box(-5.3, 1.8, 0.0, 2.5, 1.25, 0.05)])),
  Kit.picture(Asset.texture($"home-{far}.png"), -5.3, 2.425, -0.04, 2.4, 1.15),
])

// ---- The bus stop --------------------------------------------------------------------

// One bus on the timetable. The board stays lit.
let stopAt = 195.0
let stopBars = List.flatten([
  [-5.75, -4.05] |> List.concatMap((x) => [-1.6, 1.6] |> List.map((z) => Kit.box(x, 0.1, z, 0.08, 2.3, 0.08))),
  [Kit.box(-4.85, 2.4, 0.0, 2.1, 0.1, 3.7), Kit.box(-5.75, 0.55, 0.0, 0.05, 0.06, 3.2), Kit.box(-5.75, 1.5, 0.0, 0.05, 0.06, 3.2)]])
let stopSeat = [Kit.box(-5.4, 0.5, -0.5, 0.42, 0.06, 1.9), Kit.box(-5.4, 0.1, -1.2, 0.3, 0.4, 0.06), Kit.box(-5.4, 0.1, 0.2, 0.3, 0.4, 0.06)]
let stopPad = [Kit.box(-4.85, -1.0, 0.0, 2.2, 1.1, 3.8)]
let stopSolids: List<Parks.Turned> = List.flatten([stopPad, stopSeat, [Kit.box(-5.75, 0.1, 0.0, 0.1, 2.3, 3.4), Kit.box(-4.95, 0.1, 1.55, 1.0, 2.2, 0.16)]])
let stopScene: Scene.t = Scene.group([
  Kit.steel(grey(0.3), stopBars), Kit.concrete(grey(0.5), stopPad), Kit.painted(Building.rgb(96.0, 60.0, 34.0), stopSeat),
  Kit.painted(grey(0.12), [Kit.box(-4.95, 0.6, 1.55, 1.0, 1.6, 0.12)]),
  Kit.picture(Asset.texture("home-bus.png"), -4.95, 1.4, 1.48, 0.86, 1.46)])
let stopGlow: Kit.Lamp = { x: -4.7, y: 1.5, z: 0.9, r: 0.82, g: 0.93, b: 1.0, intensity: 1.6, range: 9.0 }

// ---- All of it -------------------------------------------------------------------------

type Stand = { at: Kit.Placement, drawn: Model.t, solid: List<Parks.Turned> }
// (Raised: the ground is only level to the edge of its pad.)
let stop: Stand = { at: (let at = placeAt("way/stop", stopAt) in { at with y: at.y + 0.1 }), drawn: Model.fromScene(stopScene), solid: stopSolids }
let stands: List<Stand> = List.append([stop], signs |> List.map((e) => let (far, k) = e in { at: placeAt($"way/home-{far}", k), drawn: Model.fromScene(signScene(far)), solid: signPosts }))
let stopLight = (lamps: float): (Vec3.t, Light.t) =>
  let at = Site.toWorld(stop.at, v(stopGlow.x, stopGlow.y, stopGlow.z)) in
  (at, Light.point(at, Color.rgb(stopGlow.r, stopGlow.g, stopGlow.b), stopGlow.intensity * lamps, stopGlow.range))
// The posts and signs in view: built once per 16 m square, as the roads are.
let square = 16.0
let seen = 300.0
type Square = { x: float, y: float, z: float, reach: float }
let standing = (at: Square): Scene.t =>
  let eye = v(at.x + 0.5, at.y + 0.5, at.z + 0.5) |> Vec3.scale(square) in
  Scene.group(List.append(among(eye, at.reach) |> List.filter((l) => l.stands) |> List.map((l) => Scene.modelOf(lamp) |> Site.placed(l.at)),
    stands |> List.filter((s) => Math.hypot(s.at.x - Vec3.x(eye), s.at.z - Vec3.z(eye)) < at.reach) |> List.map((s) => Scene.modelOf(s.drawn) |> Site.placed(s.at))))
let sceneAt = (eye: Vec3.t, reach: float, lamps: float, lit: List<(Lamp, float)>): Scene.t => Scene.group([
  Scene.memo("way-home", { x: Math.floor(Vec3.x(eye) / square), y: Math.floor(Vec3.y(eye) / square), z: Math.floor(Vec3.z(eye) / square), reach: Math.min(seen, reach) + square }, standing),
  Scene.group(lit |> List.map((e) => let (l, on) = e in
    Kit.glowing(Color.rgb(2.2 * tint.r * on * lamps, 2.2 * tint.g * on * lamps, 2.2 * tint.b * on * lamps), [bowl]) |> Site.placed(l.at)))])
let bodiesNear = (at: Input.point3): List<Physics.body> =>
  let solid = (p: Kit.Placement, bs: List<Parks.Turned>): Physics.body => Physics.memo(p.name, p, (q) => Site.bodiesOf(q, bs)) in
  List.append(among(v(at.x, at.y, at.z), Site.solidReach) |> List.filter((l) => l.stands) |> List.map((l) => solid(l.at, solids)),
    stands |> List.filter((s) => Math.hypot(s.at.x - at.x, s.at.z - at.z) < Site.solidReach) |> List.map((s) => solid(s.at, s.solid)))
