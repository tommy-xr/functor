// The poolrooms: a white box alone in a field, no road to it, one door and no
// windows. Inside it is noon. Tiled halls stand knee deep in warm water under
// round openings full of blue sky; a stair climbs out of the water, through
// one of them, and comes out on the roof, at night. At the bottom of the deep
// end a door is open on a dry bedroom, with its lamp on.
//
// One site (kit.fun): all but the water and a float is one model. poolrooms.mjs
// makes its signs, its water, its footprints and its sky.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 29.0, d: 47.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.pool)

// ---- Heights and plan ------------------------------------------------------------------------------------

let deck = 2.6
let water = 2.3
let shallow = 1.65
let bottom = 0.1
let half = 12.0
let thick = 0.6
let front = -17.0
let hall = { z0: -9.0, z1: 8.0, h: 5.9, roof: 6.5 }
let deepEnd = { z0: 8.6, z1: 22.6, h: 8.4, roof: 9.0 }
let rail = 1.1
let pool = { x: 9.9, z0: -6.9, z1: 5.9 }
let plunge = { x: 6.0, z0: 11.0, z1: 18.2 }
let door = { x: 0.62, h: 2.25 }
let way = 1.7

// Hand-size white tiles, twelve across a repeat.
let tileTexture = Asset.texture("pool-tile.png")
let repeat = 1.8
let tinted = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => Kit.skinned(tileTexture, repeat, tint, bs)
let tile = (k: float, bs: List<Parks.Turned>): Scene.t => tinted(c(0.95 * k, 0.98 * k, 0.96 * k), bs)
// Boxes filling x0..x1 but for `holes`, each (middle, half), in order.
let between = (x0: float, x1: float, holes: List<(float, float)>): List<(float, float)> =>
  let (last, spans) = holes |> List.fold((acc, h) =>
    let (at, spans) = acc in
    let (m, r) = h in (m + r, List.append([(at, m - r)], spans)), (x0, [])) in
  List.append([(last, x1)], spans)

// ---- Arches ----------------------------------------------------------------------------------------------

// What's over a round arch `r` in radius, up to `high` over its springing and
// `d` through: along x, its springing at the middle.
let archOf = (r: float, high: float, d: float): Scene.t => Cars.loft(List.range(17.0) |> List.map((k) =>
  let a = Math.pi * k / 16.0 in
  let (x, y) = (0.0 - r * Math.cos(a), r * Math.sin(a)) in
  [v(x, y, 0.0 - d / 2.0), v(x, high, 0.0 - d / 2.0), v(x, high, d / 2.0), v(x, y, d / 2.0)]))
let at = (x: float, y: float, z: float): Parks.Turned => box(x, y - 0.5, z, 1.0, 1.0, 1.0)
let arched = (shape: Scene.t, bs: List<Parks.Turned>): Scene.t => Kit.covered(shape, tileTexture, repeat, c(0.92, 0.95, 0.93), bs)
let pier = 0.9
let bay = (2.0 * half - 4.0 * pier) / 5.0
let spring = 3.65
let rows = [-3.4, 2.6]
let bays = List.range(5.0) |> List.map((k) => 0.0 - half + bay / 2.0 + k * (bay + pier))
let piers = rows |> List.concatMap((z) => List.range(4.0) |> List.map((k) => box(0.0 - half + bay + pier / 2.0 + k * (bay + pier), shallow - 0.05, z, pier, hall.h - shallow + 0.05, pier)))
let heads = rows |> List.concatMap((z) => bays |> List.map((x) => at(x, spring, z)))
let arches: Scene.t = Scene.group([
  tile(0.96, piers), arched(archOf(bay / 2.0, hall.h - spring, pier), heads),
  // Into the hall from the stairs, and out of it to the deep end.
  arched(archOf(way, hall.h - 3.9, thick), [at(0.0, 3.9, hall.z0 - thick / 2.0), at(0.0, 3.9, hall.z1 + thick / 2.0)])])

// ---- Openings on the sky ---------------------------------------------------------------------------------

// Each round, in a w × d piece of the ceiling. The one over the stair is large.
type Well = { x: float, z: float, r: float, w: float, d: float }
let wide: Well = { x: 0.5, z: -0.4, r: 2.3, w: 4.9, d: 5.0 }
let wells: List<Well> = List.append([wide, ..sides |> List.map((s): Well => { x: 8.4 * s, z: -0.4, r: 1.15, w: 2.6, d: 5.0 })],
  [-6.2, 5.5] |> List.concatMap((z) => sides |> List.map((s): Well => { x: 5.0 * s, z: z, r: 1.15, w: 2.6, d: 2.6 })))
let round = 32.0
let lipOf = (w: Well): Scene.t =>
  let circle = (y: float) => List.range(round) |> List.map((k) => let a = 2.0 * Math.pi * k / round in v(w.x + w.r * Math.cos(a), y, w.z + w.r * Math.sin(a))) in
  let square = List.range(round) |> List.map((k) =>
    let a = 2.0 * Math.pi * k / round in
    let (p, q) = (Math.cos(a), Math.sin(a)) in
    let m = Math.max(Math.abs(p), Math.abs(q)) in v(w.x + w.w / 2.0 * p / m, hall.h, w.z + w.d / 2.0 * q / m)) in
  Cars.skin(false, [square, circle(hall.h), circle(hall.roof - 0.03)])
