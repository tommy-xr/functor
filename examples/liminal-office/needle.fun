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
let warm = c(1.0, 0.70, 0.36)
let pink = c(1.0, 0.24, 0.66)

// ---- The stem ----------------------------------------------------------------------------

// (radius, height), from the ground up.
let stem = [(6.5, 0.0), (5.2, 2.6), (3.6, 7.0), (2.6, 12.5), (2.1, 18.0), (1.7, 25.0), (1.5, 32.0), (1.7, 44.0), (3.2, 49.0), (9.5, 52.0), (11.2, 53.2)]
let slopes = Rounds.pairs(stem)
let radiusAt = (y: float): float => slopes |> List.fold((r, e) =>
  let (low, high) = e in
  let (r0, y0) = low in
  let (r1, y1) = high in
  if y >= y0 && y <= y1 then r0 |> Math.lerp(r1, (y - y0) / (y1 - y0)) else r, 6.5)
let collar = (y: float, h: float, more: float): Parks.Turned => Kit.bar(2.0 * (radiusAt(y) + more), v(0.0, y, 0.0), v(0.0, y + h, 0.0))
let fins = Rounds.around(6.0) |> List.map((a) => Kit.bar(0.42, Rounds.out(6.7, 0.0, a), Rounds.out(1.5, 30.0, a)))
let ribs = Rounds.around(round) |> List.map((a) => Kit.bar(0.2, Rounds.out(3.1, 48.7, a), Rounds.out(9.6, 51.9, a)))
// The stairs' windows, winding up it between the collars, some of them dark.
// Each hugs the slope.
let panes = List.range(17.0) |> List.filter((k) => k != 6.0 && k != 13.0) |> List.map((k) =>
  let (y, a) = (8.3 + 2.2 * k, 2.735 + 0.62 * k) in
  Parks.beam(Rounds.out(radiusAt(y) - 0.04, y, a), Rounds.out(radiusAt(y + 1.0) - 0.04, y + 1.0, a), 0.5, 0.2))
let litPanes = panes |> List.indexedMap((k, b) => if Math.mod(k, 5.0) == 3.0 then [] else [b]) |> List.flatten
let halo = { r: 7.6, y: 47.4 }
let stemScene: Scene.t = Scene.group([
  Kit.covered(Rounds.turned(round, stem), Kit.paintTexture, 9.0, grey(0.72), Kit.once),
  Kit.covered(Rounds.turned(round, [(11.9, 55.6), (12.1, 56.1), (6.0, 57.4), (1.3, 58.6), (0.6, 66.0), (0.12, 76.0)]), Kit.paintTexture, 9.0, grey(0.62), Kit.once),
  Kit.steel(grey(0.52), List.append(fins, ribs)),
  Rounds.drums(grey(0.26), [collar(12.0, 0.7, 0.35), collar(21.0, 1.3, 0.3), collar(36.0, 2.6, 0.45)]),
  Kit.glowing(warm, Rounds.segments(round, 0.0, 0.0, radiusAt(37.0) + 0.46, 37.1, 37.5, 0.56, 0.05)),
  Kit.painted(grey(0.05), panes |> List.map((b) => { b with w: 0.66, h: 0.16, d: b.d + 0.16 })), Kit.glowing(warm, litPanes),
  // A ring of neon under the deck, on six struts.
  Kit.glowing(pink, Rounds.segments(36.0, 0.0, 0.0, halo.r, halo.y, halo.y + 0.24, 2.0 * Math.pi * halo.r / 36.0 + 0.03, 0.24)),
  Kit.painted(grey(0.16), Rounds.around(6.0) |> List.concatMap((a) => [Kit.bar(0.12, Rounds.out(2.4, 46.5, a), Rounds.out(halo.r, halo.y + 0.1, a)), Kit.bar(0.1, Rounds.out(halo.r, halo.y + 0.2, a), Rounds.out(8.4, 51.4, a))])),
  // A rail round the roof, aerials, and the beacon.
  Kit.painted(grey(0.20), List.flatten([
    Rounds.segments(round, 0.0, 0.0, 11.6, 57.1, 57.16, 3.08, 0.06), Rounds.segments(round, 0.0, 0.0, 11.6, 56.1, 57.1, 0.06, 0.06),
    [(1.2, 4.0), (2.6, 2.6), (3.9, 5.0), (5.2, 3.2)] |> List.map((e) => let (a, h) = e in let p = Rounds.out(3.4, 57.6, a) in Kit.bar(0.09, p, p |> Vec3.add(v(0.0, h, 0.0))))])),
  Kit.glowing(c(1.0, 0.12, 0.08), [Kit.box(0.0, 75.9, 0.0, 0.5, 0.7, 0.5)]),
])

