// The motel: two storeys of one room, twenty times. Every door is number 6;
// three stand open, and inside each is the same bed, the same lamp (on in
// one), and the same picture (of this motel). Stairs go up to the gallery.
//
// One site (kit.fun): all that stands still is one model. motel.mjs makes the
// motel-*.png.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Building.noise
let size: Kit.Plot = { w: 44.0, d: 36.0 }

let apron = Kit.apron
let slab = Kit.slab(size, IslandLayout.sinkOf.motel)
let pink = c(0.56, 0.42, 0.38)
let teal = c(0.06, 0.20, 0.21)
let wood = c(0.17, 0.10, 0.06)
let black = grey(0.03)

// ---- The rooms ------------------------------------------------------------------------

// Where they stand: `z` is the front wall's, `deep` its rooms' depth, `walk`
// the walk's and the gallery's outer edge; `low` and `high` the two floors.
let wing = { z: 10.5, deep: 6.0, walk: 8.4, low: 0.15, high: 3.23 }
let pitch = 4.0
let count = 10.0
let long = pitch * count
let columnX = (k: float): float => pitch * (k - (count - 1.0) / 2.0)
let tall = 2.8
type Room = { x: float, y: float, isOpen: bool, isLit: bool }
// The first of the open ones is lit; the others' lamps are out.
let rooms: List<Room> = [(wing.low, [5.0, 7.0]), (wing.high, [8.0])] |> List.concatMap((e) =>
  let (y, opened) = e in
  List.range(count) |> List.map((k) =>
    let isOpen = opened |> List.any((o) => o == k) in
    { x: columnX(k), y: y, isOpen: isOpen, isLit: if isOpen then y == wing.low && k == 5.0 else noise(40.0 + 10.0 * y + k) < 0.4 }))
let openRooms = rooms |> List.filter((r) => r.isOpen)

// A room's parts, its front wall across the origin, the room behind (north).
// The wall leaves a door, its middle at `doorX`, and a window.
let doorX = -0.8
let frontWall = [Kit.box(-1.75, 0.0, 0.0, 0.5, tall, 0.3), Kit.box(0.15, 0.0, 0.0, 0.5, tall, 0.3), Kit.box(1.85, 0.0, 0.0, 0.3, tall, 0.3),
                 Kit.box(1.05, 0.0, 0.0, 1.4, 0.85, 0.3), Kit.box(0.0, 2.3, 0.0, 4.0, tall - 2.3, 0.3)]
let window = Kit.box(1.05, 0.85, 0.08, 1.3, 1.45, 0.05)
let sides = [-1.95, 1.95] |> List.map((x) => Kit.box(x, 0.0, wing.deep / 2.0, 0.1, tall, wing.deep - 0.3))
let back = Kit.box(0.0, 0.0, wing.deep - 0.1, 4.0, tall, 0.2)
let bed = Kit.box(0.75, 0.0, 4.72, 1.5, 0.55, 2.0)
let stand = Kit.box(-0.32, 0.0, 5.45, 0.5, 0.6, 0.5)
let openDoor = Kit.box(-1.44, 0.0, 0.81, 0.05, 2.25, 1.34)

