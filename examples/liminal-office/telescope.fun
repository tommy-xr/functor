// A radio telescope pointed the wrong way: a giant dish hung face down over a
// ring of light in the ground, listening to it. You can look in.
//
// One site (kit.fun): all that stands still is one model, the dish another,
// since it turns. telescope.mjs makes its board.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let size: Kit.Plot = { w: 52.0, d: 52.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.telescope)
let sides = [-1.0, 1.0]
let ice = c(0.35, 0.94, 1.0)
let red = c(1.0, 0.12, 0.06)
let around = (n: float): List<float> => List.range(n) |> List.map((k) => 2.0 * Math.pi * k / n)

// ---- The dish --------------------------------------------------------------------------

// In its own space: its rim at y 0, opening down, its back `deep` up.
let dish = { x: 0.0, y: 15.5, z: 2.0, r: 16.0, deep: 6.5 }
// How far across and up its skin is, `t` from the rim (0) to its middle (1).
let skinAt = (t: float): (float, float) => (dish.r * (1.0 - t), dish.deep * (1.0 - (1.0 - t) * (1.0 - t)))
let onSkin = (t: float, a: float, off: float): Vec3.t => let (r, y) = skinAt(t) in v(r * Math.sin(a), y + off, r * Math.cos(a))
// Its back and its face, a hand apart: `turn` 1 looks up, -1 down.
let bowl = (turn: float, off: float): Scene.t => Cars.skin(false, List.range(9.0) |> List.map((i) =>
  let (r, y) = skinAt(i / 8.2) in Rounds.ring(36.0, (x, z) => v(2.0 * r * x, y + off, 0.0 - 2.0 * turn * r * z))))
let ribs = (n: float, w: float, off: float): List<Parks.Turned> => around(n) |> List.concatMap((a) =>
  List.range(6.0) |> List.map((i) => Kit.bar(w, onSkin(i / 6.2, a, off), onSkin((i + 1.0) / 6.2, a, off))))
let hoops = (w: float, off: float, ts: List<float>): List<Parks.Turned> => ts |> List.concatMap((t) =>
  around(36.0) |> List.map((a) => Kit.bar(w, onSkin(t, a, off), onSkin(t, a + 2.0 * Math.pi / 36.0, off))))
let once = [Kit.box(0.0, -0.5, 0.0, 1.0, 1.0, 1.0)]
let feed = -6.6 // its foot
// It leans back a little to be seen into; set so that its feed is still over the pit.
let lean = -7deg
let leans = feed * 0.122
let dishModel: Model.t = Model.fromScene(Scene.group([
  Rounds.clad(bowl(1.0, 0.0), grey(0.62), once), Kit.covered(bowl(-1.0, -0.22), Kit.concreteTexture, 9.0, grey(0.80), once),
  Kit.steel(grey(0.46), List.append(ribs(18.0, 0.2, 0.2), hoops(0.16, 0.24, [0.2, 0.42, 0.64]))),
  Kit.steel(grey(0.52), hoops(0.34, -0.1, [0.0])),
  // Its panels' seams.
  Kit.painted(grey(0.20), List.append(ribs(18.0, 0.05, -0.26), hoops(0.05, -0.26, [0.18, 0.36, 0.54, 0.72]))),
  // The feed on its four struts, and what holds the lot from above.
  Kit.steel(grey(0.48), [0.8, 2.37, 3.94, 5.51] |> List.map((a) => Kit.bar(0.26, onSkin(0.24, a, -0.2), v(0.0, feed + 1.9, 0.0)))),
  Rounds.drums(grey(0.42), [Kit.bar(1.5, v(0.0, feed + 0.3, 0.0), v(0.0, feed + 2.2, 0.0)), Kit.bar(1.9, v(0.0, feed, 0.0), v(0.0, feed + 0.4, 0.0)), Kit.bar(1.6, v(0.0, dish.deep - 0.4, 0.0), v(0.0, dish.deep + 1.4, 0.0))]),
  Rounds.turned(20.0, [(0.72, feed - 0.03), (0.72, feed + 0.02)]) |> Scene.emissive(ice),
  Kit.glowing(red, around(8.0) |> List.map((a) => let p = onSkin(0.0, a, -0.1) in Kit.box(Vec3.x(p) * 1.02, -0.25, Vec3.z(p) * 1.02, 0.34, 0.34, 0.34))),
]))

// ---- What holds it -----------------------------------------------------------------------

