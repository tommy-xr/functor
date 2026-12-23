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
expect HouseTower.landings |> List.nth(HouseTower.flights - 1.0) |> Option.map((l) => Math.abs(l.plate.y + l.plate.h / 2.0 - HouseTower.deckY) < 0.001) |> Option.defaultValue(false)
expect List.range(HouseTower.flights) |> List.all((k) =>
  let (floor, up) = (at((k + 1.0) * HouseTower.rise), Math.mod(k, 2.0) == 0.0) in
  let z = if up then zs.north + 0.65 else zs.south - 0.65 in
  clear(floor, lanes.x0, z, lanes.x1, z) && not clear(floor, mid, z, mid, if up then z + 2.0 else z - 2.0) && not clear(floor, mid, z, mid + 3.0, z)
    && clear(floor, mid - 1.5, z, mid, z) == (k == HouseTower.flights - 1.0))
// The last has no flight up, so its side of it is railed.
expect let top = at(HouseTower.deckY) in clear(top, lanes.x1, zs.south - 0.65, lanes.x1, zs.south + 0.5) && not clear(top, lanes.x0, zs.south - 0.65, lanes.x0, zs.south + 0.5)
// Off the last onto the deck, across it, and not off it but there.
let onDeck = at(HouseTower.deckY)
expect clear(onDeck, lanes.x1, zs.south - 0.65, 0.0, zs.south - 0.65) && clear(onDeck, 0.0, zs.south - 0.65, 0.0, 4.0)
expect RoadsideTests.shutOut(onDeck, 0.0, 0.0, 0.0, 14.0, Rounds.around(48.0) |> List.filter((a) => let p = Rounds.out(10.0, 0.0, a) in Vec3.x(p) < 0.0 || Math.abs(Vec3.z(p) + 3.9) > 1.6))
// The chimney comes up out of the top house's own.
expect List.length(HouseTower.chimney) == 1.0
// The bulb's light is at the bulb.
expect HouseTower.lights |> List.any((l) => Math.abs(l.y - HouseTower.deckY - 2.8) < 0.1)
// Its posts stand in its roof.
expect List.length(HouseTower.props) == 4.0 && (HouseTower.topHouse |> List.all((h) => HouseTower.props |> List.all((b) =>
  let p = Rounds.set(0.0 - h.turn * Math.pi / 180.0, 0.0, { b with x: b.x - h.x, z: b.z - h.z }) in Math.abs(p.x) < 5.0 && Math.abs(p.z) < 6.0)))
// No house is open, nor in the way of the fire escape; you can step onto the
// first one's porch only by its path.
expect HouseTower.stack |> List.filter((h) => not h.over) |> List.all((h) => not clear(at(h.y), -12.0, 0.0, 8.0, 0.0))
expect [lanes.x0, lanes.x1] |> List.all((x) => clear(HouseTower.walls, x, zs.south - 1.0, x, zs.north + 1.0))
expect clear(ground, -3.4, -15.0, -3.4, -7.0) && not clear(ground, 0.0, -12.0, 0.0, -7.0) && not clear(ground, 3.0, -12.0, 3.0, -7.0)