let ceilings =
  let band = (z0: float, z1: float, holes) => between(0.0 - half, half, holes) |> List.map((e) => let (a, b) = e in box((a + b) / 2.0, hall.h, (z0 + z1) / 2.0, b - a, hall.roof - hall.h, z1 - z0)) in
  let small = sides |> List.map((s) => (5.0 * s, 1.3)) in
  List.flatten([band(hall.z0, -7.5, []), band(-7.5, -4.9, small), band(-4.9, -2.9, []), band(-2.9, 2.1, [(-8.4, 1.3), (wide.x, wide.w / 2.0), (8.4, 1.3)]), band(2.1, 4.2, []), band(4.2, 6.8, small), band(6.8, hall.z1, [])])
let lidOver = (w: Well): Parks.Turned => box(w.x, hall.roof - 0.02, w.z, w.w, 0.02, w.d)
let lids = wells |> List.map(lidOver)
// The roof round the opening you come up through: its piece of the ceiling, sliced, but for the circle.
let brim =
  let n = 20.0 in
  let deep = wide.d / n in
  List.range(n) |> List.concatMap((k) =>
    let z = (k - (n - 1.0) / 2.0) * deep in
    let near = Math.max(0.0, Math.abs(z) - deep / 2.0) in
    let chord = Math.sqrt(Math.max(0.0, wide.r * wide.r - near * near)) in
    sides |> List.map((s) => box(wide.x + s * (chord + wide.w / 2.0) / 2.0, hall.h, wide.z + z, wide.w / 2.0 - chord, hall.roof - hall.h, deep)))
let wellScene: Scene.t = Scene.group([
  Scene.group(wells |> List.map(lipOf)) |> Scene.litWorldTexture(tileTexture, repeat),
  Scene.quad() |> Scene.emissiveTexture(Asset.texture("pool-sky.png")) |> Scene.instanced(wells |> List.map((w) =>
    Instance.at(v(w.x, hall.roof - 0.06, w.z)) |> Instance.scaleXYZ(2.0 * w.r + 0.06, 2.0 * w.r + 0.06, 1.0) |> Instance.rotateX(90deg))),
  // From above, the same sky.
  Scene.cylinder() |> Scene.emissiveTexture(Asset.texture("pool-sky.png")) |> Scene.instanced(wells |> List.map((w) => Instance.at(v(w.x, hall.roof + 0.01, w.z)) |> Instance.scaleXYZ(2.0 * w.r, 0.02, 2.0 * w.r)))])

// ---- Walls -----------------------------------------------------------------------------------------------

let outer = Kit.shell(door.x, door.h, half, front, deepEnd.z1, thick, hall.roof + rail)
let upper = List.flatten([sides |> List.map((s) => box(s * (half + thick / 2.0), hall.roof + rail, (hall.z1 + deepEnd.z1 + thick) / 2.0, thick, deepEnd.roof - hall.roof - rail + 0.3, deepEnd.z1 + thick - hall.z1)),
  [box(0.0, hall.roof + rail, deepEnd.z1 + thick / 2.0, 2.0 * half, deepEnd.roof - hall.roof - rail + 0.3, thick)]])
// Either side of the way in, solid; and over it.
let masses = List.append(sides |> List.map((s) => box(s * (way + half) / 2.0, 0.0, (front + hall.z0) / 2.0, half - way, hall.roof, hall.z0 - front)),
  [box(0.0, 2.9, (front - 12.7) / 2.0, 2.0 * way, hall.roof - 2.9, 0.0 - 12.7 - front), box(0.0, hall.h, (hall.z0 - 12.7) / 2.0, 2.0 * way, hall.roof - hall.h, hall.z0 + 12.7)])
let partition = List.append(sides |> List.map((s) => box(s * (way + half) / 2.0, bottom, hall.z1 + thick / 2.0, half - way, deepEnd.roof - bottom, thick)),
  [box(0.0, hall.h, hall.z1 + thick / 2.0, 2.0 * way, deepEnd.roof - hall.h, thick)])
let deepLid = box(0.0, deepEnd.h, (deepEnd.z0 + deepEnd.z1) / 2.0, 2.0 * half, deepEnd.roof - deepEnd.h, deepEnd.z1 - deepEnd.z0)
// The outside's white; its insides are tiled.
let liner = List.flatten([[(hall.z0, hall.z1, hall.h), (deepEnd.z0, deepEnd.z1, deepEnd.h)] |> List.concatMap((e) => let (z0, z1, h) = e in sides |> List.map((s) => box(s * (half - 0.02), deck, (z0 + z1) / 2.0, 0.04, h - deck, z1 - z0))), [box(0.0, deck, deepEnd.z1 - 0.02, 2.0 * half, deepEnd.h - deck, 0.04)]])

// ---- Floors, steps and water -----------------------------------------------------------------------------------

