// An electrical substation, humming and fenced. One of its transformers is
// gone, and a storm (storm.fun) hangs over the plinth.
//
// One site (kit.fun): all that stands still is one model.
// substation.mjs makes its signs and the storm's face.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let size: Kit.Plot = { w: 44.0, d: 36.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.substation)
let sides = [-1.0, 1.0]
let hot = Storm.hot

// ---- The fence ------------------------------------------------------------------------------

// Across the front behind the slope, a gap for the gate, its leaves standing open.
let front = Kit.verge + 0.4 - size.d / 2.0
let back = size.d / 2.0 - 0.4
let gate = 3.0
let deep = back - front
let turnedTo = (a: float, r: float, z: float, f: Kit.Railing): Kit.Railing =>
  let put = (b: Parks.Turned): Parks.Turned => Kit.shift(0.0, 0.0, z, Rounds.set(a, r, b)) in { solid: put(f.solid), bars: f.bars |> List.map(put) }
let fences: List<Kit.Railing> = List.flatten([
  Kit.gated({ size with w: size.w - 0.8 }, front, gate),
  [Kit.fence(0.0, back, size.w - 0.8)],
  sides |> List.map((s) => turnedTo(s * Math.pi / 2.0, size.w / 2.0 - 0.4, (front + back) / 2.0, Kit.fence(0.0, 0.0, deep))),
  sides |> List.map((s) => turnedTo(s * Math.pi / 2.0, gate + 0.1, front + 1.5, Kit.fence(0.0, 0.0, 2.6))),
])

// ---- What the storm took the place of -----------------------------------------------------------

let ball = { x: 0.0, y: 4.9, z: 1.0, r: 1.7 }
let plinth = [Kit.box(ball.x, 0.0, ball.z, 5.4, 0.35, 5.4), Kit.box(ball.x, 0.35, ball.z, 3.4, 0.35, 2.6)]
// Insulators: sheds down a stem, filling a box one across.
let insulator: Scene.t = Rounds.turned(8.0, List.flatten([[(0.20, -0.5)], List.range(5.0) |> List.concatMap((k) =>
  let y = 0.18 * k - 0.45 in [(0.22, y), (0.5, y + 0.05), (0.22, y + 0.13)]), [(0.20, 0.5)]]))
let brown = c(0.36, 0.20, 0.14)

// ---- The switchyard -----------------------------------------------------------------------------

// Two gantries over it, each carrying three wires.
let gantries = [-8.0, 10.0]
let beamY = 8.6
let legX = 8.6
let phases = [-4.4, 0.0, 4.4]
let masts = [-16.5, 16.5] |> List.concatMap((x) => [-11.0, 16.0] |> List.map((z) => (x, z)))
let mastTop = 12.0
let lattices = gantries |> List.concatMap((z) => List.append(
  Kit.lattice(0.6, 10.0, v(0.0 - legX, beamY, z), v(legX, beamY, z)),
  sides |> List.concatMap((s) => Kit.lattice(0.7, 6.0, v(s * legX, 0.3, z), v(s * legX, beamY + 0.4, z)))))
let footings = gantries |> List.concatMap((z) => sides |> List.map((s) => Kit.box(s * legX, 0.0, z, 1.2, 0.34, 1.2)))
let hangers = gantries |> List.concatMap((z) => phases |> List.map((x) => Kit.box(x, beamY - 1.7, z, 0.30, 1.4, 0.30)))
let wireY = beamY - 1.7
let wireAt = (x: float, z: float): Vec3.t =>
  Pylons.along({ from: v(x, wireY, -8.0), to: v(x, wireY, 10.0), sag: 0.7 }, (z + 8.0) / 18.0)
