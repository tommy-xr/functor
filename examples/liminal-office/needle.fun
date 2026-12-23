// A needle with a restaurant at the top, still turning, and a lift still
// running, for nobody.
//
// One site (kit.fun): all that stands still is one model, the turning deck
// another, the lift's car a third. needle.mjs makes its board.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let size: Kit.Plot = { w: 34.0, d: 34.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.needle)
let sides = [-1.0, 1.0]
let round = 24.0
let once = [Kit.box(0.0, -0.5, 0.0, 1.0, 1.0, 1.0)]
let warm = c(1.0, 0.70, 0.36)
let pink = c(1.0, 0.24, 0.66)
// `r` out from its middle toward `a` (0 is north), at `y`.
let out = (r: float, y: float, a: float): Vec3.t => v(r * Math.sin(a), y, r * Math.cos(a))
let turns = (n: float): List<float> => List.range(n) |> List.map((k) => 2.0 * Math.pi * k / n)

// ---- The stem ----------------------------------------------------------------------------

// (radius, height), from the ground up.
let stem = [(6.5, 0.0), (5.2, 2.6), (3.6, 7.0), (2.6, 12.5), (2.1, 18.0), (1.7, 25.0), (1.5, 32.0), (1.7, 44.0), (3.2, 49.0), (9.5, 52.0), (11.5, 53.2)]
let radiusAt = (y: float): float => List.zip(List.drop(1.0, stem), List.take(List.length(stem) - 1.0, stem)) |> List.fold((r, e) =>
  let (low, high) = e in
  let (r0, y0) = low in
  let (r1, y1) = high in
  if y >= y0 && y <= y1 then r0 |> Math.lerp(r1, (y - y0) / (y1 - y0)) else r, 6.5)
let collar = (y: float, h: float, more: float): Parks.Turned => Kit.bar(2.0 * (radiusAt(y) + more), v(0.0, y, 0.0), v(0.0, y + h, 0.0))
let fins = turns(6.0) |> List.map((a) => Kit.bar(0.42, out(6.7, 0.0, a), out(1.5, 30.0, a)))
let ribs = turns(round) |> List.map((a) => Kit.bar(0.2, out(3.1, 48.7, a), out(9.6, 51.9, a)))
// The stairs' windows, winding up it, some of them dark. Each hugs the slope.
let panes = List.range(17.0) |> List.map((k) =>
  let (y, a) = (8.2 + 2.2 * k, 2.735 + 0.62 * k) in
  Parks.beam(out(radiusAt(y) - 0.04, y, a), out(radiusAt(y + 1.0) - 0.04, y + 1.0, a), 0.5, 0.2))
let litPanes = List.zip(List.range(17.0), panes) |> List.filter((e) => let (_, k) = e in k != 4.0 && k != 9.0 && k != 10.0) |> List.map((e) => let (b, _) = e in b)
let halo = { r: 7.6, y: 47.4 }
let stemScene: Scene.t = Scene.group([
  Kit.covered(Rounds.turned(round, stem), Kit.paintTexture, 9.0, grey(0.72), once),
  Kit.covered(Rounds.turned(round, [(11.9, 55.6), (12.1, 56.1), (6.0, 57.4), (1.3, 58.6), (0.6, 66.0), (0.12, 76.0)]), Kit.paintTexture, 9.0, grey(0.62), once),
  Kit.steel(grey(0.52), List.append(fins, ribs)),
  Rounds.drums(grey(0.26), [collar(12.0, 0.7, 0.35), collar(21.0, 1.3, 0.3), collar(36.0, 2.6, 0.45)]),
  Kit.glowing(warm, Rounds.segments(round, 0.0, 0.0, radiusAt(37.0) + 0.46, 37.1, 37.5, 0.56, 0.05)),
  Kit.painted(grey(0.05), panes |> List.map((b) => { b with w: 0.66, h: 0.16, d: b.d + 0.16 })), Kit.glowing(warm, litPanes),
  // A ring of neon under the deck, on six struts.
  Kit.glowing(pink, Rounds.segments(36.0, 0.0, 0.0, halo.r, halo.y, halo.y + 0.24, 2.0 * Math.pi * halo.r / 36.0 + 0.03, 0.24)),
  Kit.painted(grey(0.16), turns(6.0) |> List.concatMap((a) => [Kit.bar(0.12, out(2.4, 46.5, a), out(halo.r, halo.y + 0.1, a)), Kit.bar(0.1, out(halo.r, halo.y + 0.2, a), out(8.4, 51.4, a))])),
  // A rail round the roof, aerials, and the beacon.
  Kit.painted(grey(0.20), List.flatten([
    Rounds.segments(round, 0.0, 0.0, 11.6, 57.1, 57.16, 3.08, 0.06), Rounds.segments(round, 0.0, 0.0, 11.6, 56.1, 57.1, 0.06, 0.06),
    [(1.2, 4.0), (2.6, 2.6), (3.9, 5.0), (5.2, 3.2)] |> List.map((e) => let (a, h) = e in let p = out(3.4, 57.6, a) in Kit.bar(0.09, p, p |> Vec3.add(v(0.0, h, 0.0))))])),
  Kit.glowing(c(1.0, 0.12, 0.08), [Kit.box(0.0, 75.9, 0.0, 0.5, 0.7, 0.5)]),
])

