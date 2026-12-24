// An airport with one gate, and everyone's things. They're all still in line:
// their shoes, their bags. The last flight's called, its door is open, and
// every seat on it has its belt done up round nobody but one.
//
// In at the front, through the arch, up the bridge, down the aisle and out by
// the stairs under the tail. One site (kit.fun); airport.mjs makes its signs.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 70.0, d: 80.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.airport)
let shade = Asset.texture("gas-shade.png")

// ---- What people leave ---------------------------------------------------------------------

// A pair of shoes on `y`, side by side, their toes `yaw` round from north; `k` picks the pair.
let shoesAt = (k: float, x: float, y: float, z: float, yaw: float): (float, List<Parks.Turned>) =>
  let (s, t) = (Math.sin(yaw), Math.cos(yaw)) in
  let part = (side: float, along: float, h: float, w: float, d: float): Parks.Turned =>
    Parks.turned(x + side * t + along * s, z + along * t - side * s, y, y + h, w, d, yaw) in
  (Math.floor(3.0 * noise(7.0 * k + 1.0)), sides |> List.concatMap((e) => [part(0.10 * e, 0.0, 0.05, 0.09, 0.27), part(0.10 * e, -0.07, 0.10, 0.08, 0.12)]))
let leathers = [c(0.06, 0.05, 0.05), c(0.22, 0.12, 0.06), c(0.46, 0.44, 0.42)]
let shoesScene = (pairs: List<(float, List<Parks.Turned>)>): Scene.t => Scene.group(leathers |> List.indexedMap((i, tint) =>
  Kit.painted(tint, pairs |> List.concatMap((e) => let (kind, bs) = e in if kind == i then bs else []))))
// A case on wheels, its handle up.
let cloths = [c(0.08, 0.09, 0.12), c(0.30, 0.07, 0.08), c(0.10, 0.18, 0.26), c(0.26, 0.24, 0.20)]
type Case = { x: float, y: float, z: float, k: float }
let caseBox = (b: Case): Parks.Turned => box(b.x, b.y + 0.05, b.z, 0.36, 0.52 + 0.10 * noise(b.k), 0.24)
let casesScene = (cases: List<Case>): Scene.t => Scene.group([
  Scene.group(cloths |> List.indexedMap((i, tint) => Kit.clad(Finishes.stucco, tint, cases |> List.filter((b) => Math.floor(4.0 * noise(3.0 * b.k + 2.0)) == i) |> List.map(caseBox)))),
  Kit.painted(grey(0.05), cases |> List.concatMap((b) => sides |> List.map((s) => box(b.x + 0.13 * s, b.y, b.z, 0.04, 0.07, 0.20)))),
  Kit.steel(grey(0.5), cases |> List.concatMap((b) => [box(b.x, b.y + 1.0, b.z - 0.09, 0.22, 0.025, 0.03), ..sides |> List.map((s) => box(b.x + 0.10 * s, b.y + 0.5, b.z - 0.09, 0.015, 0.5, 0.015))])),
])

// ---- The terminal -------------------------------------------------------------------------------

let hall = { x: 21.0, z0: -22.0, z1: 2.0, h: 6.4 }
let mid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
let door = 1.5
let gate = { x: -7.0, half: 1.1, h: 2.4 }
let sideWalls = sides |> List.map((s) => box(s * (hall.x + 0.15), 0.0, mid, 0.3, hall.h, deep + 0.3))
// Glass front and back, but for the doors.
let panesAlong = (z: float, gap: float, half: float, lintel: float): List<Parks.Turned> => [
  box((gap - half - hall.x) / 2.0, 0.0, z, gap - half + hall.x, hall.h, 0.08), box((gap + half + hall.x) / 2.0, 0.0, z, hall.x - gap - half, hall.h, 0.08),
  box(gap, lintel, z, 2.0 * half, hall.h - lintel, 0.08)]
let front = panesAlong(hall.z0, 0.0, door, 2.6)
let back = panesAlong(hall.z1, gate.x, gate.half, gate.h)
let mullionsAlong = (z: float, gap: float, half: float, lintel: float): List<Parks.Turned> => List.flatten([
  List.range(15.0) |> List.map((k) => 3.0 * k - hall.x) |> List.filter((x) => Math.abs(x - gap) > half + 0.2) |> List.map((x) => box(x, 0.0, z, 0.12, hall.h, 0.22)),
  sides |> List.map((s) => box(gap + s * (half + 0.05), 0.0, z, 0.10, hall.h, 0.24)),
  [box(0.0, 3.3, z, 2.0 * hall.x, 0.10, 0.18), box(gap, lintel, z, 2.0 * half, 0.12, 0.24), box((gap - half - hall.x) / 2.0, 0.0, z, gap - half + hall.x, 0.25, 0.16), box((gap + half + hall.x) / 2.0, 0.0, z, hall.x - gap - half, 0.25, 0.16)]])
let eave = { z0: hall.z0 - 7.0, z1: hall.z1 + 1.2 }
let columns = [-18.0, -9.0, 9.0, 18.0] |> List.map((x) => box(x, 0.0, eave.z0 + 1.0, 0.5, hall.h, 0.5))
let tubes = [-16.0, -10.0, -4.0, 4.0, 10.0, 16.0] |> List.concatMap((x) => List.range(6.0) |> List.map((k) => (noise(5.0 * x + 3.0 * k + 90.0) > 0.25, box(x, hall.h - 0.06, hall.z0 + 2.6 + 3.8 * k, 1.1, 0.05, 1.1))))
let lining = sides |> List.map((s) => box(s * (hall.x - 0.02), 0.0, mid, 0.04, hall.h, deep))
let hallScene: Scene.t = Scene.group([
  Kit.clad(Finishes.precast, c(0.60, 0.60, 0.58), sideWalls),
  Kit.painted(c(0.52, 0.54, 0.54), lining),
  Kit.steel(grey(0.32), List.append(mullionsAlong(hall.z0, 0.0, door, 2.6), mullionsAlong(hall.z1, gate.x, gate.half, gate.h))),
  // One roof over it all and the kerb, deep edged.
  Kit.clad(Finishes.fascia, c(0.66, 0.67, 0.66), [box(0.0, hall.h, (eave.z0 + eave.z1) / 2.0, 2.0 * hall.x + 2.4, 1.1, eave.z1 - eave.z0)]),
  Kit.painted(c(0.42, 0.43, 0.42), [box(0.0, hall.h - 0.03, (eave.z0 + eave.z1) / 2.0, 2.0 * hall.x + 2.2, 0.05, eave.z1 - eave.z0 - 0.2)]),
  Kit.glowing(c(0.90, 0.97, 1.0), tubes |> Kit.flagged(true)), Kit.painted(grey(0.36), tubes |> Kit.flagged(false)),
  Kit.glowing(c(1.0, 0.95, 0.84), [-13.5, -4.5, 4.5, 13.5] |> List.map((x) => box(x, hall.h - 0.06, eave.z0 + 3.4, 1.6, 0.04, 0.5))),
  Kit.concrete(grey(0.62), columns),
  Kit.picture(Asset.texture("air-departures.png"), 0.0, hall.h + 0.55, eave.z0 - 0.02, 8.0, 1.0),
])

