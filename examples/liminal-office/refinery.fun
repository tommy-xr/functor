// A refinery with nobody running it, still running: racks of pipe to lose
// your way under, a catwalk along them, columns behind, and over it all a
// flare whose light never holds still.
//
// One site (kit.fun): all that stands still is one model. refinery.mjs makes
// its board.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Building.noise
let size: Kit.Plot = { w: 56.0, d: 36.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.refinery)
let black = grey(0.03)
let warm = c(1.0, 0.76, 0.42)
let sides = [-1.0, 1.0]
let hand = c(0.62, 0.10, 0.07) // valves and signs

// ---- The rack --------------------------------------------------------------------------

// Frames along x, a pipe bridge in two storeys over ground you can walk.
let rack = { x0: -26.0, x1: 14.0, south: -6.0, north: -1.0 }
let floors = [3.0, 4.6]
let frames = List.range(9.0) |> List.map((k) => rack.x0 + 5.0 * k)
let rackPosts = frames |> List.concatMap((x) => [rack.south, rack.north] |> List.map((z) => Kit.box(x, 0.0, z, 0.26, 6.2, 0.26)))
let rackBeams = frames |> List.concatMap((x) => floors |> List.map((y) =>
  Kit.box(x, y - 0.24, (rack.south + rack.north) / 2.0, 0.2, 0.24, rack.north - rack.south)))
type Pipe = { w: float, points: List<Vec3.t> }
// Those that lie on it; a few stop short and drop to the ground.
let lying: List<Pipe> = floors |> List.indexedMap((f, y) => (f, y)) |> List.concatMap((e) => let (f, y) = e in List.range(6.0) |> List.map((k) =>
  let r = (j: float) => noise(40.0 * f + 7.0 * k + j) in
  let w = 0.2 + 0.34 * r(0.0) in
  let (z, up) = (rack.south + 0.65 + 0.74 * k, y + w / 2.0) in
  let end = rack.x1 + 0.8 in
  if r(1.0) < 0.45
    then let x = rack.x0 + 7.5 + 5.0 * Math.floor(5.0 * r(2.0)) in { w: w, points: [v(x, 0.0, z), v(x, up, z), v(end, up, z)] }
    else { w: w, points: [v(rack.x0 - 0.8, up, z), v(end, up, z)] }))
// From the rack back to the columns.
let crossing: List<Pipe> = [(-20.0, 8.0, 0.0), (-12.0, 6.0, 1.0), (-6.5, 10.0, 0.0), (3.0, 6.0, 1.0), (9.0, 11.0, 0.0), (12.5, 6.0, 1.0)] |> List.map((e) =>
  let (x, z, f) = e in
  let w = 0.3 + 0.2 * noise(x + 90.0) in
  let y = 6.3 + 0.7 * f in { w: w, points: [v(x + 1.2, 4.6, -3.5), v(x + 1.2, y, -3.5), v(x + 1.2, y, z), v(x, y, z)] })
// Low ones, waist high: what makes it a maze.
let low: List<Pipe> = [
  { w: 0.42, points: [v(-22.5, 0.0, 1.6), v(-22.5, 0.75, 1.6), v(-14.0, 0.75, 1.6), v(-14.0, 0.75, 5.0)] },
  { w: 0.34, points: [v(-9.5, 0.0, -0.2), v(-9.5, 0.7, -0.2), v(-9.5, 0.7, 6.6), v(-9.5, 3.4, 6.6)] },
  { w: 0.5, points: [v(-4.0, 0.8, 9.5), v(-4.0, 0.8, 2.2), v(1.0, 0.8, 2.2), v(1.0, 0.0, 2.2)] },
  { w: 0.34, points: [v(6.0, 0.0, 0.6), v(6.0, 0.7, 0.6), v(6.0, 0.7, 5.4), v(11.8, 0.7, 5.4)] },
  { w: 0.3, points: [v(-24.0, 0.0, -10.0), v(-24.0, 0.65, -10.0), v(-15.0, 0.65, -10.0), v(-15.0, 0.65, -6.6), v(-15.0, 3.2, -6.6)] },
]
let pipes = List.flatten([low, crossing, lying])
let isLow = (b: Parks.Turned): bool => b.y - b.h / 2.0 < 2.4
let pipeRuns = pipes |> List.concatMap((p) => Rounds.run(p.w, p.points))
// A flange now and then along each, and a wheel on some.
let flanges = lying |> List.concatMap((p) => let last = p.points |> List.last |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  [6.5, 21.5] |> List.map((back) => Kit.bar(p.w + 0.14, last |> Vec3.sub(v(back, 0.0, 0.0)), last |> Vec3.sub(v(back + 0.1, 0.0, 0.0)))))
let valves = [(-18.0, 1.15, 1.6), (-9.5, 1.1, 3.2), (-1.5, 1.25, 2.2), (6.0, 1.1, 3.0), (-19.0, 1.0, -10.0)]
let valveWheels = valves |> List.map((e) => let (x, y, z) = e in Kit.bar(0.44, v(x, y, z), v(x, y + 0.05, z)))
let valveStems = valves |> List.map((e) => let (x, y, z) = e in Kit.box(x, y - 0.4, z, 0.07, 0.42, 0.07))

