// The gas station: one bright canopy over four pumps, a lit shop with no one
// in it, a price sign that is all noughts, and the marker you stop for.
//
// Built once in its own space (x east, z north, its middle at the origin,
// its front to the south) and drawn where its `Placement` puts it. All of
// what stands still is one static model (`Model.fromScene`): a draw per
// texture. What blends (stains, glass) and the turning marker draw apart.
// Its lights burn day and night. gasStation.mjs makes the gas-*.png.

let v = Vec3.make
let c = Color.rgb
let grey = (k: float) => c(k, k * 0.98, k * 1.04)
let noise = Building.noise
// The plot, m: everything solid stands inside it.
let size = { w: 32.0, d: 25.0 }

// ---- Pieces ----------------------------------------------------------------------

// A box standing on `y`, centred on (x, z).
type Slab = { x: float, y: float, z: float, w: float, h: float, d: float }
let box = (x: float, y: float, z: float, w: float, h: float, d: float): Slab => { x: x, y: y, z: z, w: w, h: h, d: d }
let instanceOf = (b: Slab): Instance.t => Instance.at(v(b.x, b.y + b.h / 2.0, b.z)) |> Instance.scaleXYZ(b.w, b.h, b.d)
let shift = (x: float, y: float, z: float, b: Slab): Slab => { b with x: b.x + x, y: b.y + y, z: b.z + z }
let painted = (tint: Color.t, bs: List<Slab>): Scene.t => Scene.cube() |> Scene.lit(tint) |> Scene.instanced(bs |> List.map(instanceOf))
let glowing = (tint: Color.t, bs: List<Slab>): Scene.t => Scene.cube() |> Scene.emissive(tint) |> Scene.instanced(bs |> List.map(instanceOf))
let skinned = (tex: Asset.Texture, tile: float, tint: Color.t, bs: List<Slab>): Scene.t =>
  Scene.cube() |> Scene.litWorldTexture(tex, tile) |> Scene.instanced(bs |> List.map((b) => instanceOf(b) |> Instance.tint(tint)))
let steelTexture = Asset.texture("gas-steel.png")
let concreteTexture = Asset.texture("gas-concrete.png")
let steel = (tint: Color.t, bs: List<Slab>): Scene.t => skinned(steelTexture, 3.0, tint, bs)
let concrete = (tint: Color.t, bs: List<Slab>): Scene.t => skinned(concreteTexture, 5.0, tint, bs)
let clad = (f: Finishes.Finish, tint: Color.t, bs: List<Slab>): Scene.t => skinned(f.texture, f.tile, tint, bs)
// A lit picture `w` × `h` about (x, y, z), facing south.
let picture = (tex: Asset.Texture, x: float, y: float, z: float, w: float, h: float): Scene.t =>
  Scene.quad() |> Scene.scaleXYZ(w, h, 1.0) |> Scene.rotateY(180deg) |> Scene.emissiveTexture(tex) |> Scene.translate(v(x, y, z))
// Stains `w` × `d` on the ground, and `w` × `h` hanging from `y` down a south face.
let stains = (tex: Asset.Texture, is: List<Instance.t>): Scene.t => Scene.quad() |> Scene.multiply(tex) |> Scene.instanced(is)
let laid = (x: float, y: float, z: float, w: float, d: float, yaw: float): Instance.t =>
  Instance.at(v(x, y, z)) |> Instance.scaleXYZ(w, d, 1.0) |> Instance.rotateX(-90deg) |> Instance.rotateY(Angle.radians(yaw))
let hung = (x: float, y: float, z: float, w: float, h: float): Instance.t =>
  Instance.at(v(x, y - h / 2.0, z)) |> Instance.scaleXYZ(w, h, 1.0) |> Instance.rotateY(180deg)

let red = c(0.42, 0.035, 0.03)
let yellow = c(0.42, 0.31, 0.04)
let cream = c(0.60, 0.58, 0.54)
let black = grey(0.02)

