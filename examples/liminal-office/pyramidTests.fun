// The pyramid's checks (pyramid.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Pyramid.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Pyramid.apron)
// In between the posts, through the gate, past the chair and down the corridor
// to its last door, and no further; nowhere else.
expect clear(ground, 0.0, -34.0, 0.0, Pyramid.front) && clear(ground, 0.0, Pyramid.front, -0.3, Pyramid.door.end - 0.5)
expect not clear(ground, 0.0, Pyramid.door.end - 1.0, 0.0, Pyramid.door.end + 1.0)
expect Rounds.around(24.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.1) |> List.all((a) =>
  let (p, q) = (Rounds.out(34.0, 0.0, a), Rounds.out(15.0, 0.0, a)) in not clear(ground, Vec3.x(p), Vec3.z(p) + Pyramid.middle, Vec3.x(q), Vec3.z(q) + Pyramid.middle))
// Nothing on the steps' faces hangs over the way in, up to the gate's top.
let over = (b: Parks.Turned): bool => Math.abs(b.x) - b.w / 2.0 < Pyramid.door.w / 2.0 && b.y - b.h / 2.0 < Pyramid.door.h - 0.05 && b.z < Pyramid.door.inner
expect List.flatten([Pyramid.lips, Pyramid.buttresses, Pyramid.slabs]) |> List.all((b) => not over(b))
// The steps lie one on the next, each its `going` in, and the capstone hangs
// clear of the last at its lowest.
expect List.range(Pyramid.count - 1.0) |> List.all((k) => let (a, b) = (Pyramid.tierOf(k), Pyramid.tierOf(k + 1.0)) in
  Math.abs(a.y + a.h / 2.0 - (b.y - b.h / 2.0)) < 0.001 && Math.abs(a.w - b.w - 2.0 * Pyramid.going) < 0.001)
expect Pyramid.cap.y - 0.4 > Pyramid.top + 3.0 && Pyramid.cap.w < Pyramid.wide(Pyramid.count - 1.0) + 0.001
expect Model.inspect(Pyramid.still).triangles < 24000.0