// Pumps on plinths under it, a motor each.
let pumps = [-21.0, -11.0, -1.0, 9.0] |> List.map((x) => (x, -3.4))
let plinths = pumps |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 2.6, 0.28, 1.1))
let motors = pumps |> List.map((e) => let (x, z) = e in Kit.bar(0.62, v(x - 0.95, 0.66, z), v(x + 0.15, 0.66, z)))
let casings = pumps |> List.map((e) => let (x, z) = e in Kit.bar(0.86, v(x + 0.35, 0.72, z), v(x + 0.75, 0.72, z)))

// ---- The catwalk ------------------------------------------------------------------------

// Along the rack's front, and the stairs to it at its east end.
let walk = { y: 4.7, z: -6.9, wide: 1.2, x1: 14.6 }
let foot = 21.8
let deck = Kit.box((rack.x0 + walk.x1) / 2.0, walk.y - 0.08, walk.z, walk.x1 - rack.x0, 0.08, walk.wide)
let stairFoot = v(foot, apron, walk.z)
let stairHead = v(walk.x1, walk.y, walk.z)
let ramp = Kit.ramp(stairFoot, stairHead, walk.wide)
let edge = walk.wide / 2.0
let railHigh = 1.0
let rails = [Kit.box((rack.x0 + walk.x1) / 2.0, walk.y, walk.z - edge, walk.x1 - rack.x0, railHigh, 0.05), Kit.box((rack.x0 + walk.x1) / 2.0, walk.y, walk.z + edge, walk.x1 - rack.x0, railHigh, 0.05),
             Kit.box(rack.x0, walk.y, walk.z, 0.05, railHigh, walk.wide)]
let along = (dz: float, dy: float): (Vec3.t, Vec3.t) => let d = v(0.0, dy, dz) in (stairFoot |> Vec3.add(d), stairHead |> Vec3.add(d))
let stairRails = sides |> List.map((s) => let (a, b) = along(s * edge, railHigh / 2.0) in Parks.beam(a, b, 0.05, 0.8))
let steps = 25.0
let catwalk: Scene.t = Scene.group([
  Kit.steel(grey(0.40), [deck, ..List.range(steps) |> List.map((k) => let p = Vec3.lerp(stairHead, (k + 0.5) / steps, stairFoot) in Kit.box(Vec3.x(p), Vec3.y(p) - 0.04, Vec3.z(p), 0.27, 0.04, walk.wide - 0.06))]),
  Kit.painted(c(0.60, 0.46, 0.10), List.flatten([
    [0.95, 0.5] |> List.concatMap((dy) => [Kit.box((rack.x0 + walk.x1) / 2.0, walk.y + dy, walk.z - edge, walk.x1 - rack.x0, 0.045, 0.045), Kit.box((rack.x0 + walk.x1) / 2.0, walk.y + dy, walk.z + edge, walk.x1 - rack.x0, 0.045, 0.045),
                                           Kit.box(rack.x0, walk.y + dy, walk.z, 0.045, 0.045, walk.wide)]),
    List.range(17.0) |> List.concatMap((k) => sides |> List.map((s) => Kit.box(rack.x0 + 0.05 + 2.53 * k, walk.y, walk.z + s * edge, 0.045, 0.97, 0.045))),
    sides |> List.concatMap((s) => [0.95, 0.5] |> List.map((dy) => let (a, b) = along(s * edge, dy) in Kit.bar(0.045, a, b))),
    sides |> List.concatMap((s) => [0.02, 0.25, 0.5, 0.75] |> List.map((t) => let p = Vec3.lerp(stairHead, t, stairFoot) in Kit.box(Vec3.x(p), Vec3.y(p), Vec3.z(p) + s * edge, 0.045, 0.97, 0.045)))])),
  Kit.steel(grey(0.34), List.append(sides |> List.map((s) => let (a, b) = along(s * edge, -0.1) in Parks.beam(a, b, 0.06, 0.2)),
    frames |> List.map((x) => Kit.bar(0.09, v(x, walk.y - 1.3, rack.south), v(x, walk.y - 0.08, walk.z - edge))))),
])

