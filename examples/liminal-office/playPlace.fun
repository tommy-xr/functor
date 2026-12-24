// HAPPY, a burger place with a playroom. Its play tubes are the usual size,
// but for one: that one fits you. It climbs through the playroom and lets you
// out on the roof, where a birthday party is waiting, one chair pulled out.
//
// One site (kit.fun), all one model. playPlace.mjs makes its signs and menu.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 52.0, d: 50.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.play)
let red = c(0.74, 0.10, 0.08)
let yellow = c(0.95, 0.70, 0.12)
let blue = c(0.10, 0.28, 0.62)
let green = c(0.14, 0.50, 0.22)
let paints = [red, yellow, blue, green]

// ---- The building ------------------------------------------------------------------------------

// The dining room, its flat roof at `roof`, and west of it the playroom, taller, all glass.
let z0 = -4.0
let z1 = 14.0
let west = -20.0
let split = -4.0
let east = 18.0
let roof = 4.2
let high = 8.4
let thick = 0.3
let door = { x: 7.0, half: 1.3 }
let arch = { z0: -3.5, z1: -0.9, h: 2.6 }
// A wall along x at `z`, or along z at `x`, from `y0` to `y1`.
let alongX = (z: float, x0: float, x1: float, y0: float, y1: float): Parks.Turned => Kit.box((x0 + x1) / 2.0, y0, z, x1 - x0, y1 - y0, thick)
let alongZ = (x: float, za: float, zb: float, y0: float, y1: float): Parks.Turned => Kit.box(x, y0, (za + zb) / 2.0, thick, y1 - y0, zb - za)
let counterZ = 6.4
let backZ = 8.6
let sill = 0.8
// The dining room's: brick to the sill, then glass, along its front and its east side.
let brick = [alongX(z0, split, door.x - door.half, 0.0, sill), alongX(z0, door.x + door.half, east, 0.0, sill), alongZ(east, z0, backZ, 0.0, sill), alongZ(east, backZ, z1, 0.0, roof), alongX(z1, split, east, 0.0, roof),
  alongX(z0, split, east, 3.2, roof), alongZ(east, z0, backZ, 3.2, roof)]
let under = roof - 0.3
let inner = [alongZ(split, z0, arch.z0, 0.0, under), alongZ(split, arch.z1, z1, 0.0, under), alongZ(split, arch.z0, arch.z1, arch.h, under), alongX(backZ, split, east, 0.0, under)]
let frontGlass = [alongX(z0, split, door.x - door.half, sill, 3.2), alongX(z0, door.x + door.half, east, sill, 3.2)]
let sideGlass = alongZ(east, z0, backZ, sill, 3.2)
let deck = Kit.box((split + east) / 2.0 - thick / 4.0, under, (z0 + z1) / 2.0, east - split + thick / 2.0, 0.3, z1 - z0)
let parapet = [alongX(z0, split, east, roof, roof + 0.7), alongX(z1, split, east, roof, roof + 0.7), alongZ(east, z0, z1, roof, roof + 0.7)]
// The playroom's, and above the roof two gaps in it: the big tube's, and the slide's.
let tubeGap = { z0: 10.6, z1: 13.4, h: 2.6 }
let slideGap = { z0: 2.8, z1: 5.2, h: 2.6 }
let playGlass = [alongX(z0, west, split, 0.0, high), alongX(z1, west, split, 0.0, high), alongZ(west, z0, z1, 0.0, high)]
let overRoof = [alongZ(split, z0, slideGap.z0, roof, high), alongZ(split, slideGap.z1, tubeGap.z0, roof, high), alongZ(split, tubeGap.z1, z1, roof, high),
  alongZ(split, slideGap.z0, slideGap.z1, roof + slideGap.h, high), alongZ(split, tubeGap.z0, tubeGap.z1, roof + tubeGap.h, high)]
let playMid = (west + split) / 2.0
let lid = Kit.box(playMid, high, (z0 + z1) / 2.0, split - west + 0.6, 0.35, z1 - z0 + 0.6)
// Bars every 2.7 m or so up and along each glass wall.
let barsX = (z: float, xa: float, xb: float, y0: float, y1: float): List<Parks.Turned> =>
  let n = Math.floor((xb - xa) / 2.6) in
  List.append(List.range(n + 1.0) |> List.map((k) => Kit.box(xa + (xb - xa) * k / n, y0, z, 0.12, y1 - y0, 0.14)),
    List.range(Math.floor((y1 - y0) / 2.6) + 1.0) |> List.map((k) => Kit.box((xa + xb) / 2.0, y0 + 2.6 * k, z, xb - xa, 0.08, 0.12)))
let barsZ = (x: float, za: float, zb: float, y0: float, y1: float): List<Parks.Turned> => barsX(0.0, za, zb, y0, y1) |> List.map((b) => { b with x: x, z: b.x, w: b.d, d: b.w })
let frames = List.flatten([barsX(z0, west, split, 0.0, high), barsX(z1, west, split, 0.0, high), barsZ(west, z0, z1, 0.0, high),
  barsZ(split, z0, slideGap.z0, roof, high), barsZ(split, slideGap.z1, tubeGap.z0, roof, high), [Kit.box(split, roof, tubeGap.z1, 0.14, high - roof, 0.12)], barsX(z0, split, door.x - door.half, sill, 3.2), barsX(z0, door.x + door.half, east, sill, 3.2), barsZ(east, z0, backZ, sill, 3.2)])
