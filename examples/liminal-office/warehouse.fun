// A removals firm's warehouse. One bay is stacked to its catwalks with
// somebody's whole house, packed, its rooms stencilled on the crates. The other is
// swept and empty but for the last crate, stood open in the light. It says YOU,
// and the padding in it is cut to fit.
//
// One site (kit.fun): all that stands still is one model; the crate on the crane
// is another. warehouse.mjs makes its sign, its stencils and the shape.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 48.0, d: 50.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.cargo)

// ---- The building -----------------------------------------------------------------------------

// Inside; the wall between the bays is at `part`: crates to its west.
let hall = { x: 22.0, z0: -14.0, z1: 22.0, h: 9.6 }
let part = 6.1
let mid = 4.0
let deep = 36.0
// The one dock that's open, in the south wall; the rest are shut.
let dock = { a: -11.7, b: -7.3, high: 4.2 }
let dockMid = -9.5
let shutDocks = [-17.5, 0.4, 14.0]
// Between the bays: a doorway at the back, and one off the catwalk over it.
let through = { a: 15.4, b: 17.2, high: 2.5 }
let walk = { y: 4.4, w: 1.6 }
let walkIn = { x: 0.0 - hall.x + walk.w, z: hall.z1 - walk.w }
let front = Kit.alongX(hall.z0 - 0.1, 0.0 - hall.x - 0.2, hall.x + 0.2, hall.h, [{ a: dock.a, b: dock.b, sill: 0.0, head: dock.high }])
let shell = List.append(front, [box(0.0, 0.0, hall.z1 + 0.1, 2.0 * hall.x + 0.4, hall.h, 0.2), ..sides |> List.map((s) => box(s * (hall.x + 0.1), 0.0, mid, 0.2, hall.h, deep))])
let between = Kit.alongZ(part, hall.z0, hall.z1, hall.h, [{ a: through.a, b: through.b, sill: 0.0, head: through.high }, { a: walkIn.z, b: hall.z1 - 0.02, sill: walk.y - 0.02, head: walk.y + 2.4 }])
let trusses = List.range(6.0) |> List.concatMap((k) => Kit.lattice(0.7, 14.0, v(0.0 - hall.x, hall.h - 0.45, -11.0 + 6.0 * k), v(hall.x, hall.h - 0.45, -11.0 + 6.0 * k)))
let posts = [-11.0, 1.0, 13.0] |> List.concatMap((z) => [box(0.0 - hall.x + 0.12, 0.0, z, 0.24, hall.h - 0.8, 0.3), box(hall.x - 0.12, 0.0, z, 0.24, hall.h - 0.8, 0.3), box(part + 0.22, 0.0, z, 0.24, hall.h - 0.8, 0.3)])
let slats = (x: float): List<Parks.Turned> => List.range(13.0) |> List.map((k) => box(x, 0.16 + 0.32 * k, hall.z0 - 0.25, 4.3, 0.03, 0.03))
let packs = [dockMid, ..shutDocks]
let bumpers = packs |> List.concatMap((x) => sides |> List.map((s) => box(x + s * 2.5, 0.0, hall.z0 - 0.4, 0.22, 1.0, 0.4)))
// Between the docks, west to east.
let piers = [(0.0 - hall.x - 0.26, -19.95), (-15.05, -11.95), (-7.05, -2.05), (2.85, 11.55), (16.45, hall.x + 0.26)]
let buildingScene: Scene.t = Scene.group([
  Kit.clad(Finishes.fascia, c(0.34, 0.38, 0.40), shell),
  Kit.clad(Finishes.fascia, c(0.30, 0.33, 0.33), between),
  Kit.clad(Finishes.splitface, grey(0.36), List.flatten([
    piers |> List.map((e) => let (a, b) = e in box((a + b) / 2.0, 0.0, hall.z0 - 0.23, b - a, 1.1, 0.1)),
    sides |> List.map((s) => box(s * (hall.x + 0.23), 0.0, mid, 0.1, 1.1, deep + 0.5)), [box(0.0, 0.0, hall.z1 + 0.23, 2.0 * hall.x + 0.5, 1.1, 0.1)]])),
  Kit.clad(Finishes.roofing, grey(0.18), [box(0.0, hall.h, mid, 2.0 * hall.x + 0.9, 0.22, deep + 0.9)]),
  Kit.painted(c(0.42, 0.10, 0.05), [box(0.0, hall.h - 0.5, hall.z0 - 0.23, 2.0 * hall.x + 0.5, 0.42, 0.06)]),
  Kit.steel(grey(0.30), List.append(trusses, posts)),
  // The docks: shutters down, and one up in its roll.
  Kit.steel(c(0.40, 0.42, 0.40), List.append(shutDocks |> List.map((x) => box(x, 0.0, hall.z0 - 0.22, 4.4, dock.high, 0.06)), [box(dockMid, dock.high - 0.35, hall.z0 - 0.05, 4.4, 0.36, 0.08)])),
  Kit.painted(grey(0.13), shutDocks |> List.concatMap(slats)),
  Rounds.drums(grey(0.40), [Kit.bar(0.62, v(dock.a - 0.2, dock.high + 0.4, hall.z0 + 0.36), v(dock.b + 0.2, dock.high + 0.4, hall.z0 + 0.36))]),
  Kit.painted(c(0.62, 0.46, 0.06), packs |> List.concatMap((x) => [box(x, dock.high, hall.z0 - 0.26, 4.9, 0.24, 0.14), ..sides |> List.map((s) => box(x + s * 2.33, 0.0, hall.z0 - 0.26, 0.24, dock.high, 0.14))])),
  Kit.painted(grey(0.03), List.append(bumpers, packs |> List.concatMap((x) => sides |> List.concatMap((s) => List.range(7.0) |> List.map((k) => Parks.beam(v(x + s * 2.33 - 0.10, 0.22 + 0.58 * k, hall.z0 - 0.335), v(x + s * 2.33 + 0.10, 0.42 + 0.58 * k, hall.z0 - 0.335), 0.012, 0.11)))))),
  Kit.painted(grey(0.06), List.append([box(-9.5, 5.95, hall.z0 - 0.28, 11.8, 2.3, 0.14)], packs |> List.map((x) => box(x, dock.high + 0.44, hall.z0 - 0.42, 0.7, 0.10, 0.40)))),
  Kit.picture(Asset.texture("ware-sign.png"), -9.5, 7.1, hall.z0 - 0.36, 11.4, 2.0),
  Kit.glowing(c(1.0, 0.84, 0.54), [box(dockMid, dock.high + 0.41, hall.z0 - 0.44, 0.56, 0.04, 0.26)]),
])

