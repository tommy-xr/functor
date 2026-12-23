// The freeway that was never finished: a deck on piers that comes from
// nowhere and stops in mid-air, its closure still blinking. A scaffold's
// stairs go up to it.
//
// One site (kit.fun): all that stands still is one model. freeway.mjs makes
// its sign.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Building.noise
let size: Kit.Plot = { w: 60.0, d: 26.0 }

let apron = Kit.apron
// Graded dirt, sloped along the front down to ground up to 0.3 m under it
// (island.mjs's `front`), so you can walk on anywhere.
let verge = 1.6
let front = 0.0 - size.d / 2.0
let slab = let whole = Kit.slab(size, IslandLayout.sinkOf.freeway) in { whole with z: verge / 2.0, d: size.d - verge }
let slope = Kit.ramp(v(0.0, -0.33, front + 0.02), v(0.0, apron, front + verge), size.w)
let rust = c(0.36, 0.17, 0.10)
let black = grey(0.03)

// ---- The deck --------------------------------------------------------------------------

// From x0 to where it stops, x1; `top` is the road, `half` its half width
// about `z`.
let deck = { x0: -29.0, x1: 11.0, z: 5.0, half: 5.0, top: 8.0 }
let south = deck.z - deck.half
let north = deck.z + deck.half
let long = deck.x1 - deck.x0
let mid = (deck.x0 + deck.x1) / 2.0
let road = Kit.box(mid, deck.top - 0.45, deck.z, long, 0.45, deck.half * 2.0)
// The scaffold's: where it lands, a gap in the south parapet.
let gap = { x0: -13.2, x1: -12.0 }
let parapetOf = (x0: float, x1: float, z: float): Parks.Turned => Kit.box((x0 + x1) / 2.0, deck.top, z, x1 - x0, 0.95, 0.3)
let parapets = [parapetOf(deck.x0, gap.x0, south + 0.15), parapetOf(gap.x1, deck.x1, south + 0.15), parapetOf(deck.x0, deck.x1, north - 0.15),
                Kit.box(deck.x0 + 0.15, deck.top, deck.z, 0.3, 0.95, deck.half * 2.0 - 0.6)]
let underside = deck.top - 0.45
let girders = [-3.9, -1.3, 1.3, 3.9] |> List.concatMap((dz) =>
  [Kit.box(mid, underside - 1.25, deck.z + dz, long - 0.6, 0.25, 0.8), Kit.box(mid, underside - 1.0, deck.z + dz, long - 0.6, 1.0, 0.28)])

// The piers, one of them waiting for a deck: columns, a cap, a footing.
let piers = [-26.0, -8.0, 7.5]
let lonely = 24.0
let capAt = underside - 1.25
let columnsAt = (x: float): List<Parks.Turned> => [-2.4, 2.4] |> List.map((dz) => Kit.box(x, 0.0, deck.z + dz, 1.15, capAt - 1.2, 1.15))
let capsAt = (x: float): List<Parks.Turned> => [Kit.box(x, capAt - 0.8, deck.z, 1.6, 0.8, 9.0), Kit.box(x, capAt - 1.2, deck.z, 1.5, 0.4, 6.8)]
let footings = [lonely, ..piers] |> List.map((x) => Kit.box(x, 0.0, deck.z, 2.8, 0.4, 7.4))
let columns = [lonely, ..piers] |> List.concatMap(columnsAt)
// Each column's square, and the same turned an eighth: near enough round.
let rounded = columns |> List.concatMap((b) => [b, { b with yaw: Math.pi / 4.0 }])

// Where it stops: slabs broken back, and bars reaching for the next pier.
let broken = List.range(11.0) |> List.map((k) =>
  let out = 0.4 + 1.1 * noise(31.0 + k) in
  Kit.box(deck.x1 + out / 2.0 - 0.02, underside + 0.03 + 0.1 * noise(51.0 + k), south + 0.47 + 0.9 * k, out, 0.36, 0.86))
