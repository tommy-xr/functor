// The substation's checks (substation.fun, storm.fun; roadsideTests.fun's
// cover every site).

let v = Vec3.make
let ground: List<Parks.Turned> = RoadsideTests.inTheWay(Substation.apron, Substation.solids)
let clear = RoadsideTests.clearWalk
let ball = Substation.ball
// In at the gate, up to the plinth, and round under the storm; no other way in.
expect clear(ground, 0.0, -17.9, 0.0, -2.2) && not clear(ground, 0.0, -2.2, 0.0, ball.z)
expect RoadsideTests.clearRound(ground, ball.x, ball.z, 4.7)
expect RoadsideTests.shutOut(ground, 0.0, 0.0, 34.0, 13.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// To the hut's door.
expect clear(ground, 0.0, -10.0, 11.0, -10.0) && clear(ground, 9.8, 8.0, 15.9, Substation.hutFront - 0.6)
// The storm clears whoever stands under it, and nothing else touches it.
expect ball.y - 1.12 * ball.r > 2.6
expect List.flatten([Substation.lattices, Substation.hangers, Substation.jumpers, Substation.droop(-4.4), Substation.droop(4.4)]) |> List.all((b) =>
  Vec3.distance(v(b.x, b.y, b.z), Substation.middle) > 1.12 * ball.r + 0.5)
// Its light is where it is, and no mast stands in the hut.
expect Substation.fire.x == ball.x && Substation.fire.y == ball.y && Substation.fire.z == ball.z
expect Substation.masts |> List.all((e) => let (x, z) = e in Math.abs(x - Substation.hut.x) > Substation.hut.w / 2.0 + 0.5 || Math.abs(z - Substation.hut.z) > Substation.hut.d / 2.0 + 0.5)
// Over two rounds, frame by frame: it charges from nothing to full, and nothing
// jumps but the light, once a round, as it strikes.
let frames = List.range(1080.0) |> List.map((k) => k / 60.0)
let jumps = (f: (float) => float, by: float): float => Rounds.pairs(frames |> List.map(f)) |> List.filter((e) => let (a, b) = e in Math.abs(b - a) > by) |> List.length
expect frames |> List.all((t) => let k = Storm.chargeAt(t) in k >= 0.0 && k <= 1.0 && Storm.brightAt(t) > 0.35 && Storm.brightAt(t) < 2.2)
expect jumps(Storm.chargeAt, 0.03) == 0.0 && jumps(Storm.brightAt, 0.1) == 2.0
expect jumps((t) => if Storm.strikes(t) then 1.0 else 0.0, 0.5) == 4.0 && Storm.brightAt(Storm.period - Storm.begun) > 2.0
expect Math.abs((frames |> List.map(Storm.brightAt) |> List.sum) / 1080.0 - 0.8) < 0.03
// A bolt runs from end to end.
expect
  let (a, b) = (v(0.0, 0.0, 0.0), v(0.0, 9.0, 0.0)) in
  let ends = Storm.bolt(1.0, 5.0, 0.1, 0.5, a, b) in
  let near = (p: Vec3.t, q: Option.t<Parks.Turned>): bool => q |> Option.map((s) => Math.abs(Vec3.distance(p, v(s.x, s.y, s.z)) - s.d / 2.0) < 0.01) |> Option.defaultValue(false) in
  near(a, List.head(ends)) && near(b, List.last(ends))