let ring = (x: float, z0: float, to0: float, to1: float): List<Parks.Turned> => List.append(
  sides |> List.map((s) => box(s * (x + half) / 2.0, 0.0, (to0 + to1) / 2.0, half - x, deck, to1 - to0)),
  [box(0.0, 0.0, (to0 + z0) / 2.0, 2.0 * x, deck, z0 - to0)])
let bed = { x: 2.0, z0: 18.5, z1: 22.2, h: 2.24 }
let decks = List.flatten([
  ring(pool.x, pool.z0, hall.z0, hall.z1), [box(0.0, 0.0, (pool.z1 + deepEnd.z0) / 2.0, 2.0 * pool.x, deck, deepEnd.z0 - pool.z1)],
  ring(plunge.x, plunge.z0, deepEnd.z0, deepEnd.z1),
  // Round the room under the far side, and over it.
  sides |> List.map((s) => box(s * (bed.x + plunge.x) / 2.0, 0.0, (plunge.z1 + deepEnd.z1) / 2.0, plunge.x - bed.x, deck, deepEnd.z1 - plunge.z1)),
  [box(0.0, bed.h, (plunge.z1 + deepEnd.z1) / 2.0, 2.0 * bed.x, deck - bed.h, deepEnd.z1 - plunge.z1), box(0.0, 0.0, (bed.z1 + deepEnd.z1) / 2.0, 2.0 * bed.x, bed.h, deepEnd.z1 - bed.z1)]])
let sill = 0.46
let doorway = List.append(sides |> List.map((s) => box(s * (sill + bed.x) / 2.0, 0.0, (plunge.z1 + bed.z0) / 2.0, bed.x - sill, bed.h, bed.z0 - plunge.z1)), [box(0.0, 2.08, (plunge.z1 + bed.z0) / 2.0, 2.0 * sill, bed.h - 2.08, bed.z0 - plunge.z1)])
let floors = [box(0.0, 0.0, (pool.z0 + pool.z1) / 2.0, 2.0 * pool.x, shallow, pool.z1 - pool.z0), box(0.0, 0.0, (plunge.z0 + bed.z0) / 2.0, 2.0 * plunge.x, bottom, bed.z0 - plunge.z0)]
// Solid steps, from `a` up to `b`, standing on `y`.
let flight = (a: Vec3.t, b: Vec3.t, y: float, wide: float, n: float): List<Parks.Turned> =>
  let (dx, dy, dz) = (Vec3.x(b) - Vec3.x(a), Vec3.y(b) - Vec3.y(a), Vec3.z(b) - Vec3.z(a)) in
  let along = Math.abs(dx) > Math.abs(dz) in
  List.range(n) |> List.map((k) => let t = (k + 0.5) / n in
    box(Vec3.x(a) + dx * t, y, Vec3.z(a) + dz * t, if along then Math.abs(dx) / n else wide, Vec3.y(a) + dy * (k + 1.0) / n - y, if along then wide else Math.abs(dz) / n))
type Flight = { a: Vec3.t, b: Vec3.t, y: float, wide: float, n: float }
let entry: Flight = { a: v(0.0, apron, -12.7), b: v(0.0, deck, hall.z0), y: 0.0, wide: 2.0 * way, n: 15.0 }
let wade: Flight = { a: v(0.0, shallow, pool.z0 + 1.4), b: v(0.0, deck, pool.z0), y: shallow - 0.05, wide: 3.0, n: 5.0 }
let wadeBack: Flight = { a: v(0.0, shallow, pool.z1 - 1.4), b: v(0.0, deck, pool.z1), y: shallow - 0.05, wide: 3.0, n: 5.0 }
let sunward: Flight = { a: v(-4.4, shallow, wide.z), b: v(2.6, hall.roof, wide.z), y: shallow - 0.05, wide: 1.4, n: 28.0 }
let down: Flight = { a: v(0.0, bottom, plunge.z0 + 3.7), b: v(0.0, deck, plunge.z0), y: 0.05, wide: 2.0, n: 14.0 }
let flights = [entry, wade, wadeBack, sunward, down]
let stepsOf = (f: Flight): List<Parks.Turned> => flight(f.a, f.b, f.y, f.wide, f.n)
let rampOf = (f: Flight): Parks.Turned => Kit.ramp(f.a, f.b, f.wide)
// What's under a flight that stands in the water, so you can't walk in at its side: `n` boxes, just clear of its ramp.
let under = (f: Flight, n: float): List<Parks.Turned> =>
  let less = v(0.0, 0.0 - (Vec3.y(f.b) - Vec3.y(f.a)) / n - 0.05, 0.0) in flight(f.a |> Vec3.add(less), f.b |> Vec3.add(less), f.y - 0.1, f.wide, n)
