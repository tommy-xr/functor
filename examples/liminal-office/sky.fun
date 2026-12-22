// Pyramids hung upside down in the sky over the island: a backdrop, out of
// reach, so no colliders. island.mjs places them (`IslandLayout.sky`); each
// turns and bobs on its own clock. One mesh, instanced: two draws in all, the
// stone and its light.

let v = Vec3.make
let noise = Furniture.noise

// Tones: a one-texel-high palette, so shades cost no draw. The stone's are
// 0..5, the light's (unlit) 6 lit and 7 all but dead.
let tones = [(30.0, 29.0, 34.0), (38.0, 36.0, 43.0), (46.0, 44.0, 52.0), (55.0, 52.0, 61.0), (64.0, 61.0, 70.0), (74.0, 70.0, 80.0),
             (90.0, 240.0, 255.0), (34.0, 88.0, 96.0)]
let lit = 6.0
let dead = 7.0
let toneCount = List.length(tones)
let palette = Texture.fromPixels({ width: toneCount, height: 1.0, format: Texture.Rgb8, colorSpace: Texture.Srgb,
  pixels: Bytes.fromU8(tones |> List.concatMap((c) => let (r, g, b) = c in [r, g, b])) })

// A flat face: its corners counter-clockwise from outside, its normal.
type Face = { a: Vec3.t, b: Vec3.t, c: Vec3.t, d: Vec3.t, n: Vec3.t, tone: float }
// The faces of a side are built looking north at it (its outside to the
// south), then turned `k` quarters about y.
let turned = (k: float, p: Vec3.t): Vec3.t =>
  if k == 0.0 then p
  else if k == 1.0 then v(Vec3.z(p), Vec3.y(p), 0.0 - Vec3.x(p))
  else if k == 2.0 then v(0.0 - Vec3.x(p), Vec3.y(p), 0.0 - Vec3.z(p))
  else v(0.0 - Vec3.z(p), Vec3.y(p), Vec3.x(p))
let turnedFace = (k: float, f: Face): Face =>
  { a: turned(k, f.a), b: turned(k, f.b), c: turned(k, f.c), d: turned(k, f.d), n: turned(k, f.n), tone: f.tone }

// A south-facing rect at `z`, [x0, x1] × [y0, y1].
let front = (tone: float, z: float, x0: float, x1: float, y0: float, y1: float): Face =>
  { a: v(x1, y0, z), b: v(x0, y0, z), c: v(x0, y1, z), d: v(x1, y1, z), n: v(0.0, 0.0, -1.0), tone: tone }
// A block standing `deep` proud of the wall at `z`: all but its back and top
// (from the ground it is only seen from below).
let block = (tone: float, z: float, deep: float, x0: float, x1: float, y0: float, y1: float): List<Face> =>
  let f = z - deep in [
    front(tone, f, x0, x1, y0, y1),
    { a: v(x0, y0, z), b: v(x0, y0, f), c: v(x1, y0, f), d: v(x1, y0, z), n: v(0.0, -1.0, 0.0), tone: tone },
    { a: v(x0, y0, f), b: v(x0, y0, z), c: v(x0, y1, z), d: v(x0, y1, f), n: v(-1.0, 0.0, 0.0), tone: tone },
    { a: v(x1, y0, z), b: v(x1, y0, f), c: v(x1, y1, f), d: v(x1, y1, z), n: v(1.0, 0.0, 0.0), tone: tone },
  ]

// ---- The pyramid, its tip at the origin ------------------------------------------

// Eight steps widening upward, parted under the sixth by a line of light.
let steps = 8.0
let rise = 2.2
let parting = 5.0
let gap = 0.7
let tipHeight = 3.0
let widthOf = (k: float): float => 3.2 + 2.8 * k
let baseOf = (k: float): float => tipHeight + rise * k + (if k >= parting then gap else 0.0)
let width = widthOf(steps - 1.0)
let height = baseOf(steps - 1.0) + rise