// ---- Where things stand -------------------------------------------------------------

// The apron's top, m over the ground, and the kerbed islands' over it.
let apron = 0.02
let kerb = 0.17
let forecourt = -4.0 // the canopy's middle, z
let shopFront = 3.0 // the glass, z
let columns = [-5.0, 5.0]
let pumpSpots: List<(float, float)> = columns |> List.concatMap((x) => [-1.9, 1.9] |> List.map((z) => (x, forecourt + z)))
let bollardSpots: List<(float, float)> = columns |> List.concatMap((x) => [-3.2, 3.2] |> List.map((z) => (x, forecourt + z)))
let islands = columns |> List.map((x) => box(x, 0.0, forecourt, 1.3, kerb, 7.0))
let posts = columns |> List.map((x) => box(x, 0.0, forecourt, 0.34, 5.1, 0.34))
let pumpCase = box(0.0, 0.0, 0.0, 0.80, 1.92, 0.50)
let bollards = bollardSpots |> List.map((e) => let (x, z) = e in box(x, 0.1, z, 0.13, 1.05, 0.13))
let bins = [box(-5.0, kerb, forecourt - 0.75, 0.42, 0.8, 0.42), box(5.0, kerb, forecourt + 0.75, 0.42, 0.8, 0.42)]
let iceChest = box(-5.8, apron, shopFront - 0.65, 1.9, 1.75, 0.8)
let shop = box(0.0, 0.0, shopFront + 4.0, 15.0, 4.1, 8.3)
let signAt = { x: -14.0, z: -9.0 }
let signFoot = box(signAt.x, 0.0, signAt.z, 3.2, 0.4, 1.4)
let signPosts = [-0.8, 0.8] |> List.map((dx) => box(signAt.x + dx, 0.0, signAt.z, 0.22, 4.0, 0.22))

// What you'd bump into. The shop is shut: one box, glass and all.
let solids: List<Slab> = List.flatten([
  [shop, iceChest, signFoot], signPosts, posts, islands, bollards, bins,
  pumpSpots |> List.map((e) => let (x, z) = e in pumpCase |> shift(x, kerb, z)),
])

// ---- The merged model ------------------------------------------------------------------

// A pump, on its own base, its faces to the south and north.
let pump: Scene.t =
  let faces = (y: float, w: float, h: float, out: float) => [-1.0, 1.0] |> List.map((s) => box(0.0, y, s * out, w, h, 0.02)) in
  // The hose loops down from the crown and back up to its hook.
  let hose = (s: float, i: float) =>
    let t = i / 9.0 in
    let sag = Math.sin(Math.pi * t) in
    v(s * (0.42 + 0.34 * sag), 1.75 - t - 0.62 * sag, -0.1 - 0.12 * t) in
  Scene.group([
    steel(cream, [box(0.0, 0.15, 0.0, 0.72, 1.35, 0.44)]),
    steel(red, [box(0.0, 1.5, 0.0, 0.80, 0.42, 0.50), box(0.0, 0.0, 0.0, 0.78, 0.2, 0.50)]),
    painted(black, List.append([-0.42, 0.42] |> List.map((x) => box(x, 0.7, -0.08, 0.13, 0.42, 0.18)), faces(1.02, 0.56, 0.40, 0.225))),
    glowing(c(0.42, 0.62, 0.50), faces(1.22, 0.40, 0.13, 0.232)),
    painted(yellow, [-0.18, 0.0, 0.18] |> List.concatMap((x) => faces(1.08, 0.1, 0.08, 0.232) |> List.map((b) => b |> shift(x, 0.0, 0.0)))),
    Scene.cube() |> Scene.lit(black) |> Scene.instanced([-1.0, 1.0] |> List.concatMap((s) => List.range(9.0) |> List.map((i) =>
      Parks.instanceOf(Parks.beam(hose(s, i), hose(s, i + 1.0), 0.035, 0.035))))),
  ])