// ---- Checking in ----------------------------------------------------------------------------------

let deskAt = [5.0, 9.0, 13.0, 17.0]
let deskZ = -12.6
let partZ = -9.0
let wallH = 3.2
let partition = [box(11.6, 0.0, partZ, 18.8, wallH, 0.2), box(-12.38, 0.0, partZ, 17.24, wallH, 0.2)]
let desks = deskAt |> List.concatMap((x) => [box(x - 0.45, 0.0, deskZ, 1.7, 1.10, 0.7), box(x + 1.0, 0.0, deskZ + 0.3, 0.8, 0.34, 1.6)])
// The line for them, folded over and over. There's nobody in it.
let ropes = { x0: 5.0, x1: 17.0, z0: -19.6, gap: 1.5 }
let lanes = List.range(4.0) |> List.map((k) => let shift = if Math.mod(k, 2.0) == 0.0 then 0.0 else 1.5 in
  let z = ropes.z0 + ropes.gap * k in (z, ropes.x0 + shift, ropes.x1 - 1.5 + shift))
let ropePosts = lanes |> List.concatMap((e) => let (z, x0, x1) = e in List.range(8.0) |> List.map((k) => (Math.lerp(x1, k / 7.0, x0), z)))
let checkScene: Scene.t = Scene.group([
  Kit.painted(c(0.30, 0.34, 0.38), partition), Kit.painted(c(0.80, 0.58, 0.10), partition |> List.map((b) => box(b.x, wallH, b.z, b.w, 0.10, 0.24))),
  Kit.painted(c(0.13, 0.17, 0.23), deskAt |> List.map((x) => box(x - 0.45, 0.0, deskZ, 1.7, 1.05, 0.66))), Kit.painted(c(0.62, 0.61, 0.57), deskAt |> List.map((x) => box(x - 0.45, 1.05, deskZ, 1.8, 0.05, 0.76))),
  Kit.steel(grey(0.5), deskAt |> List.map((x) => box(x + 1.0, 0.0, deskZ + 0.3, 0.8, 0.30, 1.6))), Kit.painted(grey(0.05), deskAt |> List.map((x) => box(x + 1.0, 0.30, deskZ + 0.3, 0.64, 0.04, 1.6))),
  Kit.painted(grey(0.07), deskAt |> List.map((x) => box(x - 0.2, 1.10, deskZ + 0.1, 0.44, 0.34, 0.06))),
  Scene.group(deskAt |> List.map((x) => Kit.picture(Asset.texture("air-home.png"), x - 0.1, 2.55, partZ - 0.13, 1.8, 0.6))),
  Kit.steel(grey(0.45), ropePosts |> List.concatMap((e) => let (x, z) = e in [box(x, 0.0, z, 0.05, 0.98, 0.05), box(x, 0.0, z, 0.30, 0.03, 0.30)])),
  Kit.painted(c(0.10, 0.20, 0.45), lanes |> List.map((e) => let (z, x0, x1) = e in box((x0 + x1) / 2.0, 0.88, z, x1 - x0, 0.06, 0.012))),
])

// ---- Arrivals ---------------------------------------------------------------------------------------

// One case, going round.
let belt = { x: -13.0, z: -15.6, half: 3.6, r: 1.55 }
let ends = (r: float, y0: float, y1: float, tint: Color.t): Scene.t => Scene.group([
  Rounds.turned(20.0, [(r, y0), (r, y1)]) |> Scene.instanced(sides |> List.map((s) => Instance.at(v(belt.x + s * belt.half, 0.0, belt.z)))) |> Scene.lit(tint),
  Kit.painted(tint, [box(belt.x, y0, belt.z, 2.0 * belt.half, y1 - y0, 2.0 * r)])])
let round = 4.0 * belt.half + 2.0 * Math.pi * 1.12
let caseAt = (tts: float): (float, float, float) =>
  let (d, straight, bend) = (Math.mod(0.45 * tts, round), 2.0 * belt.half, Math.pi * 1.12) in
  if d < straight then (belt.x - belt.half + d, belt.z - 1.12, 0.0)
  else if d < straight + bend then let a = (d - straight) / 1.12 in (belt.x + belt.half + 1.12 * Math.sin(a), belt.z - 1.12 * Math.cos(a), 0.0 - a)
  else if d < 2.0 * straight + bend then (belt.x + belt.half - (d - straight - bend), belt.z + 1.12, 0.0 - Math.pi)
  else let a = (d - 2.0 * straight - bend) / 1.12 in (belt.x - belt.half - 1.12 * Math.sin(a), belt.z + 1.12 * Math.cos(a), 0.0 - Math.pi - a)
let lastCase = Model.fromScene(Scene.group([
  Kit.clad(Finishes.stucco, c(0.34, 0.16, 0.06), [box(0.0, 0.0, 0.0, 0.74, 0.24, 0.50)]), Kit.painted(c(0.10, 0.05, 0.02), [box(0.0, 0.05, -0.27, 0.22, 0.05, 0.05), ..sides |> List.map((s) => box(0.22 * s, 0.0, 0.0, 0.05, 0.25, 0.52))]),
  Kit.painted(c(0.86, 0.84, 0.76), [box(0.26, 0.243, 0.05, 0.10, 0.006, 0.17)])]))
let arrivalScene: Scene.t = Scene.group([
  ends(belt.r + 0.12, 0.0, 0.36, grey(0.30)), ends(belt.r, 0.36, 0.40, grey(0.035)), ends(0.68, 0.40, 0.62, grey(0.34)),
  Kit.painted(grey(0.10), List.range(24.0) |> List.concatMap((k) => sides |> List.map((s) => box(belt.x - belt.half + 0.3 * (k + 0.5), 0.40, belt.z + 1.12 * s, 0.012, 0.006, 0.80)))),
])
let beltSolid = [box(belt.x, 0.0, belt.z, 2.0 * belt.half, 0.62, 2.0 * (belt.r + 0.12)), ..sides |> List.concatMap((s) => Rounds.standing(belt.x + s * belt.half, belt.z, belt.r + 0.12, 0.62))]

// ---- Security ------------------------------------------------------------------------------------------

