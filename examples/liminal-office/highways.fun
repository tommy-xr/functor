// The island's roads (islandLayout.fun's `roads`; island.mjs levels the ground
// under them and paints their asphalt). That paint takes no light but yours, so
// near you the asphalt itself is laid over it, and a two-lane road's lines, a stretch to a model.

let v = Vec3.make
let white = Building.rgb(178.0, 178.0, 168.0)
let yellow = Building.rgb(172.0, 142.0, 56.0)

type Road = { name: string, half: float, bulb: float, leans: List<List<float>>, points: List<Vec3.t> }
let roads: List<Road> = IslandLayout.roads
let lifted = (p: Vec3.t): Vec3.t => p |> Vec3.add(v(0.0, Island.lift, 0.0))
// Two-lane roads are marked; the ways to a site aren't.
let marked = (r: Road): bool => r.half > 3.0

// A road's point: its middle, the way to its left, longer in a bend so that what
// runs along it keeps its width, half its width, the road's `leans` there, if it does, and how much by one that does it is, 0 to 1.
type Spot = { at: Vec3.t, left: Vec3.t, half: float, lean: List<float>, by: float }
// One more between each two, on the curve through those either side.
let curved = (ps: List<Vec3.t>): List<Vec3.t> =>
  let before = List.append(ps, List.head(ps) |> Option.toList) in
  let after = List.append(List.last(ps) |> Option.toList, List.drop(2.0, ps)) in
  List.append(List.last(ps) |> Option.toList, List.zip(List.zip(after, before), Rounds.pairs(ps)) |> List.concatMap((e) =>
    let (gap, round) = e in
    let (a, b) = gap in
    let (p, q) = round in
    [a, a |> Vec3.add(b) |> Vec3.scale(9.0 / 16.0) |> Vec3.sub(p |> Vec3.add(q) |> Vec3.scale(1.0 / 16.0))]))
let leanOf = (r: Road, k: float): List<float> => r.leans |> List.find((l) => List.head(l) == Option.Some(k)) |> Option.map((l) => List.drop(1.0, l)) |> Option.defaultValue([])
// How far over its middle the ground is, `out` to the left; and where it leans, a little more, to clear its bumps.
let clearance = 0.05
let overAt = (s: Spot, out: float): float =>
  if List.isEmpty(s.lean) then clearance * s.by else
  let t = 2.0 * (1.0 - Math.clamp(-1.0, 1.0, out / s.half)) in
  let at = (k: float): float => List.nth(k, s.lean) |> Option.defaultValue(0.0) in
  clearance + (at(Math.floor(t)) |> Math.lerp(at(Math.ceil(t)), t - Math.floor(t)))
// Half its width at spot `k` of `n`, 2 m apart: a site's way, or a street, opens out in a curve where it comes in to a road.
let flare = 5.0
let halfAt = (r: Road, n: float, k: float): float =>
  let t = Math.clamp(0.0, 1.0, (2.0 * (n - 1.0 - k) - 3.4) / flare) in
  if r.name == "loop" || r.half < 2.0 then r.half else r.half + flare * (1.0 - Math.sqrt(1.0 - (1.0 - t) * (1.0 - t)))
// The clearance comes and goes over four spots, not in one step.
let eased = (spots: List<Spot>): List<Spot> =>
  let (_, back) = spots |> List.fold((acc, s) =>
    let (last, done) = acc in
    let by = Math.max(if List.isEmpty(s.lean) then s.by else 1.0, last - 0.25) in (by, [{ s with by: by }, ..done]), (0.0, [])) in back
let spotsOf = (r: Road): List<Spot> =>
  let ps = r.points |> List.map(lifted) |> curved in
  let last = List.length(ps) - 1.0 in
  let lefts = Rounds.pairs(ps) |> List.map((e) => let (a, b) = e in let d = b |> Vec3.sub(a) in v(Vec3.z(d), 0.0, 0.0 - Vec3.x(d)) |> Vec3.normalize) in
  let first = List.head(lefts) |> Option.toList in
  List.zip(List.zip(List.append(List.last(lefts) |> Option.toList, lefts), List.append(lefts, first)), ps) |> List.indexedMap((k, e) =>
    let (at, both) = e in
    let (before, after) = both in
    let mid = before |> Vec3.add(after) |> Vec3.normalize in
    { at: at, left: mid |> Vec3.scale(1.0 / Math.max(0.5, Vec3.dot(mid, after))), half: halfAt(r, List.length(ps), k), lean: leanOf(r, k), by: 0.0 })
    |> eased |> eased