// ---- The deck ------------------------------------------------------------------------------

// Glazed all round, tables laid inside, one bay boarded over.
let bays = 24.0
let boarded = 5.0
let inBays = (r: float, y0: float, y1: float, w: float, d: float, slide: float, ks: List<float>): List<Parks.Turned> =>
  Rounds.facing(ks |> List.map((k) => 2.0 * Math.pi / bays * (k + slide)), 0.0, 0.0, r, y0, y1, w, d)
let ks = List.range(bays)
let some = (n: float, left: float): List<float> => ks |> List.filter((k) => Math.mod(k, n) != left)
let deck: Model.t = Model.fromScene(Scene.group([
  // The core's wall, and the ceiling.
  Rounds.turned(bays, [(8.2, 53.2), (8.2, 55.6)]) |> Scene.emissive(c(0.62, 0.34, 0.14)),
  Rounds.turned(bays, [(10.9, 55.52), (10.9, 55.62)]) |> Scene.emissive(c(0.74, 0.45, 0.20)),
  Kit.painted(grey(0.05), List.flatten([
    inBays(11.0, 53.2, 55.6, 0.16, 0.16, 0.0, ks), inBays(11.0, 53.2, 55.6, 2.86, 0.06, 0.5, [boarded]), inBays(11.0, 53.2, 53.5, 2.86, 0.06, 0.5, ks),
    // Tables, chairs pushed in, and a cord to each lamp.
    inBays(10.2, 53.95, 54.02, 1.1, 1.0, 0.5, ks), inBays(10.2, 53.2, 53.95, 0.12, 0.12, 0.5, ks),
    inBays(10.2, 53.2, 54.3, 0.44, 0.44, 0.2, some(3.0, 1.0)), inBays(10.2, 53.2, 54.3, 0.44, 0.44, 0.8, some(4.0, 2.0)),
    inBays(10.2, 55.1, 55.55, 0.04, 0.04, 0.5, ks)])),
  Kit.glowing(c(1.0, 0.93, 0.74), inBays(10.2, 54.92, 55.12, 0.4, 0.4, 0.5, some(bays, boarded))),
]))
let turnTime = 240.0 // seconds a turn

// ---- The lift --------------------------------------------------------------------------------

// Up between two fins, on rails that follow the stem.
let liftAt = 7.0 * Math.pi / 6.0
let floors = { low: 0.1, high: 41.4 }
// `off` the stem and `x` across, at `y`.
let railAt = (off: float, x: float, y: float): Vec3.t =>
  let (s, k) = (Math.sin(liftAt), Math.cos(liftAt)) in
  let r = radiusAt(y) + off in v(r * s + x * k, y, r * k - x * s)
let rails = sides |> List.concatMap((s) => Rounds.run(0.12, stem |> List.map((e) => let (_, y) = e in y) |> List.filter((y) => y < 45.0) |> List.map((y) => railAt(0.5, 0.6 * s, y))))
let ties = List.range(22.0) |> List.map((k) => let y = 0.8 + 2.0 * k in Kit.bar(0.08, railAt(0.46, -0.6, y), railAt(0.46, 0.6, y)))
// Round where it lands.
let landing =
  let at = (r: float, x: float): Vec3.t => let p = railAt(r, x, 0.0) in v(Vec3.x(p), 0.0, Vec3.z(p)) in
  [Kit.railing(at(0.4, -1.1), at(2.2, -1.1)), Kit.railing(at(2.2, -1.1), at(2.2, 1.1)), Kit.railing(at(0.4, 1.1), at(2.2, 1.1))]
