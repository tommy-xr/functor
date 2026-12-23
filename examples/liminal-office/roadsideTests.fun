// Every roadside site's checks (kit.fun, roadside.fun; island.mjs places the
// island's).

let v = Vec3.make
let all = List.append(Roadside.island, Roadside.town)
let every = (f: (Kit.Placed) => bool): bool => all |> List.all(f)

// The upright box round a tilted beam.
let upright = (b: Parks.Turned): Parks.Turned =>
  let (c, s) = (Math.abs(Math.cos(b.tilt)), Math.abs(Math.sin(b.tilt))) in { b with d: b.d * c + b.h * s, h: b.h * c + b.d * s }
// The player's capsule's radius, and what of `solids` would stop it on a
// floor at `y`: taller than a step, and not over their head.
let girth = 0.35
let inTheWay = (y: float, solids: List<Parks.Turned>): List<Parks.Turned> => solids |> List.map(upright)
  |> List.filter((b) => b.y + b.h / 2.0 > y + 0.2 && b.y - b.h / 2.0 < y + 1.8)
// Whether a player can walk straight from (x0, z0) to (x1, z1) among `bs`.
let clearWalk = (bs: List<Parks.Turned>, x0: float, z0: float, x1: float, z1: float): bool =>
  not (bs |> List.any((b) => Parks.blocking(girth, { x0: x0, z0: z0, x1: x1, z1: z1 }, b)))
// Whether they can walk all the way round (x, z), `r` out.
let clearRound = (bs: List<Parks.Turned>, x: float, z: float, r: float): bool =>
  Rounds.pairs(List.range(25.0) |> List.map((k) => Rounds.out(r, 0.0, k * Math.pi / 12.0))) |> List.all((e) =>
    let (p, q) = e in clearWalk(bs, x + Vec3.x(p), z + Vec3.z(p), x + Vec3.x(q), z + Vec3.z(q)))
// Whether something stops you on each bearing from `from` out from (x, z) in to `to`.
let shutOut = (bs: List<Parks.Turned>, x: float, z: float, from: float, to: float, bearings: List<float>): bool => bearings |> List.all((a) =>
  let (p, q) = (Rounds.out(from, 0.0, a), Rounds.out(to, 0.0, a)) in not clearWalk(bs, x + Vec3.x(p), z + Vec3.z(p), x + Vec3.x(q), z + Vec3.z(q)))
