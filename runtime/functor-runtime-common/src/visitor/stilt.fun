// Stilt, a subagent's character: a four-legged inspection droid, one of its feet a
// probe on the spot. Units are mm, +Y up from the surface it stands on, +Z front.
let at = Neon.at
let color = Color.rgb
let deg = Angle.degrees
let v = Vec3.make

// A thin glowing coat keeps each paint bright at night.
let coated = (paint, glow, node) => Scene.group([node |> Scene.lit(paint), node |> Scene.scale(1.007) |> Scene.additive(glow)])
let painted = coated(color(0.26, 0.15, 0.44), color(0.24, 0.16, 0.34))
let trim = coated(color(0.11, 0.07, 0.24), color(0.095, 0.065, 0.15))
let porcelain = coated(color(0.53, 0.52, 0.69), color(0.29, 0.26, 0.37))
let metal = (node) => Scene.group([
  node |> Scene.lit(color(0.38, 0.36, 0.49)),
  node |> Scene.scale(1.007) |> Scene.reflection(color(0.9, 0.84, 1.0), 0.38)])
let pink = (node) => node |> Scene.emissive(Neon.times(1.0, Neon.pink))

// Curves get facets for the size they are made at. Made this many times smaller, then
// scaled up, they get few and even ones.
let coarse = 8.0
let circle = (r: float) => Sketch.circle(r / coarse) |> Sketch.scale(coarse)
let rounded = (w: float, h: float, r: float) => Sketch.roundedRect(w / coarse, h / coarse, r / coarse) |> Sketch.scale(coarse)
let slab = (depth: float, radius: float, profile) =>
  let edge = Solid.Round(radius / coarse) in
  profile |> Sketch.scale(1.0 / coarse) |> Solid.extrudeWith({ top: edge, bottom: edge }, depth / coarse)
    |> Neon.whole |> Scene.scale(coarse) |> at(0.0, 0.0 - depth / 2.0, 0.0)
let face = (depth, radius, profile) => slab(depth, radius, profile) |> Scene.rotateX(90deg)
let puck = circle(19.1)
let baseProfile = Sketch.polygon([
  { x: -9.2, y: -14.0 }, { x: 9.2, y: -14.0 }, { x: 16.4, y: -7.3 }, { x: 16.4, y: 7.3 },
  { x: 9.2, y: 14.0 }, { x: -9.2, y: 14.0 }, { x: -16.4, y: 7.3 }, { x: -16.4, y: -7.3 }
]) |> Sketch.offset(1.4)
let baseMesh = baseProfile
  |> Solid.extrudeWith({ top: Solid.Bevel(1.15), bottom: Solid.Bevel(3.45) }, 11.5)
  |> Neon.part |> at(0.0, -5.75, 0.0)
let lidMesh = slab(19.0, 9.0, puck)
let inBase = (node) => node |> at(0.0, -6.15, 0.0)
let inLid = (node) => node |> Scene.scaleXYZ(1.0, 1.0, 0.92) |> at(0.0, 7.2, 0.0)
let base = baseMesh |> trim |> inBase
let lid = lidMesh |> painted |> inLid
let baseShape = baseMesh |> inBase
let lidShape = lidMesh |> inLid
let gasket = slab(4.7, 1.45, circle(19.7)) |> Scene.scaleXYZ(1.0, 1.0, 0.92) |> trim
// The light follows the lower case, below the camera barrel.
let railMesh = slab(1.75, 0.45, baseProfile |> Sketch.offset(0.55))
let rail = Scene.group([railMesh |> pink,
  railMesh |> Scene.scaleXYZ(1.012, 1.55, 1.012) |> Scene.additive(color(0.25, 0.04, 0.15))])
  |> at(0.0, -7.7, 0.0)
let hatchProfile = rounded(16.4, 9.2, 3.8)
let hatchFrame = slab(3.6, 1.3, hatchProfile) |> trim |> at(0.0, 16.5, -2.0)
let hatch = slab(1.6, 0.5, hatchProfile |> Sketch.offset(-1.2)) |> porcelain |> at(0.0, 17.9, -2.0)

let cameraBore = face(7.2, 2.6, circle(11.1)) |> trim
let cameraRim =
  circle(10.3) |> Sketch.subtract(circle(8.2))
    |> face(3.0, 0.55) |> porcelain |> at(0.0, 0.0, 4.1)