// The slab reaches `sink` below the ground, so on a slope nothing floats.
let ground = (sink: float): Scene.t => Scene.group([
  concrete(grey(0.20), [box(0.0, 0.0 - sink - 0.1, 0.0, size.w, sink + 0.1 + 0.005, size.d)]),
  // Its slabs, and the walk along the shop.
  concrete(grey(0.34), List.range(7.0) |> List.concatMap((i) => List.range(4.0) |> List.map((j) =>
    box(-13.5 + 4.5 * i, 0.0, -10.4 + 4.0 * j, 4.45, apron, 3.95)))),
  concrete(grey(0.50), List.append(islands, [box(0.0, 0.0, shopFront - 0.9, 16.0, 0.13, 1.7), signFoot])),
  painted(yellow, columns |> List.map((x) => box(x, 0.0, forecourt - 3.52, 1.32, 0.12, 0.05))),
])

// The canopy: a ribbed fascia with a red band, a soffit of panels, and
// eight lights set into it, one of them dead.
let lamps: List<(float, float)> = List.range(4.0) |> List.concatMap((k) => [-2.0, 2.0] |> List.map((z) => (-6.65 + 4.43 * k, forecourt + z)))
let deadLamp = 4.0
let canopy: Scene.t =
  let rim = (y: float, h: float, out: float) => List.append(
    [-1.0, 1.0] |> List.map((s) => box(s * (9.5 + out), y, forecourt, 0.12, h, 10.0 + 2.0 * out)),
    [-1.0, 1.0] |> List.map((s) => box(0.0, y, forecourt + s * (5.0 + out), 19.0 + 2.0 * out, h, 0.12))) in
  Scene.group([
    clad(Finishes.fascia, c(0.60, 0.59, 0.56), rim(5.0, 0.95, 0.0)),
    painted(red, rim(5.28, 0.36, 0.05)),
    painted(c(0.66, 0.65, 0.61), [box(0.0, 5.08, forecourt, 18.9, 0.1, 9.9)]),
    clad(Finishes.roofing, grey(0.3), [box(0.0, 5.7, forecourt, 18.9, 0.05, 9.9)]),
    painted(grey(0.22), List.append(
      List.range(9.0) |> List.map((k) => box(-7.6 + 1.9 * k, 5.07, forecourt, 0.025, 0.02, 9.9)),
      List.range(4.0) |> List.map((k) => box(0.0, 5.07, forecourt - 3.0 + 2.0 * k, 18.9, 0.02, 0.025)))),
    painted(grey(0.45), lamps |> List.map((e) => let (x, z) = e in box(x, 5.03, z, 1.25, 0.08, 1.25))),
    glowing(c(1.0, 0.99, 0.93), lamps |> List.indexedMap((k, e) => (k, e)) |> List.filter((p) => let (k, _) = p in k != deadLamp)
      |> List.map((p) => let (_, e) = p in let (x, z) = e in box(x, 5.01, z, 1.05, 0.05, 1.05))),
    steel(c(0.62, 0.60, 0.56), posts),
  ])