let arch = { x: -1.3, half: 0.52, h: 2.15 }
let scan = { x: -3.1, z: partZ }
let archParts = [box(arch.x, arch.h, partZ, 2.0 * arch.half + 0.36, 0.28, 0.55), ..sides |> List.map((s) => box(arch.x + s * (arch.half + 0.09), 0.0, partZ, 0.18, arch.h, 0.55))]
let machine = [box(scan.x, 0.0, scan.z, 1.3, 1.45, 1.6), box(scan.x, 0.0, scan.z, 0.8, 0.72, 5.0)]
let barrier = box(0.75, 0.0, partZ, 2.9, 1.15, 0.12)
let traysAt = [-1.7, 1.05, 1.6, 2.15] |> List.map((d) => partZ + d)
let secureScene: Scene.t = Scene.group([
  Kit.painted(c(0.62, 0.64, 0.64), archParts), Kit.glowing(c(0.25, 1.0, 0.45), sides |> List.map((s) => box(arch.x + s * (arch.half + 0.09), 1.6, partZ - 0.285, 0.05, 0.3, 0.02))),
  Kit.painted(c(0.50, 0.54, 0.58), [box(scan.x, 0.66, scan.z, 1.3, 0.79, 1.6)]), Kit.steel(grey(0.42), [box(scan.x, 0.0, scan.z, 0.9, 0.66, 5.0)]), Kit.painted(grey(0.03), [box(scan.x, 0.66, scan.z, 0.7, 0.06, 4.9), box(scan.x, 0.72, scan.z, 0.66, 0.46, 1.62)]),
  Kit.steel(grey(0.40), [box(barrier.x, 1.05, partZ, barrier.w, 0.06, 0.06), ..[-0.62, 0.75, 2.12] |> List.map((x) => box(x, 0.0, partZ, 0.06, 1.08, 0.06))]), Kit.painted(c(0.30, 0.36, 0.40), [box(barrier.x, 0.15, partZ, barrier.w - 0.1, 0.8, 0.03)]),
  // Trays, with what was in their pockets.
  Kit.painted(c(0.36, 0.38, 0.40), traysAt |> List.concatMap((z) => [box(scan.x, 0.72, z, 0.56, 0.02, 0.40), box(scan.x, 0.72, z - 0.2, 0.56, 0.09, 0.02), box(scan.x, 0.72, z + 0.2, 0.56, 0.09, 0.02), ..sides |> List.map((s) => box(scan.x + 0.28 * s, 0.72, z, 0.02, 0.09, 0.42))])),
  Kit.painted(c(0.20, 0.11, 0.05), traysAt |> List.map((z) => box(scan.x + 0.12, 0.74, z, 0.15, 0.04, 0.15))), Kit.steel(grey(0.8), traysAt |> List.concatMap((z) => [box(scan.x - 0.08, 0.74, z + 0.06, 0.08, 0.02, 0.05), box(scan.x - 0.14, 0.74, z - 0.07, 0.04, 0.02, 0.09)])),
  // Over it, the board; and a clock.
  Kit.steel(grey(0.12), [box(0.0, 3.55, partZ + 0.12, 6.6, 2.45, 0.24), ..sides |> List.map((s) => box(2.4 * s, 6.0, partZ + 0.1, 0.05, hall.h - 6.0, 0.05))]), Kit.picture(Asset.texture("air-board.png"), 0.0, 4.77, partZ - 0.02, 6.3, 2.25),
])
let clock = { x: -13.0, y: 4.5, z: partZ - 0.12, r: 0.62 }
// A hand of it, `a` round from twelve.
let hand = (a: float, long: float, w: float, out: float): Parks.Turned =>
  let at = (r: float): Vec3.t => v(clock.x - r * Math.sin(a), clock.y + r * Math.cos(a), clock.z - out) in Parks.beam(at(-0.1), at(long), 0.012, w)
let clockScene: Scene.t = Scene.group([
  Rounds.turned(24.0, [(clock.r + 0.05, 0.0), (clock.r + 0.05, 0.10)]) |> Scene.rotateX(-90deg) |> Scene.translate(v(clock.x, clock.y, clock.z)) |> Scene.lit(grey(0.10)),
  Rounds.turned(24.0, [(clock.r, 0.0), (clock.r, 0.105)]) |> Scene.rotateX(-90deg) |> Scene.translate(v(clock.x, clock.y, clock.z)) |> Scene.emissive(c(0.62, 0.62, 0.56)),
  Kit.painted(grey(0.03), List.append([hand(5.32, 0.34, 0.05, 0.12), hand(1.05, 0.50, 0.035, 0.125)], List.range(12.0) |> List.map((k) => let a = k * Math.pi / 6.0 + 0.002 in
    Parks.beam(v(clock.x - 0.50 * Math.sin(a), clock.y + 0.50 * Math.cos(a), clock.z - 0.11), v(clock.x - 0.57 * Math.sin(a), clock.y + 0.57 * Math.cos(a), clock.z - 0.11), 0.01, 0.025)))),
  Kit.painted(grey(0.2), [box(clock.x, wallH, clock.z + 0.03, 0.10, clock.y - wallH - 0.5, 0.06)]),
])

// ---- The lounge ----------------------------------------------------------------------------------------------

// Rows of seats, all facing the plane.
let blocks = [(6.0, 7.0), (13.6, 7.0), (-15.4, 7.0)]
let pitch = 0.64
let rowsAt = [-6.2, -3.7, -1.2]
let seats = blocks |> List.concatMap((e) => let (x, n) = e in rowsAt |> List.concatMap((z) => List.range(n) |> List.map((k) => (x + (k - (n - 1.0) / 2.0) * pitch, z))))
  |> List.indexedMap((k, e) => let (x, z) = e in (k, x, z))
// The one nobody has: yours.
let yours = 12.0
let taken = seats |> List.filter((e) => let (k, _, _) = e in k != yours && noise(9.0 * k + 5.0) > 0.22)
let left = (which: float, f: (float, float) => List<Parks.Turned>): List<Parks.Turned> =>
  taken |> List.concatMap((e) => let (k, x, z) = e in if Math.floor(6.0 * noise(4.0 * k + 8.0)) == which then f(x, z) else [])
