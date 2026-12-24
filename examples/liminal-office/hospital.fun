// A hospital at night, staffed and empty. The board in the waiting room is up
// to 26, and 26 is the only ticket left. Follow the green line and room 26 is
// ready: the bed turned down, twelve visitors' chairs drawn up round it, and
// the monitor already beating. Follow the yellow and one cot is your size.
// The red goes to the theatre, where the gallery is full. The way out under it
// has been bricked up.
//
// One site (kit.fun): what stands still is one model; the monitor's trace and a
// mobile move.
// hospital.mjs makes its signs.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 42.0, d: 56.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.hospital)

// ---- Plan ------------------------------------------------------------------------------------------------

let half = 11.0
let front = -12.0
let back = 27.6
let tall = 3.0
let roof = 4.0
let thick = 0.3
let hallway = { x: 1.5, z0: -3.0, z1: 15.0 }
let nursery = { x0: 1.7, x1: 9.4, z0: 0.6, z1: 7.4 }
let ward = { x0: -9.4, x1: -1.7, z0: 4.4, z1: 11.6 }
let theatre = { x: 7.4, z0: 15.2, z1: 24.4, h: 6.6 }
let gallery = { y: 2.7, step: 0.4 }
let sill = 0.55
let door = { x: 1.4, h: 2.4 }
let doorway = 0.62
let open = (at: float): Kit.Gap => { a: at - doorway, b: at + doorway, sill: 0.0, head: 2.2 }
let wardDoor = 10.4
let nurseryDoor = 6.6
let cotWindow: Kit.Gap = { a: 1.4, b: 5.4, sill: 0.95, head: 2.2 }
let outer = Kit.shell(door.x, door.h, half, front, back, thick, roof)
// The way out goes under the gallery, as far as the back wall.
let wayOut = { x: 0.7, h: 2.3 }
let walls = List.flatten([
  Kit.alongX(-3.1, 0.0 - half, half, tall, [{ a: 0.0 - hallway.x, b: hallway.x, sill: 0.0, head: 2.6 }]),
  Kit.alongZ(hallway.x + 0.1, hallway.z0, hallway.z1, tall, [cotWindow, open(nurseryDoor)]),
  Kit.alongZ(0.0 - hallway.x - 0.1, hallway.z0, hallway.z1, tall, [open(wardDoor)]),
  Kit.alongX(nursery.z0 - 0.1, nursery.x0, nursery.x1, tall, []), Kit.alongX(nursery.z1 + 0.1, nursery.x0, nursery.x1, tall, []), Kit.alongZ(nursery.x1 + 0.1, nursery.z0 - 0.2, nursery.z1 + 0.2, tall, []),
  Kit.alongX(ward.z0 - 0.1, ward.x0, ward.x1, tall, []), Kit.alongX(ward.z1 + 0.1, ward.x0, ward.x1, tall, []), Kit.alongZ(ward.x0 - 0.1, ward.z0 - 0.2, ward.z1 + 0.2, tall, []),
  Kit.alongX(theatre.z0 - 0.1, 0.0 - theatre.x - 0.2, theatre.x + 0.2, theatre.h, [{ a: -1.1, b: 1.1, sill: 0.0, head: 2.3 }]),
  sides |> List.map((s) => box(s * (theatre.x + 0.2 + half) / 2.0, 0.0, theatre.z0 - 0.1, half - theatre.x - 0.2, roof, 0.2)),
  sides |> List.map((s) => box(s * (theatre.x + 0.1), 0.0, (theatre.z0 + back) / 2.0, 0.2, theatre.h, back - theatre.z0)),
  // Under the gallery's glass, and either side of the way out beneath it.
  Kit.alongX(theatre.z1 + 0.1, 0.0 - theatre.x, theatre.x, gallery.y + sill, [{ a: 0.0 - wayOut.x, b: wayOut.x, sill: 0.0, head: wayOut.h }]),
  sides |> List.map((s) => box(s * (wayOut.x + 0.1), 0.0, (theatre.z1 + back) / 2.0 + 0.1, 0.2, gallery.y - 0.2, back - theatre.z1 - 0.2))])
let galleryFloor = box(0.0, gallery.y - 0.2, (theatre.z1 + back) / 2.0 + 0.1, 2.0 * theatre.x, 0.2, back - theatre.z1 - 0.2)
let lids = [box(0.0, tall, (front + theatre.z0) / 2.0 - 0.1, 2.0 * half, roof - tall, theatre.z0 - front - 0.2)]
// Over the low roof: the theatre's own, its back, and what faces the rest.
let lofty = [box(0.0, theatre.h, (theatre.z0 + back) / 2.0, 2.0 * theatre.x + 0.6, 0.3, back - theatre.z0 + 0.6), box(0.0, roof, back + 0.15, 2.0 * theatre.x + 0.4, theatre.h - roof, 0.3),
  box(0.0, roof, theatre.z0 - 0.25, 2.0 * theatre.x + 0.6, theatre.h - roof, 0.1), ..sides |> List.map((s) => box(s * (theatre.x + 0.25), roof, (theatre.z0 + back) / 2.0, 0.1, theatre.h - roof, back - theatre.z0 + 0.4))]
