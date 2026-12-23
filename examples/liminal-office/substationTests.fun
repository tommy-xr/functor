// The substation's checks (substation.fun, storm.fun; roadsideTests.fun's
// cover every site).

let v = Vec3.make
let ground: List<Parks.Turned> = RoadsideTests.inTheWay(Substation.apron, Substation.solids)
let clear = RoadsideTests.clearWalk
let ball = Substation.ball
// In at the gate, up to the plinth, and round under the storm; no other way in.
expect clear(ground, 0.0, -17.9, 0.0, -2.2) && not clear(ground, 0.0, -2.2, 0.0, ball.z)
expect Rounds.pairs(Rounds.around(24.0) |> List.map((a) => (ball.x + 4.7 * Math.sin(a), ball.z + 4.7 * Math.cos(a)))) |> List.all((e) =>
  let (p, q) = e in let (x0, z0) = p in let (x1, z1) = q in clear(ground, x0, z0, x1, z1))
expect RoadsideTests.shutOut(ground, 0.0, 0.0, 34.0, 13.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// To the hut's door.
expect clear(ground, 0.0, -10.0, 11.0, -10.0) && clear(ground, 9.8, 8.0, 15.9, Substation.hutFront - 0.6)
// The storm clears whoever stands under it, and nothing else touches it.
expect ball.y - 1.12 * ball.r > 2.6
expect List.flatten([Substation.lattices, Substation.hangers, Substation.jumpers, Substation.droop(-4.4), Substation.droop(4.4)]) |> List.all((b) =>
  Vec3.distance(v(b.x, b.y, b.z), Substation.middle) > 1.12 * ball.r + 0.5)
// It charges from nothing to full and over again; one flash each time, no strobe.
let beats = List.range(180.0) |> List.map((k) => 3.0 + k / 10.0)
expect beats |> List.all((t) => let k = Storm.chargeAt(t) in k >= 0.0 && k < 1.0 && Storm.brightAt(t) > 0.0 && Storm.brightAt(t) <= 1.65)
expect List.length(Rounds.pairs(beats) |> List.filter((e) => let (a, b) = e in Math.abs(Storm.brightAt(b) - Storm.brightAt(a)) > 0.24)) <= 2.0
expect Math.abs((beats |> List.map(Storm.brightAt) |> List.sum) / List.length(beats) - 0.8) < 0.03
// A bolt runs end to end.
expect
  let b = Storm.bolt(1.0, 5.0, 0.1, 0.5, v(0.0, 0.0, 0.0), v(0.0, 9.0, 0.0)) in
  List.length(b) == 5.0
