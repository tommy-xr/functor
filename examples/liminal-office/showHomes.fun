// A superstore that sells houses: five of the island's own stand on carpet
// lawns under an office's ceiling, each sold, round a street that ends at the
// last. A sixth is only its frame.
//
// One site (kit.fun): all of it is one model. showHomes.mjs makes its signs.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 46.0, d: 62.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.homes)

// ---- The store ------------------------------------------------------------------------------

// Inside its walls, up to the tiles; `door` is the way in's half width.
let hall = { x: 21.0, z0: -18.0, z1: 29.4, h: 10.2 }
let thick = 0.4
let door = { x: 2.6, h: 3.4 }
let roof = hall.h + 0.9
let hallMid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
// Its front stands higher over the way in, to carry the sign.
let brow = { w: 17.0, h: 13.6 }
let outer = List.append(
  [Kit.box(0.0, 0.0, hall.z1 + thick / 2.0, 2.0 * hall.x + 2.0 * thick, roof, thick), Kit.box(0.0, door.h, hall.z0 - thick / 2.0, 2.0 * door.x, roof - door.h, thick)],
  sides |> List.concatMap((s) => [
    Kit.box(s * (hall.x + thick / 2.0), 0.0, hallMid, thick, roof, deep),
    Kit.box(s * (hall.x + thick + door.x) / 2.0, 0.0, hall.z0 - thick / 2.0, hall.x + thick - door.x, roof, thick)]))
let lining = List.append(
  [Kit.box(0.0, 0.0, hall.z1 - 0.03, 2.0 * hall.x, hall.h, 0.06), Kit.box(0.0, door.h, hall.z0 + 0.03, 2.0 * door.x, hall.h - door.h, 0.06)],
  sides |> List.concatMap((s) => [
    Kit.box(s * (hall.x - 0.03), 0.0, hallMid, 0.06, hall.h, deep),
    Kit.box(s * (hall.x + door.x) / 2.0, 0.0, hall.z0 + 0.03, hall.x - door.x, hall.h, 0.06)]))
let browAt = hall.z0 - thick - 0.5
let signAt = { y: 9.9, w: 11.6, h: 2.9 }
let storeScene: Scene.t = Scene.group([
  Kit.clad(Finishes.splitface, c(0.50, 0.47, 0.43), outer),
  Kit.clad(Finishes.stucco, c(0.62, 0.58, 0.48), lining),
  Kit.clad(Finishes.roofing, grey(0.20), [Kit.box(0.0, hall.h + 0.12, hallMid, 2.0 * hall.x, 0.2, deep)]),
  // The brow, its band, and the soffit you go in under.
  Kit.clad(Finishes.fascia, c(0.44, 0.13, 0.10), [Kit.box(0.0, door.h + 0.5, browAt, brow.w, brow.h - door.h - 0.5, 1.0)]),
  Kit.painted(c(0.66, 0.63, 0.57), [Kit.box(0.0, brow.h, browAt, brow.w + 0.3, 0.22, 1.3), Kit.box(0.0, door.h + 0.28, browAt - 0.4, brow.w + 0.3, 0.24, 2.0),
    Kit.box(0.0, roof, hall.z1 + thick / 2.0, 2.0 * hall.x + 1.0, 0.14, 0.6), ..sides |> List.concatMap((s) => [
      Kit.box(s * (hall.x + thick / 2.0), roof, hallMid, 0.6, 0.14, deep + 1.0), Kit.box(s * (hall.x + brow.w / 2.0 + 0.4) / 2.0, roof, hall.z0 - thick / 2.0, hall.x - brow.w / 2.0 + 0.4, 0.14, 0.6),
      Kit.box(s * (brow.w / 2.0 - 0.5), 0.0, browAt - 0.9, 0.7, door.h + 0.3, 0.7)])]),
  Kit.glowing(c(1.0, 0.96, 0.84), [-6.0, -2.0, 2.0, 6.0] |> List.map((x) => Kit.box(x, door.h + 0.25, browAt - 0.7, 1.3, 0.03, 0.3))),
  Kit.picture(Asset.texture("homes-sign.png"), 0.0, signAt.y, browAt - 0.52, signAt.w, signAt.h),
  // Glass doors, stood open.
  Kit.painted(grey(0.12), sides |> List.concatMap((s) => [
    Kit.box(s * (door.x + 0.05), 0.0, hall.z0 - 0.2, 0.1, door.h, 0.5), Kit.box(s * (door.x - 0.10), 0.0, hall.z0 + 0.75, 0.05, door.h - 0.5, 0.06), Kit.box(s * (door.x - 0.10), 0.0, hall.z0 + 1.65, 0.05, door.h - 0.5, 0.06),
    Kit.box(s * (door.x - 0.10), 0.0, hall.z0 + 1.2, 0.05, 0.25, 0.9), Kit.box(s * (door.x - 0.10), door.h - 0.55, hall.z0 + 1.2, 0.05, 0.08, 0.9), Kit.box(s * (door.x - 0.10), 1.1, hall.z0 + 1.2, 0.05, 0.10, 0.9)])),
])

