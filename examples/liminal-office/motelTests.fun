// The motel's checks (motel.fun; roadsideTests.fun's cover every site).

let onLot = RoadsideTests.inTheWay(Motel.apron, Motel.solids)
let onWalk = RoadsideTests.inTheWay(Motel.wing.low, Motel.solids)
let onGallery = RoadsideTests.inTheWay(Motel.wing.high, Motel.solids)
// Whether a player can walk straight from (x0, z0) to (x1, z1) among `bs`.
let clear = (bs: List<Parks.Turned>, x0: float, z0: float, x1: float, z1: float): bool =>
  not (bs |> List.any((b) => Parks.blocking(RoadsideTests.girth, { x0: x0, z0: z0, x1: x1, z1: z1 }, b)))

// Into the lot, between the sign and the pool, to the walk; and along both
// floors, but for the machine on the walk.
expect clear(onLot, 1.2, -17.5, 1.2, 9.4)
expect clear(onWalk, -18.0, 9.3, 11.0, 9.3) && clear(onWalk, 13.1, 9.3, 19.0, 9.3) && clear(onGallery, -19.0, 9.3, 19.0, 9.3)
// The gallery's rails close its ends.
expect not clear(onGallery, 19.0, 9.3, 21.0, 9.3) && not clear(onGallery, -19.0, 9.3, -21.0, 9.3)
// Three rooms open, on both floors: through each door and to the bed's side.
// Every other door is shut.
expect List.length(Motel.openRooms) == 3.0
expect Motel.rooms |> List.all((r) =>
  let x = r.x + Motel.doorX in clear(if r.y == Motel.wing.low then onWalk else onGallery, x, 9.6, x, 14.6) == r.isOpen)
// Onto the walk is a step within the walker's 20 cm. The stairs' slope is
// under its 40 degrees, clear to its foot, and opens on the gallery.
expect Motel.wing.low - Motel.apron < 0.2 && Motel.ramp.tilt < 0.0 && Motel.ramp.tilt > 0.0 - 0.65
expect clear(onLot, Motel.stepAt(0.0) - 2.5, Motel.stair.z, Motel.stepAt(0.0) - 1.0, Motel.stair.z)
expect clear(onGallery, Motel.stair.x, Motel.stair.z, Motel.stair.x, 9.3)
// The pool is fenced all round.
expect Motel.fences |> List.all((f) => not clear(onLot, Motel.pool.x, Motel.pool.z + 0.1, f.x + (f.x - Motel.pool.x) * 0.1, f.z + (f.z - Motel.pool.z) * 0.1))
// Small enough for the headset.
expect Model.inspect(Motel.still).triangles < 40000.0