let panels = [(1.0, 1.0), (7.0, 1.0), (13.0, 1.0), (1.0, 4.4), (7.0, 4.4), (13.0, 4.4)]
let houseScene: Scene.t = Scene.group([
  Kit.clad(Finishes.splitface, c(0.56, 0.24, 0.17), brick),
  Kit.painted(c(0.86, 0.80, 0.66), inner), Kit.clad(Finishes.roofing, grey(0.22), [deck]),
  Kit.painted(c(0.80, 0.78, 0.72), [Kit.box((split + east) / 2.0, roof - 0.34, (z0 + z1) / 2.0, east - split - thick, 0.04, z1 - z0 - thick), Kit.box(playMid, high - 0.04, (z0 + z1) / 2.0, split - west, 0.04, z1 - z0)]),
  Kit.painted(red, [lid, ..parapet]), Kit.painted(yellow, [Kit.box((split + east) / 2.0, roof - 0.55, z0 - 0.24, east - split, 0.22, 0.20), Kit.box(playMid, high - 0.05, z0 - 0.36, split - west + 0.6, 0.18, 0.10)]),
  Kit.painted(c(0.84, 0.84, 0.80), frames),
  Kit.glowing(c(1.0, 0.95, 0.80), panels |> List.map((e) => let (x, z) = e in Kit.box(x, roof - 0.37, z - 2.0, 1.1, 0.03, 0.55))),
  Kit.glowing(c(1.0, 0.97, 0.88), [-16.0, -8.0] |> List.map((x) => Kit.box(x, high - 0.08, 3.0, 0.5, 0.04, 3.0))),
])

// ---- Tubes ---------------------------------------------------------------------------------------

// `points` with every corner rounded off, starting `bend` before it.
let rounded = (bend: float, points: List<Vec3.t>): List<Vec3.t> =>
  let n = List.length(points) in
  points |> List.indexedMap((i, p) =>
    if i == 0.0 || i == n - 1.0 then [p] else
    let at = (k: float): Vec3.t => List.nth(k, points) |> Option.defaultValue(p) in
    let towards = (q: Vec3.t): Vec3.t => p |> Vec3.add(q |> Vec3.sub(p) |> Vec3.normalize |> Vec3.scale(bend)) in
    let (a, b) = (towards(at(i - 1.0)), towards(at(i + 1.0))) in
    [0.0, 0.34, 0.66, 1.0] |> List.map((t) => Vec3.lerp(Vec3.lerp(b, t, p), t, Vec3.lerp(p, t, a)))) |> List.flatten
// With more between them, about `gap` apart.
let spaced = (gap: float, points: List<Vec3.t>): List<Vec3.t> => List.append(List.last(points) |> Option.toList,
  Rounds.pairs(points) |> List.concatMap((e) => let (a, b) = e in
    let n = Math.max(1.0, Math.floor(Vec3.distance(a, b) / gap + 0.5)) in List.range(n) |> List.map((k) => Vec3.lerp(b, k / n, a))))
// A ring of `n` round each point, square to the way through it. Each is
// carried on from the last, so none twists; the first starts level.
let hoops = (n: float, r: float, points: List<Vec3.t>): List<List<Vec3.t>> =>
  let last = List.length(points) - 1.0 in
  let at = (k: float): Vec3.t => List.nth(k, points) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  let way = (k: float): Vec3.t => at(Math.min(last, k + 1.0)) |> Vec3.sub(at(Math.max(0.0, k - 1.0))) |> Vec3.normalize in
  let first = let d = way(0.0) in (if Math.abs(Vec3.y(d)) > 0.9 then v(1.0, 0.0, 0.0) else v(0.0, 1.0, 0.0)) |> Vec3.cross(d) |> Vec3.normalize in
  let (_, rings) = List.range(last + 1.0) |> List.fold((acc, k) =>
    let (u0, done) = acc in
    let d = way(k) in
    let u = u0 |> Vec3.sub(d |> Vec3.scale(Vec3.dot(u0, d))) |> Vec3.normalize in
    let w = d |> Vec3.cross(u) in
    (u, List.append([Rounds.ring(n, (x, y) => at(k) |> Vec3.add(u |> Vec3.scale(2.0 * r * x)) |> Vec3.add(w |> Vec3.scale(2.0 * r * y)))], done)), (first, [])) in rings
// The skin between each pair of rings but where `cut` (which pair, which
// side) leaves a window; `inward`, wound to be seen from within.
let skinned = (inward: bool, cut: (float, float) => bool, spans: List<(float, List<Vec3.t>, List<Vec3.t>)>): Scene.t =>
  let n = spans |> List.head |> Option.map((e) => let (_, a, _) = e in List.length(a)) |> Option.defaultValue(0.0) in
  let positions = Bytes.fromF32le(spans |> List.concatMap((e) => let (_, a, b) = e in List.append(b, a)) |> List.concatMap((p) => [Vec3.x(p), 0.0 - Vec3.z(p), Vec3.y(p)])) in
  let faces = spans |> List.indexedMap((i, e) => let (k, _, _) = e in List.range(n) |> List.filter((j) => not cut(k, j)) |> List.map((j) =>
    let (o, next) = (2.0 * n * i, Math.mod(j + 1.0, n)) in
    let quad = [o + j, o + next, o + n + next, o + n + j] in if inward then List.reverse(quad) else quad)) |> List.flatten in
  Mesh.fromPolygons(positions, faces) |> Mesh.toScene