// Step `k`'s wall on one side, and that side's quarter of its underside.
let wallOf = (k: float): List<Face> =>
  let h = widthOf(k) / 2.0 in
  let y = baseOf(k) in [
    front(1.0, 0.0 - h, 0.0 - h, h, y, y + rise),
    { a: v(0.0, y, 0.0), b: v(0.0 - h, y, 0.0 - h), c: v(h, y, 0.0 - h), d: v(0.0, y, 0.0), n: v(0.0, -1.0, 0.0), tone: 0.0 },
  ]
// Plates in seeded sizes, snapped to a grid so they read as built.
let cell = 0.4
let platesOn = (side: float, k: float): List<Face> =>
  let w = widthOf(k) - 0.6 in
  List.range(4.0 + 2.0 * k) |> List.concatMap((i) =>
    let r = (j: float) => noise(1000.0 * side + 100.0 * k + 7.0 * i + j) in
    let (pw, ph) = if r(0.0) < 0.5 then (cell * (1.0 + Math.floor(4.0 * r(1.0))), cell * (1.0 + Math.floor(4.0 * r(2.0)))) else (cell * 0.35, cell * (2.0 + Math.floor(3.0 * r(2.0)))) in
    let x = cell * Math.round((r(3.0) - 0.5) * (w - pw) / cell) in
    let y = baseOf(k) + 0.1 + (rise - 0.2 - ph) * r(4.0) in
    block(Math.floor(6.0 * r(5.0)), 0.0 - widthOf(k) / 2.0, 0.08 + 0.26 * r(6.0), x - pw / 2.0, x + pw / 2.0, y, y + ph))
// Rods hanging from the ledges, a few of them long.
let rodsOn = (side: float): List<Face> => List.range(14.0) |> List.concatMap((i) =>
  let r = (j: float) => noise(5000.0 + 300.0 * side + 9.0 * i + j) in
  let k = 1.0 + Math.floor(7.0 * r(0.0)) in
  let x = (r(1.0) - 0.5) * widthOf(k) * 0.9 in
  let len = 0.6 + 3.4 * r(2.0) * r(3.0) in
  block(2.0, 0.7 - widthOf(k) / 2.0, 0.2, x - 0.1, x + 0.1, baseOf(k) - len, baseOf(k)))
// A line of writing nobody can read: up to four strokes a glyph, an unlit
// line now and then.
let writingOn = (side: float, k: float): List<Face> =>
  let size = 0.8 in
  let n = 5.0 + k in
  let tone = if noise(70.0 + 10.0 * side + k) < 0.65 then lit else dead in
  List.range(n) |> List.concatMap((i) =>
    let r = (j: float) => noise(8000.0 + 400.0 * side + 50.0 * k + 11.0 * i + j) in
    let x = (i - (n - 1.0) / 2.0) * size * 1.5 in
    let stroke = (dx: float, dy: float, w: float, h: float) =>
      let (cx, cy) = (x + dx * size, baseOf(k) + rise / 2.0 + dy * size) in
      front(tone, 0.0 - widthOf(k) / 2.0 - 0.36, cx - w * size / 2.0, cx + w * size / 2.0, cy - h * size / 2.0, cy + h * size / 2.0) in
    if r(0.0) < 0.15 then [] else List.flatten([
      [stroke(-0.35 + 0.7 * Math.floor(2.0 * r(1.0)), 0.0, 0.16, 1.0)],
      if r(2.0) < 0.7 then [stroke(0.0, -0.4 + 0.4 * Math.floor(3.0 * r(3.0)), 0.8, 0.16)] else [],
      if r(4.0) < 0.45 then [stroke(0.0, 0.42, 0.8, 0.16)] else [],
      if r(5.0) < 0.35 then [stroke(0.12, 0.0, 0.2, 0.2)] else []]))

// The last wall under the tip, a slope; and the lit tip, a spike.
let slope = (tone: float, h: float, y0: float, y1: float): Face =>
  { a: v(0.0, y0, 0.0), b: v(0.0 - h, y1, 0.0 - h), c: v(h, y1, 0.0 - h), d: v(0.0, y0, 0.0), n: Vec3.normalize(v(0.0, 0.0 - h, 0.0 - (y1 - y0))), tone: tone }
