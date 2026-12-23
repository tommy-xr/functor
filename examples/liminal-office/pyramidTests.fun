// The pyramid's checks (pyramid.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Pyramid.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Pyramid.apron)
// In between the posts, through the gate, past the chair and down the corridor
// to its last door, and no further; nowhere else.
expect clear(ground, 0.0, -34.0, 0.0, Pyramid.front) && clear(ground, 0.0, Pyramid.front, -0.3, Pyramid.door.end - 0.5)
expect not clear(ground, 0.0, Pyramid.door.end - 1.0, 0.0, Pyramid.door.end + 1.0)
expect RoadsideTests.shutOut(ground, 0.0, Pyramid.middle, 34.0, 15.0, Rounds.around(24.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.1))
// Roofed all the way in, from the gate's face to the last door.
expect List.range(40.0) |> List.all((k) =>
  let z = Pyramid.gate.from + 0.05 + (Pyramid.door.end - Pyramid.gate.from - 0.1) * k / 39.0 in
  List.append(Pyramid.tiers, Pyramid.frame) |> List.any((b) => Math.abs(b.x) < 0.01 && b.y > Pyramid.door.h - 0.01 && Math.abs(z - b.z) < b.d / 2.0 + 0.001))
// Nothing on the steps' faces hangs over the way in, up to the gate's top.
let over = (b: Parks.Turned): bool => Math.abs(b.x) - b.w / 2.0 < Pyramid.door.w / 2.0 && b.y - b.h / 2.0 < Pyramid.door.h - 0.05 && b.z < Pyramid.door.inner
expect List.flatten([Pyramid.lips, Pyramid.buttresses, Pyramid.slabs]) |> List.all((b) => not over(b))
// The steps lie one on the next, each its `going` in, and the capstone hangs
// clear of the last at its lowest.
expect List.range(Pyramid.count - 1.0) |> List.all((k) => let (a, b) = (Pyramid.tierOf(k), Pyramid.tierOf(k + 1.0)) in
  Math.abs(a.y + a.h / 2.0 - (b.y - b.h / 2.0)) < 0.001 && Math.abs(a.w - b.w - 2.0 * Pyramid.going) < 0.001)
expect Pyramid.cap.w < Pyramid.wide(Pyramid.count - 1.0) + 0.001 && (Pyramid.blocks |> List.all((b) => Pyramid.top + b.y + b.h / 2.0 + 0.6 < Pyramid.cap.y - 0.4))
// From its view, sky shows under the capstone: its far edge over the last
// step's near one.
expect
  let (_, from, _, _) = Pyramid.kind.view in
  let slope = (y: float, z: float): float => (y - 1.6) / (z - from) in
  slope(Pyramid.cap.y - 0.4, Pyramid.middle + Pyramid.cap.w / 2.0) > slope(Pyramid.top, Pyramid.middle - Pyramid.wide(Pyramid.count - 1.0) / 2.0) + 0.02
expect Model.inspect(Pyramid.still).triangles < 24000.0