// On the road from one spot to the next, `up` over the ground, from `l` to `o` metres to the left of the middle: given half the width there.
let stripOf = (l: (float) => float, o: (float) => float, up: float, a: Spot, b: Spot): List<Vec3.t> =>
  let at = (s: Spot, x: float): Vec3.t =>
    s.at |> Vec3.add(s.left |> Vec3.scale(x)) |> Vec3.add(v(0.0, up + overAt(s, x), 0.0)) in
  [at(a, l(a.half)), at(a, o(a.half)), at(b, o(b.half)), at(b, l(b.half))]
let middleOf = (s: List<Vec3.t>): Vec3.t => s |> List.fold((sum, p) => sum |> Vec3.add(p), v(0.0, 0.0, 0.0)) |> Vec3.scale(1.0 / List.length(s))
// Faces of any number of corners, counterclockwise from above. `Mesh` is z up; its scene turns that to y up.
let laid = (faces: List<List<Vec3.t>>): Scene.t =>
  let (_, corners) = faces |> List.fold((acc, f) => let (n, done) = acc in (n + List.length(f), List.append([List.range(List.length(f)) |> List.map((k) => n + k)], done)), (0.0, [])) in
  Mesh.fromPolygons(Bytes.fromF32le(List.flatten(faces) |> List.concatMap((p) => [Vec3.x(p), 0.0 - Vec3.z(p), Vec3.y(p)])), corners) |> Mesh.toScene
let startOf = (r: Road): Vec3.t => r.points |> List.nth(0.0) |> Option.defaultValue(v(0.0, 0.0, 0.0)) |> lifted
let endOf = (r: Road): Vec3.t => List.last(r.points) |> Option.defaultValue(v(0.0, 0.0, 0.0)) |> lifted
// Where a road comes in to another: on the edge it crosses, 4 m short of the middle it ends on.
let mouths = roads |> List.filter((r) => r.name != "loop") |> List.map((r) =>
  { of: r.name, half: r.half, at: r.points |> List.nth(List.length(r.points) - 2.0) |> Option.defaultValue(v(0.0, 0.0, 0.0)) |> lifted })
// Whether a line at `p` on road `name`, whose middle there is `mid`, would cross one: on its side, or down the middle.
let crosses = (name: string, mid: Vec3.t, p: Vec3.t): bool => mouths |> List.any((m) =>
  m.of != name && Vec3.distance(p, m.at) < m.half + flare - 0.6 && Vec3.dot(p |> Vec3.sub(mid), m.at |> Vec3.sub(mid)) > -1.0)
// Metres over the ground.
let surface = 0.025
let paint = 0.045
// A stretch is this many spots, 2 m apart: two gaps dashed and two not, and an edge line either side of a marked road.
let stretch = 32.0
type Stretch = { middle: Vec3.t, drawn: Model.t }
// On one stretch of the loop, clear of any junction, the dashes drift off to the
// right, over the edge line, and stop; a while later they're back in the middle.
let strays = { from: 1600.0, over: 44.0, until: 1670.0 }
let strayAt = (r: Road, k: float): float =>
  if r.name != "loop" || k < strays.from || k > strays.from + strays.over then 0.0 else let t = (k - strays.from) / strays.over in 0.0 - 4.3 * t * t
let missing = (r: Road, k: float): bool => r.name == "loop" && k >= strays.from + strays.over && k < strays.until
let strayed = (r: Road, k: float, s: Spot): Spot =>
  let x = strayAt(r, k) in { s with at: s.at |> Vec3.add(s.left |> Vec3.scale(x)) |> Vec3.add(v(0.0, overAt(s, x) - overAt(s, 0.0), 0.0)) }
