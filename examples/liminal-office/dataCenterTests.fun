// The data center's checks (dataCenter.fun; roadsideTests.fun's cover every site).

let ground: List<Parks.Turned> = RoadsideTests.inTheWay(DataCenter.apron, DataCenter.solids)
let clear = RoadsideTests.clearWalk
let room = DataCenter.room
// In at the door, up the middle aisle and into the room at its end; no other way in.
expect clear(ground, 0.0, -26.0, 0.0, room.z0 + 1.4)
expect RoadsideTests.onlyFront(DataCenter.outer, DataCenter.mid)
// Up the aisles either side and in to the room's back corners.
expect [-5.2, 5.2, -10.4, 10.4] |> List.all((x) => clear(ground, 0.0, -11.5, x, -11.5) && clear(ground, x, -11.5, x, 24.0))
expect clear(ground, -10.4, 24.0, -3.4, 24.0) && clear(ground, 3.4, 24.0, 10.4, 24.0)
// It starts as cabinets both sides, ends as house, and is a bit of each between.
let homesIn = (from: float, to: float): float => List.length(DataCenter.middles |> List.filter((m) => m.home && m.j >= from && m.j < to))
let between = homesIn(5.0, DataCenter.homeFrom)
expect homesIn(0.0, 5.0) == 0.0 && homesIn(DataCenter.homeFrom, DataCenter.pairs) == 2.0 * (DataCenter.pairs - DataCenter.homeFrom)
expect between > 2.0 && between < 2.0 * (DataCenter.homeFrom - 5.0) - 2.0
