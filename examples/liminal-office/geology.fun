// What the island's own ground has done, or somebody has done with it. A blue
// spring, lit from underneath, in a ring of hoodoos: somebody's fixed a swimming
// pool's ladder to its lip and left their towel. A cave, with a front door at
// the end of it. And boulders in the open, big enough to get behind; some are
// piled as if on purpose, and one pile is as tall as you.
//
// Built as staircases.fun's are (kit.fun), straight on the ground, which may fall
// `reach` under each. island.mjs places them (`formations`).

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let reach = 2.6

// ---- Rock --------------------------------------------------------------------------------------

let rockTexture = Asset.texture("detail-rock.jpg")
let rock = (shape: Scene.t, tint: Color.t, bs: List<Parks.Turned>): Scene.t => Kit.covered(shape, rockTexture, 3.2, tint, bs)
// A boulder one across: a ball cut by a dozen planes at random, so it's all
// faces and worn corners.
let boulderOf = (seed: float): Scene.t =>
  let cuts = List.range(13.0) |> List.map((k) =>
    let (a, y) = (2.4 * k + noise(seed + k), 2.0 * noise(seed + 20.0 + k) - 1.0) in
    let r = Math.sqrt(1.0 - y * y) in (r * Math.sin(a), y, r * Math.cos(a), 0.62 + 0.30 * noise(seed + 40.0 + k))) in
  let far = (x: float, y: float, z: float): float => cuts |> List.fold((d, e) => let (i, j, k, off) = e in let dot = x * i + y * j + z * k in if dot > 0.05 then Math.min(d, off / dot) else d, 1.0) in
  Cars.loft(List.range(9.0) |> List.map((i) => let t = Math.pi * (i + 0.35) / 8.7 in
    Rounds.ring(13.0, (x, z) => let (px, py, pz) = (2.0 * Math.sin(t) * x, 0.0 - Math.cos(t), 0.0 - 2.0 * Math.sin(t) * z) in
      let d = 0.56 * far(px, py, pz) in v(d * px, d * py, d * pz))))
let boulders = [3.0, 17.0, 29.0, 58.0] |> List.map(boulderOf)
// One lying about its middle: which of the shapes, how big, and how it's turned.
type Stone = { shape: float, at: Parks.Turned }
let stone = (shape: float, x: float, y: float, z: float, w: float, h: float, d: float, yaw: float, tilt: float): Stone => { shape: shape, at: { x: x, y: y, z: z, w: w, h: h, d: d, yaw: yaw, tilt: tilt } }
let stonesScene = (tint: Color.t, ss: List<Stone>): Scene.t => Scene.group(boulders |> List.indexedMap((i, shape) => rock(shape, tint, ss |> List.filter((s) => s.shape == i) |> List.map((s) => s.at))))
// What you'd bump into of one: a box a little inside it.
let bulk = (s: Stone): Parks.Turned => { s.at with w: 0.80 * s.at.w, h: 0.92 * s.at.h, d: 0.80 * s.at.d }

let still = Model.fromScene

// ---- Hoodoos -----------------------------------------------------------------------------------------

// The beds of the rock, `bed` thick from the ground up, the same through every
// spire: a soft red, a harder orange, and a pale one that stands out.
let bed = 0.42
let beds = [0.0, 0.0, 1.0, 0.0, 2.0, 1.0, 0.0, 0.0, 1.0, 2.0, 2.0, 0.0, 1.0, 0.0, 0.0, 2.0, 1.0, 1.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 2.0, 1.0, 0.0, 1.0, 0.0, 2.0, 0.0, 1.0]
let bedTints = [c(0.42, 0.20, 0.13), c(0.52, 0.30, 0.18), c(0.62, 0.52, 0.40)]
let proud = [0.93, 1.02, 1.07]
let under = Math.ceil(reach / bed)
let bedAt = (k: float): float => List.nth(Math.mod(k + 32.0, 32.0), beds) |> Option.defaultValue(0.0)
type Spire = { x: float, z: float, r: float, high: float, seed: float }
// How far it has leaned, `y` up.
let leanOf = (s: Spire, y: float): Vec3.t => v(0.5 * (noise(s.seed + 1.0) - 0.5), 0.0, 0.5 * (noise(s.seed + 2.0) - 0.5)) |> Vec3.scale(Math.max(0.0, y) / 4.0)
// The spire's edge at bed-line `k`: fluted down its sides, spread at its foot, thin under its cap.
let girth = (s: Spire, k: float): float =>
  let t = Math.clamp(0.0, 1.0, k * bed / s.high) in
  s.r * (1.0 - 0.50 * t - 0.16 * t * t * t * t) * (1.0 + 0.55 * Math.pow(1.0 - t, 7.0))
