// The small buildings' checks (outbuildings.fun; island.mjs guards the ground under them).

let v = Vec3.make
let placed = Roadside.scattered
let corners = (s: Kit.Placed): List<Vec3.t> => [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5), (0.0, 0.0)] |> List.map((e) =>
  let (x, z) = e in Site.toWorld(s.at, v(x * s.kind.size.w, 0.0, z * s.kind.size.d)))

// Every one placed is of a known kind, and there are two or more of each.
expect List.length(placed) == List.length(IslandLayout.outbuildings)
expect Outbuildings.kinds |> List.all((e) => let (name, _) = e in (IslandLayout.outbuildings |> List.filter((o) => o.kind == name) |> List.length) >= 2.0)
// None stands on a road, or on or by another site.
expect placed |> List.all((s) => corners(s) |> List.all((c) => Highways.roads |> List.all((r) =>
  r.points |> List.all((p) => Math.hypot(Vec3.x(p) - Vec3.x(c), Vec3.z(p) - Vec3.z(c)) > r.half + 3.0))))
expect placed |> List.all((s) => Roadside.island |> List.all((o) => corners(s) |> List.all((c) => Kit.away(o, Vec3.x(c), Vec3.z(c)) > 15.0)))
// Nor where a lamp, a sign or the bus stop does.
expect placed |> List.all((s) => (WayHome.lamps |> List.all((l) => let p = Site.toWorld(l.at, v(WayHome.kerb, 0.0, 0.0)) in Kit.away(s, Vec3.x(p), Vec3.z(p)) > 1.0))
  && (WayHome.stands |> List.all((o) => [0.0, -5.0] |> List.all((x) => let p = Site.toWorld(o.at, v(x, 0.0, 0.0)) in Kit.away(s, Vec3.x(p), Vec3.z(p)) > 3.0))))
// All that's solid is within its plot, but for a roof's or a door's edge, and it lights itself from there.
expect Outbuildings.kinds |> List.all((e) => let (_, k) = e in
  (k.solids |> List.all((b) => Math.abs(b.x) <= k.size.w / 2.0 && Math.abs(b.z) <= k.size.d / 2.0))
  && (k.lights |> List.all((l) => Math.abs(l.x) < k.size.w / 2.0 && Math.abs(l.z) <= k.size.d / 2.0)) && List.length(k.lights) >= 1.0 && List.length(k.lights) <= 2.0)
// You can walk into the storage unit, the garage, the shed and the booth, from the front to where you'd stand. The rest are shut.
let entered = (k: Kit.Kind, x: float, z: float): bool => RoadsideTests.clearWalk(RoadsideTests.inTheWay(Outbuildings.apron, k.solids), x, 0.0 - k.size.d / 2.0, x, z)
// (A sloping roof is as low as its eaves all the way across, to `inTheWay`.)
let unroofed = (k: Kit.Kind): Kit.Kind => { k with solids: k.solids |> List.filter((b) => b.tilt == 0.0) }
expect entered(Outbuildings.units, 0.45, 2.2)
expect entered(unroofed(Outbuildings.garage), 1.4, 5.2)
expect entered(unroofed(Outbuildings.shed), 0.0, 0.0)
expect entered(Outbuildings.booth, 0.0, 0.1)
expect not entered(Outbuildings.pump, 0.0, 1.0) && not entered(Outbuildings.photos, 0.4, 0.3)
// They're only there once you're near.
expect List.length(Roadside.nearTo(0.0, 0.0)) < List.length(Roadside.onIsland)
expect IslandLayout.outbuildings |> List.all((o) => Roadside.nearTo(o.x, o.z) |> List.any((s) => s.at.name == o.name))