let droop = (x: float): List<Parks.Turned> => Rounds.run(0.05, List.range(9.0) |> List.map((k) => wireAt(x, 2.25 * k - 8.0)))
// The middle one has parted, and its ends point at the storm.
let ends = gantries |> List.map((z) => let s = if z < ball.z then -1.0 else 1.0 in
  [v(ball.x, wireY, z), v(0.15, wireY - 1.2, z - s * 1.2), v(-0.1, wireY - 1.9, z - s * 2.8), v(0.0, ball.y + 0.6, ball.z + s * (ball.r + 2.3))])
let tips = ends |> List.map((e) => List.last(e) |> Option.defaultValue(v(0.0, 0.0, 0.0)))
// Breakers under the outer wires: a stand, two insulators, and a wire up.
let breakers = [-4.4, 4.4] |> List.concatMap((x) => [-4.6, 6.6] |> List.map((z) => (x, z)))
let breakerParts = (f: (float, float) => List<Parks.Turned>): List<Parks.Turned> => breakers |> List.concatMap((e) => let (x, z) = e in f(x, z))
let stands = breakerParts((x, z) => [Kit.box(x - 0.45, 0.0, z, 0.12, 2.3, 0.12), Kit.box(x + 0.45, 0.0, z, 0.12, 2.3, 0.12), Kit.box(x, 2.3, z, 1.3, 0.14, 0.5), Kit.box(x, 1.0, z + 0.28, 0.6, 0.9, 0.35)])
let breakerPots = breakerParts((x, z) => [-0.4, 0.4] |> List.map((dx) => Kit.box(x + dx, 2.44, z, 0.34, 1.5, 0.34)))
let jumpers = breakerParts((x, z) => [Kit.bar(0.07, v(x - 0.4, 3.98, z), v(x + 0.4, 3.98, z)), Kit.bar(0.04, v(x, 3.98, z), wireAt(x, z))])
// The two transformers left: a tank, fins, a drum of oil and three bushings.
let transformers = sides |> List.map((s) => 14.0 * s)
let tz = 1.0
let tanks = transformers |> List.map((x) => Kit.box(x, 0.5, tz, 2.4, 2.7, 3.4))
let fins = transformers |> List.concatMap((x) => sides |> List.concatMap((s) => List.range(9.0) |> List.map((k) => Kit.box(x + 1.50 * s, 0.8, tz + 0.36 * (k - 4.0), 0.62, 2.1, 0.09))))
let lids = transformers |> List.concatMap((x) => [Kit.box(x, 3.2, tz, 2.6, 0.12, 3.6), Kit.box(x, 3.3, tz - 1.1, 0.14, 0.9, 0.14), Kit.box(x, 3.3, tz + 1.1, 0.14, 0.9, 0.14)])
let oilDrums = transformers |> List.map((x) => Kit.bar(0.8, v(x, 4.5, tz - 1.5), v(x, 4.5, tz + 1.5)))
let bushings = transformers |> List.concatMap((x) => [-1.1, 0.0, 1.1] |> List.map((dz) => Kit.box(x - (if x > 0.0 then 0.85 else -0.85), 3.32, tz + dz, 0.36, 1.7, 0.36)))
// The middle one still wired; the others' leads hang down, cut.
let leads = bushings |> List.map((b) =>
  let (s, from) = (if b.x > 0.0 then 1.0 else -1.0, v(b.x, b.y + b.h / 2.0, b.z)) in
  Kit.bar(0.05, from, if Math.abs(b.z - tz) < 0.1 then wireAt(4.4 * s, tz) else v(b.x - 0.9 * s, 3.1 + 0.5 * (b.z - tz), b.z + 0.2)))