let seatSolids = blocks |> List.concatMap((e) => let (x, n) = e in rowsAt |> List.map((z) => box(x, 0.0, z - 0.05, n * pitch, 0.86, 0.62)))
let loungeScene: Scene.t = Scene.group([
  Kit.painted(c(0.10, 0.13, 0.20), seats |> List.concatMap((e) => let (_, x, z) = e in [box(x, 0.40, z, 0.56, 0.07, 0.50), Parks.beam(v(x, 0.46, z - 0.24), v(x, 0.88, z - 0.34), 0.56, 0.05)])),
  Kit.steel(grey(0.5), blocks |> List.concatMap((e) => let (x, n) = e in rowsAt |> List.concatMap((z) => [box(x, 0.32, z - 0.05, n * pitch, 0.07, 0.07),
    ..List.append(sides |> List.concatMap((s) => [box(x + 1.7 * s, 0.0, z - 0.05, 0.06, 0.34, 0.06), box(x + 1.7 * s, 0.0, z - 0.05, 0.06, 0.03, 0.55)]), List.range(n + 1.0) |> List.map((k) => box(x + (k - n / 2.0) * pitch, 0.60, z, 0.04, 0.03, 0.40)))]))),
  shoesScene(taken |> List.map((e) => let (k, x, z) = e in shoesAt(k, x, floor, z + 0.42, 0.3 * (noise(k) - 0.5)))),
  // Coats, papers, cups, a book, a bag, a hat.
  Kit.clad(Finishes.stucco, c(0.24, 0.20, 0.15), left(0.0, (x, z) => [box(x, 0.47, z - 0.04, 0.44, 0.09, 0.34), box(x, 0.80, z - 0.32, 0.46, 0.12, 0.12)])),
  Kit.painted(c(0.62, 0.61, 0.56), List.append(left(1.0, (x, z) => [box(x - 0.12, 0.47, z, 0.24, 0.012, 0.34), box(x + 0.13, 0.475, z + 0.01, 0.24, 0.014, 0.34)]), left(2.0, (x, z) => [box(x + 0.05, 0.47, z + 0.08, 0.075, 0.11, 0.075)]))),
  Kit.painted(c(0.36, 0.07, 0.06), left(3.0, (x, z) => [box(x, 0.47, z + 0.03, 0.13, 0.035, 0.19)])),
  Kit.clad(Finishes.stucco, c(0.12, 0.14, 0.12), left(4.0, (x, z) => [box(x, 0.47, z - 0.04, 0.38, 0.28, 0.20)])),
  Kit.clad(Finishes.stucco, c(0.18, 0.15, 0.12), left(5.0, (x, z) => [box(x, 0.47, z, 0.30, 0.02, 0.32), box(x, 0.49, z, 0.18, 0.11, 0.20)])),
])
let gateDesk = box(-10.4, 0.0, 0.2, 2.2, 1.12, 0.7)
let gateScene: Scene.t = Scene.group([
  Kit.painted(c(0.13, 0.17, 0.23), [gateDesk]), Kit.painted(c(0.62, 0.61, 0.57), [box(gateDesk.x, 1.12, gateDesk.z, 2.3, 0.05, 0.8)]), Kit.painted(grey(0.06), [box(gateDesk.x + 0.4, 1.17, gateDesk.z, 0.44, 0.34, 0.06)]),
  Kit.steel(grey(0.12), [box(gate.x, 2.72, hall.z1 - 0.12, 2.6, 0.70, 0.16)]), Kit.picture(Asset.texture("air-gate.png"), gate.x, 3.07, hall.z1 - 0.22, 2.4, 0.60),
  Kit.steel(grey(0.12), [box(gateDesk.x, 2.35, hall.z1 - 0.14, 2.0, 0.70, 0.12)]), Kit.picture(Asset.texture("air-home.png"), gateDesk.x, 2.70, hall.z1 - 0.22, 1.8, 0.60),
])

// ---- The plane ---------------------------------------------------------------------------------------------------

// Nose to the terminal, the middle of its cabin `axis` up; how far its skin
// is from that line, and how far the line has lifted, along it.
let axis = 3.36
let r = 1.95
let deck = 2.72
let n = 20.0
let hoop = (e: (float, float, float)): List<Vec3.t> => let (z, rad, up) = e in Rounds.ring(n, (x, y) => v(2.0 * rad * x, axis + up + 2.0 * rad * y, z))
let within = (d: float, es: List<(float, float, float)>): List<(float, float, float)> => es |> List.map((e) => let (z, rad, up) = e in (z, rad - d, up))
let nose = [(6.5, 0.14, -0.62), (6.7, 0.42, -0.58), (7.2, 0.82, -0.48), (8.0, 1.24, -0.34), (9.0, 1.60, -0.18), (10.0, 1.84, -0.06), (10.8, r, 0.0)]
// The nose from under the cockpit's windows to over them.
let brow = [(7.70, 1.0825, -0.3925), (8.0, 1.24, -0.34), (8.55, 1.438, -0.252)]
let cabin = { z0: 10.8, z1: 30.0 }
let doorway = { z0: 12.4, z1: 13.6 }
let mids = (doorway.z0 + doorway.z1) / 2.0
// A window a row: a gap in the skin, 0.34 m along.
let row = 0.85
let rows = 17.0
let rowAt = (k: float): float => 14.95 + row * k
let tube = List.flatten([[(cabin.z0, r, 0.0), (doorway.z0, r, 0.0), (doorway.z1, r, 0.0)], List.range(rows) |> List.concatMap((k) => [(rowAt(k) - 0.44, r, 0.0), (rowAt(k) - 0.10, r, 0.0)]), [(cabin.z1, r, 0.0)]])
let tail = [(cabin.z1, r, 0.0), (31.5, 1.80, 0.14), (33.0, 1.54, 0.36), (34.5, 1.20, 0.64), (36.0, 0.84, 0.92), (37.6, 0.42, 1.22), (38.4, 0.14, 1.40)]
// The door is on the west side; windows down both, but for the first two spans and by the door.
let openAt = (k: float, j: float): bool => (k == 1.0 && j >= 7.0 && j <= 10.0) || (k > 2.0 && Math.mod(k, 2.0) == 1.0 && (j == 0.0 || j == 9.0))
// Under the tail, the hatch the stairs come down from: so many spans long, and these sides of `n`.
let hatch = { spans: 4.0, from: 13.0, to: 16.0 }
let hatchAt = (k: float, j: float): bool => k < hatch.spans && j >= hatch.from && j <= hatch.to
let skinOf = (inward: bool, cut: (float, float) => bool, es: List<(float, float, float)>): Scene.t =>
  PlayPlace.skinned(inward, cut, PlayPlace.spansOf(within(if inward then 0.06 else 0.0, es) |> List.map(hoop)))
let white = c(0.60, 0.62, 0.63)
let stripe = c(0.52, 0.13, 0.05)
let bulkhead = (s: float): Scene.t =>
  let pts = [(0.46, -0.62), (1.82, -0.62), (1.90, 0.0), (1.80, 0.60), (1.52, 1.13), (1.10, 1.54), (0.46, 1.80)] in
  let at = (z: float): List<Vec3.t> => (if s > 0.0 then pts else List.reverse(pts)) |> List.map((e) => let (x, y) = e in v(s * x, axis + y, z)) in Cars.loft([at(cabin.z1 - 0.05), at(cabin.z1 + 0.05)])
// Wings, tailplane and fin: a section at each end, `long` front to back and `thick`.
let foil = (at: Vec3.t, long: float, thick: float, flat: bool): List<Vec3.t> =>
  [(0.0, 0.0), (0.12, 0.42), (0.40, 0.5), (1.0, 0.03), (0.40, -0.5), (0.12, -0.42)] |> List.map((e) => let (z, y) = e in
    at |> Vec3.add(if flat then v(0.0, thick * y, long * z) else v(thick * y, 0.0, long * z)))
let wingOf = (s: float, a: (float, float, float, float, float), b: (float, float, float, float, float)): Scene.t =>
  let ring = (e: (float, float, float, float, float)): List<Vec3.t> => let (x, y, z, long, thick) = e in let f = foil(v(s * x, y, z), long, thick, true) in if s > 0.0 then f else List.reverse(f) in Cars.loft([ring(a), ring(b)])