// ---- The deck ------------------------------------------------------------------------------

// Lit windows all round, tables laid behind them, one bay dark.
let bays = 24.0
let bay = 2.0 * Math.pi / bays
let darkBay = 5.0
let inBays = (r: float, y0: float, y1: float, w: float, slide: float, ks: List<float>): List<Parks.Turned> =>
  ks |> List.map((k) => let a = bay * (k + slide) in Parks.turned(r * Math.sin(a), r * Math.cos(a), y0, y1, w, 0.05, a))
let ks = List.range(bays)
let some = (n: float, left: float): List<float> => ks |> List.filter((k) => Math.mod(k, n) != left)
let deck: Model.t = Model.fromScene(Scene.group([
  Rounds.turned(bays, [(11.0, 53.2), (10.7, 55.6)]) |> Scene.emissive(c(0.95, 0.62, 0.30)),
  Kit.painted(grey(0.05), List.flatten([
    inBays(11.05, 53.2, 55.6, 0.22, 0.0, ks), inBays(11.03, 53.2, 55.6, 2.86, 0.5, [darkBay]),
    inBays(11.05, 54.1, 54.16, 1.2, 0.5, ks), inBays(11.04, 53.2, 54.1, 0.12, 0.5, ks),
    inBays(11.04, 53.2, 54.3, 0.42, 0.22, some(3.0, 1.0)), inBays(11.04, 53.2, 54.3, 0.42, 0.78, some(4.0, 2.0)),
    inBays(11.0, 55.1, 55.6, 0.04, 0.5, ks)])),
  Kit.glowing(c(1.0, 0.93, 0.74), inBays(11.02, 54.95, 55.14, 0.34, 0.5, some(bays, darkBay))),
]))
let turnTime = 240.0 // seconds a turn

// ---- The lift --------------------------------------------------------------------------------

// Up between two fins, on rails that follow the stem.
let liftAt = 7.0 * Math.pi / 6.0
let floors = { low: 0.1, high: 43.4 }
// `off` the stem and `x` across, at `y`.
let railAt = (off: float, x: float, y: float): Vec3.t =>
  let (s, k) = (Math.sin(liftAt), Math.cos(liftAt)) in
  let r = radiusAt(y) + off in v(r * s + x * k, y, r * k - x * s)
let rails = sides |> List.concatMap((s) => Rounds.run(0.12, [0.0, 2.6, 7.0, 12.5, 18.0, 25.0, 32.0, 44.0, 45.8] |> List.map((y) => railAt(0.5, 0.6 * s, y))))
let ties = List.range(23.0) |> List.map((k) => let y = 0.8 + 2.0 * k in Kit.bar(0.08, railAt(0.46, -0.6, y), railAt(0.46, 0.6, y)))
// Round where it lands.
let landing =
  let at = (r: float, x: float): Vec3.t => let p = railAt(r, x, 0.0) in v(Vec3.x(p), 0.0, Vec3.z(p)) in
  [Kit.railing(at(0.4, -1.1), at(2.2, -1.1)), Kit.railing(at(2.2, -1.1), at(2.2, 1.1)), Kit.railing(at(0.4, 1.1), at(2.2, 1.1))]
