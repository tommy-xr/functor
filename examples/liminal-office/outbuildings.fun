// The small buildings scattered about the island, off its roads and out in
// its fields: storage units, one with its door up; phone booths; a garage
// with no house; photo booths; sheds; and pump houses. Someone is always
// expected at them, and never there.
//
// Built as the roadside sites are (kit.fun), each kind once, fronts to the
// south. island.mjs places them (`outbuildings`); outbuildings.mjs paints the
// out-*.png. They're too small to be worth painting into the night map.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let sides = [-1.0, 1.0]
// Every pad reaches this far down: past the most a plot's ground falls (island.mjs's `SMALL_RELIEF`).
let sink = 0.8
let apron = Kit.apron
let stucco = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => Kit.clad(Finishes.stucco, tint, bs)
let wood = c(0.20, 0.13, 0.08)
let shade = (is: List<Instance.t>): Scene.t => Kit.stains(Asset.texture("gas-shade.png"), is)
let lampOf = (x: float, y: float, z: float, tint: (float, float, float), intensity: float, range: float): Kit.Lamp =>
  let (r, g, b) = tint in { x: x, y: y, z: z, r: r, g: g, b: b, intensity: intensity, range: range }
let warm = (1.0, 0.76, 0.46)
let cold = (0.80, 0.92, 1.0)
let red = (1.0, 0.16, 0.10)
let kindOf = (size: Kit.Plot, still: Scene.t, marks: Scene.t, solids: List<Parks.Turned>, lights: List<Kit.Lamp>): Kit.Kind => {
  size: size, still: Model.fromScene(Scene.group([Kit.concrete(grey(0.56), [Kit.slab(size, sink)]), still])), marks: marks, moving: (_) => Scene.group([]),
  solids: [Kit.slab(size, sink), ..solids], lights: lights, live: Kit.steady, view: (0.0, 0.0 - size.d / 2.0 - 7.0, 0.0, 0.05) }
// A gabled roof's two slopes and its cap, its ridge along z: `half` its span, `eave` high, risen `rise`.
let roof = (half: float, eave: float, rise: float, z0: float, z1: float): List<Parks.Turned> =>
  let (z, long) = ((z0 + z1) / 2.0, z1 - z0 + 0.36) in
  [box(0.0, eave + rise - 0.02, z, 0.16, 0.07, long), ..sides |> List.map((s) =>
    Parks.beam(v(s * (half + 0.18), eave - 0.18 * rise / half, z), v(0.0, eave + rise, z), long, 0.07))]
// The gable under it, `z0` to `z1`.
let gable = (half: float, eave: float, rise: float, z0: float, z1: float): Scene.t =>
  Cars.loft([z0, z1] |> List.map((z) => [v(half, eave, z), v(0.0, eave + rise, z), v(0.0 - half, eave, z)]))

// Ten bars round (x, y, z), upright, `r` out and `w` thick.
let ring = (at: Vec3.t, r: float, w: float): List<Parks.Turned> =>
  let on = (a: float): Vec3.t => at |> Vec3.add(Rounds.out(r, 0.0, a)) in Rounds.around(10.0) |> List.map((a) => Kit.bar(w, on(a), on(a + 0.2 * Math.pi)))

// ---- Storage units ---------------------------------------------------------------------------

