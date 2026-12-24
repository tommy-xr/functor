// What's on the walls of the kit's buildings (fittings.fun), mostly from their
// layouts: sockets along the clear lengths of wall, a switch inside a room's
// door, vents and smoke alarms overhead, and what an archetype adds.
//
// Not in the bake. Each cell's are one model on a lightmap of their own, a
// texel a fitting: the light its room's lamps leave there (debris.fun; in
// the cinema an even one), so
// the flashlight finds them as it does the wall.

open Layout

let v = Vec3.make

// A fitting in cell `cell`, in the archetype's space, standing `out` from its
// surface, lit as at `at`.
type Fitted = { cell: float, at: Vec3.t, out: Vec3.t, parts: Fittings.Parts }

// ---- Where -------------------------------------------------------------------------

// Room `i`'s inner wall on `s`: the wall, and its `u` for a metre along the layout.
let wallOf = (r: Rect, s: Side): (Fittings.Wall, float) =>
  match s with
  | North => (Fittings.facingSouth(r.z1), -1.0)
  | South => (Fittings.facingNorth(r.z0), 1.0)
  | East => (Fittings.facingWest(r.x1), 1.0)
  | West => (Fittings.facingEast(r.x0), -1.0)
// A point `out` from that wall, `a` along the layout and `y` up.
let pointOn = (r: Rect, s: Side, a: float, y: float, out: float): Vec3.t =>
  match s with
  | North => v(a, y, r.z1 - out)
  | South => v(a, y, r.z0 + out)
  | East => v(r.x1 - out, y, a)
  | West => v(r.x0 + out, y, a)
let innerOf = (l: Layout, i: float): Rect => Building.inner(l, Building.roomAt(l, i).rect)
let raised = (y: float, p: Fittings.Parts): Fittings.Parts => p |> Fittings.mapped(List.map(Kit.shift(0.0, y, 0.0)))
// `make(u)` on room `i`'s wall, `a` along it, its light taken at `y`.
let hung = (l: Layout, i: float, s: Side, a: float, y: float, make: (float) => Fittings.Parts): Fitted =>
  let r = innerOf(l, i) in
  let base = Building.baseOf(l, Building.roomAt(l, i)) in
  let (wall, along) = wallOf(r, s) in
  { cell: i, at: pointOn(r, s, a, base + y, 0.1), out: pointOn(r, s, a, 0.0, 1.0) |> Vec3.sub(pointOn(r, s, a, 0.0, 0.0)), parts: Fittings.on(wall, [make(along * a)]) |> raised(base) }
// `make(x, y, z)` in room `i`'s ceiling. Its light comes back off the floor.
let overhead = (l: Layout, i: float, x: float, z: float, make: (float, float, float) => Fittings.Parts): Fitted =>
  let base = Building.baseOf(l, Building.roomAt(l, i)) in
  { cell: i, at: v(x, base + 1.0, z), out: v(0.0, -1.0, 0.0), parts: make(x, base + l.ceiling, z) }

// What stands along a wall, floor up: its doors, and the plates on it.
let plateWidth = (s: Sign): float =>
  match s with
  | LiftDoor => 1.1
  | ShutDoor => 0.9
  | Niche => 1.4
  | _ => 0.0
let taken = (l: Layout, i: float, s: Side): List<Building.Hole> => List.append(
  l.fixtures |> List.filter((f) => f.room == i && f.side == s && plateWidth(f.sign) > 0.0)
    |> List.map((f) => { lo: f.at - plateWidth(f.sign) / 2.0, hi: f.at + plateWidth(f.sign) / 2.0, bottom: 0.0, top: 0.0 }),
  Building.doorHolesIn(l, i, s) |> List.map((h) => { h with top: 0.0 }))
// The clear lengths between them.
let clear = (l: Layout, i: float, s: Side): List<Building.Piece> =>
  let r = innerOf(l, i) in
  let (lo, hi) = if s == North || s == South then (r.x0, r.x1) else (r.z0, r.z1) in
  Building.pieces(lo, hi, 0.0, taken(l, i, s) |> List.sortBy((h) => h.lo))

// ---- What ------------------------------------------------------------------------