let spansOf = (rings: List<List<Vec3.t>>): List<(float, List<Vec3.t>, List<Vec3.t>)> => Rounds.pairs(rings) |> List.indexedMap((k, e) => let (a, b) = e in (k, a, b))
// In lengths of each paint by turns, a collar over every joint; `within`, you can see its inside.
type Tube = { points: List<Vec3.t>, r: float, sides: float, within: bool, from: float }
let tubeScene = (t: Tube): Scene.t =>
  let spans = spansOf(hoops(t.sides, t.r, t.points)) in
  let lining = spansOf(hoops(t.sides, t.r - 0.05, t.points)) in
  let cut = (k: float, j: float): bool => t.within && Math.mod(k, 2.0) == 1.0 && (j == 1.0 || j == 5.0) in
  let none = (_k: float, _j: float): bool => false in
  let collars = Rounds.pairs(t.points) |> List.indexedMap((k, e) => let (a, b) = e in
    spansOf(hoops(t.sides, t.r + 0.05, [a, Vec3.lerp(b, 0.12 / Math.max(0.2, Vec3.distance(a, b)), a)])) |> List.map((s) => let (_, p, q) = s in (k, p, q))) |> List.flatten in
  Scene.group(List.append([skinned(false, none, collars) |> Scene.lit(grey(0.75))], paints |> List.indexedMap((i, paint) =>
    let own = (all) => all |> List.filter((e) => let (k, _, _) = e in Math.mod(k + t.from, 4.0) == i) in
    if List.isEmpty(own(spans)) then [] else
      [Scene.group(if t.within then [skinned(false, cut, own(spans)), skinned(true, cut, own(lining))] else [skinned(false, none, own(spans))]) |> Scene.lit(paint)]) |> List.flatten))

// The one that fits you: its floor's middle, from the playroom's floor up onto the roof.
let bigR = 1.3
let sunk = 1.0
// A hair over the deck where it comes out on it.
let up = [v(-16.0, floor, -1.0), v(-16.0, roof, 9.4)]
let way = List.append([v(-14.0, roof, 12.0), v(-3.6, roof + 0.008, 12.0)], List.append([v(-15.7, roof, 10.6), v(-15.0, roof, 11.6)], up))
let big: Tube = { points: spaced(1.5, way |> List.map((p) => p |> Vec3.add(v(0.0, sunk, 0.0)))), r: bigR, sides: 14.0, within: true, from: 0.0 }
let treads = Rounds.pairs(way) |> List.map((e) => let (a, b) = e in Kit.ramp(a, b, 1.7))
// What keeps you in it: the way, moved `d` to the side, its corners mitred.
let beside = (d: float): List<Vec3.t> =>
  let n = List.length(way) in
  let at = (k: float): Vec3.t => List.nth(k, way) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  let across = (a: Vec3.t, b: Vec3.t): Vec3.t => let e = b |> Vec3.sub(a) in v(Vec3.z(e), 0.0, 0.0 - Vec3.x(e)) |> Vec3.normalize in
  way |> List.indexedMap((k, p) =>
    let (before, after) = (across(at(Math.max(0.0, k - 1.0)), at(Math.max(1.0, k))), across(at(Math.min(n - 2.0, k)), at(Math.min(n - 1.0, k + 1.0)))) in
    let m = before |> Vec3.add(after) |> Vec3.normalize in
    p |> Vec3.add(m |> Vec3.scale(d / Vec3.dot(m, before))) |> Vec3.add(v(0.0, 1.0, 0.0)))
let cheekAt = 0.98
let cheekW = 0.12
let cheeks = sides |> List.concatMap((s) => Rounds.pairs(beside(cheekAt * s)) |> List.map((e) => let (a, b) = e in Parks.beam(a, b, cheekW, 2.2)))
// The rest are a child's size. They leave the way tubes do, and don't stop at the walls.
let runs = [
  [v(-19.0, 0.5, 2.0), v(-19.0, 6.6, 2.0), v(-13.0, 6.6, 2.0), v(-13.0, 6.6, 8.0), v(-7.0, 6.6, 8.0), v(-7.0, 9.7, 8.0), v(1.6, 9.7, 8.0), v(1.6, 9.7, 13.0), v(1.6, 3.9, 13.0)],
  [v(-19.0, 0.5, 11.8), v(-19.0, 7.5, 11.8), v(-19.0, 7.5, 6.0), v(-10.0, 7.5, 6.0), v(-10.0, 10.6, 6.0), v(-10.0, 10.6, -5.6), v(-10.0, 5.4, -5.6), v(-14.4, 5.4, -5.6), v(-14.4, 5.4, -10.0), v(-14.4, -0.6, -10.0)],
  [v(-6.0, 0.5, 11.6), v(-6.0, 3.2, 11.6), v(-6.0, 3.2, 8.0), v(-9.0, 3.2, 8.0), v(-9.0, 5.6, 8.0), v(-9.0, 5.6, 1.0), v(-5.4, 5.6, 1.0), v(-5.4, 3.2, 1.0), v(-0.6, 3.2, 1.0), v(-0.6, 3.2, 4.2), v(-0.6, 2.0, 4.2)],
  [v(-18.8, 5.0, 8.0), v(-22.6, 5.0, 8.0), v(-22.6, 5.0, 2.0), v(-22.6, 10.0, 2.0), v(-17.0, 10.0, 2.0), v(-17.0, 10.0, 11.0), v(-1.6, 10.0, 11.0), v(-1.6, 10.0, 16.4), v(-1.6, -0.6, 16.4)],
]
let smalls = runs |> List.indexedMap((i, points): Tube => { points: spaced(1.4, rounded(0.7, points)), r: 0.42, sides: 8.0, within: false, from: i })
let smallSolids = runs |> List.concatMap(Rounds.pairs) |> List.map((e) => let (a, b) = e in
  if Vec3.x(a) == Vec3.x(b) && Vec3.z(a) == Vec3.z(b) then Kit.box(Vec3.x(a), Math.min(Vec3.y(a), Vec3.y(b)), Vec3.z(a), 0.84, Math.abs(Vec3.y(b) - Vec3.y(a)), 0.84) else Kit.bar(0.84, a, b))