let bunds = transformers |> List.concatMap((x) => [Kit.box(x, 0.0, tz, 5.0, 0.22, 5.4), Kit.box(x, 0.22, tz, 2.0, 0.3, 3.0)])
// The control hut, locked, its light on.
let hut = { x: 14.5, z: 12.6, w: 6.4, d: 4.2, h: 3.1 }
let hutFront = hut.z - hut.d / 2.0
let hutParts = Scene.group([
  Kit.clad(Finishes.splitface, c(0.50, 0.46, 0.42), [Kit.box(hut.x, 0.0, hut.z, hut.w, hut.h, hut.d)]),
  Kit.concrete(grey(0.42), [Kit.box(hut.x, hut.h, hut.z, hut.w + 0.5, 0.22, hut.d + 0.5)]),
  Kit.steel(c(0.24, 0.32, 0.30), [Kit.box(hut.x + 1.4, 0.05, hutFront - 0.02, 1.05, 2.15, 0.06)]),
  Kit.painted(grey(0.10), [Kit.box(hut.x + 1.4, 2.36, hutFront - 0.12, 0.42, 0.16, 0.24), Kit.box(hut.x + 1.05, 1.05, hutFront - 0.09, 0.05, 0.14, 0.08), ..List.range(6.0) |> List.map((k) => Kit.box(hut.x - 1.4, 1.5 + 0.14 * k, hutFront - 0.03, 1.2, 0.07, 0.06))]),
  Kit.glowing(c(1.0, 0.86, 0.58), [Kit.box(hut.x + 1.4, 2.33, hutFront - 0.12, 0.32, 0.04, 0.18)]),
])
let lampHeads = sides |> List.map((s) => { Kit.box(s * (legX - 0.2), 6.3, -8.62, 0.7, 0.42, 0.24) with tilt: -0.5 })

// ---- The storm ----------------------------------------------------------------------------------

let middle = v(ball.x, ball.y, ball.z)
// What it strikes: the masts, and what is left of its wires.
let struck = List.append(tips |> List.map((p) => (p, 0.05)), masts |> List.map((e) => let (x, z) = e in (v(x, mastTop, z), 0.09)))
let strikes: List<Model.t> = List.range(3.0) |> List.map((k) => Model.fromScene(Kit.glowing(hot, struck |> List.indexedMap((i, e) =>
  let (p, w) = e in Storm.bolt(300.0 * k + 40.0 * i, 9.0, w, 0.7, middle, p)) |> List.flatten)))
// Two feelers, about its middle, that grow down to the plinth as it charges
// and wander round it.
let feelers: List<Model.t> = [0.0, 2.6] |> List.map((a) => Model.fromScene(Kit.glowing(hot,
  Storm.bolt(900.0 + 50.0 * a, 7.0, 0.035, 0.25, v(0.0, 0.0, 0.0), v(1.0 * Math.sin(a), 0.7 - ball.y, 1.0 * Math.cos(a))))))
let moving = (tts: float): Scene.t =>
  let charge = Storm.chargeAt(tts) in
  Scene.group(List.flatten([
    [Storm.at(tts, ball.x, ball.y, ball.z, ball.r)],
    feelers |> List.indexedMap((k, m) => Scene.modelOf(m) |> Scene.scale(0.3 + 0.7 * Storm.outAt(charge, k + 1.4, 4.0)) |> Scene.rotateY(Angle.radians((0.35 - 0.6 * k) * tts)) |> Scene.translate(middle)),
    if Storm.strikes(tts) then strikes |> List.nth(Math.mod(Math.floor((tts + Storm.begun) / Storm.period), 3.0)) |> Option.map((m) => [Scene.modelOf(m)]) |> Option.defaultValue([]) else []]))