let car: Model.t = Model.fromScene(Scene.group([
  Kit.painted(grey(0.14), [Kit.box(0.0, 0.0, 0.0, 1.7, 0.14, 1.3), Kit.box(0.0, 2.3, 0.0, 1.7, 0.2, 1.3), ..sides |> List.concatMap((s) => [Kit.box(0.8 * s, 0.0, 0.6, 0.08, 2.4, 0.08), Kit.box(0.8 * s, 0.0, -0.6, 0.08, 2.4, 0.08)])]),
  Kit.glowing(c(0.98, 0.90, 0.66), [Kit.box(0.0, 0.14, -0.3, 1.56, 2.16, 0.6)]),
  // The shoes that hold it to the rails.
  Kit.painted(grey(0.3), sides |> List.concatMap((s) => [0.2, 2.1] |> List.map((y) => Kit.box(0.6 * s, y, -0.72, 0.2, 0.2, 0.2)))),
  Kit.painted(c(0.40, 0.24, 0.12), [Kit.box(0.0, 1.0, 0.02, 1.58, 0.1, 0.06)]),
]))
// Up, a wait with nobody getting out, down, and a wait; first seen on its way up.
let trip = { ride: 24.0, wait: 7.0, first: 10.0 }
let carOff = 1.3
let heightAt = (tts: float): float =>
  let t = Math.mod(tts + trip.first, 2.0 * (trip.ride + trip.wait)) in
  let down = trip.ride + trip.wait in
  floors.low |> Math.lerp(floors.high, Math.smoothstep(0.0, trip.ride, t) * (1.0 - Math.smoothstep(down, down + trip.ride, t)))
let moving = (tts: float): Scene.t => Scene.group([
  Scene.modelOf(deck) |> Scene.rotateY(Angle.radians(2.0 * Math.pi * tts / turnTime)),
  Scene.modelOf(car) |> Scene.rotateY(Angle.radians(liftAt)) |> Scene.translate(railAt(carOff, 0.0, heightAt(tts))),
])

// ---- The way in ------------------------------------------------------------------------------

let porch = { z: -7.4, w: 4.4, h: 3.0, d: 3.6 }
let front = porch.z - porch.d / 2.0
let hall = Kit.box(0.0, 0.0, porch.z, porch.w, porch.h, porch.d)
// Its roof stops short of the lift's way.
let canopy = Kit.box(0.0, porch.h, front + 0.3, porch.w + 1.2, 0.3, 3.0)
let kiosk = Kit.box(-5.6, 0.0, -12.6, 1.8, 2.5, 1.8)
// Ropes for a queue: in at the far corner, back and forth, and out by the doors.
let lane = (k: float): float => -11.2 - 1.25 * k
let lanes = [(1.5, 0.0, 7.5, 0.0), (1.5, 1.0, 6.3, 1.0), (2.7, 2.0, 7.5, 2.0), (1.5, 3.0, 7.5, 3.0), (7.5, 0.0, 7.5, 2.0), (1.5, 1.0, 1.5, 3.0)]
  |> List.map((e) => let (x0, k0, x1, k1) = e in (v(x0, 0.0, lane(k0)), v(x1, 0.0, lane(k1))))
let ropes: List<Kit.Railing> = lanes |> List.map((e) => let (a, b) = e in
  let posts = [0.0, 0.5, 1.0] |> List.map((t) => Vec3.lerp(b, t, a)) in
  { solid: Parks.beam(a |> Vec3.add(v(0.0, 0.5, 0.0)), b |> Vec3.add(v(0.0, 0.5, 0.0)), 0.06, 0.9),
    bars: posts |> List.concatMap((p) => [Kit.box(Vec3.x(p), 0.0, Vec3.z(p), 0.06, 0.98, 0.06), Kit.box(Vec3.x(p), 0.0, Vec3.z(p), 0.34, 0.05, 0.34)]) })
