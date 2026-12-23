// A war memorial, kept up. Its statue has gone but for the boots, and a
// diamond (gem.fun) turns where it stood.
//
// One site (kit.fun): all that stands still is one model.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let size: Kit.Plot = { w: 34.0, d: 34.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.memorial)
let south = Math.pi

// ---- The monument ---------------------------------------------------------------------------

let disc: Scene.t = Rounds.turned(40.0, [(0.5, -0.5), (0.5, 0.5)])
let round = (r: float, y0: float, y1: float): Parks.Turned => Kit.box(0.0, y0, 0.0, 2.0 * r, y1 - y0, 2.0 * r)
let paved = 12.6
// The way in, down the plot's front slope with it.
let path = [Kit.box(0.0, 0.0, (Kit.verge - size.d / 2.0 - 11.0) / 2.0, 3.6, apron + 0.03, size.d / 2.0 - Kit.verge - 11.0), Kit.shift(0.0, 0.03, 0.0, Kit.frontRamp(size, 3.6))]
let rise = 0.16
let steps = [(4.4, 0.0), (3.7, 1.0), (3.0, 2.0)] |> List.map((e) => let (r, k) = e in { r: r, y0: k * rise, y1: (k + 1.0) * rise })
let foot = 3.0 * rise
let plinth = [Kit.box(0.0, foot, 0.0, 2.5, 0.34, 2.5), Kit.box(0.0, foot + 0.34, 0.0, 2.2, 0.12, 2.2), Kit.box(0.0, foot + 0.46, 0.0, 1.9, 1.9, 1.9), Kit.box(0.0, foot + 2.36, 0.0, 2.1, 0.10, 2.1), Kit.box(0.0, foot + 2.46, 0.0, 2.3, 0.16, 2.3)]
let top = foot + 2.62
let marble = c(0.66, 0.65, 0.62)
let bronze = c(0.20, 0.17, 0.11)
// All that is left of whoever it was, green, and torn off at the shin: a sole,
// a foot skinned over (z, width, height), and a leg over (y, radius, z).
let sections = [(-0.54, 0.16, 0.09), (-0.50, 0.29, 0.17), (-0.38, 0.37, 0.22), (-0.20, 0.36, 0.25), (-0.04, 0.32, 0.33), (0.14, 0.31, 0.42), (0.32, 0.30, 0.38), (0.38, 0.20, 0.26)]
let skinOf = (wider: float, y: float, h: (float) => float): Scene.t => Cars.loft(sections |> List.map((e) => let (z, w, high) = e in
  Rounds.ring(12.0, (a, b) => v(a * w * wider, y + (b + 0.5) * h(high), z))))
let leg = [(0.26, 0.17, 0.15), (0.42, 0.145, 0.17), (0.50, 0.165, 0.17), (0.70, 0.19, 0.17), (0.92, 0.21, 0.16)]
let boot: Scene.t = Scene.group([
  skinOf(1.0, 0.06, (h) => h), skinOf(1.12, 0.0, (_) => 0.09),
  Cars.loft(leg |> List.map((e) => let (y, r, z) = e in Rounds.ring(12.0, (a, b) =>
    v(2.0 * r * a, y + (if y > 0.9 then 0.34 * (noise(40.0 * a + 9.0 * b) - 0.5) else 0.0), z - 2.0 * r * b)))),
])
let bootTop = top + 0.92 + 0.17
let boots = [(-0.40, -0.12, 0.38, 1.0), (0.42, -0.36, -0.26, 0.86)] |> List.map((e) => let (x, z, yaw, tall) = e in
  { Kit.box(x, top - tall / 2.0, z, 1.0, tall, 1.0) with yaw: yaw })
// What it says on each side, in a hand nobody has.
let plaques = Rounds.facing(Rounds.around(4.0), 0.0, 0.0, 0.96, foot + 0.86, foot + 1.96, 1.36, 0.05)
let written = Rounds.around(4.0) |> List.indexedMap((q, a) => List.range(5.0) |> List.concatMap((line) =>
  Kit.letters(61.0 * q + 13.0 * line, if line == 4.0 then 4.0 else 7.0, 0.105, 0.012) |> List.map((b) =>
    Rounds.set(a, 0.99, Kit.shift(0.0, foot + 1.76 - 0.18 * line, 0.0, b))))) |> List.flatten
// Wreaths leaning on the front of it, still fresh.
let wreaths = [(-0.62, 0.30), (0.66, 0.26)]
let onWreath = (x: float, r: float, a: float, w: float, d: float, off: float): Parks.Turned =>
  let y = r * (1.0 + Math.cos(a)) + 0.07 in Kit.box(x + r * Math.sin(a), foot + y - w / 2.0, 0.55 * y - 1.50 - off, w, w, d)