let front: Scene.t = Scene.group([
  Kit.clad(Finishes.stucco, pink, frontWall),
  Kit.painted(grey(0.36), [Kit.box(1.05, 0.80, -0.17, 1.46, 0.06, 0.12), Kit.box(1.05, 2.27, -0.13, 1.36, 0.05, 0.08), Kit.box(0.39, 0.85, -0.13, 0.05, 1.45, 0.08),
    Kit.box(1.71, 0.85, -0.13, 0.05, 1.45, 0.08), Kit.box(1.05, 0.85, -0.13, 0.04, 1.45, 0.06),
    Kit.box(-1.5, 0.0, -0.06, 0.07, 2.3, 0.22), Kit.box(-0.1, 0.0, -0.06, 0.07, 2.3, 0.22), Kit.box(doorX, 2.26, -0.06, 1.46, 0.07, 0.22)]),
  // The air conditioner; a mat; a lamp by the door.
  Kit.steel(grey(0.52), [Kit.box(1.05, 0.22, -0.30, 0.95, 0.46, 0.34)]),
  Kit.painted(black, [Kit.box(doorX, 0.0, -0.55, 0.95, 0.015, 0.55), Kit.box(-1.72, 2.02, -0.22, 0.13, 0.05, 0.16),
    ..List.range(5.0) |> List.map((k) => Kit.box(1.05, 0.28 + 0.075 * k, -0.475, 0.85, 0.03, 0.02))]),
  Kit.glowing(c(1.0, 0.80, 0.48), [Kit.box(-1.72, 1.84, -0.22, 0.11, 0.17, 0.12)]),
])
let six = (x: float, y: float, z: float): Scene.t => Kit.picture(Asset.texture("motel-six.png"), x, y, z, 0.32, 0.32)
let shutDoor: Scene.t = Scene.group([
  Kit.painted(teal, [Kit.box(doorX, 0.0, 0.05, 1.34, 2.26, 0.08)]),
  Kit.painted(c(0.09, 0.26, 0.27), [Kit.box(doorX, 1.12, 0.0, 0.95, 0.42, 0.03), Kit.box(doorX, 0.25, 0.0, 0.95, 0.75, 0.03)]),
  Kit.painted(c(0.48, 0.38, 0.18), [Kit.box(-0.27, 1.0, -0.04, 0.05, 0.12, 0.1)]),
  six(doorX, 1.80, 0.004),
])
let curtain: Scene.t = Kit.picture(Asset.texture("motel-curtain.png"), 1.05, 1.575, 0.05, 1.3, 1.45)
// The room behind every door, its lamp on or out.
let inside = (isLit: bool): Scene.t =>
  let shade = [Kit.box(stand.x, 0.85, stand.z, 0.3, 0.30, 0.3)] in Scene.group([
  Kit.clad(Finishes.stucco, c(0.46, 0.37, 0.27), [back, ..sides]),
  Kit.painted(c(0.40, 0.36, 0.30), [Kit.box(0.0, tall - 0.04, wing.deep / 2.0, 4.0, 0.04, wing.deep)]),
  Kit.painted(c(0.22, 0.09, 0.08), [Kit.box(0.0, 0.0, wing.deep / 2.0 + 0.1, 3.9, 0.02, wing.deep - 0.2)]),
  Kit.painted(c(0.34, 0.12, 0.10), [Kit.box(bed.x, 0.14, bed.z, bed.w, 0.40, bed.d)]),
  Kit.painted(c(0.68, 0.64, 0.55), [Kit.box(bed.x - 0.36, 0.54, 5.42, 0.62, 0.13, 0.42), Kit.box(bed.x + 0.36, 0.54, 5.42, 0.62, 0.13, 0.42), Kit.box(bed.x, 0.541, 4.95, 1.5, 0.02, 0.35)]),
  Kit.painted(wood, [stand, Kit.box(bed.x, 0.3, 5.75, 1.7, 0.85, 0.08), Kit.box(1.6, 0.0, 1.4, 0.5, 0.75, 1.3)]),
  if isLit then Kit.glowing(c(1.0, 0.78, 0.46), shade) else Kit.painted(c(0.55, 0.48, 0.36), shade),
  Kit.painted(black, [Kit.box(stand.x, 0.6, stand.z, 0.06, 0.25, 0.06), Kit.box(1.6, 0.75, 1.4, 0.45, 0.48, 0.62)]),
  Kit.picture(Asset.texture("motel-picture.png"), bed.x, 1.75, 5.79, 0.96, 0.72),
  // The bathroom's door, shut; someone left its light on.
  Kit.painted(c(0.50, 0.46, 0.38), [Kit.box(-1.3, 0.03, 5.77, 0.85, 2.1, 0.06)]),
  Kit.painted(c(0.40, 0.36, 0.29), [Kit.box(-1.3, 0.25, 5.735, 0.55, 0.72, 0.02), Kit.box(-1.3, 1.15, 5.735, 0.55, 0.78, 0.02)]),
  Kit.glowing(c(0.95, 1.0, 0.92), [Kit.box(-1.3, 0.021, 5.755, 0.82, 0.02, 0.04)]),
  // The door, swung in, its number to the wall.
  Kit.painted(teal, [openDoor]), six(0.0, 0.0, 0.0) |> Scene.rotateY(90deg) |> Scene.translate(v(openDoor.x - 0.03, 1.80, openDoor.z)), Kit.painted(c(0.48, 0.38, 0.18), [Kit.box(-1.39, 1.0, 1.36, 0.08, 0.05, 0.12)]),
])
let roomScene = (r: Room): Scene.t => Scene.group([
  front, if r.isOpen then inside(r.isLit) else shutDoor,
  if r.isLit then curtain else Kit.painted(c(0.09, 0.09, 0.13), [window]),
]) |> Scene.translate(v(r.x, r.y, wing.z))
let solidsOf = (r: Room): List<Parks.Turned> =>
  (if r.isOpen then List.flatten([frontWall, sides, [window, back, bed, stand, openDoor, Kit.box(1.6, 0.0, 1.4, 0.5, 1.23, 1.3)]])
   else [Kit.box(0.0, 0.0, wing.deep / 2.0 - 0.075, pitch, tall, wing.deep + 0.15)]) |> List.map((b) => b |> Kit.shift(r.x, r.y, wing.z))