let edgeOf = (s: Spire, k: float, wide: float): List<Vec3.t> =>
  let lean = leanOf(s, k * bed) in
  let r = girth(s, k) * wide * (0.94 + 0.12 * noise(s.seed + 31.0 * k)) in
  List.range(12.0) |> List.map((j) => let a = 2.0 * Math.pi * j / 12.0 in
    // Down its sides, gullies between ribs; and each bed worn its own way.
    let flute = 0.76 + 0.34 * noise(s.seed + 7.0 * j) + 0.13 * noise(s.seed + 7.0 * j + 3.7 * Math.round(k)) in
    v(s.x + Vec3.x(lean) + r * flute * Math.sin(a), k * bed + (if k == Math.floor(k) then 0.16 * (noise(s.seed + 5.0 * j + 11.0 * k) - 0.5) else 0.0), s.z + Vec3.z(lean) + r * flute * Math.cos(a)))
let bedsOf = (s: Spire): List<float> => List.range(under + Math.floor(s.high / bed)) |> List.map((k) => k - under)
// A bed bulges between its lines, where the next begins; underground, it needn't.
let bedOf = (s: Spire, k: float): Scene.t =>
  let wide = List.nth(bedAt(k), proud) |> Option.defaultValue(1.0) in
  let between = if k < -2.0 then [] else [edgeOf(s, k + 0.3, wide), edgeOf(s, k + 0.75, wide)] in
  Cars.capped(false, false, List.flatten([[edgeOf(s, k, 0.95)], between, [edgeOf(s, k + 1.0, 0.95)]]))
let spiresScene = (ss: List<Spire>): Scene.t => Scene.group(bedTints |> List.indexedMap((i, tint) =>
  Scene.group(ss |> List.concatMap((s) => bedsOf(s) |> List.filter((k) => bedAt(k) == i) |> List.map((k) => rock(bedOf(s, k), tint, Kit.once))))))
let topOf = (s: Spire): float => bed * Math.floor(s.high / bed)
// The hard stone each has kept the weather off.
let capOf = (s: Spire): Stone =>
  let (lean, w) = (leanOf(s, topOf(s)), 0.55 * s.r + 0.95) in
  stone(Math.floor(4.0 * noise(s.seed + 9.0)), s.x + Vec3.x(lean), topOf(s) + 0.28 * w, s.z + Vec3.z(lean), 1.45 * w, 0.95 * w, 1.35 * w, 6.0 * noise(s.seed + 5.0), 0.22 * (noise(s.seed + 6.0) - 0.5))

// ---- The spring --------------------------------------------------------------------------------------

// The pool: its bank is over the water as far out as `bank`. Its edge, `off` out from it, at `y`: round, but not very.
let pool = { r: 5.0, water: 0.30, bank: 1.54 }
let shore = (a: float): float => pool.r * (1.0 + 0.10 * Math.sin(2.0 * a + 1.0) + 0.06 * Math.sin(3.0 * a + 0.4) + 0.025 * Math.sin(7.0 * a))
let outAt = (off: float, y: float, a: float): float =>
  let up = Math.max(0.0, y) in shore(a) + off * (1.0 + Math.clamp(0.0, 1.0, off / 3.0) * (0.22 * Math.sin(5.0 * a + 3.0 * up) + 0.06 * Math.sin(11.0 * a + 9.0 * up)))
let shoreAt = (off: float, y: float): List<Vec3.t> => List.range(44.0) |> List.map((j) => let a = 2.0 * Math.pi * j / 44.0 in
  let r = outAt(off, y, a) in v(r * Math.cos(a), y, 0.0 - r * Math.sin(a)))
// The banks it has laid down: up from under the ground, in steps, and over into the water.
let skirt = { from: 5.8, low: -0.95 }
let treads = [(2.92, 0.19), (2.0, 0.33), (0.75, 0.47)]
let banks = [(6.2, 0.0 - reach), (skirt.from, skirt.low), (2.92, 0.05), (2.92, 0.19), (2.06, 0.20), (2.0, 0.33), (0.85, 0.39), (0.75, 0.47), (0.16, 0.47), (0.0, 0.38), (-0.10, 0.20)]
  |> List.map((e) => let (off, y) = e in shoreAt(off, y))
// Its floor, falling away to the middle, and its light, deeper the farther in.
let shades = [v(0.62, 0.95, 0.90), v(0.30, 0.88, 0.95), v(0.10, 0.68, 0.98), v(0.04, 0.46, 0.94), v(0.015, 0.26, 0.76), v(0.005, 0.12, 0.46), v(0.001, 0.03, 0.16)]
let steps = 26.0
let floorAt = (k: float): List<Vec3.t> =>
  let (wide, y) = (1.0 - 0.94 * k / steps, 0.20 - 0.17 * k / steps) in shoreAt(-0.10, y) |> List.map((p) => v(wide * Vec3.x(p), y, wide * Vec3.z(p)))