let leaves = wreaths |> List.indexedMap((i, e) => let (x, r) = e in Rounds.around(18.0) |> List.map((a) =>
  { onWreath(x, r, a, 0.13 + 0.05 * noise(90.0 * i + 7.0 * a), 0.10, 0.0) with yaw: 3.0 * a })) |> List.flatten
let poppies = wreaths |> List.indexedMap((i, e) => let (x, r) = e in Rounds.around(6.0) |> List.map((a) => onWreath(x, r, a + i, 0.08, 0.05, 0.07))) |> List.flatten

// ---- The square round it ------------------------------------------------------------------------

// Benches, all but one with their backs to it.
let benches = [0.0, 0.5 * Math.pi, 1.5 * Math.pi] |> List.concatMap((a) => [a - 0.24, a + 0.24]) |> List.indexedMap((k, a) => (a, if k == 3.0 then Math.pi else 0.0))
let benchAt = (e: (float, float), bs: List<Parks.Turned>): List<Parks.Turned> => let (a, turn) = e in
  bs |> List.map((b) => Rounds.set(a, 9.0, Rounds.set(turn, 0.0, b)))
let slats = List.append([-0.18, -0.06, 0.06, 0.18] |> List.map((z) => Kit.box(0.0, 0.42, z, 1.7, 0.035, 0.10)), [0.62, 0.76] |> List.map((y) => Kit.box(0.0, y, -0.25, 1.7, 0.10, 0.03)))
let irons = [-0.7, 0.7] |> List.concatMap((x) => [Kit.box(x, 0.0, 0.18, 0.06, 0.42, 0.06), Kit.box(x, 0.0, -0.22, 0.06, 0.90, 0.05), Kit.box(x, 0.38, 0.0, 0.05, 0.04, 0.44), Kit.box(x, 0.62, 0.0, 0.05, 0.035, 0.46)])
let lampR = 11.0
let lamps = [0.25, 0.75, 1.25, 1.75] |> List.map((t) => Rounds.out(lampR, 0.0, t * Math.pi))
let round4 = (y: float, w: float, h: float): List<Parks.Turned> => lamps |> List.map((p) => Kit.box(Vec3.x(p), y, Vec3.z(p), w, h, w))
let post: Scene.t = Rounds.turned(12.0, [(0.5, -0.5), (0.5, 0.5)])
let globes = round4(3.42, 0.50, 0.50)
// Flags at half mast, plain ones, and no wind.
let poles = [-2.4, 0.0, 2.4]
let poleZ = 11.4
let flags = poles |> List.concatMap((x) =>
  let fold = (k: float): Vec3.t => v(x + 0.05 + 0.12 * k, 0.0, poleZ + (if Math.mod(k, 2.0) == 0.0 then 0.0 else 0.09)) in
  List.range(5.0) |> List.map((k) => let (p, q) = (fold(k), fold(k + 1.0)) in let m = Vec3.lerp(q, 0.5, p) in
    let (y1, long) = (5.0 - 0.15 * k - 0.03 * k * k, 1.45 + 0.10 * k) in
    Parks.turned(Vec3.x(m), Vec3.z(m), y1 - long, y1, 0.155, 0.02, 0.0 - Math.atan2(Vec3.z(q) - Vec3.z(p), Vec3.x(q) - Vec3.x(p)))))