let car: Model.t = Model.fromScene(Scene.group([
  Kit.painted(grey(0.14), [Kit.box(0.0, 0.0, 0.0, 1.7, 0.14, 1.3), Kit.box(0.0, 2.3, 0.0, 1.7, 0.2, 1.3), ..sides |> List.concatMap((s) => [Kit.box(0.8 * s, 0.0, 0.6, 0.08, 2.4, 0.08), Kit.box(0.8 * s, 0.0, -0.6, 0.08, 2.4, 0.08)])]),
  Kit.glowing(c(0.98, 0.90, 0.66), [Kit.box(0.0, 0.14, -0.3, 1.56, 2.16, 0.6)]),
  Kit.painted(c(0.40, 0.24, 0.12), [Kit.box(0.0, 1.0, 0.02, 1.58, 0.1, 0.06)]),
]))
// Up, a wait with nobody getting out, down, and a wait.
let trip = { ride: 24.0, wait: 7.0 }
let heightAt = (tts: float): float =>
  let t = Math.mod(tts, 2.0 * (trip.ride + trip.wait)) in
  let k = if t < trip.ride then t / trip.ride else if t < trip.ride + trip.wait then 1.0
    else if t < 2.0 * trip.ride + trip.wait then 1.0 - (t - trip.ride - trip.wait) / trip.ride else 0.0 in
  floors.low |> Math.lerp(floors.high, k * k * (3.0 - 2.0 * k))
let moving = (tts: float): Scene.t => Scene.group([
  Scene.modelOf(deck) |> Scene.rotateY(Angle.radians(2.0 * Math.pi * tts / turnTime)),
  Scene.modelOf(car) |> Scene.rotateY(Angle.radians(liftAt)) |> Scene.translate(railAt(1.25, 0.0, heightAt(tts))),
])

// ---- The way in ------------------------------------------------------------------------------

let porch = { z: -7.4, w: 4.6, h: 3.0, d: 3.6 }
let front = porch.z - porch.d / 2.0
let hall = Kit.box(0.0, 0.0, porch.z, porch.w, porch.h, porch.d)
let kiosk = Kit.box(-5.6, 0.0, -12.6, 1.8, 2.5, 1.8)
// Ropes for a queue: back and forth, and in at the door.
let lanes = [0.0, 1.0, 2.0, 3.0] |> List.map((k) => let z = -11.2 - 1.25 * k in let s = if Math.mod(k, 2.0) == 0.0 then 0.0 else 1.2 in (v(1.5 + s, 0.0, z), v(6.5 + s, 0.0, z)))
let ropes: List<Kit.Railing> = lanes |> List.map((e) => let (a, b) = e in
  let posts = [0.0, 0.5, 1.0] |> List.map((t) => Vec3.lerp(b, t, a)) in
  { solid: Parks.beam(a |> Vec3.add(v(0.0, 0.5, 0.0)), b |> Vec3.add(v(0.0, 0.5, 0.0)), 0.06, 0.9),
    bars: posts |> List.concatMap((p) => [Kit.box(Vec3.x(p), 0.0, Vec3.z(p), 0.06, 0.98, 0.06), Kit.box(Vec3.x(p), 0.0, Vec3.z(p), 0.34, 0.05, 0.34)]) })
// Each hangs a little between its posts.
let sag = lanes |> List.concatMap((e) => let (a, b) = e in [0.0, 0.5] |> List.concatMap((from) =>
  Rounds.run(0.045, List.range(5.0) |> List.map((i) => let t = i / 4.0 in Vec3.lerp(b, from + t / 2.0, a) |> Vec3.add(v(0.0, 0.9 - 0.8 * t * (1.0 - t), 0.0))))))
