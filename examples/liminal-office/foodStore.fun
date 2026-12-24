// A superstore with one thing in it: FOOD, in a plain packet, on every shelf.
// The shelves and all on them get bigger as you walk in, and so does the
// queue of trolleys, until a packet is up to your waist. At the end is a
// fridge as big as a room, its door open, with one ordinary carton in it.
//
// One site (kit.fun), all one model. foodStore.mjs makes its signs and packets.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 42.0, d: 62.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.food)

// ---- The store ------------------------------------------------------------------------------

let hall = { x: 13.0, z0: -13.0, z1: 29.6, h: 7.6 }
let thick = 0.4
let top = 8.6
// Its front is glass, `glass` either side of the middle; its doors stand open, `door` either side.
let glass = { x: 6.5, h: 3.4 }
let door = 1.4
let mid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
let outer = Kit.shell(glass.x, glass.h, hall.x, hall.z0, hall.z1, thick, top)
let lining = Kit.shell(glass.x, glass.h, hall.x - 0.06, hall.z0 + 0.06, hall.z1 - 0.06, 0.06, hall.h)
let panes = sides |> List.map((s) => Kit.box(s * (glass.x + door) / 2.0, 0.0, hall.z0 - 0.2, glass.x - door, glass.h, 0.08))
let brow = { w: 16.0, z: hall.z0 - thick - 0.4 }
let posts = sides |> List.map((s) => Kit.box(s * 7.6, 0.0, brow.z - 1.0, 0.4, glass.h + 0.3, 0.4))
// Rows of tubes down the store, one in five out.
let tubes = [-9.6, -4.8, 0.0, 4.8, 9.6] |> List.concatMap((x) => List.range(12.0) |> List.map((k) =>
  (noise(9.0 * x + 5.0 * k + 40.0) > 0.2, Kit.box(x, hall.h - 0.5, hall.z0 + 2.4 + 3.4 * k, 0.16, 0.07, 2.9))))
let storeScene: Scene.t = Scene.group([
  Kit.clad(Finishes.precast, c(0.60, 0.59, 0.55), outer),
  Kit.painted(c(0.70, 0.70, 0.66), lining),
  Kit.clad(Finishes.roofing, grey(0.20), [Kit.box(0.0, top - 0.4, mid, 2.0 * hall.x, 0.2, deep)]),
  // The deck overhead, its joists, and the tubes.
  Kit.painted(grey(0.42), [Kit.box(0.0, hall.h, mid, 2.0 * hall.x, 0.1, deep)]),
  Kit.painted(grey(0.34), List.range(12.0) |> List.map((k) => Kit.box(0.0, hall.h - 0.34, hall.z0 + 0.7 + 3.4 * k, 2.0 * hall.x, 0.34, 0.12))),
  Kit.glowing(c(0.92, 1.0, 0.94), tubes |> Kit.flagged(true)), Kit.painted(grey(0.5), tubes |> Kit.flagged(false)),
  // The band over the way in, and its sign.
  Kit.clad(Finishes.fascia, c(0.06, 0.24, 0.13), [Kit.box(0.0, glass.h + 0.3, brow.z, brow.w, 5.6, 0.8)]),
  Kit.painted(c(0.66, 0.64, 0.58), [Kit.box(0.0, glass.h + 5.9, brow.z, brow.w + 0.3, 0.2, 1.1), Kit.box(0.0, glass.h + 0.05, brow.z - 0.4, brow.w + 0.3, 0.26, 1.9), ..posts]),
  Kit.painted(c(0.66, 0.64, 0.58), [Kit.box(0.0, top, hall.z1 + 0.2, 2.0 * (hall.x + thick) + 0.1, 0.14, 0.56), ..sides |> List.concatMap((s) => [Kit.box(s * (hall.x + 0.2), top, mid, 0.56, 0.14, deep + 0.8), Kit.box(s * (hall.x + 8.0) / 2.0, top, hall.z0 - 0.2, hall.x - 8.0, 0.14, 0.56)])]),
  Kit.picture(Asset.texture("food-sign.png"), 0.0, glass.h + 3.1, brow.z - 0.42, 9.0, 2.8),
  Kit.glowing(c(1.0, 0.98, 0.88), [-5.4, -1.8, 1.8, 5.4] |> List.map((x) => Kit.box(x, glass.h + 0.02, brow.z - 0.7, 1.3, 0.03, 0.3))),
  Kit.painted(grey(0.13), [Kit.box(0.0, glass.h - 0.1, hall.z0 - 0.2, 2.0 * glass.x, 0.1, 0.12), Kit.box(0.0, 2.5, hall.z0 - 0.2, 2.0 * glass.x, 0.08, 0.10),
    ..sides |> List.concatMap((s) => [Kit.box(s * (glass.x + door) / 2.0, 0.0, hall.z0 - 0.2, glass.x - door, 0.32, 0.10),
      ..List.range(5.0) |> List.map((k) => Kit.box(s * (door + (glass.x - door) * k / 4.0), 0.0, hall.z0 - 0.2, 0.07, glass.h, 0.10))])]),
])

