// The needle's checks (needle.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Needle.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Needle.apron)
// Up to the doors, which are shut; and along the queue, between its ropes.
expect clear(ground, 0.0, -22.0, 0.0, -9.8) && not clear(ground, 0.0, -9.8, 0.0, -7.0)
expect ([-11.8, -13.1, -14.3] |> List.all((z) => clear(ground, 0.5, z, 8.5, z))) && not clear(ground, 4.0, -17.0, 4.0, -9.0)
// The stem stops you all the way round, and so does the lift's landing.
expect Needle.turns(24.0) |> List.all((a) => let (p, q) = (Needle.out(12.5, 0.0, a), Needle.out(5.0, 0.0, a)) in not clear(ground, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect let p = Needle.railAt(1.25, 0.0, 0.0) in not clear(ground, Vec3.x(p) - 3.0, Vec3.z(p) - 3.0, Vec3.x(p), Vec3.z(p))
// The lift goes from the ground to under the deck and back, never jumping, its
// car (1.7 across, 1.3 through) clear of the stem, its collars and the fins.
let heights = List.range(249.0) |> List.map((k) => Needle.heightAt(k / 4.0))
expect List.minimum(heights) == Option.Some(Needle.floors.low) && List.maximum(heights) == Option.Some(Needle.floors.high)
expect List.zip(List.drop(1.0, heights), List.take(248.0, heights)) |> List.all((e) => let (a, b) = e in Math.abs(a - b) < 0.8)
expect heights |> List.all((y) => let back = Needle.radiusAt(y) + 1.25 - 0.65 in
  Needle.radiusAt(y + 2.5) < back + 0.001 && (not (y > 9.4 && y < 39.0) || Needle.radiusAt(Math.max(y, 12.0)) + 0.45 < back))
expect heights |> List.filter((y) => y < 30.0) |> List.all((y) =>
  let fin = Needle.out(6.7 |> Math.lerp(1.5, y / 30.0), y, Math.pi) in
  let car = Needle.railAt(1.25, 0.0, y) in Vec3.distance(fin, car) > 1.1)
// The radius is read right off the stem's profile.
expect Needle.stem |> List.all((e) => let (r, y) = e in Math.abs(Needle.radiusAt(y) - r) < 0.001)
expect Model.inspect(Needle.still).triangles + Model.inspect(Needle.deck).triangles + Model.inspect(Needle.car).triangles < 24000.0