// ---- The ball pit ------------------------------------------------------------------------------------

let pit = { x0: -13.6, x1: -7.0, z0: 1.4, z1: 8.4, h: 0.6, gap: -11.6 }
let rim = [Kit.box((pit.gap + 1.2 + pit.x1 + 0.15) / 2.0, 0.0, pit.z0, pit.x1 - pit.gap - 1.05, pit.h, 0.3), Kit.box((pit.x0 + pit.x1) / 2.0, 0.0, pit.z1, pit.x1 - pit.x0 + 0.3, pit.h, 0.3),
  Kit.box(pit.x0, 0.0, (pit.z0 + pit.z1) / 2.0 - 0.075, 0.3, pit.h, pit.z1 - pit.z0 + 0.15), Kit.box(pit.x1, 0.0, (pit.z0 + pit.z1) / 2.0, 0.3, pit.h, pit.z1 - pit.z0)]
// Balls the size of your head, close packed; and a trail of them, from its
// way out to the big tube, up it, and across the roof.
let round = 0.25
let balls = List.range(270.0) |> List.map((k) =>
  let r = (n: float) => noise(13.0 * k + n) in
  let (i, j) = (Math.mod(k, 18.0), Math.floor(k / 18.0)) in
  v(pit.x0 + 0.30 + (pit.x1 - pit.x0 - 0.60) * (i + 0.5 * Math.mod(j, 2.0) + 0.3 * r(1.0)) / 18.6, floor + 0.21 + 0.05 * r(2.0), pit.z0 + 0.32 + (pit.z1 - pit.z0 - 0.64) * (j + 0.3 * r(3.0)) / 14.3))
let along = (points: List<Vec3.t>): List<Vec3.t> => spaced(1.0, points)
let party = { x: 9.6, z: 5.0, long: 4.6 }
let trail = List.append(along([v(-4.0, roof, 11.8), v(2.0, roof, 9.4), v(party.x - 3.6, roof, party.z + 0.5)]), List.append(along(way), along([v(pit.gap + 0.2, floor, 1.0), v(-12.6, floor, -1.8), v(-15.4, floor, -2.4)])))
  |> List.indexedMap((k, p) =>
    let (x, z) = (Vec3.x(p) + 0.9 * (noise(5.0 * k) - 0.5), Vec3.z(p) + 0.9 * (noise(7.0 * k + 2.0) - 0.5)) in
    // On the climb, each lies on the slope where it ended up.
    let y = if Vec3.x(p) == -16.0 then Math.clamp(floor, roof, floor + (roof - floor) * (z + 1.0) / 10.4) else Vec3.y(p) in v(x, y + round / 2.0 - 0.01, z))
let ball = Rounds.ballOf(7.0, 4.0)
let ballScene: Scene.t = Scene.group([
  Kit.painted(red, rim), Kit.painted(blue, [Kit.box((pit.x0 + pit.x1) / 2.0, floor, (pit.z0 + pit.z1) / 2.0, pit.x1 - pit.x0, 0.10, pit.z1 - pit.z0)]),
  Scene.group(paints |> List.indexedMap((i, paint) => ball |> Scene.lit(paint) |> Scene.instanced(List.append(trail, balls) |> List.indexedMap((k, p) => (k, p))
    |> List.filter((e) => let (k, _) = e in Math.floor(4.0 * noise(17.0 * k + 3.0)) == i) |> List.map((e) => let (_, p) = e in Instance.at(p) |> Instance.scaleXYZ(round, round, round))))),
])
// The way back down: a slide off the roof into the pit.
let slide = { top: v(split + 0.2, roof, 4.0), foot: v(-11.0, 0.62, 4.0), w: 1.5 }
let chute = Kit.ramp(slide.foot, slide.top, slide.w)
let lips = sides |> List.map((s) => let to = v(0.0, 0.22, s * (slide.w / 2.0 + 0.04)) in Parks.beam(slide.foot |> Vec3.add(to), slide.top |> Vec3.add(to), 0.08, 0.5))
let props = [(-7.4, 2.35), (-9.4, 1.30)] |> List.concatMap((e) => let (x, y) = e in sides |> List.map((s) => Kit.box(x, 0.0, 4.0 + 0.7 * s, 0.10, y, 0.10)))
// What holds the big tube up.
let legs = [(-16.0, 4.0, 1.76), (-16.0, 8.6, 3.56), (-12.0, 12.0, 4.0), (-8.0, 12.0, 4.0)] |> List.concatMap((e) => let (x, z, y) = e in
  sides |> List.map((s) => if x == -16.0 then Kit.box(x + 1.1 * s, 0.0, z, 0.12, y + 0.5, 0.12) else Kit.box(x, 0.0, z + 1.1 * s, 0.12, y + 0.5, 0.12)))
let playScene: Scene.t = Scene.group([
  tubeScene(big), Scene.group(smalls |> List.map(tubeScene)), ballScene,
  Kit.painted(grey(0.16), treads), Kit.painted(yellow, [chute]), Kit.painted(blue, lips), Kit.painted(c(0.84, 0.84, 0.80), List.append(props, legs)),
])

// ---- HAPPY --------------------------------------------------------------------------------------------

