// The kit's buildings' fittings: on their walls, off the openings.

open Layout

// Its boxes' reach along its wall, out from it, and up from its floor.
type Reach = { lo: float, hi: float, near: float, far: float, foot: float, top: float }
let reachOf = (l: Layout, f: RoomFittings.Fitted): Reach =>
  let ps = RoomFittings.boxesOf(f.parts) |> List.concatMap(Furniture.cornersOf) in
  let lo = (g: (Vec3.t) => float) => ps |> List.map(g) |> List.minimum |> Option.defaultValue(0.0) in
  let hi = (g: (Vec3.t) => float) => ps |> List.map(g) |> List.maximum |> Option.defaultValue(0.0) in
  let along = if Math.abs(Vec3.x(f.out)) > 0.5 then Vec3.z else Vec3.x in
  // `at` is 10 cm out from the wall.
  let out = (p: Vec3.t): float => 0.1 + Vec3.dot(f.out, p |> Vec3.sub(f.at)) in
  let base = Building.baseOf(l, Building.roomAt(l, f.cell)) in
  { lo: lo(along), hi: hi(along), near: lo(out), far: hi(out), foot: lo(Vec3.y) - base, top: hi(Vec3.y) - base }
let sideOf = (f: RoomFittings.Fitted): Side =>
  if Vec3.x(f.out) > 0.5 then West else if Vec3.x(f.out) < -0.5 then East else if Vec3.z(f.out) > 0.5 then South else North
let onWalls = (fs: List<RoomFittings.Fitted>): List<RoomFittings.Fitted> => fs |> List.filter((f) => Vec3.y(f.out) == 0.0)
// Every one is against its own wall, where it was put, and off the doors,
// windows and plates in it.
let placed = (l: Layout, f: RoomFittings.Fitted): bool =>
  let q = reachOf(l, f) in
  let s = sideOf(f) in
  let a = if s == North || s == South then Vec3.x(f.at) else Vec3.z(f.at) in
  q.near > -0.002 && q.near < 0.025 && q.far < 0.25 && a - q.lo < 0.35 && q.hi - a < 0.35 && q.lo < a && q.hi > a && q.foot > 0.0 && q.top < RoomFittings.topOf(l, f.cell) + 0.03
    && (Building.holesIn(l, f.cell, s) |> List.all((h) => q.hi < h.lo || q.lo > h.hi || q.top < h.bottom || q.foot > h.top))
    && (RoomFittings.taken(l, f.cell, s) |> List.all((h) => q.hi < h.lo || q.lo > h.hi || q.foot > 2.2))
expect List.length(onWalls(RoomFittings.office)) > 60.0 && (onWalls(RoomFittings.office) |> List.all((f) => placed(OfficeLayout.layout, f)))
expect List.length(onWalls(RoomFittings.house)) > 20.0 && (onWalls(RoomFittings.house) |> List.all((f) => placed(HouseLayout.layout, f)))

expect List.length(onWalls(RoomFittings.towerFloor)) > 20.0 && (onWalls(RoomFittings.towerFloor) |> List.all((f) => placed(TowerLayout.typical, f)))
expect List.length(onWalls(RoomFittings.towerGround)) > 12.0 && (onWalls(RoomFittings.towerGround) |> List.all((f) => placed(TowerLayout.ends, f)))
// The cinema's are off its posters, columns and shut doors too, under its own
// ceilings, and its runs of conduit stay in their rooms.
let isRun = (f: RoomFittings.Fitted): bool => List.isEmpty(f.parts.pale) && List.isEmpty(f.parts.red)
let runs = RoomFittings.cinema |> List.filter(isRun)
let short = RoomFittings.cinema |> List.filter((f) => not isRun(f))
let busy: List<(float, Side, float, float)> = List.flatten([CinemaLayout.columns |> List.map((k) => (k.room, k.side, k.at, CinemaLayout.columnWidth / 2.0)),
  CinemaLayout.posters |> List.map((k) => (k.room, k.side, k.at, 0.55)), CinemaLayout.screens |> List.map((k) => (k.room, k.side, k.at, 0.8))])
expect short |> List.all((f) => placed(CinemaLayout.layout, f))
expect short |> List.all((f) => let q = reachOf(CinemaLayout.layout, f) in busy |> List.all((e) => let (i, s, at, half) = e in
  i != f.cell || s != sideOf(f) || q.hi < at - half || q.lo > at + half))