// ---- The wing --------------------------------------------------------------------------

let middle = (wing.walk + wing.z + wing.deep) / 2.0
let across = wing.z + wing.deep - wing.walk
let walk = Kit.box(0.0, 0.0, middle, long + 0.6, wing.low, across)
let gallery = Kit.box(0.0, wing.low + tall, middle, long + 0.6, wing.high - wing.low - tall, across)
let ends = [-1.0, 1.0] |> List.map((s) => Kit.box(s * (long / 2.0 + 0.12), 0.0, wing.z + wing.deep / 2.0, 0.25, wing.high + tall, wing.deep + 0.3))
let posts = List.range(count + 1.0) |> List.map((k) => Kit.box(columnX(k - 0.5), 0.0, wing.walk + 0.1, 0.1, wing.high + tall, 0.1))

// Up to the gallery: `steps` up from the lot to a landing, each a block down
// to the ground.
let stair = { x: -10.0, z: 7.8, w: 1.2, going: 0.28, steps: 17.0 }
let riser = (wing.high - apron) / (stair.steps + 1.0)
let landing = Kit.box(stair.x, 0.0, stair.z, stair.w, wing.high, stair.w)
let stepAt = (k: float): float => stair.x - stair.w / 2.0 - stair.going * (stair.steps - k - 0.5)
let treads = List.range(stair.steps) |> List.map((k) => Kit.box(stepAt(k), 0.0, stair.z, stair.going, apron + riser * (k + 1.0), stair.w))
let machine = Kit.box(12.0, wing.low, wing.z - 0.56, 0.92, 1.65, 0.75)
let ramp = Kit.ramp(v(stepAt(-1.5), apron, stair.z), v(stair.x - stair.w / 2.0, wing.high, stair.z), stair.w)
let railZ = wing.walk + 0.1
// The gallery's rail, open at the landing, and across its ends; the landing's;
// the stair's own, either side.
let runs = let (l, r) = (stair.x - stair.w / 2.0, stair.x + stair.w / 2.0) in let e = long / 2.0 in [(0.0 - e, l), (r, e)]
let rails = List.append(runs |> List.map((e) => let (a, b) = e in Kit.box((a + b) / 2.0, wing.high, railZ, b - a, 1.0, 0.05)),
  [Kit.box(stair.x, wing.high, stair.z - 0.57, stair.w, 1.0, 0.05), Kit.box(stair.x + 0.57, wing.high, stair.z, 0.05, 1.0, stair.w),
   ..[-1.0, 1.0] |> List.map((s) => Kit.box(s * long / 2.0, wing.high, (railZ + wing.z) / 2.0, 0.05, 1.0, wing.z - railZ))])
let stairSides = [stair.z - 0.57, stair.z + 0.57]
let stairRails = stairSides |> List.map((z) => Parks.beam(v(stepAt(0.0), 0.7, z), v(stepAt(stair.steps - 0.5), wing.high + 0.5, z), 0.05, 0.9))

// A rail's top, foot and bars.
let railing = (b: Parks.Turned): List<Parks.Turned> =>
  let (y, along) = (b.y - b.h / 2.0, Math.max(b.w, b.d)) in
  let n = Math.floor(along / 0.2) in
  List.append([Kit.box(b.x, y + 0.95, b.z, b.w, 0.05, b.d), Kit.box(b.x, y + 0.08, b.z, b.w, 0.04, b.d)],
    List.range(n) |> List.map((k) => let t = along * ((k + 0.5) / n - 0.5) in
      Kit.box(b.x + (if b.w > b.d then t else 0.0), y + 0.08, b.z + (if b.w > b.d then 0.0 else t), 0.02, 0.9, 0.02)))