// ---- The street -----------------------------------------------------------------------------

// Where each house stands; its front turned to the street. All sold.
let street = 3.4
let homeAt = (name: string, x: float, z: float, turn: float): HouseTower.House => { name: name, x: x, z: z, turn: turn, y: apron, over: false }
let ochre = HouseTower.ochre
let magenta = HouseTower.magenta
let homes = [
  homeAt(ochre, 13.4, -8.6, 90.0), homeAt(magenta, -13.4, -8.6, -90.0),
  homeAt(magenta, 13.4, 5.6, 90.0), homeAt(ochre, -13.4, 5.6, -90.0),
  homeAt(ochre, 0.0, 21.4, 0.0)]
let homesScene = Scene.group(homes |> List.indexedMap((i, h) => HouseTower.houseScene(h, 23.0 + 40.0 * i, if i == 4.0 then 0.0 else 0.55)))
let homeWalls = homes |> List.map((h) => Parks.turned(h.x, h.z, h.y, h.y + 5.8, 10.4, 12.4, h.turn * Math.pi / 180.0))
// Out from its middle to its kerb, and from there to its letterbox.
let toKerb = (h: HouseTower.House, x: float, out: float): (float, float) =>
  let p = Rounds.out(out, 0.0, (h.turn + 180.0) * Math.pi / 180.0) in let q = Rounds.out(x, 0.0, (h.turn + 90.0) * Math.pi / 180.0) in
  (h.x + Vec3.x(p) + Vec3.x(q), h.z + Vec3.z(p) + Vec3.z(q))
let lane = Kit.box(0.0, apron, (hall.z0 + 11.4) / 2.0, 2.0 * street, 0.03, 11.4 - hall.z0)
let kerbs = sides |> List.map((s) => Kit.box(s * (street + 0.08), apron, (hall.z0 + 11.4) / 2.0, 0.16, 0.09, 11.4 - hall.z0))
let postAt = homes |> List.map((h) => toKerb(h, 3.0, 9.5))
let soldAt = homes |> List.map((h) => toKerb(h, -1.6, 9.35))
let sold = (h: HouseTower.House, x: float, z: float): Scene.t => Scene.group([
  Kit.painted(c(0.80, 0.78, 0.74), [Kit.box(0.0, 0.0, 0.0, 0.07, 1.55, 0.07), Kit.box(0.38, 1.42, 0.0, 0.85, 0.06, 0.06)]),
  Kit.painted(c(0.60, 0.07, 0.06), [Kit.box(0.44, 0.88, 0.0, 0.66, 0.46, 0.03)]),
  Kit.picture(Asset.texture("homes-sold.png"), 0.44, 1.11, -0.018, 0.64, 0.44),
]) |> Scene.rotateY(Angle.degrees(h.turn)) |> Scene.translate(v(x, apron, z))
// A street lamp, though it is always day in here.
let lampAt = { x: -4.1, z: -1.5 }
let lamp = List.append([Kit.box(lampAt.x, 0.0, lampAt.z, 0.12, 4.6, 0.12)], [Kit.box(lampAt.x + 0.5, 4.6, lampAt.z, 1.2, 0.09, 0.2)])

// ---- The one that isn't built ----------------------------------------------------------------

