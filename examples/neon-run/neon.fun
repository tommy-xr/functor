// Shared look: chrome, black glass, neon tubes, and the stage.
// Parts are in mm in scene space: +Y up, +Z front. Functor has no bloom, so a
// glow is a tube wrapped in ever wider, fainter additive shells.
type Mood = | Curious | Focused | Pleased | Waiting | Stuck
type Rgb = { r: float, g: float, b: float }
type Tube = { core: Scene.t, shells: List<Scene.t>, gain: float }

let rgb = (r: float, g: float, b: float): Rgb => { r: r, g: g, b: b }
let cyan = rgb(0.10, 0.85, 1.0)
let pink = rgb(1.0, 0.16, 0.66)
let violet = rgb(0.52, 0.22, 1.0)
let amber = rgb(1.0, 0.60, 0.08)
let red = rgb(1.0, 0.10, 0.16)
let white = rgb(1.0, 0.95, 1.0)
let times = (k: float, c: Rgb): Color.t => Color.rgb(c.r * k, c.g * k, c.b * k)
let hot = (c: Rgb): Color.t => Color.rgb(c.r * 0.5 + 0.5, c.g * 0.5 + 0.5, c.b * 0.5 + 0.5)

let deg = Angle.degrees
let at = (x, y, z, node) => node |> Scene.translate(Vec3.make(x, y, z))
let none = Scene.group([])
/// `part` drops detail too small to see; `whole` keeps every facet.
let whole = (solid) => solid |> Solid.toScene |> Scene.scale(1000.0)
let part = (solid) => solid |> Solid.simplify(0.1) |> whole
let front = (depth: float, bevel: float, profile) =>
  profile |> Solid.extrudeWith({ top: Solid.Bevel(bevel), bottom: Solid.Bevel(bevel) }, depth)
    |> Solid.translate(Vec3.make(0.0, 0.0, 0.0 - depth / 2.0)) |> Solid.rotateX(90deg) |> part
/// A straight tapered bar between two points. A cone, not a hull of balls: hulls
/// of every glow shell took most of a minute to build.
let rod = (r0: float, a, r1: float, b) =>
  let (ax, ay, az) = a in let (bx, by, bz) = b in
  let dx = bx - ax in let dy = by - ay in let dz = bz - az in
  let flat = Math.sqrt(dx * dx + dz * dz) in
  let len = Math.sqrt(flat * flat + dy * dy) in
  Solid.cone(r0, r1, len) |> Solid.rotateY(Angle.radians(Math.atan2(flat, dy))) |> Solid.rotateZ(Angle.radians(Math.atan2(0.0 - dz, dx)))
    |> Solid.translate(Vec3.make((ax + bx) / 2.0, 0.0 - (az + bz) / 2.0, (ay + by) / 2.0))
/// A circle in `n` steps, so a part and its slightly bigger coat share facets.
let round = (n: float, r: float) =>
  List.range(n) |> List.map((i) => let a = 2.0 * Math.pi * i / n in { x: r * Math.cos(a), y: r * Math.sin(a) }) |> Sketch.polygon
// A ring, or a full disc once its hole closes.
let washer = (r: float, half: float) =>
  if r - half < 0.1 then Sketch.circle(r + half) else Sketch.circle(r + half) |> Sketch.subtract(Sketch.circle(r - half))

// Materials
let chrome = (tint: Rgb, node) => Scene.group([
  node |> Scene.lit(Color.rgb(0.07 + tint.r * 0.10, 0.06 + tint.g * 0.10, 0.12 + tint.b * 0.10)),
  node |> Scene.reflection(Color.rgb(2.1 + tint.r * 0.8, 2.1 + tint.g * 0.8, 2.2 + tint.b * 0.8), 0.66)])
let glass = (node) => Scene.group([node |> Scene.lit(Color.rgb(0.012, 0.01, 0.03)), node |> Scene.reflection(Color.rgb(1.0, 1.0, 1.0), 0.10)])

// Neon
let shells = (widths: List<float>, gain: float, build: (float) => Solid.t): Tube =>
  { core: part(build(1.0)), shells: widths |> List.map((k) => part(build(k))), gain: gain }