let landing = box(2.6 + 0.2, hall.roof - 0.2, wide.z, 0.6, 0.2, 1.4)
// A blue tile along every edge there's water under.
let coping = List.flatten([[(pool.x, pool.z0, pool.z1), (plunge.x, plunge.z0, plunge.z1)] |> List.concatMap((e) =>
  let (x, z0, z1) = e in
  List.append(sides |> List.map((s) => box(s * (x + 0.10), deck, (z0 + z1) / 2.0, 0.30, 0.025, z1 - z0 + 0.5)), [box(0.0, deck, z0 - 0.10, 2.0 * x - 0.1, 0.025, 0.30), box(0.0, deck, z1 + 0.10, 2.0 * x - 0.1, 0.025, 0.30)]))])
// Lamps let into the deep end's sides.
let portholes = sides |> List.concatMap((s) => [12.4, 14.6, 16.8] |> List.map((z) => box(s * (plunge.x - 0.02), 1.0, z, 0.06, 0.30, 0.30)))
let floorScene: Scene.t = Scene.group([
  tile(0.92, List.append(decks, [landing])), tile(0.90, doorway), tile(0.96, flights |> List.concatMap(stepsOf)),
  tinted(c(0.46, 0.80, 0.82), floors),
  Kit.painted(c(0.14, 0.46, 0.60), coping), Kit.glowing(c(0.55, 1.0, 0.98), portholes)])

// ---- The way in ------------------------------------------------------------------------------------------

// A bench, a row of hooks, one towel; nobody's shoes.
let entryScene: Scene.t = Scene.group([
  tinted(c(0.60, 0.80, 0.82), [box(0.0, 0.0, (front - thick - 12.7) / 2.0, 2.0 * way, apron + 0.01, 0.0 - 12.7 - front + thick)]),
  Kit.painted(c(0.52, 0.40, 0.26), [box(-1.42, 0.42, -15.0, 0.42, 0.05, 2.6)]), Kit.painted(grey(0.5), [-15.9, -14.1] |> List.map((z) => box(-1.42, 0.0, z, 0.30, 0.42, 0.06))),
  Kit.painted(c(0.52, 0.40, 0.26), [box(-1.67, 1.62, -15.0, 0.05, 0.12, 2.6)]), Kit.painted(grey(0.62), List.range(6.0) |> List.map((k) => box(-1.60, 1.60, -16.1 + 0.44 * k, 0.10, 0.03, 0.03))),
  Kit.painted(c(0.80, 0.30, 0.24), [box(-1.58, 0.82, -14.78, 0.07, 0.82, 0.42)]),
  Kit.glowing(c(0.90, 1.0, 1.0), [box(0.0, 2.86, -14.8, 0.3, 0.04, 2.4)]),
  Scene.quad() |> Scene.scaleXYZ(1.5, 0.36, 1.0) |> Scene.rotateY(-90deg) |> Scene.emissiveTexture(Asset.texture("pool-running.png")) |> Scene.translate(v(way - 0.02, 1.85, -14.8)),
  // The door, stood open, its frame, and a lamp over it.
  Kit.painted(c(0.62, 0.70, 0.70), [Parks.turned(0.0 - door.x - 0.42, front - thick - 0.28, apron, door.h, 0.05, 1.16, 1.0)]),
  Kit.painted(grey(0.24), List.append(sides |> List.map((s) => box(s * (door.x + 0.04), 0.0, front - thick, 0.10, door.h, 0.14)), [box(0.0, door.h, front - thick, 2.0 * door.x + 0.18, 0.10, 0.14), box(0.0, 2.62, front - thick - 0.10, 0.44, 0.10, 0.20)])),
  Kit.glowing(c(1.0, 0.94, 0.80), [box(0.0, 2.59, front - thick - 0.10, 0.38, 0.03, 0.16)])])

// ---- The room at the bottom ------------------------------------------------------------------------------------