// ---- Crates ---------------------------------------------------------------------------------------

type Crate = { x: float, y: float, z: float, w: float, h: float, d: float, turn: float, tone: float }
let crate = (x: float, y: float, z: float, w: float, h: float, d: float, turn: float, tone: float): Crate => { x: x, y: y, z: z, w: w, h: h, d: d, turn: turn, tone: tone }
// A box in a thing's own space, its foot's middle at (0, 0), where the thing stands.
let stood = (x: float, y: float, z: float, turn: float, b: Parks.Turned): Parks.Turned => Rounds.set(turn, 0.0, b) |> Kit.shift(x, y, z)
let onCrate = (k: Crate, b: Parks.Turned): Parks.Turned => stood(k.x, k.y, k.z, k.turn, b)
let solidOf = (k: Crate): Parks.Turned => onCrate(k, box(0.0, 0.0, 0.0, k.w, k.h, k.d))
let framing = (k: Crate): List<Parks.Turned> => List.append(
  // The top band stands proud of the crate's own top.
  [0.0, k.h - 0.09] |> List.map((y) => box(0.0, y, 0.0, k.w + 0.03, 0.10, k.d + 0.03)),
  sides |> List.concatMap((sx) => sides |> List.map((sz) => box(sx * (k.w / 2.0 - 0.045), 0.0, sz * (k.d / 2.0 - 0.045), 0.12, k.h, 0.12)))) |> List.map((b) => onCrate(k, b))
// Three woods.
let wood = c(0.36, 0.26, 0.15)
let tones = [wood, c(0.30, 0.22, 0.14), c(0.42, 0.32, 0.20)]
let cratesScene = (ks: List<Crate>): Scene.t => Scene.group([
  Scene.group(tones |> List.indexedMap((i, tint) => Kit.clad(Finishes.clapboard, tint, ks |> List.filter((k) => k.tone == i) |> List.map(solidOf)))),
  Kit.clad(Finishes.stucco, c(0.24, 0.17, 0.10), ks |> List.concatMap(framing))])
// Which way a crate's stencil faces: its yaw from north.
let south = Math.pi
let east = Math.pi / 2.0
let stencil = (k: Crate, face: float): Instance.t =>
  let (out, across) = if face == east then (k.w / 2.0, k.d) else (k.d / 2.0, k.w) in
  let a = k.turn + face in
  let at = Rounds.out(out + 0.022, k.y + k.h * 0.52, a) |> Vec3.add(v(k.x, 0.0, k.z)) in
  let w = Math.min(1.3, 0.80 * across) in
  Instance.at(at) |> Instance.scaleXYZ(w, w * 0.3125, 1.0) |> Instance.rotateY(Angle.radians(a))