let shadeAt = (k: float): Color.t =>
  let t = k / steps * (List.length(shades) - 1.0) in
  let at = (i: float): Vec3.t => List.nth(i, shades) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  let mixed = Vec3.lerp(at(Math.floor(t) + 1.0), t - Math.floor(t), at(Math.floor(t))) in c(Vec3.x(mixed), Vec3.y(mixed), Vec3.z(mixed))
let glow = Scene.group(List.range(steps) |> List.map((k) => Cars.capped(false, k == steps - 1.0, [floorAt(k), floorAt(k + 1.0)]) |> Scene.emissive(shadeAt(k))))
// Ripples, in tiles that slide across one another, their ends buried in the banks.
let ripple = 1.1
let tiles = List.range(13.0) |> List.concatMap((i) => List.range(13.0) |> List.map((k) => (ripple * (i - 6.0), ripple * (k - 6.0))))
  |> List.filter((e) => let (x, z) = e in Math.hypot(x, z) < shore(Math.atan2(0.0 - z, x)) + 0.2)
let ripples = (y: float, yaw: float): Scene.t => Kit.stains(Asset.texture("pool-water.png"), tiles |> List.map((e) => let (x, z) = e in Kit.laid(x, y, z, ripple, ripple, yaw)))
let lower = ripples(pool.water, 0.0)
let higher = ripples(pool.water + 0.004, Math.pi / 2.0)
let slid = (speed: float, tts: float): float => Math.mod(speed * tts, ripple) - ripple / 2.0
let shine = Cars.capped(false, true, [shoreAt(0.05, pool.water - 0.02), shoreAt(0.04, pool.water + 0.008)]) |> Scene.reflection(c(0.60, 0.88, 1.0), 0.04)
// Its light in the mist over it: short shafts inside taller.
let haze = Scene.cylinder() |> Scene.additive(c(0.0020, 0.0095, 0.0145)) |> Scene.instanced([0.4, 0.8, 1.3, 1.9] |> List.map((h) =>
  Instance.at(v(0.0, pool.water + h / 2.0, 0.0)) |> Instance.scaleXYZ(2.0 * pool.r - 0.7 * h, h, 2.0 * pool.r - 0.7 * h)))

// On the far side, a swimming pool's ladder over the lip, `ladderAt` its bearing, and
// by it a towel, folded.
let ladderAt = 0.35
let steelBright = grey(0.62)
let lip = (b: float): float => shore(b - Math.pi / 2.0)
let byLadder = (parts: List<Parks.Turned>): List<Parks.Turned> => parts |> List.map((b) => Rounds.set(ladderAt, lip(ladderAt), b))
let rail = (x: float): List<Vec3.t> => [v(x, 0.10, -0.32), v(x, 1.12, -0.32), v(x, 1.27, -0.24), v(x, 1.33, -0.08), v(x, 1.33, 0.22), v(x, 1.26, 0.38), v(x, 1.12, 0.45), v(x, 0.44, 0.45)]
let rails = [-0.26, 0.26] |> List.map(rail)
let ladder = byLadder(List.flatten([rails |> List.concatMap((r) => Rounds.run(0.045, r)), [0.24, 0.50, 0.76] |> List.map((y) => Kit.bar(0.045, v(-0.26, y, -0.32), v(0.26, y, -0.32)))]))
let rungs = byLadder([0.24, 0.50, 0.76] |> List.map((y) => box(0.0, y + 0.012, -0.30, 0.44, 0.022, 0.10)))
let feet = byLadder([-0.26, 0.26] |> List.map((x) => box(x, 0.46, 0.45, 0.11, 0.025, 0.11)))
let folds = byLadder([(0.0, 0.40, 0.29), (0.045, 0.385, 0.28), (0.09, 0.39, 0.285)] |> List.map((e) => let (y, w, d) = e in box(0.92, 0.475 + y, 0.42, w, 0.042, d)))
let stripe = byLadder([box(0.92, 0.607, 0.42, 0.392, 0.004, 0.05), box(0.92, 0.607, 0.50, 0.392, 0.004, 0.02), box(0.92, 0.607, 0.34, 0.392, 0.004, 0.02)])