// ---- What it sells ----------------------------------------------------------------------------

// How big things are at `z`: right for you by the tills, and up from there.
let grow = { z0: -2.0, z1: 23.0, most: 3.2 }
let sizeAt = (z: float): float => 1.0 + (grow.most - 1.0) * Math.clamp(0.0, 1.0, (z - grow.z0) / (grow.z1 - grow.z0))
// From `z0` on, each `long` of its own size: (its middle, its size).
let steps = (z0: float, long: float): List<(float, float)> =>
  let (_, out) = List.range(24.0) |> List.fold((acc, _k) =>
    let (z, done) = acc in let s = sizeAt(z) in
    if z + long * s > grow.z1 + 0.3 then acc else (z + long * s, List.append([(z + long * s / 2.0, s)], done)), (z0, [])) in out
let bays = steps(grow.z0, 1.2)
// Two runs of shelves either side of the middle aisle, by how far out they
// start: (side, start, bay's middle, size). They deepen outwards, so that aisle stays as wide.
let aisle = 1.7
let runs = sides |> List.concatMap((q) => bays |> List.concatMap((e) => let (z, s) = e in [(q, aisle, z, s), (q, aisle + 0.9 * s + 2.5, z, s)]))
let shelfAt = [0.14, 0.57, 0.97, 1.37, 1.77]
let backs = runs |> List.map((e) => let (q, x, z, s) = e in Kit.box(q * (x + 0.45 * s), 0.0, z, 0.9 * s, 1.80 * s, 1.2 * s))
let shelving = runs |> List.concatMap((e) => let (q, x, z, s) = e in [Kit.box(q * (x + 0.45 * s), 0.0, z, 0.06 * s, 2.15 * s, 1.18 * s), ..shelfAt |> List.indexedMap((j, y) =>
  if j == 0.0 then Kit.box(q * (x + 0.45 * s), 0.0, z, 0.88 * s, y * s, 1.18 * s) else Kit.box(q * (x + 0.45 * s), (y - 0.03) * s, z, 0.84 * s, 0.03 * s, 1.18 * s))])
// A packet `w` × `h` × `d` stood on `y`.
let packs = runs |> List.concatMap((e) => let (q, x, z, s) = e in sides |> List.concatMap((f) => shelfAt |> List.indexedMap((j, y) => (j, y)) |> List.concatMap((row) => let (j, y) = row in
  let kind = noise(7.0 * z + 3.0 * j + 17.0 * x + 5.0 * q + 2.0 * f) in
  let n = if q * f < 0.0 && x < 2.0 then 4.0 else 3.0 in
  List.range(n) |> List.concatMap((k) =>
    let r = noise(31.0 * z + 11.0 * j + 7.0 * k + 5.0 * q + 3.0 * f + x) in
    if r > 0.93 then [] else
      [(kind, Parks.turned(q * (x + 0.45 * s) + f * (0.28 + 0.03 * r) * s, z + ((k + 0.5) / n - 0.5) * 1.14 * s, y * s, (y + 0.27 + 0.05 * kind) * s, 0.18 * s, 0.90 / n * s, 0.10 * (r - 0.5)))]))))
let pack = (tint: Color.t, bs: List<Parks.Turned>): Scene.t =>
  Scene.cube() |> Scene.litTexture(Asset.texture("food-pack.png")) |> Scene.instanced(bs |> List.map((b) => Parks.instanceOf(b) |> Instance.tint(tint)))
