// The needle's checks (needle.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Needle.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Needle.apron)
// Up to the doors, which are shut; and along the queue, turn by turn, but not
// through its ropes.
expect clear(ground, 0.0, -22.0, 0.0, -9.8) && not clear(ground, 0.0, -9.8, 0.0, -7.0)
expect Rounds.pairs([(9.0, -14.3), (2.1, -14.3), (2.1, -13.1), (6.9, -13.1), (6.9, -11.8), (0.4, -11.8)]) |> List.all((e) =>
  let (a, b) = e in
  let (x0, z0) = a in
  let (x1, z1) = b in clear(ground, x0, z0, x1, z1))
expect not clear(ground, 4.0, -17.0, 4.0, -14.3) && not clear(ground, 4.0, -14.3, 4.0, -13.1) && not clear(ground, 4.0, -13.1, 4.0, -11.8)
// The stem stops you all the way round, and so does the lift's landing.
expect Rounds.around(24.0) |> List.all((a) => let (p, q) = (Rounds.out(12.5, 0.0, a), Rounds.out(5.0, 0.0, a)) in not clear(ground, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect let p = Needle.railAt(Needle.carOff, 0.0, 0.0) in not clear(ground, Vec3.x(p) - 3.0, Vec3.z(p) - 3.0, Vec3.x(p), Vec3.z(p))
// The lift goes from the ground to under the deck and back, never jumping, its
// car (1.7 across, 1.3 through) clear of the stem, its collars and the fins.
let heights = List.range(249.0) |> List.map((k) => Needle.heightAt(k / 4.0))
expect List.minimum(heights) == Option.Some(Needle.floors.low) && List.maximum(heights) == Option.Some(Needle.floors.high)
expect Rounds.pairs(heights) |> List.all((e) => let (a, b) = e in Math.abs(a - b) < 0.8)
expect heights |> List.all((y) => let back = Needle.radiusAt(y) + Needle.carOff - 0.65 in
  Needle.radiusAt(y + 2.5) < back + 0.001 && (not (y > 9.4 && y < 39.0) || Needle.radiusAt(Math.max(y, 12.0)) + 0.45 < back))
expect heights |> List.filter((y) => y < 30.0) |> List.all((y) =>
  let fin = Rounds.out(6.7 |> Math.lerp(1.5, y / 30.0), y, Math.pi) in
  let car = Needle.railAt(Needle.carOff, 0.0, y) in Vec3.distance(fin, car) > 1.1)
// It stays in front of its rails, and passes the canopy and the lobby.
expect heights |> List.all((y) => [0.0, 1.25, 2.5] |> List.all((up) => Needle.radiusAt(Math.min(y + up, 44.0)) < Needle.radiusAt(y) + Needle.carOff - 0.65 - 0.55))
expect heights |> List.filter((y) => y < 3.5) |> List.all((y) =>
  let p = Needle.railAt(Needle.carOff, 0.0, y) in
  let car = Parks.turned(Vec3.x(p), Vec3.z(p), y, y + 2.5, 1.7, 1.3, Needle.liftAt) in
  // Along the two sides of each that face it.
  [Needle.canopy, Needle.hall] |> List.all((b) => let r = ParkTests.boundsOf(b) in
    not Parks.blocking(0.0, { x0: r.x0, z0: r.z0, x1: r.x0, z1: r.z1 }, car) && not Parks.blocking(0.0, { x0: r.x0, z0: r.z1, x1: r.x1, z1: r.z1 }, car)))
// The neon lights the side it's seen from.
expect [(0.0, -40.0), (40.0, 0.0), (0.0, 40.0)] |> List.all((e) => let (x, z) = e in Needle.kind.live(0.0, Vec3.make(x, 1.6, z)) |> List.all((l) => l.x * x + l.z * z > 7.0 * 40.0))
// The radius is read right off the stem's profile.
expect Needle.stem |> List.all((e) => let (r, y) = e in Math.abs(Needle.radiusAt(y) - r) < 0.001)
expect Model.inspect(Needle.still).triangles + Model.inspect(Needle.deck).triangles + Model.inspect(Needle.car).triangles < 24000.0