// Bearing, how far out, how thick at the foot and how high: open to the south, where you come in.
let spires: List<Spire> = [
  (0.02, 12.6, 1.9, 13.6), (0.42, 11.4, 1.3, 9.0), (0.78, 13.0, 1.7, 11.2), (1.16, 11.6, 1.2, 7.2), (1.52, 13.2, 1.6, 9.6), (1.98, 11.8, 1.1, 5.4), (2.42, 13.4, 1.3, 6.4),
  (-0.36, 11.2, 1.2, 7.6), (-0.70, 13.2, 1.8, 12.2), (-1.10, 11.8, 1.3, 8.6), (-1.48, 13.0, 1.5, 6.6), (-1.90, 11.6, 1.2, 7.8), (-2.34, 13.4, 1.0, 4.4), (0.22, 14.2, 1.0, 6.0), (-0.52, 14.4, 1.0, 5.4)]
  |> List.indexedMap((k, e) => let (b, out, r, high) = e in { x: out * Math.sin(b), z: out * Math.cos(b), r: r, high: high, seed: 100.0 + 13.0 * k })
// Caps that have come down.
let fallen = [stone(0.0, -7.9, 0.25, -7.6, 1.7, 1.1, 1.4, 0.6, 0.2), stone(2.0, 8.8, 0.3, -5.6, 1.4, 1.0, 1.5, 2.0, -0.15), stone(1.0, -9.0, 0.15, 3.0, 1.1, 0.8, 1.0, 1.0, 0.1), stone(3.0, 6.9, 0.2, -9.4, 0.9, 0.7, 0.8, 4.0, 0.0)]
let springStill = Scene.group([
  spiresScene(spires), stonesScene(c(0.36, 0.25, 0.19), List.append(fallen, spires |> List.map(capOf))),
  rock(Cars.capped(false, false, banks), c(0.74, 0.62, 0.46), Kit.once), glow,
  Rounds.drums(steelBright, ladder), Rounds.balls(steelBright, byLadder(rails |> List.concatMap((r) => Rounds.turns(0.045, r)))), Kit.steel(steelBright, feet), Kit.painted(grey(0.10), rungs),
  Kit.clad(Finishes.turf, c(0.72, 0.70, 0.64), folds), Kit.painted(c(0.10, 0.22, 0.42), stripe),
])
let springLamp = (x: float, z: float, y: float, k: float, range: float): Kit.Lamp => { x: x, y: y, z: z, r: 0.10, g: 0.62, b: 1.0, intensity: k, range: range }
// What stops you: the water, from the lip in (it's deeper than it looks), the spires and the stones.
let springSolids = List.flatten([
  Rounds.around(16.0) |> List.map((b) => let r = lip(b) in Parks.turned((r - 1.2) * Math.sin(b), (r - 1.2) * Math.cos(b), 0.0 - reach, 2.4, 2.2, 2.4, b)),
  Rounds.around(32.0) |> List.concatMap((b) => let a = b - Math.pi / 2.0 in
    let (foot, top) = (outAt(skirt.from, skirt.low, a), outAt(2.92, 0.05, a)) in
    [Kit.ramp(v(0.0, 0.05, 0.0 - top), v(0.0, skirt.low, 0.0 - foot), 0.21 * foot) |> Rounds.set(b + Math.pi, 0.0),
     ..treads |> List.map((e) => let (off, y) = e in let r = outAt(off, y, a) in Parks.turned(r / 2.0 * Math.sin(b), r / 2.0 * Math.cos(b), 0.0 - reach, y, 0.21 * r, r, b))]),
  spires |> List.concatMap((s) => [(0.0 - reach, 0.6), (0.6, 1.2), (1.2, 2.4), (2.4, topOf(s))] |> List.concatMap((e) => let (y0, y1) = e in
    let w = 1.9 * girth(s, (Math.max(0.0, y0) + 0.3) / bed) in [0.0, Math.pi / 4.0] |> List.map((a) => Parks.turned(s.x, s.z, y0, y1, w, w, a)))),
  fallen |> List.map(bulk)])
let springSize: Kit.Plot = { w: 35.0, d: 35.0 }
let spring: Kit.Kind = { size: springSize, still: still(springStill), marks: haze,
  moving: (tts) => Scene.group([lower |> Scene.translate(v(slid(0.05, tts), 0.0, 0.0)), higher |> Scene.translate(v(0.0, 0.0, slid(0.036, tts))), shine]),
  solids: springSolids, lights: [springLamp(0.0, 0.5, 1.7, 7.0, 24.0), springLamp(-7.2, 7.0, 0.9, 4.0, 13.0), springLamp(7.4, 6.6, 0.9, 4.0, 13.0), springLamp(0.0, -6.0, 0.9, 2.0, 11.0)],
  live: Kit.steady, view: (1.5, -15.5, 0.0, 0.10) }

// ---- The cave -----------------------------------------------------------------------------------------