let shoulders = sides |> List.map((s) => box(s * (theatre.x + 0.2 + half) / 2.0, roof - 0.3, (theatre.z0 + back) / 2.0, half - theatre.x - 0.2, 0.3, back - theatre.z0))
// Doors nobody will open: each side's at z, with a dark window.
let shut = [(1.0, -1.2), (1.0, 9.6), (1.0, 12.8), (-1.0, -1.2), (-1.0, 2.0), (-1.0, 13.4)]
// What's left of a side's wall between its doors, shut and open.
let bumpers = (s: float): List<(float, float)> =>
  let doors = List.append([if s > 0.0 then nurseryDoor else wardDoor], shut |> List.filter((e) => let (side, _) = e in side == s) |> List.map((e) => let (_, z) = e in z)) |> List.sortBy((z) => z) in
  Rounds.pairs(List.flatten([[hallway.z0 - 0.5], doors, [hallway.z1 + 0.6]])) |> List.map((e) => let (a, b) = e in (a + 0.6, b - 0.6)) |> List.filter((e) => let (a, b) = e in b > a)
let shellScene: Scene.t = Scene.group([
  Kit.clad(Finishes.precast, c(0.60, 0.58, 0.53), List.append(outer, lofty)),
  Kit.painted(c(0.56, 0.60, 0.56), walls), Kit.skinned(Finishes.tiles.texture, 2.4, c(0.82, 0.84, 0.80), lids), Kit.painted(grey(0.58), [galleryFloor, box(0.0, gallery.y, (26.0 + back) / 2.0, 2.0 * theatre.x, gallery.step, back - 26.0)]), Kit.concrete(grey(0.40), shoulders),
  Kit.clad(Finishes.tiles, c(0.50, 0.54, 0.52), [box(0.0, 0.0, (front + back) / 2.0, 2.0 * half, floor, back - front)]),
  // A band to bump a trolley against, all along the hallway.
  Kit.painted(c(0.20, 0.36, 0.36), sides |> List.concatMap((s) => bumpers(s) |> List.map((e) => let (a, b) = e in box(s * (hallway.x - 0.03), 0.78, (a + b) / 2.0, 0.06, 0.14, b - a))))])

// Lines on the floor to follow, each to its room.
let lineAt = (x: float, z0: float, z1: float): Parks.Turned => box(x, floor, (z0 + z1) / 2.0, 0.09, 0.004, z1 - z0)
let turnTo = (x: float, z: float, to: float): Parks.Turned => box((x + to) / 2.0, floor, z, Math.abs(to - x) + 0.09, 0.004, 0.09)
let linesScene: Scene.t = Scene.group([
  Kit.painted(c(0.62, 0.08, 0.06), [lineAt(0.0, -11.0, 20.0 - 1.9)]),
  Kit.painted(c(0.10, 0.42, 0.16), [lineAt(-0.16, -11.0, wardDoor), turnTo(-0.16, wardDoor, -3.0)]),
  Kit.painted(c(0.70, 0.52, 0.06), [lineAt(0.16, -11.0, nurseryDoor), turnTo(0.16, nurseryDoor, 3.0)])])

// ---- The waiting room ------------------------------------------------------------------------------------

let pitch = 0.62
let rows = [-10.2, -8.0, -5.8]
let blocks = sides |> List.map((s) => s * 5.0)
let seats = blocks |> List.concatMap((x) => rows |> List.concatMap((z) => List.range(8.0) |> List.map((k) => (x + (k - 3.5) * pitch, z)))) |> List.indexedMap((k, e) => let (x, z) = e in (k, x, z))
let seatSolids = blocks |> List.concatMap((x) => rows |> List.map((z) => box(x, 0.0, z, 8.0 * pitch, 0.86, 0.56)))
// A moulded chair at the middle, facing north.
let chair = [box(0.0, 0.42, 0.02, 0.46, 0.04, 0.44), Parks.beam(v(0.0, 0.45, -0.18), v(0.0, 0.86, -0.27), 0.44, 0.03)]
let legs = [box(-0.2, 0.0, 0.18, 0.03, 0.42, 0.03), box(0.2, 0.0, 0.18, 0.03, 0.42, 0.03), box(-0.2, 0.0, -0.18, 0.03, 0.42, 0.03), box(0.2, 0.0, -0.18, 0.03, 0.42, 0.03)]
let ticketAt = { x: -2.2, z: -11.0 }
let desk = box(7.2, 0.0, -4.5, 5.0, 1.08, 0.7)
let waitScene: Scene.t = Scene.group([
  Kit.painted(c(0.16, 0.30, 0.34), seats |> List.concatMap((e) => let (_, x, z) = e in chair |> List.map((b) => Kit.shift(x, floor, z, b)))),
  Kit.steel(grey(0.5), blocks |> List.concatMap((x) => rows |> List.concatMap((z) => [box(x, 0.41, z, 8.0 * pitch, 0.05, 0.05), ..sides |> List.concatMap((s) => [box(x + 1.9 * s, 0.0, z, 0.05, 0.42, 0.05), box(x + 1.9 * s, floor, z, 0.05, 0.03, 0.46)])]))),
  // Every seat but one has a spent ticket on it.
  Kit.painted(c(0.86, 0.84, 0.74), seats |> List.filter((e) => let (k, _, _) = e in k != 21.0) |> List.map((e) => let (k, x, z) = e in Parks.turned(x + 0.16 * (noise(3.0 * k) - 0.5), z + 0.04, floor + 0.462, floor + 0.466, 0.055, 0.09, 6.0 * noise(5.0 * k)))),
  // The desk, its glass and its bell; the machine the tickets came out of, one still in it.
  Kit.painted(c(0.40, 0.32, 0.22), [desk]), Kit.painted(grey(0.60), [box(desk.x, 1.08, desk.z, 5.1, 0.05, 0.8)]), Kit.steel(c(0.62, 0.52, 0.22), [box(6.2, 1.13, desk.z - 0.2, 0.09, 0.06, 0.09)]),
  Kit.painted(c(0.64, 0.10, 0.08), [box(ticketAt.x, 0.0, ticketAt.z, 0.06, 1.05, 0.06), box(ticketAt.x, 1.05, ticketAt.z, 0.24, 0.30, 0.20)]),
  Kit.painted(c(0.92, 0.90, 0.80), [Parks.beam(v(ticketAt.x, 1.13, ticketAt.z + 0.10), v(ticketAt.x, 1.05, ticketAt.z + 0.19), 0.06, 0.004)]),
  Kit.painted(grey(0.06), [box(0.0, 2.28, -3.26, 2.0, 0.56, 0.12)]), Kit.picture(Asset.texture("hos-next.png"), 0.0, 2.56, -3.33, 1.9, 0.48),
  Kit.glowing(c(0.80, 0.94, 0.94), [-8.0, -2.7, 2.7, 8.0] |> List.concatMap((x) => [-9.6, -6.2] |> List.map((z) => box(x, tall - 0.03, z, 1.2, 0.03, 0.6))))])

