// The church's checks (church.fun; island.mjs guards the ground under it).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Church.solids)
let turned = (bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map(Church.turnOver)
let lowest = (bs: List<Parks.Turned>): float => bs |> List.map(RoadsideTests.upright) |> List.fold((y, b) => Math.min(y, b.y - b.h / 2.0), 99.0)
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.001

// One stands on the island, off everything else, and J goes to it after the cave.
expect (Roadside.churches |> List.map((s) => s.at.name)) == ["island-church"]
expect Roadside.churches |> List.all((s) => List.flatten([Roadside.staircases, Roadside.formations, Roadside.scattered, Roadside.island]) |> List.all((o) => Kit.away(o, s.at.x, s.at.z) > 45.0))
expect Roadside.churches |> List.all((s) => Roadside.boulders |> List.all((o) => Kit.away(o, s.at.x, s.at.z) > 25.0))
expect Roadside.churches |> List.all((s) => Highways.roads |> List.all((r) => r.points |> List.all((p) => Math.hypot(Vec3.x(p) - s.at.x, Vec3.z(p) - s.at.z) > r.half + 25.0)))
expect (Roadside.onIsland |> List.reverse |> List.drop(1.0) |> List.take(1.0) |> List.map((s) => s.at.name)) == ["island-church"]
// Turning over twice is as it was; once, a beam's upper end is its lower.
let beam = Parks.beam(v(1.0, 2.0, 3.0), v(2.0, 5.0, 1.0), 0.2, 0.1)
expect let b = Church.turnOver(Church.turnOver(beam)) in near(b.x, beam.x) && near(b.y, beam.y) && near(b.yaw, beam.yaw) && near(b.tilt, beam.tilt)
expect let (b, o) = (Church.turnOver(beam), Parks.beam(v(-1.0, Church.height - 2.0, 3.0), v(-2.0, Church.height - 5.0, 1.0), 0.2, 0.1)) in near(b.x, o.x) && near(b.y, o.y) && near(b.z, o.z) && near(b.yaw, o.yaw) && near(b.tilt, o.tilt)
// The ridge is in the ground, earth heaped over it, and the front door over your head.
let heapTop = Church.heaps |> List.fold((y, b) => Math.max(y, b.y + b.h / 2.0), 0.0)
expect lowest(turned(Church.roofDeck)) < -0.4 && heapTop > 0.2
expect lowest(turned(Church.leaves)) > 5.0 && lowest(turned(Church.pews)) > Church.level + 4.5
// Up the steps from the lowest ground its plot may have (`drop`), not too steep, in at the vent, and past the lamps to the far end. The pew is in the middle.
expect Math.abs(Church.climb.ramp.tilt) < 0.65 && lowest([Church.climb.ramp]) < -0.55
// (The roof's outside the ceiling, but the upright boxes round its slopes reach in.)
let inside = RoadsideTests.inTheWay(Church.level, Church.indoors)
let z0 = Church.deckZ - 0.3
expect clear(inside, 0.0, z0, 0.0, Church.back - 1.0) && clear(inside, 0.0, Church.back - 1.0, 1.2, 4.5) && clear(inside, 1.2, 4.5, 1.2, Church.front + 0.8)
expect clear(inside, 1.2, Church.front + 0.8, -1.2, Church.front + 0.8) && clear(inside, -1.2, Church.front + 0.8, -1.2, 4.5)
expect not clear(inside, 0.0, Church.waiting.z - 0.9, 0.0, Church.waiting.z + 0.2)
// Not out through the walls, or off the landing's sides.
expect [-1.0, 1.0] |> List.all((s) => not clear(inside, 1.2 * s, 0.0, 6.0 * s, 0.0) && not clear(inside, 0.0, Church.deckZ - 0.4, 2.0 * s, Church.deckZ - 0.4))
expect not clear(inside, 1.2, Church.front + 1.0, 1.2, Church.front - 4.0)
// The landing, the vent's sill and the ceiling are one floor; the ribs across it are a step at most.
let level = (bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.filter((b) => b.tilt == 0.0)
let topOf = (bs: List<Parks.Turned>): float => bs |> List.map(RoadsideTests.upright) |> List.fold((y, b) => Math.max(y, b.y + b.h / 2.0), 0.0)
expect near(topOf([Church.deck]), Church.level) && near(topOf(turned(level(Church.ceilingBoards))), Church.level)
expect topOf(turned(level(Church.ribs))) < Church.level + 0.2
// There's room for your head in the vent, and wall on either side.
expect Church.vent.y1 - Church.vent.y0 > 2.0 && ([-1.2, 1.2] |> List.all((x) => not clear(inside, x, Church.back + 0.6, x, Church.back - 0.6)))
// The candles' flames hang from their wicks.
expect List.zip(Church.wax, Church.flames) |> List.all((e) => let (f, w) = e in let (f, w) = (Church.turnOver(f), Church.turnOver(w)) in f.y < w.y - w.h / 2.0)
// You can walk up the path to the steeple, and among the graves.
expect clear(at(0.0), 0.0, -16.5, 0.0, Church.face - 1.6) && clear(at(0.0), -6.6, -16.0, -6.6, -4.0)
// One headstone is the wrong way up: the one with flowers, its point just in the ground.
expect Church.flowers |> List.all((b) => Math.hypot(b.x - Church.oddOne.x, b.z - Church.oddOne.z) < 0.7)
expect lowest([Church.oddOne]) < -0.25 && lowest([Church.oddOne]) > -0.4
// Solid within its plot, lit from there, and small enough for the headset.
expect Church.solids |> List.map(RoadsideTests.upright) |> List.all((b) => let r = ParkTests.boundsOf(b) in Math.max(0.0 - r.x0, r.x1) <= Church.churchSize.w / 2.0 && Math.max(0.0 - r.z0, r.z1) <= Church.churchSize.d / 2.0)
expect List.length(Church.lights) <= 4.0 && (Church.lights |> List.all((l) => Math.abs(l.x) < Church.churchSize.w / 2.0 && Math.abs(l.z) < Church.churchSize.d / 2.0))
expect Model.inspect(Church.still).triangles < 40000.0
expect let (x, z, _, _) = Church.kind.view in not RoadsideTests.blocked(Church.kind, x, z)
// What stands in the ground is in it, wherever island.mjs may have put it (`drop`).
expect List.flatten([Church.standing, Church.flags, Church.heaps]) |> List.all((b) => b.y - b.h / 2.0 < -0.5)
