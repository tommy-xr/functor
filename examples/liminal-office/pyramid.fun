// A stepped pyramid whose capstone never came down. Its door is too tall for
// anyone, and what is behind it is an office corridor.
//
// One site (kit.fun): all that stands still is one model, the capstone another.
// pyramid.mjs makes what lines the corridor.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let size: Kit.Plot = { w: 50.0, d: 56.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.pyramid)
let sides = [-1.0, 1.0]
let noise = Furniture.noise
let amber = c(1.0, 0.66, 0.30)
let stone = c(0.60, 0.55, 0.50)

// ---- The steps ------------------------------------------------------------------------------

// `count` of them about (0, middle), each `rise` up and `going` in.
let middle = 4.0
let base = 44.0
let count = 9.0
let rise = 3.2
let going = 2.2
let wide = (k: float): float => base - 2.0 * going * k
let front = middle - base / 2.0
let top = count * rise
// The way in, through the first two: this wide, and this far.
let door = { w: 2.6, h: 2.0 * rise, inner: front + 6.0, end: front + 17.0 }
let tierOf = (k: float): Parks.Turned => Kit.box(0.0, k * rise, middle, wide(k), rise, wide(k))
let tiers = List.range(count) |> List.concatMap((k) => if k > 1.5 then [tierOf(k)] else
  let w = (wide(k) - door.w) / 2.0 in
  let back = middle + wide(k) / 2.0 in
  [Kit.box(0.0, k * rise, (door.end + back) / 2.0, door.w, rise, back - door.end),
   ..sides |> List.map((s) => Kit.box(s * (door.w + w) / 2.0, k * rise, middle, w, rise, wide(k)))])
// A course that stands out over each riser; the first two stop at the door.
let lips = List.range(count) |> List.concatMap((k) =>
  let (y, w, at) = ((k + 1.0) * rise - 0.32, wide(k) + 0.36, wide(k) / 2.0) in
  let long = Kit.box(0.0, y, middle + at, w, 0.32, 0.36) in
  let faces = if k > 1.5 then [Kit.box(0.0, y, middle - at, w, 0.32, 0.36)]
    else let half = (w - 4.6) / 2.0 in sides |> List.map((s) => Kit.box(s * (4.6 + half) / 2.0, y, middle - at, half, 0.32, 0.36)) in
  List.append(faces, [long, ..sides |> List.map((s) => Kit.box(s * at, y, middle, 0.36, 0.32, w))]))
// What is on a face looking south, at (x, y) from the middle of step `k`'s
// riser, carried round to all four.
let onFaces = (k: float, on: (float) => List<Parks.Turned>): List<Parks.Turned> => List.range(4.0) |> List.concatMap((q) =>
  on(q) |> List.map((b) =>
    let (x, z) = Block.turn(90.0 * q, b.x, b.z - wide(k) / 2.0) in
    { b with x: x, y: b.y + (k + 0.5) * rise, z: z + middle, yaw: b.yaw + q * Math.pi / 2.0 }))
let atDoor = (k: float, q: float, x: float, w: float): bool => q == 0.0 && k < 2.5 && Math.abs(x) < w / 2.0 + 2.8
// Buttresses, and slabs of seeded sizes, set to a grid so they read as built.
let buttresses = List.range(count) |> List.concatMap((k) => onFaces(k, (q) => List.range(7.0) |> List.concatMap((b) =>
  let x = (b - 3.0) * wide(k) / 7.0 in if atDoor(k, q, x, 0.7) then [] else [Kit.box(x, 0.0 - rise / 2.0, -0.2, 0.7, rise - 0.32, 0.5)])))
