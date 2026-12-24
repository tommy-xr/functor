// The two staircases' checks (staircases.fun; island.mjs guards the ground under them).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let at = RoadsideTests.inTheWay
let hall = Staircases.fromHall
let climb = Staircases.offStreet

// One of each stands on the island, off everything else.
expect (Roadside.staircases |> List.map((s) => s.at.name)) == ["island-hall", "island-climb"]
expect Roadside.staircases |> List.all((s) => List.append(Roadside.scattered, Roadside.island) |> List.all((o) => Kit.away(o, s.at.x, s.at.z) > 40.0))
expect Roadside.staircases |> List.all((s) => Highways.roads |> List.all((r) => r.points |> List.all((p) => Math.hypot(Vec3.x(p) - s.at.x, Vec3.z(p) - s.at.z) > r.half + 25.0)))
// The hall's is in among trees; the other in the open.
let treesBy = (s: Kit.Placed, m: float): float => IslandLayout.trees |> List.filter((t) => Math.hypot(t.x - s.at.x, t.z - s.at.z) < m) |> List.length
expect (Roadside.staircases |> List.map((s) => treesBy(s, 20.0) >= 3.0)) == [true, false]
// No steeper than the player climbs, and each walk ends at the floor it reaches.
let topOf = (r: Parks.Turned): float => r.y + r.d / 2.0 * Math.sin(Math.abs(r.tilt)) + r.h / 2.0 / Math.cos(r.tilt)
expect [Staircases.hallWalk, ..Staircases.climbWalks] |> List.all((r) => Math.abs(r.tilt) < 0.65)
expect Math.abs(topOf(Staircases.hallWalk) - Staircases.hallTop) < 0.01
expect Staircases.climbWalks |> List.indexedMap((k, r) => Math.abs(topOf(r) - (k + 1.0) * Staircases.storey) < 0.01) |> List.all((ok) => ok)
// At the top you can walk to the end and off it, but not over the sides.
let offEnd = (k: Kit.Kind, y: float, z: float, end: float, x: float): bool =>
  let there = at(y, k.solids) in
  clear(there, 0.0, z, 0.0, end + 1.0) && ([-1.0, 1.0] |> List.all((s) => not clear(there, 0.0, z, s * x, z)))
expect offEnd(hall, Staircases.hallTop, Staircases.hallHead + 0.6, Staircases.hallEnd, 1.4)
expect offEnd(climb, Staircases.climbTop, Staircases.headOf(3.0) + 1.0, Staircases.climbEnd, 2.4)
// Nor from the ground into the hall's back, its cupboard, or its other side.
expect let ground = at(0.0, hall.solids) in [(0.0, 4.0), (2.0, Staircases.hallHead + 0.5), (-2.0, Staircases.hallHead + 0.5)] |> List.all((e) => let (x, z) = e in not clear(ground, x, z, 0.0, Staircases.hallHead + 0.5))
// Its own: solid within its plot, lit from there, and small enough for the headset.
expect Staircases.kinds |> List.all((e) => let (_, k) = e in
  (k.solids |> List.map(RoadsideTests.upright) |> List.all((b) => Math.abs(b.x) + b.w / 2.0 <= k.size.w / 2.0 && Math.abs(b.z) + b.d / 2.0 <= k.size.d / 2.0))
  && (k.lights |> List.all((l) => Math.abs(l.x) < k.size.w / 2.0 && Math.abs(l.z) < k.size.d / 2.0)) && List.length(k.lights) <= 2.0
  && Model.inspect(k.still).triangles < 15000.0 && (let (x, z, _, _) = k.view in not RoadsideTests.blocked(k, x, z)))
// You see them from 250 m off; J goes to the sites first, and to them after the small buildings.
expect Roadside.staircases |> List.all((s) => Roadside.nearTo(s.at.x + 250.0, s.at.z) |> List.any((o) => o.at.name == s.at.name))
let names = (sites: List<Kit.Placed>): List<string> => sites |> List.map((s) => s.at.name)
expect (names(Roadside.onIsland) |> List.take(List.length(Roadside.island))) == names(Roadside.island)
expect (names(Roadside.onIsland) |> List.drop(List.length(Roadside.island) + List.length(Roadside.scattered)) |> List.take(2.0)) == names(Roadside.staircases)