// ---- The hallway -----------------------------------------------------------------------------------------------

let doorsOf = (f: (float, float) => List<Parks.Turned>): List<Parks.Turned> => shut |> List.concatMap((e) => let (s, z) = e in f(s, z))
// A trolley bed at the middle, its head north: `sheeted`, or bare.
let trolleyFrame = [box(0.0, 0.62, 0.0, 0.74, 0.07, 1.98), box(0.0, 0.70, 0.99, 0.70, 0.30, 0.03), ..sides |> List.concatMap((s) => [box(0.38 * s, 0.86, 0.0, 0.025, 0.025, 1.3), box(0.38 * s, 0.66, 0.5, 0.025, 0.2, 0.025), box(0.38 * s, 0.66, -0.5, 0.025, 0.2, 0.025),
  box(0.30 * s, 0.10, 0.8, 0.04, 0.54, 0.04), box(0.30 * s, 0.10, -0.8, 0.04, 0.54, 0.04)])]
let trolleyWheels = sides |> List.concatMap((s) => sides |> List.map((t) => box(0.30 * s, floor, 0.8 * t, 0.05, 0.11, 0.11)))
let trolleys = [{ x: 1.08, z: -0.2 }, { x: -1.08, z: 6.4 }]
let on = (t, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => Kit.shift(t.x, 0.0, t.z, b))
let panels = List.range(6.0) |> List.map((k) => (k != 3.0, box(0.0, tall - 0.03, -1.4 + 3.0 * k, 0.6, 0.03, 1.2)))
let hallwayScene: Scene.t = Scene.group([
  Kit.painted(c(0.30, 0.38, 0.36), doorsOf((s, z) => [box(s * (hallway.x - 0.01), floor, z, 0.05, 2.12, 0.98)])),
  Kit.painted(grey(0.16), doorsOf((s, z) => [box(s * (hallway.x - 0.01), floor, z - 0.53, 0.07, 2.2, 0.07), box(s * (hallway.x - 0.01), floor, z + 0.53, 0.07, 2.2, 0.07), box(s * (hallway.x - 0.01), floor + 2.13, z, 0.07, 0.07, 1.0)])),
  Kit.painted(grey(0.03), doorsOf((s, z) => [box(s * (hallway.x - 0.03), 1.35, z + 0.18, 0.04, 0.5, 0.26)])), Kit.steel(grey(0.6), doorsOf((s, z) => [box(s * (hallway.x - 0.06), 1.02, z - 0.38, 0.05, 0.03, 0.14)])),
  Kit.steel(grey(0.56), trolleys |> List.concatMap((t) => on(t, trolleyFrame))), Kit.painted(grey(0.05), trolleys |> List.concatMap((t) => on(t, trolleyWheels))),
  Kit.painted(c(0.72, 0.76, 0.74), trolleys |> List.concatMap((t) => on(t, [box(0.0, 0.69, 0.0, 0.68, 0.10, 1.9), box(0.0, 0.79, 0.68, 0.50, 0.09, 0.34)]))),
  Kit.glowing(c(0.80, 0.94, 0.92), Kit.flagged(true, panels)), Kit.painted(grey(0.34), Kit.flagged(false, panels)),
  Kit.pictureAt(90deg, Asset.texture("hos-26.png"), 0.0 - hallway.x + 0.015, 1.75, wardDoor - 0.95, 0.42, 0.28)])

// ---- Room 26 -----------------------------------------------------------------------------------------------------

let bed = { x: -5.6, z: 9.6 }
// Twelve chairs, as near as they'll go, all turned to it.
let visitors = [(-1.25, 0.9), (-1.30, 0.2), (-1.30, -0.5), (-1.15, -1.25), (-0.65, -1.85), (0.0, -2.0), (0.65, -1.85), (1.15, -1.25), (1.30, -0.5), (1.30, 0.2), (1.9, -1.35), (-1.9, -1.35)]
  |> List.map((e) => let (x, z) = e in { x: bed.x + x, z: bed.z + z, yaw: Math.atan2(0.0 - x, 0.45 - z) })