// The heap: columns `cell` apart, some as high as four, in two blocks with an
// aisle between.
let cell = 1.7
let heapX = [-3.8, -2.1, -0.4, 1.3, 2.9]
let columnAt = (x: float, z: float): List<Crate> =>
  let r = (i: float) => noise(31.0 * x + 7.0 * z + 13.0 * i) in
  let high = 1.0 + Math.floor(3.4 * r(1.0)) in
  let (_, ks) = List.range(high) |> List.fold((acc, i) =>
    let (y, ks) = acc in
    let (w, h, d) = (1.25 + 0.30 * r(10.0 + i), 1.0 + 0.45 * r(20.0 + i), 1.25 + 0.30 * r(30.0 + i)) in
    (y + h, [crate(x + 0.10 * (r(40.0 + i) - 0.5), y, z + 0.10 * (r(50.0 + i) - 0.5), w, h, d, 0.16 * (r(60.0 + i) - 0.5), Math.floor(3.0 * r(70.0 + i))), ..ks]), (0.0, [])) in ks
let blockAt = (z0: float, rows: float): List<List<Crate>> => List.range(rows) |> List.map((k) => heapX |> List.concatMap((x) => columnAt(x, z0 + cell * k)))
let southBlock = blockAt(-10.6, 8.0)
let northBlock = blockAt(8.6, 6.0)
// More, set by hand: by the dock, at the ends of the rows, and a fall of them across the aisle.
let loose = [
  crate(-14.6, 0.0, -12.3, 1.4, 1.2, 1.4, 0.12, 0.0), crate(-14.5, 1.2, -12.3, 1.2, 1.0, 1.2, -0.10, 1.0), crate(-4.3, 0.0, -12.6, 1.5, 1.3, 1.3, -0.08, 2.0),
  crate(-13.1, 0.0, 2.3, 1.5, 1.3, 1.5, 0.05, 1.0), crate(-13.0, 1.3, 2.3, 1.3, 1.1, 1.3, -0.14, 2.0), crate(-6.1, 0.0, 2.2, 1.5, 1.2, 1.5, 0.10, 0.0),
  crate(-13.2, 0.0, 15.0, 1.6, 1.4, 1.6, 0.0, 2.0), crate(-13.0, 1.4, 15.0, 1.4, 1.2, 1.4, 0.16, 0.0), crate(-6.0, 0.0, 15.2, 1.6, 1.3, 1.6, -0.06, 1.0)]
let fallen = [
  crate(-10.9, 0.0, 10.6, 1.5, 1.3, 1.5, 0.20, 0.0), crate(-9.4, 0.0, 8.9, 1.5, 1.2, 1.5, -0.12, 2.0), crate(-8.25, 0.0, 10.6, 1.4, 1.4, 1.4, 0.45, 1.0),
  crate(-10.3, 1.3, 9.8, 1.4, 1.1, 1.3, -0.35, 1.0), crate(-8.6, 1.4, 9.8, 1.3, 1.0, 1.3, 0.20, 0.0), crate(-9.4, 2.4, 9.8, 1.2, 1.0, 1.2, 0.62, 2.0)]
let crates = List.flatten([List.flatten(southBlock), List.flatten(northBlock), loose, fallen])
// What you read from the aisles: each crate that faces one, and its room.
let edge = (bs: List<List<Crate>>, last: bool): List<Crate> => (if last then List.reverse(bs) else bs) |> List.take(1.0) |> List.flatten
let rowsEast = List.append(southBlock, northBlock) |> List.concatMap((row) => row |> List.filter((k) => k.x > 2.5))
let read = List.flatten([
  List.flatten([edge(northBlock, false), fallen, edge(southBlock, false)]) |> List.map((k) => (k, south)), loose |> List.map((k) => (k, if k.z > 0.0 then 0.0 else south)), edge(southBlock, true) |> List.map((k) => (k, 0.0)), rowsEast |> List.map((k) => (k, east))])
let rooms = ["kitchen", "nursery", "attic", "hall"]
// Which: past the last, it has none.
let roomOf = (k: Crate): float => Math.floor(5.0 * noise(3.0 * k.x + 5.0 * k.z + 17.0 * k.y))
let stencils: Scene.t = Scene.group(rooms |> List.indexedMap((i, room) =>
  Kit.stains(Asset.texture($"ware-{room}.png"), read |> List.filter((e) => let (k, _) = e in roomOf(k) == i) |> List.map((e) => let (k, face) = e in stencil(k, face)))))

// ---- Containers -----------------------------------------------------------------------------------

