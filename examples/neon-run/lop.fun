// Lop, the agent's character: a rabbit-shaped droid balanced on a telescopic
// probe. Its lid is a shell that rolls on two axles, so opening and closing it is
// its expression. Units are mm, +Y up, +Z front.
let v = Vec3.make
let deg = Angle.degrees
let at = Neon.at

// Paint with its own floor of light, so it stays bright at night. The light is
// a second, hair-thin coat: `coat` is the same part a touch bigger.
let paint = (r, g, b, floor: float, s, coat) => Scene.group([
  s |> Scene.lit(Color.rgb(r, g, b)), coat |> Scene.additive(Color.rgb(r, g, b) |> Color.scale(floor))])
let pearl = (s, coat) => paint(0.38, 0.37, 0.42, 1.65, s, coat)
let violet = (s, coat) => paint(0.31, 0.18, 0.66, 0.78, s, coat)
let grown = (s) => s |> Scene.scale(1.005)
let dark = (s) => s |> Scene.emissive(Color.rgb(0.085, 0.04, 0.20))
// Behind the eyes: a tint, not black, which would look like a visor.
let inside = (s) => s |> Scene.emissive(Color.rgb(0.25, 0.15, 0.53))
let flat = (c: Color.t, k: float, s) => s |> Scene.emissive(Color.scale(k, c))
let chrome = (s) => Scene.group([
  s |> Scene.lit(Color.rgb(0.50, 0.47, 0.64)), s |> Scene.reflection(Color.rgb(3.4, 3.2, 3.8), 0.45), s |> grown |> Scene.additive(Color.rgb(0.22, 0.19, 0.33))])
// A lit window: a warm edge, a paler middle.
let window = (k: float, big, small) => Scene.group([big |> flat(Color.rgb(1.0, 0.66, 0.30), k), small |> flat(Color.rgb(1.0, 0.94, 0.78), k) |> at(0.0, 0.0, 0.25)])

// A soft drum round the X axis: every shell shares it, so the lid can roll.
let drum = (r: float, h: float) =>
  List.range(17.0) |> List.map((i) =>
    let s = Math.sin((i / 16.0 - 0.5) * Math.pi) * 0.995 in
    Neon.round(44.0, r * Math.pow(1.0 - Math.pow(Math.abs(s), 3.2), 0.3125)) |> Solid.extrude(0.02) |> Solid.translate(v(0.0, 0.0, h * s)))
    |> Solid.hull |> Solid.rotateY(90deg)
let below = (y: float, s) => s |> Solid.trim({ normal: v(0.0, 0.0, -1.0), offset: 0.0 - y })
let above = (y: float, s) => s |> Solid.trim({ normal: v(0.0, 0.0, 1.0), offset: y })

let radius = 17.0
let core = drum(14.8, 21.0) |> Neon.part
let cup = drum(radius, 23.0) |> below(-9.2) |> Neon.part
let seat = drum(16.5, 22.4) |> below(-5.4) |> above(-9.8) |> Neon.part
// The lid slides back over this plate, so the gap behind is not a second face.
let nape = drum(16.4, 22.2) |> above(-5.6) |> Solid.trim({ normal: v(0.0, 1.0, 0.0), offset: 3.0 }) |> Neon.part
let line = drum(17.5, 23.5) |> below(-6.6) |> above(-8.2) |> Neon.part
// The lid covers 140 degrees; at rest its front edge is level with the axles.
let lidPart = (g: float) => drum(19.0 + g, 24.6 + g) |> Solid.subtract(drum(17.3 - g, 22.9 - g))
  |> above(0.0 - g) |> Solid.trim({ normal: v(0.0, 0.0 - Math.cos(0.8727), Math.sin(0.8727)), offset: 0.0 - g }) |> Neon.whole
let lid = lidPart(0.0)
let lidCoat = lidPart(0.07)
let wheel = (r: float, b: float, w: float) => Sketch.circle(r) |> Solid.extrudeWith({ top: Solid.Round(b), bottom: Solid.Round(b) }, w)
let axle = wheel(6.4, 1.2, 4.0) |> Solid.rotateY(90deg) |> Neon.part
let axleCap = wheel(3.4, 0.6, 1.4) |> Solid.rotateY(90deg) |> Neon.part

