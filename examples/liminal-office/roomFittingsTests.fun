// The offices' and houses' fittings: on their walls, off the openings.

open Layout

// Which of room `i`'s inner walls a fitting's spot is by, and how far along;
// overhead ones have none.
let sideOf = (l: Layout, f: RoomFittings.Fitted): Option.t<(Side, float)> =>
  let r = RoomFittings.innerOf(l, f.cell) in
  let (x, z) = (Vec3.x(f.at), Vec3.z(f.at)) in
  let by = (a: float, b: float): bool => Math.abs(a - b) < 0.101 in
  if by(z, r.z1) then Option.Some((North, x)) else if by(z, r.z0) then Option.Some((South, x))
  else if by(x, r.x1) then Option.Some((East, z)) else if by(x, r.x0) then Option.Some((West, z)) else Option.None
// Clear of the doors, windows and plates in its wall, at its own height.
let onWall = (l: Layout, f: RoomFittings.Fitted): bool =>
  match sideOf(l, f) with
  | Option.None => true
  | Option.Some(e) =>
    let (s, a) = e in
    let y = Vec3.y(f.at) - Building.baseOf(l, Building.roomAt(l, f.cell)) in
    (Building.holesIn(l, f.cell, s) |> List.all((h) => a < h.lo - 0.09 || a > h.hi + 0.09 || y < h.bottom - 0.1 || y > h.top + 0.1))
      && (RoomFittings.taken(l, f.cell, s) |> List.all((q) => a < q.lo - 0.09 || a > q.hi + 0.09 || y > 2.3))
expect RoomFittings.office |> List.all((f) => onWall(OfficeLayout.layout, f))
expect RoomFittings.house |> List.all((f) => onWall(HouseLayout.layout, f))

// Every plate is within a centimetre of its room's walls.
let flush = (l: Layout, f: RoomFittings.Fitted): bool =>
  let r = RoomFittings.innerOf(l, f.cell) in
  f.parts.pale |> List.filter((b) => b.w == 0.074) |> List.all((b) =>
    [b.x - r.x0, r.x1 - b.x, b.z - r.z0, r.z1 - b.z] |> List.any((d) => d > 0.0 && d < 0.01))
let sockets = (fs: List<RoomFittings.Fitted>): float => fs |> List.concatMap((f) => f.parts.pale) |> List.filter((b) => b.w == 0.074) |> List.length
expect sockets(RoomFittings.office) > 60.0 && (RoomFittings.office |> List.all((f) => flush(OfficeLayout.layout, f)))
expect sockets(RoomFittings.house) > 20.0 && (RoomFittings.house |> List.all((f) => flush(HouseLayout.layout, f)))

// Only 207 is the other way up: its sockets by the ceiling, its vent in the floor.
let highSockets = RoomFittings.office |> List.filter((f) => Vec3.y(f.at) - Building.baseOf(OfficeLayout.layout, Building.roomAt(OfficeLayout.layout, f.cell)) < 0.4
  && (f.parts.pale |> List.any((b) => b.y > Vec3.y(f.at) + 1.0)))
expect (Building.roomAt(OfficeLayout.layout, RoomFittings.wrongRoom)).name == "207"
expect List.length(highSockets) > 2.0 && (highSockets |> List.all((f) => f.cell == RoomFittings.wrongRoom))
expect RoomFittings.office |> List.any((f) => f.cell == RoomFittings.wrongRoom && (f.parts.dark |> List.any((b) => b.w > 0.5 && Math.abs(b.y - OfficeLayout.storey) < 0.02)))

// Boxes a building: a few thousand triangles, a model to a room.
let boxes = (fs: List<RoomFittings.Fitted>): float => fs |> List.concatMap((f) => RoomFittings.boxesOf(f.parts)) |> List.length
expect 12.0 * boxes(RoomFittings.office) < 12000.0 && 12.0 * boxes(RoomFittings.house) < 5000.0
expect List.length(RoomFittings.scenesFor("office", true)) == List.length(RoomFittings.scenesFor("office", false))
expect List.isEmpty(RoomFittings.scenesFor("mall", false))