// Five in a row. The middle one's is up: it's somebody's bedroom.
let units: Kit.Kind =
  let (pitch, front, back, tall) = (3.1, -0.6, 4.0, 2.95) in
  let (deep, middle) = (back - front, (front + back) / 2.0) in
  let half = 2.5 * pitch in
  let orange = c(0.60, 0.22, 0.035) in
  let shut = [-2.0, -1.0, 1.0, 2.0] |> List.map((k) => k * pitch) in
  let bed = box(-0.62, 0.0, back - 1.25, 1.35, 0.5, 2.0) in
  let stand = box(0.42, 0.0, back - 0.45, 0.46, 0.55, 0.42) in
  let walls = List.flatten([sides |> List.map((s) => box(s * pitch / 2.0, 0.0, middle, 0.22, tall, deep)), [box(0.0, 0.0, back - 0.05, pitch, tall, 0.1)]]) in
  let still = Scene.group([
    // The row: its ends and back, piers and header, then the doors.
    Kit.clad(Finishes.splitface, c(0.50, 0.46, 0.40), List.flatten([
      sides |> List.map((s) => box(s * half, 0.0, middle, 0.24, tall, deep)), [box(0.0, 0.0, back + 0.06, 2.0 * half + 0.24, tall, 0.12)],
      List.range(6.0) |> List.map((k) => box((k - 2.5) * pitch, 0.0, front, 0.36, 2.35, 0.24))])),
    Kit.clad(Finishes.fascia, c(0.58, 0.56, 0.50), [box(0.0, 2.35, front, 2.0 * half + 0.36, 0.72, 0.30)]),
    Kit.clad(Finishes.roofing, grey(0.22), [box(0.0, tall, middle - 0.1, 2.0 * half + 0.6, 0.10, deep + 0.6)]),
    // (A tile that five doors don't repeat.)
    Kit.skinned(Kit.steelTexture, 5.3, orange, shut |> List.map((x) => box(x, 0.0, front + 0.06, pitch - 0.3, 2.4, 0.06))),
    Kit.painted(c(0.30, 0.10, 0.015), shut |> List.concatMap((x) => List.range(15.0) |> List.map((k) => box(x, 0.14 + 0.15 * k, front + 0.025, pitch - 0.36, 0.022, 0.02)))),
    Kit.steel(grey(0.5), shut |> List.concatMap((x) => [box(x, 0.03, front + 0.01, pitch - 0.36, 0.06, 0.04), box(x + 0.9, 0.42, front - 0.005, 0.22, 0.07, 0.04)])),
    Kit.painted(c(0.45, 0.33, 0.08), shut |> List.map((x) => box(x + 0.97, 0.33, front - 0.03, 0.07, 0.10, 0.035))),
    // The middle one's, rolled up.
    Kit.steel(orange, [box(0.0, 2.16, front + 0.2, pitch - 0.3, 0.24, 0.26)]),
    Kit.picture(Asset.texture("out-storage.png"), 0.0, 2.71, front - 0.16, 3.2, 0.48),
    // Indoors: papered, carpeted, the bed made and its corner turned down.
    stucco(c(0.44, 0.40, 0.30), walls), Kit.painted(c(0.36, 0.33, 0.28), [box(0.0, 2.5, middle + 0.2, pitch, 0.05, deep - 0.4)]),
    Kit.painted(c(0.16, 0.20, 0.17), [box(0.0, 0.0, middle + 0.1, pitch - 0.2, 0.035, deep - 0.3)]),
    Kit.painted(c(0.30, 0.09, 0.08), [box(0.35, 0.036, 1.1, 1.3, 0.012, 1.7)]),
    Kit.painted(wood, [stand, box(bed.x, 0.0, back - 0.16, 1.5, 1.05, 0.08), box(bed.x, 0.12, bed.z, 1.42, 0.16, 2.02), box(1.05, 0.0, 1.1, 0.42, 0.78, 1.1)]),
    stucco(c(0.66, 0.64, 0.58), [box(bed.x, 0.28, bed.z, 1.32, 0.22, 1.98), box(bed.x, 0.50, back - 0.5, 0.95, 0.12, 0.40), box(bed.x + 0.36, 0.51, bed.z + 0.22, 0.62, 0.035, 0.42)]),
    stucco(c(0.16, 0.24, 0.36), [box(bed.x, 0.40, bed.z - 0.33, 1.42, 0.115, 1.38)]),
    Kit.painted(c(0.34, 0.20, 0.12), sides |> List.map((s) => box(0.36 + 0.07 * s, 0.05, back - 1.15, 0.10, 0.07, 0.26))),
    Kit.painted(grey(0.05), [box(stand.x, 0.55, stand.z, 0.05, 0.22, 0.05), box(1.05, 0.78, 1.1, 0.30, 0.34, 0.46)]),
    Kit.glowing(c(1.0, 0.80, 0.50), [box(stand.x, 0.76, stand.z, 0.26, 0.24, 0.26)]),
    Kit.picture(Asset.texture("motel-picture.png"), bed.x, 1.62, back - 0.12, 0.80, 0.60),
  ]) in
  let solids = List.flatten([walls, [bed, stand, box(1.05, 0.0, 1.1, 0.42, 1.12, 1.1), box(0.0, 2.1, front + 0.1, pitch, 0.9, 0.4)],
    sides |> List.map((s) => box(s * 1.55 * pitch, 0.0, middle, 2.0 * pitch, tall, deep + 0.2))]) in
  kindOf({ w: 17.5, d: 11.0 }, still, shade([Kit.laid(0.0, apron + 0.012, front - 0.35, 2.0 * half + 1.4, 1.3, 0.0)]), solids,
    [lampOf(0.42, 1.25, 2.9, warm, 1.3, 7.0), lampOf(0.0, 2.5, front - 1.8, warm, 0.7, 9.0)])