// Along z, stacked either side of the aisle: each its place, its foot, its paint, and how far askew.
let can = { w: 2.44, h: 2.6, d: 6.06 }
let paints = [c(0.34, 0.09, 0.05), c(0.07, 0.17, 0.21), c(0.36, 0.25, 0.06), c(0.10, 0.19, 0.12)]
type Can = { x: float, y: float, z: float, paint: float, turn: float }
let cans: List<Can> = [
  { x: -13.1, y: 0.0, z: -8.0, paint: 0.0, turn: 0.0 }, { x: -13.1, y: 0.0, z: -1.8, paint: 1.0, turn: 0.01 }, { x: -13.1, y: 0.0, z: 10.8, paint: 3.0, turn: 0.0 },
  { x: -13.0, y: 2.6, z: -7.7, paint: 2.0, turn: -0.03 }, { x: -13.2, y: 2.6, z: -1.5, paint: 0.0, turn: 0.02 }, { x: -13.1, y: 2.6, z: 10.5, paint: 1.0, turn: 0.03 }, { x: -13.1, y: 5.2, z: -4.6, paint: 3.0, turn: 0.05 },
  { x: -6.0, y: 0.0, z: -8.0, paint: 3.0, turn: 0.0 }, { x: -6.0, y: 0.0, z: -1.8, paint: 2.0, turn: 0.0 }, { x: -6.0, y: 0.0, z: 10.8, paint: 0.0, turn: 0.01 },
  { x: -5.9, y: 2.6, z: -8.3, paint: 1.0, turn: 0.02 }, { x: -6.1, y: 2.6, z: 11.0, paint: 2.0, turn: -0.03 },
  // Two out in the yard.
  { x: 17.6, y: 0.0, z: -19.4, paint: 1.0, turn: 1.52 }, { x: 17.4, y: 2.6, z: -19.4, paint: 0.0, turn: 1.60 }]
let onCan = (k: Can, b: Parks.Turned): Parks.Turned => stood(k.x, k.y, k.z, k.turn, b)
let canSolid = (k: Can): Parks.Turned => onCan(k, box(0.0, 0.0, 0.0, can.w, can.h, can.d))
// Ribbed down its sides; posts and rails; at the south end its doors' bars.
let canParts = (k: Can): List<Parks.Turned> => List.flatten([
  [box(0.0, 0.03, 0.0, can.w - 0.10, can.h - 0.06, can.d - 0.10)],
  sides |> List.concatMap((s) => List.range(13.0) |> List.map((i) => box(s * (can.w / 2.0 - 0.05), 0.16, 0.42 * (i - 6.0), 0.06, can.h - 0.32, 0.20))),
  sides |> List.concatMap((s) => List.append([0.0, can.h - 0.14] |> List.map((y) => box(s * (can.w / 2.0 - 0.06), y, 0.0, 0.12, 0.14, can.d)), sides |> List.map((sz) => box(s * (can.w / 2.0 - 0.08), 0.0, sz * (can.d / 2.0 - 0.08), 0.16, can.h, 0.16)))),
  sides |> List.concatMap((sz) => [0.0, can.h - 0.14] |> List.map((y) => box(0.0, y, sz * (can.d / 2.0 - 0.06), can.w, 0.14, 0.12)))]) |> List.map((b) => onCan(k, b))
let canBars = (k: Can): List<Parks.Turned> => List.flatten([
  [-0.75, -0.30, 0.30, 0.75] |> List.map((x) => box(x, 0.14, 0.02 - can.d / 2.0, 0.035, can.h - 0.28, 0.05)), [-0.52, 0.52] |> List.map((x) => box(x, 1.0, 0.02 - can.d / 2.0, 0.42, 0.05, 0.06))]) |> List.map((b) => onCan(k, b))
let cansScene: Scene.t = Scene.group([
  Scene.group(paints |> List.indexedMap((i, tint) => Kit.steel(tint, cans |> List.filter((k) => k.paint == i) |> List.concatMap(canParts)))),
  Kit.painted(grey(0.34), cans |> List.concatMap(canBars))])

// ---- The catwalks, and the shelves under them -----------------------------------------------------------

let up = Kit.stairs(v(-19.55, 0.0, -4.4), v(-19.55, walk.y, 2.4), 1.3, 24.0)
let landing = { x: -18.7, z0: 2.4, z1: 3.9 }
let mesh = [
  box(0.0 - hall.x + walk.w / 2.0, walk.y - 0.08, mid + 1.0, walk.w, 0.08, deep - 2.0), box((walkIn.x + part) / 2.0, walk.y - 0.08, hall.z1 - walk.w / 2.0, part - walkIn.x, 0.08, walk.w),
  box((walkIn.x + landing.x) / 2.0, walk.y - 0.08, (landing.z0 + landing.z1) / 2.0, landing.x - walkIn.x, 0.08, landing.z1 - landing.z0),
  // Through the wall, a balcony over the empty bay.
  box(part + 1.3, walk.y - 0.08, hall.z1 - walk.w / 2.0, 2.6, 0.08, walk.w)]
