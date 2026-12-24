// The poolrooms' checks (poolrooms.fun; roadsideTests.fun's cover every site).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let deck = Poolrooms.deck
let hall = Poolrooms.hall
let half = Poolrooms.half
// What stops you on a floor at `y`. (You walk on the flights.)
let level = (y: float): List<Parks.Turned> =>
  let ramps = Poolrooms.flights |> List.map(Poolrooms.rampOf) in
  RoadsideTests.inTheWay(y, Poolrooms.solids |> List.filter((b) => not (ramps |> List.any((r) => r == b))))
// Up or down a flight there's room for you, and it's no steeper than you can climb.
let climbs = (f: Poolrooms.Flight): bool =>
  let steep = Math.atan2(Math.abs(Vec3.y(f.b) - Vec3.y(f.a)), Math.hypot(Vec3.x(f.b) - Vec3.x(f.a), Vec3.z(f.b) - Vec3.z(f.a))) in
  steep < 0.66 && (Rounds.pairs(List.range(21.0) |> List.map((k) => Vec3.lerp(f.b, k / 20.0, f.a))) |> List.all((e) =>
    let (p, q) = e in
    let feet = Vec3.y(q) in
    clear(level(feet) |> List.filter((b) => b.y + b.h / 2.0 > feet + 0.45), Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q))))
expect Poolrooms.flights |> List.all(climbs)
// In at the door, no other way in, and round the water on both sides to the deep end.
let ground = level(Poolrooms.apron)
let above = level(deck)
expect clear(ground, 0.0, -23.0, 0.0, -13.0) && RoadsideTests.onlyFront(Poolrooms.outer, 2.0)
expect Poolrooms.sides |> List.all((s) => clear(above, 0.0, -8.0, 11.0 * s, -8.0) && clear(above, 11.0 * s, -8.0, 11.0 * s, 7.0) && clear(above, 11.0 * s, 7.0, 0.0, 7.0))
expect clear(above, 0.0, 7.0, 0.0, 10.4)
// Wading, from the steps to the foot of the stair up.
let wading = level(Poolrooms.shallow)
expect clear(wading, 0.0, -5.2, -5.2, -5.2) && clear(wading, -5.2, -5.2, -5.2, -0.4) && clear(wading, 0.0, 4.2, -5.2, 4.2) && clear(wading, -5.2, 4.2, -5.2, -0.4)
// The lamp in the water stops you.
expect not clear(wading, -8.3, 0.6, -8.3, -2.6) && clear(wading, -9.3, 0.6, -9.3, -2.6)
// Along the bottom of the deep end, in at the bedroom door, and up to the lamp.
let sunk = level(Poolrooms.bottom)
expect clear(sunk, 0.0, 15.2, 0.0, 19.4) && not clear(sunk, 1.6, 17.0, 1.6, 19.4)
// You can't walk in under a stair from its side.
expect not clear(wading, -1.4, -2.3, -1.4, Poolrooms.wide.z) && not clear(sunk, 3.0, 11.9, 0.0, 11.9)
// The water's over your head there, and to your knees where you wade.
expect Poolrooms.water - Poolrooms.bottom > 1.9 && Poolrooms.water - Poolrooms.shallow < 0.7
// Out on the roof the rail lets you off the stair one way only, and walls keep you up there.
let up = level(hall.roof)
expect clear(up, 2.9, Poolrooms.wide.z, 4.2, Poolrooms.wide.z)
expect RoadsideTests.shutOut(up, Poolrooms.wide.x, Poolrooms.wide.z, 3.2, 1.0, Rounds.around(24.0) |> List.filter((a) => Math.abs(a - Math.pi / 2.0) > 0.5))
expect Poolrooms.sides |> List.all((s) => not clear(up, 11.0 * s, 0.0, 14.0 * s, 0.0))
expect not clear(up, 2.0, -16.0, 2.0, -20.0) && not clear(up, 0.0, 7.0, 0.0, 10.0)
// There's roof under you all round the rail, wherever you see it.
let under = (x: float, z: float): bool => Poolrooms.solids |> List.any((b) =>
  b.tilt == 0.0 && Math.abs(b.y + b.h / 2.0 - hall.roof) < 0.021 && Math.abs(x - b.x) <= b.w / 2.0 + 0.001 && Math.abs(z - b.z) <= b.d / 2.0 + 0.001)
expect Rounds.around(48.0) |> List.all((a) => [2.62, 2.9, 3.2, 3.5, 4.0] |> List.all((r) => under(Poolrooms.wide.x + r * Math.sin(a), Poolrooms.wide.z + r * Math.cos(a))))
// The tiles stay inside: nothing drawn stands over the hall's parapet.
expect Poolrooms.liner |> List.all((b) => b.y + b.h / 2.0 <= (if b.z < hall.z1 then hall.h else Poolrooms.deepEnd.h) + 0.001)
// No parasol comes up through a lounger.
expect Poolrooms.shades |> List.all((e) => let (x, z) = e in Poolrooms.loungers |> List.all((l) => Math.hypot(l.x - x, l.z - z) > 1.05))
// One lounger's made up for somebody, and nobody's put one over a hole.
expect List.length(Poolrooms.loungers |> List.filter((l) => l.kept)) == 1.0
expect Poolrooms.loungers |> List.all((l) => Poolrooms.wells |> List.all((w) => Math.hypot(l.x - w.x, l.z - w.z) > w.r + 0.95))
// Wherever its two sheets slide to, they cover the water, and their edges stay buried in the walls.
let most = 0.5 * Poolrooms.ripple
expect List.range(120.0) |> List.all((k) => [0.05, 0.07, 0.08, 0.09] |> List.all((speed) => Math.abs(Poolrooms.slid(speed, 0.37 * k)) <= most))
expect Poolrooms.sheets |> List.all((e) =>
  let (x, z) = (Poolrooms.ripple * e.nx / 2.0, Poolrooms.ripple * e.nz / 2.0) in
  x + most < half + Poolrooms.thick && x - most >= e.x1 - 0.001 && e.z - z + most <= e.z0 && e.z + z - most >= e.z1)
// The float keeps to its aisle: off the piers, the rails and the lamp, and over no step that comes up to it.
let reach = Poolrooms.tubeSize.ring + Poolrooms.tubeSize.fat
let tall = Poolrooms.flights |> List.concatMap(Poolrooms.stepsOf) |> List.filter((b) => b.y + b.h / 2.0 > Poolrooms.water - Poolrooms.tubeSize.fat + 0.03)
expect List.range(450.0) |> List.all((k) =>
  let (x, z) = Poolrooms.tubeAt(1.4 * k) in
  z + reach < Poolrooms.pool.z1 && Math.abs(x) + reach < Poolrooms.pool.x && (List.flatten([tall, Poolrooms.piers, Poolrooms.inWater]) |> List.all((p) => Math.abs(x - p.x) > p.w / 2.0 + reach || Math.abs(z - p.z) > p.d / 2.0 + reach)))
// Every wet foot's on the deck.
expect List.length(Poolrooms.feet) > 40.0 && (Poolrooms.feet |> List.all((f) => Poolrooms.sheets |> List.all((e) => Math.abs(f.x) > e.x1 + 0.1 || f.z < e.z0 - 0.1 || f.z > e.z1 + 0.1)))