// ---- A phone booth -------------------------------------------------------------------------------

// Lit, its receiver off the hook.
let booth: Kit.Kind =
  let (half, tall, z) = (0.52, 2.30, 0.2) in
  let blue = c(0.07, 0.13, 0.24) in
  let cord = (t: float): Vec3.t => v(-0.10 - 0.05 * Math.sin(Math.pi * t), 1.18 - 0.66 * t, z + 0.24 - 0.10 * Math.sin(Math.pi * t)) in
  let still = Scene.group([
    Kit.steel(blue, List.flatten([
      sides |> List.concatMap((sx) => sides |> List.map((sz) => box(sx * half, 0.0, z + sz * half, 0.08, tall, 0.08))),
      sides |> List.concatMap((sx) => [0.05, 0.62, 2.12] |> List.map((y) => box(sx * half, y, z, 0.05, 0.07, 2.0 * half))),
      [0.05, 0.62, 2.12] |> List.map((y) => box(0.0, y, z + half, 2.0 * half, 0.07, 0.05)),
      [box(0.0, 2.12, z - half, 2.0 * half, 0.07, 0.05), box(0.0, tall, z, 1.22, 0.30, 1.22), box(0.0, tall + 0.30, z, 1.06, 0.06, 1.06)],
      sides |> List.map((sx) => box(sx * half, 0.10, z, 0.03, 0.52, 2.0 * half)), [box(0.0, 0.10, z + half, 2.0 * half, 0.52, 0.03)]])),
    Kit.concrete(grey(0.62), [box(0.0, 0.0, z, 1.24, 0.06, 1.24)]),
    Kit.glowing(c(0.86, 0.95, 1.0), [box(0.0, tall - 0.05, z, 0.72, 0.05, 0.72)]),
    Kit.picture(Asset.texture("out-phone.png"), 0.0, tall + 0.15, z - 0.615, 1.05, 0.22),
    Kit.picture(Asset.texture("out-phone.png"), 0.0, 0.0, 0.0, 1.05, 0.22) |> Scene.rotateY(180deg) |> Scene.translate(v(0.0, tall + 0.15, z + 0.615)),
    // The telephone, on a back board; then its cord, and the receiver at the end of it.
    Kit.steel(grey(0.42), [box(0.0, 0.62, z + half - 0.02, 0.62, 1.10, 0.03), box(-0.02, 1.02, z + 0.38, 0.30, 0.52, 0.18), box(0.0, 0.88, z + 0.34, 0.60, 0.04, 0.28)]),
    Kit.painted(grey(0.03), List.flatten([
      [box(-0.02, 1.40, z + 0.285, 0.24, 0.08, 0.02), box(-0.12, 1.30, z + 0.26, 0.06, 0.05, 0.05)],
      List.range(9.0) |> List.map((k) => Kit.bar(0.018, cord(k / 9.0), cord((k + 1.0) / 9.0))),
      [box(-0.10, 0.30, z + 0.24, 0.045, 0.22, 0.05), box(-0.10, 0.48, z + 0.215, 0.06, 0.06, 0.08), box(-0.10, 0.28, z + 0.215, 0.06, 0.06, 0.08)]])),
    Kit.painted(grey(0.62), List.range(12.0) |> List.map((k) => box(-0.02 + 0.055 * (Math.mod(k, 3.0) - 1.0), 1.10 + 0.055 * Math.floor(k / 3.0), z + 0.285, 0.035, 0.035, 0.02))),
  ]) in
  let solids = List.flatten([sides |> List.map((s) => box(s * half, 0.0, z, 0.08, tall, 2.0 * half + 0.08)), [box(0.0, 0.0, z + 0.42, 2.0 * half, tall, 0.28), box(0.0, 0.0, z, 1.24, 0.06, 1.24), box(0.0, tall - 0.05, z, 1.22, 0.4, 1.22)]]) in
  kindOf({ w: 3.2, d: 3.2 }, still, shade([Kit.laid(0.0, apron + 0.012, z, 2.0, 2.0, 0.0)]), solids, [lampOf(0.0, 2.05, z - 0.25, cold, 1.5, 9.0)])