let walkRails = [
  Kit.railing(v(0.0 - hall.x, walk.y, hall.z0 + 2.0), v(walkIn.x, walk.y, hall.z0 + 2.0)), Kit.railing(v(walkIn.x, walk.y, hall.z0 + 2.0), v(walkIn.x, walk.y, landing.z0)),
  Kit.railing(v(walkIn.x, walk.y, landing.z1), v(walkIn.x, walk.y, walkIn.z)), Kit.railing(v(walkIn.x, walk.y, walkIn.z), v(part - 0.1, walk.y, walkIn.z)),
  Kit.railing(v(landing.x, walk.y, landing.z0), v(landing.x, walk.y, landing.z1)), Kit.railing(v(walkIn.x, walk.y, landing.z1), v(landing.x, walk.y, landing.z1)),
  Kit.railing(v(part + 0.1, walk.y, walkIn.z), v(part + 2.6, walk.y, walkIn.z)), Kit.railing(v(part + 2.6, walk.y, walkIn.z), v(part + 2.6, walk.y, hall.z1))]
let hangers = List.append([-10.0, -4.0, 2.0] |> List.map((x) => box(x, walk.y, walkIn.z + 0.05, 0.05, hall.h - walk.y - 0.7, 0.05)), [box(part + 2.5, 0.0, walkIn.z + 0.1, 0.14, walk.y - 0.08, 0.14), box(landing.x - 0.1, 0.0, landing.z1 - 0.1, 0.14, walk.y - 0.08, 0.14)])
// Shelves down the west wall, twelve bays of three, with cardboard boxes on.
let rack = { x: -21.35, w: 1.1, z0: -12.0, bay: 2.6, bays: 12.0, lift: 1.35 }
let rackMid = rack.z0 + rack.bay * rack.bays / 2.0
let shelfAt = (k: float): float => 0.12 + rack.lift * k
let uprights = List.range(rack.bays + 1.0) |> List.concatMap((k) => sides |> List.map((s) => box(rack.x + s * 0.5, 0.0, rack.z0 + rack.bay * k, 0.07, walk.y - 0.1, 0.09)))
let shelves = List.range(3.0) |> List.map((k) => box(rack.x, shelfAt(k) - 0.05, rackMid, rack.w, 0.05, rack.bay * rack.bays))
let lips = List.range(3.0) |> List.map((k) => box(rack.x + 0.53, shelfAt(k) - 0.10, rackMid, 0.05, 0.12, rack.bay * rack.bays))
let cartons = List.range(rack.bays) |> List.concatMap((i) => List.range(3.0) |> List.concatMap((k) => List.range(3.0) |> List.concatMap((j) =>
  let r = (n: float) => noise(100.0 * i + 10.0 * k + 3.0 * j + 41.0 * n) in
  if r(1.0) < 0.22 then [] else [Rounds.set(0.3 * (r(2.0) - 0.5), 0.0, box(0.0, 0.0, 0.0, 0.62 + 0.25 * r(3.0), 0.40 + 0.55 * r(4.0), 0.52 + 0.16 * r(5.0))) |> Kit.shift(rack.x + 0.1 * (r(6.0) - 0.5), shelfAt(k), rack.z0 + rack.bay * i + 0.50 + 0.80 * j)])))
let tape = cartons |> List.map((b) => { b with h: b.h + 0.008, w: b.w + 0.008, d: 0.055 })
let walksScene: Scene.t = Scene.group([
  Kit.steel(grey(0.28), List.flatten([mesh, up.treads, up.stringers, hangers])),
  Kit.painted(c(0.56, 0.42, 0.06), List.append(up.rails, walkRails) |> List.concatMap((r) => r.bars)),
  Kit.painted(c(0.08, 0.14, 0.26), uprights), Kit.painted(c(0.50, 0.18, 0.04), lips), Kit.steel(grey(0.34), shelves),
  Kit.clad(Finishes.stucco, c(0.44, 0.32, 0.19), cartons), Kit.painted(c(0.56, 0.44, 0.26), tape)])

// ---- A forklift, and the crane ------------------------------------------------------------------------------

