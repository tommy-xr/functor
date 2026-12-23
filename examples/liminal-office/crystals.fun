// What grows in the crystal biome (island.fun; V) where the island's firs and
// rocks stand in the others: glowing crystals, and what they came up through.
//
// Each kind is one model. island.mjs paints their light on the ground, and
// `lightsOf` is what it does to everything else.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise

// ---- Crystal -------------------------------------------------------------------------------------

// A corner, and where it is on crystal.png (crystals.mjs): across a side, and up from the root.
type Corner = { at: Vec3.t, across: float, up: float }
// A six-sided shaft from `base`, `tall` along `way` and `r` round, to a point
// off its middle: its flat faces, each on a part of the skin of its own, and its root's.
let shaft = (seed: float, base: Vec3.t, way: Vec3.t, tall: float, r: float): List<List<Corner>> =>
  let d = Vec3.normalize(way) in
  let (u, w) = Rounds.across(d) in
  let on = (t: float, x: float, y: float): Vec3.t => base |> Vec3.add(d |> Vec3.scale(t * tall)) |> Vec3.add(u |> Vec3.scale(x)) |> Vec3.add(w |> Vec3.scale(y)) in
  let edge = (t: float, k: float): Vec3.t =>
    let (j, a) = (Math.mod(k, 6.0), Math.pi * k / 3.0) in
    let out = r * (0.78 + 0.44 * noise(seed + j)) * (1.0 - 0.18 * t) in on(t, out * Math.cos(a), out * Math.sin(a)) in
  // The sides end at heights of their own, so the point is cut askew.
  let rim = (k: float): float => 0.70 + 0.14 * noise(seed + 11.0 + 5.0 * Math.mod(k, 6.0)) in
  let tip = on(1.0, 0.5 * r * (noise(seed + 3.0) - 0.5), 0.5 * r * (noise(seed + 4.0) - 0.5)) in
  let root: List<Corner> = List.range(6.0) |> List.map((k) => { at: edge(-0.06, 5.0 - k), across: 0.5, up: 0.05 }) in
  List.append([root], List.range(6.0) |> List.concatMap((k) =>
    // Each starts a little way up the skin and stretches it; half are mirrored.
    let q = (i: float) => noise(seed + 31.0 + 7.0 * k + i) in
    let up = (t: float): float => 0.02 + 0.22 * q(1.0) + (0.62 + 0.14 * q(2.0)) * t in
    let (a, b) = if q(3.0) < 0.5 then (0.0, 1.0) else (1.0, 0.0) in
    let corner = (t: float, i: float, across: float): Corner => { at: edge(t, i), across: across, up: up(t) } in
    [[corner(-0.06, k, a), corner(-0.06, k + 1.0, b), corner(rim(k + 1.0), k + 1.0, b), corner(rim(k), k, a)],
     [{ corner(rim(k), k, a) with up: 0.30 + 0.3 * q(4.0) }, { corner(rim(k + 1.0), k + 1.0, b) with up: 0.30 + 0.3 * q(4.0) }, { at: tip, across: 0.5, up: 0.62 + 0.3 * q(4.0) }]]))
// One tall one and `n` round it, leaning out, lower the farther out, rooted deep enough to lean.
let cluster = (seed: float, n: float, wide: float, tall: float, r: float): List<List<Corner>> =>
  List.append(List.range(n) |> List.concatMap((k) =>
    let q = (i: float) => noise(seed + 13.0 * k + i) in
    let a = 2.4 * k + 0.7 * q(1.0) in
    let far = 0.35 + 0.65 * (k + q(2.0)) / n in
    shaft(seed + 40.0 * k, Rounds.out(wide * far, -0.3, a), Rounds.out(0.35 + 0.5 * far, 1.0, a), tall * (0.86 - 0.62 * far) * (0.7 + 0.6 * q(3.0)), r * (0.80 - 0.40 * far) * (0.8 + 0.4 * q(4.0)))),
    shaft(seed + 7.0, v(0.0, 0.0, 0.0), v(0.10, 1.0, -0.06), tall, r))