let shades = [(0.0, c(0.92, 0.92, 0.90)), (1.0, c(0.92, 0.84, 0.58)), (2.0, c(0.62, 0.78, 0.90))]
let packsOf = (shade: float): List<Parks.Turned> => packs |> List.filter((e) => let (kind, _) = e in Math.floor(3.0 * kind) == shade) |> List.map((e) => let (_, b) = e in b)
// A stack of them by the way in, square, five high.
let stack = List.range(5.0) |> List.concatMap((j) => let n = 5.0 - j in List.range(n) |> List.concatMap((a) => List.range(n) |> List.map((b) =>
  Kit.box(5.4 + 0.27 * (a - (n - 1.0) / 2.0), floor + 0.30 * j, -10.4 + 0.27 * (b - (n - 1.0) / 2.0), 0.24, 0.30, 0.24))))
let hung = [(0.0, 1.5), (-5.2, 1.5), (5.2, 1.5), (0.0, 12.0)]
let goodsScene: Scene.t = Scene.group([
  Kit.painted(c(0.50, 0.50, 0.46), shelving),
  Scene.group(shades |> List.map((e) => let (shade, tint) = e in pack(tint, packsOf(shade)))),
  pack(c(0.92, 0.92, 0.90), stack),
  // Every aisle's sign.
  Scene.group(hung |> List.map((e) => let (x, z) = e in Kit.picture(Asset.texture("food-aisle.png"), x, 5.2, z - 0.04, 2.2, 0.75))),
  Kit.painted(grey(0.12), hung |> List.concatMap((e) => let (x, z) = e in [Kit.box(x, 4.80, z, 2.26, 0.80, 0.05), ..sides |> List.map((s) => Kit.box(x + 0.9 * s, 5.6, z, 0.02, hall.h - 5.6, 0.02))])),
])

// ---- The tills ----------------------------------------------------------------------------------

let tillZ = -7.6
let tillsAt = [-9.0, -6.2, -3.4, 3.0, 5.8, 8.6]
let open = -3.4
let counters = tillsAt |> List.map((x) => Kit.box(x, 0.0, tillZ, 0.8, 0.88, 3.0))
let poles = tillsAt |> List.map((x) => Kit.box(x + 0.34, 0.88, tillZ - 0.3, 0.05, 1.7, 0.05))
let stands = tillsAt |> List.map((x) => Kit.box(x + 0.58, 0.0, tillZ - 0.2, 0.36, 0.60, 0.36))
let tillScene: Scene.t = Scene.group([
  Kit.painted(c(0.40, 0.39, 0.35), counters), Kit.steel(grey(0.55), poles), Kit.painted(grey(0.10), stands),
  Kit.painted(grey(0.05), tillsAt |> List.map((x) => Kit.box(x, 0.88, tillZ + 0.6, 0.56, 0.03, 1.7))),
  Kit.steel(grey(0.55), tillsAt |> List.concatMap((x) => [Kit.box(x, 0.88, tillZ - 0.9, 0.76, 0.04, 1.1)])),
  Kit.painted(grey(0.10), tillsAt |> List.concatMap((x) => [Kit.box(x + 0.22, 0.92, tillZ - 0.34, 0.26, 0.42, 0.08)])),
  // One of them is open.
  Kit.painted(grey(0.36), tillsAt |> List.filter((x) => x != open) |> List.map((x) => Kit.box(x + 0.34, 2.58, tillZ - 0.3, 0.30, 0.34, 0.30))),
  Kit.glowing(c(0.45, 1.0, 0.55), [Kit.box(open + 0.34, 2.58, tillZ - 0.3, 0.30, 0.34, 0.30)]),
  pack(c(0.92, 0.92, 0.90), [0.0, 0.5, 1.0] |> List.map((k) => Kit.box(open, 0.91, tillZ + 0.1 + k, 0.24, 0.30, 0.18))),
])