// A socket to each clear length of wall, one more for every 4.5 m past the first, but not by a stair.
let spacing = 4.5
let socketsIn = (l: Layout, i: float): List<Fitted> => Portals.sides |> List.concatMap((s) =>
  clear(l, i, s) |> List.filter((q) => q.u1 - q.u0 > 1.6) |> List.concatMap((q) =>
    let n = Math.max(1.0, Math.floor((q.u1 - q.u0) / spacing)) in
    List.range(n) |> List.map((k) => hung(l, i, s, q.u0 + (q.u1 - q.u0) * (k + 0.5) / n, 0.35, (u) => Fittings.outlet(u, 0.35)))))
// A switch by the first of room `i`'s doors with wall enough beside it.
let switchIn = (l: Layout, i: float): List<Fitted> => Portals.sides |> List.concatMap((s) =>
  let free = clear(l, i, s) in
  let fits = (a: float): bool => free |> List.any((q) => a > q.u0 + 0.15 && a < q.u1 - 0.10) in
  Building.doorHolesIn(l, i, s) |> List.filter((h) => h.hi - h.lo < 1.3) |> List.concatMap((h) => [h.hi + 0.2, h.lo - 0.2])
    |> List.filter(fits) |> List.map((a) => hung(l, i, s, a, 1.2, (u) => Fittings.switch(u, 1.2)))) |> List.take(1.0)
// Overhead: a vent in the middle of a room with panels, a smoke alarm in a
// corridor, between its first two.
let ceilingIn = (l: Layout, i: float): List<Fitted> =>
  let room = Building.roomAt(l, i) in
  let r = room.rect in
  let (x, z) = ((r.x0 + r.x1) / 2.0, (r.z0 + r.z1) / 2.0) in
  if room.kind == Corridor then
    (let (ax, az) = match room.panels with
      | [p, ..rest] => if r.x1 - r.x0 > r.z1 - r.z0 then (p.x + 1.5, z) else (x, p.z + 1.5)
      | _ => (x, z) in
    [overhead(l, i, ax, az, Fittings.smoke)])
  else if List.length(room.panels) > 1.0 then [overhead(l, i, x, z, (a, b, c) => Fittings.vent(a, b, c, 0.55))]
  else []
let roomOf = (l: Layout, i: float): List<Fitted> =>
  let kind = Building.roomAt(l, i).kind in
  match kind with
  | Stair => switchIn(l, i)
  | StairHall => switchIn(l, i)
  | Corridor => List.append(ceilingIn(l, i), socketsIn(l, i))
  | Outside => []
  | _ => List.flatten([socketsIn(l, i), switchIn(l, i), ceilingIn(l, i)])

// How high room `i`'s walls go: a stair's foot, to the ceiling of the floor over it.
let topOf = (l: Layout, i: float): float => if Building.isStairFoot(l, i) then l.storey + l.ceiling else l.ceiling
// Conduit up from each lamp in room `i` to its ceiling.
let lampFeeds = (l: Layout, i: float): List<Fitted> => l.lamps |> List.filter((q) => q.room == i) |> List.map((q) =>
  hung(l, i, q.side, q.at, (q.y + topOf(l, i)) / 2.0, (u) => Fittings.conduit([(u, q.y + 0.1), (u, topOf(l, i))])))

// What to do about a fire.
let fireBy = (l: Layout, i: float, s: Side, a: float): List<Fitted> => [hung(l, i, s, a, 1.2, Fittings.extinguisher), hung(l, i, s, a + 0.45, 1.3, Fittings.alarm)]
// Turned over: what's low on room `i`'s walls is as far from the ceiling.
let overturned = (l: Layout, i: float, fs: List<Fitted>): List<Fitted> =>
  let base = Building.baseOf(l, Building.roomAt(l, i)) in
  fs |> List.map((f) => if f.cell != i then f else
    { f with out: v(Vec3.x(f.out), 0.0 - Vec3.y(f.out), Vec3.z(f.out)), parts: f.parts |> Fittings.mapped(List.map((b) => { b with y: 2.0 * base + l.ceiling - b.y })) })

// ---- An archetype's --------------------------------------------------------------

let officeRooms = OfficeLayout.layout.rooms |> List.length |> List.range
// An empty room upstairs, 207, was put together the other way up.
let wrongRoom = 21.0
let office: List<Fitted> =
  let l = OfficeLayout.layout in
  List.flatten([
    officeRooms |> List.concatMap((i) => roomOf(l, i)) |> overturned(l, wrongRoom),
    lampFeeds(l, 11.0), lampFeeds(l, 12.0),
    // The stairwell's breakers; by each corridor's stair door, what to do about a fire.
    [12.2, 13.0] |> List.map((x) => hung(l, 11.0, North, x, 1.4, (u) => Fittings.panel(u, 0.9, topOf(l, 11.0)))),
    fireBy(l, 2.0, East, 22.2), fireBy(l, 14.0, South, 17.9),
    [hung(l, 5.0, West, 5.0, 1.5, Fittings.thermostat), hung(l, 13.0, East, 5.0, 1.5, Fittings.thermostat)],
  ])