let fire = { x: 0.0, y: 4.9, z: 1.0, r: 0.72, g: 0.50, b: 1.0, intensity: 2.0, range: 26.0 }
let live = (tts: float, _: Vec3.t): List<Kit.Lamp> => [{ fire with intensity: fire.intensity * Storm.brightAt(tts) }]

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.painted(grey(0.40), fences |> List.concatMap((f) => f.bars)),
  Kit.concrete(grey(0.56), List.flatten([plinth, bunds, footings])),
  Kit.steel(grey(0.56), List.flatten([lattices, stands])),
  Kit.covered(insulator, Kit.paintTexture, 1.0, brown, List.flatten([hangers, breakerPots, bushings])),
  Kit.painted(grey(0.10), List.flatten([droop(-4.4), droop(4.4), ends |> List.concatMap((e) => Rounds.run(0.06, e)), jumpers, leads])),
  Kit.glowing(hot, tips |> List.map((p) => Kit.box(Vec3.x(p), Vec3.y(p) - 0.05, Vec3.z(p), 0.1, 0.1, 0.1))),
  Kit.steel(c(0.36, 0.42, 0.38), List.flatten([tanks, fins, lids])),
  Rounds.drums(c(0.36, 0.42, 0.38), oilDrums),
  Rounds.drums(grey(0.42), masts |> List.concatMap((e) => let (x, z) = e in [Kit.bar(0.34, v(x, 0.0, z), v(x, 6.0, z)), Kit.bar(0.20, v(x, 6.0, z), v(x, 10.0, z)), Kit.bar(0.06, v(x, 10.0, z), v(x, mastTop, z))])),
  hutParts,
  Kit.painted(grey(0.08), List.append(lampHeads, sides |> List.map((s) => Kit.box(s * (legX - 0.2), 6.42, -8.42, 0.5, 0.08, 0.3)))), Kit.glowing(c(0.92, 0.96, 1.0), lampHeads |> List.map((b) => { b with y: b.y - 0.06, z: b.z - 0.10, w: 0.58, h: 0.32, d: 0.08 })),
  Kit.picture(Asset.texture("substation-danger.png"), -6.0, 1.45, front - 0.05, 1.5, 1.0),
  Kit.picture(Asset.texture("substation-danger.png"), 8.5, 1.45, front - 0.05, 1.5, 1.0),
]))
let marks: Scene.t = Scene.group([
  Kit.skinned(Asset.texture("substation-gravel.png"), 1.6, c(0.62, 0.61, 0.60), yard),
  Kit.stains(Asset.texture("gas-shade.png"), List.flatten([
    [Kit.laid(ball.x, apron + 0.006, ball.z, 10.5, 10.5, 0.4), Kit.laid(ball.x, 0.356, ball.z, 5.2, 5.2, 0.0), Kit.laid(ball.x, 0.706, ball.z, 3.2, 2.5, 0.0), Kit.laid(hut.x, apron + 0.008, hut.z, hut.w + 1.8, hut.d + 1.8, 0.0)],
    transformers |> List.map((x) => Kit.laid(x, apron + 0.010, tz, 6.2, 7.0, 0.0)),
    breakers |> List.map((e) => let (x, z) = e in Kit.laid(x, apron + 0.012, z, 2.0, 1.4, 0.0))])),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, fences |> List.map((f) => f.solid), plinth, bunds, tanks |> List.map((b) => { b with w: 3.8 }),
  gantries |> List.concatMap((z) => sides |> List.map((s) => Kit.box(s * legX, 0.0, z, 0.8, beamY, 0.8))),
  breakerParts((x, z) => [Kit.box(x, 0.0, z, 1.3, 3.9, 0.6)]),
  footings, masts |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.36, mastTop, 0.36)),
  [Kit.box(hut.x, 0.0, hut.z, hut.w, hut.h, hut.d)]])
let lights: List<Kit.Lamp> = [
  { x: -7.0, y: 5.6, z: -10.5, r: 0.86, g: 0.93, b: 1.0, intensity: 1.2, range: 20.0 },
  { x: 7.0, y: 5.6, z: -10.5, r: 0.86, g: 0.93, b: 1.0, intensity: 1.2, range: 20.0 },
  { x: 15.9, y: 2.2, z: 9.6, r: 1.0, g: 0.80, b: 0.50, intensity: 1.0, range: 9.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: live, view: (4.0, -25.0, -0.15, 0.13) }
