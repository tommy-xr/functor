// The mall's shoppers, all of them mannequins: down the shut escalator, along
// the gallery's rails, one to a table, and a crowd at the anchor store's dark
// door with their backs to you. The shops sell what they're made of.
//
// Not in the bake: a model to a cell, lit by `lamps`. shoppers.mjs makes the
// signs and the map.

open MallLayout

let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let north = 0.0
let east = Math.pi / 2.0
let south = Math.pi
let west = 0.0 - Math.pi / 2.0
let who = (pose: Scene.t, x: float, y: float, z: float, yaw: float): Mannequins.Placed => { pose: pose, tall: 1.8, x: x, y: y, z: z, yaw: yaw }

// ---- Where they stand --------------------------------------------------------------------------

// Coming down the barred lane, one to every third step.
let steps = Mall.steps
let lane = let (a, b) = List.nth(1.0, steps.lanes) |> Option.defaultValue((0.0, 0.0)) in (a + b) / 2.0
let riders = List.range(7.0) |> List.map((k) => let j = 2.0 + 3.0 * k in who(Mannequins.standing, steps.xp + (j + 0.5) * steps.run, storey - (j + 1.0) * steps.rise, lane, east))
// At the rails, looking down into the court; the planters are between them.
let atRail = (z: float, yaw: float, xs: List<float>): List<Mannequins.Placed> => xs |> List.map((x) => who(Mannequins.leaning, x, storey, z, yaw))
let southRail = atRail(voidRect.z0 - 0.47, north, [31.0, 32.6, 34.4, 38.2, 39.0, 44.4, 46.2, 50.4])
let northRail = atRail(voidRect.z1 + 0.47, south, [31.8, 34.0, 38.4, 40.2, 44.0, 45.0, 50.0])
// One to a table, on the far side of it from nobody, but for the one kept for you.
let kept = { x: 11.0, z: 18.5 }
let taken = tables |> List.filter((t) => t.x != kept.x || t.z != kept.z)
let diners = taken |> List.map((t) => { who(Mannequins.sitting, t.x + 0.72, 0.0, t.z, west) with tall: 1.4 })
// Waiting for the anchor store to open.
let crowd = List.range(15.0) |> List.map((k) =>
  let r = (n: float) => noise(17.0 * k + n) in
  who(Mannequins.standing, footprint.x1 - 0.9 - 0.95 * Math.floor(k / 5.0) - 0.25 * r(1.0), 0.0, 18.2 + 1.4 * Math.mod(k, 5.0) + 0.7 * Math.mod(Math.floor(k / 5.0), 2.0) + 0.3 * r(2.0), east + 0.24 * (r(3.0) - 0.5)))
// One stands in the fountain, facing its planter; one waits inside the doors.
let bather = who(Mannequins.standing, basin.x0 + 1.4, 0.0, basin.z0 + 1.6, east - 0.5)
let greeter = who(Mannequins.offering, 38.9, 0.0, 8.6, south)
// Behind each shop's counter or tables, one that wants you to have something.
let keeperOf = (b: Bay): Mannequins.Placed =>
  let z = stockZ0 - (match b.fit with | Racks => 1.3 | Screens => 1.6 | Boxes => 2.2) in
  who(Mannequins.offering, b.at + 1.9, b.level * storey, z, south)

let everyone = List.flatten([riders, southRail, northRail, diners, crowd, [bather, greeter], bays |> List.map(keeperOf)])

// ---- What the shops sell -------------------------------------------------------------------------------

// Each on its front's own ground: the bake holds that colour's glow.
let signOf = (b: Bay): string =>
  let ground = if MallInterior.signOf({ cell: 0.0, side: Layout.North, at: b.at, open: true }) == MallInterior.signPink then "pink" else "teal" in
  let name = (match b.fit with | Racks => "skin" | Screens => "faces" | Boxes => "hands") in $"mall-{name}-{ground}.png"
let onTables = (b: Bay, thing: Scene.t, x0: float, z0: float, y: float, wide: float, deep: float, nx: float, nz: float): Scene.t =>
  Scene.group(List.range(nx * nz) |> List.map((k) =>
    let (i, j) = (Math.mod(k, nx), Math.floor(k / nx)) in
    thing |> Scene.rotateY(Angle.radians(south + 0.3 * (noise(k + 7.0 * x0) - 0.5))) |> Scene.translate(v(x0 + wide * (i + 0.5) / nx, b.level * storey + y, z0 + deep * (j + 0.5) / nz))))
