// A data center: a white box with no windows, and aisles of machines, all
// awake. Down the middle aisle, a cabinet here and there is a bedroom door
// instead, and then all of them are.
//
// One site (kit.fun), all one model. dataCenter.mjs makes its number and wallpaper.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 46.0, d: 60.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.data)

// ---- The building ------------------------------------------------------------------------------

let hall = { x: 15.0, z0: -14.0, z1: 28.0, h: 4.4 }
let thick = 0.4
let top = 7.2
let door = { x: 1.1, h: 2.5 }
let mid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
let outer = Kit.shell(door.x, door.h, hall.x, hall.z0, hall.z1, thick, top)
let lining = Kit.shell(door.x, door.h, hall.x - 0.06, hall.z0 + 0.06, hall.z1 - 0.06, 0.06, hall.h)
let frontZ = hall.z0 - thick
// A light in every other panel of the ceiling, over each aisle.
let strips = [-10.4, -5.2, 0.0, 5.2, 10.4] |> List.concatMap((x) => List.range(if x == 0.0 then 4.0 else 7.0) |> List.map((k) =>
  let z = -11.4 + 5.4 * k in (noise(7.0 * x + 3.0 * k + 90.0) > 0.25, Kit.box(x, hall.h - 0.03, z, 0.6, 0.04, 1.2))))
let canopy = Kit.box(0.0, 2.9, frontZ - 0.9, 4.2, 0.22, 1.8)
let posts = sides |> List.map((s) => Kit.box(s * 1.9, 0.0, frontZ - 1.6, 0.12, 2.9, 0.12))
let buildingScene: Scene.t = Scene.group([
  Kit.clad(Finishes.precast, c(0.62, 0.63, 0.62), outer),
  Kit.painted(c(0.66, 0.68, 0.67), lining),
  Kit.clad(Finishes.roofing, grey(0.24), [Kit.box(0.0, top - 0.5, mid, 2.0 * hall.x, 0.2, deep)]),
  Pyramid.tiled(c(0.70, 0.72, 0.70), [Kit.box(0.0, hall.h, mid, 2.0 * hall.x, 0.1, deep)]),
  Kit.glowing(c(0.86, 0.95, 1.0), strips |> Kit.flagged(true)), Kit.painted(grey(0.42), strips |> Kit.flagged(false)),
  Kit.painted(grey(0.12), [canopy, ..List.append(posts, sides |> List.map((s) => Kit.box(s * (door.x + 0.03), 0.0, hall.z0 - 0.17, 0.1, door.h, 0.56)))]),
  Kit.painted(grey(0.12), [Kit.box(0.0, door.h - 0.03, hall.z0 - 0.17, 2.0 * door.x + 0.16, 0.1, 0.56)]),
  Kit.glowing(c(0.90, 0.96, 1.0), [Kit.box(0.0, 2.87, frontZ - 0.9, 1.2, 0.03, 0.3)]),
  Kit.painted(grey(0.10), [Kit.box(0.0, 3.55, frontZ - 0.05, 2.2, 1.3, 0.1)]),
  Kit.picture(Asset.texture("data-number.png"), 0.0, 4.2, frontZ - 0.12, 2.0, 1.1),
  // A step in the coping, and nothing else on it.
  Kit.painted(grey(0.44), [Kit.box(0.0, top, hall.z0 - 0.2, 2.0 * (hall.x + thick) + 0.1, 0.14, 0.56), Kit.box(0.0, top, hall.z1 + 0.2, 2.0 * (hall.x + thick) + 0.1, 0.14, 0.56),
    ..sides |> List.map((s) => Kit.box(s * (hall.x + 0.2), top, mid, 0.56, 0.14, deep))]),
])

// ---- The aisles -----------------------------------------------------------------------------------