let carpet = box(0.0, 0.0, (bed.z0 + bed.z1) / 2.0, 2.0 * bed.x, bottom + 0.02, bed.z1 - bed.z0)
let bedScene: Scene.t = Scene.group([
  Kit.painted(c(0.92, 0.78, 0.55), List.append(sides |> List.map((s) => box(s * (bed.x - 0.02), 0.0, (bed.z0 + bed.z1) / 2.0, 0.04, bed.h, bed.z1 - bed.z0)), [box(0.0, 0.0, bed.z1 - 0.02, 2.0 * bed.x, bed.h, 0.04), ..sides |> List.map((s) => box(s * (sill + bed.x) / 2.0, 0.0, bed.z0 + 0.02, bed.x - sill, bed.h, 0.04))])),
  Kit.clad(Finishes.stucco, c(0.36, 0.13, 0.12), [carpet]),
  Kit.painted(c(0.72, 0.70, 0.62), [box(0.0, bed.h - 0.02, (bed.z0 + bed.z1) / 2.0, 2.0 * bed.x, 0.02, bed.z1 - bed.z0)]),
  // The bed, turned down on one side.
  Kit.painted(c(0.24, 0.14, 0.08), [box(0.95, bottom, 22.12, 1.7, 1.05, 0.08), box(0.95, bottom, 21.1, 1.6, 0.24, 2.0), box(-0.24, bottom, 21.92, 0.44, 0.50, 0.40)]),
  Kit.painted(c(0.96, 0.94, 0.88), [box(0.95, bottom + 0.24, 21.1, 1.56, 0.24, 1.96), box(0.55, bottom + 0.48, 21.84, 0.62, 0.13, 0.38), box(1.35, bottom + 0.48, 21.84, 0.62, 0.13, 0.38), box(0.55, bottom + 0.50, 21.30, 0.74, 0.05, 0.34)]),
  Kit.painted(c(0.34, 0.52, 0.60), [box(1.35, bottom + 0.26, 20.90, 0.80, 0.27, 1.60), box(0.55, bottom + 0.26, 20.60, 0.80, 0.27, 1.02)]),
  Kit.painted(c(0.40, 0.33, 0.20), [box(-0.24, 0.60, 21.92, 0.07, 0.20, 0.07)]), Kit.glowing(c(1.0, 0.72, 0.36), [box(-0.24, 0.80, 21.92, 0.24, 0.22, 0.24)]),
  Kit.painted(c(0.72, 0.70, 0.64), [-0.14, -0.02] |> List.map((x) => box(x, bottom + 0.02, 20.9, 0.095, 0.05, 0.27))),
  Kit.picture(Asset.texture("motel-picture.png"), 0.95, 1.62, bed.z1 - 0.05, 0.8, 0.5), Kit.painted(c(0.24, 0.14, 0.08), [box(0.95, 1.33, bed.z1 - 0.03, 0.88, 0.58, 0.02)]),
  // Its door, open into the water.
  Kit.painted(c(0.78, 0.76, 0.70), [Parks.turned(0.0 - sill - 0.40, plunge.z1 - 0.25, bottom, 2.06, 0.05, 0.90, 1.05)]), Kit.painted(c(0.60, 0.46, 0.16), [box(0.0 - sill - 0.72, 1.02, plunge.z1 - 0.52, 0.07, 0.07, 0.07)])])

// ---- The roof --------------------------------------------------------------------------------------------------------

let top = hall.roof
// Loungers drawn up round the openings, feet to the light; the last is made up for somebody.
type Lounger = { x: float, z: float, yaw: float, kept: bool }
let loungers: List<Lounger> = List.append(
  [(5.0, -6.2, [0.5, 2.2, 3.7]), (-5.0, -6.2, [1.2, 2.9, 5.4]), (-8.4, -0.4, [0.3, 3.0]), (8.4, -0.4, [1.0, 2.6]), (-5.0, 5.5, [0.9, 4.6]), (5.0, 5.5, [2.2, 5.2])] |> List.concatMap((e) =>
    let (x, z, bearings) = e in bearings |> List.map((a): Lounger => { x: x + 2.25 * Math.sin(a), z: z + 2.25 * Math.cos(a), yaw: a + Math.pi, kept: false })),
  [{ x: wide.x, z: wide.z - 3.65, yaw: 0.0, kept: true }])
let onLounger = (l: Lounger, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => Rounds.set(l.yaw, 0.0, b) |> Kit.shift(l.x, top, l.z))
let folded = [box(0.0, 0.33, 0.55, 0.40, 0.10, 0.30), box(0.0, 0.43, 0.55, 0.38, 0.04, 0.28)]
let slippers = [-0.55, -0.43] |> List.map((x) => box(x, 0.0, 0.3, 0.095, 0.05, 0.27))
let roofRail =
  let n = 18.0 in
  let p = (k: float): Vec3.t => Rounds.out(wide.r + 0.16, top, 2.0 * Math.pi * k / n) |> Vec3.add(v(wide.x, 0.0, wide.z)) in
  List.range(n) |> List.filter((k) => Math.abs(k + 0.5 - n / 4.0) > 1.2) |> List.map((k) => Kit.railing(p(k), p(k + 1.0)))
let shades = [(-7.4, -6.2), (7.9, 3.0)]
let parasol = Rounds.turned(8.0, [(1.35, 0.0), (0.72, 0.30), (0.03, 0.50)])
let roofScene: Scene.t = Scene.group([
  tile(0.90, lids),
  Kit.painted(c(0.78, 0.79, 0.78), loungers |> List.concatMap((l) => onLounger(l, PowerPlant.frameOf))),
  Kit.painted(c(0.30, 0.50, 0.58), loungers |> List.filter((l) => not l.kept && noise(l.x + l.z) > 0.45) |> List.concatMap((l) => onLounger(l, PowerPlant.towelOf))),
  Kit.painted(c(0.86, 0.36, 0.26), loungers |> List.filter((l) => l.kept) |> List.concatMap((l) => onLounger(l, folded))),
  Kit.painted(c(0.80, 0.78, 0.70), loungers |> List.filter((l) => l.kept) |> List.concatMap((l) => onLounger(l, slippers))),
  Kit.steel(grey(0.72), List.append(roofRail |> List.concatMap((r) => r.bars), shades |> List.map((e) => let (x, z) = e in box(x, top, z, 0.05, 2.5, 0.05)))),
  Kit.covered(parasol, Kit.paintTexture, 3.0, c(0.80, 0.74, 0.62), shades |> List.map((e) => let (x, z) = e in at(x, top + 2.05, z)))])

// ---- On its walls --------------------------------------------------------------------------------------------------