// Facing north at (0, 0), its forks up a little under a crate.
let lift = { x: -16.6, z: 9.0, turn: 0.35 }
let onLift = (bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => stood(lift.x, 0.0, lift.z, lift.turn, b))
let carried = let p = Rounds.out(1.95, 0.0, lift.turn) in crate(lift.x + Vec3.x(p), 0.34, lift.z + Vec3.z(p), 1.2, 1.1, 1.2, lift.turn, 1.0)
let liftScene: Scene.t = Scene.group([
  Kit.steel(c(0.58, 0.36, 0.03), onLift([box(0.0, 0.22, -0.25, 1.05, 0.55, 1.7), box(0.0, 0.70, -0.85, 1.05, 0.45, 0.55), box(0.0, 0.62, 0.45, 1.0, 0.30, 0.25)])),
  Kit.painted(grey(0.05), onLift(List.flatten([
    [box(0.0, 0.80, -0.30, 0.50, 0.12, 0.50), box(0.0, 0.92, -0.55, 0.50, 0.50, 0.10), Kit.bar(0.05, v(0.0, 0.90, 0.40), v(0.0, 1.22, 0.16)), box(0.0, 1.22, 0.14, 0.34, 0.03, 0.30)],
    sides |> List.concatMap((s) => [box(s * 0.46, 0.7, 0.50, 0.06, 1.45, 0.06), box(s * 0.46, 1.1, -1.02, 0.06, 1.05, 0.06), box(s * 0.46, 2.12, -0.26, 0.06, 0.05, 1.58)]),
    List.range(6.0) |> List.map((k) => box(0.0, 2.12, -0.94 + 0.28 * k, 0.94, 0.04, 0.06))]))),
  Kit.steel(grey(0.26), onLift(List.flatten([sides |> List.map((s) => box(s * 0.36, 0.06, 0.80, 0.11, 2.35, 0.14)), sides |> List.map((s) => box(s * 0.28, 0.28, 1.45, 0.13, 0.05, 1.2)), [box(0.0, 0.28, 0.90, 0.86, 0.46, 0.05), box(0.0, 2.30, 0.80, 0.84, 0.10, 0.12)]]))),
  Rounds.drums(grey(0.04), onLift(sides |> List.concatMap((s) => [(0.52, 0.30), (-0.82, 0.25)] |> List.map((e) => let (z, r) = e in Kit.bar(2.0 * r, v(s * 0.40, r, z), v(s * 0.58, r, z)))))),
])
let bridge = { y: 7.9, z: 5.4, x0: 0.0 - hall.x + 0.3, x1: part - 0.1 }
let hook = { x: dockMid, y: 5.9 }
let craneScene: Scene.t = Scene.group([
  Kit.steel(c(0.58, 0.40, 0.04), [box((bridge.x0 + bridge.x1) / 2.0, bridge.y, bridge.z - 0.5, bridge.x1 - bridge.x0, 0.55, 0.24), box((bridge.x0 + bridge.x1) / 2.0, bridge.y, bridge.z + 0.5, bridge.x1 - bridge.x0, 0.55, 0.24)]),
  Kit.steel(grey(0.2), [box(hook.x, bridge.y + 0.55, bridge.z, 1.2, 0.35, 1.5), box(bridge.x0, bridge.y - 0.24, mid, 0.3, 0.24, deep), box(bridge.x1, bridge.y - 0.24, mid, 0.3, 0.24, deep)]),
  Kit.glowing(c(1.0, 0.08, 0.04), [box(hook.x, bridge.y - 0.12, bridge.z - 0.62, 0.16, 0.12, 0.10)])])
// What it holds, hung from (0, 0), swinging a little and turning less.
let swung = crate(0.0, -2.55, 0.0, 1.5, 1.35, 1.5, 0.0, 2.0)
let load: Model.t = Model.fromScene(Scene.group([
  cratesScene([swung]), Kit.steel(grey(0.2), [box(0.0, -0.62, 0.0, 0.2, 0.34, 0.16)]),
  Kit.painted(grey(0.06), List.append([box(0.0, -0.4, 0.0, 0.03, 2.95, 0.03)], sides |> List.concatMap((sx) => sides |> List.map((sz) => Kit.bar(0.025, v(0.0, -0.5, 0.0), v(sx * 0.72, -1.2, sz * 0.72))))))]))
let moving = (tts: float): Scene.t => Scene.modelOf(load) |> Scene.rotateY(Angle.radians(0.5 + 0.22 * Math.sin(0.21 * tts))) |> Scene.rotateZ(Angle.radians(0.022 * Math.sin(0.9 * tts))) |> Scene.translate(v(hook.x, hook.y, bridge.z))

// ---- The other bay --------------------------------------------------------------------------------------------