let crystalOf = (faces: List<List<Corner>>): Model.t =>
  let corners = List.flatten(faces) in
  let (_, triangles) = faces |> List.fold((acc, f) => let (from, done) = acc in let n = List.length(f) in
    (from + n, List.append(done, List.range(n - 2.0) |> List.concatMap((k) => [from, from + k + 1.0, from + k + 2.0]))), (0.0, [])) in
  Model.static({
    positions: Bytes.fromF32le(corners |> List.concatMap((e) => Building.xyz(e.at))),
    normals: Bytes.fromF32le(corners |> List.concatMap((_) => [0.0, 1.0, 0.0])),
    uvs: Bytes.fromF32le(corners |> List.concatMap((e) => [e.across, 1.0 - e.up])), uvs2: Bytes.fromF32le([]),
    triangles: Bytes.fromU32le(triangles),
    groups: [{ first: 0.0, count: List.length(triangles) / 3.0, texture: Option.Some(Asset.texture("crystal.png")), unlit: true, emissive: 0.0 }],
    lightmap: Option.None })
let crystal = (faces: List<List<Corner>>): Scene.t => Scene.modelOf(crystalOf(faces))

// ---- What it came up through ----------------------------------------------------------------------------

// Each stands on the ground where a fir would, a fir's `size` its scale.
let stand: Model.t = crystalOf(cluster(3.0, 9.0, 1.7, 4.8, 0.46))
let shards: Model.t = crystalOf(cluster(71.0, 6.0, 0.42, 1.0, 0.11))

// A fir, long dead. It's climbing it.
let bark = c(0.075, 0.06, 0.06)
let top = v(0.5, 6.6, 0.2)
let trunkAt = (y: float): Vec3.t => Vec3.lerp(top, y / 6.6, v(0.0, 0.0, 0.0))
let twigs = List.range(15.0) |> List.map((k) =>
  let (y, a) = (1.7 + 0.32 * k, 2.4 * k) in
  let long = (1.9 - 0.11 * k) * (0.45 + 0.75 * noise(k + 5.0)) in
  Mannequins.limbOf(5.0, [(0.0, 0.055 - 0.002 * k), (0.6, 0.032), (1.0, 0.012)], trunkAt(y), trunkAt(y) |> Vec3.add(Rounds.out(long, 0.12 - 0.34 * long, a))))
let climbing = List.range(9.0) |> List.concatMap((k) =>
  let (y, a) = (0.5 + 0.42 * k, 2.4 * k + 0.8) in
  shaft(300.0 + 17.0 * k, trunkAt(y), Rounds.out(1.0, 0.55, a), (1.15 - 0.08 * k) * (0.6 + 0.6 * noise(k + 60.0)), 0.13 - 0.007 * k))
let tree: Model.t = Model.fromScene(Scene.group([Scene.group([Mannequins.limbOf(8.0, [(-0.06, 0.34), (0.05, 0.22), (0.5, 0.14), (1.0, 0.045)], v(0.0, 0.0, 0.0), top), ..twigs]) |> Scene.lit(bark), crystal(List.append(climbing, cluster(90.0, 6.0, 0.9, 1.7, 0.24)))]))

// Somebody's car, left with its doors shut.
let car: Model.t = Model.fromScene(Scene.group([
  Cars.sceneOf({ x: 0.0, y: -0.16, z: 0.0, yaw: 0.0, paint: 4.0 }),
  crystal(List.flatten([
    shaft(501.0, v(0.1, 0.5, 1.5), v(0.25, 1.0, 0.35), 2.3, 0.30), shaft(523.0, v(-0.35, 0.5, 1.7), v(-0.5, 1.0, 0.6), 1.3, 0.20), shaft(541.0, v(0.45, 0.5, 1.2), v(0.9, 1.0, 0.1), 1.1, 0.17),
    shaft(560.0, v(-0.2, 0.7, -0.5), v(-0.3, 1.0, -0.2), 2.1, 0.24), shaft(577.0, v(0.2, 0.7, -0.9), v(0.4, 1.0, -0.5), 1.4, 0.16),
    shaft(590.0, v(0.8, 0.0, -1.6), v(1.0, 0.7, -0.5), 1.2, 0.18), shaft(611.0, v(-0.9, 0.0, 0.3), v(-1.0, 0.9, 0.2), 0.9, 0.15), shaft(633.0, v(0.95, 0.0, 0.5), v(1.0, 0.6, 0.5), 0.8, 0.14)])),
]))

// Four drums, one on its side and one with a crystal up through its lid, and a notice.
let drumTall = 0.88
let drum: Scene.t = Rounds.turned(14.0, [(0.29, 0.0), (0.29, 0.28), (0.305, 0.30), (0.29, 0.32), (0.29, 0.56), (0.305, 0.58), (0.29, 0.60), (0.29, drumTall)])
let hazard = c(0.72, 0.50, 0.04)
let burst = v(0.35, 0.0, 0.45)
let drums = [drum |> Scene.translate(v(-0.45, -0.05, 0.1)), drum |> Scene.translate(v(-0.1, -0.05, -0.65)), drum |> Scene.translate(burst),
  drum |> Scene.rotateX(90deg) |> Scene.rotateY(40deg) |> Scene.translate(v(1.1, 0.24, -0.5))]