// A trolley's wires, wheels and handle, `s` times its size, headed `f` along z.
type Trolley = { x: float, y: float, z: float, s: float, f: float }
let part = (t: Trolley, x: float, y: float, z: float, w: float, h: float, d: float): Parks.Turned => Kit.box(t.x + x * t.s, t.y + y * t.s, t.z + z * t.f * t.s, w * t.s, h * t.s, d * t.s)
let wires = (t: Trolley): List<Parks.Turned> => List.flatten([
  sides |> List.concatMap((s) => [part(t, 0.24 * s, 0.13, 0.0, 0.03, 0.03, 0.88), part(t, 0.26 * s, 0.13, -0.42, 0.03, 0.89, 0.03),
    ..List.append([0.46, 0.70, 0.93] |> List.map((y) => part(t, 0.27 * s, y, 0.02, 0.018, 0.018, 0.86)), List.range(5.0) |> List.map((k) => part(t, 0.27 * s, 0.46, -0.30 + 0.18 * k, 0.012, 0.48, 0.012)))]),
  [0.46, 0.70, 0.93] |> List.map((y) => part(t, 0.0, y, 0.45, 0.54, 0.018, 0.018)), [-0.14, 0.0, 0.14] |> List.concatMap((x) => [part(t, x, 0.46, 0.45, 0.012, 0.48, 0.012), part(t, x, 0.455, 0.02, 0.012, 0.012, 0.86)]),
  [part(t, 0.0, 0.13, 0.44, 0.51, 0.03, 0.03), part(t, 0.0, 0.62, -0.41, 0.54, 0.018, 0.018)]])
let wheels = (t: Trolley): List<Parks.Turned> => sides |> List.concatMap((s) => sides |> List.map((e) => part(t, 0.24 * s, 0.0, 0.40 * e, 0.035, 0.135, 0.12)))
let handle = (t: Trolley): Parks.Turned => part(t, 0.0, 1.0, -0.45, 0.60, 0.045, 0.045)
let around = (t: Trolley): Parks.Turned => part(t, 0.0, 0.0, 0.0, 0.60, 1.04, 0.96)
// They queue for it, up the middle aisle: one packet each, and nobody.
let queue = List.append(bays, [3.5, 2.5, 1.5, 0.5] |> List.map((k) => (grow.z0 - 1.2 * k, 1.0)))
  |> List.map((e) => let (z, s) = e in { x: 0.30 * s - 1.5, y: floor, z: z, s: s, f: -1.0 })
// Outside, one to a parking space.
let spaces = { z: -23.0, long: 5.0, wide: 2.6, at: [-7.8, -5.2, -2.6, 2.6, 5.2, 7.8] }
let parked = spaces.at |> List.map((x) => { x: x, y: apron, z: spaces.z, s: 1.0, f: 1.0 })
let trolleys = List.append(parked, queue)
let trolleyScene: Scene.t = Scene.group([
  Kit.steel(grey(0.62), trolleys |> List.concatMap(wires)), Kit.painted(grey(0.06), trolleys |> List.concatMap(wheels)), Kit.painted(c(0.10, 0.42, 0.22), trolleys |> List.map(handle)),
  pack(c(0.92, 0.92, 0.90), queue |> List.map((t) => part(t, 0.04, 0.475, 0.18, 0.24, 0.32, 0.18))),
])

// ---- The cold things -------------------------------------------------------------------------------

// Freezers down both walls, lit, with nothing in them.
let freezers = sides |> List.concatMap((s) => List.range(9.0) |> List.map((k) => Kit.box(s * (hall.x - 0.45), 0.0, -4.4 + 2.7 * k, 0.78, 2.2, 2.68)))
let face = (b: Parks.Turned, out: float): float => b.x - (if b.x > 0.0 then 1.0 else -1.0) * (0.39 + out)
let fridge = { x: 1.5, z0: 26.2, z1: hall.z1 - 0.1, h: 6.9, wall: 0.16, floor: 0.14, split: 4.7 }
let fridgeMid = (fridge.z0 + fridge.z1) / 2.0
let fridgeDeep = fridge.z1 - fridge.z0
let casing = [Kit.box(0.0, 0.0, fridge.z1 - 0.08, 2.0 * fridge.x, fridge.h, 0.16), Kit.box(0.0, fridge.split, fridgeMid, 2.0 * fridge.x, fridge.h - fridge.split, fridgeDeep),
  ..sides |> List.map((s) => Kit.box(s * (fridge.x - fridge.wall / 2.0), 0.0, fridgeMid, fridge.wall, fridge.h, fridgeDeep))]