let tube = (build) => shells([1.5, 2.1, 2.9, 3.8, 4.9, 6.2, 7.8], 0.075, build)
/// A tight glow, for lines inside an eye or along a limb.
let fine = (build) => shells([1.5, 2.1, 2.9, 3.8], 0.085, build)
let hoopSolid = (r: float, w: float, k: float): Solid.t =>
  washer(r, w * k) |> Solid.extrudeWith({ top: Solid.Round(w * k * 0.9), bottom: Solid.Round(w * k * 0.9) }, w * k * 2.0)
    |> Solid.translate(Vec3.make(0.0, 0.0, 0.0 - w * k)) |> Solid.rotateX(90deg)
let hoop = (r, w) => tube((k) => hoopSolid(r, w, k))
let hoopFine = (r, w) => fine((k) => hoopSolid(r, w, k))
let strokeSolid = (w: float, points, k: float): Solid.t =>
  List.zip(points |> List.drop(1.0), points |> List.take(List.length(points) - 1.0))
    |> List.map((p) => let (a, b) = p in rod(w * k, a, w * k, b)) |> Solid.group
let stroke = (w, points) => tube((k) => strokeSolid(w, points, k))
let strokeFine = (w, points) => fine((k) => strokeSolid(w, points, k))
// Discs show every step, so an orb fades over many.
let ball = Solid.sphere(1.0) |> part
let orb = (r: float): Tube =>
  { core: ball |> Scene.scale(r), shells: List.range(16.0) |> List.map((i) => ball |> Scene.scale(r * (1.2 + i * 0.24))), gain: 0.045 }
/// Light a tube; `power` 0 is off, 1 is normal, above 1 flares.
let glow = (c: Rgb, power: float, t: Tube): Scene.t =>
  Scene.group([
    t.core |> Scene.emissive(if power < 0.3 then times(0.25, c) else hot(c)),
    Scene.group(if power < 0.05 then [] else t.shells |> List.map((s) => s |> Scene.additive(times(t.gain * power, c))))])

// A failing tube: mostly dim, with short bursts.
let flicker = (t: float): float => if Math.sin(t * 23.0) + Math.sin(t * 37.0) > 0.5 then 1.1 else 0.45
let lamp = (mood: Mood, usual: Rgb): Rgb => (match mood with | Waiting => amber | Stuck => red | _ => usual)
let power = (mood: Mood, t: float): float => (match mood with
  | Waiting => 1.25 + 0.45 * Math.sin(t * 5.0)
  | Stuck => flicker(t)
  | Pleased => 1.35
  | _ => 1.0)

// The mark on the ground.
let targetIn = hoop(5.0, 0.45)
let targetOut = hoop(11.0, 0.3)
/// Lies on the surface, facing +Z.
let mark = (mood: Mood, t: float) =>
  Scene.group([targetIn |> glow(lamp(mood, cyan), 0.8), targetOut |> glow(lamp(mood, pink), 0.5) |> Scene.scale(1.0 + 0.08 * Math.sin(t * 2.0))])

// Stage: a dark floor with a quiet grid that fades out around the middle. Lines
// widen with distance, so none is thinner than a pixel and shimmers.
let cell = 2.0
let gridTint = rgb(0.30, 0.05, 0.30)
let floorTint = rgb(0.030, 0.016, 0.060)
let steps = (from: float, to_: float, step: float) => List.range((to_ - from) / step) |> List.map((i) => from + i * step)
let grid =
  let line = (x: float, z: float, turn) =>
    let away = Math.sqrt(x * x / 3.2 + z * z) / 13.0 in
    if away >= 1.0 then [] else
    let k = Math.pow(1.0 - away, 1.5) in
    let mix = (l: float, f: float) => Math.lerp(l, k, f) in
    [Instance.at(Vec3.make(x, 0.0, z)) |> Instance.rotateY(turn) |> Instance.scaleXYZ(0.018 + 0.05 * away, 1.0, 1.0)
      |> Instance.tint(Color.rgb(mix(gridTint.r, floorTint.r), mix(gridTint.g, floorTint.g), mix(gridTint.b, floorTint.b)))] in
  let set = (y: float, turn, dx: float, dz: float) =>
    Scene.cube() |> Scene.scaleXYZ(1.0, 0.002, cell) |> Scene.emissive(Color.rgb(1.0, 1.0, 1.0))
      |> Scene.instanced(steps(-24.0, 24.0, cell) |> List.map((x) => steps(-14.0, 8.0, cell) |> List.map((z) => line(x + dx, z + dz, turn)) |> List.flatten) |> List.flatten)
      |> at(0.0, y, 0.0) in
  Scene.group([set(0.0, 0deg, 0.0, 1.0), set(0.001, 90deg, 1.0, 0.0)])