// A way in from the south (`mouth`) that bends west and back, to a front door at `end`.
let mouth = -9.6
let end = 7.0
let bend = 3.2
let along = (t: float): float => mouth + (end - mouth) * t
let midAt = (z: float): float => let s = Math.sin(Math.pi * Math.clamp(0.0, 1.0, (z - mouth) / (end - mouth))) in 0.0 - bend * s * s
// How wide, to one side, and high it is `t` of the way in.
let halfAt = (t: float): float => 1.25 + 1.0 * Math.pow(1.0 - t, 5.0) + 0.45 * Math.pow(t, 4.0)
let highAt = (t: float): float => 2.45 + 0.9 * Math.pow(1.0 - t, 4.0) + 0.40 * Math.pow(t, 3.0)
// A ring of rock at `z` about `x`: an arch from its right foot to its left, and its floor back again, at `y`.
let archN = 15.0
let arch = (seed: float, rough: float, x: float, z: float, half: float, high: float, y: float): List<Vec3.t> =>
  List.append(List.range(5.0) |> List.map((k) => v(x + half * (0.3 * (k + 1.0) - 0.9), y, z)),
    List.range(archN) |> List.map((k) => let a = Math.pi * k / (archN - 1.0) in
      let foot = k == 0.0 || k == archN - 1.0 in
      let wide = Math.cos(a) in
      let r = 1.0 + rough * (noise(seed + 3.1 * k) - 0.5) in
      v(x + half * r * (if wide < 0.0 then 0.0 - 1.0 else 1.0) * Math.pow(Math.abs(wide), 0.62), if foot then y else y + (high - y) * Math.pow(Math.sin(a), 0.75) * r, z + (if foot then 0.0 else rough * 1.4 * (noise(seed + 50.0 + 2.3 * k) - 0.5)))))
let insideN = 17.0
let inside = List.range(insideN) |> List.map((k) => let t = 1.0 - k / (insideN - 1.0) in arch(200.0 + 17.0 * k, 0.24, midAt(along(t)), along(t), halfAt(t), highAt(t), 0.0))
let humps = [(-10.3, 2.9, 3.9), (-10.0, 4.3, 4.9), (-8.8, 5.9, 5.3), (-6.6, 7.2, 6.4), (-4.2, 7.6, 5.7), (-1.6, 7.8, 6.6), (1.2, 7.5, 6.0), (3.8, 7.4, 6.9), (6.4, 6.9, 5.9), (8.6, 5.9, 4.6), (10.2, 4.3, 3.0), (11.0, 2.2, 1.0)]
let leanAt = (z: float): float => -0.7 * Math.clamp(0.0, 1.0, (z + 10.0) / 4.0)
let outside = humps |> List.indexedMap((k, e) => let (z, half, high) = e in arch(700.0 + 19.0 * k, 0.20, leanAt(z), z, half, high, 0.0 - reach))
// Its west and east faces at `z`, about waist high.
let rockAt = (z: float): (float, float) =>
  let half = Rounds.pairs(humps) |> List.fold((h, e) => let (p, q) = e in let (z0, h0, _) = p in let (z1, h1, _) = q in
    if z >= z0 && z <= z1 then h0 + (h1 - h0) * (z - z0) / (z1 - z0) else h, 0.0) in
  (leanAt(z) - 0.94 * half, leanAt(z) + 0.94 * half)
let outcrop = Cars.loft(List.append(outside, inside))
// Stone hanging from its roof, rooted well up in it.
let spike = Rounds.turned(7.0, [(0.012, -1.0), (0.10, -0.62), (0.20, -0.30), (0.42, 0.0), (0.56, 0.7), (0.62, 1.5)])
let spikes = List.range(30.0) |> List.map((k) => let t = 0.10 + 0.80 * noise(900.0 + k) in
  let (across, long) = (0.62 * (2.0 * noise(930.0 + k) - 1.0), 0.22 + 0.55 * noise(960.0 + k) * noise(990.0 + k)) in
  let long = long * (0.6 + Math.abs(across)) in
  let at = v(midAt(along(t)) + halfAt(t) * across, highAt(t) * (1.0 - 0.28 * across * across) - 0.02, along(t)) in { x: Vec3.x(at), y: Vec3.y(at), z: Vec3.z(at), w: 0.5 * long + 0.05, h: long, d: 0.5 * long + 0.05, yaw: k, tilt: 0.0 })