expect RoomFittings.cinema |> List.all((f) => reachOf(CinemaLayout.layout, f).top < (List.nth(f.cell, CinemaLayout.heights) |> Option.defaultValue(0.0)))
expect List.length(runs) == 3.0 && (runs |> List.all((f) =>
  let (q, r, s) = (reachOf(CinemaLayout.layout, f), Building.roomAt(CinemaLayout.layout, f.cell).rect, sideOf(f)) in
  let (lo, hi) = if s == North || s == South then (r.x0, r.x1) else (r.z0, r.z1) in q.lo > lo - 0.03 && q.hi < hi + 0.03))
// Each floor's stand where the tower stacks that floor's rooms.
let stacked = Tower.placedOf(8.0, Archetypes.typicalBaked, Archetypes.endsBaked)
expect List.range(8.0) |> List.all((k) => RoomFittings.floorDrawn |> List.all((d) => let (cell, up) = RoomFittings.onFloor(k, d.room) in
  stacked |> List.any((p) => p.cell == cell && Math.abs(p.dy - up) < 0.001)))
// The tower e2e counts on these (`TOWER8_FITTINGS`).
expect List.length(RoomFittings.scenesFor("tower-8", false)) == 70.0

// A lamp lights what's on the wall by it, even level with it; a dark room's
// take only the bake's ambient.
let red = (l: Layout, f: RoomFittings.Fitted): float => let (r, g, b) = RoomFittings.lightOf(l, RoomFittings.ambient, false, f) in r
expect RoomFittings.lampFeeds(OfficeLayout.layout, 11.0) |> List.all((f) => red(OfficeLayout.layout, f) > 0.12)
expect RoomFittings.office |> List.filter((f) => f.cell == RoomFittings.wrongRoom) |> List.all((f) => red(OfficeLayout.layout, f) == RoomFittings.ambient)

// Only 207 is the other way up: its sockets by the ceiling, its vent in the floor.
let highSockets = RoomFittings.office |> List.filter((f) => Vec3.y(f.at) - Building.baseOf(OfficeLayout.layout, Building.roomAt(OfficeLayout.layout, f.cell)) < 0.4
  && (f.parts.pale |> List.any((b) => b.y > Vec3.y(f.at) + 1.0)))
expect (Building.roomAt(OfficeLayout.layout, RoomFittings.wrongRoom)).name == "207"
expect List.length(highSockets) > 2.0 && (highSockets |> List.all((f) => f.cell == RoomFittings.wrongRoom))
expect RoomFittings.office |> List.any((f) => f.cell == RoomFittings.wrongRoom && (f.parts.dark |> List.any((b) => b.w > 0.5 && Math.abs(b.y - OfficeLayout.storey) < 0.02)))

// A few thousand triangles, a model to a room.
let faces = (fs: List<RoomFittings.Fitted>): float => fs |> List.concatMap(RoomFittings.facesOf) |> List.length
expect 2.0 * faces(RoomFittings.office) < 12000.0 && 2.0 * faces(RoomFittings.house) < 5000.0
expect 2.0 * faces(RoomFittings.towerFloor) < 6000.0 && 2.0 * faces(RoomFittings.cinema) < 8000.0
// None faces its wall, and by day they're under another light.
expect List.append(RoomFittings.office, RoomFittings.house) |> List.all((f) => RoomFittings.facesOf(f) |> List.all((s) => Vec3.dot(f.out, s.a |> Vec3.cross(s.b) |> Vec3.normalize) > -0.99))
expect not Scene.equals(Scene.group(RoomFittings.scenesFor("office", true)), Scene.group(RoomFittings.scenesFor("office", false)))
// The vents and smoke alarms are clear of the ceiling's panels.
expect [(OfficeLayout.layout, RoomFittings.office), (HouseLayout.layout, RoomFittings.house), (TowerLayout.typical, RoomFittings.towerFloor), (TowerLayout.ends, RoomFittings.towerGround)]
  |> List.concatMap((e) => let (l, fs) = e in fs |> List.map((f) => (l, f)))
  |> List.all((e) => let (l, f) = e in Vec3.y(f.out) == 0.0 || (Building.roomAt(l, f.cell).panels |> List.all((p) => Math.abs(p.x - Vec3.x(f.at)) > 0.9 || Math.abs(p.z - Vec3.z(f.at)) > 0.9)))
expect List.isEmpty(RoomFittings.scenesFor("mall", false))
