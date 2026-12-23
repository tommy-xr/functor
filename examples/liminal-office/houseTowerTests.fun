// The house tower's checks (houseTower.fun; roadsideTests.fun's cover every site).

let v = Vec3.make
let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, HouseTower.solids)
let clear = RoadsideTests.clearWalk
let lanes = HouseTower.lanes
let zs = HouseTower.zs
let ground = at(HouseTower.apron)
let mid = HouseTower.mid
// In off the street, between the letterboxes and the lamp, to the fire escape.
expect clear(ground, 10.4, -18.0, 10.4, -9.0) && clear(ground, 10.4, -9.0, lanes.x0, zs.south - 0.5)
// Up it: slopes under the walker's 40 degrees, each from where the last ends,
// and every landing clear from one lane to the other, railed on its open sides.
expect HouseTower.stairs |> List.all((s) => Math.abs(s.ramp.tilt) < 0.65)
expect Math.abs(HouseTower.flights * HouseTower.rise - HouseTower.deckY) < 0.001
expect List.range(HouseTower.flights) |> List.all((k) =>
  let (floor, up) = (at((k + 1.0) * HouseTower.rise), Math.mod(k, 2.0) == 0.0) in
  let z = if up then zs.north + 0.65 else zs.south - 0.65 in
  clear(floor, lanes.x0, z, lanes.x1, z) && not clear(floor, mid, z, mid, if up then z + 2.0 else z - 2.0) && not clear(floor, mid, z, mid + 3.0, z)
    && clear(floor, mid - 1.5, z, mid, z) == (k == HouseTower.flights - 1.0))
// Off the last onto the deck, across it, and not off it but there.
let onDeck = at(HouseTower.deckY)
expect clear(onDeck, lanes.x1, zs.south - 0.65, 0.0, zs.south - 0.65) && clear(onDeck, 0.0, zs.south - 0.65, 0.0, 4.0)
expect RoadsideTests.shutOut(onDeck, 0.0, 0.0, 0.0, 14.0, Rounds.around(48.0) |> List.filter((a) => let p = Rounds.out(10.0, 0.0, a) in Vec3.x(p) < 0.0 || Math.abs(Vec3.z(p) + 3.9) > 1.6))
// The bulb's light is at the bulb.
expect HouseTower.lights |> List.any((l) => Math.abs(l.y - HouseTower.deckY - 2.8) < 0.1)
// No house is open, and none is in the way of the fire escape.
expect HouseTower.stack |> List.filter((h) => not h.over) |> List.all((h) => not clear(at(h.y), -12.0, 0.0, 8.0, 0.0)
  && ([lanes.x0, lanes.x1] |> List.all((x) => clear(HouseTower.walls, x, zs.south - 1.0, x, zs.north + 1.0))))