let sill = Kit.box(0.0, 0.0, fridgeMid, 2.0 * fridge.x, fridge.floor, fridgeDeep)
// Its door, wide open, with its racks.
let leaf = Kit.box(fridge.x + 0.10, 0.10, fridge.z0 - 1.45, 0.20, fridge.split - 0.12, 2.86)
let racks = [0.45, 1.75, 3.05] |> List.map((y) => Kit.box(leaf.x - 0.28, y, leaf.z, 0.36, 0.5, 2.5))
let carton = Kit.box(0.0, fridge.floor, fridgeMid + 0.2, 0.095, 0.20, 0.095)
let coldScene: Scene.t = Scene.group([
  Kit.painted(grey(0.16), freezers),
  Kit.glowing(c(0.62, 0.80, 0.86), freezers |> List.concatMap((b) => sides |> List.map((e) => Kit.box(face(b, 0.005), 0.30, b.z + 0.66 * e, 0.01, 1.72, 1.18)))),
  Kit.painted(grey(0.10), freezers |> List.concatMap((b) => [Kit.box(face(b, 0.02), 0.26, b.z, 0.04, 1.80, 0.07), ..[0.70, 1.10, 1.50] |> List.map((y) => Kit.box(face(b, 0.015), y, b.z, 0.02, 0.022, 2.5))])),
  Kit.steel(grey(0.55), freezers |> List.concatMap((b) => sides |> List.map((e) => Kit.box(face(b, 0.05), 0.75, b.z + 0.10 * e, 0.03, 0.8, 0.03)))),
  Kit.painted(c(0.80, 0.82, 0.80), [sill, leaf, ..casing]),
  Kit.painted(c(0.86, 0.90, 0.92), racks),
  Kit.steel(grey(0.6), [Kit.box(leaf.x + 0.18, 1.6, leaf.z - 1.1, 0.10, 1.9, 0.10), Kit.box(-1.1, fridge.split + 0.35, fridge.z0 - 0.12, 0.10, 1.3, 0.10)]),
  // The seam of the freezer over it, its shelves' runners, and its light.
  Kit.painted(grey(0.20), [Kit.box(0.0, fridge.split + 0.02, fridge.z0 - 0.01, 2.0 * fridge.x, 0.04, 0.03)]),
  Kit.painted(c(0.62, 0.68, 0.72), [2.4, 3.2, 4.0] |> List.concatMap((y) => sides |> List.map((s) => Kit.box(s * (fridge.x - 0.20), y, fridgeMid, 0.10, 0.07, fridgeDeep - 0.5)))),
  Kit.glowing(c(0.90, 0.97, 1.0), [Kit.box(0.0, fridge.split - 0.16, fridgeMid, 1.1, 0.12, 1.1)]),
  pack(c(1.0, 1.0, 1.0), [carton]), Kit.painted(c(0.92, 0.92, 0.90), [Kit.box(carton.x, fridge.floor + 0.20, carton.z, 0.095, 0.025, 0.055), Kit.box(carton.x, fridge.floor + 0.225, carton.z, 0.095, 0.035, 0.012)]),
])

// ---- On its walls ----------------------------------------------------------------------------------

// The sockets grow with the shelves.
let socketAt = (z: float): Fittings.Parts =>
  let s = sizeAt(z) in Fittings.outlet(0.0, 0.35) |> Fittings.mapped(List.map((b) => Kit.box(z + b.x * s, (b.y - b.h / 2.0) * s, b.z * s, b.w * s, b.h * s, b.d * s)))
// Down a side: conduit over the freezers, a drop to every other one.
let down = (w: Fittings.Wall, s: float): Fittings.Parts => Fittings.on(w, List.flatten([
  [Fittings.conduit([(s * (hall.z0 + 0.06), 3.0), (s * (hall.z1 - 0.06), 3.0)]), Fittings.extinguisher(s * -11.9), Fittings.alarm(s * -11.4), Fittings.grille(s * 9.0 - 0.8, 4.6, 1.6, 0.8)],
  List.range(5.0) |> List.map((k) => let z = s * (-4.4 + 5.4 * k) in Fittings.conduit([(z, 3.0), (z, 2.2)]))]))
