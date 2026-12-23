// The memorial's checks (memorial.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Memorial.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Memorial.apron)
// In at the hedge's gap and up the steps to the plinth; nowhere else.
expect clear(ground, 0.0, -16.5, 0.0, -4.6)
expect Memorial.steps |> List.all((s) => clear(at(s.y0), 0.0, 0.0 - s.r - 0.8, 0.0, 0.2 - s.r) && not clear(at(s.y0 - 0.1), 0.0, 0.0 - s.r - 0.8, 0.0, 0.2 - s.r))
expect clear(at(Memorial.foot), 0.0, -4.0, 0.0, -1.7) && not clear(at(Memorial.foot), 0.0, -4.0, 0.0, 0.0)
expect RoadsideTests.shutOut(ground, 0.0, 0.0, 16.0, 12.8, Rounds.around(40.0) |> List.filter((a) => Math.abs(a - Memorial.south) > 0.25))
// Round the monument, between its steps and the benches.
expect Rounds.pairs(List.append([Rounds.out(6.0, 0.0, 0.0)], Rounds.around(24.0) |> List.map((a) => Rounds.out(6.0, 0.0, a)))) |> List.all((e) =>
  let (p, q) = e in clear(ground, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
// The diamond clears the boots and its splinters.
expect Memorial.gemAt - Gem.reach * Memorial.gemR > Memorial.bootTop + 0.2 && (Memorial.splinterRing |> List.all((b) => Math.sqrt(b.x * b.x + b.z * b.z) - b.h > Memorial.gemR))
// One bench of them faces in, and the lamp that is out has no light.
expect List.length(Memorial.benches |> List.filter((e) => let (_, turn) = e in turn != 0.0)) == 1.0
expect Memorial.lamps |> List.indexedMap((i, p) => (Memorial.lights |> List.any((l) => Math.abs(l.x - Vec3.x(p)) < 0.01 && Math.abs(l.z - Vec3.z(p)) < 0.01)) == (i != 0.0)) |> List.all((ok) => ok)