let seated = (bs: List<Parks.Turned>): List<Parks.Turned> => visitors |> List.concatMap((p) => bs |> List.map((b) => Rounds.set(p.yaw, 0.0, b) |> Kit.shift(p.x, floor, p.z)))
let monitor = { x: -4.5, y: 1.32, z: 11.05, w: 0.52, h: 0.36 }
let wardScene: Scene.t = Scene.group([
  Kit.steel(grey(0.6), on(bed, trolleyFrame)), Kit.painted(grey(0.05), on(bed, trolleyWheels)),
  Kit.painted(c(0.88, 0.90, 0.88), on(bed, [box(0.0, 0.69, 0.0, 0.72, 0.14, 1.94), box(0.0, 0.83, 0.70, 0.54, 0.11, 0.36)])),
  // The blanket, folded back from one corner.
  Kit.painted(c(0.36, 0.56, 0.62), on(bed, [box(0.0, 0.70, -0.42, 0.76, 0.16, 1.06), box(-0.19, 0.70, 0.24, 0.38, 0.16, 0.28)])), Kit.painted(c(0.90, 0.92, 0.90), on(bed, [Parks.turned(0.16, 0.12, 0.862, 0.90, 0.42, 0.14, 0.5)])),
  // A gown on it, folded; slippers beside it.
  Kit.painted(c(0.62, 0.72, 0.78), on(bed, [box(0.05, 0.86, -0.55, 0.36, 0.06, 0.28)])), Kit.painted(c(0.80, 0.78, 0.70), on(bed, [box(0.48, floor, 0.3, 0.095, 0.05, 0.27), box(0.60, floor, 0.3, 0.095, 0.05, 0.27)])),
  Kit.painted(c(0.50, 0.24, 0.14), seated(chair)), Kit.steel(grey(0.5), seated(legs)),
  // The monitor on its post, a drip, a table with flowers long dead.
  Kit.painted(grey(0.16), [box(monitor.x, monitor.y - monitor.h / 2.0 - 0.04, monitor.z + 0.11, monitor.w + 0.08, monitor.h + 0.08, 0.2)]), Kit.painted(c(0.01, 0.03, 0.025), [box(monitor.x, monitor.y - monitor.h / 2.0, monitor.z, monitor.w, monitor.h, 0.02)]),
  Kit.steel(grey(0.6), [box(monitor.x, 0.0, monitor.z + 0.12, 0.05, monitor.y - 0.2, 0.05), box(monitor.x, floor, monitor.z + 0.1, 0.5, 0.04, 0.4), box(-6.5, floor, 10.6, 0.04, 1.95, 0.04), box(-6.5, 1.95, 10.6, 0.34, 0.03, 0.03), box(-6.5, floor, 10.6, 0.44, 0.03, 0.44)]),
  Kit.painted(c(0.66, 0.74, 0.74), [box(-6.38, 1.62, 10.6, 0.13, 0.26, 0.05)]),
  Kit.painted(c(0.40, 0.32, 0.22), [box(-7.6, floor, 11.2, 0.6, 0.70, 0.5)]), Kit.painted(c(0.30, 0.42, 0.44), [box(-7.6, 0.74, 11.2, 0.12, 0.22, 0.12)]),
  Kit.painted(c(0.16, 0.11, 0.05), List.range(7.0) |> List.map((k) => Kit.bar(0.012, v(-7.6, 0.94, 11.2), v(-7.6 + 0.24 * Math.sin(0.9 * k), 1.22 + 0.06 * noise(k), 11.2 + 0.20 * Math.cos(0.9 * k))))),
  Kit.glowing(c(0.86, 0.96, 0.92), [box(bed.x, tall - 0.03, 8.4, 1.2, 0.03, 0.6)])])
// Its trace: a beat a second, drawn across.
let beatAt = (t: float): float => let p = Math.mod(t, 1.0) in
  if p < 0.08 then 0.10 else if p < 0.13 then 0.95 else if p < 0.18 then -0.38 else if p > 0.34 && p < 0.46 then 0.20 else 0.0
let sweep = 2.0
let dots = 26.0
let traceAt = (tts: float): List<Parks.Turned> => List.range(dots) |> List.map((k) =>
  let t = tts - 0.05 * k in
  let u = Math.mod(t, sweep) / sweep in
  let (y0, y1) = (beatAt(t - 0.05), beatAt(t)) in
  let (lo, hi) = (Math.min(y0, y1), Math.max(y0, y1)) in
  box(monitor.x + monitor.w * (0.46 - 0.92 * u), monitor.y - 0.02 + 0.13 * lo, monitor.z - 0.014, 0.011, 0.012 + 0.13 * (hi - lo), 0.004))

// Each step of a sweep, ready made.
let steps = 40.0
let traces: List<Model.t> = List.range(steps) |> List.map((k) => Model.fromScene(Kit.glowing(c(0.10, 1.0, 0.45), traceAt(sweep * k / steps))))

// ---- The nursery ---------------------------------------------------------------------------------------------------

type Cot = { x: float, z: float, long: float, wide: float, yours: bool }
let cots: List<Cot> = List.append(
  [3.2, 4.7, 6.2, 7.7] |> List.concatMap((x) => [2.0, 3.8] |> List.map((z): Cot => { x: x, z: z, long: 0.80, wide: 0.44, yours: false })) |> List.filter((e) => not (e.x > 5.5 && e.z > 3.0)),
  [{ x: 7.0, z: 5.2, long: 2.10, wide: 1.10, yours: true }])