let house: List<Fitted> =
  let l = HouseLayout.layout in
  List.flatten([
    List.range(List.length(l.rooms)) |> List.concatMap((i) => roomOf(l, i)),
    // The den's breakers, and the heating upstairs.
    [hung(l, 5.0, East, 11.4, 1.4, (u) => Fittings.panel(u, 0.9, l.ceiling)), hung(l, 7.0, North, 3.0, 1.5, Fittings.thermostat)],
  ])

// Between the lifts, a call button in each gap: only down, on every floor.
let lifts = (l: Layout, i: float): List<Fitted> => [12.8, 14.4] |> List.map((x) => hung(l, i, North, x, 1.1, (u) =>
  { Fittings.none with metal: [Kit.box(u, 1.0, 0.006, 0.11, 0.22, 0.012)], dark: [Kit.box(u, 1.07, 0.015, 0.05, 0.05, 0.014)],
    pale: [-0.014, 0.014] |> List.map((k) => Kit.bar(0.006, v(u + k, 1.103, 0.022), v(u, 1.087, 0.022))) }))
// A tower's typical floor, in its bake's space (rooms 1 to 8), and its ground
// floor, in the ends' (0 to 7). The stair's head on the roof goes bare.
let towerFloor: List<Fitted> =
  let l = TowerLayout.typical in
  List.flatten([
    List.range(TowerLayout.cellsPerFloor) |> List.concatMap((j) => roomOf(l, Tower.typicalFirst + j)), lifts(l, 2.0), fireBy(l, 3.0, North, 11.0),
    [hung(l, 5.0, North, 12.4, 1.4, (u) => Fittings.panel(u, 0.9, l.ceiling))]])
let towerGround: List<Fitted> =
  let l = TowerLayout.ends in
  List.flatten([List.range(TowerLayout.cellsPerFloor) |> List.concatMap((j) => roomOf(l, j)), lifts(l, 3.0), fireBy(l, 1.0, North, 11.0)])

// The cinema's by hand: its walls carry columns and posters its layout doesn't.
let cinema: List<Fitted> =
  let l = CinemaLayout.layout in
  let sockets = (i: float, s: Side, xs: List<float>): List<Fitted> => xs |> List.map((a) => hung(l, i, s, a, 0.35, (u) => Fittings.outlet(u, 0.35))) in
  // The service corridors, 3 m high: what everything out front runs on.
  let feed = 2.7 in
  let run = (i: float, s: Side, a: float, b: float, boxes: List<float>): List<Fitted> => List.append(
    [hung(l, i, s, (a + b) / 2.0, 1.5, (u) => let h = (b - a) / 2.0 in Fittings.conduit([(u - h, feed), (u + h, feed)]))],
    boxes |> List.map((x) => hung(l, i, s, x, 0.6, (u) => Fittings.boxed(u, 0.6, feed)))) in
  List.flatten([
    sockets(CinemaLayout.lobby, West, [2.0, 14.0]), sockets(CinemaLayout.lobby, South, [18.0, 41.0]), sockets(CinemaLayout.lobby, East, [6.0]), sockets(CinemaLayout.lobby, North, [22.0, 28.0, 34.0]),
    [hung(l, CinemaLayout.lobby, South, 28.1, 1.2, (u) => Fittings.switch(u, 1.2))], fireBy(l, CinemaLayout.lobby, East, 9.6),
    sockets(CinemaLayout.corridorB, South, [25.5, 33.5, 41.5]), fireBy(l, CinemaLayout.corridorB, North, 25.1),
    run(CinemaLayout.serviceN, West, 18.12, 37.5, [21.0, 28.0, 34.0]), run(CinemaLayout.serviceW, North, 0.16, 12.6, [3.0, 9.0]), run(CinemaLayout.serviceN, North, 12.6, 14.8, []),
    [24.6, 25.4, 26.2] |> List.map((z) => hung(l, CinemaLayout.serviceN, West, z, 1.4, (u) => Fittings.panel(u, 0.9, feed))),
    fireBy(l, CinemaLayout.serviceN, East, 24.4),
  ])
