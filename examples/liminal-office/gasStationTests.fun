// The gas station's checks (gasStation.fun; roadsideTests.fun's cover every site).

// Whether a player (a capsule's radius) at (x, z) touches something taller
// than a step.
let blocked = (x: float, z: float): bool => RoadsideTests.blocked(GasStation.kind, x, z)
// You can walk straight in to the diamond and on to the shop's front, and
// drive every lane but the one with a car left in it.
expect List.range(80.0) |> List.all((k) => not blocked(0.0, -12.0 + 0.18 * k))
expect blocked(GasStation.car.x, GasStation.car.z)
expect [-8.0, -2.5, 2.5] |> List.all((x) => List.range(40.0) |> List.all((k) => not blocked(x, -12.0 + 0.3 * k)))
expect blocked(5.0, GasStation.forecourt - 1.9) && blocked(0.0, GasStation.shopFront + 1.0)
// The diamond hangs at chest height, clear of the ground and the canopy.
expect GasStation.markerAt.y - Gem.reach * GasStation.markerAt.r > 0.5 && GasStation.markerAt.y + Gem.reach * GasStation.markerAt.r < 5.0
// From the apron, the kerbs are a step within the walker's 20 cm.
expect GasStation.kerb - GasStation.apron < 0.2
// Onto the apron from the island's ground at its lowest too (its slab reaches
// 5 cm under that).
expect IslandLayout.sinkOf.station - 0.05 + GasStation.apron < 0.2
// Small enough for the headset.
expect Model.inspect(GasStation.still).triangles < 14000.0