let bars = List.range(33.0) |> List.concatMap((k) =>
  let (z, y) = (south + 0.2 + 0.3 * k, underside + 0.12 + 0.2 * Math.mod(k, 2.0)) in
  let elbow = v(deck.x1 + 1.7 + 0.8 * noise(70.0 + k), y - 0.12 * noise(110.0 + k), z) in
  [Kit.bar(0.03, v(deck.x1, y, z), elbow),
   Kit.bar(0.03, elbow, v(deck.x1 + 2.5 + 1.6 * noise(150.0 + k), y - 1.0 * noise(110.0 + k), z + 0.5 * (noise(190.0 + k) - 0.5)))])
let starters = List.range(24.0) |> List.map((k) =>
  Kit.box(lonely - 0.6 + 0.4 * Math.mod(k, 4.0), capAt, deck.z - 3.9 + 1.55 * Math.floor(k / 4.0), 0.035, 0.9 + 0.5 * noise(230.0 + k), 0.035))

let lampsAlong = [-24.0, -14.0, -4.0, 6.0]
let dead = -4.0
let deckScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.62), List.flatten([[road], parapets, girders, footings, broken])),
  Kit.concrete(grey(0.56), List.append(rounded, [lonely, ..piers] |> List.concatMap(capsAt))),
  Kit.painted(rust, List.append(bars, starters)),
  // The lanes' dashes, worn, and the edges' lines.
  Kit.painted(grey(0.60), List.append([-3.6, 3.6] |> List.map((dz) => Kit.box(mid, deck.top - 0.02, deck.z + dz, long - 1.0, 0.026, 0.12)),
    List.range(9.0) |> List.map((k) => Kit.box(deck.x0 + 2.5 + 4.4 * k, deck.top - 0.02, deck.z, 1.8, 0.026, 0.12)))),
  Kit.steel(grey(0.36), lampsAlong |> List.concatMap((x) => [Kit.box(x, deck.top + 0.9, north - 0.15, 0.16, 6.0, 0.16),
    Kit.bar(0.1, v(x, deck.top + 6.8, north - 0.15), v(x, deck.top + 7.2, north - 2.4)), Kit.box(x, deck.top + 7.12, north - 2.6, 0.34, 0.14, 0.9)])),
  Kit.glowing(c(1.0, 0.80, 0.48), lampsAlong |> List.filter((x) => x != dead) |> List.map((x) => Kit.box(x, deck.top + 7.09, north - 2.6, 0.26, 0.04, 0.7))),
])

// ---- The sign --------------------------------------------------------------------------

// On a gantry over the south parapet, for a road that isn't there.
let sign = { x: 0.5, w: 7.6, h: 3.8 }
let signFoot = deck.top + 1.7
let signScene: Scene.t =
  let z = south - 0.12 in
  let top = signFoot + sign.h in
  Scene.group([
    Kit.steel(grey(0.40), List.flatten([[-1.0, 1.0] |> List.map((s) => Kit.box(sign.x + s * 4.4, underside, z, 0.3, top + 0.8 - underside, 0.3)),
      [signFoot + 0.4, top - 0.5, top + 0.6] |> List.map((y) => Kit.box(sign.x, y, z, 9.0, 0.14, 0.14)),
      // What holds the board off the beams.
      [signFoot + 0.4, top - 0.5] |> List.concatMap((y) => [-3.2, 0.0, 3.2] |> List.map((dx) => Kit.box(sign.x + dx, y, z - 0.13, 0.12, 0.14, 0.14))),
      List.range(8.0) |> List.map((k) => let (a, b) = if Math.mod(k, 2.0) == 0.0 then (top - 0.45, top + 0.65) else (top + 0.65, top - 0.45) in
        Kit.bar(0.06, v(sign.x - 4.4 + 1.1 * k, a, z), v(sign.x - 3.3 + 1.1 * k, b, z)))])),
    Kit.steel(c(0.10, 0.24, 0.18), [Kit.box(sign.x, signFoot, z - 0.24, sign.w + 0.1, sign.h + 0.1, 0.1)]),
    Kit.picture(Asset.texture("freeway-sign.png"), sign.x, signFoot + sign.h / 2.0 + 0.05, z - 0.30, sign.w, sign.h),
    Kit.painted(black, [-2.4, 0.0, 2.4] |> List.map((dx) => Kit.box(sign.x + dx, signFoot - 0.32, z - 0.9, 0.7, 0.12, 0.2)) |> List.append([-2.4, 0.0, 2.4] |> List.map((dx) => Kit.bar(0.05, v(sign.x + dx, signFoot + 0.05, z - 0.2), v(sign.x + dx, signFoot - 0.28, z - 0.9))))),
    Kit.glowing(c(0.9, 0.95, 1.0), [-2.4, 0.0, 2.4] |> List.map((dx) => Kit.box(sign.x + dx, signFoot - 0.2, z - 0.9, 0.6, 0.02, 0.14))),
  ])