let wingScene: Scene.t =
  let roof = wing.high + tall in
  let eave = wing.walk - 0.3 in
  Scene.group([
    Scene.group(rooms |> List.map(roomScene)),
    Kit.concrete(grey(0.56), [walk, gallery, landing, ..treads]),
    Kit.clad(Finishes.stucco, pink, [Kit.box(0.0, 0.0, wing.z + wing.deep + 0.05, long, roof, 0.1), ..ends]),
    Kit.clad(Finishes.roofing, grey(0.22), [Kit.box(0.0, roof + 0.02, (eave + wing.z + wing.deep + 0.3) / 2.0, long + 1.2, 0.14, wing.z + wing.deep + 0.3 - eave)]),
    Kit.clad(Finishes.fascia, c(0.52, 0.48, 0.42), [Kit.box(0.0, roof - 0.16, eave, long + 1.2, 0.42, 0.12)]),
    Kit.glowing(c(1.0, 0.24, 0.5), [Kit.box(0.0, roof + 0.28, eave, long + 1.2, 0.05, 0.05)]),
    Kit.steel(grey(0.48), posts),
    Kit.painted(grey(0.16), List.concatMap(railing, rails)),
    Kit.painted(grey(0.16), stairSides |> List.concatMap((z) => [0.45, 0.0] |> List.map((up) => Kit.bar(0.05, v(stepAt(0.0), 0.7 + up, z), v(stepAt(stair.steps - 0.5), wing.high + 0.5 + up, z))))),
    Kit.painted(grey(0.16), stairSides |> List.concatMap((z) => List.range(8.0) |> List.map((k) => Kit.box(stepAt(2.0 * k), apron + riser * (2.0 * k + 1.0), z, 0.03, 0.95, 0.03)))),
    // A machine under the gallery, still selling.
    Kit.steel(c(0.34, 0.07, 0.07), [machine]),
    Kit.picture(Asset.texture("gas-shelves.png"), machine.x - 0.1, 1.1, machine.z - 0.385, 0.6, 1.15),
    Kit.glowing(c(0.4, 0.9, 0.6), [Kit.box(machine.x + 0.32, 1.35, machine.z - 0.39, 0.12, 0.2, 0.02)]),
  ])

// ---- The lot ---------------------------------------------------------------------------

let cars: List<Cars.Parked> = [(-1.5, 0.02, 1.0), (7.3, -0.03, 5.0), (16.1, 0.05, 2.0)] |> List.map((e) =>
  let (x, yaw, paint) = e in { x: x, y: apron, z: 5.0, yaw: yaw, paint: paint })
let bays = List.range(10.0) |> List.map((k) => Kit.box(-5.9 + 2.93 * k, 0.0, 5.0, 0.1, apron + 0.006, 5.0))
let stops = List.range(9.0) |> List.map((k) => Kit.box(-4.43 + 2.93 * k, apron, 7.7, 1.7, 0.13, 0.16))

// One lamp over the lot, on a pole between two bays.
let lamp = { x: -2.97, y: 5.4, z: 1.9 }
let pole = Kit.box(lamp.x, 0.0, lamp.z, 0.14, lamp.y + 0.1, 0.14)
let poleFoot = Kit.box(lamp.x, 0.0, lamp.z, 0.5, 0.45, 0.5)
let poleScene: Scene.t = Scene.group([
  Kit.steel(grey(0.34), [pole, Kit.box(lamp.x, lamp.y + 0.05, lamp.z + 0.3, 0.42, 0.14, 0.95)]), Kit.concrete(grey(0.6), [poleFoot]),
  Kit.glowing(c(1.0, 0.80, 0.50), [Kit.box(lamp.x, lamp.y, lamp.z + 0.4, 0.32, 0.06, 0.6)]),
])

let sign = { x: 9.0, z: -9.5 }
let signPosts = [-2.4, 2.4] |> List.map((dx) => Kit.box(sign.x + dx, 0.0, sign.z, 0.3, 9.2, 0.3))
let planter = Kit.box(sign.x, 0.0, sign.z, 6.4, 0.5, 1.6)
let signScene: Scene.t = Scene.group([
  Kit.steel(grey(0.30), signPosts),
  Kit.steel(c(0.32, 0.11, 0.13), [Kit.box(sign.x, 7.0, sign.z, 8.6, 3.0, 0.55)]),
  Kit.steel(c(0.10, 0.22, 0.24), [Kit.box(sign.x, 4.9, sign.z, 7.0, 1.8, 0.45)]),
  Kit.picture(Asset.texture("motel-sign.png"), sign.x, 8.5, sign.z - 0.29, 8.2, 2.73),
  Kit.clad(Finishes.splitface, c(0.36, 0.22, 0.18), [planter]),
  Kit.painted(c(0.10, 0.08, 0.06), [Kit.box(sign.x, 0.5, sign.z, 6.1, 0.01, 1.3)]),
])
// Now and then VACANCY stutters.
let vacancy = (tts: float): Scene.t => Kit.picture(
  if noise(Math.floor(tts / 1.5) + 500.0) < 0.2 && noise(Math.floor(tts * 9.0)) < 0.45 then Asset.texture("motel-vacancy-off.png") else Asset.texture("motel-vacancy.png"),
  sign.x, 5.8, sign.z - 0.24, 6.6, 1.65)