// His face, a metre across, looking north (z): two eyes and a smile, on a ball flattened to `deep`.
let onBall = (a: float, b: float): Vec3.t => v(0.5 * Math.sin(a) * Math.cos(b), 0.5 * Math.sin(b), 0.5 * Math.cos(a) * Math.cos(b))
let smile = List.range(9.0) |> List.map((k) => let t = (k - 4.0) / 4.0 in onBall(0.80 * t, -0.52 + 0.40 * t * t) |> Vec3.scale(1.01))
let features: Scene.t = Scene.group([
  Kit.painted(c(0.05, 0.03, 0.03), Rounds.pairs(smile) |> List.map((e) => let (p, q) = e in Kit.bar(0.055, p, q))),
  ball |> Scene.lit(c(0.05, 0.03, 0.03)) |> Scene.instanced(sides |> List.map((s) => Instance.at(onBall(0.34 * s, 0.26) |> Vec3.scale(0.97)) |> Instance.scaleXYZ(0.10, 0.20, 0.08))),
])
let headBall = Rounds.ballOf(16.0, 8.0)
let head: Scene.t = Scene.group([headBall |> Scene.lit(yellow), features])
// All of him, sat on a seat 0.46 m up, hands on a table; his head turned by `look`. And an arm along a bench's back.
let coloured = (paint: Color.t, parts: List<Scene.t>): Scene.t => Scene.group(parts) |> Scene.lit(paint)
let sleeve = (a: Vec3.t, b: Vec3.t, ra: float, rb: float): Scene.t => Mannequins.limbOf(8.0, [(-0.08, 0.6 * ra), (0.04, ra), (1.05, rb)], a, b)
let glove = (at: Vec3.t): Scene.t => ball |> Scene.scaleXYZ(0.13, 0.11, 0.17) |> Scene.translate(at)
let shoe = (at: Vec3.t): Scene.t => ball |> Scene.scaleXYZ(0.17, 0.14, 0.36) |> Scene.translate(at)
let arms = (lefts: List<Vec3.t>, rights: List<Vec3.t>): Scene.t =>
  let pairsOf = List.append(Rounds.pairs(rights), Rounds.pairs(lefts)) in
  Scene.group([coloured(red, pairsOf |> List.map((e) => let (a, b) = e in sleeve(a, b, 0.062, 0.050))),
    coloured(c(0.90, 0.90, 0.86), [lefts, rights] |> List.concatMap((l) => l |> List.drop(2.0) |> List.map(glove)))])
let figure = (look: float, hands: Scene.t): Scene.t => Scene.group([
  coloured(blue, [Rounds.turned(9.0, [(0.12, 0.0), (0.21, 0.08), (0.18, 0.34), (0.22, 0.56), (0.09, 0.66)]) |> Scene.scaleXYZ(1.0, 1.0, 0.72) |> Scene.translate(v(0.0, 0.44, 0.0)), Mannequins.both((s) => Scene.group([sleeve(v(0.10 * s, 0.52, 0.02), v(0.12 * s, 0.52, 0.44), 0.095, 0.075), sleeve(v(0.12 * s, 0.52, 0.44), v(0.12 * s, 0.10, 0.42), 0.078, 0.060)]))]),
  coloured(red, [Mannequins.both((s) => shoe(v(0.12 * s, 0.075, 0.50)))]), hands,
  head |> Scene.scale(0.56) |> Scene.rotateY(Angle.radians(look)) |> Scene.translate(v(0.0, 1.36, 0.02)),
])
let rest = (s: float): List<Vec3.t> => [v(0.20 * s, 1.0, 0.0), v(0.27 * s, 0.78, 0.12), v(0.17 * s, 0.80, 0.42)]
let atTable = (look: float): Scene.t => figure(look, arms(rest(-1.0), rest(1.0)))
let onBench: Scene.t = figure(-0.25, arms([v(-0.20, 1.0, 0.0), v(-0.42, 0.98, -0.10), v(-0.78, 0.96, -0.14)], [v(0.20, 1.0, 0.0), v(0.27, 0.78, 0.12), v(0.16, 0.66, 0.36)]))
let stood = (s: Scene.t, x: float, y: float, z: float, yaw: float): Scene.t => s |> Scene.rotateY(Angle.radians(yaw)) |> Scene.translate(v(x, y, z))
// He keeps a place for you by the door.
let bench = { x: 11.6, z: z0 - 0.95 }
let benchScene: Scene.t = Scene.group([
  stood(onBench, bench.x - 0.45, apron, bench.z - 0.02, Math.pi),
  Kit.painted(c(0.34, 0.20, 0.10), [Kit.box(bench.x, 0.40, bench.z, 2.0, 0.06, 0.48), Kit.box(bench.x, 0.62, bench.z + 0.27, 2.0, 0.12, 0.05), Kit.box(bench.x, 0.82, bench.z + 0.29, 2.0, 0.12, 0.05)]),
  Kit.painted(grey(0.08), sides |> List.concatMap((s) => [Kit.box(bench.x + 0.85 * s, 0.0, bench.z, 0.06, 0.42, 0.44), Kit.box(bench.x + 0.85 * s, 0.4, bench.z + 0.31, 0.06, 0.56, 0.05)])),
])

// ---- The party ----------------------------------------------------------------------------------------------