let planters = sides |> List.map((s) => Kit.box(3.7 * s, 0.0, front + 0.3, 1.2, 0.7, 1.2))
let floods = sides |> List.map((s) => Kit.box(11.0 * s, 0.0, -9.0, 0.8, 0.5, 0.6))
let doorScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.50), planters),
  Kit.steel(grey(0.44), [hall]), Kit.painted(grey(0.10), [Kit.box(0.0, porch.h, porch.z - 0.6, porch.w + 1.2, 0.3, porch.d + 1.8)]),
  // Glass doors, lit, and shut.
  Kit.glowing(c(0.96, 0.78, 0.46), [Kit.box(0.0, 0.1, front - 0.01, 3.6, 2.4, 0.03)]),
  Kit.painted(grey(0.08), List.append([-1.8, -0.9, 0.0, 0.9, 1.8] |> List.map((x) => Kit.box(x, 0.0, front - 0.03, 0.09, 2.5, 0.05)), [Kit.box(0.0, 2.45, front - 0.03, 3.7, 0.1, 0.06), Kit.box(0.0, 0.0, front - 0.03, 3.7, 0.14, 0.05)])),
  Kit.steel(grey(0.6), [-0.12, 0.12] |> List.map((x) => Kit.box(x, 0.8, front - 0.09, 0.04, 0.8, 0.05))),
  Kit.picture(Asset.texture("needle-sign.png"), 0.0, porch.h + 0.95, front - 0.74, 4.4, 1.1),
  Kit.painted(grey(0.1), sides |> List.map((s) => Kit.box(1.9 * s, porch.h + 0.3, front - 0.68, 0.1, 1.1, 0.08))),
  Kit.painted(c(0.52, 0.12, 0.10), sag), Kit.steel(grey(0.56), ropes |> List.concatMap((r) => r.bars)),
  Kit.painted(c(0.34, 0.12, 0.10), [kiosk]), Kit.painted(grey(0.10), [Kit.box(kiosk.x, 2.5, kiosk.z, 2.3, 0.14, 2.3), Kit.box(kiosk.x, 1.0, kiosk.z - 0.98, 1.7, 0.06, 0.24)]),
  Kit.glowing(c(0.86, 0.90, 0.70), [Kit.box(kiosk.x, 1.1, kiosk.z - 0.9, 1.4, 1.0, 0.03)]), Kit.painted(grey(0.06), [Kit.box(kiosk.x, 1.06, kiosk.z - 0.92, 0.5, 0.36, 0.03)]),
  Kit.painted(grey(0.06), floods), Kit.glowing(c(0.80, 0.88, 1.0), floods |> List.map((b) => Kit.box(b.x, 0.5, b.z, 0.66, 0.03, 0.46))),
])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([stemScene, doorScene, Kit.steel(grey(0.36), List.append(rails, ties)), Kit.painted(c(0.60, 0.46, 0.10), landing |> List.concatMap((r) => r.bars))]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.paving, grey(0.50), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.010, 0.0, 19.0, 19.0, 0.0), Kit.laid(0.0, apron + 0.011, front - 0.6, 7.0, 4.0, 0.0), Kit.laid(kiosk.x, apron + 0.010, kiosk.z, 3.4, 3.4, 0.0)]),
])
let solids: List<Parks.Turned> = List.flatten([yard, Rounds.standing(0.0, 0.0, 6.8, 3.0), [hall, kiosk], planters, floods, List.append(landing, ropes) |> List.map((r) => r.solid)])
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 2.5, z: -11.0, r: 1.0, g: 0.76, b: 0.42, intensity: 1.0, range: 15.0 },
  { x: -11.0, y: 0.9, z: -9.0, r: 0.66, g: 0.78, b: 1.0, intensity: 1.6, range: 36.0 },
  { x: 11.0, y: 0.9, z: -9.0, r: 0.66, g: 0.78, b: 1.0, intensity: 1.6, range: 36.0 },
]
// The neon hangs too far over the lamps on the ground to be among the nearest.
let neon = { x: 0.0, y: 46.0, z: -7.6, r: 1.0, g: 0.26, b: 0.66, intensity: 1.7, range: 60.0 }
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: (_) => [neon], view: (5.0, -58.0, -0.08, 0.44) }