// Eyes: a short barrel with a lit window whose shape the shutter sets.
let plate = (d: float, s) => s |> Neon.front(d, 0.35)
let bezel = Neon.washer(6.6, 0.8) |> plate(5.0) |> chrome
let well = Sketch.circle(6.2) |> plate(3.0) |> dark
let lit = (shape) => (shape |> plate(1.4), shape |> Sketch.offset(-1.0) |> plate(1.4))
let disc = Sketch.circle(5.3)
let open = lit(disc)
let narrow = lit(disc |> Sketch.subtract(Sketch.rect(14.0, 8.0) |> Sketch.translate(0.0, -6.6)))
let arch = lit(disc |> Sketch.subtract(Sketch.circle(5.9) |> Sketch.translate(0.0, -4.4)))
let half = lit(disc |> Sketch.subtract(Sketch.rect(16.0, 8.0) |> Sketch.rotate(-10deg) |> Sketch.translate(0.0, 3.6)))

// An ear is a loop antenna on a ball joint.
let loop = (grow: float) => Sketch.hull([Neon.round(24.0, 4.6 + grow) |> Sketch.translate(0.0, 9.5), Neon.round(24.0, 6.8 + grow) |> Sketch.translate(0.0, 24.0)])
let hoopSolid = (g: float) => loop(g) |> Sketch.subtract(loop(-3.2 - g)) |> Solid.extrudeWith({ top: Solid.Round(1.45), bottom: Solid.Round(1.45) }, 5.0 + 2.0 * g)
  |> Solid.translate(v(0.0, 0.0, -2.5 - g)) |> Solid.rotateX(90deg) |> Neon.whole
let hoop = hoopSolid(0.0)
let hoopCoat = hoopSolid(0.07)
let lining = loop(-2.9) |> Sketch.subtract(loop(-4.1)) |> plate(2.6)
let stem = Neon.rod(1.9, (0.0, 0.0, 0.0), 1.9, (0.0, 6.5, 0.0)) |> Neon.part
let ball = Solid.sphere(3.6) |> Neon.part

let needle = Neon.rod(0.7, (0.0, 0.0, 0.0), 1.5, (0.0, 9.0, 0.0)) |> Neon.part
let tubeIn = Neon.rod(1.7, (0.0, 0.0, 0.0), 1.7, (0.0, 40.0, 0.0)) |> Neon.part
let sleeve = Neon.rod(2.7, (0.0, -15.0, 0.0), 2.7, (0.0, 0.0, 0.0)) |> Neon.part
let ring = Neon.hoopFine(8.0, 0.5)
let tip = Neon.orb(1.1)

/// Where the head is from the probe's foot (`x` right, `y` up the probe, `z` to the
/// front), its angles in degrees, how far the lid is open, and each ear's angle
/// out to its side and forward.
type Pose = { x: float, y: float, z: float, roll: float, nod: float, turn: float, lid: float, skew: float, outL: float, sweepL: float, outR: float, sweepR: float }
/// `a`, moved `k` of the way to `b`.
let blend = (b: Pose, k: float, a: Pose): Pose =>
  let to_ = (x: float, y: float) => x + (y - x) * k in
  { x: to_(a.x, b.x), y: to_(a.y, b.y), z: to_(a.z, b.z), roll: to_(a.roll, b.roll), nod: to_(a.nod, b.nod), turn: to_(a.turn, b.turn), lid: to_(a.lid, b.lid), skew: to_(a.skew, b.skew),
    outL: to_(a.outL, b.outL), sweepL: to_(a.sweepL, b.sweepL), outR: to_(a.outR, b.outR), sweepR: to_(a.sweepR, b.sweepR) }
