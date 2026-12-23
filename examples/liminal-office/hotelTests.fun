// The hotel's checks (hotel.fun; roadsideTests.fun's cover every site).

let clear = RoadsideTests.clearWalk
let on = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Hotel.solids)
let lobby = on(Hotel.floor)
// In at the door, to the desk, and to the foot of the stairs; no other way in.
expect clear(lobby, 0.0, -18.0, 0.0, -1.0) && clear(lobby, 0.0, -1.0, Hotel.desk.x, 3.7) && clear(lobby, 0.0, 0.0, Hotel.flightX.up, 0.0)
expect RoadsideTests.onlyFront(RoadsideTests.inTheWay(Hotel.floor, Hotel.outer), 0.0)
// Each flight goes on from the last, at a slope you can climb, up to your floor.
expect Rounds.pairs(Hotel.flights) |> List.all((e) => let (a, b) = e in Math.abs(Vec3.y(a.b) - Vec3.y(b.a)) < 0.001)
expect Hotel.flights |> List.all((f) => Vec3.y(f.b) - Vec3.y(f.a) < 0.7 * Math.abs(Vec3.z(f.b) - Vec3.z(f.a)))
expect Math.abs((Hotel.flights |> List.map((f) => Vec3.y(f.b)) |> List.maximum |> Option.defaultValue(0.0)) - Hotel.up(Hotel.mine.k)) < 0.001
// Nothing's over your head on the way up: no floor, landing or tread within 2 m of a flight, all along and across it.
let over = List.flatten([Hotel.slabs, Hotel.turns, Hotel.treads])
expect Hotel.flights |> List.all((f) => List.range(11.0) |> List.all((i) => [-0.5, 0.0, 0.5] |> List.all((s) =>
  let p = Vec3.lerp(f.b, 0.1 * i, f.a) |> Vec3.add(Vec3.make(s * Hotel.flightWide, 0.0, 0.0)) in
  over |> List.all((b) =>
    let under = b.y - b.h / 2.0 - Vec3.y(p) in
    Math.abs(b.x - Vec3.x(p)) > b.w / 2.0 || Math.abs(b.z - Vec3.z(p)) > b.d / 2.0 || under < 0.0 || under > 2.0))))
// Up at yours you can't walk on into the empty well; a floor down you can, up the stairs.
let mouth = (k: float): bool => clear(on(Hotel.up(k)) |> List.filter((b) => b.tilt == 0.0), Hotel.flightX.up, 0.0, Hotel.flightX.up, -2.0)
expect not mouth(4.0) && mouth(3.0)
// The stairs never go dark: a whole lamp's worth, wherever you are on them.
expect Hotel.flights |> List.all((f) => List.range(11.0) |> List.all((i) =>
  let eye = Vec3.lerp(f.b, 0.1 * i, f.a) |> Vec3.add(Vec3.make(0.0, 1.6, 0.0)) in
  (Hotel.live(0.0, eye) |> List.filter((l) => l.x == 9.6) |> List.map((l) => l.intensity) |> List.sum) > 0.79))
// On every fourth floor you can get past the trolley to the far end; on the last, into your room.
expect Hotel.carts |> List.all((e) => let z = if e.z < 0.0 then 0.4 else -0.4 in clear(on(Hotel.up(e.k)), 8.0, z, -11.5, z))
let mine = on(Hotel.up(Hotel.mine.k))
expect clear(mine, Hotel.mine.door, -0.4, Hotel.mine.door, 3.0) && clear(mine, Hotel.mine.door, 3.0, -9.5, 6.6)
// Its way in's shut on the floors below.
expect [1.0, 2.0, 3.0] |> List.all((k) => not clear(on(Hotel.up(k)), Hotel.mine.door, -0.4, Hotel.mine.door, 3.0))
// The trolley's nearer the stairs each time, till it's at your door.
expect Rounds.pairs(Hotel.carts |> List.take(3.0)) |> List.all((e) => let (a, b) = e in b.x > a.x)
expect Hotel.carts |> List.drop(3.0) |> List.all((e) => Math.abs(e.x - Hotel.mine.door) < 2.0)
// One key's off its hook.
expect List.length(Hotel.hooks |> List.filter((e) => let (gone, _, _) = e in gone)) == 1.0
// The lift's doors stop at the case, never through it, and stay in their frame.
expect List.range(70.0) |> List.all((k) => Hotel.leavesAt(0.1 * k) |> List.all((b) => Math.abs(b.x - Hotel.lift.x) - b.w / 2.0 >= 0.13))