// ---- A garage --------------------------------------------------------------------------------------

// Its door is up and the car's lights are on. There is no house.
let garage: Kit.Kind =
  let (half, eave, rise, z0, z1) = (2.3, 2.45, 1.05, 0.2, 7.0) in
  let middle = (z0 + z1) / 2.0 in
  let car: Cars.Parked = { x: 0.0, y: apron, z: 3.6, yaw: 0.0, paint: 2.0 } in
  let cream = c(0.60, 0.57, 0.48) in
  let hoop = { x: 0.0, y: 2.62, z: z0 - 0.35 } in
  let shell = List.append(sides |> List.map((s) => box(s * half, 0.0, middle, 0.14, eave, z1 - z0)), [box(0.0, 0.0, z1, 2.0 * half + 0.14, eave, 0.14)]) in
  let jambs = sides |> List.map((s) => box(s * (half - 0.22), 0.0, z0, 0.58, eave, 0.14)) in
  let still = Scene.group([
    Kit.clad(Finishes.clapboard, cream, List.flatten([shell, jambs, [box(0.0, 2.15, z0, 2.0 * half, 0.30, 0.14)]])),
    gable(half + 0.07, eave, rise, z0 - 0.07, z1 + 0.07) |> Scene.lit(cream),
    Kit.clad(Finishes.roofing, c(0.17, 0.14, 0.13), roof(half, eave, rise, z0, z1)),
    // The door, up under the ceiling.
    Kit.painted(c(0.56, 0.55, 0.50), [box(0.0, 2.10, z0 + 1.5, 3.8, 0.05, 2.5)]),
    // What's on the back wall, and a freezer, humming.
    Kit.painted(wood, [box(-1.0, 1.35, z1 - 0.28, 2.0, 0.04, 0.35), box(-1.0, 1.75, z1 - 0.28, 2.0, 0.04, 0.35)]),
    Kit.painted(c(0.32, 0.10, 0.06), [box(-1.6, 1.39, z1 - 0.28, 0.22, 0.24, 0.22), box(-0.4, 1.79, z1 - 0.28, 0.40, 0.18, 0.26)]), Kit.painted(c(0.10, 0.20, 0.24), [box(-1.1, 1.39, z1 - 0.28, 0.34, 0.20, 0.26), box(-1.4, 1.79, z1 - 0.28, 0.24, 0.28, 0.24)]),
    Kit.steel(grey(0.70), [box(1.45, 0.0, z1 - 0.50, 1.3, 0.90, 0.7)]),
    Cars.sceneOf(car),
    Kit.glowing(c(1.0, 0.05, 0.03), sides |> List.map((s) => box(0.60 * s, 0.63 + apron, car.z - 2.41, 0.38, 0.12, 0.04))),
    Kit.glowing(c(1.0, 0.93, 0.74), List.append(sides |> List.map((s) => box(0.60 * s, 0.57 + apron, car.z + 2.40, 0.34, 0.11, 0.05)), [box(0.0, 0.70, car.z - 2.40, 0.2, 0.02, 0.03)])),
    // A hoop over it, and the ball.
    Kit.painted(grey(0.75), [box(0.0, hoop.y, z0 - 0.12, 0.95, 0.65, 0.04)]),
    Kit.painted(c(0.50, 0.13, 0.03), ring(v(hoop.x, hoop.y + 0.08, hoop.z), 0.22, 0.022)),
    Rounds.ball |> Scene.scale(0.24) |> Scene.lit(c(0.48, 0.18, 0.05)) |> Scene.translate(v(1.5, apron + 0.12, -3.6)),
  ]) in
  let solids = List.flatten([shell, jambs, roof(half, eave, rise, z0, z1), [Cars.solidOf(car), box(1.45, 0.0, z1 - 0.50, 1.3, 0.90, 0.7), box(0.0, 2.10, z0 + 1.2, 4.2, 0.5, 2.6)]]) in
  let marks = Scene.group([shade([Cars.shadeAt(apron + 0.012, car)]),
    Kit.stains(Asset.texture("gas-oil.png"), [Kit.laid(0.2, apron + 0.006, -2.6, 1.5, 1.7, 0.4), Kit.laid(-0.3, apron + 0.007, -4.6, 0.8, 0.8, 1.9)])]) in
  kindOf({ w: 5.4, d: 14.6 }, still, marks, solids, [lampOf(0.0, 0.7, 0.6, red, 1.7, 8.0), lampOf(0.0, 1.2, z1 - 0.55, warm, 1.2, 7.0)])

