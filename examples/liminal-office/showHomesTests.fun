// The show homes' checks (showHomes.fun; roadsideTests.fun's cover every site).

let ground: List<Parks.Turned> = RoadsideTests.inTheWay(ShowHomes.apron, ShowHomes.solids)
let clear = RoadsideTests.clearWalk
let hall = ShowHomes.hall
// In at the doors and up the street to the last house; no other way in.
expect clear(ground, 0.0, -28.0, 0.0, 12.0)
expect RoadsideTests.shutOut(ShowHomes.outer, 0.0, ShowHomes.hallMid, 40.0, 5.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// Along each side of it, before the houses, and in between two of them.
expect [-1.0, 1.0] |> List.all((s) => clear(ground, 2.6 * s, -13.0, 2.6 * s, 11.0) && clear(ground, 2.6 * s, -2.6, 19.6 * s, -2.6))
// Into the one that isn't built, by its way in and not its studs.
let doorway = (ShowHomes.wayIn.x0 + ShowHomes.wayIn.x1) / 2.0
expect clear(ground, 2.6, 11.2, 6.5, 11.7) && clear(ground, 6.5, 11.7, doorway, 13.6) && clear(ground, doorway, 13.6, doorway, 20.0) && not clear(ground, 16.0, 13.6, 16.0, 20.0)
// Every house fits: under the ceiling, inside the walls, and off the others.
expect ShowHomes.homes |> List.all((h) => h.y + HouseExterior.ridgeOf(HouseLayout.layout) + 0.9 < hall.h)
expect ShowHomes.homeWalls |> List.all((b) => let r = ParkTests.boundsOf(b) in r.x0 > 0.0 - hall.x + 1.0 && r.x1 < hall.x - 1.0 && r.z0 > hall.z0 + 2.0 && r.z1 < hall.z1 - 1.0)
let plots = ShowHomes.homeWalls |> List.map(ParkTests.boundsOf)
expect plots |> List.indexedMap((i, a) => plots |> List.indexedMap((j, b) => i == j || a.x1 < b.x0 || b.x1 < a.x0 || a.z1 < b.z0 || b.z1 < a.z0) |> List.all((ok) => ok)) |> List.all((ok) => ok)