// Three blades round a dot, on a yellow plate, facing south from z.
let blades = (r: float, y: float, z: float): Scene.t =>
  let at = (d: float, a: float): Vec3.t => v(d * Math.sin(a), y + d * Math.cos(a), z) in
  Scene.group([0.0, 1.0, 2.0] |> List.map((k) =>
    let m = Math.pi + 2.0 * Math.pi * k / 3.0 in
    let arc = (d: float): List<Vec3.t> => List.range(5.0) |> List.map((i) => at(d, m + (i - 2.0) * Math.pi / 12.0)) in
    let ps = List.append(List.reverse(arc(r)), arc(0.30 * r)) in
    Cars.skin(false, [ps])))
let notice = v(-1.5, 0.0, -0.9)
let leaning = (s: Scene.t): Scene.t => s |> Scene.rotateZ(7deg) |> Scene.rotateY(-20deg) |> Scene.translate(notice)
let waste: Model.t = Model.fromScene(Scene.group([
  Scene.group(drums) |> Scene.lit(hazard),
  leaning(Scene.group([
    Kit.painted(grey(0.30), [Kit.box(0.0, -0.4, 0.0, 0.06, 1.95, 0.05)]), Kit.painted(hazard, [Kit.box(0.0, 1.10, -0.03, 0.52, 0.52, 0.015)]),
    blades(0.21, 1.36, -0.042) |> Scene.lit(grey(0.02)), Kit.painted(grey(0.02), [Kit.box(0.0, 1.335, -0.042, 0.05, 0.05, 0.004)])])),
  crystal(List.flatten([
    shaft(701.0, burst |> Vec3.add(v(0.0, 0.5, 0.0)), v(0.12, 1.0, 0.1), 1.9, 0.20), shaft(722.0, burst |> Vec3.add(v(0.05, 0.6, 0.0)), v(0.8, 1.0, 0.2), 1.0, 0.13),
    shaft(740.0, burst |> Vec3.add(v(-0.05, 0.6, 0.05)), v(-0.5, 1.0, 0.7), 0.9, 0.12), shaft(760.0, v(0.75, 0.0, 0.85), v(0.5, 1.0, 0.5), 0.9, 0.16), shaft(781.0, v(1.45, 0.0, -0.1), v(0.7, 1.0, 0.3), 0.6, 0.12), shaft(799.0, v(-0.8, 0.0, 0.7), v(-0.6, 1.0, 0.6), 0.7, 0.13)])),
]))

// ---- Where it grows -------------------------------------------------------------------------------------------

// A grove is seven firs: here a car, a dump of drums, and dead trees and stands by turns.
type Growth = | Car | Waste | Dead | Stand
let growthOf = (t: Island.Tree): Growth =>
  match Math.mod(t.id, 7.0) with
  | 0.0 => Car
  | 3.0 => Waste
  | k => if Math.mod(k, 2.0) == 1.0 then Dead else Stand
let ofGrowth = (g: Growth, trees: List<Island.Tree>): List<Island.Tree> => trees |> List.filter((t) => growthOf(t) == g)
// Cars and drums are the size they are.
let scaleOf = (t: Island.Tree): float => match growthOf(t) with | Car => 1.0 | Waste => 1.0 | _ => t.size
let put = (m: Model.t, trees: List<Island.Tree>): Scene.t => Scene.modelOf(m) |> Scene.instanced(trees |> List.map((t) =>
  let s = scaleOf(t) in Instance.trs(v(t.x, t.y + Island.lift - 0.05, t.z), Angle.radians(t.yaw), s, s, s)))
let shardAt = (r: Island.Rock): Instance.t =>
  let s = Math.max(r.sx, r.sz) in Instance.trs(v(r.x, r.y + Island.lift - 0.05 * s, r.z), Angle.radians(r.yaw), s, 0.9 * s, s)
let scene = (props: Island.Props): Scene.t =>
  let all = List.append(props.far, props.near) in
  Scene.group([
    put(stand, all |> ofGrowth(Stand)), put(tree, all |> ofGrowth(Dead)),
    put(car, all |> ofGrowth(Car)), put(waste, all |> ofGrowth(Waste)),
    Scene.modelOf(shards) |> Scene.instanced(props.rocks |> List.map(shardAt)),
  ])