// ---- A photo booth ------------------------------------------------------------------------------------

// Its curtain drawn, and a pair of shoes under it. The last strip is of no one.
let photos: Kit.Kind =
  let (w, z0, z1, tall) = (1.9, -0.1, 0.75, 1.95) in
  let middle = (z0 + z1) / 2.0 in
  let ivory = c(0.62, 0.57, 0.46) in
  let open = 0.92 in // the curtain's half, at the viewer's left
  let still = Scene.group([
    Kit.covered(Scene.cube(), Kit.paintTexture, 2.0, ivory, [box(-0.46, 0.05, middle, w - open, tall, z1 - z0), box(0.0, 0.05, z1 - 0.02, w, tall, 0.04), box(w / 2.0 - 0.02, 0.05, middle, 0.04, tall, z1 - z0), box(0.46, 1.90, middle, open + 0.06, 0.10, z1 - z0)]),
    Kit.painted(c(0.36, 0.05, 0.06), [box(0.0, 0.0, middle, w + 0.04, 0.07, z1 - z0 + 0.04), box(-0.46, 0.62, z0 - 0.012, w - open + 0.01, 0.09, 0.02)]),
    Kit.painted(grey(0.10), [box(0.46, 0.05, middle, open, 0.035, z1 - z0), box(0.46, 0.07, middle + 0.12, 0.06, 0.45, 0.06)]), Rounds.turned(12.0, [(0.17, 0.52), (0.17, 0.57)]) |> Scene.lit(grey(0.06)) |> Scene.translate(v(0.46, 0.0, middle + 0.12)),
    // The curtain, in folds, short of the floor; light over it.
    stucco(c(0.42, 0.045, 0.06), List.range(11.0) |> List.map((k) => box(0.06 + 0.083 * k, 0.50, z0 + 0.05 + (if Math.mod(k, 2.0) == 0.0 then 0.0 else 0.035), 0.086, 1.36, 0.035))),
    Kit.steel(grey(0.7), [box(0.46, 1.86, z0 + 0.06, open, 0.025, 0.025)]),
    Kit.painted(c(0.24, 0.13, 0.07), sides |> List.concatMap((s) => [box(0.46 + 0.11 * s, 0.085, z0 + 0.12, 0.095, 0.05, 0.27), box(0.46 + 0.11 * s, 0.085, z0 + 0.20, 0.085, 0.11, 0.11)])),
    Kit.covered(Scene.cube(), Kit.paintTexture, 2.0, ivory, [box(0.0, tall + 0.05, middle, w, 0.42, 0.45)]),
    Kit.picture(Asset.texture("out-photos.png"), 0.0, tall + 0.26, middle - 0.235, 1.75, 0.38),
    // The slot, and what's in it; the four it shows you outside.
    Kit.painted(grey(0.03), [box(-0.46, 0.92, z0 - 0.008, 0.16, 0.36, 0.02)]), Kit.picture(Asset.texture("out-strip.png"), -0.46, 1.09, z0 - 0.025, 0.075, 0.30),
    Kit.picture(Asset.texture("out-strip.png"), -0.72, 1.36, z0 - 0.012, 0.16, 0.64), Kit.picture(Asset.texture("out-strip.png"), -0.20, 1.36, z0 - 0.012, 0.16, 0.64),
    Kit.glowing(c(1.0, 0.92, 0.78), [box(0.46, 1.84, middle, open - 0.1, 0.04, 0.4)]),
  ]) in
  kindOf({ w: 4.0, d: 3.2 }, still, shade([Kit.laid(0.0, apron + 0.012, middle, 2.7, 1.7, 0.0)]), [box(0.0, 0.0, middle, w, tall + 0.4, z1 - z0)], [lampOf(0.3, 2.1, z0 - 1.1, warm, 1.2, 8.0)])