// Three down each side of the table and one at its head, every one of them looking at your chair.
let yours = { x: party.x - party.long / 2.0 - 1.0, z: party.z + 0.12 }
let setting = party.x - party.long / 2.0 + 0.35
let guests = List.append([(party.x + party.long / 2.0 + 0.45, party.z, 0.0 - Math.pi / 2.0)],
  sides |> List.concatMap((s) => [-1.4, 0.0, 1.4] |> List.map((d) => (party.x + d, party.z + 0.95 * s, if s > 0.0 then Math.pi else 0.0))))
let lookOf = (g: (float, float, float)): float =>
  let (x, z, yaw) = g in
  let a = Math.atan2(yours.x - x, yours.z - z) - yaw in Math.atan2(Math.sin(a), Math.cos(a))
let hat: Scene.t = Rounds.turned(12.0, [(0.13, 0.0), (0.012, 0.34)])
let chairAt = (x: float, z: float, yaw: float): List<Parks.Turned> => [Kit.box(0.0, 0.42, 0.0, 0.42, 0.04, 0.42), Kit.box(0.0, 0.46, -0.20, 0.40, 0.42, 0.04), ..sides |> List.concatMap((s) => sides |> List.map((e) => Kit.box(0.18 * s, 0.0, 0.18 * e, 0.035, 0.42, 0.035)))]
  |> List.map((b) => Rounds.set(yaw, 0.0, b) |> Kit.shift(x, roof, z))
let chairs = List.append(chairAt(yours.x, yours.z, Math.pi / 2.0 - 0.35), guests |> List.concatMap((g) => let (x, z, yaw) = g in chairAt(x, z, yaw)))
let places = List.append([(setting, party.z)], guests |> List.map((g) => let (x, z, yaw) = g in (x + 0.60 * Math.sin(yaw), z + 0.60 * Math.cos(yaw))))
let onRoof = (x: float, y: float, z: float, w: float, h: float, d: float): Parks.Turned => Kit.box(x, roof + y, z, w, h, d)
let table = onRoof(party.x, 0.0, party.z, party.long, 0.76, 1.0)
let candles = Rounds.around(7.0) |> List.map((a) => (party.x + 0.17 * Math.sin(a), party.z + 0.17 * Math.cos(a)))
let knots = guests |> List.indexedMap((k, g) => let (gx, gz, yaw) = g in
  let (x, z) = (gx - 0.24 * Math.sin(yaw), gz - 0.24 * Math.cos(yaw)) in
  (k, v(x - 0.35 * Math.sin(yaw) + 0.3 * (noise(3.0 * k) - 0.5), roof + 2.7 + 0.7 * noise(5.0 * k + 1.0), z - 0.35 * Math.cos(yaw) + 0.3 * (noise(7.0 * k) - 0.5)), v(x, roof + 0.86, z)))
let poles = sides |> List.map((s) => onRoof(party.x + 3.6 * s, 0.0, party.z + 2.6, 0.08, 3.4, 0.08))
let balloon = Rounds.ballOf(10.0, 6.0)
let partyScene: Scene.t = Scene.group([
  Scene.group(guests |> List.map((g) => let (x, z, yaw) = g in stood(atTable(lookOf(g)), x, roof, z, yaw))),
  Scene.group(guests |> List.indexedMap((k, g) => let (x, z, _) = g in hat |> Scene.lit(List.nth(Math.mod(k, 4.0), paints) |> Option.defaultValue(red)) |> Scene.translate(v(x, roof + 1.60, z)))),
  // Your hat's on your plate.
  hat |> Scene.lit(red) |> Scene.translate(v(setting, roof + 0.79, party.z)),
  Kit.painted(c(0.86, 0.86, 0.82), [onRoof(party.x, 0.70, party.z, party.long, 0.06, 1.0), onRoof(party.x, 0.46, party.z - 0.50, party.long, 0.26, 0.01), onRoof(party.x, 0.46, party.z + 0.50, party.long, 0.26, 0.01),
    onRoof(party.x, 2.56, party.z + 2.60, 7.16, 0.88, 0.02),
    ..sides |> List.map((s) => onRoof(party.x + s * party.long / 2.0, 0.46, party.z, 0.01, 0.26, 1.0))]),
  Kit.painted(grey(0.20), List.append(poles, sides |> List.concatMap((s) => sides |> List.map((e) => onRoof(party.x + (party.long / 2.0 - 0.2) * s, 0.0, party.z + 0.4 * e, 0.05, 0.70, 0.05))))),
  Kit.painted(blue, chairs),
  Rounds.turned(12.0, [(0.12, 0.0), (0.13, 0.012)]) |> Scene.lit(c(0.92, 0.92, 0.90)) |> Scene.instanced(places |> List.map((e) => let (x, z) = e in Instance.at(v(x, roof + 0.765, z)))),
  Rounds.turned(10.0, [(0.032, 0.0), (0.042, 0.10)]) |> Scene.lit(red) |> Scene.instanced(places |> List.map((e) => let (x, z) = e in Instance.at(v(x + 0.17, roof + 0.765, z + 0.10)))),
  // The cake, its candles lit.
  Rounds.turned(20.0, [(0.26, 0.0), (0.26, 0.13), (0.24, 0.15)]) |> Scene.lit(c(0.92, 0.60, 0.66)) |> Scene.translate(v(party.x, roof + 0.765, party.z)),
  Kit.painted(c(0.92, 0.90, 0.80), candles |> List.map((e) => let (x, z) = e in onRoof(x, 0.91, z, 0.012, 0.10, 0.012))),
  ball |> Scene.emissive(c(1.0, 0.80, 0.36)) |> Scene.instanced(candles |> List.map((e) => let (x, z) = e in Instance.at(v(x, roof + 1.035, z)) |> Instance.scaleXYZ(0.022, 0.05, 0.022))),
  // Balloons on their chairs, and a banner.
  Scene.group(paints |> List.indexedMap((i, paint) => balloon |> Scene.lit(paint) |> Scene.instanced(knots |> List.filter((e) => let (k, _, _) = e in Math.mod(k, 4.0) == i) |> List.map((e) => let (_, p, _) = e in Instance.at(p |> Vec3.add(v(0.0, 0.2, 0.0))) |> Instance.scaleXYZ(0.32, 0.40, 0.32))))),
  Kit.painted(grey(0.7), knots |> List.map((e) => let (_, p, q) = e in Kit.bar(0.006, q, p))),
  Kit.picture(Asset.texture("play-banner.png"), party.x, roof + 3.0, party.z + 2.58, 7.1, 0.85),
])