// ---- The scaffold ------------------------------------------------------------------------

// Four flights, back and forth in two lanes between landings at `x0` and
// `x1`, from the ground to the deck.
let tower = { x0: -12.0, x1: -8.7, wide: 1.1, outer: -1.75, inner: -0.6, deep: 1.2 }
let rise = (deck.top - apron) / 4.0
let floorAt = (k: float): float => apron + rise * k
type Flight = { a: Vec3.t, b: Vec3.t }
let flights: List<Flight> = List.range(4.0) |> List.map((k) =>
  let east = Math.mod(k, 2.0) == 0.0 in
  let z = if east then tower.outer else tower.inner in
  { a: v(if east then tower.x0 else tower.x1, floorAt(k), z), b: v(if east then tower.x1 else tower.x0, floorAt(k + 1.0), z) })
let ramps = flights |> List.map((f) => Kit.ramp(f.a, f.b, tower.wide))
let half = tower.wide / 2.0
let edges = { south: tower.outer - half, north: tower.inner + half }
// The landings: plates as wide as both lanes.
let landings = [1.0, 2.0, 3.0, 4.0] |> List.map((k) =>
  let east = Math.mod(k, 2.0) == 1.0 in
  let x = if east then tower.x1 + tower.deep / 2.0 else tower.x0 - tower.deep / 2.0 in
  let to = if k == 4.0 then south else edges.north in
  Kit.box(x, floorAt(k) - 0.08, (edges.south + to) / 2.0, tower.deep, 0.08, to - edges.south))
let railHigh = 0.95
let level = (x: float, k: float, z: float, w: float, d: float): Parks.Turned => Kit.box(x, floorAt(k), z, w, railHigh, d)
// Round each landing but where the flights meet it, or the deck.
let landingRails = [1.0, 2.0, 3.0, 4.0] |> List.concatMap((k) =>
  let east = Math.mod(k, 2.0) == 1.0 in
  let s = if east then 1.0 else -1.0 in
  let x = if east then tower.x1 else tower.x0 in
  let to = if k == 4.0 then south else edges.north in
  List.append([level(x + s * tower.deep, k, (edges.south + to) / 2.0, 0.05, to - edges.south), level(x + s * tower.deep / 2.0, k, edges.south, tower.deep, 0.05)],
    if k == 4.0 then [level(x, k, tower.outer, 0.05, tower.wide)] else [level(x + s * tower.deep / 2.0, k, edges.north, tower.deep, 0.05)]))
// A flight's line, moved `dz` across and `dy` up.
let along = (f: Flight, dz: float, dy: float): (Vec3.t, Vec3.t) => let d = v(0.0, dy, dz) in (f.a |> Vec3.add(d), f.b |> Vec3.add(d))
let flightRails = flights |> List.concatMap((f) => [0.0 - half, half] |> List.map((dz) =>
  let (a, b) = along(f, dz, railHigh / 2.0) in Parks.beam(a, b, 0.05, 0.8)))