let lined = hall.x - 0.06
let fittings: Fittings.Parts = Fittings.all([
  down(Fittings.facingWest(lined), 1.0), down(Fittings.facingEast(0.0 - lined), -1.0),
  Fittings.on(Fittings.facingWest(lined), [Fittings.panel(-9.4, 0.9, 3.0), Fittings.panel(-8.6, 0.9, 3.0), socketAt(-7.4), socketAt(19.6), socketAt(24.6)]),
  Fittings.on({ Fittings.facingEast(0.0 - lined) with z: -7.4 }, [Fittings.outlet(0.0, 0.35)]), Fittings.on(Fittings.facingSouth(hall.z1 - 0.06), [Fittings.panel(5.2, 0.9, 5.0), Fittings.grille(-8.0, 4.4, 2.0, 0.9)]),
  // Under the tubes: ducts by the tills, and a sprinkler main over the freezers.
  Fittings.duct(0.6, hall.h - 0.34, v(0.0 - lined, 6.7, -10.9), v(lined, 6.7, -10.9)), Fittings.duct(0.6, hall.h - 0.34, v(0.0 - lined, 6.7, -0.8), v(lined, 6.7, -0.8)),
  Fittings.sprinklers(hall.h - 0.34, v(-11.8, 7.0, hall.z0 + 0.06), v(-11.8, 7.0, hall.z1 - 0.06)), Fittings.sprinklers(hall.h - 0.34, v(11.8, 7.0, hall.z0 + 0.06), v(11.8, 7.0, hall.z1 - 0.06)),
  // Outside.
  Fittings.on(Fittings.facingSouth(hall.z0 - thick), [Fittings.panel(11.6, 0.9, top), Fittings.downpipe(-12.8, top)]),
  Fittings.on(Fittings.facingEast(hall.x + thick), [Fittings.downpipe(-6.0, top), Fittings.downpipe(-22.0, top), Fittings.grille(-14.0, 3.2, 2.0, 1.0)]), Fittings.on(Fittings.facingWest(0.0 - hall.x - thick), [Fittings.downpipe(6.0, top), Fittings.downpipe(22.0, top), Fittings.grille(14.0, 3.2, 2.0, 1.0)])])

// ---- The site ------------------------------------------------------------------------------------------

let bayLines = sides |> List.concatMap((s) => List.range(4.0) |> List.map((k) => Kit.box(s * (1.3 + spaces.wide * k), 0.0, spaces.z, 0.1, apron + 0.006, spaces.long)))
let still: Model.t = Model.fromScene(Scene.group([storeScene, goodsScene, tillScene, trolleyScene, coldScene, Fittings.scene(fittings), Kit.painted(grey(0.62), bayLines),
  Kit.clad(Finishes.tiles, c(0.66, 0.66, 0.60), [Kit.box(0.0, 0.0, mid, 2.0 * hall.x, floor, deep + 0.8)])]))
let marks: Scene.t = Scene.group([
  Kit.concrete(c(0.24, 0.24, 0.25), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, brow.z, 2.0 * hall.x, 4.0, 0.0), ..parked |> List.map((t) => Kit.laid(t.x, apron + 0.009, t.z, 1.0, 1.4, 0.0))]),
  Glass.panesOf(panes |> List.map((b) => Kit.hung(b.x, glass.h, b.z - 0.04, b.w, glass.h))),
])
let solids: List<Parks.Turned> = List.flatten([yard, outer, panes, posts, backs, counters, poles, stands, trolleys |> List.map(around), freezers, casing, [sill, leaf, Kit.box(5.4, 0.0, -10.4, 1.4, 1.5, 1.4)], racks])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: -11.2, y: 6.8, z: 4.0, r: 0.92, g: 1.0, b: 0.94, intensity: 1.2, range: 34.0 },
  { x: 11.2, y: 6.8, z: 4.0, r: 0.92, g: 1.0, b: 0.94, intensity: 1.2, range: 34.0 },
  { x: 0.0, y: 2.6, z: 25.6, r: 0.86, g: 0.95, b: 1.0, intensity: 1.4, range: 10.0 },
  { x: 0.0, y: 3.1, z: -14.6, r: 1.0, g: 0.97, b: 0.86, intensity: 1.4, range: 28.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (0.6, -10.6, 0.0, 0.02) }