// Somebody's front door, set in the rock at the end, with its light on.
let doorZ = end - 0.30
let front = { half: 0.46, h: 2.04 }
let panel = (x: float, y: float, w: float, h: float): List<Parks.Turned> => [box(x, y, doorZ - 0.028, w, 0.02, 0.014), box(x, y + h, doorZ - 0.028, w, 0.02, 0.014), box(x - w / 2.0, y, doorZ - 0.028, 0.02, h + 0.02, 0.014), box(x + w / 2.0, y, doorZ - 0.028, 0.02, h + 0.02, 0.014)]
let sconce = { x: 0.86, y: 1.86 }
let papers = [(-0.86, 0.0, 0.3), (-0.98, 0.02, -0.5), (-0.80, 0.075, 0.9), (-0.92, 0.09, 0.1), (-1.02, 0.0, -0.9), (-0.88, 0.16, -0.3), (-0.62, 0.0, 1.3)]
let doorstep = Scene.group([
  Kit.clad(Finishes.clapboard, c(0.44, 0.42, 0.36), [box(0.0, 0.0, end + 0.10, 2.7, 2.62, 0.70)]),
  Kit.painted(c(0.17, 0.045, 0.04), List.append([box(0.0, 0.03, doorZ, 2.0 * front.half, front.h - 0.03, 0.05)], [-0.21, 0.21] |> List.concatMap((x) => List.flatten([panel(x, 0.20, 0.26, 0.62), panel(x, 0.96, 0.26, 0.52), panel(x, 1.60, 0.26, 0.26)])))),
  Kit.painted(c(0.60, 0.58, 0.52), [box(-0.52, 0.0, doorZ - 0.02, 0.12, 2.44, 0.14), box(0.52, 0.0, doorZ - 0.02, 0.12, 2.44, 0.14), box(0.0, 2.40, doorZ - 0.02, 1.24, 0.12, 0.16), box(0.0, front.h, doorZ - 0.02, 0.96, 0.06, 0.12)]),
  Kit.glowing(c(1.0, 0.70, 0.32), [box(0.0, front.h + 0.06, doorZ + 0.01, 0.92, 0.30, 0.03), box(0.0, 0.0, doorZ + 0.005, 0.90, 0.035, 0.04)]),
  Kit.painted(c(0.60, 0.58, 0.52), [-0.16, 0.16] |> List.map((x) => box(x, front.h + 0.06, doorZ - 0.02, 0.025, 0.30, 0.05))),
  Kit.painted(c(0.62, 0.44, 0.16), [box(0.36, 0.98, doorZ - 0.065, 0.055, 0.055, 0.08), box(0.36, 1.16, doorZ - 0.03, 0.05, 0.05, 0.02), box(0.0, 0.90, doorZ - 0.032, 0.26, 0.055, 0.012), box(0.0, 1.55, doorZ - 0.03, 0.075, 0.02, 0.01), Parks.beam(v(-0.034, 1.555, doorZ - 0.03), v(0.012, 1.42, doorZ - 0.03), 0.01, 0.022)]),
  Kit.painted(grey(0.04), [box(sconce.x, sconce.y - 0.10, end - 0.27, 0.10, 0.26, 0.04), box(sconce.x, sconce.y + 0.13, end - 0.37, 0.20, 0.03, 0.20), box(sconce.x, sconce.y - 0.12, end - 0.37, 0.14, 0.02, 0.14), box(0.68, 1.02, end - 0.262, 0.05, 0.09, 0.02)]),
  Kit.glowing(c(1.0, 0.80, 0.48), [box(sconce.x, sconce.y - 0.10, end - 0.37, 0.12, 0.23, 0.12)]), Kit.glowing(c(1.0, 0.52, 0.18), [box(0.68, 1.055, end - 0.276, 0.022, 0.022, 0.012)]),
  Kit.clad(Finishes.turf, c(0.30, 0.17, 0.07), [box(0.0, 0.0, doorZ - 0.42, 0.80, 0.028, 0.48)]),
  // The papers nobody has taken in.
  Rounds.drums(c(0.78, 0.77, 0.72), papers |> List.map((e) => let (x, y, a) = e in let (s, k) = (0.17 * Math.sin(a), 0.17 * Math.cos(a)) in Kit.bar(0.062, v(x - s, y + 0.031, doorZ - 0.50 - k), v(x + s, y + 0.031, doorZ - 0.50 + k)))),
  Kit.painted(c(0.10, 0.18, 0.45), papers |> List.map((e) => let (x, y, a) = e in { box(x, y - 0.002, doorZ - 0.50, 0.066, 0.066, 0.012) with yaw: a })),
])
// And their mailbox, out by the way in, its flag up.
let post = { x: 2.9, z: -11.2 }
let mail = Scene.group([
  Kit.skinned(rockTexture, 3.0, c(0.30, 0.20, 0.12), [box(post.x, 0.0 - reach, post.z, 0.10, reach + 1.02, 0.10), box(post.x, 0.94, post.z - 0.06, 0.12, 0.06, 0.44)]),
  Kit.painted(grey(0.40), [box(post.x, 1.0, post.z - 0.06, 0.17, 0.12, 0.48)]), Rounds.drums(grey(0.40), [Kit.bar(0.17, v(post.x, 1.12, post.z - 0.30), v(post.x, 1.12, post.z + 0.18))]),
  Kit.painted(c(0.55, 0.03, 0.02), [box(post.x - 0.095, 1.06, post.z + 0.02, 0.012, 0.26, 0.03), box(post.x - 0.095, 1.24, post.z - 0.03, 0.012, 0.08, 0.12)])])