let still: Pose = { x: 0.0, y: 31.0, z: -5.0, roll: 0.0, nod: 0.0, turn: 0.0, lid: 38.0, skew: 0.0, outL: 20.0, sweepL: 0.0, outR: 20.0, sweepR: 0.0 }
// Up at `rate` a second, held, then back: slow, with rests.
let beckon = (t: float, rate: float) => Math.smoothstep(0.1, 0.8, Math.sin(t * rate))
/// How it holds itself `since` seconds after the mood began.
let pose = (mood: Neon.Mood, t: float, since: float): Pose =>
  let breath = Math.sin(t * 1.6) in
  match mood with
  | Neon.Curious => { still with x: -4.0, y: 31.0 + 0.6 * breath, roll: -17.0 + 1.5 * breath, nod: 12.0, lid: 40.0, outL: 4.0, sweepL: 6.0 + 5.0 * beckon(t, 2.3), outR: 72.0 }
  | Neon.Focused => { still with y: 25.0 - 1.1 * beckon(t, 7.0), z: -6.0, nod: 15.0, lid: 27.0, outL: 14.0, sweepL: -104.0, outR: 14.0, sweepR: -104.0 }
  // One hop, then it rests.
  | Neon.Pleased => { still with y: (if since < 0.3 then 50.0 else 34.0) + 0.6 * breath, z: -4.0, roll: 5.0, nod: -7.0, outL: 62.0, outR: 62.0 }
  | Neon.Waiting => { still with y: 46.0 + 0.4 * breath, z: -4.0, nod: -9.0, lid: 50.0, outL: 30.0, sweepL: -100.0, outR: 0.0, sweepR: 2.0 + 34.0 * beckon(t, 2.6) }
  | Neon.Stuck => { still with x: 9.0, y: 22.0 + 0.8 * beckon(t, 2.2), z: -12.0, roll: -15.0, nod: 6.0, turn: 14.0, skew: 6.0, outL: 66.0 - 18.0 * beckon(t, 2.2), sweepL: -20.0, outR: 128.0 }

let light = (mood: Neon.Mood) => (match mood with | Neon.Waiting => Neon.amber | _ => Neon.cyan)
// The lid's turn, and where an ear on it goes.
let lidTurn = (p: Pose, lidAt: float) => Quat.multiply(Neon.turnZ(p.skew), Neon.turnX(0.0 - lidAt))
let earPose = (p: Pose, lidAt: float, side: float): Input.pose =>
  let (out, sweep) = if side < 0.0 then (p.outL, p.sweepL) else (p.outR, p.sweepR) in
  let a = (65.0 + lidAt) * Math.pi / 180.0 in
  { position: Quat.rotate(Neon.turnZ(p.skew), { x: side * 11.5, y: 18.4 * Math.sin(a), z: 18.4 * Math.cos(a) }),
    orientation: Quat.multiply(Neon.turnZ(p.skew - side * out), Neon.turnX(sweep)) }
let onAxle = (side: float, node) => node |> Scene.rotateY(deg(90.0 - 90.0 * side)) |> at(side * 23.4, 0.0, 0.0)
let held = (p: Pose, node) => node |> Scene.rotateY(deg(p.turn)) |> Scene.rotateX(deg(p.nod)) |> Scene.rotateZ(deg(p.roll))
let headPoses = (p: Pose, lidAt: float) => [
  ("lid", { position: { x: 0.0, y: 0.0, z: 0.0 }, orientation: lidTurn(p, lidAt) }),
  ("left ear", earPose(p, lidAt, -1.0)), ("right ear", earPose(p, lidAt, 1.0))]
/// Its head as light alone, for beaming it in and out.
let glint = (p: Pose, c: Color.t): Scene.t =>
  let ear = (side: float, node) => node |> Scene.atPose(let q = earPose(p, p.lid, side) in Quat.toMappedPose(q.position, q.orientation)) in
  Scene.group([
    core, cup, lid |> Scene.rotateX(deg(0.0 - p.lid)) |> Scene.rotateZ(deg(p.skew)), hoop |> ear(-1.0), hoop |> ear(1.0),
    axle |> at(-2.0, 0.0, 0.0) |> onAxle(-1.0), axle |> at(-2.0, 0.0, 0.0) |> onAxle(1.0)])
  |> Scene.scale(1.01) |> held(p) |> Scene.additive(c)