// A clear tub on a trolley; yours is lower, and the size of a bed.
type Parts = { frame: List<Parks.Turned>, tub: List<Parks.Turned>, sheet: List<Parks.Turned>, cover: List<Parks.Turned> }
let cotOf = (e: Cot): Parts =>
  let k = e.long / 0.80 in
  let y = if e.yours then 0.46 else 0.78 in
  let at = (x: float, y0: float, z: float, w: float, h: float, d: float): Parks.Turned => box(e.x + x, y0, e.z + z, w, h, d) in
  let (w, l, rim) = (e.wide, e.long, 0.24 * Math.min(k, 1.6)) in
  { frame: List.append(sides |> List.concatMap((s) => sides |> List.map((t) => at(s * (l / 2.0 - 0.04), floor, t * (w / 2.0 - 0.04), 0.03, y - floor, 0.03))), [at(0.0, y - 0.04, 0.0, l, 0.04, w), at(0.0, 0.22, 0.0, l - 0.06, 0.02, w - 0.06)]),
    tub: List.append(sides |> List.map((s) => at(s * l / 2.0, y, 0.0, 0.015, rim, w)), sides |> List.map((t) => at(0.0, y, t * w / 2.0, l, rim, 0.015))),
    sheet: [at(0.0, y, 0.0, l - 0.05, 0.07 * k, w - 0.05), at(0.0 - 0.36 * l, y + 0.07 * k, 0.0, 0.16 * l, 0.03 * k, 0.6 * w)],
    cover: if e.yours then [at(0.18 * l, y + 0.07 * k, 0.0, 0.56 * l, 0.05, w - 0.06), at(-0.12 * l, y + 0.07 * k + 0.05, 0.12, 0.14 * l, 0.04, w - 0.3)] else [at(0.14 * l, y + 0.07 * k, 0.0, 0.62 * l, 0.03, w - 0.06)] }
let parts = cots |> List.map(cotOf)
let mine = cots |> List.filter((e) => e.yours)
let nurseryScene: Scene.t = Scene.group([
  Kit.steel(grey(0.64), parts |> List.concatMap((p) => p.frame)), Kit.painted(c(0.62, 0.76, 0.78), parts |> List.concatMap((p) => p.tub)),
  Kit.painted(c(0.90, 0.90, 0.86), parts |> List.concatMap((p) => p.sheet)), Kit.painted(c(0.86, 0.60, 0.62), parts |> List.concatMap((p) => p.cover)),
  // A card on the end of each, to the door; only yours is filled in.
  Kit.painted(c(0.90, 0.88, 0.80), cots |> List.map((e) => box(e.x - e.long / 2.0 - 0.02, if e.yours then 0.50 else 0.80, e.z, 0.012, if e.yours then 0.26 else 0.10, if e.yours then 0.56 else 0.20))),
  Scene.group(mine |> List.map((e) => Kit.pictureAt(-90deg, Asset.texture("hos-you.png"), e.x - e.long / 2.0 - 0.032, 0.63, e.z, 0.52, 0.24))),
  Kit.painted(grey(0.20), [box(hallway.x + 0.1, cotWindow.sill - 0.04, 3.4, 0.30, 0.05, 4.1)]),
  Kit.steel(grey(0.6), mine |> List.map((e) => box(e.x - 0.5, 1.9, e.z, 0.02, tall - 1.9, 0.02))),
  Kit.glowing(c(1.0, 0.86, 0.72), [box(4.0, tall - 0.03, 2.8, 0.6, 0.03, 0.6), box(7.0, tall - 0.03, 2.8, 0.6, 0.03, 0.6)])])
// The mobile over yours, turning.
let mobile: Model.t = Model.fromScene(Scene.group([
  Kit.steel(grey(0.7), [Kit.bar(0.012, v(-0.34, 0.0, 0.0), v(0.34, 0.0, 0.0)), Kit.bar(0.012, v(0.0, 0.0, -0.34), v(0.0, 0.0, 0.34)), ..Rounds.around(4.0) |> List.map((a) => box(0.33 * Math.sin(a), -0.26, 0.33 * Math.cos(a), 0.006, 0.26, 0.006))]),
  Kit.painted(c(0.92, 0.78, 0.26), Rounds.around(4.0) |> List.map((a) => Parks.turned(0.33 * Math.sin(a), 0.33 * Math.cos(a), -0.36, -0.26, 0.11, 0.03, a)))]))

// ---- The theatre -------------------------------------------------------------------------------------------------------

let table = { x: 0.0, z: 20.0 }
let lampAt = { x: 0.0, y: 2.75, z: 20.0, r: 0.62 }
// The gallery's front row, hands on the rail; the row behind, stood on a step. All face the table.
let watcher = (pose: Scene.t, x: float, y: float, z: float): Mannequins.Placed => { pose: pose, tall: 1.8, x: x, y: y, z: z, yaw: Math.atan2(table.x - x, table.z - z) }
let watching: List<Mannequins.Placed> = List.append(List.range(8.0) |> List.map((k) => watcher(Mannequins.leaning, -4.9 + 1.4 * k, gallery.y, 25.35)),
  List.range(7.0) |> List.map((k) => watcher(Mannequins.standing, -4.2 + 1.4 * k, gallery.y + gallery.step, 26.4)))