let cameraGlass = face(2.4, 0.8, circle(8.2)) |> Scene.lit(color(0.027, 0.02, 0.065)) |> at(0.0, 0.0, 3.6)
let aperture = face(1.35, 0.48, rounded(12.7, 10.8, 4.8))
let upturn =
  circle(8.1)
    |> Sketch.subtract(circle(7.4) |> Sketch.translate(0.0, 2.55))
    |> Sketch.intersect(Sketch.rect(12.9, 5.0) |> Sketch.translate(0.0, -4.5))
    |> Sketch.translate(0.0, 4.2)
    |> face(1.35, 0.48)
// Its light changes shape and brightness, so it is drawn on its own.
let light = (open_, gain, pleased) =>
  (if pleased then upturn else aperture |> Scene.scaleXYZ(1.0, open_, 1.0))
    |> Scene.emissive(color(gain, 0.89 * gain, 0.68 * gain)) |> at(0.0, 0.0, 5.25)
let rearFrame = face(3.9, 1.35, rounded(14.6, 7.5, 3.2)) |> trim
let rearInset = face(1.05, 0.36, rounded(8.9, 2.45, 1.1)) |> metal |> at(0.0, 0.0, -1.98)
let rear = Scene.group([rearFrame, rearInset]) |> at(0.0, 6.2, -16.6)

let yoke = face(8.6, 1.55, circle(5.5)) |> trim
let bearing = face(8.95, 1.1, circle(4.1)) |> metal
let rivet = face(9.25, 0.36, circle(1.85)) |> painted
let knee = Scene.group([yoke, bearing, rivet])
let hip = face(8.0, 2.1, circle(5.0)) |> trim

// Beams run along local +Z. Their lengths are fixed: the sleeve slides over the
// piston as a leg flexes, and an arm's half at the knee over its half at the hip.
let cuff = 19.0
let arm = 17.0
let half = (w: float, h: float, z: float) => face(arm, 2.6, rounded(w, h, 2.5)) |> painted |> at(0.0, 0.0, z)
let hipArm = half(7.5, 5.6, arm / 2.0)
let kneeArm = half(8.0, 6.1, 0.0 - arm / 2.0)
let sleeve = face(cuff, 2.5, rounded(7.8, 6.2, 2.6)) |> porcelain |> at(0.0, 0.0, 0.0 - cuff / 2.0)
let piston = (long: float) =>
  let mesh = face(long, 1.3, rounded(4.5, 4.3, 1.9)) in
  Scene.group([mesh |> metal, mesh |> Scene.scale(1.011) |> Scene.additive(color(0.13, 0.11, 0.18))]) |> at(0.0, 0.0, long / 2.0)
// Its sole's facets are parallel to its tread's, so they meet in a clean line.
let pad = rounded(9.3, 10.4, 4.35)
let tread = slab(5.0, 2.0, pad) |> porcelain |> at(0.0, 2.5, 0.0)
let sole = slab(2.4, 0.65, pad |> Sketch.offset(-0.25)) |> trim |> at(0.0, 0.80, 0.0)
let foot = Scene.group([tread, sole])
let probe = Scene.group([
  slab(3.8, 1.55, circle(4.35)) |> trim |> at(0.0, 2.6, 0.0),
  slab(1.8, 0.55, circle(3.7)) |> pink |> at(0.0, 0.62, 0.0)])
let reticle = Neon.hoopFine(7.8, 0.44) |> Neon.glow(Neon.pink, 0.78) |> Scene.rotateX(-90deg)
let mark = reticle |> at(0.0, 0.40, 0.0)

let legParts = (name: string, long: float, shoe) => [
  Neon.joint($"{name} hip", hip), Neon.joint($"{name} hip arm", hipArm), Neon.joint($"{name} knee arm", kneeArm), Neon.joint($"{name} sleeve", sleeve),
  Neon.joint($"{name} piston", piston(long)), Neon.joint($"{name} knee", knee), Neon.joint($"{name} foot", shoe)]
// Each piston spans its leg's longest pose and stays inside the knee in its shortest.
let pistons = [("probe", 38.0), ("free", 25.0), ("left", 33.0), ("right", 32.0)]
let rig = Model.rig(List.flatten([
  [Neon.joint("mark", mark), Neon.joint("body", Scene.group([base, lid, gasket, rail, hatchFrame, hatch, rear])),
    Neon.joint("camera", Scene.group([cameraBore, cameraRim, cameraGlass]))],
  pistons |> List.map((l) => let (name, long) = l in legParts(name, long, if name == "probe" then probe else foot)) |> List.flatten]))