let finOf = (a: (float, float, float, float), b: (float, float, float, float)): Scene.t =>
  let ring = (e: (float, float, float, float)): List<Vec3.t> => let (y, z, long, thick) = e in List.reverse(foil(v(0.0, y, z), long, thick, false)) in Cars.loft([ring(a), ring(b)])
// The fin's foot follows the tail down: a hair under its skin at each end.
let footed = (e: Vec3.t): Vec3.t => v(Vec3.x(e), axis + 1.88 - 0.056 * (Vec3.z(e) - 32.4), Vec3.z(e))
let fin = Cars.loft([List.reverse(foil(v(0.0, 0.0, 32.4), 5.0, 0.36, false)) |> List.map(footed), List.reverse(foil(v(0.0, axis + 5.6, 35.6), 2.9, 0.20, false))])
let engines = sides |> List.map((s) => (s * 2.72, axis + 0.52))
let gear = [(0.0, 9.6, 0.30), (-2.3, 21.6, 0.44), (2.3, 21.6, 0.44)]
let stairsDown = Kit.stairs(v(0.0, apron, 36.6), v(0.0, deck, cabin.z1 + 0.35), 1.0, 13.0)
let planeScene: Scene.t = Scene.group([
  Scene.group([Cars.loft(nose |> List.map(hoop)), skinOf(false, openAt, tube), skinOf(false, hatchAt, tail), fin, ..sides |> List.concatMap((s) => [wingOf(s, (0.9, axis - 1.15, 17.0, 5.6, 0.62), (13.6, axis - 0.35, 22.4, 1.7, 0.20)), wingOf(s, (0.0, axis + 5.55, 35.5, 2.7, 0.22), (4.8, axis + 5.55, 37.3, 1.3, 0.12))])]) |> Scene.lit(white),
  Scene.group([skinOf(true, openAt, tube), bulkhead(1.0), bulkhead(-1.0)]) |> Scene.lit(c(0.60, 0.58, 0.53)), skinOf(true, hatchAt, tail) |> Scene.lit(grey(0.20)),
  // The bulkheads: a shut door forward, an open one aft.
  Kit.painted(c(0.44, 0.42, 0.38), [box(0.0, deck, cabin.z0 + 0.02, 0.76, 1.95, 0.03), box(0.0, deck + 2.0, cabin.z1, 0.96, 0.52, 0.1)]), Kit.painted(grey(0.05), [box(0.0, deck, cabin.z0 + 0.01, 0.84, 1.99, 0.02), box(-0.28, deck + 0.95, cabin.z0 + 0.04, 0.05, 0.05, 0.03)]),
  Kit.painted(grey(0.16), [box(0.0, axis - 1.36, cabin.z1 - 0.03, 2.7, 0.62, 0.05), box(0.0, axis - 1.76, cabin.z1 - 0.03, 1.6, 0.42, 0.05)]),
  // A stripe under the windows, and round the fin.
  Kit.painted(stripe, sides |> List.concatMap((s) => [box(s * (r - 0.012), axis - 0.36, 22.0, 0.05, 0.20, 16.0)])), finOf((axis + 4.0, 34.42, 3.70, 0.30), (axis + 4.8, 35.0, 3.36, 0.27)) |> Scene.lit(stripe),
  // The cockpit's windows.
  PlayPlace.skinned(false, (_k, j) => j < 2.0 || j > 7.0, PlayPlace.spansOf(within(-0.015, brow) |> List.map(hoop))) |> Scene.lit(grey(0.02)),
  Kit.painted(white, Rounds.pairs(within(-0.02, brow) |> List.map(hoop)) |> List.concatMap((e) => let (a, b) = e in
    List.zip(b, a) |> List.drop(2.0) |> List.take(7.0) |> List.map((e) => let (p, q) = e in Kit.bar(0.05, p, q)))),
  // Engines, on either side of the tail.
  Rounds.drums(c(0.42, 0.44, 0.46), engines |> List.map((e) => let (x, y) = e in Kit.bar(1.24, v(x, y, 26.4), v(x, y, 30.4)))), Rounds.drums(grey(0.62), engines |> List.map((e) => let (x, y) = e in Kit.bar(1.30, v(x, y, 26.2), v(x, y, 26.6)))),
  Rounds.drums(grey(0.03), engines |> List.concatMap((e) => let (x, y) = e in [Kit.bar(1.06, v(x, y, 26.18), v(x, y, 26.3)), Kit.bar(0.94, v(x, y, 30.3), v(x, y, 30.42))])), Rounds.drums(grey(0.4), engines |> List.map((e) => let (x, y) = e in Kit.bar(0.34, v(x, y, 26.10), v(x, y, 26.3)))),
  Kit.painted(white, engines |> List.map((e) => let (x, y) = e in box(x * 0.743, y - 0.09, 28.2, 0.24, 0.18, 2.4))),
  Kit.steel(grey(0.45), gear |> List.map((e) => let (x, z, w) = e in box(x, 2.0 * w - 0.1, z, 0.16, axis - r - 2.0 * w + (if x == 0.0 then 0.5 else 0.95), 0.16))),
  Rounds.drums(grey(0.04), gear |> List.concatMap((e) => let (x, z, w) = e in sides |> List.map((s) => Kit.bar(2.0 * w, v(x + 0.24 * s - 0.11, apron + w, z), v(x + 0.24 * s + 0.11, apron + w, z))))),
  Kit.steel(grey(0.34), List.flatten([stairsDown.treads, stairsDown.stringers, stairsDown.rails |> List.concatMap((e) => e.bars)])),
])

// ---- Aboard ------------------------------------------------------------------------------------------------------------