let trolley = box(1.35, 0.0, 19.6, 0.5, 0.92, 0.9)
let cells = [(0.0, 0.0), ..Rounds.around(7.0) |> List.map((a) => (0.38 * Math.sin(a), 0.38 * Math.cos(a)))]
let theatreScene: Scene.t = Scene.group([
  Kit.clad(Finishes.tiles, c(0.24, 0.42, 0.38), List.append(sides |> List.map((s) => box(s * (theatre.x - 0.01), 0.0, (theatre.z0 + theatre.z1) / 2.0, 0.04, 2.5, theatre.z1 - theatre.z0)),
    sides |> List.concatMap((s) => [box(s * (theatre.x + wayOut.x) / 2.0, 0.0, theatre.z1 - 0.01, theatre.x - wayOut.x, 2.5, 0.04), box(s * (theatre.x + 1.1) / 2.0, 0.0, theatre.z0 + 0.01, theatre.x - 1.1, 2.5, 0.04)]))),
  // The table, its straps undone.
  Kit.steel(grey(0.6), [box(table.x, 0.0, table.z, 0.5, 0.10, 0.7), box(table.x, 0.10, table.z, 0.26, 0.72, 0.34), box(table.x, 0.80, table.z, 0.56, 0.07, 1.95), box(0.62, 0.84, 20.35, 0.7, 0.04, 0.16), box(-0.62, 0.84, 20.35, 0.7, 0.04, 0.16)]),
  Kit.painted(c(0.10, 0.12, 0.12), [box(table.x, 0.87, table.z, 0.54, 0.08, 1.92), box(0.62, 0.88, 20.35, 0.68, 0.04, 0.14), box(-0.62, 0.88, 20.35, 0.68, 0.04, 0.14)]),
  Kit.painted(c(0.44, 0.30, 0.16), [Parks.beam(v(0.28, 0.93, 19.6), v(0.44, 0.42, 19.62), 0.06, 0.01), Parks.beam(v(-0.28, 0.93, 19.6), v(-0.46, 0.44, 19.56), 0.06, 0.01), Parks.beam(v(0.96, 0.92, 20.35), v(1.06, 0.60, 20.35), 0.05, 0.01), Parks.beam(v(-0.96, 0.92, 20.35), v(-1.06, 0.60, 20.35), 0.05, 0.01)]),
  // The lamp, and a trolley laid out for whoever it is.
  Kit.covered(Rounds.turned(16.0, [(0.30, 0.16), (lampAt.r, 0.05), (lampAt.r, 0.0)] |> List.reverse), Kit.paintTexture, 3.0, c(0.66, 0.68, 0.66), [box(lampAt.x, lampAt.y - 0.5, lampAt.z, 1.0, 1.0, 1.0)]),
  Kit.steel(grey(0.5), [box(lampAt.x, lampAt.y + 0.15, lampAt.z, 0.07, 1.6, 0.07), box(lampAt.x + 0.8, lampAt.y + 1.7, lampAt.z, 1.7, 0.07, 0.07), box(lampAt.x + 1.6, lampAt.y + 1.7, lampAt.z, 0.09, theatre.h - lampAt.y - 1.7, 0.09)]),
  Kit.glowing(c(1.0, 0.98, 0.90), cells |> List.map((e) => let (x, z) = e in box(lampAt.x + x, lampAt.y - 0.02, lampAt.z + z, 0.18, 0.02, 0.18))),
  Kit.steel(grey(0.6), [box(trolley.x, 0.88, trolley.z, 0.5, 0.03, 0.9), box(trolley.x, 0.40, trolley.z, 0.5, 0.03, 0.9), ..sides |> List.concatMap((s) => sides |> List.map((t) => box(trolley.x + 0.23 * s, 0.0, trolley.z + 0.43 * t, 0.03, 0.9, 0.03)))]),
  Kit.painted(c(0.16, 0.40, 0.36), [box(trolley.x, 0.912, trolley.z, 0.44, 0.006, 0.84)]), Kit.steel(grey(0.8), List.range(9.0) |> List.map((k) => box(trolley.x + 0.02 * (noise(k) - 0.5), 0.92, trolley.z - 0.36 + 0.09 * k, 0.16 + 0.12 * noise(7.0 * k), 0.012, 0.018))),
  // Bricks where the back door was.
  Kit.clad(Finishes.splitface, c(0.46, 0.22, 0.15), [box(0.0, 0.0, back - 0.03, 2.0 * wayOut.x, gallery.y - 0.2, 0.06)]),
  // The gallery: its rail and its faces.
  Kit.steel(grey(0.4), [box(0.0, gallery.y + 1.08, 24.92, 2.0 * theatre.x, 0.05, 0.05)]),
  Scene.group(watching |> List.map(Mannequins.place)),
  Kit.steel(grey(0.12), List.range(6.0) |> List.map((k) => box(-7.35 + 2.94 * k, gallery.y + sill, theatre.z1 + 0.1, 0.08, theatre.h - gallery.y - sill, 0.12))),
  Kit.painted(grey(0.06), [box(0.0, wayOut.h + 0.02, theatre.z1 - 0.05, 0.9, 0.34, 0.08)]), Kit.picture(Asset.texture("hos-exit.png"), 0.0, wayOut.h + 0.19, theatre.z1 - 0.10, 0.84, 0.28)])

// ---- Outside ---------------------------------------------------------------------------------------------------------------