let cell = 0.4
let slabs = List.range(count) |> List.concatMap((k) => onFaces(k, (q) => List.range(16.0 - k) |> List.concatMap((i) =>
  let r = (n: float) => noise(311.0 * k + 97.0 * q + 13.0 * i + n) in
  let w = cell * (1.0 + Math.floor(5.0 * r(1.0) * r(2.0))) in
  let h = cell * (1.0 + Math.floor(5.0 * r(3.0))) in
  let x = cell * Math.round((r(4.0) - 0.5) * (wide(k) - 3.0 - w) / cell) in
  let y = cell * Math.round((r(5.0) - 0.5) * (rise - 0.6 - h) / cell) in
  if atDoor(k, q, x, w) then [] else [Kit.box(x, y - h / 2.0 - 0.1, -0.06, w - 0.03, h - 0.03, 0.1 + 0.36 * r(6.0))])))
// Writing nobody can read: a stroke or two a letter, along (x, y).
let letters = (seed: float, n: float, high: float): List<Parks.Turned> => List.range(n) |> List.concatMap((k) =>
  let r = (i: float) => noise(seed + 11.0 * k + i) in
  let x = (k - (n - 1.0) / 2.0) * high * 1.5 in
  let stroke = (dx: float, dy: float, w: float, h: float) => Kit.box(x + dx * high, (dy - h / 2.0) * high, 0.0, w * high, h * high, 0.06) in
  if r(0.0) < 0.15 then [] else List.flatten([
    [stroke(-0.35 + 0.7 * Math.floor(2.0 * r(1.0)), 0.0, 0.16, 1.0)],
    if r(2.0) < 0.7 then [stroke(0.0, -0.4 + 0.4 * Math.floor(3.0 * r(3.0)), 0.8, 0.16)] else [],
    if r(4.0) < 0.45 then [stroke(0.0, 0.42, 0.8, 0.16)] else [],
    if r(5.0) < 0.35 then [stroke(0.12, 0.0, 0.2, 0.2)] else []]))
let written = [3.0, 5.0, 7.0] |> List.concatMap((k) => onFaces(k, (q) => letters(41.0 * k + 7.0 * q, 24.0 - 2.4 * k, 0.75) |> List.map(Kit.shift(0.0, 0.1, -0.56))))
let tierScene: Scene.t = Scene.group([
  Kit.skinned(Kit.concreteTexture, rise, stone, tiers),
  Kit.skinned(Kit.concreteTexture, rise, c(0.52, 0.47, 0.43), List.append(lips, buttresses)),
  Kit.skinned(Kit.concreteTexture, 2.4, c(0.46, 0.42, 0.39), slabs),
  Kit.painted(grey(0.07), [3.0, 5.0, 7.0] |> List.concatMap((k) => onFaces(k, (_) => [Kit.box(0.0, -0.5, -0.4, (24.0 - 2.4 * k) * 1.125 + 0.8, 1.2, 0.24)]))),
  Kit.glowing(amber, List.append(written, [Kit.box(0.0, top, middle, 3.4, 0.05, 3.4)])),
])

// ---- The door, and what is behind it ----------------------------------------------------------