// ---- The columns --------------------------------------------------------------------------

type Column = { x: float, z: float, r: float, h: float }
let columns: List<Column> = [{ x: -12.0, z: 8.5, r: 1.8, h: 29.0 }, { x: -6.0, z: 13.0, r: 1.1, h: 23.0 }, { x: 2.5, z: 9.0, r: 2.2, h: 19.0 },
                             { x: 8.5, z: 13.5, r: 1.0, h: 32.0 }, { x: 13.0, z: 8.0, r: 1.5, h: 21.0 }]
let shells = columns |> List.map((k) => Kit.bar(2.0 * k.r, v(k.x, 0.0, k.z), v(k.x, k.h, k.z)))
let skirts = columns |> List.concatMap((k) => [Kit.bar(2.0 * k.r + 0.5, v(k.x, 0.0, k.z), v(k.x, 0.5, k.z)), ..List.range(Math.floor(k.h / 3.0)) |> List.map((i) =>
  Kit.bar(2.0 * k.r + 0.14, v(k.x, 2.4 + 3.0 * i, k.z), v(k.x, 2.52 + 3.0 * i, k.z)))])
let domes = columns |> List.map((k) => Kit.box(k.x, k.h - k.r * 0.8, k.z, 2.0 * k.r, 1.6 * k.r, 2.0 * k.r))
// Ledges round each, their lamps left on, a ladder, and a pipe up the side.
let ledges = columns |> List.concatMap((k) => List.range(Math.floor((k.h - 3.0) / 6.0)) |> List.map((i) => (k, 6.0 + 6.0 * i)))
let ledgeParts = ledges |> List.concatMap((e) => let (k, y) = e in List.range(10.0) |> List.concatMap((j) =>
  let a = 2.0 * Math.pi * j / 10.0 in
  let out = k.r + 0.5 in
  let wide = 0.66 * (k.r + 1.0) in
  let (sx, sz) = (Math.sin(a), Math.cos(a)) in
  [Parks.turned(k.x + out * sx, k.z + out * sz, y, y + 0.08, wide, 1.0, a),
   Parks.turned(k.x + (k.r + 0.97) * sx, k.z + (k.r + 0.97) * sz, y + 0.95, y + 1.0, wide, 0.05, a),
   Parks.turned(k.x + (k.r + 0.97) * sx, k.z + (k.r + 0.97) * sz, y, y + 0.95, 0.05, 0.05, a)]))
let ledgeLamps = ledges |> List.concatMap((e) => let (k, y) = e in [0.4, 2.5, 4.6] |> List.map((a) =>
  Kit.box(k.x + (k.r + 0.95) * Math.sin(a + y), y + 1.35, k.z + (k.r + 0.95) * Math.cos(a + y), 0.17, 0.2, 0.17)))
let ladders = columns |> List.concatMap((k) => List.append(sides |> List.map((s) => Kit.box(k.x + 0.24 * s, 0.4, k.z - k.r - 0.16, 0.05, k.h - 1.5, 0.05)),
  List.range(Math.floor(k.h / 0.6) - 3.0) |> List.map((i) => Kit.box(k.x, 0.7 + 0.6 * i, k.z - k.r - 0.16, 0.48, 0.035, 0.035))))
let risers = columns |> List.concatMap((k) => let (x, z) = (k.x + k.r + 0.24, k.z - 0.3) in
  Rounds.run(0.26, [v(x, 0.0, z), v(x, k.h + 0.7, z), v(k.x, k.h + 0.7, k.z), v(k.x, k.h - 0.3, k.z)]))

// ---- A ball, a tank and the flare ----------------------------------------------------------

let ball = { x: -22.0, y: 5.4, z: 10.5, r: 3.6 }
let globe = Rounds.ballOf(24.0, 13.0)
let ballLegs = List.range(8.0) |> List.map((k) => let a = 2.0 * Math.pi * k / 8.0 in Kit.box(ball.x + 3.4 * Math.sin(a), 0.0, ball.z + 3.4 * Math.cos(a), 0.34, ball.y, 0.34))
let tank = { x: 22.3, z: 11.5, r: 4.6, h: 7.2 }
let tankParts = [Kit.bar(2.0 * tank.r, v(tank.x, 0.0, tank.z), v(tank.x, tank.h, tank.z))]
let tankBands = [2.3, 4.7, 7.1] |> List.map((y) => Kit.bar(2.0 * tank.r + 0.16, v(tank.x, y, tank.z), v(tank.x, y + 0.12, tank.z)))
let flare = { x: 24.0, z: 1.0, h: 28.0 }
let flarePole = Kit.bar(0.5, v(flare.x, 0.0, flare.z), v(flare.x, flare.h, flare.z))
let guys = [(27.4, -8.0), (17.2, 2.0), (27.4, 6.0)] |> List.map((e) => let (x, z) = e in (v(x, 0.0, z), v(flare.x, flare.h - 4.0, flare.z)))

