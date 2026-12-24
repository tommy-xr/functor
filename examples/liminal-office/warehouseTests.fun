// The warehouse's checks (warehouse.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Warehouse.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Warehouse.apron)
let up = at(Warehouse.walk.y)
let hall = Warehouse.hall
let dock = Warehouse.dockMid
// In at the open dock and up the aisle, to the crates fallen across it.
expect clear(ground, dock, -24.0, dock, 7.0) && not clear(ground, dock, 7.0, dock, 12.0)
expect [-1.0, 0.0, 1.0] |> List.all((s) => not clear(ground, dock + s, 7.0, dock + s, 12.0))
// Round them: between the blocks, up the far side, and through to the other bay and its crate.
expect clear(ground, dock, 5.4, 4.9, 5.4) && clear(ground, 4.9, 5.4, 4.9, 16.3) && clear(ground, 4.9, 16.3, 8.0, 16.3) && clear(ground, 8.0, 16.3, 14.0, 5.0)
// Or the other way, to the shelves; and behind the fall, along the back.
expect clear(ground, dock, 5.4, -16.6, 5.4) && clear(ground, 4.9, 16.3, 4.9, 19.4) && clear(ground, 4.9, 19.4, dock, 19.4) && clear(ground, dock, 19.4, dock, 12.0)
// The other docks are shut, and so is every wall.
expect Warehouse.shutDocks |> List.all((x) => not clear(ground, x, -17.0, x, -12.0))
expect List.range(17.0) |> List.all((k) => let x = 2.6 * (k - 8.0) in not clear(ground, x, 24.6, x, 21.0))
expect List.range(14.0) |> List.all((k) => let z = 2.5 * k - 13.0 in [-1.0, 1.0] |> List.all((s) => not clear(ground, s * 24.0, z, s * 21.0, z)))
expect List.range(12.0) |> List.all((k) => let z = 2.4 * k - 13.0 in not clear(ground, 4.9, z, 8.0, z))
// Up the stair to the catwalk, round it, and through the wall to look down on the empty bay.
let rail = 0.0 - hall.x + 0.8
let back = hall.z1 - 0.8
expect Math.abs(Warehouse.up.ramp.tilt) < 0.65
expect clear(up, -19.55, 3.1, rail, 3.1) && clear(up, rail, 3.1, rail, back) && clear(up, rail, back, Warehouse.part + 1.8, back) && clear(up, rail, 3.1, rail, -11.0)
// Not off it.
expect not clear(up, rail, -11.0, rail, -14.0) && not clear(up, -19.0, 3.1, -17.0, 3.1) && not clear(up, -19.2, 3.1, -19.2, 5.5) && not clear(up, rail, -8.0, -19.0, -8.0) && not clear(up, -4.0, back, -4.0, 18.5) && not clear(up, Warehouse.part + 1.8, back, 10.0, back) && not clear(up, Warehouse.part + 1.8, back, Warehouse.part + 1.8, 19.0)
// Nothing stacked is through the crane, or on the catwalk; the crate on its hook hangs over your head.
expect List.append(Warehouse.crates |> List.map((k) => k.y + k.h), Warehouse.cans |> List.map((k) => k.y + Warehouse.can.h)) |> List.all((y) => y < Warehouse.bridge.y)
expect Warehouse.crates |> List.all((k) => k.x - k.w / 2.0 > Warehouse.walkIn.x + 0.3 && k.z + k.d / 2.0 < Warehouse.walkIn.z)
expect Warehouse.hook.y + Warehouse.swung.y > 2.4
// No crate is in a container: how far each reaches, turned.
let reach = (w: float, d: float, turn: float): float => 0.5 * (w * Math.abs(Math.cos(turn)) + d * Math.abs(Math.sin(turn)))
expect Warehouse.crates |> List.all((k) => Warehouse.cans |> List.all((o) =>
  k.y + k.h <= o.y || o.y + Warehouse.can.h <= k.y || Math.abs(k.x - o.x) > reach(k.w, k.d, k.turn) + reach(Warehouse.can.w, Warehouse.can.d, o.turn) || Math.abs(k.z - o.z) > reach(k.d, k.w, k.turn) + reach(Warehouse.can.d, Warehouse.can.w, o.turn)))
// Every room has a crate.
expect Warehouse.rooms |> List.indexedMap((i, _) => Warehouse.read |> List.any((e) => let (k, _) = e in Warehouse.roomOf(k) == i)) |> List.all((some) => some)
// Only the crate on the crane moves, and that's small.
expect Model.inspect(Warehouse.load).triangles < 500.0