// A lattice boom from `a` to `b`, `w` across, laced `n` times.
let boom = (w: float, n: float, a: Vec3.t, b: Vec3.t): List<Parks.Turned> =>
  let along = b |> Vec3.sub(a) |> Vec3.normalize in
  let side = along |> Vec3.cross(v(0.0, 0.0, 1.0)) |> Vec3.normalize in
  let up = side |> Vec3.cross(along) in
  let corner = (k: float, t: float): Vec3.t =>
    let (s, u) = (if k == 0.0 || k == 3.0 then -0.5 else 0.5, if k < 1.5 then -0.5 else 0.5) in
    Vec3.lerp(b, t, a) |> Vec3.add(side |> Vec3.scale(s * w)) |> Vec3.add(up |> Vec3.scale(u * w)) in
  List.range(4.0) |> List.concatMap((k) => [Kit.bar(0.15 * w, corner(k, 0.0), corner(k, 1.0)), ..List.range(n) |> List.map((i) =>
    let next = Math.mod(k + 1.0, 4.0) in
    let (p, q) = if Math.mod(i, 2.0) == 0.0 then (k, next) else (next, k) in
    Kit.bar(0.08 * w, corner(p, i / n), corner(q, (i + 1.0) / n)))])
// Two towers on a round rail, and an arch between them.
let rail = 20.5
let top = 24.0
let crown = v(dish.x, 27.0, dish.z)
let heads = sides |> List.map((s) => v(s * 18.6, top, dish.z))
let legs = List.zip(heads, sides) |> List.concatMap((e) => let (s, head) = e in sides |> List.map((f) => (v(s * rail, 1.2, dish.z + 6.6 * f), head)))
let trucks = sides |> List.map((s) => Kit.box(s * rail, 0.24, dish.z, 2.2, 1.0, 16.4))
let wheels = sides |> List.concatMap((s) => [-7.0, -4.8, 4.8, 7.0] |> List.map((dz) => Kit.bar(0.8, v(s * rail - 1.25, 0.56, dish.z + dz), v(s * rail + 1.25, 0.56, dish.z + dz))))
let track = around(48.0) |> List.map((a) => Parks.turned(dish.x + rail * Math.sin(a), dish.z + rail * Math.cos(a), 0.0, 0.16, 2.8, 1.1, a))
let mount: Scene.t = Scene.group([
  Kit.steel(grey(0.50), List.append(legs |> List.concatMap((e) => let (a, b) = e in boom(0.9, 18.0, a, b)), heads |> List.concatMap((h) => boom(1.1, 14.0, h, crown)))),
  Kit.steel(grey(0.44), List.flatten([trucks, heads |> List.map((h) => Kit.box(Vec3.x(h), top - 0.8, dish.z, 1.8, 1.6, 1.8)),
    [Kit.box(dish.x, 25.8, dish.z, 2.0, 1.9, 2.0), Kit.bar(0.7, v(dish.x, dish.y + dish.deep + 1.0, leans + dish.z - 0.9), v(dish.x, 26.0, dish.z))]])),
  Rounds.drums(grey(0.24), wheels),
  Kit.concrete(grey(0.52), track),
  Kit.glowing(red, heads |> List.map((h) => Kit.box(Vec3.x(h), top + 0.9, dish.z, 0.3, 0.36, 0.3))),
])

// ---- What it listens to --------------------------------------------------------------------

// A kerb round light: brightest in the middle, as if from far down.
let pit = 5.0
let kerb = around(28.0) |> List.map((a) => Parks.turned(dish.x + (pit + 0.25) * Math.sin(a), dish.z + (pit + 0.25) * Math.cos(a), 0.0, 0.85, 1.24, 0.5, a))
let pitScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.60), kerb),
  Scene.group([(5.1, 0.03, c(0.02, 0.10, 0.13)), (4.3, 0.05, c(0.04, 0.22, 0.28)), (3.4, 0.07, c(0.08, 0.42, 0.50)), (2.5, 0.09, c(0.20, 0.70, 0.78)), (1.5, 0.11, c(0.62, 0.96, 1.0))] |> List.map((e) =>
    let (r, y, tint) = e in Rounds.turned(28.0, [(r, 0.0), (r, y)]) |> Scene.emissive(tint))) |> Scene.translate(v(dish.x, 0.0, dish.z)),
])
let height = dish.y + feed
let shaft: Scene.t = Scene.group([(0.8, 0.07), (1.2, 0.06), (1.8, 0.04), (2.7, 0.025), (4.0, 0.015), (5.6, 0.01)] |> List.map((e) => let (w, k) = e in
  Scene.cylinder() |> Scene.scaleXYZ(w, height, w) |> Scene.translate(v(dish.x, height / 2.0, dish.z)) |> Scene.additive(c(0.35 * k, 0.94 * k, k))))