// Faces between the dead screens; hands on the shelves.
let goodsOf = (b: Bay): Scene.t =>
  let f = shopZ0 + partition / 2.0 in
  match b.fit with
  | Racks => Scene.group([])
  | Screens => onTables(b, Mannequins.spareHead, b.at - 1.7, stockZ0 - 0.6, 0.70, 5.5, 0.5, 14.0, 1.0)
  | Boxes => onTables(b, Mannequins.spareHand, b.at - 3.9 + partition / 2.0, f + 1.6, 1.08, 0.5, 5.6, 2.0, 16.0)

// ---- The rest of it ---------------------------------------------------------------------------------------

// Seats either side of every table, on one arm; what's on yours.
let seats = tables |> List.concatMap((t) => sides |> List.map((s) => (t.x + 0.72 * s, t.z)))
let seatScene: Scene.t = Scene.group([
  Kit.covered(Rounds.turned(14.0, [(0.42, -0.5), (0.5, -0.1), (0.5, 0.5)]), Kit.paintTexture, 3.0, c(0.78, 0.36, 0.20), seats |> List.map((e) => let (x, z) = e in Kit.box(x, 0.40, z, 0.40, 0.055, 0.40))),
  Kit.painted(grey(0.12), List.append(seats |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.06, 0.41, 0.06)), tables |> List.map((t) => Kit.box(t.x, 0.10, t.z, 1.44, 0.05, 0.05)))),
])
let trays = tables |> List.map((t) => { x: t.x + 0.14, z: t.z })
let trayScene: Scene.t = Scene.group([
  Kit.painted(c(0.42, 0.18, 0.10), trays |> List.map((t) => Kit.box(t.x, MallInterior.tableTop, t.z, 0.32, 0.015, 0.44))),
  Kit.painted(c(0.78, 0.76, 0.70), trays |> List.map((t) => Kit.box(t.x, MallInterior.tableTop + 0.015, t.z - 0.06, 0.20, 0.012, 0.20))),
  Kit.covered(Rounds.turned(10.0, [(0.38, -0.5), (0.5, 0.5)]), Kit.paintTexture, 3.0, c(0.74, 0.20, 0.16), trays |> List.map((t) => Kit.box(t.x - 0.06, MallInterior.tableTop + 0.015, t.z + 0.14, 0.085, 0.13, 0.085))),
])
// A map of the place by the way in: you are in all of it.
let board = { x: 44.9, z: 12.4 }
let boardBox = Kit.box(board.x, 0.0, board.z, 1.30, 2.25, 0.20)
let boardScene: Scene.t = Scene.group([
  Kit.painted(grey(0.10), [boardBox]),
  Kit.picture(Asset.texture("mall-map.png"), board.x, 1.32, board.z - 0.105, 1.14, 1.60),
])
// Round the fountain: benches, and palms in tubs.
let benches = [(basin.x0 + 1.75, basin.z0 - 1.0), (basin.x1 - 1.75, basin.z0 - 1.0), (basin.x0 + 1.75, basin.z1 + 1.0), (basin.x1 - 1.75, basin.z1 + 1.0)]
let tubs = [(basin.x0 - 0.8, basin.z1 + 0.8), (basin.x1 + 0.8, basin.z0 - 0.8), (basin.x1 + 0.8, basin.z1 + 0.8)]
let fronds = (x: float, z: float): List<Parks.Turned> => List.range(13.0) |> List.concatMap((k) =>
  let a = 2.0 * Math.pi * k / 13.0 + 0.3 * noise(k + x) in
  let at = (r: float, y: float): Vec3.t => Rounds.out(r, y, a) |> Vec3.add(v(x, 0.0, z)) in
  let up = 2.55 + 0.35 * noise(3.0 * k + z) in
  Rounds.pairs([at(0.03, 2.15), at(0.38, up), at(0.80, up - 0.05), at(1.12, up - 0.45)]) |> List.indexedMap((i, e) => let (p, q) = e in Parks.beam(p, q, 0.26 - 0.08 * i, 0.012)))