// The glow on the cars and drums, from either side; as on the ground, a little of it by day (`lamps` 0).
let lightsOf = (lamps: float, props: Island.Props): List<(Vec3.t, Light.t)> => props.near |> List.filter((t) => growthOf(t) == Car || growthOf(t) == Waste) |> List.concatMap((t) =>
  [-1.0, 1.0] |> List.map((s) =>
    let at = v(t.x + 2.2 * s * Math.sin(t.yaw + 0.6), t.y + Island.lift + 1.5, t.z + 2.2 * s * Math.cos(t.yaw + 0.6)) in
    (at, Light.point(at, c(0.50, 0.92, 0.24), 0.9 * Math.lerp(1.0, lamps, 0.3), 7.0) |> Light.baked)))
// What you'd walk into, sunk as deep as it's tall: the car and the shafts that come out low beside it, the drums and the notice, each one's roots.
let sunk = (x: float, z: float, w: float, h: float, d: float): Parks.Turned => Kit.box(x, 0.0 - h, z, w, 2.0 * h, d)
let solidOf = (t: Island.Tree): List<Parks.Turned> =>
  let s = scaleOf(t) in match growthOf(t) with
  | Car => [sunk(0.0, 0.0, 1.9, 1.5, 4.9), sunk(1.25, -1.82, 0.9, 0.8, 0.6), sunk(1.2, 0.65, 0.6, 0.5, 0.5), sunk(-1.2, 0.37, 0.6, 0.7, 0.4)]
  | Waste => [sunk(0.4, 0.05, 2.3, 1.0, 2.1), sunk(Vec3.x(notice), Vec3.z(notice), 0.6, 1.6, 0.3)]
  | Dead => [sunk(0.0, 0.0, 1.1 * s, 3.0 * s, 1.1 * s)]
  | Stand => [sunk(0.0, 0.0, 3.2 * s, 3.0 * s, 3.2 * s)]
let bodies = (solid: Island.Solid) => List.append(
  solid.rocks |> List.map((r) => let s = Math.max(r.sx, r.sz) in
    Physics.fixed(Physics.tag($"island-shards-{r.id}"), Physics.box(0.7 * s, 1.4 * s, 0.7 * s)) |> Physics.at(v(r.x, r.y + Island.lift, r.z))),
  solid.trees |> List.concatMap((t) => Site.bodiesOf({ name: $"island-growth-{t.id}", x: t.x, y: t.y + Island.lift, z: t.z, yaw: t.yaw * 180.0 / Math.pi }, solidOf(t))))

// J's first stop there: the grove by the town, as its ground's height and (x, z, yaw, pitch).
let groveView = (0.4, (-157.0, 54.6, -2.41, 0.05))

// ---- What's in the air ------------------------------------------------------------------------------------------

// Sparks round you wherever you are: a tile of them in each of three layers,
// repeated twice each way about you, and only the layers drift.
let tile = { wide: 16.0, tall: 5.0 }
let mote: Model.t = Model.fromScene(Rounds.ballOf(4.0, 3.0) |> Scene.emissive(c(0.76, 1.0, 0.42)))
// The first of the two tiles of `span` that hold all within half of one of `at`.
let firstTile = (at: float, span: float): float => Math.floor(at / span - 0.5)
let layerOf = (layer: float): Scene.t =>
  let twice = [0.0, 1.0] in
  Scene.modelOf(mote) |> Scene.instanced(List.range(20.0) |> List.concatMap((n) =>
    let q = (e: float) => noise(100.0 * layer + 11.0 * n + e) in
    let s = 0.018 + 0.030 * q(5.0) * q(5.0) in
    twice |> List.concatMap((a) => twice |> List.concatMap((b) => twice |> List.map((d) =>
      Instance.trs(v(tile.wide * (a + q(1.0)), tile.tall * (b + q(2.0)), tile.wide * (d + q(3.0))), 0deg, s, s, s))))))
let motes = (eye: Vec3.t, tts: float): Scene.t =>
  let corner = v(tile.wide * firstTile(Vec3.x(eye), tile.wide), tile.tall * firstTile(Vec3.y(eye), tile.tall), tile.wide * firstTile(Vec3.z(eye), tile.wide)) in
  Scene.group([0.0, 1.0, 2.0] |> List.map((n) =>
    Scene.memo($"island-sparks-{n}", n, layerOf)
      |> Scene.translate(corner |> Vec3.add(v(1.2 * Math.sin(0.21 * tts + 2.0 * n), 0.8 * Math.sin(0.34 * tts + 2.6 * n), 1.2 * Math.cos(0.17 * tts + 1.3 * n))))))