let postSpots = [tower.x0 - tower.deep, tower.x0, tower.x1, tower.x1 + tower.deep] |> List.concatMap((x) => [edges.south - 0.05, edges.north + 0.05] |> List.map((z) => (x, z)))
let posts = postSpots |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.06, deck.top + 1.0, 0.06))
let steps = 11.0
// A work lamp on an arm off a post, still on.
let work = { x: -12.0, y: 5.4, z: -3.5 }
let towerScene: Scene.t = Scene.group([
  Kit.steel(grey(0.52), posts),
  Kit.steel(grey(0.44), List.append(landings, flights |> List.concatMap((f) => List.range(steps) |> List.map((k) =>
    let p = Vec3.lerp(f.b, (k + 0.5) / steps, f.a) in Kit.box(Vec3.x(p), Vec3.y(p) - 0.04, Vec3.z(p), 0.27, 0.04, tower.wide - 0.06))))),
  // Two pipes to a rail, a stringer to a flight's side, and cross braces.
  Kit.painted(grey(0.42), List.flatten([
    landingRails |> List.concatMap((b) => [0.45, 0.0] |> List.map((dy) => Kit.box(b.x, b.y - railHigh / 2.0 + 0.45 + dy, b.z, b.w, 0.045, b.d))),
    flights |> List.concatMap((f) => [0.0 - half, half] |> List.concatMap((dz) =>
      List.append([0.03, 0.5, 0.97] |> List.map((t) => let p = Vec3.lerp(f.b, t, f.a) in Kit.box(Vec3.x(p), Vec3.y(p), Vec3.z(p) + dz, 0.045, 0.9, 0.045)),
        [0.9, 0.45, -0.04] |> List.map((dy) => let (a, b) = along(f, dz, dy) in Kit.bar(if dy < 0.0 then 0.09 else 0.045, a, b))))),
    [Kit.bar(0.045, v(work.x, work.y + 0.2, edges.south - 0.05), v(work.x, work.y + 0.2, work.z - 0.1)), Kit.box(work.x, work.y + 0.06, work.z, 0.34, 0.12, 0.26)],
    List.range(4.0) |> List.map((k) => let z = edges.south - 0.08 in let (a, b) = if Math.mod(k, 2.0) == 0.0 then (tower.x1, tower.x0) else (tower.x0, tower.x1) in
      Kit.bar(0.045, v(a, floorAt(k), z), v(b, floorAt(k + 1.0), z))),
  ])),
  Kit.glowing(c(1.0, 0.88, 0.62), [Kit.box(work.x, work.y, work.z, 0.28, 0.07, 0.2)]),
  Kit.painted(c(0.40, 0.30, 0.18), postSpots |> List.map((e) => let (x, z) = e in Kit.box(x, apron, z, 0.3, 0.05, 0.3))),
])

// ---- The floodlight ---------------------------------------------------------------------

// A trailer's mast, still running, its lamps on where the road stops.
let flood = { x: 15.0, y: 4.6, z: -6.6 }
let trailer = Kit.box(flood.x, 0.35, flood.z, 1.2, 0.85, 2.2)
let floodScene: Scene.t = Scene.group([
  Kit.steel(c(0.66, 0.46, 0.10), [trailer]),
  Kit.painted(black, List.append([-0.62, 0.62] |> List.map((dx) => Kit.box(flood.x + dx, apron, flood.z, 0.16, 0.6, 0.6)),
    [-0.95, 0.95] |> List.concatMap((dx) => [-0.9, 0.9] |> List.map((dz) => Kit.box(flood.x + dx, apron, flood.z + dz, 0.3, 0.04, 0.3))))),
  Kit.steel(grey(0.50), [Kit.box(flood.x, 1.2, flood.z, 0.12, flood.y - 1.0, 0.12), Kit.box(flood.x, flood.y, flood.z, 1.7, 0.08, 0.08), Kit.box(flood.x, 0.5, flood.z - 1.5, 0.08, 0.08, 0.9),
    ..[-0.9, 0.9] |> List.concatMap((dz) => [Kit.box(flood.x, 0.36, flood.z + dz, 1.9, 0.07, 0.07),
      ..[-0.95, 0.95] |> List.map((dx) => Kit.box(flood.x + dx, apron, flood.z + dz, 0.06, 0.5, 0.06))])]),
  Kit.painted(black, [-0.6, 0.0, 0.6] |> List.map((dx) => Kit.box(flood.x + dx, flood.y + 0.1, flood.z + 0.05, 0.46, 0.4, 0.2))),
  Kit.glowing(c(0.93, 0.97, 1.0), [-0.6, 0.0, 0.6] |> List.map((dx) => Kit.box(flood.x + dx, flood.y + 0.14, flood.z + 0.16, 0.38, 0.32, 0.02))),
])