// What it hears: rings that rise, closing in on the feed.
let ripple: Scene.t = Kit.glowing(ice, around(32.0) |> List.map((a) => Parks.turned(Math.sin(a), Math.cos(a), -0.02, 0.02, 0.2, 0.012, a)))
let ripples = 4.0
let rising = (tts: float): Scene.t => Scene.group(List.append(
  [Scene.modelOf(dishModel) |> Scene.rotateY(Angle.radians(0.05 * tts)) |> Scene.rotateX(lean) |> Scene.translate(v(dish.x, dish.y, dish.z + leans))],
  List.range(ripples) |> List.map((k) =>
    let t = Math.mod(0.16 * tts + k / ripples, 1.0) in
    let r = (pit - 0.3) * (1.0 - t) + 0.5 in
    ripple |> Scene.scaleXYZ(r, 1.0, r) |> Scene.translate(v(dish.x, 0.3 + (height - 0.4) * t, dish.z)))))

// ---- Somewhere to look in from ---------------------------------------------------------------

let stand = { x: 9.4, z: -8.2, y: 3.0, w: 3.4, d: 2.6 }
let standEast = stand.x + stand.w / 2.0
let standWest = stand.x - stand.w / 2.0
let floor = Kit.box(stand.x, stand.y - 0.1, stand.z, stand.w, 0.1, stand.d)
let steps = Kit.stairs(v(standEast + 4.9, apron, stand.z), v(standEast, stand.y, stand.z), 1.2, 16.0)
let railings = List.append(steps.rails,
  let (s, n) = (stand.z - stand.d / 2.0, stand.z + stand.d / 2.0) in
  let at = (x: float, z: float) => v(x, stand.y, z) in
  [Kit.railing(at(standWest, n), at(standEast, n)), Kit.railing(at(standWest, s), at(standEast, s)), Kit.railing(at(standWest, s), at(standWest, n)),
   Kit.railing(at(standEast, s), at(standEast, stand.z - 0.6)), Kit.railing(at(standEast, stand.z + 0.6), at(standEast, n))])
let standPosts = sides |> List.concatMap((s) => sides |> List.map((t) => Kit.box(stand.x + s * (stand.w / 2.0 - 0.1), 0.0, stand.z + t * (stand.d / 2.0 - 0.1), 0.14, stand.y - 0.1, 0.14)))
// A viewer on a post, for a coin, looking down into it.
let viewer = v(stand.x - 0.4, stand.y, stand.z + 0.85)
let standScene: Scene.t = Scene.group([
  Kit.steel(grey(0.42), List.flatten([[floor], steps.treads])),
  Kit.steel(grey(0.34), List.append(steps.stringers, standPosts)),
  Kit.painted(c(0.60, 0.46, 0.10), railings |> List.concatMap((r) => r.bars)),
  Kit.steel(c(0.16, 0.26, 0.24), [Kit.box(Vec3.x(viewer), stand.y, Vec3.z(viewer), 0.1, 1.12, 0.1), Parks.beam(viewer |> Vec3.add(v(0.06, 1.42, -0.24)), viewer |> Vec3.add(v(-0.10, 1.18, 0.24)), 0.3, 0.22)]),
])

// ---- The hut ------------------------------------------------------------------------------

let hut = { x: -10.5, z: -10.0, w: 6.0, d: 4.0, h: 2.9 }
let south = hut.z - hut.d / 2.0
let hutBox = Kit.box(hut.x, 0.0, hut.z, hut.w, hut.h, hut.d)
let lit = c(0.92, 0.80, 0.52)
// Cables from it, over the kerb.
let cables = List.range(6.0) |> List.concatMap((j) =>
  let path = (t: float): Vec3.t => v(hut.x + 2.0 + 5.6 * t + 0.2 * j + 0.5 * Math.sin(5.0 * t + j), apron + 0.03, hut.z + 2.0 + 4.4 * t) in
  let lip = path(1.0) in
  let over = v(Vec3.x(lip) + 0.05, 0.89, Vec3.z(lip) + 0.5) in
  List.append([Kit.bar(0.06, lip, over), Kit.bar(0.06, over, over |> Vec3.add(v(0.3, 0.0, 0.7)))], List.range(10.0) |> List.map((i) => Kit.bar(0.06, path(i / 10.0), path((i + 1.0) / 10.0)))))