let canopy = { x: 7.0, z0: -20.6, h: 3.7 }
let shelter = box(0.0, canopy.h, (canopy.z0 + front) / 2.0 - 0.15, 2.0 * canopy.x, 0.7, front - canopy.z0 - 0.3)
let posts = sides |> List.map((s) => box(s * (canopy.x - 0.4), 0.0, canopy.z0 + 0.5, 0.42, canopy.h, 0.42))
// An ambulance, backed up to the doors, its own doors open and nobody in it.
let van = { x: 4.3, z: -17.4 }
let vanBody = [box(van.x, 0.42, van.z + 0.55, 2.16, 0.16, 3.9), box(van.x, 2.58, van.z + 0.55, 2.16, 0.10, 3.9), box(van.x, 0.58, van.z - 1.36, 2.16, 2.0, 0.08), ..sides |> List.map((s) => box(van.x + 1.05 * s, 0.58, van.z + 0.55, 0.06, 2.0, 3.9))]
let vanCab = [box(van.x, 0.42, van.z - 2.0, 2.02, 0.95, 1.2), box(van.x, 0.42, van.z - 3.0, 1.94, 0.68, 0.9), Parks.beam(v(van.x, 1.34, van.z - 2.62), v(van.x, 2.12, van.z - 2.05), 1.86, 0.05), box(van.x, 2.10, van.z - 1.72, 1.94, 0.06, 0.72)]
let vanDoors = sides |> List.map((s) => Parks.turned(van.x + 1.36 * s, van.z + 2.92, 0.58, 2.56, 0.05, 1.02, s * 0.62))
let vanWheels = sides |> List.concatMap((s) => [van.z - 2.5, van.z + 1.3] |> List.map((z) => Parks.beam(v(van.x + 0.80 * s, 0.38, z), v(van.x + 1.06 * s, 0.38, z), 0.74, 0.74)))
let stretcher = { x: 4.3, z: -13.7 }
let outScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.62), [shelter, ..posts]),
  Kit.painted(grey(0.05), [box(0.0, canopy.h + 0.7, canopy.z0 + 0.3, 7.6, 1.3, 0.22)]), Kit.picture(Asset.texture("hos-sign.png"), 0.0, canopy.h + 1.35, canopy.z0 + 0.18, 7.4, 1.16),
  Kit.painted(c(0.40, 0.05, 0.04), [box(0.0, canopy.h + 0.10, canopy.z0 - 0.05, 5.0, 0.5, 0.10)]), Kit.picture(Asset.texture("hos-emergency.png"), 0.0, canopy.h + 0.35, canopy.z0 - 0.11, 4.9, 0.46),
  Kit.glowing(c(1.0, 0.97, 0.88), [-3.6, 0.0, 3.6] |> List.concatMap((x) => [-18.4, -14.6] |> List.map((z) => box(x, canopy.h - 0.03, z, 1.1, 0.03, 0.5)))),
  // Doors slid open either side, their frames.
  Kit.steel(grey(0.36), Kit.doorframe(door.x, door.h, front - 0.15, 0.36)),
  Kit.painted(c(0.80, 0.80, 0.76), List.append(vanBody, vanCab)), Kit.painted(c(0.60, 0.08, 0.05), sides |> List.map((s) => box(van.x + 1.085 * s, 1.1, van.z + 0.55, 0.012, 0.22, 3.9))),
  Kit.painted(c(0.76, 0.76, 0.72), vanDoors), Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, grey(0.07), vanWheels),
  Kit.painted(c(0.52, 0.62, 0.60), [box(van.x - 0.72, 0.58, van.z + 0.4, 0.5, 0.42, 2.6), box(van.x + 0.80, 0.58, van.z + 0.2, 0.40, 1.5, 1.6)]), Kit.glowing(c(0.90, 1.0, 0.98), [box(van.x, 2.55, van.z + 0.5, 0.4, 0.03, 1.8)]),
  Kit.glowing(c(0.85, 0.05, 0.03), sides |> List.map((s) => box(van.x + 0.8 * s, 2.68, van.z - 1.1, 0.34, 0.16, 0.22))),
  Kit.steel(grey(0.6), on(stretcher, trolleyFrame)), Kit.painted(grey(0.05), on(stretcher, trolleyWheels)), Kit.painted(c(0.74, 0.40, 0.10), on(stretcher, [box(0.0, 0.69, 0.0, 0.66, 0.09, 1.86)])),
  // What stands on the roof.
  Kit.steel(grey(0.42), [box(-6.0, roof, 4.0, 2.4, 1.2, 1.8), box(5.4, roof, 9.0, 1.6, 0.9, 1.6)]),
  Kit.painted(grey(0.05), [box(8.6, 1.0, front - 0.33, 1.6, 1.6, 0.08)]), Kit.picture(Asset.texture("hos-h.png"), 8.6, 1.8, front - 0.39, 1.5, 1.5)])

// ---- What's on the walls ---------------------------------------------------------------------------------