// Each hangs a little between its posts.
let sag = lanes |> List.concatMap((e) => let (a, b) = e in [0.0, 0.5] |> List.concatMap((from) =>
  let hook = (t: float): Vec3.t => Vec3.lerp(b, t, a) |> Vec3.add(v(0.0, 0.9, 0.0)) in
  Rounds.run(0.045, List.range(5.0) |> List.map((i) => Pylons.along({ from: hook(from), to: hook(from + 0.5), sag: 0.2 }, i / 4.0)))))
let planters = sides |> List.map((s) => Kit.box(3.7 * s, 0.0, front + 0.3, 1.2, 0.7, 1.2))
let floods = sides |> List.map((s) => Kit.box(11.0 * s, 0.0, -9.0, 0.8, 0.5, 0.6))
let doorScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.50), planters),
  Kit.steel(grey(0.44), [Kit.box(0.0, 2.55, porch.z, 3.6, 0.45, porch.d), ..sides |> List.map((s) => Kit.box(2.0 * s, 0.0, porch.z, 0.4, porch.h, porch.d))]),
  Kit.painted(grey(0.10), [canopy]),
  // Behind glass doors, shut: a lobby, a desk, and the lift that isn't here.
  Kit.glowing(c(0.66, 0.42, 0.20), [Kit.box(0.0, 0.0, front + 2.7, 3.6, 2.55, 0.1)]), Kit.painted(c(0.26, 0.07, 0.06), [Kit.box(0.0, 0.0, front + 1.35, 3.6, 0.06, 2.7)]),
  Kit.glowing(c(1.0, 0.90, 0.66), [-0.9, 0.9] |> List.map((x) => Kit.box(x, 2.5, front + 1.3, 0.9, 0.05, 0.9))),
  Kit.steel(grey(0.66), sides |> List.map((s) => Kit.box(0.9 + 0.36 * s, 0.06, front + 2.62, 0.7, 2.05, 0.06))),
  Kit.painted(grey(0.07), [Kit.box(0.9, 0.06, front + 2.64, 1.62, 2.2, 0.04), Kit.box(-0.95, 0.06, front + 1.8, 1.3, 1.0, 0.5)]),
  Kit.glowing(c(1.0, 0.25, 0.12), [Kit.box(0.9, 2.3, front + 2.63, 0.3, 0.12, 0.04)]),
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
let solids: List<Parks.Turned> = List.flatten([yard, Rounds.standing(0.0, 0.0, 6.5, 0.9), Rounds.standing(0.0, 0.0, 5.9, 3.0),
  Rounds.around(6.0) |> List.map((a) => Kit.bar(0.42, Rounds.out(6.7, 0.0, a), Rounds.out(6.18, 3.0, a))), [hall, kiosk], planters, floods, List.append(landing, ropes) |> List.map((r) => r.solid)])
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 2.3, z: -8.2, r: 1.0, g: 0.76, b: 0.42, intensity: 1.2, range: 15.0 },
  { x: -11.0, y: 0.9, z: -9.0, r: 0.66, g: 0.78, b: 1.0, intensity: 1.6, range: 36.0 },
  { x: 11.0, y: 0.9, z: -9.0, r: 0.66, g: 0.78, b: 1.0, intensity: 1.6, range: 36.0 },
]
// The neon's, which hangs too far over the lamps on the ground to be among the
// nearest, or to light the island's map. A ring lights all round: its lamp keeps
// to the side it's seen from.
let neon = { x: 0.0, y: 46.0, z: 0.0 - halo.r, r: 1.0, g: 0.26, b: 0.66, intensity: 1.7, range: 60.0 }
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: (_, eye) => let p = Rounds.out(halo.r, 0.0, Math.atan2(Vec3.x(eye), Vec3.z(eye))) in [{ neon with x: Vec3.x(p), z: Vec3.z(p) }], view: (5.0, -58.0, -0.08, 0.44) }
