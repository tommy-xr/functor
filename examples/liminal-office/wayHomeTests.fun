// The checks for what stands along the loop (wayHome.fun).

let v = Vec3.make
let lamps = WayHome.lamps
let runs = WayHome.runs
// What's lit from the middle of the road by lamp `l`, `by` metres on: how far on from it each is.
let litBy = (l: WayHome.Lamp, by: float): List<float> =>
  WayHome.litFrom(Site.toWorld(l.at, v(0.0, 1.6, by))) |> List.map((e) => let (o, _) = e in o.s - l.s)
let some = lamps |> List.indexedMap((k, l) => (k, l)) |> List.filter((e) => let (k, _) = e in Math.mod(k, 9.0) == 4.0) |> List.map((e) => let (_, l) = e in l)

// Lamps all the way round, each in one run, and hardly any missed for a side road.
expect (lamps |> List.filter((l) => l.stands) |> List.length) > 80.0
expect (runs |> List.map((r) => List.length(r.lamps)) |> List.sum) == List.length(lamps)
// No run is missed: every lamp in reach is found.
expect some |> List.all((l) => [30.0, 150.0] |> List.all((reach) =>
  List.length(WayHome.among(l.middle, reach)) == (lamps |> List.filter((o) => Vec3.distance(o.middle, l.middle) < reach) |> List.length)))
// Just past one: it's out, and so is all behind. What's lit is ahead, and at most three.
expect some |> List.all((l) => let on = litBy(l, 8.0) in List.length(on) >= 1.0 && List.length(on) <= 3.0 && (on |> List.all((s) => s > 0.0 && s <= WayHome.ahead + 1.0)))
// Walk any of these stretches, on the middle or either lane: nothing jumps in a 0.1 m step.
let brightness = (p: Vec3.t): float => WayHome.litFrom(p) |> List.map((e) => let (_, on) = e in on) |> List.sum
let jumpsBy = (out: float, a: Vec3.t, b: Vec3.t): bool =>
  let left = v(Vec3.z(b) - Vec3.z(a), 0.0, Vec3.x(a) - Vec3.x(b)) |> Vec3.normalize |> Vec3.scale(out) in
  let at = (t: float): Vec3.t => Vec3.lerp(b, t, a) |> Vec3.add(left) in
  let lit = List.range(41.0) |> List.map((n) => brightness(at(n / 40.0))) in
  Rounds.pairs(lit) |> List.any((e) => let (x, y) = e in Math.abs(x - y) > 0.06)
// By the motel, at the tightest bends, and past a missing lamp.
expect [50.0, 75.0, 640.0, 680.0, 945.0] |> List.all((first) => Rounds.pairs(WayHome.loop |> List.drop(first) |> List.take(13.0)) |> List.all((e) =>
  let (a, b) = e in [-2.0, 0.0, 2.0] |> List.all((out) => not jumpsBy(out, a, b))))
// Off the road they're all out, and in the town.
expect some |> List.all((l) => let p = Site.toWorld(l.at, v(20.0, 1.6, 0.0)) in
  (WayHome.loop |> List.any((q) => Vec3.distance(p, q) < 14.5)) || List.isEmpty(WayHome.litFrom(p)))
expect [(10.0, 5.0), (0.0, -12.0), (20.0, -12.0), (30.0, 20.0)] |> List.all((e) => let (x, z) = e in List.isEmpty(WayHome.litFrom(v(x, 1.6, z))))
// HOME is always farther, and each sign stands clear of a junction.
expect Rounds.pairs(WayHome.signs) |> List.all((e) => let (a, b) = e in let (_, ka) = a in let (_, kb) = b in ka < kb)
expect WayHome.stands |> List.all((s) => Highways.mouths |> List.all((m) => Vec3.distance(v(s.at.x, s.at.y, s.at.z), m.at) > 14.0))
// The dashes stray on the open road, over the edge, and come back.
let loop = Highways.roads |> List.filter((r) => r.name == "loop")
let strays = Highways.strays
expect loop |> List.all((r) => Highways.strayAt(r, strays.from) == 0.0 && Highways.strayAt(r, strays.from + strays.over) < 0.0 - r.half && Highways.strayAt(r, strays.until) == 0.0)
expect Highways.mouths |> List.all((m) => loop |> List.concatMap((r) => r.points |> List.drop(strays.from / 2.0) |> List.take((strays.until - strays.from) / 2.0))
  |> List.all((p) => Vec3.distance(Highways.lifted(p), m.at) > 12.0))