// A standard lamp out in the water, on. Its flex comes up over the side and
// across the deck, and stops short of the socket: the plug's on the tiles.
let lampAt = { x: -8.3, z: -1.2 }
let plug = { x: -11.25, z: -1.2 }
let curl = List.range(13.0) |> List.map((k) =>
  let t = k / 12.0 in
  v(Math.lerp(plug.x + 0.05, t, -10.17), deck + 0.012 + 0.02 * t * t, plug.z - 0.15 * (1.0 - t) + 0.30 * Math.sin(2.0 * Math.pi * t)))
let lampScene: Scene.t = Scene.group([
  Rounds.drums(c(0.30, 0.22, 0.10), [Kit.bar(0.34, v(lampAt.x, shallow, lampAt.z), v(lampAt.x, shallow + 0.04, lampAt.z)), Kit.bar(0.035, v(lampAt.x, shallow, lampAt.z), v(lampAt.x, 3.24, lampAt.z))]),
  Rounds.turned(12.0, [(0.24, 0.0), (0.15, 0.30)]) |> Scene.emissive(c(1.0, 0.76, 0.42)) |> Scene.translate(v(lampAt.x, 3.10, lampAt.z)),
  Kit.painted(grey(0.03), Rounds.run(0.02, List.append(curl, [v(lampAt.x, shallow + 0.02, lampAt.z), v(-9.0, shallow + 0.02, -1.5), v(-9.83, shallow + 0.02, plug.z - 0.15), v(-9.83, deck + 0.037, plug.z - 0.15), v(-10.17, deck + 0.037, plug.z - 0.15)]))
    |> List.append([box(plug.x, deck, plug.z, 0.11, 0.07, 0.085), box(plug.x - 0.06, deck + 0.005, plug.z, 0.014, 0.06, 0.072)])),
  Kit.steel(grey(0.75), sides |> List.map((s) => box(plug.x - 0.092, deck + 0.024, plug.z + 0.019 * s, 0.052, 0.022, 0.007)))])
// A rail either side of the steps down from each end, clear of the float.
let handrails = [(pool.z0, 1.0), (pool.z1, -1.0)] |> List.concatMap((e) => let (z, s) = e in sides |> List.concatMap((x) =>
  Rounds.run(0.045, [v(1.62 * x, deck, z - 0.40 * s), v(1.62 * x, deck + 0.90, z - 0.40 * s), v(1.62 * x, deck + 0.90, z), v(1.62 * x, deck + 0.43, z + 0.70 * s), v(1.62 * x, shallow, z + 0.70 * s)])))
let lampBox = box(lampAt.x, shallow, lampAt.z, 0.34, 1.75, 0.34)
// What of these stands in the water, in the float's way: the lamp, the rails' feet.
let inWater = [lampBox, ..[pool.z0 + 0.70, pool.z1 - 0.70] |> List.concatMap((z) => sides |> List.map((x) => box(1.62 * x, shallow, z, 0.05, 1.2, 0.05)))]
let fittings: Fittings.Parts = Fittings.all([
  // The halls' air; drains.
  Fittings.on(Fittings.facingWest(half - 0.04), [Fittings.grille(-6.4, 4.7, 1.2, 0.5), Fittings.grille(5.3, 4.7, 1.2, 0.5), Fittings.outlet(-8.4, deck + 0.4), Fittings.grille(12.0, 7.0, 1.6, 0.6), Fittings.grille(19.0, 7.0, 1.6, 0.6)]),
  Fittings.on(Fittings.facingEast(0.04 - half), [Fittings.grille(6.4, 4.7, 1.2, 0.5), Fittings.grille(-5.3, 4.7, 1.2, 0.5), Fittings.outlet(8.4, deck + 0.4), Fittings.outlet(0.0 - plug.z, deck + 0.4), Fittings.grille(-12.0, 7.0, 1.6, 0.6), Fittings.grille(-19.0, 7.0, 1.6, 0.6)]),
  { Fittings.none with round: handrails,
    dark: [(-5.2, -5.0), (5.2, -5.0), (0.0, 4.2), (6.4, 1.2)] |> List.map((e) => let (x, z) = e in box(x, shallow, z, 0.26, 0.006, 0.26)) },
  // The way in.
  Fittings.on(Fittings.facingWest(way), [Fittings.switch(-16.5, 1.4), Fittings.extinguisher(-13.3)]), Fittings.on(Fittings.facingEast(0.0 - way), [Fittings.outlet(13.2, 0.55)]), Fittings.vent(0.0, 2.9, -13.1, 0.4),
  // The bedroom's.
  Fittings.on(Fittings.facingWest(bed.x - 0.04), [Fittings.outlet(19.4, 0.45)]), Fittings.on(Fittings.facingEast(0.04 - bed.x), [Fittings.thermostat(-19.0)]),
  Fittings.on(Fittings.facingSouth(bed.z1 - 0.04), [Fittings.outlet(0.62, 0.45)]), Fittings.smoke(0.0, bed.h - 0.02, 19.6),
  // Outside: its power, what it breathes out, and the rain.
  Fittings.on(Fittings.facingSouth(front - thick), [Fittings.panel(4.4, 0.9, hall.roof + rail), Fittings.grille(-6.0, 3.0, 1.8, 0.9), Fittings.downpipe(11.6, hall.roof + rail), Fittings.downpipe(-11.6, hall.roof + rail)]),
  Fittings.on(Fittings.facingEast(half + thick), [Fittings.grille(1.0, 3.4, 2.0, 0.9), Fittings.downpipe(-8.4, deepEnd.roof), Fittings.downpipe(-21.6, deepEnd.roof)]),
  Fittings.on(Fittings.facingWest(0.0 - half - thick), [Fittings.grille(-1.0, 3.4, 2.0, 0.9), Fittings.downpipe(8.4, deepEnd.roof), Fittings.downpipe(21.6, deepEnd.roof)])])