// ---- The dining room ------------------------------------------------------------------------------------------

// A booth: a table between two benches, along x.
let booths = List.append([12.6, 16.0] |> List.map((x) => (x, 3.2)), [1.6, 11.4, 14.8] |> List.map((x) => (x, -2.2)))
let tableTops = booths |> List.map((e) => let (x, z) = e in Kit.box(x, 0.70, z, 0.75, 0.05, 1.6))
let seats = booths |> List.concatMap((e) => let (x, z) = e in sides |> List.concatMap((s) => [Kit.box(x + 0.85 * s, floor, z, 0.5, 0.42, 1.6), Kit.box(x + 1.13 * s, floor, z, 0.12, 1.05, 1.6)]))
let counter = Kit.box(6.0, 0.0, counterZ, 13.0, 1.05, 0.7)
let tillsAt = [2.0, 6.0, 10.0]
let menuAt = [0.6, 4.2, 7.8, 11.4]
// A high chair, in the corner, facing it.
let cot = { x: split + 0.9, z: 5.2 }
let dineScene: Scene.t = Scene.group([
  Kit.painted(c(0.86, 0.80, 0.64), tableTops), Kit.painted(grey(0.14), booths |> List.map((e) => let (x, z) = e in Kit.box(x, floor, z, 0.12, 0.70, 0.12))),
  Kit.painted(red, seats),
  Kit.painted(c(0.86, 0.80, 0.66), [counter]), Kit.painted(red, [Kit.box(6.0, 1.05, counterZ, 13.1, 0.05, 0.8), Kit.box(6.0, 0.45, counterZ - 0.36, 13.0, 0.16, 0.03)]),
  Kit.painted(grey(0.12), tillsAt |> List.concatMap((x) => [Kit.box(x, 1.10, counterZ + 0.05, 0.42, 0.10, 0.36), Kit.box(x, 1.20, counterZ + 0.12, 0.40, 0.26, 0.05)])),
  // Four things to choose from.
  Scene.group(menuAt |> List.map((x) => Kit.picture(Asset.texture("play-menu.png"), x, 2.95, backZ - 0.22, 3.4, 1.25))),
  Kit.painted(grey(0.10), [Kit.box(6.0, 2.28, backZ - 0.18, 14.6, 1.34, 0.06)]),
  Kit.steel(grey(0.6), [Kit.box(6.0, 0.0, backZ - 0.5, 12.0, 0.92, 0.6)]),
  // The one order that's up.
  Kit.painted(c(0.42, 0.18, 0.10), [Kit.box(8.0, 1.10, counterZ - 0.1, 0.44, 0.02, 0.32)]),
  Rounds.turned(14.0, [(0.045, 0.0), (0.075, 0.02), (0.078, 0.05), (0.05, 0.09)]) |> Scene.lit(yellow) |> Scene.translate(v(8.05, 1.12, counterZ - 0.1)),
  Kit.painted(c(0.60, 0.42, 0.24), List.append([Kit.box(cot.x, 0.62, cot.z, 0.40, 0.04, 0.40), Kit.box(cot.x, 0.66, cot.z - 0.19, 0.40, 0.34, 0.03), Kit.box(cot.x, 0.84, cot.z + 0.22, 0.44, 0.03, 0.22)],
    sides |> List.concatMap((s) => sides |> List.map((e) => Kit.box(cot.x + 0.20 * s, 0.0, cot.z + 0.20 * e, 0.035, 0.90, 0.035))))),
])

// ---- Outside -----------------------------------------------------------------------------------------------------

// His face on a pole, and a lane that goes round the place and joins itself.
let mast = { x: -23.0, z: -20.5, h: 9.4 }
let lane = { x0: -24.3, x1: 23.6, z0: -9.6, z1: 19.6, w: 3.4 }
let line = (x0: float, za: float, x1: float, zb: float): Parks.Turned => Kit.box((x0 + x1) / 2.0, 0.0, (za + zb) / 2.0, Math.max(0.1, x1 - x0), apron + 0.007, Math.max(0.1, zb - za))
let ringOf = (i: float): List<Parks.Turned> => let (a, b, p, q) = (lane.x0 + i, lane.x1 - i, lane.z0 + i, lane.z1 - i) in [line(a, p, b, p), line(a, q, b, q), line(a, p, a, q), line(b, p, b, q)]
// Arrows round it, `yaw` the way they point.
let arrow = (x: float, z: float, yaw: float): List<Parks.Turned> => [Kit.box(0.0, 0.0, -0.4, 0.16, apron + 0.008, 1.4), ..sides |> List.map((s) => { Kit.box(0.24 * s, 0.0, 0.28, 0.16, apron + 0.008, 0.8) with yaw: 0.0 - 0.75 * s })]
  |> List.map((b) => Rounds.set(yaw, 0.0, b) |> Kit.shift(x, 0.0, z))