// Rows of cabinets run north from `rows.z0`, `bay` to a cabinet, facing the
// aisles: the middle one's two, and four more either side, back to back.
let bay = 0.6
let bays = 50.0
let rows = { z0: -9.0, z1: -9.0 + bay * bays }
let rack = { deep: 1.0, h: 2.1 }
let half = 0.95
let near = half + rack.deep / 2.0
// (x, which way it faces)
let others = sides |> List.concatMap((s) => [(s * 3.75, s), (s * 6.65, 0.0 - s), (s * 8.95, s), (s * 11.85, 0.0 - s)])
// The middle aisle goes over from machines to house, two cabinets at a time.
let pairs = bays / 2.0
let pairZ = (j: float): float => rows.z0 + 2.0 * bay * (j + 0.5)
let homeFrom = 14.0
let isHome = (s: float, j: float): bool => j >= homeFrom || (j > 4.0 && noise(29.0 * j + 7.0 * s + 3.0) < (j - 4.0) / 16.0)
let middles = sides |> List.concatMap((s) => List.range(pairs) |> List.map((j) => { s: s, j: j, home: isHome(s, j) }))
// Every cabinet with a door on it: (x, z, facing).
let fronts = List.append(
  middles |> List.filter((m) => not m.home) |> List.concatMap((m) => sides |> List.map((e) => (m.s * near, pairZ(m.j) + e * bay / 2.0, 0.0 - m.s))),
  others |> List.concatMap((e) => let (x, f) = e in List.range(bays) |> List.map((k) => (x, rows.z0 + bay * (k + 0.5), f))))
let bodies = List.append(
  middles |> List.filter((m) => not m.home) |> List.map((m) => Kit.box(m.s * near, 0.0, pairZ(m.j), rack.deep, rack.h, 2.0 * bay)),
  others |> List.map((e) => let (x, _) = e in Kit.box(x, 0.0, (rows.z0 + rows.z1) / 2.0, rack.deep, rack.h, rows.z1 - rows.z0)))
// Their lamps: a few to a cabinet, no two in a row, mostly green.
let ledsOf = (tone: float): List<Instance.t> => fronts |> List.concatMap((e) => let (x, z, f) = e in
  let r = (n: float) => noise(37.0 * z + 11.0 * x + n) in
  List.range(4.0) |> List.concatMap((k) =>
    let kind = if r(k) > 0.93 then 2.0 else if r(k) > 0.74 then 1.0 else 0.0 in
    if kind != tone then [] else [Instance.at(v(x + f * (rack.deep / 2.0 + 0.032), 0.3 + 0.1 * (4.0 * Math.floor(4.0 * r(k + 10.0)) + k), z + 0.36 * (r(k + 20.0) - 0.5)))
      |> Instance.scaleXYZ(0.05 + 0.11 * Math.floor(2.0 * r(k + 30.0)), 0.022, 1.0) |> Instance.rotateY(if f > 0.0 then 90deg else -90deg)]))
let leds = [(0.0, c(0.25, 0.95, 0.50)), (1.0, c(0.30, 0.62, 1.0)), (2.0, c(1.0, 0.55, 0.12))] |> List.map((e) => let (tone, tint) = e in Scene.quad() |> Scene.emissive(tint) |> Scene.instanced(ledsOf(tone)))
let trays = [-10.4, -7.8, -5.2, -2.6, 2.6, 5.2, 7.8, 10.4] |> List.concatMap((x) => List.append(
  sides |> List.map((s) => Kit.box(x + 0.22 * s, 3.0, mid, 0.04, 0.10, deep - 0.4)), List.range(20.0) |> List.map((k) => Kit.box(x, 3.0, hall.z0 + 1.0 + 2.1 * k, 0.44, 0.03, 0.05))))
let aisleScene: Scene.t = Scene.group([
  Kit.painted(grey(0.06), bodies),
  Kit.painted(grey(0.11), fronts |> List.map((e) => let (x, z, f) = e in Kit.box(x + f * (rack.deep / 2.0 + 0.015), 0.10, z, 0.03, rack.h - 0.16, bay - 0.04))),
  Kit.painted(grey(0.20), trays),
  Kit.painted(c(0.10, 0.18, 0.30), [-7.8, -2.6, 2.6, 7.8] |> List.map((x) => Kit.box(x + 0.05, 3.03, mid, 0.22, 0.07, deep - 0.6))),
  Scene.group(leds),
  // A label at the end of each row.
  Kit.painted(grey(0.62), List.append(sides |> List.map((s) => s * near), others |> List.map((e) => let (x, _) = e in x)) |> List.map((x) => Kit.box(x, 1.62, rows.z0 - 0.012, 0.30, 0.13, 0.012))),
])