// Two storeys of studs on a bare floor, in the corner by the last house, and
// what is left of its timber in the other.
let frame = { x0: 9.4, x1: 18.4, z0: 15.4, z1: 26.4, h: 2.7 }
let stud = 0.045
let deepStud = 0.095
// Studs from (x0, z0) to (x1, z1) along one axis, between two plates.
let studs = (y: float, e: (float, float, float, float)): List<Parks.Turned> =>
  let (x0, z0, x1, z1) = e in
  let (long, alongX) = (x1 - x0 + z1 - z0, x1 > x0) in
  let n = Math.floor(long / 0.6) in
  let plate = (at: float) => Kit.box((x0 + x1) / 2.0, at, (z0 + z1) / 2.0, x1 - x0 + deepStud, stud, z1 - z0 + deepStud) in
  [plate(y), plate(y + frame.h - stud), ..List.range(n + 1.0) |> List.map((k) =>
    Kit.box(x0 + (x1 - x0) * k / n, y + stud, z0 + (z1 - z0) * k / n, if alongX then stud else deepStud, frame.h - 2.0 * stud, if alongX then deepStud else stud))]
// Its walls downstairs, but for a way in at the front, and up.
let wayIn = { x0: 11.0, x1: 12.4 }
let round = [(frame.x0, frame.z1, frame.x1, frame.z1), (frame.x0, frame.z0, frame.x0, frame.z1), (frame.x1, frame.z0, frame.x1, frame.z1)]
let down = List.append([(frame.x0, frame.z0, wayIn.x0, frame.z0), (wayIn.x1, frame.z0, frame.x1, frame.z0), (frame.x0, 21.4, 15.2, 21.4)], round)
let up = List.append([(frame.x0, frame.z0, frame.x1, frame.z0)], round)
let joistY = apron + frame.h
let frameMid = { x: (frame.x0 + frame.x1) / 2.0, z: (frame.z0 + frame.z1) / 2.0 }
let timber = List.flatten([
  down |> List.concatMap((e) => studs(apron, e)), up |> List.concatMap((e) => studs(joistY + 0.24, e)),
  List.range(19.0) |> List.map((k) => Kit.box(frameMid.x, joistY, frame.z0 + 0.6 * k + 0.1, frame.x1 - frame.x0, 0.22, stud)),
  // Rafters, a ridge short.
  List.range(10.0) |> List.concatMap((k) => sides |> List.map((s) => let z = frame.z0 + 0.6 * k in
    Kit.bar(0.09, v(frameMid.x + s * 4.9, joistY + frame.h + 0.10, z), v(frameMid.x, joistY + frame.h + 2.35, z))))])
let stack = List.range(6.0) |> List.concatMap((k) => List.range(7.0) |> List.map((j) => Kit.box(-14.0 + 0.10 * (j - 3.0) + 0.03 * noise(9.0 * k + j), apron + 0.1 + 0.047 * k, 21.0 + 0.3 * noise(5.0 * j + k), 0.09, stud, 4.8)))
let bearers = [19.4, 21.0, 22.6] |> List.map((z) => Kit.box(-14.0, apron, z, 1.0, 0.1, 0.1))
// Two tills by the way in, shut.
let tills = sides |> List.map((s) => Kit.box(s * 6.6, apron, -16.0, 2.6, 0.92, 0.75))

// ---- The site --------------------------------------------------------------------------------