let fittings: Fittings.Parts = Fittings.all([
  Fittings.on(Fittings.facingWest(hallway.x), [Fittings.outlet(0.4, 0.35), Fittings.switch(7.5, 1.2), Fittings.extinguisher(8.2), Fittings.soap(11.2), Fittings.outlet(11.2, 0.35), Fittings.alarm(14.3)]),
  Fittings.on(Fittings.facingEast(0.0 - hallway.x), [Fittings.soap(-0.4), Fittings.outlet(-4.4, 0.35), Fittings.thermostat(-4.0), Fittings.panel(-8.0, 1.0, tall), Fittings.alarm(-11.6), Fittings.outlet(-12.0, 0.35)]),
  Fittings.vent(0.0, tall, 0.1, 0.6), Fittings.vent(0.0, tall, 6.1, 0.6), Fittings.vent(0.0, tall, 12.1, 0.6), Fittings.smoke(0.0, tall, 3.1), Fittings.smoke(0.0, tall, 9.1),
  // The ward's, at the bed's head and by the door; the nursery's.
  Fittings.on(Fittings.facingSouth(ward.z1), [Fittings.bedhead(5.6, 1.72), Fittings.outlet(3.0, 0.35)]),
  Fittings.on(Fittings.facingWest(ward.x1), [Fittings.switch(9.5, 1.2), Fittings.soap(9.1), Fittings.outlet(6.4, 0.35)]), Fittings.on(Fittings.facingEast(ward.x0), [Fittings.grille(-6.2, 2.3, 0.9, 0.4), Fittings.outlet(-8.4, 0.35)]),
  Fittings.vent(-5.6, tall, 7.2, 0.6), Fittings.smoke(-3.4, tall, 7.2),
  Fittings.on(Fittings.facingWest(nursery.x1), [Fittings.outlet(2.2, 0.35), Fittings.outlet(5.4, 0.35), Fittings.grille(3.8, 2.3, 0.9, 0.4), Fittings.thermostat(6.6)]), Fittings.smoke(5.6, tall, 4.0),
  // The waiting room's.
  Fittings.on(Fittings.facingNorth(front), [Fittings.switch(1.9, 1.2), Fittings.alarm(2.3), Fittings.outlet(6.4, 0.35), Fittings.outlet(-6.4, 0.35)]),
  Fittings.on(Fittings.facingWest(half), [Fittings.outlet(-7.0, 0.35), Fittings.extinguisher(-5.0), Fittings.grille(-8.6, 2.3, 1.2, 0.4)]), Fittings.on(Fittings.facingEast(0.0 - half), [Fittings.outlet(7.0, 0.35), Fittings.grille(8.6, 2.3, 1.2, 0.4)]),
  Fittings.vent(0.0, tall, -7.9, 0.6), Fittings.smoke(0.0, tall, -5.6),
  // The theatre's: air down both sides, and gas and power on the tiles.
  Fittings.all(sides |> List.map((s) => Fittings.duct(0.46, theatre.h, v(s * 6.9, 5.7, theatre.z0 + 0.3), v(s * 6.9, 5.7, theatre.z1 - 0.2)))),
  Fittings.on(Fittings.facingWest(theatre.x - 0.03), [Fittings.bedhead(20.2, 1.45), Fittings.outlet(17.0, 0.5), Fittings.outlet(22.8, 0.5)]), Fittings.on(Fittings.facingEast(0.03 - theatre.x), [Fittings.panel(-17.2, 0.9, theatre.h), Fittings.outlet(-21.6, 0.5)]),
  Fittings.on(Fittings.facingSouth(front - thick), [Fittings.downpipe(10.7, 3.9), Fittings.downpipe(-10.7, 3.9)])])

// ---- The site ------------------------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([shellScene, linesScene, waitScene, hallwayScene, wardScene, nurseryScene, theatreScene, outScene, Fittings.scene(fittings)]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.36), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(van.x, apron + 0.01, van.z - 0.6, 3.0, 6.4, 0.0), Kit.laid(0.0, apron + 0.008, front - 0.6, 2.0 * half + 1.0, 2.6, 0.0)]),
  Glass.panesOf([Kit.hung(0.0, theatre.h, theatre.z1 + 0.1, 2.0 * theatre.x, theatre.h - gallery.y - sill), Kit.hung(desk.x, 2.6, desk.z, 5.0, 1.47),
    Instance.at(v(hallway.x + 0.1, (cotWindow.sill + cotWindow.head) / 2.0, 3.4)) |> Instance.scaleXYZ(4.0, cotWindow.head - cotWindow.sill, 1.0) |> Instance.rotateY(-90deg)])])
let moving = (tts: float): Scene.t => Scene.group([
  traces |> List.nth(Math.floor(steps * Math.mod(tts, sweep) / sweep)) |> Option.map(Scene.modelOf) |> Option.defaultValue(Scene.group([])),
  Scene.group(mine |> List.map((e) => Scene.modelOf(mobile) |> Scene.rotateY(Angle.radians(0.5 * tts)) |> Scene.translate(v(e.x - 0.5, 1.9, e.z))))])
let solids: List<Parks.Turned> = List.flatten([yard, outer, walls, lids, lofty, shoulders, [galleryFloor, desk, trolley], seatSolids,
  [box(ticketAt.x, 0.0, ticketAt.z, 0.26, 1.35, 0.26), box(table.x, 0.0, table.z, 0.6, 0.95, 1.95), box(table.x, 0.0, 20.35, 1.94, 0.92, 0.16), box(monitor.x, 0.0, monitor.z + 0.1, 0.5, 1.5, 0.4), box(-6.5, 0.0, 10.6, 0.3, 1.9, 0.3), box(-7.6, 0.0, 11.2, 0.6, 1.0, 0.5)],
  [bed, stretcher, ..trolleys] |> List.map((t) => box(t.x, 0.0, t.z, 0.80, 0.95, 2.0)), visitors |> List.map((p) => Parks.turned(p.x, p.z, 0.0, 0.86, 0.46, 0.5, p.yaw)),
  cots |> List.map((e) => box(e.x, 0.0, e.z, e.long, 0.95, e.wide)), posts, [shelter, box(van.x, 0.0, van.z - 0.5, 2.2, 2.7, 6.0)], vanDoors])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 2.5, z: -7.6, r: 0.84, g: 1.0, b: 0.95, intensity: 1.3, range: 18.0 },
  { x: 0.0, y: 2.6, z: 6.2, r: 0.82, g: 1.0, b: 0.92, intensity: 1.3, range: 15.0 },
  { x: 0.0, y: 2.6, z: 20.0, r: 1.0, g: 0.98, b: 0.88, intensity: 1.7, range: 14.0 },
  { x: 0.0, y: 3.2, z: -16.4, r: 1.0, g: 0.96, b: 0.86, intensity: 1.6, range: 26.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (-1.0, -26.6, 0.04, 0.08) }