// The pool: lit, full, and locked. Its water stands a hand over the lot.
let pool = { x: -10.5, z: -6.0, w: 9.0, d: 4.5 }
let basin = Kit.box(pool.x, 0.0, pool.z, pool.w + 0.8, 0.2, pool.d + 0.8)
let fences =
  let (w, d) = (pool.w + 5.0, pool.d + 4.2) in
  List.append([-1.0, 1.0] |> List.map((s) => Kit.box(pool.x, apron, pool.z + s * d / 2.0, w, 1.0, 0.05)),
    [-1.0, 1.0] |> List.map((s) => Kit.box(pool.x + s * w / 2.0, apron, pool.z, 0.05, 1.0, d)))
// Its gate, in the south run: chained.
let gate = { x: pool.x + 4.0, z: pool.z - pool.d / 2.0 - 2.1 }
let loungers = [-3.0, -1.2, 2.6] |> List.map((dx) => (pool.x + dx, pool.z + pool.d / 2.0 + 0.95))
let poolScene: Scene.t =
  let (w, d) = (pool.w / 2.0 + 0.2, pool.d / 2.0 + 0.2) in
  Scene.group([
    Kit.concrete(grey(0.72), List.append([-1.0, 1.0] |> List.map((s) => Kit.box(pool.x, 0.0, pool.z + s * d, pool.w + 0.8, 0.2, 0.4)),
      [-1.0, 1.0] |> List.map((s) => Kit.box(pool.x + s * w, 0.0, pool.z, 0.4, 0.2, pool.d)))),
    Scene.quad() |> Scene.scaleXYZ(pool.w, pool.d, 1.0) |> Scene.rotateX(-90deg) |> Scene.emissiveTexture(Asset.texture("motel-pool.png")) |> Scene.translate(v(pool.x, 0.13, pool.z)),
    Kit.painted(grey(0.30), List.append(List.concatMap(railing, fences), [-0.55, 0.55] |> List.map((dx) => Kit.box(gate.x + dx, apron, gate.z, 0.09, 1.15, 0.09)))),
    Kit.painted(c(0.62, 0.52, 0.24), [Kit.box(gate.x + 0.5, 0.52, gate.z - 0.06, 0.12, 0.15, 0.06), Kit.box(gate.x + 0.45, 0.66, gate.z, 0.3, 0.04, 0.14)]),
    // A ladder into it, and loungers no one has moved.
    Kit.steel(grey(0.75), [-0.25, 0.25] |> List.concatMap((dz) => let (x, z) = (pool.x - pool.w / 2.0, pool.z + dz) in
      [Kit.bar(0.04, v(x - 0.25, 0.2, z), v(x - 0.2, 0.95, z)), Kit.bar(0.04, v(x - 0.2, 0.95, z), v(x + 0.15, 0.95, z)), Kit.bar(0.04, v(x + 0.15, 0.95, z), v(x + 0.18, 0.13, z))])),
    Kit.painted(c(0.62, 0.60, 0.54), loungers |> List.concatMap((e) => let (x, z) = e in
      [Kit.box(x, 0.30, z, 0.6, 0.05, 1.2), Parks.beam(v(x, 0.33, z + 0.55), v(x, 0.80, z + 0.95), 0.6, 0.05), Kit.box(x, apron, z - 0.45, 0.56, 0.29, 0.04), Kit.box(x, apron, z + 0.45, 0.56, 0.29, 0.04)])),
  ])

// ---- On its walls -------------------------------------------------------------------------