// The shop: lit, stocked, no one at the till.
let shopScene: Scene.t =
  let back = shopFront + 8.0 in
  let middle = shopFront + 4.0 in
  let shelves = [-3.6, 3.2] |> List.concatMap((x) => [0.1, 0.55, 1.0] |> List.map((y) => (x, y))) in
  Scene.group([
    clad(Finishes.splitface, c(0.42, 0.38, 0.32), [box(0.0, 0.0, shopFront, 15.0, 0.55, 0.25), box(-7.4, 0.0, middle, 0.25, 3.2, 8.0), box(7.4, 0.0, middle, 0.25, 3.2, 8.0)]),
    clad(Finishes.stucco, c(0.52, 0.5, 0.44), [box(0.0, 0.0, back, 15.0, 3.2, 0.2)]),
    clad(Finishes.tiles, c(0.5, 0.5, 0.46), [box(0.0, 0.0, middle, 14.8, 0.03, 8.0)]),
    clad(Finishes.fascia, c(0.58, 0.56, 0.52), [box(0.0, 3.05, middle - 0.2, 15.6, 1.05, 8.8)]),
    painted(c(0.6, 0.6, 0.55), [box(0.0, 3.0, middle, 14.8, 0.06, 7.8)]),
    picture(Asset.texture("gas-mart.png"), 0.0, 3.6, shopFront - 0.63, 7.2, 0.9),
    picture(Asset.texture("gas-shelves.png"), 0.0, 1.35, back - 0.4, 14.4, 2.5),
    steel(grey(0.32), [box(0.0, 2.2, shopFront, 14.8, 0.06, 0.1), ..List.range(9.0) |> List.map((k) => box(-7.3 + 1.825 * k, 0.0, shopFront, 0.07, 3.05, 0.1))]),
    glowing(c(0.95, 0.98, 0.90), List.range(4.0) |> List.concatMap((k) => [2.0, 5.4] |> List.map((z) => box(-5.4 + 3.6 * k, 2.96, shopFront + z, 0.28, 0.05, 2.4)))),
    painted(grey(0.42), shelves |> List.map((e) => let (x, y) = e in box(x, y - 0.05, middle + 0.2, 5.0, 0.05, 0.8))),
    // What's on them: a tin in every place but a few.
    Scene.cube() |> Scene.lit(c(1.0, 1.0, 1.0)) |> Scene.instanced(shelves |> List.indexedMap((s, e) => (s, e)) |> List.concatMap((p) =>
      let (s, e) = p in
      let (x, y) = e in
      List.range(20.0) |> List.filter((k) => noise(71.0 + 40.0 * s + k) < 0.9) |> List.map((k) =>
        instanceOf(box(x - 2.3 + 0.243 * k, y, middle - 0.05, 0.19, 0.30, 0.2)) |> Instance.tint(if y == 0.55 then c(0.42, 0.30, 0.06) else c(0.36, 0.05, 0.04))))),
    painted(c(0.20, 0.12, 0.07), [box(5.6, 0.0, shopFront + 1.7, 2.6, 1.0, 0.7)]),
    painted(grey(0.05), [box(5.2, 1.0, shopFront + 1.7, 0.4, 0.32, 0.4)]),
    steel(c(0.55, 0.56, 0.58), [iceChest]),
    painted(c(0.04, 0.12, 0.30), [box(iceChest.x, 1.25, iceChest.z - 0.41, 1.7, 0.4, 0.02)]),
    painted(black, [box(iceChest.x, 0.1, iceChest.z - 0.405, 0.02, 1.05, 0.01)]),
  ])

let signScene: Scene.t = Scene.group([
  steel(grey(0.35), signPosts),
  steel(grey(0.22), [box(signAt.x, 3.9, signAt.z, 3.5, 4.2, 0.4)]),
  steel(red, [box(signAt.x, 8.1, signAt.z, 4.0, 2.2, 0.5)]),
  picture(Asset.texture("gas-price.png"), signAt.x, 6.02, signAt.z - 0.21, 3.2, 4.0),
  picture(Asset.texture("gas-sign.png"), signAt.x, 9.2, signAt.z - 0.26, 3.75, 1.9),
])

let modelFor = (sink: float): Model.t => Model.fromScene(Scene.group([
  ground(sink), canopy, shopScene, signScene,
  painted(yellow, bollards), steel(c(0.05, 0.09, 0.2), bins),
  Scene.group(pumpSpots |> List.map((e) => let (x, z) = e in pump |> Scene.translate(v(x, kerb, z)))),
]))

// ---- What draws apart ---------------------------------------------------------------------