// ---- The site ------------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.clad(Finishes.stucco, c(0.84, 0.85, 0.84), List.append(outer, upper)), tile(0.94, List.flatten([masses, partition, liner])),
  tile(0.90, List.append(ceilings, [deepLid])), arches, wellScene, floorScene, entryScene, bedScene, roofScene, lampScene, Fittings.scene(fittings),
  Scene.quad() |> Scene.scaleXYZ(1.5, 0.36, 1.0) |> Scene.rotateY(180deg) |> Scene.emissiveTexture(Asset.texture("pool-deep.png")) |> Scene.translate(v(0.0, 4.6, deepEnd.z1 - 0.06))]))
// Someone wet has walked from the deep end round the hall, as far as the stairs
// down. Nobody has walked back.
let trail = [v(0.0, deck, 10.6), v(0.0, deck, 7.0), v(5.0, deck, 7.0), v(10.9, deck, 6.0), v(10.9, deck, -7.4), v(5.0, deck, -8.0), v(0.9, deck, -8.2)]
type Foot = { x: float, z: float, yaw: float, side: float }
let feet: List<Foot> = Rounds.pairs(trail) |> List.concatMap((e) =>
  let (a, b) = e in
  let (dx, dz, long) = (Vec3.x(b) - Vec3.x(a), Vec3.z(b) - Vec3.z(a), Vec3.distance(a, b)) in
  let n = Math.floor(long / 0.62) in
  List.range(n) |> List.map((k): Foot =>
    let s = if Math.mod(k, 2.0) == 0.0 then 1.0 else -1.0 in
    let p = Vec3.lerp(b, k / n, a) in
    { x: Vec3.x(p) + 0.10 * s * dz / long, z: Vec3.z(p) - 0.10 * s * dx / long, yaw: Math.atan2(dx, dz), side: s }))
let steps = feet |> List.map((f) => Kit.laid(f.x, deck + 0.012, f.z, -0.13 * f.side, 0.30, f.yaw))
let over = (x: float, y: float, z: float, w: float, d: float): Instance.t => Instance.at(v(x, y - 0.012, z)) |> Instance.scaleXYZ(w, d, 1.0) |> Instance.rotateX(90deg)
// The water's light, thrown on what's over it.
let dapples = [deepLid, ..ceilings] |> List.concatMap((b) =>
  let (nx, nz) = (Math.max(1.0, Math.round(b.w / 2.2)), Math.max(1.0, Math.round(b.d / 2.2))) in
  List.range(nx) |> List.concatMap((i) => List.range(nz) |> List.map((k) => over(b.x + b.w * ((i + 0.5) / nx - 0.5), b.y - b.h / 2.0, b.z + b.d * ((k + 0.5) / nz - 0.5), b.w / nx, b.d / nz))))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.paving, grey(0.40), yard),
  Kit.stains(Asset.texture("pool-foot.png"), steps), Kit.stains(Asset.texture("pool-dapple.png"), dapples),
  // Daylight, getting out: shorter shafts inside taller, so that it thins as it goes up.
  Scene.cylinder() |> Scene.additive(c(0.0035, 0.0075, 0.0105)) |> Scene.instanced(wells |> List.concatMap((w) => [2.0, 4.5, 7.5, 11.0, 15.0, 19.5] |> List.map((h) =>
    Instance.at(v(w.x, top + h / 2.0, w.z)) |> Instance.scaleXYZ(2.0 * w.r, h, 2.0 * w.r))))])

// The water: two sheets of ripples that slide across one another, wider than
// their pools, the rest of them buried in the decks.
let ripple = 2.2
let sheets = [{ z: -0.4, nx: 10.0, nz: 7.0, x1: pool.x, z0: pool.z0, z1: pool.z1 }, { z: 14.6, nx: 7.0, nz: 5.0, x1: plunge.x, z0: plunge.z0, z1: plunge.z1 }]
let sheet = (y: float, yaw: float): Scene.t => Kit.stains(Asset.texture("pool-water.png"), sheets |> List.concatMap((e) =>
  List.range(e.nx) |> List.concatMap((i) => List.range(e.nz) |> List.map((k) => Kit.laid(ripple * (i - (e.nx - 1.0) / 2.0), y, e.z + ripple * (k - (e.nz - 1.0) / 2.0), ripple, ripple, yaw)))))
