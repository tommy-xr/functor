// Lop over a running game (`POST /visitor`): how it comes, stands on a spot, and
// leaves. The shell steps and draws this; the game never sees it.
open Neon
/// Which way `up` the surface there faces; `size`: how tall it stands, in the game's
/// units; `diff`: the lines it is changing.
type Spot = { at: Vec3.t, up: Vec3.t, size: float, mood: Mood, diff: List<string> }
/// `shown`: 0 away, 1 standing there, between them beaming. `since`: how long it has
/// been in this mood; `worked`: at this diff.
type Model = { spot: Spot, pose: Lop.Pose, shown: float, t: float, since: float, worked: float }

let origin = Vec3.make(0.0, 0.0, 0.0)
let nowhere: Spot = { at: origin, up: up, size: 1.0, mood: Neon.Curious, diff: [] }
let init: Model = { spot: nowhere, pose: Lop.still, shown: 0.0, t: 0.0, since: 0.0, worked: 0.0 }
// What the shell builds a step's arguments with.
let to_ = (at: Vec3.t, up: Vec3.t, size: float, mood: Mood, diff: List<string>): Option.t<Spot> => Option.Some({ at: at, up: up, size: size, mood: mood, diff: diff })
let leave: Option.t<Spot> = Option.None

/// Toward the spot `wanted`, or away from where it is.
let step = (m: Model, wanted: Option.t<Spot>, dt: float): Model =>
  let t = m.t + dt in
  match wanted with
  | Option.None => { m with shown: Math.max(0.0, m.shown - dt / 1.1), t: t }
  | Option.Some(s) =>
    let k = if m.shown <= 0.0 then 1.0 else 1.0 - Math.exp(-7.0 * dt) in
    let since = if s.mood == m.spot.mood then m.since + dt else 0.0 in
    let worked = if m.shown >= 1.0 && s.mood == Neon.Focused && s.diff == m.spot.diff then m.worked + dt else 0.0 in
    { spot: { at: m.spot.at |> Vec3.lerp(s.at, k), up: turned(m.spot.up, s.up, k), size: Math.lerp(s.size, k, m.spot.size), mood: s.mood, diff: s.diff },
      pose: m.pose |> Lop.blend(Lop.pose(s.mood, t, since), 1.0 - Math.exp(-9.0 * dt)), shown: Math.min(1.0, m.shown + dt / 1.4), t: t, since: since, worked: worked }
// `k` of the way from facing `from` to `to_`; at once from a floor to a ceiling,
// which has no way between.
let turned = (from: Vec3.t, to_: Vec3.t, k: float): Vec3.t => if Vec3.dot(from, to_) < -0.9 then to_ else Vec3.normalize(from |> Vec3.lerp(to_, k))
let away = (m: Model): bool => m.shown <= 0.0

// Some direction along the surface facing `n`.
let across = (n: Vec3.t): Vec3.t => Vec3.normalize(n |> Vec3.cross(if Math.abs(Vec3.y(n)) > 0.9 then Vec3.make(0.0, 0.0, 1.0) else up))
// Which way it stands: on a wall it rises, clear of what it points at and of the floor.
let stemOf = (n: Vec3.t): Vec3.t => Vec3.normalize(n |> Vec3.add(up |> Vec3.scale(1.0 - Math.abs(Vec3.y(n)))))

/// How far along the way from an eye `from` above a surface to a point `to_` above
/// it, or under it, the surface is still behind.
let nearer = (from: float, to_: float): float => if to_ >= 0.0 || from <= 0.0 then 1.0 else Math.max(0.2, 0.98 * from / (from - to_))

// Its height in Lop's units, ears up.
let tall = 80.0
let lamps = [
  Light.ambient(Color.rgb(0.50, 0.48, 0.60)),
  Light.directional(Vec3.make(-0.5, -1.0, -0.7), Color.rgb(1.0, 0.95, 0.88), 0.85),
  Light.directional(Vec3.make(0.8, -0.2, -0.6), Color.rgb(0.55, 0.45, 1.0), 0.45)]