// ---- The hallway -------------------------------------------------------------------------------------

// A length of wall where two cabinets would be; a door in most of them.
let homes = middles |> List.filter((m) => m.home)
let ceiling = 2.5
let homeWalls = homes |> List.map((m) => Kit.box(m.s * near, 0.0, pairZ(m.j), rack.deep, ceiling, 2.0 * bay))
let hasDoor = (m): bool => Math.mod(m.j + (if m.s > 0.0 then 1.0 else 0.0), 2.0) == 0.0
let hasLamp = (m): bool => not hasDoor(m) && noise(13.0 * m.j + m.s) > 0.45
let paper = Kit.skinned(Asset.texture("data-paper.png"), 0.6, c(0.74, 0.66, 0.46))
let wood = c(0.30, 0.17, 0.09)
let white = c(0.72, 0.69, 0.60)
// On a wall's face, `z` along from its middle and `out` from it.
let onWall = (m, z: float, y: float, out: float, w: float, h: float, d: float): Parks.Turned => Kit.box(m.s * (half - out - d / 2.0), y, pairZ(m.j) + z, d, h, w)
let doored = homes |> List.filter(hasDoor)
let bare = homes |> List.filter((m) => not hasDoor(m))
let lamps = homes |> List.filter(hasLamp)
let pictures = bare |> List.filter((m) => not hasLamp(m))
// Its carpet starts a tile at a time.
let laidTiles = List.range(bays) |> List.concatMap((k) => [(-0.625, 0.65), (0.0, 0.6), (0.625, 0.65)] |> List.concatMap((e) => let (x, w) = e in
  if noise(5.0 * k + 17.0 * x + 2.0) >= (k - 10.0) / 18.0 then [] else [Kit.box(x, apron, rows.z0 + bay * (k + 0.5), w, 0.025, 0.6)]))
// The room it comes to.
let room = { x: 2.3, z0: rows.z1, z1: hall.z1 - 0.8 }
let roomMid = (room.z0 + room.z1) / 2.0
let way = 0.5
let roomWalls = [
  Kit.box(0.0, 0.0, room.z1, 2.0 * room.x + 0.1, ceiling, 0.1),
  ..sides |> List.concatMap((s) => [Kit.box(s * (room.x + way) / 2.0, 0.0, room.z0 + 0.05, room.x - way, ceiling, 0.1), Kit.box(s * room.x, 0.0, roomMid, 0.1, ceiling, room.z1 - room.z0)])]