// ---- The gate -----------------------------------------------------------------------------

let fenceZ = -16.0
let gate = 3.2 // half its width
let gatehouse = { x: 6.0, z: -13.6 }
let hut = Kit.box(gatehouse.x, 0.0, gatehouse.z, 3.0, 2.7, 2.8)
let fences = [Kit.box((0.0 - size.w / 2.0 - gate) / 2.0, 0.0, fenceZ, size.w / 2.0 - gate, 2.3, 0.06), Kit.box((size.w / 2.0 + gate) / 2.0, 0.0, fenceZ, size.w / 2.0 - gate, 2.3, 0.06)]
let fenceBars = fences |> List.concatMap((f) => List.flatten([
  [0.08, 1.15, 2.22] |> List.map((y) => Kit.box(f.x, y, f.z, f.w, 0.05, 0.05)),
  List.range(10.0) |> List.map((k) => Kit.box(f.x + f.w * (k / 9.0 - 0.5), 0.0, f.z, 0.08, 2.5, 0.08)),
  // Wire leaning out over the top.
  [2.4, 2.55] |> List.map((y) => Kit.box(f.x, y, f.z - 0.1, f.w, 0.02, 0.02))]))
let mesh = fences |> List.concatMap((f) => List.range(62.0) |> List.map((k) => Kit.box(f.x + f.w * ((k + 0.5) / 62.0 - 0.5), 0.1, f.z, 0.018, 2.1, 0.018)))
let gateScene: Scene.t = Scene.group([
  Kit.painted(grey(0.34), List.append(mesh, fenceBars)),
  Kit.clad(Finishes.splitface, c(0.50, 0.46, 0.40), [hut]), Kit.painted(grey(0.18), [Kit.box(hut.x, 2.7, hut.z, 3.7, 0.16, 3.5)]),
  Kit.glowing(c(0.86, 0.84, 0.62), [Kit.box(hut.x, 1.15, hut.z - 1.41, 1.9, 1.0, 0.03), Kit.box(hut.x - 1.51, 1.15, hut.z - 0.2, 0.03, 1.0, 1.4)]),
  Kit.painted(grey(0.12), [Kit.box(hut.x, 1.15, hut.z - 1.43, 0.06, 1.0, 0.03), Kit.box(hut.x, 1.09, hut.z - 1.44, 2.0, 0.06, 0.08), Kit.box(hut.x - 1.53, 1.15, hut.z - 0.2, 0.03, 1.0, 0.06)]),
  // Its arm, left up.
  Kit.painted(grey(0.70), [Kit.box(3.6, 0.0, fenceZ + 1.2, 0.3, 1.1, 0.3), Kit.bar(0.09, v(3.4, 1.0, fenceZ + 1.2), v(1.8, 6.0, fenceZ + 1.2))]),
  Kit.picture(Asset.texture("refinery-sign.png"), -5.2, 1.5, fenceZ - 0.08, 1.8, 0.9),
])

// ---- The flame -----------------------------------------------------------------------------

// How hard it burns, 0.6 to 1; and which way the wind has it.
let burning = (tts: float): float => 0.8 + 0.12 * Math.sin(tts * 7.3) * Math.sin(tts * 3.1) + 0.08 * Math.sin(tts * 17.0)
let blown = (tts: float): float => 1.1 + 0.6 * Math.sin(tts * 1.7) + 0.3 * Math.sin(tts * 4.3)
let tongue = Rounds.turned(7.0, [(0.02, -0.9), (0.62, -0.35), (0.78, 0.1), (0.5, 0.8), (0.02, 1.7)])
let tongues = [c(1.0, 0.95, 0.80), c(1.0, 0.82, 0.45), c(1.0, 0.62, 0.22), c(0.98, 0.42, 0.12), c(0.75, 0.24, 0.07)] |> List.map((tint) => tongue |> Scene.emissive(tint))
let flame = (tts: float): Scene.t => let f = burning(tts) in Scene.group(tongues |> List.indexedMap((k, s) =>
  let t = k / 5.0 in
  s |> Scene.scale((2.1 - 1.5 * t) * f) |> Scene.rotateY(Angle.radians(k * 1.3 + tts * 3.0)) |> Scene.rotateZ(Angle.radians(-0.35 * t * blown(tts)))
    |> Scene.translate(v(flare.x + t * t * 2.6 * blown(tts), flare.h + 1.4 + 4.2 * t * f, flare.z + 0.3 * Math.sin(tts * 5.0 + 4.0 * t)))))