// ---- A shed -------------------------------------------------------------------------------------------------

let shedTrim = c(0.42, 0.40, 0.34)
// A garden shed, its door ajar: longShed.fun has one just like it.
let shedShape = { half: 1.4, eave: 1.95, rise: 0.75, z0: -0.6, z1: 1.8, gap: 0.48, lintel: 1.90 }
let shedWalls = let s = shedShape in Kit.shell(s.gap, s.lintel, s.half - 0.07, s.z0 + 0.035, s.z1 - 0.035, 0.07, s.eave)
let shedRoof = let s = shedShape in roof(s.half, s.eave, s.rise, s.z0, s.z1)
let shedLeaf = Parks.turned(shedShape.gap + 0.40, shedShape.z0 - 0.30, 0.04, 1.88, 0.94, 0.045, 0.65)
let shedOutside: Scene.t = let s = shedShape in Scene.group([
  Kit.clad(Finishes.clapboard, c(0.25, 0.27, 0.22), [shedLeaf, ..shedWalls]), gable(s.half, s.eave, s.rise, s.z0, s.z1) |> Scene.lit(c(0.20, 0.22, 0.18)),
  Kit.clad(Finishes.roofing, c(0.20, 0.17, 0.15), shedRoof),
  Kit.painted(shedTrim, List.append(sides |> List.map((k) => box(k * (s.gap + 0.03), 0.0, s.z0 - 0.01, 0.07, 1.95, 0.10)), [box(0.0, 1.90, s.z0 - 0.01, 1.1, 0.08, 0.10)]))])

// A child's chair in it, facing the back wall, and the wall counted over.
let shed: Kit.Kind =
  let (half, eave, z0, z1) = (shedShape.half, shedShape.eave, shedShape.z0, shedShape.z1) in
  let middle = (z0 + z1) / 2.0 in
  let chair = { z: 0.55, seat: 0.34 } in
  let still = Scene.group([
    shedOutside,
    stucco(c(0.36, 0.28, 0.20), [box(0.0, 0.0, middle, 2.0 * half - 0.16, 0.05, z1 - z0 - 0.16), box(0.0, 0.05, z1 - 0.085, 2.0 * half - 0.16, eave - 0.05, 0.02)]),
    Kit.painted(c(0.44, 0.30, 0.12), List.flatten([
      [box(0.0, chair.seat, chair.z, 0.32, 0.03, 0.30), box(0.0, 0.52, chair.z - 0.14, 0.32, 0.12, 0.025)],
      sides |> List.concatMap((s) => [box(0.14 * s, 0.05, chair.z + 0.12, 0.03, 0.29, 0.03), box(0.14 * s, 0.05, chair.z - 0.14, 0.03, 0.60, 0.03)])])),
    Kit.painted(grey(0.03), [box(0.0, 1.78, 0.6, 0.012, eave - 1.78, 0.012)]), Kit.glowing(c(1.0, 0.84, 0.54), [box(0.0, 1.68, 0.6, 0.07, 0.10, 0.07)]),
  ]) in
  let marks = Scene.group([shade([Kit.laid(0.0, apron + 0.012, middle, 3.6, 3.2, 0.0)]),
    Kit.stains(Asset.texture("out-tally.png"), [Kit.hung(0.0, 1.62, z1 - 0.10, 1.7, 1.27)])]) in
  kindOf({ w: 4.6, d: 5.2 }, still, marks, List.flatten([shedWalls, shedRoof, [shedLeaf, box(0.0, 0.0, chair.z, 0.34, 0.6, 0.32)]]), [lampOf(0.0, 1.6, 0.5, warm, 1.3, 7.0)])

// ---- A pump house ----------------------------------------------------------------------------------------------