// Its door, stood open.
let leaf = Kit.box(-0.02 - way, 0.04, room.z0 + 0.1 + way, 0.04, 2.0, 2.0 * way - 0.04)
let hallLong = room.z0 - pairZ(homeFrom) + bay
let hallwayScene: Scene.t = Scene.group([
  paper(List.append(roomWalls, homeWalls)),
  Kit.painted(white, [Kit.box(0.0, 2.04, room.z0 + 0.05, 2.0 * way, ceiling - 2.04, 0.1), Kit.box(0.0, ceiling, room.z0 - hallLong / 2.0, 2.0 * half + 0.2, 0.08, hallLong), Kit.box(0.0, ceiling, roomMid, 2.0 * room.x + 0.1, 0.08, room.z1 - room.z0)]),
  // Skirting, and a rail at the waist.
  Kit.painted(white, List.flatten([
    bare |> List.concatMap((m) => [onWall(m, 0.0, 0.0, 0.0, 1.2, 0.16, 0.02), onWall(m, 0.0, 0.92, 0.0, 1.2, 0.06, 0.02)]),
    doored |> List.concatMap((m) => [onWall(m, 0.0, 2.06, 0.0, 1.02, 0.09, 0.03), onWall(m, -0.46, 0.0, 0.0, 0.09, 2.06, 0.03), onWall(m, 0.46, 0.0, 0.0, 0.09, 2.06, 0.03)])])),
  Kit.painted(wood, doored |> List.map((m) => onWall(m, 0.0, 0.04, 0.0, 0.83, 2.02, 0.015))),
  Kit.painted(c(0.23, 0.13, 0.07), doored |> List.concatMap((m) => sides |> List.concatMap((s) => [onWall(m, 0.19 * s, 0.22, 0.015, 0.27, 0.62, 0.008), onWall(m, 0.19 * s, 1.06, 0.015, 0.27, 0.82, 0.008)]))),
  Kit.painted(c(0.58, 0.47, 0.22), List.append(doored |> List.map((m) => onWall(m, 0.33, 0.94, 0.015, 0.06, 0.06, 0.06)), lamps |> List.map((m) => onWall(m, 0.0, 1.55, 0.0, 0.08, 0.16, 0.10)))),
  Kit.glowing(c(1.0, 0.80, 0.50), lamps |> List.map((m) => onWall(m, 0.0, 1.70, 0.03, 0.16, 0.18, 0.13))),
  // Pictures, of nothing.
  Kit.painted(c(0.24, 0.15, 0.08), pictures |> List.map((m) => onWall(m, 0.0, 1.32, 0.0, 0.58, 0.46, 0.03))),
  Kit.painted(c(0.50, 0.50, 0.44), pictures |> List.map((m) => onWall(m, 0.0, 1.37, 0.03, 0.48, 0.36, 0.004))),
  Pyramid.carpet(c(0.86, 0.52, 0.42), List.append(laidTiles, [Kit.box(0.0, 0.0, roomMid, 2.0 * room.x, apron + 0.025, room.z1 - room.z0)])),
])
// One of them is sitting up in bed, with the lamp on.
let bed = { x: 0.95, z: room.z1 - 1.2 }
let sat = room.z1 - 0.40
let bedScene: Scene.t = Scene.group([
  Kit.painted(wood, [Kit.box(bed.x, 0.0, bed.z, 1.5, 0.30, 2.1), Kit.box(bed.x, 0.0, room.z1 - 0.1, 1.6, 1.15, 0.08), Kit.box(bed.x, 0.0, bed.z - 1.06, 1.6, 0.62, 0.06),
    Kit.box(-0.25, 0.0, room.z1 - 0.32, 0.5, 0.52, 0.42), leaf]),
  Kit.clad(Finishes.stucco, c(0.70, 0.68, 0.62), [Kit.box(bed.x, 0.30, bed.z, 1.44, 0.22, 2.04), ..sides |> List.map((s) => Kit.box(bed.x + 0.5 * s, 0.52, room.z1 - 0.36, 0.36, 0.13, 0.42))]),
  Kit.painted(grey(0.06), [Kit.box(bed.x, 0.52, sat, 0.6, 1.02, 0.46)]), Kit.painted(grey(0.11), [Kit.box(bed.x, 0.54, sat - 0.24, 0.56, 0.96, 0.03)]),
  Kit.clad(Finishes.stucco, c(0.22, 0.30, 0.42), [Kit.box(bed.x, 0.40, bed.z - 0.34, 1.52, 0.15, 1.36), Kit.box(bed.x, 0.54, bed.z - 0.28, 0.62, 0.13, 1.24)]),
  Kit.clad(Finishes.stucco, c(0.66, 0.66, 0.62), [Kit.box(bed.x, 0.55, bed.z + 0.27, 0.66, 0.135, 0.2), Kit.box(bed.x, 0.41, bed.z + 0.36, 1.54, 0.15, 0.24)]),
  Kit.glowing(c(0.25, 0.95, 0.50), [(-0.17, 1.41), (-0.06, 1.41), (-0.17, 1.33), (0.16, 1.22), (-0.10, 1.08), (0.16, 1.03), (0.05, 0.92)] |> List.map((e) => let (x, y) = e in Kit.box(bed.x + x, y, sat - 0.262, 0.08, 0.03, 0.012))),
  Kit.painted(c(0.58, 0.47, 0.22), [Kit.box(-0.25, 0.52, room.z1 - 0.32, 0.10, 0.24, 0.10)]),
  Rounds.turned(12.0, [(0.5, -0.5), (0.30, 0.5)]) |> Scene.emissive(c(1.0, 0.78, 0.46)) |> Scene.instanced([Parks.instanceOf(Kit.box(-0.25, 0.74, room.z1 - 0.32, 0.34, 0.24, 0.34))]),
])
// By the way in: a mat, and two pairs of slippers.
let slippers = [-1.62, -1.50, -2.02, -1.90] |> List.map((x) => Kit.box(x, apron + 0.02, hall.z0 + 0.55, 0.095, 0.05, 0.27))
let entryScene = Scene.group([
  Kit.painted(c(0.24, 0.17, 0.10), [Kit.box(0.0, apron + 0.02, hall.z0 + 0.9, 1.5, 0.02, 0.8)]),
  Kit.painted(c(0.44, 0.16, 0.18), slippers), Kit.painted(c(0.66, 0.60, 0.52), slippers |> List.map((b) => { b with y: b.y + 0.035, z: b.z + 0.07, d: 0.13, h: 0.05 })),
])