// Its light at its hardest. island.mjs paints a still one like it into the
// night map, which the ground is drawn from.
let fire = { x: 25.6, y: 30.0, z: 1.0, r: 1.0, g: 0.52, b: 0.18, intensity: 5.0, range: 62.0 }
let live = (tts: float): List<Kit.Lamp> => [{ fire with x: flare.x + 1.5 * blown(tts), intensity: fire.intensity * burning(tts) }]

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.steel(c(0.34, 0.30, 0.28), List.flatten([rackPosts, rackBeams, ballLegs, valveStems])),
  Rounds.drums(c(0.62, 0.58, 0.52), List.append(risers, pipeRuns)),
  Rounds.balls(c(0.62, 0.58, 0.52), pipes |> List.concatMap((p) => Rounds.turns(p.w, p.points))),
  Rounds.drums(c(0.44, 0.40, 0.37), List.flatten([flanges, skirts, casings, tankBands])),
  Rounds.drums(c(0.56, 0.53, 0.50), List.append(tankParts, shells)), Rounds.balls(c(0.56, 0.53, 0.50), domes),
  Rounds.clad(globe, c(0.56, 0.53, 0.50), [Kit.box(ball.x, ball.y - ball.r, ball.z, 2.0 * ball.r, 2.0 * ball.r, 2.0 * ball.r)]),
  Rounds.drums(c(0.20, 0.34, 0.36), motors), Rounds.drums(hand, valveWheels),
  Kit.concrete(grey(0.55), plinths),
  Kit.painted(grey(0.24), List.append(ladders, ledgeParts)), Kit.glowing(warm, ledgeLamps),
  Kit.steel(grey(0.36), [flarePole, ..guys |> List.map((e) => let (a, b) = e in Kit.bar(0.07, a, b))]),
  Kit.glowing(warm, [-21.0, -11.0, -1.0, 9.0] |> List.map((x) => Kit.box(x, 2.6, rack.south + 0.1, 0.5, 0.1, 0.16))),
  catwalk, gateScene,
]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.46), yard),
  Kit.stains(Asset.texture("gas-shade.png"), List.flatten([
    [Kit.laid(-6.0, apron + 0.006, (rack.south + rack.north) / 2.0, 44.0, 9.0, 0.0), Kit.laid(ball.x, apron + 0.008, ball.z, 11.0, 11.0, 0.0), Kit.laid(tank.x, apron + 0.008, tank.z, 11.4, 11.4, 0.0), Kit.laid(hut.x, apron + 0.010, hut.z, 4.6, 4.4, 0.0)],
    columns |> List.map((k) => Kit.laid(k.x, apron + 0.010, k.z, 4.0 * k.r, 4.0 * k.r, 0.0))])),
  Kit.stains(Asset.texture("gas-oil.png"), List.append(pumps |> List.indexedMap((k, e) => let (x, z) = e in Kit.laid(x + 0.4, apron + 0.012, z + 0.8, 3.0, 2.4, k)),
    valves |> List.indexedMap((k, e) => let (x, _, z) = e in Kit.laid(x, apron + 0.013, z, 1.6, 1.4, k + 9.0)))),
])
let solids: List<Parks.Turned> = List.flatten([yard, [deck, ramp, flarePole, hut, Kit.box(3.6, 0.0, fenceZ + 1.2, 0.3, 1.1, 0.3)], rails, stairRails, rackPosts, plinths, motors, casings, shells, ballLegs, tankParts, fences,
  pipeRuns |> List.filter(isLow)])
let lights: List<Kit.Lamp> = [
  { x: -16.0, y: 2.4, z: -6.5, r: 1.0, g: 0.74, b: 0.42, intensity: 1.0, range: 13.0 },
  { x: 4.0, y: 2.4, z: -6.5, r: 1.0, g: 0.74, b: 0.42, intensity: 1.0, range: 13.0 },
  { x: -5.0, y: 7.5, z: 6.0, r: 1.0, g: 0.74, b: 0.42, intensity: 1.0, range: 18.0 },
  { x: gatehouse.x, y: 1.9, z: -16.2, r: 1.0, g: 0.95, b: 0.70, intensity: 0.8, range: 9.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: flame, solids: solids, lights: lights, live: live, view: (2.0, -29.0, 0.0, 0.24) }