let courtScene: Scene.t = Scene.group([
  Kit.painted(c(0.34, 0.21, 0.12), benches |> List.concatMap((e) => let (x, z) = e in [-0.17, 0.0, 0.17] |> List.map((d) => Kit.box(x, 0.42, z + d, 2.0, 0.05, 0.14)))),
  Kit.painted(grey(0.10), benches |> List.concatMap((e) => let (x, z) = e in sides |> List.map((s) => Kit.box(x + 0.8 * s, 0.0, z, 0.06, 0.42, 0.46)))),
  Kit.covered(Rounds.turned(16.0, [(0.38, -0.5), (0.5, 0.5), (0.44, 0.5), (0.43, 0.36)]), Kit.paintTexture, 3.0, c(0.50, 0.32, 0.24), tubs |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.80, 0.62, 0.80))),
  Kit.painted(c(0.27, 0.19, 0.12), tubs |> List.concatMap((e) => let (x, z) = e in Rounds.run(0.09, [v(x, 0.5, z), v(x + 0.05, 1.2, z), v(x, 2.2, z)]))),
  Kit.painted(c(0.10, 0.24, 0.10), tubs |> List.concatMap((e) => let (x, z) = e in fronds(x, z))),
  Mannequins.place(bather),
  Scene.group(riders |> List.map(Mannequins.place)),
])
// Blank banners down into the court from the skylight; each glows a little,
// as cloth with the light behind it.
let banners = [(34.0, 5.4, 3.5, c(0.36, 0.09, 0.20)), (41.0, 5.0, 3.9, c(0.06, 0.25, 0.24)), (48.0, 5.4, 3.5, c(0.36, 0.09, 0.20))]
let glassAt = (x: float): float => let mid = (voidRect.x0 + voidRect.x1) / 2.0 in apex - (apex - roof) * Math.abs(x - mid) / (voidRect.x1 - mid)
let bannerScene: Scene.t = Scene.group([
  Scene.group(banners |> List.map((e) => let (x, y, h, tint) = e in Kit.glowing(tint, [Kit.box(x, y, 21.0, 1.5, h, 0.03)]))),
  Kit.painted(grey(0.10), banners |> List.concatMap((e) => let (x, _, _, _) = e in [Kit.box(x, 8.9, 21.0, 1.6, 0.05, 0.05), ..sides |> List.map((s) =>
    let at = x + 0.7 * s in Kit.box(at, 8.95, 21.0, 0.015, glassAt(at) - 8.95, 0.015))])),
])

// Lit posters on the piers between shopfronts: (x, z, level, which way they
// face, which poster), and the anchor store's name in its dark doorway.
let posters = [(9.0, court.z0, 0.0, north, "smile"), (17.0, court.z0, 0.0, north, "fit-in"), (17.0, court.z1, 0.0, south, "stay"), (37.0, court.z1, 0.0, south, "smile"), (45.0, court.z1, 0.0, south, "fit-in"),
  (66.0, court.z0, 0.0, north, "stay"), (37.0, court.z0, 1.0, north, "fit-in"), (45.0, court.z0, 1.0, north, "stay"), (37.0, court.z1, 1.0, south, "stay"), (53.0, court.z1, 1.0, south, "smile")]
let outOf = (yaw: float): float => if yaw == north then 1.0 else -1.0
let cellOf = (e: (float, float, float, float, string)): float =>
  let (x, z, level, yaw, _) = e in Mall.level |> Cells.locate(v(x, level * storey + 1.6, z + outOf(yaw))) |> Option.defaultValue(entrance)
let posterScene = (e: (float, float, float, float, string)): Scene.t =>
  let (x, z, level, yaw, name) = e in
  Scene.group([Kit.painted(grey(0.10), [Kit.box(0.0, 0.62, 0.03, 1.32, 1.92, 0.06)]), Kit.picture(Asset.texture($"mall-{name}.png"), 0.0, 1.58, -0.005, 1.20, 1.80)])
    |> Scene.rotateY(Angle.radians(yaw - south)) |> Scene.translate(v(x, level * storey, z + (partition / 2.0 + 0.06) * outOf(yaw)))
let doorName: Scene.t = Kit.picture(Asset.texture("mall-you.png"), 0.0, 0.0, 0.0, 3.6, 1.0) |> Scene.rotateY(90deg) |> Scene.translate(v(footprint.x1 - 0.22, 2.95, (anchorDoor.lo + anchorDoor.hi) / 2.0))

// ---- Drawing -------------------------------------------------------------------------------------------------