// ---- What was left -------------------------------------------------------------------------

type Spot = { x: float, y: float, z: float }
// Across the end of the road, with a way between two of them; and strays below.
let closure: List<Spot> = List.range(5.0) |> List.map((k) => { x: 6.6 + 0.8 * noise(300.0 + k), y: deck.top, z: south + 1.2 + 1.9 * k })
let strays: List<Spot> = [{ x: 9.8, y: apron, z: -4.6 }, { x: 12.2, y: apron, z: -3.4 }, { x: 19.5, y: apron, z: -4.4 }]
let barrels = List.append(strays, closure)
let barrel: Scene.t =
  let hoop = (y0: float, y1: float, r0: float, r1: float) => Cars.loft([(y0, r0), (y1, r1)] |> List.map((e) =>
    let (y, r) = e in List.range(12.0) |> List.map((k) => let a = 0.0 - 2.0 * Math.pi * k / 12.0 in v(r * Math.cos(a), y, r * Math.sin(a))))) in
  Scene.group([hoop(0.0, 1.0, 0.31, 0.26) |> Scene.lit(c(0.72, 0.30, 0.10)),
    Scene.group([hoop(0.28, 0.46, 0.302, 0.293), hoop(0.62, 0.80, 0.285, 0.276)]) |> Scene.lit(c(0.72, 0.72, 0.68)),
    Kit.painted(black, [Kit.box(0.0, 0.0, 0.0, 0.7, 0.05, 0.7), Kit.box(0.0, 1.0, 0.0, 0.1, 0.06, 0.1)])])