// The last crate stands on end, open to the north, where you come in.
let last = { x: 14.0, z: 3.0, w: 0.98, h: 2.24, d: 0.72 }
let wall = 0.05
let open = last.z + last.d / 2.0
let coffin = List.flatten([[box(last.x, 0.0, last.z - last.d / 2.0 + wall / 2.0, last.w, last.h, wall)], sides |> List.map((s) => box(last.x + s * (last.w - wall) / 2.0, 0.0, last.z, wall, last.h, last.d)), [0.0, last.h - wall] |> List.map((y) => box(last.x, y, last.z, last.w, wall, last.d))])
let padding = box(last.x, wall, last.z - 0.10, last.w - 2.0 * wall, last.h - 2.0 * wall, 0.36)
// Its lid stands beside it, leant back on its corner.
let lean = { tilt: 0.21, x: last.x + 0.86, z: open + 0.16 }
let lid = Parks.beam(v(lean.x, 0.03, lean.z + 0.36), v(lean.x, 2.2, lean.z - 0.105), last.w, 0.05)
// Its name, `up` its face.
let named = let up = 1.55 in v(lean.x + 0.04, up, lean.z + 0.36 - (up - 0.03) * Math.tan(lean.tilt) + 0.036)
let bays = [-8.0, 0.0, 8.0, 16.0] |> List.concatMap((z) => [9.6, 18.4] |> List.map((x) => (x, z)))
let taped = (x: float, z: float, w: float, d: float): List<Parks.Turned> => List.append(sides |> List.map((s) => box(x + s * w / 2.0, 0.0, z, 0.09, apron + 0.024, d)), sides |> List.map((s) => box(x, 0.0, z + s * d / 2.0, w, apron + 0.024, 0.09)))
let otherScene: Scene.t = Scene.group([
  Kit.clad(Finishes.clapboard, wood, [lid, ..coffin]),
  Kit.clad(Finishes.stucco, c(0.24, 0.17, 0.10), sides |> List.concatMap((s) => [box(last.x + s * (last.w / 2.0 - 0.02), 0.0, open, 0.09, last.h, 0.05), box(last.x, if s > 0.0 then last.h - 0.09 else 0.0, open, last.w, 0.09, 0.05)])),
  Kit.clad(Finishes.stucco, c(0.62, 0.47, 0.42), [padding]),
  // Where things stood; and round the last of them, white.
  Kit.painted(c(0.44, 0.35, 0.07), bays |> List.concatMap((e) => let (x, z) = e in taped(x, z, 4.6, 5.6))), Kit.painted(grey(0.62), taped(last.x, last.z + 0.4, 3.6, 3.4)),
])
let lamps = [(true, v(dockMid, 7.2, -6.0)), (false, v(-1.0, 7.2, -6.0)), (true, v(-17.0, 7.2, 12.0)), (true, v(1.0, 7.2, 12.0)), (false, v(-17.0, 7.2, -6.0)), (false, v(dockMid, 7.2, 15.0)), (true, v(last.x, 6.2, last.z + 1.0)), (false, v(last.x, 7.2, 14.0)), (false, v(last.x, 7.2, -8.0))]
let bulbs = (on: bool): List<Parks.Turned> => Kit.flagged(on, lamps) |> List.map((p) => box(Vec3.x(p), Vec3.y(p) - 0.03, Vec3.z(p), 0.40, 0.04, 0.40))
let lampsScene: Scene.t = Scene.group([
  Kit.covered(DoorWorks.shade, Kit.paintTexture, 3.0, c(0.22, 0.27, 0.27), lamps |> List.map((e) => let (_, p) = e in box(Vec3.x(p), Vec3.y(p), Vec3.z(p), 0.95, 0.5, 0.95))),
  Kit.painted(grey(0.08), lamps |> List.map((e) => let (_, p) = e in box(Vec3.x(p), Vec3.y(p) + 0.5, Vec3.z(p), 0.03, hall.h - Vec3.y(p) - 0.5, 0.03))),
  Kit.glowing(c(0.94, 1.0, 0.86), bulbs(true)), Kit.painted(grey(0.28), bulbs(false))])

// ---- What's on the walls ------------------------------------------------------------------------------------------

let trunk = 3.11
// The crane's west-facing runway: conduit stops under it.
let runway = bridge.y - 0.24
let fittings: Fittings.Parts = Fittings.all([
  Fittings.on(Fittings.facingWest(hall.x), [Fittings.conduit([(-7.0, trunk), (17.0, trunk), (17.0, hall.h)]), Fittings.boxed(-7.0, 0.5, trunk), Fittings.boxed(7.4, 0.5, trunk), Fittings.boxed(17.0, 0.5, trunk), Fittings.extinguisher(10.4), Fittings.downpipe(21.5, 9.3)]),
  Fittings.on(Fittings.facingEast(part + 0.1), [Fittings.panel(-10.4, 0.9, hall.h), Fittings.panel(-11.2, 0.9, hall.h), Fittings.conduit([(-14.9, 1.2), (-14.9, trunk), (-11.38, trunk)]), Fittings.switch(-14.9, 1.2),
    Fittings.boxed(-4.6, 0.5, hall.h), Fittings.boxed(5.0, 0.5, hall.h), Fittings.alarm(-17.7), Fittings.grille(-7.4, 5.6, 1.2, 0.7)]),
  Fittings.on(Fittings.facingWest(part - 0.1), [Fittings.panel(4.0, 0.9, runway), Fittings.boxed(6.2, 0.5, runway), Fittings.switch(14.9, 1.2), Fittings.conduit([(14.9, 1.2), (14.9, runway)]), Fittings.alarm(17.7)]),
  Fittings.on(Fittings.facingSouth(hall.z1), [Fittings.boxed(-10.6, 0.5, hall.h), Fittings.grille(-15.0, 2.6, 1.4, 0.8), Fittings.boxed(3.0, 0.5, walk.y - 0.08), Fittings.boxed(11.0, 0.5, walk.y - 0.08)]),
  // The open dock's buttons, wired to its roll.
  Fittings.on(Fittings.facingNorth(hall.z0), [Fittings.buttons(-6.7, 1.3, dock.high + 0.4), Fittings.conduit([(-6.7, dock.high + 0.4), (dock.b + 0.2, dock.high + 0.4)]), Fittings.boxed(10.0, 0.5, hall.h)]),
  // Outside, over the brick: the buttons' wire goes up behind the sign.
  Fittings.on(Fittings.facingSouth(hall.z0 - 0.2), [Fittings.panel(-4.6, 1.12, hall.h - 0.5), Fittings.grille(-7.6, 2.4, 1.6, 0.9), Fittings.buttons(6.3, 1.3, 5.95)]),
  Fittings.on(Fittings.facingSouth(hall.z0 - 0.28), [Fittings.downpipe(21.6, 9.0), Fittings.downpipe(-21.6, 9.0)]),
  Fittings.duct(0.62, hall.h, v(21.1, 7.3, -13.4), v(21.1, 7.3, 21.4)),
  Fittings.sprinklers(hall.h, v(17.4, 8.6, -13.8), v(17.4, 8.6, 21.8)), Fittings.sprinklers(hall.h, v(-3.4, 8.6, -13.8), v(-3.4, 8.6, 21.8)),
  // In the side of a container, on the aisle.
  Fittings.on({ x: -7.202, z: -1.4, yaw: 0.0 - Math.pi / 2.0 }, [Fittings.gashes(0.0, 1.95, 1.5)])])
