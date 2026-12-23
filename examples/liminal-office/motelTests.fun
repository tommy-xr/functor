// The motel's checks (motel.fun; roadsideTests.fun's cover every site).

// What stands taller than a step, or at head height, over a floor at `y`.
let around = (y: float): List<Parks.Turned> => Motel.solids |> List.map(RoadsideTests.upright)
  |> List.filter((b) => b.y + b.h / 2.0 > y + 0.2 && b.y - b.h / 2.0 < y + 1.8)
let onLot = around(Motel.apron)
let onWalk = around(Motel.wing.low)
let onGallery = around(Motel.wing.high)
// Whether a player can walk straight from (x0, z0) to (x1, z1) among `bs`.
let clear = (bs: List<Parks.Turned>, x0: float, z0: float, x1: float, z1: float): bool =>
  not (bs |> List.any((b) => Parks.blocking(0.3, { x0: x0, z0: z0, x1: x1, z1: z1 }, b)))

// Into the lot, between the sign and the pool, to the walk; and along both
// floors, but for the machine on the walk.
expect clear(onLot, 1.2, -17.5, 1.2, 9.4)
expect clear(onWalk, -18.0, 9.3, 11.0, 9.3) && clear(onWalk, 13.1, 9.3, 19.0, 9.3) && clear(onGallery, -19.0, 9.3, 19.0, 9.3)
// Three rooms open, on both floors: through each door and to the bed's side.
// Every other door is shut.
expect List.length(Motel.openRooms) == 3.0
expect Motel.rooms |> List.all((r) =>
  let x = r.x + Motel.doorX in clear(if r.y == Motel.wing.low then onWalk else onGallery, x, 9.6, x, 14.6) == r.isOpen)
// The stairs' risers are within the walker's 20 cm, the last onto the
// landing, which opens on the gallery.
expect Motel.riser < 0.2 && Motel.wing.low - Motel.apron < 0.2
expect clear(onGallery, Motel.stair.x, Motel.stair.z, Motel.stair.x, 9.3)
// The pool is fenced all round, and its water lies under its rim.
expect Motel.fences |> List.all((f) => not clear(onLot, Motel.pool.x, Motel.pool.z + 0.1, f.x + (f.x - Motel.pool.x) * 0.1, f.z + (f.z - Motel.pool.z) * 0.1))
// Small enough for the headset.
expect Model.inspect(Motel.still).triangles < 40000.0