let barrelSolid = (s: Spot): Parks.Turned => Kit.box(s.x, s.y, s.z, 0.52, 1.05, 0.52)
let beaconOf = (s: Spot): Parks.Turned => Kit.box(s.x, s.y + 1.06, s.z, 0.17, 0.2, 0.1)
// Stopped short of it, its hazards on.
let car: Cars.Parked = { x: -1.5, y: deck.top, z: deck.z - 1.9, yaw: 1.55, paint: 4.0 }
// Over its amber lenses, and beside its headlamps, in the car's own space.
let hazards = [-1.0, 1.0] |> List.concatMap((s) => [Kit.box(s * 0.84, 0.61, -2.365, 0.10, 0.16, 0.08), Kit.box(s * 0.74, 0.55, 2.39, 0.10, 0.15, 0.07)])
// Concrete blocks along the front, one knocked askew.
let blocks = List.range(6.0) |> List.map((k) => Parks.turned(-2.0 + 4.1 * k, -9.5, 0.0, 0.85, 3.9, 0.32, if k == 4.0 then 0.22 else 0.0))
let blockFeet = blocks |> List.map((b) => { b with y: 0.14, h: 0.28, d: 0.62 })
let leftScene: Scene.t = Scene.group([
  Scene.group(barrels |> List.map((s) => barrel |> Scene.translate(v(s.x, s.y, s.z)))),
  Kit.concrete(grey(0.66), List.append(blocks, blockFeet)), Cars.sceneOf(car),
])
// The closure and the car blink, out of step.
let onAndOff = (bs: List<Parks.Turned>): (Scene.t, Scene.t) => (Kit.glowing(c(1.0, 0.62, 0.12), bs), Kit.painted(c(0.40, 0.22, 0.06), bs))
let beaconLamps = onAndOff(barrels |> List.map(beaconOf))
let hazardLamps = let (on, off) = onAndOff(hazards) in (Cars.placed(car, on), Cars.placed(car, off))
let blinking = (tts: float): Scene.t =>
  let lamp = (period: float, lamps: (Scene.t, Scene.t)) => let (on, off) = lamps in if Math.mod(tts, period) < period / 2.0 then on else off in
  Scene.group([lamp(1.2, beaconLamps), lamp(0.9, hazardLamps)])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.clad(Finishes.stucco, c(0.42, 0.35, 0.29), [slab, slope]), deckScene, signScene, towerScene, floodScene, leftScene,
]))
let marks: Scene.t = Scene.group([
  Kit.stains(Asset.texture("gas-shade.png"), List.append(
    [Cars.shadeAt(deck.top + 0.013, car), Kit.laid(flood.x, apron + 0.011, flood.z, 2.4, 3.6, 0.0), Kit.laid((tower.x0 + tower.x1) / 2.0, apron + 0.010, tower.outer + 0.6, 7.0, 4.0, 0.0)],
    [lonely, ..piers] |> List.map((x) => Kit.laid(x, apron + 0.012, deck.z, 5.0, 10.0, 0.0)))),
  Kit.stains(Asset.texture("gas-oil.png"), List.range(14.0) |> List.map((k) =>
    let s = 1.0 + 2.4 * noise(400.0 + k) in
    if k < 6.0 then Kit.laid(deck.x0 + 3.0 + 6.0 * k, deck.top + 0.008 + 0.0003 * k, deck.z + 5.0 * (noise(420.0 + k) - 0.5), s, s, k)
    else Kit.laid(50.0 * (noise(420.0 + k) - 0.5), apron + 0.004 + 0.0003 * k, -8.0 + 14.0 * noise(440.0 + k), 0.6 * s, 0.6 * s, k))),
  Kit.stains(Asset.texture("gas-drip.png"), List.append(
    [(deck.x0, gap.x0, 2.0), (gap.x1, deck.x1, 3.0)] |> List.concatMap((e) => let (x0, x1, n) = e in let w = (x1 - x0) / n in
      List.range(n) |> List.map((k) => Kit.hung(x0 + w * (k + 0.5), deck.top + 0.95, south - 0.006, w, 1.35))),
    [lonely, ..piers] |> List.map((x) => Kit.hung(x, capAt, deck.z - 4.506, 1.6, 0.8)))),
])
let solids: List<Parks.Turned> = List.flatten([[slab, slope, road, trailer, Cars.solidOf(car)], parapets, broken, footings, columns, posts, ramps, landings, landingRails, flightRails, blocks,
  barrels |> List.map(barrelSolid)])
// One of the road's lamps, the sign's, the floodlight, and the scaffold's.
let lights: List<Kit.Lamp> = [
  { x: 6.0, y: 14.6, z: 7.0, r: 1.0, g: 0.76, b: 0.48, intensity: 1.5, range: 34.0 },
  { x: sign.x, y: 9.4, z: -1.6, r: 0.8, g: 0.95, b: 0.95, intensity: 0.9, range: 14.0 },
  { x: flood.x, y: flood.y + 0.3, z: flood.z + 0.5, r: 0.85, g: 0.92, b: 1.0, intensity: 1.7, range: 28.0 },
  { x: work.x, y: work.y - 0.2, z: work.z, r: 1.0, g: 0.86, b: 0.60, intensity: 1.1, range: 13.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: blinking, solids: solids, lights: lights, view: (18.0, -21.0, -0.62, 0.18) }