let floor = Scene.group([
  Scene.plane() |> Scene.scale(80.0) |> Scene.emissive(times(1.0, floorTint)) |> at(0.0, -0.01, 0.0), grid])
let horizon = Color.rgb(0.10, 0.04, 0.17)
let zenith = Color.rgb(0.02, 0.03, 0.10)
let lights = (spots) => List.append(spots, [
  Light.ambient(Color.rgb(0.35, 0.28, 0.55)),
  Light.directional(Vec3.make(0.8, -0.5, -0.6), Color.rgb(1.0, 0.25, 0.75), 0.9),
  Light.directional(Vec3.make(-0.8, -0.4, -0.5), Color.rgb(0.15, 0.75, 1.0), 0.9)])
let pool = (x, z, c: Rgb) => Light.point(Vec3.make(x, 0.5, z + 0.5), times(1.0, c), 1.6, 3.2)
let shot = (eye, look, spots, things) =>
  Frame.createLit(Camera3D.lookAt(eye, look), Scene.group([floor, Scene.group(things)]), lights(spots))
    |> Frame.withFog(Fog.linear(7.0, 26.0, horizon)) |> Frame.withSkyGradient(zenith)

/// An agent in two parts. `base` grows along +Y from the spot at the origin and
/// follows the surface. `head` is centred on its own origin, `reach` up the base,
/// and stays level whatever the surface does.
type Parts = { base: Scene.t, head: Scene.t, reach: float, lean: float }
let assemble = (p: Parts): Scene.t =>
  Scene.group([p.base, p.head |> at(0.0, p.reach, 0.0)]) |> Scene.rotateZ(deg(p.lean))

let point = (v): Input.point3 => { x: Vec3.x(v), y: Vec3.y(v), z: Vec3.z(v) }
let up = Vec3.make(0.0, 1.0, 0.0)
let pose = (position, forward, top, node) => node |> Scene.atPose({ position: point(position), forward: point(forward), up: point(top) })
// Characters are baked: every joint rests at the origin and is placed outright.
let joint = (name: string, scene: Scene.t): Model.rigJoint => { name: name, parent: Option.None, at: Vec3.make(0.0, 0.0, 0.0), scene: scene }
let placed = (position: Vec3.t, turn: Input.quaternion): Input.pose => { position: point(position), orientation: turn }
/// `forward`'s turn, as `pose` faces it.
let facing = (forward: Vec3.t, top: Vec3.t): Input.quaternion =>
  let z = Vec3.normalize(forward) in
  let x = Vec3.normalize(top |> Vec3.cross(z)) in
  Quat.fromBasis(point(x), point(z |> Vec3.cross(x)), point(z))
let turnX = (degrees: float) => Quat.axisAngle({ x: 1.0, y: 0.0, z: 0.0 }, deg(degrees))
let turnY = (degrees: float) => Quat.axisAngle({ x: 0.0, y: 1.0, z: 0.0 }, deg(degrees))
let turnZ = (degrees: float) => Quat.axisAngle({ x: 0.0, y: 0.0, z: 1.0 }, deg(degrees))
let posed = (poses: List<(string, Input.pose)>, rig: Model.t): Scene.t => Scene.modelOf(rig) |> Scene.animate(Anim.place(poses, Anim.rest()))
let scale = 0.022
let stand = (agent: (Mood, float) => Scene.t, mood: Mood, t: float, x, z, size, turn) =>
  Scene.group([agent(mood, t) |> Scene.rotateY(deg(turn)), mark(mood, t) |> Scene.rotateX(-90deg) |> at(0.0, 0.5, 0.0)]) |> Scene.scale(scale * size) |> at(x, 0.0, z)

let moods = [Curious, Focused, Pleased, Waiting, Stuck]