let lower = sheet(water, 0.0)
let higher = sheet(water + 0.004, Math.pi / 2.0)
let shine: Scene.t = Scene.quad() |> Scene.reflection(c(0.60, 0.88, 1.0), 0.05) |> Scene.instanced([
  Kit.laid(0.0, water + 0.008, (pool.z0 + pool.z1) / 2.0, 2.0 * pool.x, pool.z1 - pool.z0, 0.0), Kit.laid(0.0, water + 0.008, (plunge.z0 + plunge.z1) / 2.0, 2.0 * plunge.x, plunge.z1 - plunge.z0, 0.0)])
// How far a sheet has slid: under half a ripple either way.
let slid = (speed: float, tts: float): float => Math.mod(speed * tts, ripple) - ripple / 2.0
// A child's float, going up and down the far aisle by itself: `ring` round, `fat` through.
let tubeSize = { ring: 0.36, fat: 0.13 }
let tube: Model.t = Model.fromScene(Cars.loft(List.range(25.0) |> List.map((i) =>
  let a = 2.0 * Math.pi * i / 24.0 in
  List.range(10.0) |> List.map((k) => let b = 2.0 * Math.pi * k / 10.0 in
    let r = tubeSize.ring + tubeSize.fat * Math.cos(b) in v(r * Math.sin(a), tubeSize.fat * Math.sin(b), r * Math.cos(a))))) |> Scene.lit(c(0.90, 0.62, 0.12)))
let tubeAt = (tts: float): (float, float) => (6.4 * Math.sin(0.05 * tts + 0.6), 4.1 + 0.45 * Math.sin(0.13 * tts))
let moving = (tts: float): Scene.t =>
  let (x, z) = tubeAt(tts) in
  Scene.group([lower |> Scene.translate(v(slid(0.09, tts), 0.0, slid(0.05, tts))), higher |> Scene.translate(v(0.0 - slid(0.07, tts), 0.0, slid(0.08, tts))), shine,
    Scene.modelOf(tube) |> Scene.rotateY(Angle.radians(0.21 * tts)) |> Scene.translate(v(x, water + 0.05 + 0.015 * Math.sin(1.1 * tts), z))])
let solids: List<Parks.Turned> = List.flatten([
  yard, outer, upper, masses, partition, [deepLid, landing], ceilings, piers, decks, doorway, floors, [carpet], flights |> List.map(rampOf), under(sunward, 10.0), under(down, 5.0),
  // Wells you can walk on, and round the wide one, which you come up through.
  lids |> List.filter((b) => b != lidOver(wide)), brim, roofRail |> List.map((r) => r.solid), loungers |> List.map((l) => Parks.turned(l.x, l.z, top, top + 0.55, 0.7, 1.9, l.yaw)), shades |> List.map((e) => let (x, z) = e in box(x, top, z, 0.12, 2.0, 0.12)),
  // The rails and the lamp in the water; the bench; the bed.
  handrails, [lampBox], [box(-1.42, 0.0, -15.0, 0.42, 0.47, 2.6), box(0.95, bottom, 21.1, 1.6, 0.6, 2.1), box(-0.24, bottom, 21.92, 0.44, 0.9, 0.40)]])
// All are under its roof: island.mjs keeps them off the grass.
let indoors = 4.0
let lights: List<Kit.Lamp> = [
  { x: 8.6, y: 4.7, z: -2.0, r: 0.92, g: 0.98, b: 1.0, intensity: 2.4, range: 17.0 },
  { x: -8.6, y: 4.7, z: 6.4, r: 0.92, g: 0.98, b: 1.0, intensity: 2.2, range: 24.0 },
  { x: 0.0, y: 3.4, z: 14.0, r: 0.45, g: 0.95, b: 0.95, intensity: 1.0, range: 16.0 },
  { x: -0.3, y: 1.1, z: 20.6, r: 1.0, g: 0.76, b: 0.46, intensity: 4.5, range: 2.6 },
]
// Only what you're near enough to see by, since walls stop no light: before the
// door, its lamp; past it, one more over the water; up on the roof, the daylight.
let live = (_: float, eye: Vec3.t): List<Kit.Lamp> =>
  let up = Math.clamp(0.0, 1.0, (Vec3.y(eye) - 6.2) / 1.6) in
  let before = Math.clamp(0.0, 1.0, (-9.0 - Vec3.z(eye)) / 3.0) in
  [{ x: 0.0, y: 2.4, z: -19.2, r: 1.0, g: 0.94, b: 0.80, intensity: 1.5 * before, range: 20.0 }, { x: 4.6, y: 5.0, z: -8.0, r: 0.92, g: 0.98, b: 1.0, intensity: 1.6 * (1.0 - before) * (1.0 - up), range: 20.0 },
    { x: wide.x, y: 8.8, z: wide.z, r: 0.55, g: 0.80, b: 1.0, intensity: 1.5 * up, range: 24.0 }]
    |> List.filter((l) => l.intensity > 0.0)
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: live, view: (0.0, -22.6, 0.0, 0.08) }
