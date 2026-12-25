// The checks of the shed that goes on (longShed.fun; island.mjs guards the ground under it).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let at = (solids: List<Parks.Turned>): List<Parks.Turned> => RoadsideTests.inTheWay(LongShed.floor, solids)
let it = Roadside.longShed

// By itself on the island, and J goes to it last.
expect List.flatten([Roadside.churches, Roadside.staircases, Roadside.formations, Roadside.scattered, Roadside.island]) |> List.all((o) => Kit.away(o, it.at.x, it.at.z) > 35.0)
expect Highways.roads |> List.all((r) => r.points |> List.all((p) => Math.hypot(Vec3.x(p) - it.at.x, Vec3.z(p) - it.at.z) > r.half + 15.0))
expect (Roadside.onIsland |> List.reverse |> List.take(1.0) |> List.map((s) => s.at.name)) == [it.at.name]
// Up to the door outside; in at it, down the hall to the chair, and no farther.
// (The eaves are over your head, but the upright boxes round the roof's slopes reach down.)
expect clear(at(LongShed.outside |> List.filter((b) => b.tilt == 0.0)), 0.0, -2.6, 0.0, LongShed.plane + 0.4)
expect clear(at(LongShed.inside), 0.0, -2.0, 0.0, LongShed.chair.z - 0.7) && not clear(at(LongShed.inside), 0.0, 1.0, 0.0, LongShed.end)
expect clear(at(LongShed.inside), 0.8, 3.0, 0.8, LongShed.end - 0.5) && not clear(at(LongShed.inside), 0.8, 3.0, 0.8, LongShed.end + 1.0)
expect [-1.0, 1.0] |> List.all((s) => [-0.6, 3.0, 20.0, 39.0] |> List.all((z) => not clear(at(LongShed.inside), 0.0, z, 2.5 * s, z)))
// Shut on its other three sides, and beside the door.
expect clear(at(LongShed.outside), 3.0, -2.6, 3.0, 4.0) && ([-2.5, 2.5] |> List.all((x) => not clear(at(LongShed.outside), x, 0.3, 0.0, 0.3)))
expect not clear(at(LongShed.outside), 0.0, 4.0, 0.0, 0.0) && not clear(at(LongShed.outside), -1.0, -2.6, -1.0, 0.0)
// The doorway is the same in both: its walls, and the floor under you as you pass.
let jambs = (bs: List<Parks.Turned>) => bs |> List.filter((b) => b.z < LongShed.plane + 0.1 && b.d < 0.1 && b.y < 2.0)
expect jambs(Outbuildings.shedWalls) == (jambs(LongShed.insideWalls) |> List.filter((b) => b.w < 2.0))
let topAt = (bs: List<Parks.Turned>, z: float): float => bs |> List.filter((b) => b.tilt == 0.0 && b.y + b.h / 2.0 < 1.0 && Math.abs(b.x) < b.w / 2.0 && Math.abs(b.z - z) < b.d / 2.0) |> List.fold((y, b) => Math.max(y, b.y + b.h / 2.0), -9.0)
expect [-0.35, -0.02, 0.3] |> List.all((off) => [LongShed.inside, it.kind.solids] |> List.all((bs) => Math.abs(topAt(bs, LongShed.plane + off) - LongShed.floor) < 0.04))

// Going in and out: at the opening only, from the side you're on, and not by jumping.
let here = { it with at: { it.at with yaw: 0.0 } }
let spot = (s: Kit.Placed, x: float, z: float): Vec3.t => Site.toWorld(s.at, v(x, 1.65, z))
let gone = (s: Kit.Placed, indoors: bool, x0: float, z0: float, x1: float, z1: float): bool => LongShed.isIn(s, indoors, spot(s, x0, z0), spot(s, x1, z1))
expect [it, here] |> List.all((s) => gone(s, false, 0.1, -0.62, 0.1, -0.58) && gone(s, true, 0.1, -0.58, 0.1, -0.56) && not gone(s, true, 0.1, -0.58, 0.1, -0.62) && not gone(s, false, 0.1, -0.7, 0.1, -0.62))
expect not gone(it, false, 0.6, -0.7, 0.6, -0.5) && not gone(it, false, 0.0, -0.5, 0.0, -0.7) && not gone(it, false, 0.0, -2.0, 0.0, 2.0)
// The opening faces out, as wide as the gap between the jambs.
expect match LongShed.opening(here) with
  | [a, b, c, _] =>
    let n = Vec3.cross(Vec3.sub(c, b), Vec3.sub(b, a)) in Vec3.z(n) < 0.0 - 0.5 && Math.abs(Vec3.distance(a, b) - 2.0 * LongShed.shape.gap) < 0.001
  | _ => false
// Its inside stands clear of the ground and of everything on it.
expect LongShed.aloft(true) > 150.0 && LongShed.aloft(false) == 0.0
// Boots by every door, clear of the way; the last pair is yours, before the chair.
expect LongShed.doors |> List.all((e) => let (s, z) = e in z > LongShed.ought + 0.5 && z < LongShed.chair.z - 1.0)
expect LongShed.outside |> List.map(RoadsideTests.upright) |> List.all((b) => let r = ParkTests.boundsOf(b) in Math.max(0.0 - r.x0, r.x1) <= LongShed.longshedSize.w / 2.0 && Math.max(0.0 - r.z0, r.z1) <= LongShed.longshedSize.d / 2.0)
expect Model.inspect(LongShed.kind.still).triangles + Model.inspect(LongShed.insideStill).triangles < 40000.0
expect let (x, z, _, _) = it.kind.view in not RoadsideTests.blocked(it.kind, x, z)