// Two seats to the west of the aisle and three to the east, facing forward.
let abreast = [-1.52, -0.99, 0.46, 0.99, 1.52]
let aisle = -0.27
let berths = List.range(rows) |> List.concatMap((i) => abreast |> List.indexedMap((j, x) => (5.0 * i + j, x, rowAt(i))))
// Row nine, by the window: its light is on, its belt undone, and no shoes under it.
let kept = 5.0 * 8.0
let others = berths |> List.filter((e) => let (k, _, _) = e in k != kept)
let keptX = List.head(abreast) |> Option.defaultValue(0.0)
let keptZ = rowAt(8.0)
let cabinScene: Scene.t = Scene.group([
  Kit.clad(Finishes.stucco, c(0.15, 0.17, 0.21), [box(0.0, deck - 0.08, (cabin.z0 + cabin.z1) / 2.0 + 0.15, 3.54, 0.08, cabin.z1 - cabin.z0 + 0.4)]),
  Kit.clad(Finishes.stucco, c(0.12, 0.20, 0.30), berths |> List.concatMap((e) => let (_, x, z) = e in [box(x, deck + 0.30, z, 0.47, 0.14, 0.46), Parks.beam(v(x, deck + 0.42, z + 0.24), v(x, deck + 1.02, z + 0.34), 0.47, 0.10)])),
  Kit.painted(c(0.62, 0.60, 0.54), berths |> List.map((e) => let (_, x, z) = e in box(x, deck + 0.92, z + 0.27, 0.34, 0.20, 0.06))),
  Kit.painted(grey(0.13), List.range(rows) |> List.concatMap((i) => [box(-1.25, deck, rowAt(i) + 0.05, 0.9, 0.30, 0.10), box(0.99, deck, rowAt(i) + 0.05, 1.4, 0.30, 0.10)])),
  Kit.painted(grey(0.20), List.range(rows) |> List.concatMap((i) => [-1.255, -0.72, 0.19, 0.725, 1.255] |> List.map((x) => box(x, deck + 0.60, rowAt(i), 0.05, 0.04, 0.42)))),
  // Every belt done up, as high as a lap.
  Kit.painted(grey(0.04), others |> List.concatMap((e) => let (_, x, z) = e in [box(x, deck + 0.60, z - 0.02, 0.36, 0.045, 0.012), ..sides |> List.map((s) => Parks.beam(v(x + 0.18 * s, deck + 0.62, z - 0.02), v(x + 0.22 * s, deck + 0.44, z + 0.18), 0.045, 0.012))])),
  Kit.steel(grey(0.8), others |> List.map((e) => let (_, x, z) = e in box(x, deck + 0.594, z - 0.03, 0.075, 0.057, 0.02))),
  Kit.painted(grey(0.04), sides |> List.map((s) => box(keptX + 0.13 * s, deck + 0.44, keptZ, 0.045, 0.012, 0.34))),
  shoesScene(others |> List.filter((e) => let (k, _, _) = e in noise(6.0 * k + 3.0) > 0.12) |> List.map((e) => let (k, x, z) = e in shoesAt(k + 60.0, x, deck, z - 0.38, Math.pi))),
  Kit.painted(c(0.62, 0.60, 0.56), sides |> List.map((s) => box(1.18 * s, deck + 1.50, (14.2 + cabin.z1) / 2.0, 0.52, 0.30, cabin.z1 - 14.2))),
  Kit.painted(grey(0.16), sides |> List.concatMap((s) => List.range(rows) |> List.map((i) => box(0.915 * s, deck + 1.50, rowAt(i) - 0.27, 0.012, 0.30, 0.012)))),
  Kit.glowing(c(0.42, 0.46, 0.51), [box(0.0, axis + 1.83, 21.0, 0.40, 0.03, 18.0)]),
  Kit.glowing(c(1.0, 0.86, 0.60), [box(keptX + 0.25, deck + 1.485, keptZ - 0.1, 0.09, 0.02, 0.09)]), Kit.glowing(c(0.80, 0.08, 0.04), List.range(rows) |> List.concatMap((i) => sides |> List.map((s) => box(0.95 * s, deck + 1.49, rowAt(i) - 0.05, 0.05, 0.012, 0.12)))),
])

// ---- The bridge ----------------------------------------------------------------------------------------------------------

// Up from the gate to `turnZ`, then east to the plane's door.
let turnZ = 11.6
let foot = v(gate.x, floor, hall.z1 + 0.1)
let head = v(gate.x, deck, turnZ)
let wide = 1.12
let tall = 2.35
let slope = Kit.ramp(foot, head, 2.3)
let far = 14.4
let corner = box((gate.x - wide - 1.80) / 2.0, deck - 0.1, (turnZ + far) / 2.0, gate.x * -1.0 + wide - 1.80, 0.1, far - turnZ)
let lift = (dy: float, a: Vec3.t): Vec3.t => a |> Vec3.add(v(0.0, dy, 0.0))
let flank = (s: float): Parks.Turned => let to = v(s * wide, tall / 2.0, 0.0) in Parks.beam(Vec3.lerp(head, 0.037, foot) |> Vec3.add(to), Vec3.lerp(head, 0.963, foot) |> Vec3.add(to), 0.10, tall + 0.2)
let inner = { x0: gate.x + wide, x1: -1.95 }
let level = [box(gate.x - wide, deck - 0.1, (turnZ + far) / 2.0, 0.10, tall + 0.2, far - turnZ), box((gate.x - wide + inner.x1) / 2.0, deck - 0.1, far, inner.x1 - gate.x + wide, tall + 0.2, 0.10), box((inner.x0 + inner.x1) / 2.0, deck - 0.1, turnZ, inner.x1 - inner.x0, tall + 0.2, 0.10)]
// Its hood, cut to the plane's side.
let hood = List.range(8.0) |> List.concatMap((k) => let y = -0.62 + 0.30 * k in
  let to = 0.0 - Math.sqrt(Math.max(0.2, r * r - (y + 0.15) * (y + 0.15))) + 0.02 in
  if to <= inner.x1 + 0.02 then [] else [turnZ, far] |> List.map((z) => box((inner.x1 + to) / 2.0, axis + y, z, to - inner.x1, 0.30, 0.09)))
let lids = [Parks.beam(lift(tall + 0.08, foot), lift(tall + 0.08, head), 2.0 * wide + 0.1, 0.10), box((gate.x - wide - 0.95) / 2.0, deck + tall, (turnZ + far) / 2.0, wide - gate.x - 0.95, 0.10, far - turnZ + 0.1)]
// The sloping walls' ends are square to the slope: these fill the gaps at the gate and the turn.
let jambs = sides |> List.concatMap((s) => [box(gate.x + s * wide, 0.0, hall.z1 + 0.45, 0.12, tall + 0.4, 0.8), box(gate.x + s * wide, deck - 0.35, turnZ - 0.38, 0.12, tall + 0.45, 0.9)])
let bridgeWalls = List.flatten([[flank(1.0), flank(-1.0)], level, jambs])
let along = (t: float): Vec3.t => Vec3.lerp(head, t, foot)
let legs = [box(gate.x - 0.8, 0.0, turnZ - 0.4, 0.3, deck - 0.2, 0.3), box(gate.x + 0.8, 0.0, turnZ - 0.4, 0.3, deck - 0.2, 0.3)]
// Everyone in line for it, a step apart: shoes, and a case.
let line = List.append(List.range(9.0) |> List.map((k) => let p = along(0.04 + 0.105 * k) in v(gate.x - 0.42, Vec3.y(p), Vec3.z(p))), List.range(5.0) |> List.map((k) => v(gate.x - 0.42, floor, hall.z1 - 0.9 - 1.05 * k)))
let cases = line |> List.indexedMap((k, p): Case => { x: Vec3.x(p) - 0.32, y: Vec3.y(p), z: Vec3.z(p) - 0.10, k: k })
let bridgeScene: Scene.t = Scene.group([
  Kit.clad(Finishes.fascia, c(0.46, 0.48, 0.49), List.append(lids, bridgeWalls)), Kit.painted(grey(0.05), hood),
  Kit.clad(Finishes.stucco, c(0.14, 0.15, 0.18), [slope, corner]),
  Kit.steel(grey(0.36), legs), Kit.steel(grey(0.34), sides |> List.map((s) => Parks.beam(along(0.0) |> Vec3.add(v(s * (wide - 0.09), 0.95, 0.0)), along(1.0) |> Vec3.add(v(s * (wide - 0.09), 0.95, 0.0)), 0.05, 0.05))),
  Kit.glowing(c(0.86, 0.94, 1.0), List.append([0.12, 0.37, 0.62, 0.87] |> List.map((t) => let p = along(t) in box(gate.x, Vec3.y(p) + tall - 0.05, Vec3.z(p), 0.9, 0.04, 0.16)), [box(gate.x, deck + tall - 0.03, 13.0, 0.9, 0.03, 0.16), box(-3.8, deck + tall - 0.03, 13.0, 0.16, 0.03, 0.9)])),
  shoesScene(line |> List.indexedMap((k, p) => shoesAt(k + 20.0, Vec3.x(p) + 0.05, Vec3.y(p) + 0.01, Vec3.z(p), 0.25 * (noise(8.0 * k) - 0.5)))), casesScene(cases),
])