let leg = (name: string, axle, joint, pad, turn: float) =>
  let ankle = Vec3.add(pad, v(0.0, 3.7, 0.0)) in
  let along = Neon.facing(Vec3.sub(ankle, joint), v(0.0, 0.0, 1.0)) in
  let set = (part: string, position, turned) => ($"{name} {part}", Neon.placed(position, turned)) in
  let up = Neon.facing(Vec3.sub(axle, joint), v(0.0, 0.0, 1.0)) in
  [set("hip", axle, Neon.turnY(turn)), set("hip arm", axle, up), set("knee arm", joint, up),
    set("sleeve", joint, along), set("piston", ankle, along), set("knee", joint, Neon.turnY(turn)), set("foot", pad, Neon.turnY(turn))]

/// Where its body is over the probe and how it leans, in degrees; `lens`: how far
/// its eye is open, `look` up or down, and how bright (`gain`); where its free foot
/// is; how high its knees are and how far they reach.
type Pose = { height: float, fore: float, pitch: float, roll: float, yaw: float, lens: float, look: float, gain: float, free: Vec3.t, knee: float, low: float, reachL: float, reachR: float }
/// `a`, moved `k` of the way to `b`.
let blend = (b: Pose, k: float, a: Pose): Pose =>
  let to_ = (x: float, y: float) => x + (y - x) * k in
  { height: to_(a.height, b.height), fore: to_(a.fore, b.fore), pitch: to_(a.pitch, b.pitch), roll: to_(a.roll, b.roll), yaw: to_(a.yaw, b.yaw), lens: to_(a.lens, b.lens), look: to_(a.look, b.look), gain: to_(a.gain, b.gain),
    free: a.free |> Vec3.lerp(b.free, k), knee: to_(a.knee, b.knee), low: to_(a.low, b.low), reachL: to_(a.reachL, b.reachL), reachR: to_(a.reachR, b.reachR) }
let still: Pose = { height: 29.0, fore: -17.0, pitch: 13.0, roll: -10.0, yaw: -8.0, lens: 0.99, look: 9.0, gain: 0.98, free: v(23.0, 0.0, 13.0), knee: 43.0, low: 2.0, reachL: 17.0, reachR: 26.5 }
/// How it holds itself `since` seconds after the mood began.
let pose = (mood: Neon.Mood, t: float, since: float): Pose =>
  match mood with
  | Neon.Curious => still
  | Neon.Focused => { still with height: 23.0, fore: -20.0, pitch: 17.0, roll: -3.0, yaw: -2.0, lens: 0.43, look: 20.0 + 5.0 * Math.sin(t * 3.2), gain: 0.87, free: v(25.0, 0.0, 7.0), knee: 37.0, reachL: 13.0, reachR: 27.0 }
  // One lift, then it rests.
  | Neon.Pleased => { still with height: 34.0 + 3.0 * Math.pow(Math.sin(Math.min(since * 2.3, Math.pi)), 2.0), pitch: -5.0, roll: 1.0, yaw: -2.0, lens: 1.0, look: 0.0, gain: 0.97, free: v(31.0, 0.0, 12.0), knee: 47.0, reachL: 20.0, reachR: 34.0 }
  // Its free foot waves.
  | Neon.Waiting => let wave = Math.sin(t * 1.55) in
    { still with height: 42.0, pitch: -5.0, roll: -2.0, yaw: 12.0, lens: 1.14, look: -4.0, gain: 1.0, free: v(23.0, 15.0 + 3.1 * wave, 17.0 + 3.0 * wave), knee: 55.0, reachL: 15.0, reachR: 28.2 }
  | Neon.Stuck => { still with height: 24.0, fore: -23.0, pitch: -12.0, roll: 18.0, yaw: -10.0, lens: 0.53, look: -6.0, gain: 0.51, free: v(24.0, 0.0, 3.0), knee: 37.0 + 3.8 * Math.pow(Math.max(0.0, Math.sin(t * 1.7)), 7.0), low: 9.0, reachL: 16.0, reachR: 29.0 }

// Its body's middle, and a way from there as its body leans.
let middle = (t: float, p: Pose): Vec3.t => v(5.0, p.height + 0.34 * Math.sin(t * 1.9), p.fore)
let lean = (p: Pose): Input.quaternion => Neon.turnX(p.pitch) |> Quat.multiply(Neon.turnZ(p.roll)) |> Quat.multiply(Neon.turnY(p.yaw))
let leant = (p: Pose, local: Vec3.t): Vec3.t =>
  let r = Quat.rotate(lean(p), Neon.point(local)) in
  v(r.x, r.y, r.z)