/// `flat`: seen without perspective.
let draw = (m: Model, eye: Vec3.t, flat: bool) =>
  let s = m.spot in let p = m.pose in
  let k = s.size / tall in let foot = s.at in
  // Its head is level on any surface, and faces the player.
  let look = eye |> Vec3.sub(foot) in
  let yaw = Math.atan2(Vec3.x(look), Vec3.z(look)) in
  let right = Vec3.make(Math.cos(yaw), 0.0, 0.0 - Math.sin(yaw)) in
  let front = Vec3.make(Math.sin(yaw), 0.0, Math.cos(yaw)) in
  // Lower from a ceiling, clear of its ears.
  let stem = stemOf(s.up) in
  let arm = stem |> Vec3.scale(p.y + 22.0 * Math.max(0.0, 0.0 - Vec3.y(stem))) |> Vec3.add(right |> Vec3.scale(p.x)) |> Vec3.add(front |> Vec3.scale(p.z)) in
  let middle = foot |> Vec3.add(arm |> Vec3.scale(k)) in
  // Half way up or down to them.
  let pitch = 0.5 * Math.atan2(Vec3.y(look) - Vec3.y(arm) * k, Math.hypot(Vec3.x(look), Vec3.z(look))) in
  let along = Vec3.normalize(arm) in
  let base = Scene.group([Lop.probe(s.mood, Vec3.length(arm)) |> pose(origin, across(along), along), Lop.mark(s.mood) |> pose(s.up |> Vec3.scale(0.5), s.up, across(s.up))])
    |> Scene.scale(k) |> Scene.translate(foot) in
  // Beaming, it is light first: that brightens until it is solid, and cools.
  let solid = m.shown > 0.5 in
  let shine = if solid then 1.0 - Math.smoothstep(0.5, 0.9, m.shown) else Math.smoothstep(0.15, 0.5, m.shown) in
  let head = Scene.group([if solid then Lop.head(s.mood, m.t, p) else none, if shine > 0.0 then Lop.glint(p, Color.rgb(0.55 * shine, 0.95 * shine, shine)) else none]) |> Scene.scale(k) |> Scene.rotateX(Angle.radians(0.0 - pitch)) |> Scene.rotateY(Angle.radians(yaw))
    |> Scene.translate(middle) in
  // The curtain hangs before the surface: nearer the player, and as much smaller,
  // it looks the same.
  let over = (p: Vec3.t) => p |> Vec3.sub(s.at) |> Vec3.dot(s.up) in
  let reach = k * (Curtain.across * Math.abs(Vec3.dot(right, s.up)) + Curtain.high * Math.abs(Vec3.y(s.up))) in
  let near = if flat then 1.0 else nearer(over(eye), over(middle) - reach) in
  let hung = eye |> Vec3.lerp(middle, near) in
  let curtain = Curtain.draw(m.t, m.shown, s.mood == Neon.Focused, m.worked, s.diff, Lop.light(s.mood)) |> Scene.scale(k * near) |> Scene.rotateY(Angle.radians(yaw)) |> Scene.translate(hung) in
  Frame.createLit(Camera3D.lookAt(eye, s.at), Scene.group([if solid then base else none, head, curtain]), lamps)
    |> Frame.withClearColor(horizon) |> Frame.withSkyGradient(zenith)

let there = to_(Vec3.make(1.0, 2.0, 3.0), Vec3.make(0.0, 1.0, 0.0), 0.5, Neon.Focused, [])
let come = List.range(90.0) |> List.fold((m: Model, _) => step(m, there, 1.0 / 60.0), init)
// It appears where it is wanted, not on its way there from the origin.
expect Vec3.distance(step(init, there, 0.01).spot.at, Vec3.make(1.0, 2.0, 3.0)) < 0.001
expect come.shown == 1.0
expect not away(come)
expect away(List.range(90.0) |> List.fold((m: Model, _) => step(m, leave, 1.0 / 60.0), come))
// Its typing starts once it stands there, and again with another diff.
let after = (n: float, s: Option.t<Spot>, m: Model): Model => List.range(n) |> List.fold((m: Model, _) => step(m, s, 0.1), m)
let editing = (line: string) => to_(origin, up, 1.0, Neon.Focused, [line])
expect after(15.0, editing("+ a"), init).worked < 0.2
expect after(20.0, editing("+ a"), init).worked > 0.4
expect (init |> after(20.0, editing("+ a")) |> after(1.0, editing("+ b"))).worked == 0.0
expect (let m = after(25.0, editing("+ a"), init) in let eye = Vec3.make(0.0, 1.0, 5.0) in not Frame.equals(draw(m, eye, false), draw({ m with worked: 0.0 }, eye, false)))
expect Vec3.y(turned(up, Vec3.make(0.0, -1.0, 0.0), 0.1)) == -1.0
// Straight up from a floor, down from a ceiling, and up along a wall.
expect Vec3.y(stemOf(Vec3.make(0.0, 1.0, 0.0))) == 1.0
expect Vec3.y(stemOf(Vec3.make(0.0, -1.0, 0.0))) == -1.0
expect Vec3.y(stemOf(Vec3.make(0.0, 0.0, 1.0))) > 0.7
expect nearer(3.0, 1.0) == 1.0
expect Math.abs(nearer(3.0, -1.0) - 0.735) < 0.001