let troffers = List.range(5.0) |> List.concatMap((i) => List.range(10.0) |> List.map((k) => (noise(31.0 * i + 7.0 * k + 3.0) > 0.18, Kit.box(7.8 * (i - 2.0), hall.h - 0.03, hall.z0 + 2.1 + 4.8 * k, 0.6, 0.04, 1.2))))
let tubes = (on: bool): List<Parks.Turned> => troffers |> List.filter((e) => let (l, _) = e in l == on) |> List.map((e) => let (_, b) = e in b)
// One car outside, across two bays' worth of line.
let car: Cars.Parked = { x: -13.2, y: apron, z: -25.3, yaw: 0.16, paint: 1.0 }
let lines = [-17.5, -14.7, -11.9, -9.1, 9.1, 11.9, 14.7, 17.5] |> List.map((x) => Kit.box(x, 0.0, -25.6, 0.1, apron + 0.012, 4.6))
let still: Model.t = Model.fromScene(Scene.group([
  storeScene, homesScene, Cars.sceneOf(car),
  Kit.skinned(Asset.texture("pyramid-ceiling.png"), 0.6, c(0.80, 0.79, 0.73), [Kit.box(0.0, hall.h, hallMid, 2.0 * hall.x, 0.1, deep)]),
  Kit.glowing(c(0.95, 0.98, 0.86), tubes(true)), Kit.painted(grey(0.40), tubes(false)),
  Kit.skinned(Asset.texture("pyramid-carpet.png"), 1.2, c(0.40, 0.62, 0.34), [Kit.box(0.0, 0.0, hallMid, 2.0 * hall.x, apron + 0.02, deep)]),
  Kit.clad(Finishes.asphalt, grey(0.42), [lane]), Kit.concrete(grey(0.62), kerbs),
  Kit.painted(c(0.70, 0.58, 0.20), List.range(8.0) |> List.map((k) => Kit.box(0.0, apron + 0.03, hall.z0 + 2.6 + 3.4 * k, 0.12, 0.006, 1.7))),
  Kit.painted(c(0.62, 0.60, 0.56), lines),
  Scene.group(homes |> List.zip(soldAt) |> List.map((e) => let (h, at) = e in let (x, z) = at in sold(h, x, z))),
  Kit.painted(c(0.30, 0.22, 0.16), postAt |> List.map((p) => let (x, z) = p in Kit.box(x, apron, z, 0.09, 1.05, 0.09))),
  Kit.steel(c(0.52, 0.52, 0.54), postAt |> List.map((p) => let (x, z) = p in Kit.box(x, apron + 1.05, z, 0.26, 0.26, 0.40))),
  Kit.painted(grey(0.10), lamp), Kit.glowing(c(1.0, 0.82, 0.52), [Kit.box(lampAt.x + 0.8, 4.56, lampAt.z, 0.45, 0.04, 0.16)]),
  Kit.painted(c(0.62, 0.48, 0.31), List.append(timber, stack)), Kit.painted(c(0.42, 0.32, 0.20), bearers),
  Kit.clad(Finishes.stucco, c(0.52, 0.50, 0.46), [Kit.box(frameMid.x, 0.0, frameMid.z, frame.x1 - frame.x0 + 0.6, apron + 0.03, frame.z1 - frame.z0 + 0.6)]),
  Kit.painted(c(0.58, 0.55, 0.48), tills), Kit.painted(grey(0.08), tills |> List.concatMap((b) => [Kit.box(b.x, apron + 0.92, b.z, 1.7, 0.02, 0.5), Kit.box(b.x + 1.05, apron + 0.92, b.z, 0.35, 0.36, 0.3)])),
]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.36), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, hallMid, 2.0 * hall.x + 6.0, deep + 6.0, 0.0), Cars.shadeAt(apron + 0.013, car)]),
])
// Its walls as you'd bump into them: with their way in.
let framed = down |> List.map((e) => let (x0, z0, x1, z1) = e in Kit.box((x0 + x1) / 2.0, apron, (z0 + z1) / 2.0, x1 - x0 + 0.1, frame.h, z1 - z0 + 0.1))
let solids: List<Parks.Turned> = List.flatten([
  yard, outer, [Cars.solidOf(car)], homeWalls, homes |> List.concatMap(HouseTower.porchOf), framed, tills,
  List.append(postAt, soldAt) |> List.map((p) => let (x, z) = p in Kit.box(x, apron, z, 0.28, 1.4, 0.28)),
  [Kit.box(lampAt.x, 0.0, lampAt.z, 0.16, 4.6, 0.16), Kit.box(-14.0, apron, 21.2, 0.9, 0.45, 5.2)],
  sides |> List.concatMap((s) => [Kit.box(s * (brow.w / 2.0 - 0.5), 0.0, browAt - 0.9, 0.7, 3.0, 0.7), Kit.box(s * (door.x - 0.10), 0.0, hall.z0 + 1.2, 0.08, 2.6, 0.96)])])
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 8.8, z: -7.0, r: 0.94, g: 1.0, b: 0.84, intensity: 1.5, range: 24.0 },
  { x: 0.0, y: 8.8, z: 8.0, r: 0.94, g: 1.0, b: 0.84, intensity: 1.5, range: 24.0 },
  { x: 11.0, y: 8.8, z: 13.6, r: 0.94, g: 1.0, b: 0.84, intensity: 1.0, range: 18.0 },
  { x: 0.0, y: 3.3, z: -20.6, r: 1.0, g: 0.92, b: 0.74, intensity: 1.5, range: 20.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (0.0, -16.4, 0.0, 0.06) }
