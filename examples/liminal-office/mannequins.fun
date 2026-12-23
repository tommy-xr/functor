// Shop mannequins: bare, pale and faceless, 1.8 m tall, facing north (z)
// from (0, 0). Plain colours only, so a crowd of them merges into one draw
// (`Model.fromScene`).

let v = Vec3.make
let c = Color.rgb
let sides = [-1.0, 1.0]
let skin = c(0.80, 0.77, 0.71)

// A limb from `a` to `b`: a ring of `n` at each of `stops`, (how far along, how round).
let limbOf = (n: float, stops: List<(float, float)>, a: Vec3.t, b: Vec3.t): Scene.t =>
  let d = b |> Vec3.sub(a) |> Vec3.normalize in
  let u = (if Math.abs(Vec3.z(d)) < 0.9 then v(0.0, 0.0, 1.0) else v(1.0, 0.0, 0.0)) |> Vec3.cross(d) |> Vec3.normalize in
  let w = d |> Vec3.cross(u) in
  Cars.loft(stops |> List.map((e) => let (t, r) = e in Rounds.ring(n, (x, y) =>
    Vec3.lerp(b, t, a) |> Vec3.add(u |> Vec3.scale(2.0 * r * x)) |> Vec3.add(w |> Vec3.scale(2.0 * r * y)))))
// `ra` round at `a`, `rb` at `b`, and a little full after its joint.
let limb = (a: Vec3.t, b: Vec3.t, ra: float, rb: float): Scene.t =>
  limbOf(8.0, [(-0.06, 0.55 * ra), (0.02, ra), (0.35, Math.lerp(rb, 0.25, ra) * 1.04), (0.98, rb), (1.05, 0.5 * rb)], a, b)
// A shape through ovals, each (height, half width, half depth, how far forward).
let ovals = (rows: List<(float, float, float, float)>): Scene.t =>
  Cars.loft(rows |> List.map((e) => let (y, w, d, f) = e in Rounds.ring(18.0, (x, z) => v(2.0 * w * x, y, f - 2.0 * d * z))))
// The trunk, from its fork to its neck.
let trunk: Scene.t = ovals([(0.83, 0.07, 0.06, 0.0), (0.88, 0.15, 0.10, -0.01), (0.96, 0.168, 0.112, -0.015), (1.05, 0.145, 0.098, 0.0), (1.14, 0.125, 0.088, 0.008),
  (1.27, 0.150, 0.108, 0.012), (1.38, 0.172, 0.104, 0.004), (1.45, 0.150, 0.080, -0.008), (1.49, 0.075, 0.062, -0.004), (1.56, 0.052, 0.054, 0.012)])
// An egg, narrower at the chin, and no face on it.
let head: Scene.t = ovals([(1.545, 0.035, 0.04, 0.045), (1.575, 0.056, 0.066, 0.034), (1.63, 0.070, 0.086, 0.020), (1.69, 0.077, 0.096, 0.010), (1.75, 0.070, 0.088, 0.004), (1.79, 0.045, 0.056, 0.0), (1.805, 0.014, 0.018, 0.0)])
// Flat of the hand, fingers together, from the wrist `a` towards `b`.
let hand = (a: Vec3.t, b: Vec3.t): Scene.t => limb(a, b, 0.034, 0.016)
let arm = (shoulder: Vec3.t, elbow: Vec3.t, wrist: Vec3.t, tip: Vec3.t): Scene.t =>
  Scene.group([limb(shoulder, elbow, 0.050, 0.038), limb(elbow, wrist, 0.040, 0.026), hand(wrist, tip)])
let leg = (hip: Vec3.t, knee: Vec3.t, ankle: Vec3.t): Scene.t =>
  Scene.group([limb(hip, knee, 0.082, 0.052), limb(knee, ankle, 0.054, 0.034),
    limb(ankle |> Vec3.add(v(0.0, -0.045, -0.04)), ankle |> Vec3.add(v(0.0, -0.062, 0.17)), 0.042, 0.026)])
// Each side's, `s` = -1 or 1, from its joints on the right.
let both = (f: (float) => Scene.t): Scene.t => Scene.group(sides |> List.map(f))
let shoulder = (s: float): Vec3.t => v(0.178 * s, 1.415, -0.005)
let straight: Scene.t = both((s) => leg(v(0.088 * s, 0.90, 0.0), v(0.092 * s, 0.50, 0.012), v(0.090 * s, 0.09, -0.01)))
let armDown = (s: float): Scene.t => arm(shoulder(s), v(0.225 * s, 1.13, -0.03), v(0.235 * s, 0.88, 0.04), v(0.225 * s, 0.70, 0.07))
// Its stand: a plate, and a rod to the calf.
let stand: Scene.t = Scene.group([Rounds.turned(16.0, [(0.19, 0.0), (0.19, 0.012)]), limb(v(0.09, 0.0, -0.09), v(0.09, 0.50, -0.03), 0.010, 0.010)]) |> Scene.lit(Kit.grey(0.30))
let bodyOf = (parts: List<Scene.t>): Scene.t => Scene.group(parts) |> Scene.lit(skin)

// Arms down; hands on a rail 1.1 m up; one hand held out; and sat on a seat
// 0.46 m up, forearms on a table.
let standing: Scene.t = Scene.group([stand, bodyOf([trunk, head, straight, both(armDown)])])
let leaning: Scene.t = Scene.group([stand, bodyOf([trunk, head, straight, both((s) => arm(shoulder(s), v(0.24 * s, 1.17, 0.04), v(0.19 * s, 1.15, 0.28), v(0.16 * s, 1.135, 0.45)))])])
let offering: Scene.t = Scene.group([stand, bodyOf([trunk, head, straight,
  armDown(-1.0), arm(shoulder(1.0), v(0.235, 1.15, 0.05), v(0.20, 1.17, 0.30), v(0.17, 1.19, 0.47))])])
let sat = -0.40
let sitting: Scene.t = bodyOf([
  Scene.group([trunk, head, both((s) => arm(shoulder(s), v(0.225 * s, 1.17, 0.08), v(0.16 * s, 1.20, 0.33), v(0.10 * s, 1.19, 0.49)))]) |> Scene.translate(v(0.0, sat, 0.0)),
  both((s) => leg(v(0.088 * s, 0.50, 0.02), v(0.10 * s, 0.50, 0.42), v(0.10 * s, 0.09, 0.40)))])
// A shop's stock: a head on its neck, and a forearm stood on its elbow, `y` up from 0.
let spareHead: Scene.t = bodyOf([head, limb(v(0.0, 1.46, 0.0), v(0.0, 1.57, 0.012), 0.062, 0.05)]) |> Scene.translate(v(0.0, -1.455, 0.0))
let spareHand: Scene.t = bodyOf([limb(v(0.0, 0.0, 0.0), v(0.0, 0.25, 0.0), 0.040, 0.026), hand(v(0.0, 0.25, 0.0), v(0.0, 0.43, 0.012))])

// One of `pose`, `tall` high, stood at (x, y, z), facing bearing `yaw`.
type Placed = { pose: Scene.t, tall: float, x: float, y: float, z: float, yaw: float }
let place = (p: Placed): Scene.t => p.pose |> Scene.rotateY(Angle.radians(p.yaw)) |> Scene.translate(v(p.x, p.y, p.z))
// What you'd bump into of it.
let solid = (p: Placed): Parks.Turned => Kit.box(p.x, p.y, p.z, 0.40, p.tall, 0.40)