let scree = [stone(1.0, 4.6, 0.3, -10.4, 2.1, 1.7, 1.6, 0.4, 0.1), stone(0.0, -4.4, 0.4, -10.3, 2.4, 2.0, 1.9, 1.4, -0.1), stone(3.0, -5.9, 0.2, -9.6, 1.5, 1.2, 1.4, 2.2, 0.2), stone(2.0, 6.5, 0.3, -8.9, 1.9, 1.5, 1.7, 3.0, 0.1), stone(1.0, 3.3, 0.1, -11.0, 0.9, 0.6, 0.8, 5.0, 0.0), stone(2.0, -3.2, 0.1, -11.1, 0.7, 0.5, 0.7, 1.0, 0.0),
  stone(3.0, -2.3, -0.1, -10.9, 1.1, 0.7, 1.5, 0.2, 0.1), stone(0.0, 2.2, -0.12, -10.4, 1.0, 0.7, 1.3, 2.9, 0.0), stone(1.0, 2.1, -0.25, -11.4, 0.6, 0.4, 0.7, 1.0, 0.0), stone(1.0, -1.9, -0.3, -11.6, 0.6, 0.4, 0.6, 2.0, 0.0),
  stone(0.0, 1.4, 5.0, -8.6, 2.8, 1.6, 2.2, 0.7, 0.2), stone(3.0, -3.1, 5.6, -4.0, 3.2, 1.9, 2.8, 2.6, -0.1), stone(2.0, 3.6, 5.2, 2.6, 2.9, 1.8, 2.4, 1.2, 0.1)]
let caveSize: Kit.Plot = { w: 18.0, d: 24.0 }
let caveTint = c(0.40, 0.37, 0.33)
let caveStill = Scene.group([rock(outcrop, caveTint, Kit.once), rock(spike, c(0.46, 0.42, 0.36), spikes), stonesScene(caveTint, scree),
  Kit.skinned(rockTexture, 2.6, c(0.27, 0.24, 0.20), [Kit.ramp(v(0.0, -0.42, -11.9), v(0.0, 0.012, -9.9), 4.2), box(0.0, -0.4, -9.3, 4.2, 0.412, 1.2)]), doorstep, mail])
// Its sides, a run at a time, the rock behind them, and its roof.
let runs = Rounds.pairs(List.range(13.0) |> List.map((k) => k / 12.0))
let caveSolids = List.flatten([
  runs |> List.concatMap((e) => let (a, b) = e in sides |> List.map((s) =>
    let wall = (t: float): Vec3.t => v(midAt(along(t)) + s * (0.94 * halfAt(t) + 0.4), 1.3, along(t)) in Parks.beam(wall(a), wall(b), 0.8, 3.4))),
  runs |> List.concatMap((e) => let (a, b) = e in let z = (along(a) + along(b)) / 2.0 in let t = (a + b) / 2.0 in
    let (w, e) = rockAt(z) in
    let (l, r) = (midAt(z) - halfAt(t) - 0.7, midAt(z) + halfAt(t) + 0.7) in
    [box((l + w) / 2.0, 0.0 - reach, z, Math.max(0.1, l - w), reach + 4.2, along(b) - along(a)), box((r + e) / 2.0, 0.0 - reach, z, Math.max(0.1, e - r), reach + 4.2, along(b) - along(a)),
     box(midAt(z), highAt(t) + 0.05, z, 2.0 * halfAt(t) + 1.0, 1.4, along(b) - along(a))]),
  sides |> List.map((s) => box(leanAt(mouth) + s * 3.3, 0.0 - reach, mouth - 0.35, 1.5, reach + 3.6, 0.7)),
  [(end - 0.15, end + 1.5, 4.0), (end + 1.5, end + 2.8, 2.6), (end + 2.8, end + 3.8, 1.2)] |> List.map((e) => let (z0, z1, high) = e in
    let (w, e) = rockAt((z0 + z1) / 2.0) in box((w + e) / 2.0, 0.0 - reach, (z0 + z1) / 2.0, e - w, reach + high, z1 - z0)),
  [box(0.0, 0.0 - reach, (mouth + end) / 2.0, 9.6, reach, end - mouth), Kit.ramp(v(0.0, -0.42, -11.9), v(0.0, 0.0, -9.9), 4.2), box(post.x, 0.0, post.z, 0.2, 1.3, 0.5)],
  scree |> List.filter((s) => s.at.y < 2.0) |> List.map(bulk)])