// ---- The yard ------------------------------------------------------------------------------------------

// Coolers down both sides, two fans in the top of each, and their pipes to the wall.
let coolers = sides |> List.concatMap((s) => List.range(6.0) |> List.map((k) => Kit.box(s * 19.2, 0.25, -10.0 + 6.4 * k, 2.6, 2.3, 4.6)))
let fansAt = coolers |> List.concatMap((b) => sides |> List.map((s) => v(b.x, 2.58, b.z + 1.1 * s)))
let blades = fansAt |> List.indexedMap((i, p) => List.range(3.0) |> List.map((k) => Parks.turned(Vec3.x(p), Vec3.z(p), 2.57, 2.59, 1.7, 0.24, k * Math.pi / 3.0 + i))) |> List.flatten
let pipes = coolers |> List.concatMap((b) => sides |> List.map((s) =>
  let (y, z) = (1.25 + 0.25 * s, b.z + 0.5 * s) in Kit.bar(0.26, v(b.x, y, z), v((if b.x > 0.0 then 1.0 else -1.0) * (hall.x + 0.2), y, z))))
let coolerScene: Scene.t = Scene.group([
  Kit.steel(c(0.56, 0.58, 0.57), coolers),
  Kit.painted(grey(0.13), coolers |> List.concatMap((b) => List.range(8.0) |> List.concatMap((k) => sides |> List.map((s) => Kit.box(b.x + 1.31 * s, 0.6 + 0.22 * k, b.z, 0.03, 0.10, 4.2))))),
  Kit.painted(grey(0.22), coolers |> List.concatMap((b) => [Kit.box(b.x, 0.0, b.z - 1.8, 2.4, 0.25, 0.2), Kit.box(b.x, 0.0, b.z + 1.8, 2.4, 0.25, 0.2)])),
  Kit.covered(Rounds.turned(18.0, [(0.5, -0.5), (0.5, 0.5), (0.44, 0.5), (0.44, -0.4)]), Kit.paintTexture, 3.0, grey(0.36), fansAt |> List.map((p) => Kit.box(Vec3.x(p), 2.52, Vec3.z(p), 2.0, 0.24, 2.0))),
  Kit.painted(grey(0.07), blades),
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, grey(0.48), pipes),
])

// ---- On its walls ----------------------------------------------------------------------------------

