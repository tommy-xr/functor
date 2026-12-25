// Gyro over a running game (`POST /visitor`): how it comes, stands on a spot, and
// leaves. The shell steps and draws this; the game never sees it.
open Neon
/// Which way `up` the surface there faces; `size`: how tall it stands, in the game's units.
type Spot = { at: Vec3.t, up: Vec3.t, size: float, mood: Mood }
/// `shown`: 0 away, 1 standing there.
type Model = { spot: Spot, shown: float, t: float }

let origin = Vec3.make(0.0, 0.0, 0.0)
let nowhere: Spot = { at: origin, up: Vec3.make(0.0, 1.0, 0.0), size: 1.0, mood: Neon.Curious }
let init: Model = { spot: nowhere, shown: 0.0, t: 0.0 }
// What the shell builds a step's arguments with.
let vec = Vec3.make
let to_ = (at: Vec3.t, up: Vec3.t, size: float, mood: Mood): Option.t<Spot> => Option.Some({ at: at, up: up, size: size, mood: mood })
let leave: Option.t<Spot> = Option.None

/// Toward the spot `wanted`, or away from where it is.
let step = (m: Model, wanted: Option.t<Spot>, dt: float): Model =>
  let t = m.t + dt in
  match wanted with
  | Option.None => { m with shown: Math.max(0.0, m.shown - dt / 0.35), t: t }
  | Option.Some(s) =>
    let k = if m.shown <= 0.0 then 1.0 else 1.0 - Math.exp(-7.0 * dt) in
    { spot: { at: m.spot.at |> Vec3.lerp(s.at, k), up: turned(m.spot.up |> Vec3.lerp(s.up, k), s.up), size: Math.lerp(s.size, k, m.spot.size), mood: s.mood },
      shown: Math.min(1.0, m.shown + dt / 0.6), t: t }
// Halfway from a floor to a ceiling there is no way up.
let turned = (up: Vec3.t, then_: Vec3.t): Vec3.t => if Vec3.length(up) < 0.05 then then_ else Vec3.normalize(up)
let away = (m: Model): bool => m.shown <= 0.0

// Some direction along the surface facing `n`.
let across = (n: Vec3.t): Vec3.t => Vec3.normalize(n |> Vec3.cross(if Math.abs(Vec3.y(n)) > 0.9 then Vec3.make(0.0, 0.0, 1.0) else up))
// Which way it stands: on a wall it rises, clear of what it points at and of the floor.
let stemOf = (n: Vec3.t): Vec3.t => Vec3.normalize(n |> Vec3.add(up |> Vec3.scale(1.0 - Math.abs(Vec3.y(n)))))

// Mood and `t` alone decide its parts; `tall` is their height.
let tall = 71.0
let draw = (m: Model, eye: Vec3.t) =>
  let s = m.spot in
  // It comes down onto the spot, growing.
  let rise = 1.0 - Math.pow(1.0 - m.shown, 3.0) in
  let k = Math.max(0.001, s.size * rise / tall) in
  let foot = s.at |> Vec3.add(s.up |> Vec3.scale((1.0 - rise) * s.size)) in
  let p = Gyro.parts(s.mood, m.t) in
  let stem = stemOf(s.up) in
  let middle = foot |> Vec3.add(stem |> Vec3.scale(p.reach * k)) in
  // It looks at the player, and half way up or down to them.
  let gaze = eye |> Vec3.sub(middle) in
  let flat = Math.sqrt(Vec3.x(gaze) * Vec3.x(gaze) + Vec3.z(gaze) * Vec3.z(gaze)) in
  let yaw = Math.atan2(Vec3.x(gaze), Vec3.z(gaze)) in
  let pitch = 0.5 * Math.atan2(Vec3.y(gaze), flat) in
  let base = Scene.group([p.base |> pose(origin, across(stem), stem), mark(s.mood, m.t) |> pose(s.up |> Vec3.scale(0.5), s.up, across(s.up))])
    |> Scene.scale(k) |> at(Vec3.x(foot), Vec3.y(foot), Vec3.z(foot)) in
  let head = p.head |> Scene.rotateZ(deg(p.lean)) |> Scene.scale(k) |> Scene.rotateX(Angle.radians(0.0 - pitch)) |> Scene.rotateY(Angle.radians(yaw))
    |> at(Vec3.x(middle), Vec3.y(middle), Vec3.z(middle)) in
  Frame.createLit(Camera3D.lookAt(eye, s.at), Scene.group([base, head]), lights([]))
    |> Frame.withClearColor(horizon) |> Frame.withSkyGradient(zenith)

let there = to_(Vec3.make(1.0, 2.0, 3.0), Vec3.make(0.0, 1.0, 0.0), 0.5, Neon.Focused)
let come = List.range(60.0) |> List.fold((m: Model, _) => step(m, there, 1.0 / 60.0), init)
// It appears where it is wanted, not on its way there from the origin.
expect Vec3.distance(step(init, there, 0.01).spot.at, Vec3.make(1.0, 2.0, 3.0)) < 0.001
expect come.shown == 1.0
expect not away(come)
expect away(List.range(60.0) |> List.fold((m: Model, _) => step(m, leave, 1.0 / 60.0), come))
// Straight up from a floor, down from a ceiling, and up along a wall.
expect Vec3.y(stemOf(Vec3.make(0.0, 1.0, 0.0))) == 1.0
expect Vec3.y(stemOf(Vec3.make(0.0, -1.0, 0.0))) == -1.0
expect Vec3.y(stemOf(Vec3.make(0.0, 0.0, 1.0))) > 0.7
