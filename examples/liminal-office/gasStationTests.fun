// The gas station's checks (gasStation.fun).

let v = Vec3.make
let half = { w: GasStation.size.w / 2.0, d: GasStation.size.d / 2.0 }
// Everything solid stands inside the plot, so it is solid only near it.
expect GasStation.solids |> List.all((b) =>
  Math.abs(b.x) + b.w / 2.0 <= half.w && Math.abs(b.z) + b.d / 2.0 <= half.d)

// Whether a player (a capsule's radius) at (x, z) touches something taller
// than a step.
let blocked = (x: float, z: float): bool => GasStation.solids |> List.any((b) =>
  b.y + b.h / 2.0 > 0.2 && Math.abs(x - b.x) < b.w / 2.0 + 0.35 && Math.abs(z - b.z) < b.d / 2.0 + 0.35)
// You can walk straight in to the marker and on to the shop's front, and
// drive every lane but the one with a car left in it.
expect List.range(80.0) |> List.all((k) => not blocked(0.0, -12.0 + 0.18 * k))
expect blocked(GasStation.car.x, GasStation.car.z)
expect [-8.0, -2.5, 2.5] |> List.all((x) => List.range(40.0) |> List.all((k) => not blocked(x, -12.0 + 0.3 * k)))
expect blocked(5.0, GasStation.forecourt - 1.9) && blocked(0.0, GasStation.shopFront + 1.0)
// The marker hangs at chest height, clear of the ground and the canopy.
expect GasStation.markerAt.y - 0.75 - 0.12 > 0.5 && GasStation.markerAt.y + 0.75 + 0.12 < 5.0

// The town's is on the block's ground, 10 m or more off its pad (at every
// corner and along each edge), and clear of the parks.
let edgeOf = (p: GasStation.Placement) => List.range(17.0) |> List.concatMap((k) => let t = k / 8.0 - 1.0 in
  [(t * half.w, half.d), (t * half.w, 0.0 - half.d), (half.w, t * half.d), (0.0 - half.w, t * half.d)])
  |> List.map((e) => let (x, z) = e in let w = Site.toWorld(p, v(x, 0.0, z)) in (Vec3.x(w), Vec3.z(w)))
expect edgeOf(GasStation.townStation) |> List.all((e) => let (x, z) = e in
  Tests.fromPad(x, z) >= 10.0 && Math.abs(x - Block.centre) < Block.groundSize / 2.0 && Math.abs(z - Block.centre) < Block.groundSize / 2.0
  && (Parks.townParks |> List.all((p) => Parks.fromPark(p, x, z) >= 10.0)))

// The island's is flat enough to sink 30 cm at most, clear of the trees and
// rocks, of the parks, and of the island e2e's spots.
let island = GasStation.islandStation
expect IslandLayout.station.sink > 0.0 && IslandLayout.station.sink <= 0.3 && Math.mod(island.yaw, 90.0) == 0.0
let clearBy = (m: float, spots: List<(float, float)>): bool => spots |> List.all((e) => let (x, z) = e in GasStation.fromPlot(island, x, z) >= m)
expect clearBy(8.0, List.append(IslandLayout.trees |> List.map((t) => (t.x, t.z)), IslandLayout.rocks |> List.map((r) => (r.x, r.z))))
expect clearBy(10.0, ParkTests.e2eSpots)
expect edgeOf(island) |> List.all((e) => let (x, z) = e in Parks.islandParks |> List.all((p) => Parks.fromPark(p, x, z) >= 10.0))
// You step up onto it from the lowest ground beside it, and from it onto the
// walk and the kerbs: each within the walker's 20 cm.
expect IslandLayout.station.sink - 0.05 + GasStation.apron < 0.2 && 0.17 - GasStation.apron < 0.2
// The night map's pools are the lights game.fun lights it with, in order.
expect List.length(IslandLayout.stationLamps) == List.length(GasStation.lights)
expect IslandLayout.stationLamps |> List.zip(GasStation.lights) |> List.all((pair) =>
  let (l, g) = pair in
  let w = Site.toWorld(island, v(g.x, g.y, g.z)) in
  Tests.toMm(l.x, Vec3.x(w)) && Tests.toMm(l.y, Vec3.y(w)) && Tests.toMm(l.z, Vec3.z(w))
  && l.r == g.r && l.g == g.g && l.b == g.b && l.intensity == g.intensity && l.range == g.range)

// The merged model stays small enough for the headset.
expect Model.inspect(GasStation.still).triangles < 12000.0

// Colliders only near.
let at = (x: float, z: float): Input.point3 => { x: x, y: 1.0, z: z }
expect List.length(GasStation.bodiesNear(GasStation.all, at(-12.0, -12.0))) == 0.0
expect List.length(GasStation.bodiesNear(GasStation.all, at(80.0, -12.0))) == 1.0