// Oil where cars stood, dark where things meet the ground, and runs off the
// canopy; each lies a hair over the last. Then the shop's glass.
let marks: Scene.t = Scene.group([
  stains(Asset.texture("gas-oil.png"), List.range(12.0) |> List.map((k) =>
    let s = 0.9 + 1.7 * noise(300.0 + k) in
    laid([-7.3, -2.8, 2.8, 7.3] |> List.nth(Math.mod(k, 4.0)) |> Option.defaultValue(0.0), apron + 0.004 + 0.0005 * k, forecourt - 4.0 + 8.0 * noise(400.0 + k), s, s, k))),
  stains(Asset.texture("gas-shade.png"), List.append(
    [laid(0.0, 0.135, shopFront - 0.4, 17.0, 1.4, 0.0), laid(iceChest.x, 0.137, iceChest.z - 0.1, 2.7, 1.6, 0.0)],
    pumpSpots |> List.map((e) => let (x, z) = e in laid(x, kerb + 0.012, z, 1.3, 1.2, 0.0)))),
  stains(Asset.texture("gas-drip.png"), [-4.7, 4.7] |> List.map((x) => hung(x, 5.95, forecourt - 5.115, 9.4, 0.8))),
  Scene.quad() |> Scene.scaleXYZ(14.8, 2.5, 1.0) |> Scene.rotateY(180deg) |> Scene.reflection(c(0.9, 0.9, 1.0), 0.05) |> Scene.translate(v(0.0, 1.8, shopFront - 0.07)),
])

// The marker: a diamond, turning and bobbing under the canopy.
let markerAt = { y: 1.7, z: forecourt - 1.0 }
let marker: Model.t =
  let ring = [v(0.42, 0.0, 0.0), v(0.0, 0.0, -0.42), v(-0.42, 0.0, 0.0), v(0.0, 0.0, 0.42)] in
  let corner = (k: float) => List.nth(Math.mod(k, 4.0), ring) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  let faces = List.range(4.0) |> List.concatMap((k) => [(corner(k), corner(k + 1.0), v(0.0, 0.75, 0.0)), (corner(k + 1.0), corner(k), v(0.0, -0.75, 0.0))]) in
  let numbers = (p: Vec3.t) => [Vec3.x(p), Vec3.y(p), Vec3.z(p)] in
  Model.static({
    positions: Bytes.fromF32le(faces |> List.concatMap((f) => let (a, b, t) = f in List.concatMap(numbers, [a, b, t]))),
    normals: Bytes.fromF32le(faces |> List.concatMap((f) => let (a, b, t) = f in
      let n = numbers(Vec3.normalize(Vec3.cross(b |> Vec3.sub(a), t |> Vec3.sub(a)))) in List.flatten([n, n, n]))),
    uvs: Bytes.fromF32le(List.range(48.0) |> List.map((_) => 0.5)), uvs2: Bytes.fromF32le([]),
    triangles: Bytes.fromU32le(List.range(24.0)),
    groups: [{ first: 0.0, count: 8.0, unlit: false, emissive: 0.75, texture: Option.Some(Texture.fromPixels({
      width: 1.0, height: 1.0, format: Texture.Rgba8, colorSpace: Texture.Srgb, pixels: Bytes.fromU8([90.0, 240.0, 255.0, 255.0]) })) }],
    lightmap: Option.None })
let markerScene = (tts: float): Scene.t =>
  Scene.modelOf(marker) |> Scene.rotateY(Angle.radians(tts * 0.9)) |> Scene.translate(v(0.0, markerAt.y + 0.12 * Math.sin(tts * 1.4), markerAt.z))

// ---- Placements ------------------------------------------------------------------------------

// Its middle at (x, y, z), turned `yaw` degrees about y (as `Scene.rotateY`),
// its slab `sink` into the ground.
type Placement = { name: string, x: float, y: float, z: float, yaw: float, sink: float }
// The park town's (R), east of the block, its front to the town.
let townStation: Placement = { name: "gas-east", x: 80.0, y: Exterior.street, z: -12.0, yaw: 90.0, sink: 0.0 }
// The island's (islandLayout.fun), lifted as island.fun lifts the terrain.
let islandStation: Placement = { IslandLayout.station with y: IslandLayout.station.y + Island.lift }
let all = [townStation, islandStation]
let models: Map<string, Model.t> = Map.fromList(all |> List.map((p) => (p.name, modelFor(p.sink))))