// `start` is its first spot's number.
let stretchOf = (r: Road, start: float, spots: List<Spot>): Stretch =>
  let gaps = Rounds.pairs(spots) in
  let inBulb = (p: Vec3.t): bool => Vec3.distance(p, startOf(r)) < r.bulb in
  let clear = (a: Spot, b: Spot, s: List<Vec3.t>): bool => let p = middleOf(s) in not crosses(r.name, middleOf([a.at, b.at]), p) && not inBulb(p) in
  // None on the road it comes in to.
  let lined = gaps |> List.filter((e) => let (a, _) = e in r.name == "loop" || Vec3.distance(a.at, endOf(r)) > 5.0) in
  let dashes = lined |> List.indexedMap((k, e) => (k, e)) |> List.filter((e) => let (k, _) = e in Math.mod(k, 4.0) < 2.0 && not missing(r, start + k))
    |> List.concatMap((e) => let (k, gap) = e in let (a, b) = gap in [stripOf((_) => 0.065, (_) => -0.065, paint, a |> strayed(r, start + k), b |> strayed(r, start + k + 1.0))] |> List.filter(clear(a, b))) in
  let edges = lined |> List.concatMap((e) => let (a, b) = e in [-1.0, 1.0] |> List.map((s) => stripOf((h) => s * (h - 0.35) + 0.07, (h) => s * (h - 0.35) - 0.07, paint, a, b)) |> List.filter(clear(a, b))) in
  let turning = if spots |> List.any((s) => r.bulb > 0.0 && Vec3.distance(s.at, startOf(r)) < 0.1)
    then [Rounds.ring(32.0, (x, y) => startOf(r) |> Vec3.add(v(2.0 * r.bulb * x, surface, 0.0 - 2.0 * r.bulb * y)))] else [] in
  let slabs = gaps |> List.concatMap((e) => let (a, b) = e in
    // In quarters where it leans.
    if List.isEmpty(a.lean) && List.isEmpty(b.lean) then [stripOf((h) => h, (h) => 0.0 - h, surface, a, b)]
    else [-0.75, -0.25, 0.25, 0.75] |> List.map((s) => stripOf((h) => (s + 0.25) * h, (h) => (s - 0.25) * h, surface, a, b))) |> List.filter((s) => let p = middleOf(s) in Vec3.distance(p, startOf(r)) > r.bulb - 4.0 && (r.name == "loop" || Vec3.distance(p, endOf(r)) > 1.5)) in
  { middle: List.nth(Math.floor(List.length(spots) / 2.0), spots) |> Option.map((s) => s.at) |> Option.defaultValue(v(0.0, 0.0, 0.0)),
    drawn: Model.fromScene(Scene.group([
      laid(List.append(turning, slabs)) |> Scene.litWorldTexture(Finishes.asphalt.texture, Finishes.asphalt.tile)
        |> Scene.instanced([Instance.at(v(0.0, 0.0, 0.0)) |> Instance.tint(Exterior.asphaltGrey)]),
      ..if marked(r) then [laid(dashes) |> Scene.lit(yellow), laid(edges) |> Scene.lit(white)] else []])) }
let stretchesOf = (r: Road): List<Stretch> =>
  let spots = spotsOf(r) in
  List.range(Math.ceil((List.length(spots) - 1.0) / stretch)) |> List.map((k) => stretchOf(r, k * stretch, spots |> List.drop(k * stretch) |> List.take(stretch + 1.0)))
let stretches = roads |> List.concatMap(stretchesOf)

// Past this the painted asphalt is enough: from the near end of a stretch, wherever in the square you are.
let laidReach = 90.0
// Worked out again once you're in another square of these.
let square = 16.0
let shownBy = laidReach + stretch + 0.87 * square
type Square = { x: float, y: float, z: float }
let near = (at: Square): Scene.t =>
  let eye = v(at.x + 0.5, at.y + 0.5, at.z + 0.5) |> Vec3.scale(square) in
  Scene.group(stretches |> List.filter((s) => Vec3.distance(s.middle, eye) < shownBy) |> List.map((s) => Scene.modelOf(s.drawn)))
let sceneAt = (eye: Vec3.t): Scene.t =>
  Scene.memo("island-roads", { x: Math.floor(Vec3.x(eye) / square), y: Math.floor(Vec3.y(eye) / square), z: Math.floor(Vec3.z(eye) / square) }, near)
