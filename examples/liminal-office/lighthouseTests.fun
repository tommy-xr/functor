// The pier's checks (lighthouse.fun; roadsideTests.fun's cover every site).

let clear = RoadsideTests.clearWalk
let on = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Lighthouse.solids)
// (What slopes you walk up.)
let flat = (y: float): List<Parks.Turned> => on(y) |> List.filter((b) => b.tilt == 0.0)
let pier = IslandLayout.sites |> List.filter((s) => s.kind == "pier")
// On the island its sea is the sea, and its feet are on the bottom.
expect List.length(pier) == 1.0 && (pier |> List.all((s) => Math.abs(s.y + Lighthouse.sea - IslandLayout.seaLevel) < 0.01))
expect Lighthouse.bed < Lighthouse.sea - 5.0
// In through the gate, along the pier and in at the tower's door; and round it to the steps down.
expect clear(flat(0.0), 0.0, -52.0, 0.0, -38.0) && clear(flat(Lighthouse.deck), 0.0, -36.5, 0.0, Lighthouse.rock.z - 1.4)
let rim = Lighthouse.rock.r - 1.3
expect Rounds.pairs(List.range(8.0) |> List.map((k) => Lighthouse.at(rim, 0.0, Math.pi - 0.35 - 0.35 * k))) |> List.all((e) => let (p, q) = e in clear(flat(Lighthouse.deck), Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect clear(flat(Lighthouse.deck), 0.0, Lighthouse.rock.z + rim, 0.0, Lighthouse.rock.z + Lighthouse.rock.r + 0.5)
// Nowhere can you walk off the side, the round end or the gallery.
let around = Rounds.around(48.0)
expect RoadsideTests.shutOut(on(Lighthouse.deck), 0.0, Lighthouse.rock.z, 5.0, 8.5, around |> List.filter((a) => Math.abs(a - Math.pi) > 0.45 && Math.min(a, 2.0 * Math.pi - a) > 0.2))
expect RoadsideTests.shutOut(on(Lighthouse.top), 0.0, Lighthouse.rock.z, 3.5, 6.0, around)
expect List.range(64.0) |> List.all((k) => let z = Lighthouse.land + 0.5 + k in [-1.0, 1.0] |> List.all((s) => not clear(on(Lighthouse.deck), 0.0, z, 4.0 * s, z)))
// Up the tower: gently enough, never into what's overhead, and off the top step out on to the gallery.
let ups = List.range(201.0) |> List.map((k) => Lighthouse.spiral(Lighthouse.deck + (Lighthouse.top - Lighthouse.deck) * k / 200.0))
// (What you walk on, and what you see, stay with the spiral.)
let topAt = (p: Vec3.t, bs: List<Parks.Turned>): float => bs |> List.filter((b) => Parks.blocking(0.0, { x0: Vec3.x(p), z0: Vec3.z(p), x1: Vec3.x(p), z1: Vec3.z(p) }, RoadsideTests.upright(b)) && Math.abs(b.y + b.h / 2.0 - Vec3.y(p)) < 0.4)
  |> List.map((b) => b.y + b.h / 2.0 - Vec3.y(p)) |> List.maximum |> Option.defaultValue(9.0)
expect ups |> List.drop(4.0) |> List.all((p) => Math.abs(topAt(p, List.append(Lighthouse.treads, Lighthouse.roomFloor))) < 0.13)
expect ups |> List.drop(1.0) |> List.all((p) => Math.abs(topAt(p, Lighthouse.ramps)) < 0.2)
expect Rounds.pairs(ups) |> List.all((e) => let (p, q) = e in Vec3.y(q) - Vec3.y(p) < 0.7 * Math.hypot(Vec3.x(q) - Vec3.x(p), Vec3.z(q) - Vec3.z(p)))
let over = List.append(Lighthouse.treads, Lighthouse.roomFloor)
// (By the post too, where the floor above covers more of a turn.)
expect [0.85, Lighthouse.mid, 2.2] |> List.all((r) => List.range(101.0) |> List.all((k) =>
  let y = Lighthouse.deck + (Lighthouse.top - Lighthouse.deck) * k / 100.0 in
  let p = Lighthouse.at(r, y, Lighthouse.climbed(y)) in
  over |> List.all((b) =>
    let under = b.y - b.h / 2.0 - y in
    under < 0.3 || under > 1.85 || not Parks.blocking(0.0, { x0: Vec3.x(p), z0: Vec3.z(p), x1: Vec3.x(p), z1: Vec3.z(p) }, b))))
let landed = Lighthouse.at(Lighthouse.mid, 0.0, Lighthouse.foot + 0.6)
expect List.length(Lighthouse.wayOut) == 1.0 && (Lighthouse.wayOut |> List.all((a) =>
  let (p, q) = (Lighthouse.at(Lighthouse.mid, 0.0, a), Lighthouse.at(Lighthouse.gallery - 0.8, 0.0, a)) in
  let up = flat(Lighthouse.top) in
  clear(up, Vec3.x(landed), Vec3.z(landed), Vec3.x(p), Vec3.z(p)) && clear(up, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q))))
// Its lamps don't jump as you go in at the door.
let lit = (z: float): float => Lighthouse.live(1.0, Vec3.make(0.0, 2.2, z)) |> List.map((l) => l.intensity) |> List.sum
expect Rounds.pairs(List.range(90.0) |> List.map((k) => 25.0 + 0.1 * k)) |> List.all((e) => let (a, b) = e in Math.abs(lit(a) - lit(b)) < 0.25)
// The steps go on under the water.
expect Lighthouse.down.treads |> List.any((b) => b.y < Lighthouse.sea - 0.5)
// The lamp stops on the pier each time round, on whoever's there; and passes over the sea.
expect [0.0, 1.0, 3.4, 15.5, 18.0] |> List.all((t) => Lighthouse.caught(t, Vec3.make(0.0, 2.0, 0.0)) == 1.0)
expect Lighthouse.caught(Lighthouse.watch.stop + Lighthouse.watch.turn / 2.0, Vec3.make(0.0, 2.0, 0.0)) == 0.0
expect Lighthouse.caught(Lighthouse.watch.stop + Lighthouse.watch.turn / 2.0, Vec3.make(0.0, 2.0, 60.0)) == 1.0
// Out on the gallery it goes over your head.
let under = (z: float): float => Vec3.y(Lighthouse.lens) - z * Math.tan(Lighthouse.droop * Math.pi / 180.0) - Lighthouse.beamR(z)
expect List.range(11.0) |> List.all((k) => under(0.1 * k * Lighthouse.gallery) > Lighthouse.top + 2.1)