let toWorld = (p: Placement, at: Vec3.t): Vec3.t =>
  let (x, z) = Block.turn(p.yaw, Vec3.x(at), Vec3.z(at)) in v(x + p.x, Vec3.y(at) + p.y, z + p.z)
// How far (x, z) is from `p`'s plot (0 on it).
let fromPlot = (p: Placement, x: float, z: float): float =>
  let (lx, lz) = Block.turn(0.0 - p.yaw, x - p.x, z - p.z) in
  Block.fromFootprint(Layout.rect(0.0 - size.w / 2.0, 0.0 - size.d / 2.0, size.w / 2.0, size.d / 2.0), v(lx, 0.0, lz))
let placed = (p: Placement, s: Scene.t): Scene.t => s |> Scene.rotateY(Angle.degrees(p.yaw)) |> Scene.translate(v(p.x, p.y, p.z))
let stillScene = (p: Placement): Scene.t =>
  Scene.group([Map.get(p.name, models) |> Option.map(Scene.modelOf) |> Option.defaultValue(Scene.group([])), marks]) |> placed(p)
// Those within `reach` (the far clip) of the eye.
let scenesAt = (ps: List<Placement>, eye: Vec3.t, reach: float, tts: float): Scene.t =>
  Scene.group(ps |> List.filter((p) => fromPlot(p, Vec3.x(eye), Vec3.z(eye)) < reach)
    |> List.concatMap((p) => [Scene.memo(p.name, p, stillScene), markerScene(tts) |> placed(p)]))

// Two under the canopy, one in the shop, one before the sign that also
// catches the canopy's front.
type Lamp = { x: float, y: float, z: float, r: float, g: float, b: float, intensity: float, range: float }
let lights: List<Lamp> = [
  { x: -4.0, y: 4.4, z: forecourt - 1.0, r: 1.0, g: 0.98, b: 0.9, intensity: 1.5, range: 17.0 },
  { x: 4.0, y: 4.4, z: forecourt - 1.0, r: 1.0, g: 0.98, b: 0.9, intensity: 1.5, range: 17.0 },
  { x: 0.0, y: 2.6, z: shopFront + 3.0, r: 0.95, g: 1.0, b: 0.85, intensity: 1.0, range: 9.0 },
  { x: signAt.x, y: 7.0, z: signAt.z - 3.0, r: 1.0, g: 0.62, b: 0.45, intensity: 0.8, range: 20.0 },
]
let lightsOf = (lamps: float, ps: List<Placement>): List<(Vec3.t, Light.t)> => ps |> List.concatMap((p) => lights |> List.map((l) =>
  let at = toWorld(p, v(l.x, l.y, l.z)) in (at, Light.point(at, c(l.r, l.g, l.b), l.intensity * lamps, l.range) |> Light.baked)))

let bodiesOf = (p: Placement): List<Physics.body> => solids |> List.indexedMap((k, b) =>
  Physics.fixed(Physics.tag($"{p.name}/{k}"), Physics.box(b.w, b.h, b.d))
    |> Physics.rotateY(Angle.degrees(p.yaw)) |> Physics.at(toWorld(p, v(b.x, b.y + b.h / 2.0, b.z))))
// Solid only within this of the player.
let solidReach = 20.0
let bodiesNear = (ps: List<Placement>, at: Input.point3): List<Physics.body> =>
  ps |> List.filter((p) => fromPlot(p, at.x, at.z) < solidReach) |> List.map((p) => Physics.memo(p.name, p, bodiesOf))

// The view of `p` from the road (game.fun, J): (x, z, yaw, pitch).
let viewOf = (p: Placement): (float, float, float, float) =>
  let w = toWorld(p, v(1.0, 0.0, -25.0)) in (Vec3.x(w), Vec3.z(w), p.yaw * Math.pi / 180.0 - 0.16, 0.06)