// From the last crate to the wall, and up.
let prints = Fittings.climb(Fittings.facingWest(hall.x), last.z + 0.9, apron + 0.012, hall.x - last.x - 1.9, hall.h, 5.0)

// ---- The site ------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([buildingScene, cratesScene([carried, ..crates]), cansScene, walksScene, liftScene, craneScene, otherScene, lampsScene, Fittings.scene(fittings),
  Kit.concrete(c(0.34, 0.35, 0.34), [box(0.0, 0.0, mid, 2.0 * hall.x, apron + 0.01, deep)]),
  Kit.painted(c(0.50, 0.39, 0.07), [-11.4, -7.6] |> List.map((x) => box(x, 0.0, -4.0, 0.10, apron + 0.018, 19.0)))]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.32), yard), stencils, Fittings.prints(prints),
  Kit.stains(Asset.texture("ware-you.png"), [Instance.at(named) |> Instance.scaleXYZ(0.84, 0.2625, 1.0) |> Instance.rotateX(Angle.radians(0.0 - lean.tilt))]),
  Kit.stains(Asset.texture("ware-form.png"), [Instance.at(v(last.x, last.h / 2.0, last.z + 0.084)) |> Instance.scaleXYZ(0.86, 2.12, 1.0)]),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, hall.z0 - 0.2, 2.0 * hall.x, 3.6, 0.0), Kit.laid(17.5, apron + 0.009, -19.4, 7.4, 3.8, 0.0)]),
  Kit.stains(Asset.texture("gas-oil.png"), [Kit.laid(dockMid + 0.4, apron + 0.010, -18.0, 2.4, 2.8, 0.5), Kit.laid(-16.4, apron + 0.026, 6.4, 1.7, 1.5, 0.2), Kit.laid(-9.0, apron + 0.026, -3.0, 1.6, 2.0, 1.2)]),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, shell, between, posts, bumpers, [carried, ..crates] |> List.map(solidOf), cans |> List.map(canSolid), [up.ramp], up.rails |> List.map((r) => r.solid), walkRails |> List.map((r) => r.solid), mesh,
  [box(rack.x, 0.0, rackMid, rack.w + 0.1, walk.y - 0.1, rack.bay * rack.bays), box(last.x, 0.0, last.z, last.w, last.h, last.d), box(lean.x, 0.0, lean.z + 0.13, last.w, 2.2, 0.52)],
  onLift([box(0.0, 0.0, 0.0, 1.16, 2.16, 2.2)]), [box(part + 2.5, 0.0, walkIn.z + 0.1, 0.14, walk.y, 0.14), box(landing.x - 0.1, 0.0, landing.z1 - 0.1, 0.14, walk.y, 0.14)]])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: -9.5, y: 6.9, z: -4.0, r: 0.86, g: 1.0, b: 0.84, intensity: 1.5, range: 22.0 },
  { x: -8.0, y: 6.9, z: 13.0, r: 1.0, g: 0.80, b: 0.50, intensity: 1.4, range: 21.0 },
  { x: 14.0, y: 5.6, z: 5.4, r: 0.90, g: 1.0, b: 0.92, intensity: 1.7, range: 15.0 },
  { x: -9.5, y: 4.4, z: -17.5, r: 1.0, g: 0.82, b: 0.54, intensity: 1.8, range: 24.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (-9.5, -12.4, 0.0, 0.06) }