// A clipped hedge round all of it, open to the south.
let hedgeR = 14.2
let hedge = Rounds.facing(Rounds.around(44.0) |> List.filter((a) => Math.abs(a - south) > 0.2), 0.0, 0.0, hedgeR, 0.0, 1.0, 2.08, 0.8)
let trees = [-14.2, 14.2] |> List.concatMap((x) => [-14.2, 14.2] |> List.map((z) => (x, z)))
let crowns = trees |> List.map((e) => let (x, z) = e in Kit.box(x, 1.5, z, 2.7, 2.6, 2.7))
let trunks = trees |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.22, 1.7, 0.22))

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.covered(disc, Finishes.paving.texture, Finishes.paving.tile, c(0.52, 0.50, 0.46), [round(paved, 0.0, apron + 0.03)]),
  Kit.clad(Finishes.paving, c(0.52, 0.50, 0.46), path),
  Kit.covered(disc, Kit.paintTexture, 3.0, marble, steps |> List.map((s) => round(s.r, s.y0, s.y1))),
  Kit.skinned(Kit.paintTexture, 3.0, marble, plinth),
  Kit.steel(bronze, plaques),
  Kit.covered(boot, Kit.paintTexture, 1.4, c(0.42, 0.66, 0.56), boots),
  Kit.painted(c(0.62, 0.52, 0.30), written),
  Rounds.balls(c(0.10, 0.22, 0.09), leaves),
  Kit.painted(c(0.60, 0.05, 0.05), poppies),
  Kit.steel(c(0.40, 0.27, 0.16), benches |> List.concatMap((e) => benchAt(e, slats))),
  Kit.steel(grey(0.12), benches |> List.concatMap((e) => benchAt(e, irons))),
  Kit.covered(post, Kit.steelTexture, 3.0, c(0.10, 0.13, 0.11), List.flatten([round4(0.0, 0.34, 0.5), round4(0.5, 0.13, 2.8), round4(3.3, 0.26, 0.14), round4(3.9, 0.22, 0.08)])),
  Rounds.ball |> Scene.emissive(c(1.0, 0.92, 0.74)) |> Scene.instanced(List.drop(1.0, globes) |> List.map(Parks.instanceOf)),
  Rounds.balls(grey(0.42), List.take(1.0, globes)),
  Kit.covered(post, Kit.steelTexture, 3.0, grey(0.62), poles |> List.concatMap((x) => [Kit.box(x, 0.0, poleZ, 0.11, 8.0, 0.11), Kit.box(x, 0.0, poleZ, 0.36, 0.22, 0.36)])),
  Rounds.balls(c(0.62, 0.50, 0.22), poles |> List.map((x) => Kit.box(x, 7.95, poleZ, 0.20, 0.20, 0.20))),
  Kit.painted(c(0.46, 0.43, 0.40), flags),
  Kit.clad(Finishes.foliage, c(0.30, 0.42, 0.24), hedge),
  Kit.covered(Rounds.ball, Finishes.foliage.texture, Finishes.foliage.tile, c(0.30, 0.42, 0.24), crowns),
  Kit.steel(c(0.22, 0.17, 0.13), trunks),
]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.turf, c(0.38, 0.45, 0.29), yard),
  Kit.stains(Asset.texture("gas-shade.png"), List.flatten([
    [Kit.laid(0.0, apron + 0.036, 0.0, 11.0, 11.0, 0.0), Kit.laid(0.0, foot + 0.004, 0.0, 4.0, 4.0, 0.0)],
    benches |> List.map((e) => let (a, _) = e in let p = Rounds.out(9.0, 0.0, a) in Kit.laid(Vec3.x(p), apron + 0.034, Vec3.z(p), 2.2, 1.1, a)),
    crowns |> List.map((b) => Kit.laid(b.x, apron + 0.008, b.z, 3.4, 3.4, 0.0))])),
])
let gemAt = 6.4
let gemR = 0.95
// Splinters of it, going round the other way.
let splinterRing = List.range(7.0) |> List.map((k) =>
  let (a, r, w) = (0.9 * k + noise(k), 1.7 + 0.5 * noise(k + 9.0), 0.16 + 0.16 * noise(k + 5.0)) in
  let y = 1.9 * (noise(k + 3.0) - 0.5) in
  { Parks.turned(r * Math.sin(a), r * Math.cos(a), y - w, y + w, 0.7 * w, 0.7 * w, a) with tilt: 1.2 * (noise(k + 7.0) - 0.5) })
let splinters: Model.t = Model.fromScene(Rounds.turned(4.0, [(0.0, -0.5), (0.5, 0.0), (0.0, 0.5)]) |> Scene.emissive(c(0.10, 0.34, 0.38)) |> Scene.instanced(splinterRing |> List.map(Parks.instanceOf)))
let moving = (tts: float): Scene.t => Scene.group([
  Gem.at(tts, 0.0, gemAt, 0.0, gemR),
  Scene.modelOf(splinters) |> Scene.rotateY(Angle.radians(-0.18 * tts)) |> Scene.translate(v(0.0, gemAt, 0.0)),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, steps |> List.concatMap((s) => Rounds.standing(0.0, 0.0, 0.96 * s.r, s.y1)), [Kit.box(0.0, 0.0, 0.0, 2.3, top, 2.3)],
  benches |> List.concatMap((e) => benchAt(e, [Kit.box(0.0, 0.0, 0.0, 1.7, 0.9, 0.5)])), round4(0.0, 0.34, 3.4),
  poles |> List.map((x) => Kit.box(x, 0.0, poleZ, 0.3, 8.0, 0.3)), hedge, trunks])
// Three of its lamps, and the diamond.
let lights: List<Kit.Lamp> = [
  { x: 7.78, y: 3.67, z: -7.78, r: 1.0, g: 0.88, b: 0.66, intensity: 1.0, range: 15.0 },
  { x: -7.78, y: 3.67, z: -7.78, r: 1.0, g: 0.88, b: 0.66, intensity: 1.0, range: 15.0 },
  { x: -7.78, y: 3.67, z: 7.78, r: 1.0, g: 0.88, b: 0.66, intensity: 1.0, range: 15.0 },
  { x: 0.0, y: gemAt, z: 0.0, r: 0.35, g: 0.94, b: 1.0, intensity: 1.4, range: 14.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (2.6, -16.5, -0.15, 0.13) }