// ---- Outside -----------------------------------------------------------------------------------------------------------------

let taxi: Cars.Parked = { x: 5.4, y: apron, z: -32.2, yaw: Math.pi / 2.0, paint: 2.0 }
let mast = { x: -15.0, z: 27.0, h: 8.6 }
let carts = [(14.0, 9.0), (14.0, 12.2), (14.0, 15.4)]
let edgeLights = [-30.0, -20.0, 20.0, 30.0] |> List.concatMap((x) => [10.0, 19.0, 28.0, 37.0] |> List.map((z) => (x, z)))
let outScene: Scene.t = Scene.group([
  Cars.sceneOf(taxi), Kit.painted(grey(0.05), [box(taxi.x, apron + 1.44, taxi.z, 0.64, 0.22, 0.20)]), Kit.picture(Asset.texture("air-taxi.png"), taxi.x, apron + 1.55, taxi.z - 0.11, 0.60, 0.18),
  Kit.glowing(c(1.0, 0.93, 0.74), sides |> List.map((s) => box(taxi.x + 2.40, 0.57 + apron, taxi.z + 0.60 * s, 0.05, 0.11, 0.34))),
  // The kerb, and its line.
  Kit.concrete(grey(0.66), [box(0.0, 0.0, -25.5, 44.0, floor, 7.0)]), Kit.painted(c(0.60, 0.45, 0.05), [box(0.0, 0.0, -29.2, 44.0, apron + 0.006, 0.14)]),
  // Out on the apron: where the nose wheel stops, and the way it came.
  Kit.painted(c(0.60, 0.45, 0.05), [box(0.0, 0.0, 23.0, 0.16, apron + 0.006, 32.0), box(0.0, 0.0, 9.0, 1.4, apron + 0.007, 0.16)]),
  Kit.steel(grey(0.40), [box(mast.x, 0.0, mast.z, 0.22, mast.h, 0.22), box(mast.x + 0.4, mast.h, mast.z, 1.4, 0.14, 0.7)]), Kit.glowing(c(1.0, 0.93, 0.80), [box(mast.x + 0.5, mast.h - 0.03, mast.z, 1.0, 0.03, 0.5)]),
  Kit.painted(c(0.46, 0.34, 0.07), carts |> List.concatMap((e) => let (x, z) = e in [box(x, 0.42, z, 1.5, 0.08, 2.5), box(x, 1.70, z, 1.5, 0.05, 2.5), ..sides |> List.concatMap((s) => sides |> List.map((t) => box(x + 0.72 * s, 0.42, z + 1.2 * t, 0.05, 1.3, 0.05)))])),
  Kit.painted(grey(0.04), carts |> List.concatMap((e) => let (x, z) = e in sides |> List.concatMap((s) => sides |> List.map((t) => box(x + 0.6 * s, 0.0, z + 0.9 * t, 0.12, 0.40, 0.40))))), Kit.steel(grey(0.3), [box(14.0, 0.40, 10.6, 0.06, 0.06, 0.8), box(14.0, 0.40, 13.8, 0.06, 0.06, 0.8)]),
  Kit.painted(grey(0.12), edgeLights |> List.map((e) => let (x, z) = e in box(x, 0.0, z, 0.16, 0.26, 0.16))), Kit.glowing(c(0.10, 0.25, 1.0), edgeLights |> List.map((e) => let (x, z) = e in box(x, 0.26, z, 0.13, 0.12, 0.13))),
  Kit.glowing(c(1.0, 0.06, 0.03), [box(0.0, axis + 5.72, 36.6, 0.14, 0.16, 0.14), box(-13.7, axis - 0.35, 23.2, 0.08, 0.10, 0.18)]), Kit.glowing(c(0.05, 1.0, 0.25), [box(13.7, axis - 0.35, 23.2, 0.08, 0.10, 0.18)]),
])

// ---- On its walls ------------------------------------------------------------------------------------------------------------------

let fittings: Fittings.Parts = Fittings.all([
  // Ducts and a sprinkler main under the roof, between its lamps.
  Fittings.duct(0.56, hall.h - 0.03, v(0.04 - hall.x, 5.72, -17.5), v(hall.x - 0.04, 5.72, -17.5)), Fittings.duct(0.56, hall.h - 0.03, v(0.04 - hall.x, 5.72, -6.1), v(hall.x - 0.04, 5.72, -6.1)),
  Fittings.sprinklers(hall.h - 0.03, v(0.04 - hall.x, 6.1, -13.7), v(hall.x - 0.04, 6.1, -13.7)),
  Fittings.on(Fittings.facingEast(0.04 - hall.x), [Fittings.panel(11.2, 0.9, 5.0), Fittings.conduit([(21.6, 5.0), (-1.7, 5.0)]), Fittings.boxed(19.0, 0.45, 5.0), Fittings.outlet(5.0, 0.35), Fittings.outlet(1.6, 0.35),
    Fittings.extinguisher(7.6), Fittings.alarm(7.2), Fittings.grille(15.0, 3.6, 1.6, 0.7)]),
  Fittings.on(Fittings.facingWest(hall.x - 0.04), [Fittings.conduit([(-21.6, 5.0), (1.7, 5.0)]), Fittings.boxed(-20.2, 0.45, 5.0), Fittings.outlet(-6.4, 0.35), Fittings.outlet(-2.0, 0.35),
    Fittings.switch(-10.4, 1.2), Fittings.switch(-10.6, 1.2), Fittings.extinguisher(-11.6), Fittings.grille(-15.0, 3.6, 1.6, 0.7), Fittings.grille(-4.0, 3.6, 1.6, 0.7)]),
  // The wall across the hall: the lounge's side, then the desks', with what works the belt.
  Fittings.on(Fittings.facingNorth(partZ + 0.1), [Fittings.outlet(16.4, 0.35), Fittings.outlet(10.0, 0.35), Fittings.outlet(-9.0, 0.35), Fittings.outlet(-18.0, 0.35), Fittings.extinguisher(3.2), Fittings.alarm(3.6),
    Fittings.switch(-4.4, 1.2), Fittings.thermostat(-4.8), Fittings.grille(13.0, 2.2, 1.2, 0.45), Fittings.grille(-15.0, 2.2, 1.2, 0.45)]),
  Fittings.on(Fittings.facingSouth(partZ - 0.1), [Fittings.buttons(9.4, 1.3, wallH), Fittings.boxed(18.6, 0.45, wallH), Fittings.outlet(-7.0, 0.35), Fittings.outlet(-15.0, 0.35)]),
  // Outside: rain off the roof, and power for the apron.
  Fittings.on(Fittings.facingEast(hall.x + 0.3), [Fittings.downpipe(-1.4, hall.h), Fittings.downpipe(21.4, hall.h), Fittings.panel(2.2, 0.8, hall.h), Fittings.grille(10.0, 2.6, 2.0, 0.9)]),
  Fittings.on(Fittings.facingWest(0.0 - hall.x - 0.3), [Fittings.downpipe(1.4, hall.h), Fittings.downpipe(-21.4, hall.h), Fittings.grille(-10.0, 2.6, 2.0, 0.9)])])