let cave: Kit.Kind = { size: caveSize, still: still(caveStill), marks: Scene.group([]), moving: (_) => Scene.group([]), solids: caveSolids,
  lights: [{ x: sconce.x - 0.1, y: sconce.y, z: end - 0.75, r: 1.0, g: 0.74, b: 0.42, intensity: 2.0, range: 9.0 }, { x: -2.2, y: 1.5, z: 1.6, r: 1.0, g: 0.62, b: 0.30, intensity: 2.2, range: 9.5 }],
  live: Kit.steady, view: (-2.4, -18.0, 0.10, 0.10) }

// ---- Boulders ------------------------------------------------------------------------------------------

// `sunk` into the ground, on a plot `w` square.
let pile = (w: float, sunk: float, stones: List<Stone>): Kit.Kind =>
  let ss = stones |> List.map((s) => { s with at: Kit.shift(0.0, 0.0 - sunk, 0.0, s.at) }) in { size: { w: w, d: w }, still: still(stonesScene(c(0.44, 0.41, 0.37), ss)), marks: Scene.group([]), moving: (_) => Scene.group([]),
  solids: ss |> List.map(bulk), lights: [], live: Kit.steady, view: (0.0, 0.0 - w, 0.0, 0.0) }
// As they fell; one split, with room to stand in it; then the ones that didn't fall like that:
// a big one on a little one, three in order of size, a table, a line of five, and one your height.
let piles = [
  ("jumble", pile(7.0, 0.22, [stone(0.0, 0.1, 0.75, 0.2, 3.2, 2.7, 2.7, 0.4, 0.1), stone(3.0, 2.0, 0.3, -1.0, 1.7, 1.4, 1.5, 1.4, -0.15), stone(1.0, -1.9, 0.3, 0.9, 1.9, 1.5, 1.6, 2.4, 0.1), stone(2.0, -0.9, 0.1, -1.8, 0.9, 0.7, 0.8, 0.0, 0.0), stone(1.0, 0.8, 0.15, 1.9, 1.4, 0.9, 1.1, 4.0, 0.1)])),
  ("split", pile(6.0, 0.22, [stone(2.0, -1.28, 0.9, 0.0, 1.8, 3.7, 3.4, 0.08, 0.05), stone(2.0, 1.28, 0.75, 0.1, 1.8, 3.4, 3.4, 3.22, 0.05), stone(3.0, -0.3, 0.05, -2.1, 0.8, 0.6, 0.7, 1.0, 0.0)])),
  ("perched", pile(5.0, 0.22, [stone(1.0, 0.0, 0.25, 0.0, 1.3, 1.3, 1.2, 0.3, 0.0), stone(0.0, 0.15, 1.72, 0.05, 3.3, 2.1, 2.7, 0.9, 0.07)])),
  ("stack", pile(4.0, 0.22, [stone(0.0, 0.0, 0.45, 0.0, 2.7, 1.6, 2.4, 0.2, 0.0), stone(1.0, 0.08, 1.58, 0.04, 1.8, 1.05, 1.7, 1.3, 0.04), stone(3.0, -0.05, 2.40, 0.0, 1.15, 0.85, 1.05, 2.0, -0.03), stone(2.0, 0.02, 3.0, 0.0, 0.6, 0.5, 0.55, 0.7, 0.0)])),
  ("table", pile(5.0, 0.22, [stone(3.0, -1.15, 0.7, 0.0, 1.0, 2.7, 1.7, 0.1, 0.0), stone(1.0, 1.15, 0.7, 0.05, 1.0, 2.7, 1.6, 3.0, 0.0), stone(0.0, 0.0, 2.32, 0.0, 4.0, 0.95, 2.5, 0.03, 0.03)])),
  ("line", pile(8.0, 0.22, [(-3.0, 1.7), (-1.35, 1.3), (-0.05, 1.0), (0.98, 0.74), (1.76, 0.52)] |> List.indexedMap((k, e) => let (x, w) = e in stone(Math.mod(k, 4.0), x, 0.26 * w, 0.0, w, 1.15 * w, 0.95 * w, 1.7 * k, 0.0)))),
  ("someone", pile(3.0, 0.16, [stone(1.0, 0.0, 0.30, 0.0, 0.66, 1.08, 0.52, 0.2, 0.0), stone(3.0, 0.01, 0.84, 0.0, 0.52, 0.50, 0.42, 1.2, 0.0), stone(0.0, 0.0, 1.24, 0.01, 0.74, 0.46, 0.44, 0.1, 0.0), stone(2.0, 0.0, 1.60, 0.0, 0.32, 0.42, 0.34, 0.6, 0.0)]))]

// By the names island.mjs gives them.
let kinds: List<(string, Kit.Kind)> = [("spring", spring), ("cave", cave)]