// Chained shut with its light on inside, and a chair to watch the door from.
let pump: Kit.Kind =
  let (w, z0, z1, tall) = (2.8, 0.0, 2.4, 2.5) in
  let middle = (z0 + z1) / 2.0 in
  let green = c(0.10, 0.20, 0.16) in
  let house = box(0.0, 0.0, middle, w, tall, z1 - z0) in
  let pipesAt = [0.62, 1.72] in
  let pipes = pipesAt |> List.map((z) => [v(-1.3, 1.05, z), v(-2.25, 1.05, z), v(-2.25, -0.4, z)]) in
  let chair = { x: 0.35, z: -1.75 } in
  let still = Scene.group([
    Kit.concrete(grey(0.52), [house]), Kit.concrete(grey(0.40), [box(0.0, tall, middle, w + 0.4, 0.16, z1 - z0 + 0.4)]),
    Kit.painted(grey(0.02), [box(0.0, 0.02, z0 - 0.005, 1.0, 2.06, 0.02)]), Kit.glowing(c(1.0, 0.76, 0.40), [box(0.0, 0.025, z0 - 0.02, 0.92, 0.03, 0.01)]),
    Kit.steel(green, [box(0.0, 0.06, z0 - 0.03, 0.92, 1.98, 0.05), ..List.range(9.0) |> List.map((k) => Parks.beam(v(-0.32, 1.25 + 0.07 * k, z0 - 0.07), v(0.32, 1.25 + 0.07 * k, z0 - 0.07), 0.05, 0.018))]),
    // The chain, through its handle and a ring in the wall.
    Kit.steel(grey(0.62), List.append([box(0.36, 0.98, z0 - 0.09, 0.05, 0.22, 0.05), box(0.66, 1.06, z0 - 0.04, 0.08, 0.08, 0.08)],
      List.range(7.0) |> List.map((k) => box(0.38 + 0.043 * k, 1.06 - 0.10 * Math.sin(Math.pi * k / 6.0), z0 - 0.10, 0.05, 0.035, if Math.mod(k, 2.0) == 0.0 then 0.015 else 0.035)))),
    Kit.painted(c(0.45, 0.33, 0.08), [box(0.51, 0.84, z0 - 0.10, 0.08, 0.11, 0.04)]),
    Rounds.drums(green, pipes |> List.concatMap((p) => Rounds.run(0.34, p))), Rounds.balls(green, pipes |> List.concatMap((p) => Rounds.turns(0.38, p))),
    Kit.steel(grey(0.35), pipesAt |> List.map((z) => box(-1.50, 0.80, z, 0.06, 0.50, 0.50))),
    Kit.painted(c(0.42, 0.05, 0.03), ring(v(-1.9, 1.42, 0.62), 0.17, 0.03)),
    Kit.steel(grey(0.5), [box(-1.9, 1.2, 0.62, 0.04, 0.24, 0.04), box(-1.9, 1.41, 0.62, 0.32, 0.02, 0.03)]),
    Kit.steel(grey(0.2), [box(0.0, 2.20, z0 - 0.08, 0.14, 0.05, 0.16)]), Kit.glowing(c(1.0, 0.10, 0.06), [box(0.0, 2.08, z0 - 0.10, 0.09, 0.12, 0.09)]),
    // A kitchen chair.
    Kit.painted(c(0.52, 0.50, 0.44), List.flatten([
      [box(chair.x, 0.44, chair.z, 0.40, 0.035, 0.40), box(chair.x, 0.80, chair.z - 0.19, 0.38, 0.14, 0.02), box(chair.x, 0.62, chair.z - 0.19, 0.38, 0.05, 0.02)],
      sides |> List.concatMap((s) => [box(chair.x + 0.18 * s, 0.0, chair.z + 0.18, 0.035, 0.44, 0.035), box(chair.x + 0.18 * s, 0.0, chair.z - 0.19, 0.035, 0.96, 0.035)])])),
  ]) in
  let marks = Scene.group([shade([Kit.laid(0.0, apron + 0.012, middle, w + 0.9, z1 - z0 + 0.9, 0.0)]),
    Kit.stains(Asset.texture("motel-grime.png"), [Kit.hung(0.0, tall, z0 - 0.012, w, 0.7)])]) in
  kindOf({ w: 6.2, d: 6.6 }, still, marks, [house, box(-1.9, 0.0, 1.17, 1.1, 1.3, 1.5), box(chair.x, 0.0, chair.z, 0.42, 0.96, 0.42)], [lampOf(0.0, 1.95, z0 - 0.6, red, 1.5, 8.0)])

// ---- All of them -------------------------------------------------------------------------------------------------

// By the names island.mjs gives them.
let kinds: List<(string, Kit.Kind)> = [("units", units), ("booth", booth), ("garage", garage), ("photos", photos), ("shed", shed), ("pump", pump)]