let frame = [Kit.box(0.0, door.h, front + 0.4, door.w + 2.0, 1.0, 2.2), ..sides |> List.map((s) => Kit.box(s * (door.w / 2.0 + 0.5), 0.0, front + 0.4, 1.0, door.h, 2.2))]
let ceiling = 2.7
let half = door.w / 2.0
let hallLong = door.end - door.inner
let hallMid = (door.end + door.inner) / 2.0
let cream = c(0.74, 0.70, 0.56)
let chair = { x: 0.80, z: door.inner + 2.2 }
let exit = { x: 0.0, z: door.end - 0.05 }
let doorScene: Scene.t = Scene.group([
  Kit.skinned(Kit.concreteTexture, rise, c(0.44, 0.40, 0.37), List.append(frame, [Kit.box(0.0, ceiling + 0.1, hallMid, door.w, door.h - ceiling - 0.1, hallLong)])),
  Kit.glowing(amber, List.append(sides |> List.map((s) => Kit.box(s * (half + 0.08), 0.0, front - 0.72, 0.1, door.h, 0.05)), [Kit.box(0.0, door.h - 0.02, front - 0.72, door.w + 0.26, 0.1, 0.05)])),
  Kit.glowing(amber, letters(5.0, 3.0, 0.5) |> List.map(Kit.shift(0.0, door.h + 0.5, front - 0.73))),
  // The corridor: carpet, tiles, lights left on but for one.
  Kit.skinned(Asset.texture("pyramid-carpet.png"), 1.2, c(0.90, 0.90, 0.90), [Kit.box(0.0, 0.0, hallMid, door.w, 0.04, hallLong)]),
  Kit.skinned(Asset.texture("pyramid-ceiling.png"), 0.6, c(0.86, 0.85, 0.78), [Kit.box(0.0, ceiling, hallMid, door.w, 0.1, hallLong)]),
  Kit.painted(cream, List.append(sides |> List.map((s) => Kit.box(s * (half - 0.02), 0.0, hallMid, 0.04, ceiling, hallLong)), [Kit.box(0.0, 0.0, door.end - 0.02, door.w, ceiling, 0.04)])),
  Kit.painted(c(0.20, 0.15, 0.11), sides |> List.map((s) => Kit.box(s * (half - 0.05), 0.04, hallMid, 0.03, 0.12, hallLong))),
  Kit.glowing(c(0.96, 0.98, 0.86), [1.6, 8.8] |> List.map((d) => Kit.box(0.0, ceiling - 0.02, door.inner + d, 0.6, 0.03, 1.2))),
  Kit.painted(grey(0.34), [Kit.box(0.0, ceiling - 0.02, door.inner + 5.2, 0.6, 0.03, 1.2)]),
  // Doors to other offices, shut; and the way out, which isn't one.
  Kit.painted(c(0.30, 0.18, 0.10), [Kit.box(exit.x, 0.04, exit.z - 0.02, 0.96, 2.08, 0.05), ..[(-1.0, 3.0), (1.0, 5.4), (-1.0, 7.8)] |> List.map((e) => let (s, d) = e in Kit.box(s * (half - 0.05), 0.04, door.inner + d, 0.05, 2.08, 0.96))]),
  Kit.steel(grey(0.6), [Kit.box(0.38, 1.0, exit.z - 0.08, 0.12, 0.04, 0.06), ..[(-1.0, 3.38), (1.0, 5.78), (-1.0, 8.18)] |> List.map((e) => let (s, d) = e in Kit.box(s * (half - 0.11), 1.0, door.inner + d, 0.06, 0.04, 0.12))]),
  Kit.picture(Asset.texture("pyramid-exit.png"), 0.0, 2.36, exit.z - 0.03, 0.56, 0.24),
  // A chair, facing the wall.
  Kit.painted(c(0.16, 0.20, 0.26), [Kit.box(chair.x, 0.42, chair.z, 0.46, 0.07, 0.46), Kit.box(chair.x - 0.2, 0.49, chair.z, 0.05, 0.46, 0.46)]),
  Kit.painted(grey(0.12), sides |> List.concatMap((a) => sides |> List.map((b) => Kit.box(chair.x + 0.2 * a, 0.04, chair.z + 0.2 * b, 0.03, 0.4, 0.03)))),
])

// ---- The capstone ---------------------------------------------------------------------------

