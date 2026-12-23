// The airport's checks (airport.fun; roadsideTests.fun's cover every site).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
// (A slope you walk on, or the roof over one, would block all of its length.)
let walked = [Airport.slope, Airport.stairsDown.ramp, ..Airport.lids]
let level = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Airport.solids |> List.filter((b) => not (walked |> List.any((w) => w == b))))
let ground = level(Airport.floor)
let aboard = level(Airport.deck)
let aisle = Airport.aisle
// In at the doors, through the arch, and up to the gate, round the end of the line.
expect clear(ground, 0.0, -38.0, 0.0, -11.0) && clear(ground, 0.0, -11.0, Airport.arch.x, -11.0) && clear(ground, Airport.arch.x, -11.0, Airport.arch.x, -7.0)
expect clear(ground, Airport.arch.x, -7.0, Airport.arch.x, -5.4) && clear(ground, Airport.arch.x, -5.4, -6.5, -4.6) && clear(ground, -6.5, -4.6, -6.5, 2.4)
// No other way past the partition.
expect List.range(401.0) |> List.all((k) => let x = 0.1 * k - 20.0 in Math.abs(x - Airport.arch.x) < 0.4 || not clear(ground, x, -11.6, x, -6.6))
// Up the bridge beside everyone else, gently, and in at the plane's door.
let up = List.range(12.0) |> List.map((k) => Airport.along(k / 11.0))
expect Rounds.pairs(up) |> List.all((e) => let (a, b) = e in clear(level(Vec3.y(b)), -6.5, Vec3.z(a), -6.5, Vec3.z(b)))
expect (Vec3.y(Airport.head) - Vec3.y(Airport.foot)) / (Vec3.z(Airport.head) - Vec3.z(Airport.foot)) < 0.3
expect clear(aboard, -6.5, 11.6, -6.5, 13.0) && clear(aboard, -6.5, 13.0, aisle, 13.0)
// Down the aisle, out at the back, and down the stairs to the ground.
expect clear(aboard, aisle, 13.0, aisle, 29.0) && clear(aboard, aisle, 29.0, 0.0, 29.6) && clear(aboard, 0.0, 29.6, 0.0, 30.6)
expect let s = Airport.stairsDown.ramp in Math.abs(s.tilt) < 0.45
// Between their rails there's room for you, all the way down.
expect Airport.stairsDown.rails |> List.all((e) => Math.abs(e.solid.x) - e.solid.w / 2.0 > RoadsideTests.girth)
// And under the tail: where your head's above its skin, the hatch is there, and wider than you.
let hatchHalf = Math.cos(2.0 * Math.pi * (Airport.hatch.to + 1.0) / Airport.n)
expect Rounds.pairs(Airport.tail) |> List.indexedMap((k, e) => (k, e)) |> List.all((e) =>
  let (k, pair) = e in
  let (p, q) = pair in
  let (z0, r0, up0) = p in
  let (z1, r1, up1) = q in
  List.range(8.0) |> List.map((i) => i / 8.0) |> List.all((t) =>
    let (z, rad, up) = (Math.lerp(z1, t, z0), Math.lerp(r1, t, r0), Math.lerp(up1, t, up0)) in
    let head = Math.max(0.0, (36.6 - z) / 6.25 * (Airport.deck - Airport.apron)) + Airport.apron + 1.8 in
    head < Airport.axis + up - rad || (k < Airport.hatch.spans && rad * hatchHalf > RoadsideTests.girth)))
// One seat aboard is kept, by a window, and its belt is the only one undone.
expect (Airport.berths |> List.filter((e) => not (Airport.others |> List.any((o) => o == e)))) == [(Airport.kept, Airport.keptX, Airport.keptZ)]
// The last case goes round for ever, never jumping, and stays on its belt.
expect List.range(400.0) |> List.all((k) =>
  let (x, z, _) = Airport.caseAt(0.2 * k) in
  let (x1, z1, _) = Airport.caseAt(0.2 * k + 0.2) in
  Math.hypot(x1 - x, z1 - z) < 0.1 && Math.abs(z - Airport.belt.z) <= 1.121 && Math.abs(x - Airport.belt.x) <= Airport.belt.half + 1.121)