// In auditorium 3 somebody has walked up to the screen, and on up it.
let cinemaPrints = Fittings.prints(Fittings.climb(Fittings.facingNorth(innerOf(CinemaLayout.layout, CinemaLayout.east).z0 + 0.03), 36.3, 0.0, 4.2, 3.4, 0.0))
  |> Scene.inCells([CinemaLayout.east])

// ---- Drawing ---------------------------------------------------------------------

// The finishes, in Fittings.scene's colours: pale, metal, dark, red, round.
let finishes = [(0.62, 0.62, 0.62), (0.34, 0.34, 0.34), (0.025, 0.025, 0.025), (0.42, 0.04, 0.03), (0.40, 0.40, 0.40)]
let degrees = (a: float): float => a * 180.0 / Math.pi
let boxOf = (k: float, h: float, roll: float, b: Parks.Turned): List<Furniture.Solid> =>
  [Furniture.part(k, 0.0 - b.w / 2.0, 0.0 - h / 2.0, 0.0 - b.d / 2.0, b.w / 2.0, h / 2.0, b.d / 2.0)]
    |> Furniture.moved((q) => q |> Furniture.rolled(roll) |> Furniture.tilted(degrees(b.tilt)) |> Furniture.yawed(degrees(b.yaw)), v(b.x, b.y, b.z))
// A round one is eight-sided: four boxes, an eighth of a turn apart.
let barOf = (k: float, b: Parks.Turned): List<Furniture.Solid> => List.range(4.0) |> List.concatMap((j) => boxOf(k, 0.414 * b.w, 45.0 * j, b))
let boxesOf = (p: Fittings.Parts): List<Furniture.Solid> => List.flatten([
  [p.pale, p.metal, p.dark, p.red] |> List.indexedMap((k, bs) => bs |> List.concatMap((b) => boxOf(k, b.h, 0.0, b))) |> List.flatten,
  p.can |> List.concatMap((b) => barOf(3.0, b)), p.round |> List.concatMap((b) => barOf(4.0, b))])
// A fitting's faces, less those to its wall.
let facesOf = (f: Fitted): List<Furniture.Slab> => boxesOf(f.parts) |> List.concatMap(Furniture.slabsOf)
  |> List.filter((s) => Vec3.dot(f.out, s.a |> Vec3.cross(s.b) |> Vec3.normalize) > -0.99)
let strip = (n: float, rows: float, texels: List<(float, float, float)>): Texture.pixels =>
  { width: n, height: rows, format: Texture.Rgb8, colorSpace: Texture.Linear,
    pixels: Bytes.fromU8(texels |> List.concatMap((t) => let (r, g, b) = t in [r, g, b] |> List.map((c) => Math.clamp(0.0, 255.0, Math.round(255.0 * c))))) }
let palette = Texture.fromPixels(strip(List.length(finishes), 1.0, finishes))

// What the night bake's ambient leaves in a room with no lamp.
let ambient = 0.035
// The light on a fitting: its wall's, some of it bounced; one overhead has the floor's.
let lightOf = (l: Layout, ambient: float, day: bool, f: Fitted): (float, float, float) =>
  let n = if Vec3.y(f.out) == 0.0 then f.out else v(0.0, 1.0, 0.0) in
  Debris.lightOn(l, f.cell, f.at, day, ambient, (to) => Math.max(0.3, Vec3.dot(n, to)))
// The light on each of `fs`, a column each, by which way a face looks: down,
// out, up. Half of it: the lightmap's scale is the bake's.
let lightOn = (l: Layout, ambient: float, day: bool, fs: List<Fitted>): Asset.Texture =>
  let lit = fs |> List.map((f) => lightOf(l, ambient, day, f)) in
  Texture.fromPixels(strip(List.length(fs), 3.0, [0.6, 0.85, 1.0] |> List.concatMap((k) => lit |> List.map((e) =>
    let (r, g, b) = e in let s = k / Building.bakeScale in (r * s, g * s, b * s)))))