let held = (t: float, p: Pose, node) => node |> Neon.pose(middle(t, p), leant(p, v(0.0, 0.0, 1.0)), leant(p, Neon.up))
/// Its body as light alone, for beaming it in and out.
let glint = (t: float, p: Pose, c: Color.t): Scene.t => Scene.group([baseShape, lidShape]) |> Scene.scale(1.02) |> held(t, p) |> Scene.additive(c)
let camera = (t: float, p: Pose): Input.pose =>
  Neon.placed(Vec3.add(middle(t, p), leant(p, v(0.0, 4.6, 15.5))), Quat.multiply(lean(p), Neon.turnX(p.look)))
// Where every joint is.
let joints = (t: float, p: Pose, eye: Input.pose): List<(string, Input.pose)> =>
  let socket = (x, z) => Vec3.add(middle(t, p), leant(p, v(x, -4.5, z))) in
  let (fx, fz) = (Vec3.x(p.free), Vec3.z(p.free)) in
  List.flatten([
    [("body", Neon.placed(middle(t, p), lean(p))), ("camera", eye)],
    leg("probe", socket(-14.8, 7.0), v(0.0 - p.reachL, p.knee + 2.0, 0.5), v(0.0, 0.0, 0.0), -22.0),
    leg("free", socket(14.8, 8.0), v(p.reachR, p.knee - p.low, fz - 5.0), v(fx, Vec3.y(p.free), fz), 27.0),
    leg("left", socket(-13.2, -9.0), v(-24.2, p.knee - 2.0, -33.0), v(-20.0, 0.0, -41.0), -26.0),
    leg("right", socket(13.2, -9.0), v(34.0, p.knee - 3.1, -35.0), v(31.0, 0.0, -42.0), 26.0)])
/// All of it, its probe on the origin.
let stand = (mood: Neon.Mood, t: float, p: Pose): Scene.t =>
  let eye = camera(t, p) in
  Scene.group([rig |> Neon.posed(joints(t, p, eye)),
    light(p.lens, p.gain, mood == Neon.Pleased) |> Scene.atPose(Quat.toMappedPose(eye.position, eye.orientation))])

// In no mood does a piston leave its sleeve, or come out past the knee, or an arm's
// halves come apart or reach past its ends.
let spans = (name: string, long: float) => Neon.moods |> List.all((mood) => List.range(60.0) |> List.all((i) =>
  let t = i * 0.1 in let p = pose(mood, t, t) in
  let own = joints(t, p, camera(t, p)) |> List.filter((j) => let (n, _) = j in Text.contains($"{name} ", n)) in
  // Where `z` along a part is.
  let end = (part: string, z: float) => own |> List.fold((sum, j) => let (n, q) = j in
    if n == $"{name} {part}" then Vec3.add(sum, Vec3.add(v(q.position.x, q.position.y, q.position.z), let r = Quat.rotate(q.orientation, { x: 0.0, y: 0.0, z: z }) in v(r.x, r.y, r.z))) else sum, v(0.0, 0.0, 0.0)) in
  let (hip, knee, ankle) = (end("hip", 0.0), end("knee", 0.0), Vec3.add(end("foot", 0.0), v(0.0, 3.7, 0.0))) in
  (["hip", "hip arm", "knee arm", "knee", "sleeve", "piston", "foot"] |> List.all((part) => List.length(own |> List.filter((j) => let (n, _) = j in n == $"{name} {part}")) == 1.0))
    && ([("hip arm", hip), ("knee arm", knee), ("sleeve", knee), ("piston", ankle)] |> List.all((a) => let (part, start) = a in Vec3.distance(end(part, 0.0), start) < 0.01))
    && Vec3.distance(end("sleeve", 0.0 - cuff), ankle) < long && Vec3.distance(end("piston", long), knee) < cuff && long < Vec3.distance(knee, ankle) + 4.0
    && Vec3.distance(end("hip arm", arm), knee) < arm - 1.0 && Vec3.distance(end("knee arm", 0.0 - arm), hip) < arm - 1.0 && arm < Vec3.distance(hip, knee) + 3.0))
expect pistons |> List.all((l) => let (name, long) = l in spans(name, long))