// Boots, up the bridge's end and along its ceiling to the plane: one didn't wait in line.
let prints = Fittings.climb(Fittings.facingEast(gate.x - wide + 0.05), -13.45, deck, 0.0, deck + tall, 5.6)

// ---- The site ------------------------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([hallScene, checkScene, arrivalScene, secureScene, clockScene, loungeScene, gateScene, planeScene, cabinScene, bridgeScene, outScene, Fittings.scene(fittings),
  Kit.clad(Finishes.tiles, c(0.46, 0.47, 0.46), [box(0.0, 0.0, mid, 2.0 * hall.x, floor, deep)])]))
let marks: Scene.t = Scene.group([
  Fittings.prints(prints),
  Kit.concrete(c(0.30, 0.30, 0.31), yard),
  Kit.stains(shade, [Kit.laid(0.0, apron + 0.012, 23.0, 5.0, 34.0, 0.0), Kit.laid(gate.x, apron + 0.013, 9.0, 3.6, 14.0, 0.0), Cars.shadeAt(apron + 0.009, taxi), ..carts |> List.map((e) => let (x, z) = e in Kit.laid(x, apron + 0.009, z, 2.4, 3.4, 0.0))]),
  Kit.stains(Asset.texture("gas-oil.png"), [Kit.laid(2.6, apron + 0.014, 29.0, 1.8, 2.2, 0.4), Kit.laid(3.6, apron + 0.010, -31.8, 1.3, 1.5, 0.9)]),
  Glass.panesOf(List.append(back, front) |> List.map((b) => Kit.hung(b.x, b.y + b.h / 2.0, b.z - 0.05, b.w, b.h))),
])
// What goes round, and the second hand: on a second, and back.
let moving = (tts: float): Scene.t =>
  let (x, z, yaw) = caseAt(tts) in
  Scene.group([Scene.modelOf(lastCase) |> Scene.rotateY(Angle.radians(yaw)) |> Scene.translate(v(x, 0.41, z)),
    Kit.painted(c(0.50, 0.04, 0.03), [hand(2.2 + (if Math.mod(tts, 2.0) < 1.0 then 0.0 else Math.pi / 30.0), 0.52, 0.015, 0.135)])])
let cabinSolids = List.flatten([
  [box(0.0, deck - 0.12, (cabin.z0 + cabin.z1) / 2.0 + 0.2, 3.62, 0.12, cabin.z1 - cabin.z0 + 0.4), box(0.0, deck, cabin.z0 - 0.1, 3.9, 2.4, 0.3), box(0.0, deck + 2.1, (cabin.z0 + cabin.z1) / 2.0, 3.6, 0.3, cabin.z1 - cabin.z0), box(1.86, deck, (cabin.z0 + cabin.z1) / 2.0, 0.16, 2.2, cabin.z1 - cabin.z0)],
  [(cabin.z0, doorway.z0), (doorway.z1, cabin.z1)] |> List.map((e) => let (a, b) = e in box(-1.86, deck, (a + b) / 2.0, 0.16, 2.2, b - a)), sides |> List.map((s) => box(s * 1.18, deck, cabin.z1, 1.44, 2.2, 0.12)),
  List.range(rows) |> List.concatMap((i) => [box(-1.26, deck, rowAt(i) + 0.08, 1.02, 1.1, 0.62), box(0.99, deck, rowAt(i) + 0.08, 1.54, 1.1, 0.62)])])
let planeSolids = List.flatten([[box(0.0, axis - r, 9.0, 3.0, 2.0 * r, 3.6), box(0.0, axis - r, 20.5, 2.4, deck - axis + r - 0.12, 19.4)], engines |> List.map((e) => let (x, y) = e in box(x, y - 0.65, 28.3, 1.3, 1.3, 4.2)),
  gear |> List.map((e) => let (x, z, w) = e in box(x, 0.0, z, 0.8, axis - r, 2.0 * w)), stairsDown.rails |> List.map((e) => e.solid), [stairsDown.ramp]])
let solids: List<Parks.Turned> = List.flatten([yard, sideWalls, front, back, columns, partition, desks, lanes |> List.map((e) => let (z, x0, x1) = e in box((x0 + x1) / 2.0, 0.0, z, x1 - x0, 0.98, 0.10)),
  beltSolid, archParts, machine, [barrier, gateDesk], seatSolids, cabinSolids, planeSolids, [slope, corner], bridgeWalls, lids, cases |> List.map(caseBox), legs,
  [Cars.solidOf(taxi), box(mast.x, 0.0, mast.z, 0.3, mast.h, 0.3), box(0.0, hall.h, (eave.z0 + eave.z1) / 2.0, 2.0 * hall.x + 2.4, 1.1, eave.z1 - eave.z0)], carts |> List.map((e) => let (x, z) = e in box(x, 0.0, z, 1.5, 1.75, 2.5))])
// The first two are indoors: island.mjs keeps them off the grass.
let indoors = 2.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 5.6, z: -9.8, r: 0.88, g: 0.96, b: 1.0, intensity: 1.5, range: 34.0 },
  { x: -0.9, y: 4.25, z: 21.3, r: 1.0, g: 0.88, b: 0.68, intensity: 1.1, range: 14.0 },
  { x: 0.0, y: 5.4, z: -26.0, r: 1.0, g: 0.95, b: 0.84, intensity: 1.3, range: 26.0 },
  { x: -14.4, y: 8.4, z: 27.0, r: 1.0, g: 0.92, b: 0.78, intensity: 1.8, range: 34.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (0.0, -36.0, 0.0, 0.08) }