let half = lane.w / 2.0
let arrows = List.flatten([[-14.0, -2.0, 12.0] |> List.concatMap((x) => List.append(arrow(x, lane.z0 + half, Math.pi / 2.0), arrow(x, lane.z1 - half, 0.0 - Math.pi / 2.0))),
  [-2.0, 6.0, 14.0] |> List.concatMap((z) => List.append(arrow(lane.x1 - half, z, 0.0), arrow(lane.x0 + half, z, Math.pi)))])
let bayLines = List.range(9.0) |> List.map((k) => Kit.box(-6.0 + 2.7 * k, 0.0, -17.6, 0.1, apron + 0.006, 5.0))
// By the lane, facing it.
let speaker = Kit.box(16.0, 0.0, 15.7, 0.5, 1.5, 0.4)
let outScene: Scene.t = Scene.group([
  Kit.painted(grey(0.62), List.flatten([bayLines, ringOf(0.0), ringOf(lane.w), arrows])),
  Kit.steel(grey(0.45), [Kit.box(mast.x, 0.0, mast.z, 0.4, mast.h - 1.4, 0.4)]),
  Scene.group([headBall |> Scene.emissive(c(1.0, 0.76, 0.16)), features]) |> Scene.scaleXYZ(3.6, 3.6, 1.6) |> Scene.rotateY(180deg) |> Scene.translate(v(mast.x, mast.h, mast.z)),
  Kit.picture(Asset.texture("play-sign.png"), door.x, roof + 0.95, z0 - 0.34, 7.4, 1.7), Kit.painted(grey(0.10), [Kit.box(door.x, roof + 0.05, z0 - 0.22, 7.6, 1.8, 0.18)]),
  Kit.painted(red, [speaker]), Kit.glowing(c(1.0, 0.86, 0.5), [Kit.box(speaker.x, 0.9, speaker.z + 0.205, 0.36, 0.36, 0.01)]),
])

// ---- On its walls ----------------------------------------------------------------------------------

let fittings: Fittings.Parts = Fittings.all([
  Fittings.on(Fittings.facingEast(split + thick / 2.0), [Fittings.outlet(-2.6, 0.45)]), Fittings.on(Fittings.facingSouth(backZ - thick / 2.0), [Fittings.outlet(-4.0, 1.22), Fittings.outlet(-8.4, 1.22)]),
  Fittings.on(Fittings.facingEast(split + thick / 2.0), [Fittings.switch(-4.3, 1.4), Fittings.alarm(-4.0)])])

// ---- The site ------------------------------------------------------------------------------------------

let tiles = Kit.box((west + east) / 2.0, 0.0, (z0 + z1) / 2.0, east - west, floor, z1 - z0)
let still: Model.t = Model.fromScene(Scene.group([houseScene, playScene, benchScene, partyScene, dineScene, outScene, Fittings.scene(fittings), Kit.clad(Finishes.tiles, c(0.62, 0.48, 0.38), [tiles])]))
// A pane on a wall's face that way: 0 is north, a quarter turn east.
let pane = (yaw: float, b: Parks.Turned): Instance.t =>
  Instance.at(v(b.x + 0.1 * Math.sin(yaw), b.y, b.z + 0.1 * Math.cos(yaw))) |> Instance.scaleXYZ(Math.max(b.w, b.d), b.h, 1.0) |> Instance.rotateY(Angle.radians(yaw))
let marks: Scene.t = Scene.group([
  Kit.concrete(c(0.22, 0.22, 0.23), yard),
  Glass.panesOf(List.flatten([[Math.pi, 0.0, 0.0 - Math.pi / 2.0] |> List.zip(playGlass) |> List.map((e) => let (yaw, b) = e in pane(yaw, b)), frontGlass |> List.map((b) => pane(Math.pi, b)), [sideGlass, ..overRoof] |> List.map((b) => pane(Math.pi / 2.0, b))])),
])
let guestSolids = guests |> List.map((g) => let (x, z, _) = g in onRoof(x, 0.0, z, 0.5, 1.65, 0.5))
let solids: List<Parks.Turned> = List.flatten([yard, [tiles], brick, inner, frontGlass, [sideGlass, deck, lid], parapet, playGlass, overRoof, treads, cheeks, legs, rim, [chute], lips, props, smallSolids,
  [counter, Kit.box(6.0, 0.0, backZ - 0.5, 12.0, 0.92, 0.6), Kit.box(cot.x, 0.0, cot.z, 0.44, 1.0, 0.44), speaker, Kit.box(bench.x, 0.0, bench.z, 2.0, 0.9, 0.6), Kit.box(mast.x, 0.0, mast.z, 0.4, mast.h, 0.4), table], tableTops, seats, poles, guestSolids, [Kit.box(yours.x, roof, yours.z, 0.45, 0.9, 0.45)]])
// The first three are under its roof, or on it: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 7.0, y: 3.2, z: 1.6, r: 1.0, g: 0.92, b: 0.74, intensity: 1.2, range: 20.0 },
  { x: -11.6, y: 7.6, z: 3.4, r: 1.0, g: 0.96, b: 0.84, intensity: 1.4, range: 24.0 },
  { x: 9.6, y: 5.9, z: 5.0, r: 1.0, g: 0.66, b: 0.30, intensity: 1.3, range: 11.0 },
  { x: 6.0, y: 5.6, z: -9.6, r: 1.0, g: 0.80, b: 0.42, intensity: 1.3, range: 30.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (2.0, -21.0, -0.12, 0.12) }