// A room's fittings, by night and by day, and the cells they're in.
type Drawn = { room: float, cells: List<float>, night: Scene.t, day: Scene.t }
let roomDrawn = (l: Layout, ambient: float, i: float, fs: List<Fitted>): Drawn =>
  let n = List.length(fs) in
  let faces = fs |> List.indexedMap((k, f) => facesOf(f) |> List.map((s) => { k: k, swatch: s.swatch, q: { o: s.o, a: s.a, b: s.b } })) |> List.flatten in
  let each = (xs: List<float>): List<float> => List.flatten([xs, xs, xs, xs]) in
  let model = Model.static({
    positions: Building.positionsOf(faces |> List.map((f) => { mat: 0.0, q: f.q })),
    normals: Bytes.fromF32le(faces |> List.concatMap((f) => each(Building.xyz(Building.normalOf(f.q))))),
    uvs: Bytes.fromF32le(faces |> List.concatMap((f) => each([(f.swatch + 0.5) / List.length(finishes), 0.5]))),
    uvs2: Bytes.fromF32le(faces |> List.concatMap((f) =>
      each([(f.k + 0.5) / n, (1.5 + Math.round(Vec3.y(Building.normalOf(f.q)))) / 3.0]))),
    triangles: Building.quadTriangles(List.length(faces)),
    groups: [{ first: 0.0, count: 2.0 * List.length(faces), texture: Option.Some(palette), unlit: false, emissive: 0.0 }],
    lightmap: Option.Some({ texture: lightOn(l, ambient, false, fs), scale: Building.bakeScale, floor: Color.rgb(0.0, 0.0, 0.0) }) }) in
  // A stairwell's rise past its foot, into the cell over it.
  let night = Scene.modelOf(model) in
  { room: i, cells: [i, ..l.flights |> List.filter((q) => q.lower == i) |> List.map((q) => q.upper)], night: night, day: night |> Scene.withLightmap(lightOn(l, ambient, true, fs)) }
let drawnOf = (l: Layout, ambient: float, fs: List<Fitted>): List<Drawn> =>
  List.range(List.length(l.rooms)) |> List.map((i) => (i, fs |> List.filter((f) => f.cell == i))) |> List.filter((e) => let (i, own) = e in not List.isEmpty(own))
    |> List.map((e) => let (i, own) = e in roomDrawn(l, ambient, i, own))
let officeDrawn = drawnOf(OfficeLayout.layout, ambient, office)
let houseDrawn = drawnOf(HouseLayout.layout, ambient, house)
let floorDrawn = drawnOf(TowerLayout.typical, ambient, towerFloor)
let groundDrawn = drawnOf(TowerLayout.ends, ambient, towerGround)
// The cinema's lamps aren't in its layout: an even light, bright in the
// service corridors' white tile.
let inService = (f: Fitted): bool => f.cell == CinemaLayout.serviceN || f.cell == CinemaLayout.serviceW
let cinemaDrawn = List.append(drawnOf(CinemaLayout.layout, 0.8, cinema |> List.filter(inService)),
  drawnOf(CinemaLayout.layout, Debris.baseFor("cinema"), cinema |> List.filter((f) => not inService(f))))
// Kept on the GPU, as the interiors are (archetypes.fun).
let resident = Scene.keepResident(Scene.group([officeDrawn, houseDrawn, floorDrawn, groundDrawn, cinemaDrawn] |> List.flatten |> List.concatMap((d) => [d.night, d.day])))

let placed = (day: bool, ds: List<Drawn>): List<Scene.t> => ds |> List.map((d) => (if day then d.day else d.night) |> Scene.inCells(d.cells))
// Room `i` of the typical floor's bake on floor `k` + 1 of a tower: its cell, and how far up.
let onFloor = (k: float, i: float): (float, float) => (Tower.cellOf(k + 1.0, i - Tower.typicalFirst), k * TowerLayout.storey)
// A tower of `n` typical floors: the one floor's, `n` times over the ground's.
let towerScenes = (n: float, day: bool): List<Scene.t> => List.append(placed(day, groundDrawn),
  List.range(n) |> List.concatMap((k) => floorDrawn |> List.map((d) =>
    let (cell, up) = onFloor(k, d.room) in
    (if day then d.day else d.night) |> Scene.translate(v(0.0, up, 0.0)) |> Scene.inCells([cell]))))
// What archetype `name`'s interiors draw.
let scenesFor = (name: string, day: bool): List<Scene.t> =>
  match name with
  | "office" => placed(day, officeDrawn)
  | "house-ochre" => placed(day, houseDrawn)
  | "house-magenta" => placed(day, houseDrawn)
  | "tower-8" => towerScenes(8.0, day)
  | "tower-12" => towerScenes(12.0, day)
  | "tower-16" => towerScenes(16.0, day)
  | "cinema" => [cinemaPrints, ..placed(day, cinemaDrawn)]
  | _ => []