// Whether a building's one way in is its south door, on x = 0.
let onlyFront = (outer: List<Parks.Turned>, mid: float): bool =>
  shutOut(outer, 0.0, mid, 40.0, 5.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// You can walk on anywhere along a graded front: a gentle slope as wide as
// the plot, from under the lowest ground up to the flat's edge.
expect Roadside.town |> List.all((site) => match Kit.graded(site.kind.size, 1.0) with
  | [flat, s] =>
    let (rise, thick) = (s.d / 2.0 * Math.sin(Math.abs(s.tilt)), s.h / 2.0) in
    let edge = Kit.verge - site.kind.size.d / 2.0 in
    Math.abs(s.tilt) < 0.4 && s.w == site.kind.size.w && s.y - rise + thick < -0.4
      && Math.abs(s.y + rise + thick - Kit.apron) < 0.02 && Math.abs(flat.z - flat.d / 2.0 - edge) < 0.001
  | _ => false)
// Whether a player at (x, z) in a site's space touches any.
let blocked = (kind: Kit.Kind, x: float, z: float): bool => not clearWalk(inTheWay(0.0, kind.solids), x, z, x, z)
// The view of one is clear; everything solid stands inside its plot, so it
// is solid only near it.
expect every((s) => let (x, z, _, _) = s.kind.view in not blocked(s.kind, x, z))
expect every((s) => s.kind.solids |> List.all((b) => let r = ParkTests.boundsOf(upright(b)) in
  let (w, d) = (s.kind.size.w / 2.0 + 0.001, s.kind.size.d / 2.0 + 0.001) in r.x0 >= 0.0 - w && r.x1 <= w && r.z0 >= 0.0 - d && r.z1 <= d))
expect every((s) => List.length(s.kind.lights) <= 4.0)
// The island has what the town has, in J's order; no two share a name.
expect (Roadside.townSites |> List.map((s) => s.kind)) == (IslandLayout.sites |> List.map((s) => s.kind))
expect List.length(Roadside.island) == List.length(IslandLayout.sites) && List.length(Roadside.town) == List.length(Roadside.townSites)
expect every((s) => List.length(all |> List.filter((o) => o.at.name == s.at.name)) == 1.0)

// Points along a plot's edges, in the world.
let edgeOf = (s: Kit.Placed): List<(float, float)> =>
  let (w, d) = (s.kind.size.w / 2.0, s.kind.size.d / 2.0) in
  List.range(17.0) |> List.concatMap((k) => let t = k / 8.0 - 1.0 in [(t * w, d), (t * w, 0.0 - d), (w, t * d), (0.0 - w, t * d)])
    |> List.map((e) => let (x, z) = e in let at = Site.toWorld(s.at, v(x, 0.0, z)) in (Vec3.x(at), Vec3.z(at)))
let clear = (s: Kit.Placed, parks: List<Parks.Placement>, others: List<Kit.Placed>): bool => edgeOf(s) |> List.all((e) => let (x, z) = e in
  (parks |> List.all((p) => Parks.fromPark(p, x, z) >= 10.0))
  && (others |> List.all((o) => o.at.name == s.at.name || Kit.away(o, x, z) >= 10.0)))
// The town's are on the block's ground, 10 m or more off its pad, the parks
// and each other.
expect Roadside.town |> List.all((s) => clear(s, Parks.townParks, Roadside.town) && (edgeOf(s) |> List.all((e) => let (x, z) = e in
  Tests.fromPad(x, z) >= 10.0 && Math.abs(x - Block.centre) < Block.groundSize / 2.0 && Math.abs(z - Block.centre) < Block.groundSize / 2.0)))
// The island's too, and off its trees, rocks and the e2e's spots.
let clearBy = (m: float, spots: List<(float, float)>): bool => Roadside.island |> List.all((s) => spots |> List.all((e) => let (x, z) = e in Kit.away(s, x, z) >= m))
expect Roadside.island |> List.all((s) => clear(s, Parks.islandParks, Roadside.island) && Math.mod(s.at.yaw, 90.0) == 0.0)
expect clearBy(8.0, List.append(IslandLayout.trees |> List.map((t) => (t.x, t.z)), IslandLayout.rocks |> List.map((r) => (r.x, r.z))))
expect clearBy(10.0, ParkTests.e2eSpots)

// The night map's pools are the lights game.fun lights it with, in order.
let lit = Roadside.island |> List.concatMap((s) => s.kind.lights |> List.map((l) => (l, Site.toWorld(s.at, v(l.x, l.y, l.z)))))
expect List.length(IslandLayout.siteLamps) == List.length(lit)
expect IslandLayout.siteLamps |> List.zip(lit) |> List.all((pair) =>
  let (l, e) = pair in
  let (g, w) = e in
  Tests.toMm(l.x, Vec3.x(w)) && Tests.toMm(l.y, Vec3.y(w)) && Tests.toMm(l.z, Vec3.z(w))
  && l.r == g.r && l.g == g.g && l.b == g.b && l.intensity == g.intensity && l.range == g.range)

// Colliders only near.
let near = (x: float, z: float) => List.length(Kit.bodiesNear(Roadside.town, { x: x, y: 1.0, z: z }))
expect near(-12.0, -12.0) == 0.0 && near(80.0, -12.0) == 1.0
// Small enough for the headset.
expect every((s) => Model.inspect(s.kind.still).triangles < 40000.0)