let cap = { w: 8.0, h: 7.6, y: top + 4.2 }
let point: Scene.t = Rounds.turned(4.0, [(0.5, -0.5), (0.0, 0.5)])
let capModel: Model.t = Model.fromScene(Scene.group([
  Kit.covered(point, Kit.concreteTexture, rise, c(0.24, 0.22, 0.25), [Parks.turned(0.0, 0.0, 0.0, cap.h, cap.w * Math.sqrt(2.0), cap.w * Math.sqrt(2.0), Math.pi / 4.0)]),
  Kit.glowing(amber, [Kit.box(0.0, -0.05, 0.0, cap.w - 1.2, 0.06, cap.w - 1.2)]),
  Kit.painted(grey(0.07), List.append([-2.4, -0.8, 0.8, 2.4] |> List.map((x) => Kit.box(x, -0.09, 0.0, 0.16, 0.05, cap.w - 1.0)), [-2.4, -0.8, 0.8, 2.4] |> List.map((z) => Kit.box(0.0, -0.09, z, cap.w - 1.0, 0.05, 0.16)))),
]))
// Blocks that came away with it, and hang about it.
let strays: Model.t = Model.fromScene(Kit.skinned(Kit.concreteTexture, rise, stone, List.range(9.0) |> List.map((k) =>
  let (a, r) = (0.7 * k + noise(k), 3.6 + 3.0 * noise(k + 20.0)) in
  let w = 0.5 + 0.9 * noise(k + 40.0) in
  { Parks.turned(r * Math.sin(a), r * Math.cos(a), 0.4 + 3.4 * noise(k + 60.0), 0.4 + 3.4 * noise(k + 60.0) + 0.7 * w, w, w, 2.0 * a) with tilt: 0.7 * (noise(k + 80.0) - 0.5) })))
let moving = (tts: float): Scene.t => Scene.group([
  Scene.modelOf(capModel) |> Scene.translate(v(0.0, cap.y + 0.3 * Math.sin(0.5 * tts), middle)),
  Scene.modelOf(strays) |> Scene.rotateY(Angle.radians(0.04 * tts)) |> Scene.translate(v(0.0, top + 0.25 * Math.sin(0.5 * tts + 1.0), middle)),
])

// ---- The way up to it -------------------------------------------------------------------------

let posts = [-21.4, -24.8] |> List.concatMap((z) => sides |> List.map((s) => Kit.box(4.4 * s, 0.0, z, 0.8, 3.0, 0.8)))
let floods = sides |> List.map((s) => Kit.box(14.0 * s, 0.0, -23.5, 0.8, 0.5, 0.6))
let roundScene: Scene.t = Scene.group([
  Kit.skinned(Kit.concreteTexture, rise, c(0.36, 0.33, 0.33), posts),
  Kit.covered(point, Kit.concreteTexture, rise, c(0.36, 0.33, 0.33), posts |> List.map((b) => Parks.turned(b.x, b.z, 3.0, 3.6, 0.8 * Math.sqrt(2.0), 0.8 * Math.sqrt(2.0), Math.pi / 4.0))),
  Kit.glowing(amber, posts |> List.indexedMap((i, b) => List.range(3.0) |> List.concatMap((j) => letters(17.0 * i + 5.0 * j, 1.0, 0.36) |> List.map(Kit.shift(b.x, 1.5 + 0.5 * j, b.z - 0.41)))) |> List.flatten),
  Kit.painted(grey(0.06), floods), Kit.glowing(c(1.0, 0.86, 0.66), floods |> List.map((b) => Kit.box(b.x, 0.5, b.z, 0.66, 0.03, 0.46))),
])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([tierScene, doorScene, roundScene]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.paving, c(0.46, 0.42, 0.39), yard),
  Kit.stains(Asset.texture("gas-shade.png"), List.append([Kit.laid(0.0, apron + 0.010, middle, base + 5.0, base + 5.0, 0.0)], posts |> List.map((b) => Kit.laid(b.x, apron + 0.011, b.z, 1.9, 1.9, 0.0)))),
])
let solids: List<Parks.Turned> = List.flatten([yard, tiers, frame, posts, floods, [Kit.box(chair.x, 0.0, chair.z, 0.46, 0.95, 0.46)]])
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 5.0, z: -16.4, r: 1.0, g: 0.68, b: 0.34, intensity: 1.3, range: 18.0 },
  { x: 0.0, y: 2.3, z: -10.0, r: 0.92, g: 1.0, b: 0.82, intensity: 0.9, range: 11.0 },
  { x: -14.0, y: 0.9, z: -23.5, r: 1.0, g: 0.74, b: 0.46, intensity: 1.5, range: 34.0 },
  { x: 14.0, y: 0.9, z: -23.5, r: 1.0, g: 0.74, b: 0.46, intensity: 1.5, range: 34.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (9.0, -56.0, -0.16, 0.20) }