// A quarter of the flat top, for whoever looks down from a mountain.
let top: Face =
  let h = width / 2.0 in
  { a: v(0.0, height, 0.0), b: v(h, height, 0.0 - h), c: v(0.0 - h, height, 0.0 - h), d: v(0.0, height, 0.0), n: v(0.0, 1.0, 0.0), tone: 1.0 }
let stoneOf = (side: float): List<Face> => List.flatten([
  [top],
  [slope(0.0, widthOf(0.0) / 2.0, 0.0, tipHeight)],
  List.range(steps) |> List.concatMap((k) => List.append(platesOn(side, k), wallOf(k))),
  rodsOn(side)])
let lightOf = (side: float): List<Face> => List.flatten([
  [slope(lit, 0.4, -0.7, 0.5), front(lit, -6.5, -6.5, 6.5, baseOf(parting) - gap, baseOf(parting))],
  writingOn(side, 3.0), writingOn(side, 6.0)])
let around = (of: (float) => List<Face>): List<Face> =>
  List.range(4.0) |> List.concatMap((side) => of(side) |> List.map(turnedFace(side)))

let stone = around(stoneOf)
let light = around(lightOf)
let faces = List.append(light, stone)
let pyramid =
  let flat = (p: Vec3.t) => [Vec3.x(p), Vec3.y(p), Vec3.z(p)] in
  let group = (first: float, count: float, unlit: bool) =>
    { first: 2.0 * first, count: 2.0 * count, texture: Option.Some(palette), unlit: unlit, emissive: 0.0 } in
  Scene.modelOf(Model.static({
    positions: Bytes.fromF32le(faces |> List.concatMap((f) => List.concatMap(flat, [f.a, f.b, f.c, f.d]))),
    normals: Bytes.fromF32le(faces |> List.concatMap((f) => let n = flat(f.n) in List.flatten([n, n, n, n]))),
    uvs: Bytes.fromF32le(faces |> List.concatMap((f) => let u = (f.tone + 0.5) / toneCount in [u, 0.5, u, 0.5, u, 0.5, u, 0.5])),
    uvs2: Bytes.fromF32le([]),
    triangles: Building.quadTriangles(List.length(faces)),
    groups: [group(0.0, List.length(stone), false), group(List.length(stone), List.length(light), true)],
    lightmap: Option.None }))

// ---- The flock -------------------------------------------------------------------

type Hung = { x: float, y: float, z: float, size: float, yaw: float, spin: float, phase: float }
let bob = 0.8 // m, either way
let bobRate = 0.35 // radians a second
let tipOf = (p: Hung, tts: float): Vec3.t =>
  v(p.x, p.y + Vec3.y(Island.offset) + bob * Math.sin(bobRate * tts + p.phase), p.z)
let at = (p: Hung, tts: float): Instance.t =>
  Instance.at(tipOf(p, tts)) |> Instance.scale(p.size) |> Instance.rotateY(Angle.degrees(p.yaw + p.spin * tts))
// Those that reach inside the fog's end, `far`: a sphere round each, a metre
// over for its plates and bob.
let bound = Math.hypot(height / 2.0, width * Math.sqrt(0.5))
let shown = (eye: Vec3.t, far: float): List<Hung> => IslandLayout.sky |> List.filter((p) =>
  let middle = v(p.x, p.y + Vec3.y(Island.offset) + p.size * height / 2.0, p.z) in
  Vec3.length(middle |> Vec3.sub(eye)) < far + p.size * bound + 1.0)
let scene = (eye: Vec3.t, far: float, tts: float): Scene.t =>
  pyramid |> Scene.instanced(shown(eye, far) |> List.map((p) => at(p, tts)))

// ---- Checks ----------------------------------------------------------------------

// The mesh stays small: every pyramid within the fog draws all of it.
expect 2.0 * List.length(faces) < 5000.0
// Far enough over the town's ground to clear its roofs.
expect IslandLayout.sky |> List.all((p) => p.y + Vec3.y(Island.offset) - 0.7 * p.size - bob >= Island.groundY + 34.0)
// From the middle of town several show, even by night.
expect List.length(shown(v(-12.0, 1.7, -12.0), Island.reach.night)) >= 5.0