// Its head is baked in two: a body for every mood, and a face for each, as its eyes
// and lights change with it.
let body =
  let ear = Scene.group([ball |> chrome, stem |> chrome, pearl(hoop, hoopCoat)]) in
  let hub = (side: float) => Scene.group([axle |> chrome |> at(-2.0, 0.0, 0.0), violet(axleCap, axleCap |> grown) |> at(1.6, 0.0, 0.0)]) |> onAxle(side) in
  Model.rig([
    Neon.joint("head", Scene.group([core |> inside, nape |> chrome, violet(cup, cup |> grown), seat |> dark, hub(-1.0), hub(1.0)])),
    Neon.joint("lid", pearl(lid, lidCoat)), Neon.joint("left ear", ear), Neon.joint("right ear", ear)])
let face = (mood: Neon.Mood): Model.t =>
  let eye = (side: float) =>
    let (big, small) = (match mood with | Neon.Focused => narrow | Neon.Pleased => arch | Neon.Stuck => if side > 0.0 then half else open | _ => open) in
    let glow = (match mood with | Neon.Waiting => 1.12 | Neon.Stuck => if side > 0.0 then 0.38 else 0.85 | _ => 0.95) in
    let size = (match mood with | Neon.Curious => if side < 0.0 then 1.16 else 0.88 | Neon.Waiting => 1.1 | _ => 1.0) in
    Scene.group([bezel, well |> at(0.0, 0.0, 0.6), window(glow, big, small) |> at(0.0, 0.0, 2.2)])
      |> Scene.scaleXYZ(size, size, 1.0) |> at(side * 7.7, 0.0, 12.9) |> Scene.rotateX(-9deg) in
  Model.rig([
    Neon.joint("head", Scene.group([line |> flat(light(mood), 1.0), eye(-1.0), eye(1.0)])),
    // Posed like the body, whose lid this one has no part of.
    Neon.joint("lid", Neon.none), Neon.joint("left ear", lining |> dark),
    Neon.joint("right ear", lining |> (if mood == Neon.Waiting then flat(Neon.amber, 1.0) else dark))])
let faces = Neon.moods |> List.map((mood) => (mood, face(mood)))
/// Its head, centred on the axles.
let head = (mood: Neon.Mood, t: float, p: Pose): Scene.t =>
  let blink = if mood != Neon.Stuck && Math.mod(t + 2.9, 4.1) < 0.14 then 1.0 else 0.0 in
  let poses = headPoses(p, p.lid * (1.0 - blink)) in
  let own = faces |> List.filter((f) => let (m, _) = f in m == mood) |> List.map((f) => let (_, rig) = f in rig) in
  [body, ..own] |> List.map((rig) => rig |> Neon.posed(poses))
    |> Scene.group |> Scene.castShadows(false) |> held(p)
// What stands on the spot is lit amber when it waits.
let lamps = (build: (Neon.Mood) => Scene.t) =>
  let one = (mood) => Model.rig([Neon.joint("lamp", build(mood))]) in
  let (usual, waiting) = (one(Neon.Curious), one(Neon.Waiting)) in
  (mood: Neon.Mood) => Scene.modelOf(if mood == Neon.Waiting then waiting else usual)
let foot = lamps((mood) => Scene.group([needle |> flat(light(mood), 1.0), tip |> Neon.glow(light(mood), 0.9)]))
/// The probe, up +Y from its foot at the origin to a head `long` away.
let probe = (mood: Neon.Mood, long: float): Scene.t => Scene.group([
  foot(mood),
  tubeIn |> flat(Color.rgb(0.56, 0.50, 0.80), 1.0) |> Scene.scaleXYZ(1.0, Math.max(0.01, long - 8.0) / 40.0, 1.0) |> at(0.0, 8.0, 0.0),
  sleeve |> dark |> at(0.0, long - 4.0, 0.0)])
/// The ring round the spot, flat on a surface that faces +Z.
let mark = lamps((mood) => ring |> Neon.glow(light(mood), 0.9))