let hutScene: Scene.t = Scene.group([
  Kit.clad(Finishes.splitface, c(0.48, 0.46, 0.42), [hutBox]),
  Kit.painted(grey(0.17), [Kit.box(hut.x, hut.h, hut.z, hut.w + 0.6, 0.2, hut.d + 0.6), Kit.box(hut.x + 1.6, hut.h + 0.2, hut.z + 0.6, 1.2, 0.8, 1.0)]),
  // Lit, blinds up, and nobody at the desk; the door is shut.
  Kit.glowing(lit, [Kit.box(hut.x + 1.1, 1.05, south - 0.01, 2.6, 1.15, 0.03)]),
  Kit.painted(grey(0.13), List.append([-0.65, 0.65] |> List.map((dx) => Kit.box(hut.x + 1.1 + dx, 1.05, south - 0.03, 0.06, 1.15, 0.03)),
    [Kit.box(hut.x + 1.1, 0.99, south - 0.05, 2.74, 0.07, 0.12), Kit.box(hut.x + 1.1, 2.2, south - 0.03, 2.74, 0.07, 0.06), Kit.box(hut.x + 0.4, 1.06, south - 0.03, 0.62, 0.42, 0.02), Kit.box(hut.x + 1.7, 1.06, south - 0.03, 0.62, 0.42, 0.02)])),
  Kit.painted(c(0.36, 0.08, 0.07), [Kit.box(hut.x - 1.7, 0.0, south - 0.02, 0.95, 2.1, 0.06)]),
  Kit.painted(grey(0.03), cables),
])

// ---- Round it --------------------------------------------------------------------------------

let fenceZ = -22.6
let gate = 2.6 // half its width
let fences = sides |> List.map((s) => Kit.fence(s * (size.w / 2.0 + gate) / 2.0, fenceZ, size.w / 2.0 - gate))
let car: Cars.Parked = { x: -18.6, y: apron, z: -17.6, yaw: 2.9, paint: 4.0 }
let lamp = { x: -14.6, y: 6.6, z: -19.0 }
let lampPost = Kit.box(lamp.x, 0.0, lamp.z, 0.16, lamp.y + 0.3, 0.16)
// Floodlights on the ground, aimed up at its back.
let flood = { x: 13.0, y: 0.7, z: -18.5 }
let roundScene: Scene.t = Scene.group([
  Kit.painted(grey(0.34), fences |> List.concatMap((f) => f.bars)),
  Kit.picture(Asset.texture("telescope-sign.png"), 5.4, 1.5, fenceZ - 0.08, 2.4, 1.0),
  Cars.sceneOf(car),
  Kit.steel(grey(0.36), [lampPost, Kit.bar(0.09, v(lamp.x, lamp.y + 0.2, lamp.z), v(lamp.x, lamp.y + 0.2, lamp.z + 1.4)), Kit.box(lamp.x, lamp.y + 0.1, lamp.z + 1.5, 0.3, 0.14, 0.8)]),
  Kit.glowing(c(1.0, 0.76, 0.44), [Kit.box(lamp.x, lamp.y + 0.07, lamp.z + 1.5, 0.22, 0.04, 0.62)]),
  Kit.painted(grey(0.06), [-0.6, 0.6] |> List.map((dx) => Kit.box(flood.x + dx, 0.0, flood.z, 0.7, 0.5, 0.5))),
  Kit.glowing(c(0.86, 0.90, 1.0), [-0.6, 0.6] |> List.map((dx) => Kit.box(flood.x + dx, 0.5, flood.z, 0.58, 0.03, 0.38))),
])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([mount, pitScene, standScene, hutScene, roundScene]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.46), yard), shaft,
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(hut.x, apron + 0.010, hut.z, 9.0, 6.6, 0.0), Kit.laid(stand.x, apron + 0.010, stand.z, 5.0, 4.0, 0.0), Cars.shadeAt(apron + 0.012, car),
    ..sides |> List.map((s) => Kit.laid(s * rail, apron + 0.011, dish.z, 5.4, 20.0, 0.0))]),
])
let solids: List<Parks.Turned> = List.flatten([yard, [hutBox, floor, steps.ramp, lampPost, Cars.solidOf(car)], trucks, track, kerb, standPosts, railings |> List.map((r) => r.solid), fences |> List.map((f) => f.solid),
  [Kit.box(flood.x, 0.0, flood.z, 1.9, 0.5, 0.5)]])
let lights: List<Kit.Lamp> = [
  { x: dish.x, y: 2.6, z: dish.z, r: 0.35, g: 0.90, b: 1.0, intensity: 2.2, range: 34.0 },
  { x: lamp.x, y: 6.4, z: -17.5, r: 1.0, g: 0.72, b: 0.40, intensity: 1.1, range: 17.0 },
  { x: -9.4, y: 1.7, z: -13.4, r: 1.0, g: 0.84, b: 0.54, intensity: 0.7, range: 8.0 },
  { x: flood.x, y: flood.y, z: flood.z, r: 0.80, g: 0.86, b: 1.0, intensity: 1.4, range: 44.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: rising, solids: solids, lights: lights, live: Kit.steady, view: (4.0, -37.0, -0.10, 0.26) }