// By each window, conduit along under the floor above, down to a socket for the
// air conditioner; and in the rooms that stand open, what's in any.
let outside = Fittings.on(Fittings.facingSouth(-0.15), [Fittings.conduit([(-2.0, 2.66), (2.0, 2.66)]), Fittings.boxed(-0.2, 0.45, 2.66)])
let within = (r: Room): Fittings.Parts => Fittings.all([
  Fittings.on(Fittings.facingNorth(0.15), [Fittings.switch(0.2, 1.2), Fittings.thermostat(0.2)]), Fittings.on(Fittings.facingWest(1.9), [Fittings.outlet(2.3, 0.35), Fittings.outlet(3.4, 0.35), Fittings.grille(2.6, 2.2, 0.7, 0.3)]),
  Fittings.on(Fittings.facingSouth(5.8), [Fittings.outlet(0.70, 0.70)]), Fittings.smoke(0.0, tall - 0.04, 2.6), Fittings.vent(0.3, tall - 0.04, 1.4, 0.4),
  // Upstairs, down the inside of the door.
  if r.y == wing.high then Fittings.on(Fittings.facingEast(openDoor.x + 0.026), [Fittings.gashes(-0.8, 1.52, 0.85)]) else Fittings.none])
let endAt = long / 2.0 + 0.245
let fittings: Fittings.Parts = Fittings.all([
  Fittings.all(rooms |> List.map((r) => (if r.isOpen then Fittings.all([outside, within(r)]) else outside) |> Fittings.mapped(List.map((b) => b |> Kit.shift(r.x, r.y, wing.z))))),
  // On its ends: the power, a vent, the rain.
  Fittings.on(Fittings.facingEast(endAt), [Fittings.panel(-12.2, 0.9, wing.low + tall), Fittings.panel(-13.1, 0.9, wing.low + tall), Fittings.downpipe(-16.58, wing.high + tall), Fittings.grille(-14.6, 2.0, 0.9, 0.5)]),
  Fittings.on(Fittings.facingWest(0.0 - endAt), [Fittings.downpipe(16.58, wing.high + tall), Fittings.boxed(12.4, 0.6, wing.low + tall), Fittings.grille(14.6, 2.0, 0.9, 0.5)])])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  wingScene, signScene, poolScene, poleScene, Fittings.scene(fittings), Scene.group(cars |> List.map(Cars.sceneOf)),
  Kit.painted(grey(0.62), bays), Kit.concrete(grey(0.62), stops),
]))
// The asphalt, apart so it shines as the street it meets does. Then dark
// under the cars, the gallery and the sign; oil in the bays; and grime over
// the doors.
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.46), [slab]),
  Kit.stains(Asset.texture("gas-oil.png"), List.range(9.0) |> List.map((k) =>
    let s = 0.8 + 1.6 * noise(210.0 + k) in Kit.laid(-4.43 + 2.93 * k, apron + 0.004 + 0.0004 * k, 4.6 + 1.6 * noise(230.0 + k), s, s, k))),
  Kit.stains(Asset.texture("gas-shade.png"), List.append(
    [Kit.laid(sign.x, apron + 0.012, sign.z, 8.4, 3.4, 0.0), Kit.laid(0.0, apron + 0.010, wing.walk, long + 3.0, 1.8, 0.0)],
    cars |> List.map((p) => Cars.shadeAt(apron + 0.013, p)))),
  Kit.stains(Asset.texture("motel-grime.png"), [wing.low, wing.high] |> List.concatMap((y) => List.range(5.0) |> List.map((k) =>
    Kit.hung(8.0 * (k - 2.0), y + tall, wing.z - 0.155, 8.0, 0.5)))),
])
let solids: List<Parks.Turned> = List.flatten([
  [slab, walk, gallery, landing, machine, pole, poleFoot, planter, basin], ends, stairRails, [ramp], posts, rails, signPosts, fences, stops,
  List.concatMap(solidsOf, rooms), cars |> List.map(Cars.solidOf)])
// The sign's, the pool's, the lot's lamp, and the lit room's.
let lights: List<Kit.Lamp> = [
  { x: sign.x, y: 6.5, z: sign.z - 4.0, r: 1.0, g: 0.36, b: 0.6, intensity: 1.2, range: 20.0 },
  { x: pool.x, y: 1.2, z: pool.z, r: 0.2, g: 0.85, b: 1.0, intensity: 1.3, range: 12.0 },
  { x: lamp.x, y: lamp.y - 0.3, z: lamp.z + 0.4, r: 1.0, g: 0.72, b: 0.42, intensity: 2.8, range: 30.0 },
  { x: 2.0, y: 1.6, z: 13.5, r: 1.0, g: 0.76, b: 0.46, intensity: 1.0, range: 7.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: vacancy, solids: solids, lights: lights, live: Kit.steady, view: (1.2, -27.0, 0.0, 0.08) }