let lined = hall.x - 0.06
// Down a side: what all of it runs on.
let down = (w: Fittings.Wall, s: float): Fittings.Parts => Fittings.on(w, List.flatten([
  [Fittings.conduit([(s * (hall.z0 + 0.06), 3.0), (s * (hall.z1 - 0.06), 3.0)]), Fittings.extinguisher(s * -12.6), Fittings.alarm(s * -12.1)],
  [-9.0, -8.2, -7.4, 6.0, 6.8, 7.6] |> List.map((z) => Fittings.panel(s * z, 0.9, 3.0)), [-3.0, 3.0, 12.0, 21.0] |> List.map((z) => Fittings.boxed(s * z, 0.45, 3.0)),
  [0.0, 15.0, 24.0] |> List.map((z) => Fittings.grille(s * z, 0.4, 1.8, 0.9))]))
// Along the hallway's bare lengths of wall, a socket in the skirting's shadow.
let socketed = (s: float): List<Fittings.Parts> => bare |> List.filter((m) => m.s == s) |> List.map((m) => Fittings.outlet(s * (pairZ(m.j) + 0.42), 0.36))
let fittings: Fittings.Parts = Fittings.all([
  down(Fittings.facingWest(lined), 1.0), down(Fittings.facingEast(0.0 - lined), -1.0),
  Fittings.all(sides |> List.map((s) => Fittings.sprinklers(hall.h, v(13.4 * s, 4.1, hall.z0 + 0.06), v(13.4 * s, 4.1, hall.z1 - 0.06)))),
  Fittings.on(Fittings.facingNorth(hall.z0 + 0.06), [Fittings.switch(1.7, 1.2), Fittings.switch(1.9, 1.2), Fittings.thermostat(2.3)]),
  Fittings.on(Fittings.facingWest(half), socketed(1.0)), Fittings.on(Fittings.facingEast(0.0 - half), socketed(-1.0)),
  // The bedroom's: whoever is in the bed is plugged in.
  Fittings.on(Fittings.facingSouth(room.z1 - 0.05), [Fittings.outlet(-2.0, 0.45), Fittings.outlet(0.75, 0.45)]), Fittings.smoke(0.0, ceiling, roomMid),
  { Fittings.none with dark: Rounds.run(0.016, [v(bed.x + 0.29, 0.80, sat), v(bed.x + 0.80, 0.60, sat + 0.05), v(2.0, 0.16, sat + 0.12), v(2.0, 0.44, room.z1 - 0.07)]) },
  Fittings.on(Fittings.facingSouth(frontZ), [Fittings.panel(-6.0, 0.9, 4.0), Fittings.downpipe(14.6, top), Fittings.downpipe(-14.6, top), Fittings.grille(8.0, 3.0, 2.4, 1.0)])])

// ---- The site --------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([buildingScene, aisleScene, hallwayScene, bedScene, entryScene, coolerScene, Fittings.scene(fittings),
  Kit.clad(Finishes.tiles, c(0.60, 0.62, 0.62), [Kit.box(0.0, 0.0, mid, 2.0 * hall.x, apron + 0.02, deep)])]))
let marks: Scene.t = Scene.group([
  Kit.concrete(c(0.38, 0.38, 0.38), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, frontZ, 2.0 * hall.x, 3.0, 0.0), ..coolers |> List.map((b) => Kit.laid(b.x, apron + 0.009, b.z, 3.6, 5.6, 0.0))]),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, outer, bodies, homeWalls, roomWalls, coolers, pipes, posts,
  [Kit.box(bed.x, 0.0, bed.z, 1.6, 0.95, 2.2), Kit.box(-0.25, 0.0, room.z1 - 0.32, 0.5, 1.0, 0.42), leaf]])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 4.0, z: -5.0, r: 0.80, g: 0.92, b: 1.0, intensity: 1.2, range: 22.0 },
  { x: 0.0, y: 1.9, z: 14.5, r: 1.0, g: 0.76, b: 0.44, intensity: 1.1, range: 10.0 },
  { x: -0.2, y: 1.2, z: 26.4, r: 1.0, g: 0.74, b: 0.42, intensity: 1.2, range: 8.0 },
  { x: 0.0, y: 5.6, z: -19.5, r: 0.86, g: 0.95, b: 1.0, intensity: 1.8, range: 28.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (0.0, -11.6, 0.0, -0.02) }