let people = (ps: List<Mannequins.Placed>): Scene.t => Scene.group(ps |> List.map(Mannequins.place))
// Over each open shop, its trade, on the concourse's side of its front.
let nameOf = (b: Bay): Scene.t => Kit.picture(Asset.texture(signOf(b)), b.at, b.level * storey + 3.575, shopZ0 - partition / 2.0 - 0.06, 5.6, 0.45)
// What each cell holds; `models` merges it into one a cell.
let held: List<(float, Scene.t)> = List.flatten([
  [(courtVoid, Scene.group([courtScene, bannerScene])), (galleryS, people(southRail)), (galleryN, people(northRail)), (westHall, Scene.group([seatScene, trayScene, people(diners)])),
   (eastHall, Scene.group([people(crowd), doorName])), (courtS, boardScene), (entrance, Mannequins.place(greeter))],
  bays |> List.map((b) => (hallOf(b.level, b.at), nameOf(b))),
  posters |> List.map((e) => (cellOf(e), posterScene(e))),
  bays |> List.indexedMap((k, b) => (shopOf(k), Scene.group([Mannequins.place(keeperOf(b)), goodsOf(b)]))),
  MallFittings.held |> List.map((e) => let (cell, parts) = e in (cell, Fittings.scene(parts))),
])
let models: List<(float, Model.t)> = List.range(List.length(cells))
  |> List.map((i) => (i, held |> List.filter((e) => let (cell, _) = e in cell == i) |> List.map((e) => let (_, s) = e in s)))
  |> List.filter((e) => let (_, ss) = e in not List.isEmpty(ss))
  |> List.map((e) => let (i, ss) = e in (i, Model.fromScene(Scene.group(ss))))
let scene: Scene.t = Scene.group(List.append([Fittings.prints(MallFittings.prints) |> Scene.inCells([westHall])], models |> List.map((e) => let (i, m) = e in Scene.modelOf(m) |> Scene.inCells([i]))))
// What lights them, in the mall's space: the bake holds the building's own.
// One in the court, long enough to reach the halls either end; and one to
// each place they stand, by its level, under its ceiling and on the side you
// come from. game.fun takes those nearest the eye, of its own level's.
let lampAt = (x: float, y: float, z: float, range: float): Kit.Lamp => { x: x, y: y, z: z, r: 1.0, g: 0.97, b: 0.84, intensity: 0.9, range: range }
let courtLamp = lampAt(41.0, 8.2, 18.2, 42.0)
let lamps: List<(float, Kit.Lamp)> = List.append(
  bays |> List.map((b) => (b.level, { lampAt(b.at, b.level * storey + 3.6, shopZ0 + 3.0, 10.0) with intensity: if b.fit == Screens then 0.5 else 0.9 })),
  [(0.0, { lampAt(14.0, 3.4, 21.0, 14.0) with g: 0.80, b: 0.56 }), (0.0, lampAt(66.0, 3.4, 21.0, 13.0)), (0.0, lampAt(41.0, 3.6, 4.0, 9.0)),
   (1.0, lampAt(33.5, 8.1, 11.6, 9.5)), (1.0, lampAt(47.0, 8.1, 11.6, 9.5)), (1.0, lampAt(35.0, 8.1, 30.6, 9.5)), (1.0, lampAt(48.0, 8.1, 30.6, 9.5))])
// And a service corridor's. From the concourse you can't see it, so they'd only
// take slots there: they come on past the shops' backs.
let corridorLamps: List<(float, Kit.Lamp)> = [0.0, 1.0] |> List.concatMap((level) => [9.5, 28.5, 47.5, 66.5] |> List.map((x) => (level, { lampAt(x, level * storey + 2.4, exitAt, 13.0) with intensity: 0.6 })))
let lampsFrom = (at: Vec3.t): List<Kit.Lamp> =>
  let level = if Vec3.y(at) > storey then 1.0 else 0.0 in
  (if Vec3.z(at) > stockZ0 then List.append(corridorLamps, lamps) else lamps) |> List.filter((e) => let (on, _) = e in on == level) |> List.map((e) => let (_, l) = e in l)
let solids: List<Parks.Turned> = List.flatten([
  everyone |> List.map(Mannequins.solid),
  [boardBox],
  benches |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 2.0, 0.47, 0.50)), tubs |> List.concatMap((e) => let (x, z) = e in [Kit.box(x, 0.0, z, 0.8, 0.62, 0.8), Kit.box(x, 0.62, z, 0.12, 1.6, 0.12)]),
  seats |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.36, 0.46, 0.36)),
])
let colliders: List<Building.Collider> = solids |> List.indexedMap((k, b) => { tag: $"shopper-{k}", shape: Physics.box(b.w, b.h, b.d), at: v(b.x, b.y, b.z) })
