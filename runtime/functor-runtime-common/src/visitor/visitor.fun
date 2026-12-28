// Lop over a running game (`POST /visitor`), and a Stilt beside it for each helper:
// how they come, stand on a spot, and leave. The shell steps and draws this; the game never sees it.
open Neon
/// Which way `up` the surface there faces; `size`: how tall it stands, in the game's
/// units; `diff`: the lines it is changing; `helpers`: how each of them feels.
type Spot = { at: Vec3.t, up: Vec3.t, size: float, mood: Mood, diff: List<string>, helpers: List<Mood> }
/// One place beside it, empty or not; `shown` and `since` as in `Model`.
type Helper = { mood: Mood, pose: Stilt.Pose, shown: float, since: float }
/// `shown`: 0 away, 1 standing there, between them beaming. `since`: how long it has
/// been in this mood; `worked`: at this diff.
type Model = { spot: Spot, pose: Lop.Pose, shown: float, t: float, since: float, worked: float, helpers: List<Helper> }

let origin = Vec3.make(0.0, 0.0, 0.0)
let nowhere: Spot = { at: origin, up: up, size: 1.0, mood: Neon.Curious, diff: [], helpers: [] }
// Where each helper stands, in Lop's units to the player's right of its foot.
let places = [70.0, -70.0, -118.0]
let empty: Helper = { mood: Neon.Curious, pose: Stilt.still, shown: 0.0, since: 0.0 }
let init: Model = { spot: nowhere, pose: Lop.still, shown: 0.0, t: 0.0, since: 0.0, worked: 0.0, helpers: places |> List.map((_) => empty) }
// What the shell builds a step's arguments with.
let to_ = (at: Vec3.t, up: Vec3.t, size: float, mood: Mood, diff: List<string>, helpers: List<Mood>): Option.t<Spot> => Option.Some({ at: at, up: up, size: size, mood: mood, diff: diff, helpers: helpers })
let leave: Option.t<Spot> = Option.None

/// Toward `wanted`, `None` when there is no such helper now.
let helped = (t: float, dt: float, h: Helper, wanted: Option.t<Mood>): Helper =>
  match wanted with
  | Option.None => { h with shown: Math.max(0.0, h.shown - dt / 1.1) }
  | Option.Some(mood) =>
    let since = if mood == h.mood then h.since + dt else 0.0 in
    { mood: mood, since: since, shown: Math.min(1.0, h.shown + dt / 1.4), pose: h.pose |> Stilt.blend(Stilt.pose(mood, t, since), 1.0 - Math.exp(-9.0 * dt)) }
/// Toward the spot `wanted`, or away from where it is.
let step = (m: Model, wanted: Option.t<Spot>, dt: float): Model =>
  let t = m.t + dt in
  // They come once Lop is there, and leave as it does.
  let moods = if m.shown < 1.0 then [] else wanted |> Option.map((s: Spot) => s.helpers) |> Option.defaultValue([]) in
  let m = { m with helpers: m.helpers |> List.indexedMap((i, h) => helped(t, dt, h, moods |> List.nth(i))) } in
  match wanted with
  | Option.None => { m with shown: Math.max(0.0, m.shown - dt / 1.1), t: t }
  | Option.Some(s) =>
    let k = if m.shown <= 0.0 then 1.0 else 1.0 - Math.exp(-7.0 * dt) in
    let since = if s.mood == m.spot.mood then m.since + dt else 0.0 in
    let worked = if m.shown >= 1.0 && s.mood == Neon.Focused && s.diff == m.spot.diff then m.worked + dt else 0.0 in
    { m with spot: { at: m.spot.at |> Vec3.lerp(s.at, k), up: turned(m.spot.up, s.up, k), size: Math.lerp(s.size, k, m.spot.size), mood: s.mood, diff: s.diff, helpers: s.helpers },
      pose: m.pose |> Lop.blend(Lop.pose(s.mood, t, since), 1.0 - Math.exp(-9.0 * dt)), shown: Math.min(1.0, m.shown + dt / 1.4), t: t, since: since, worked: worked }
// `k` of the way from facing `from` to `to_`; at once from a floor to a ceiling,
// which has no way between.
let turned = (from: Vec3.t, to_: Vec3.t, k: float): Vec3.t => if Vec3.dot(from, to_) < -0.9 then to_ else Vec3.normalize(from |> Vec3.lerp(to_, k))
let away = (m: Model): bool => m.shown <= 0.0 && List.all((h: Helper) => h.shown <= 0.0, m.helpers)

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
// Beaming, one is light first: that brightens until it is solid, and cools.
let isSolid = (shown: float): bool => shown > 0.5
let shine = (shown: float): float => if isSolid(shown) then 1.0 - Math.smoothstep(0.5, 0.9, shown) else Math.smoothstep(0.15, 0.5, shown)
let shining = (glint, shown: float): Scene.t => let k = shine(shown) in if k > 0.0 then glint(Color.rgb(0.55 * k, 0.95 * k, k)) else none
/// `curtain` at `middle`, `k` its scale. It hangs before the surface: nearer the
/// player, and as much smaller, it looks the same.
let hang = (s: Spot, eye: Vec3.t, flat: bool, yaw: float, middle: Vec3.t, k: float, curtain: Scene.t): Scene.t =>
  let over = (p: Vec3.t) => p |> Vec3.sub(s.at) |> Vec3.dot(s.up) in
  let right = Vec3.make(Math.cos(yaw), 0.0, 0.0 - Math.sin(yaw)) in
  let reach = k * (Curtain.across * Math.abs(Vec3.dot(right, s.up)) + Curtain.high * Math.abs(Vec3.y(s.up))) in
  let near = if flat then 1.0 else nearer(over(eye), over(middle) - reach) in
  curtain |> Scene.scale(k * near) |> Scene.rotateY(Angle.radians(yaw)) |> Scene.translate(eye |> Vec3.lerp(middle, near))
/// `way` along the surface facing `n`; any way there when it points straight at it.
let flatOn = (n: Vec3.t, way: Vec3.t): Vec3.t =>
  let along = way |> Vec3.sub(n |> Vec3.scale(Vec3.dot(way, n))) in
  if Vec3.length(along) < 0.05 then across(n) else Vec3.normalize(along)
/// It faces the player; down a wall seen head on.
let ahead = (n: Vec3.t, look: Vec3.t): Vec3.t => Vec3.normalize(look) |> Vec3.sub(up |> Vec3.scale(0.15)) |> flatOn(n)
// Its height in Lop's.
let small = 0.62
/// The helper `place` along the surface: its four feet on it, whichever way it faces.
let helper = (m: Model, eye: Vec3.t, flat: bool, yaw: float, place: float, h: Helper): Scene.t =>
  if h.shown <= 0.0 then none else
  let s = m.spot in let k = s.size / tall in
  let front = ahead(s.up, eye |> Vec3.sub(s.at)) in
  let side = Vec3.make(Math.cos(yaw), 0.0, 0.0 - Math.sin(yaw)) |> flatOn(s.up) in
  let foot = s.at |> Vec3.add(side |> Vec3.scale(place * k)) in
  Scene.group([
    Scene.group([if isSolid(h.shown) then Stilt.stand(h.mood, m.t, h.pose) else none, shining((c) => Stilt.glint(m.t, h.pose, c), h.shown)]) |> Scene.scale(k * small) |> pose(foot, front, s.up),
    if h.shown < 1.0 then Curtain.draw(m.t + place, h.shown, false, 0.0, [], Neon.pink) |> hang(s, eye, flat, yaw, foot |> Vec3.add(s.up |> Vec3.scale(30.0 * k * small)), k * small) else none])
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
  let solid = isSolid(m.shown) in
  let head = Scene.group([if solid then Lop.head(s.mood, m.t, p) else none, shining((c) => Lop.glint(p, c), m.shown)]) |> Scene.scale(k) |> Scene.rotateX(Angle.radians(0.0 - pitch)) |> Scene.rotateY(Angle.radians(yaw))
    |> Scene.translate(middle) in
  let curtain = Curtain.draw(m.t, m.shown, s.mood == Neon.Focused, m.worked, s.diff, Lop.light(s.mood)) |> hang(s, eye, flat, yaw, middle, k) in
  let helpers = places |> List.indexedMap((i, place) => m.helpers |> List.nth(i) |> Option.defaultValue(empty) |> helper(m, eye, flat, yaw, place)) in
  Frame.createLit(Camera3D.lookAt(eye, s.at), Scene.group([if solid then base else none, head, curtain, ..helpers]), lamps)
    |> Frame.withClearColor(horizon) |> Frame.withSkyGradient(zenith)

let there = to_(Vec3.make(1.0, 2.0, 3.0), Vec3.make(0.0, 1.0, 0.0), 0.5, Neon.Focused, [], [])
let come = List.range(90.0) |> List.fold((m: Model, _) => step(m, there, 1.0 / 60.0), init)
// It appears where it is wanted, not on its way there from the origin.
expect Vec3.distance(step(init, there, 0.01).spot.at, Vec3.make(1.0, 2.0, 3.0)) < 0.001
expect come.shown == 1.0
expect not away(come)
expect away(List.range(90.0) |> List.fold((m: Model, _) => step(m, leave, 1.0 / 60.0), come))
// Its typing starts once it stands there, and again with another diff.
let after = (n: float, s: Option.t<Spot>, m: Model): Model => List.range(n) |> List.fold((m: Model, _) => step(m, s, 0.1), m)
let editing = (line: string) => to_(origin, up, 1.0, Neon.Focused, [line], [])
expect after(15.0, editing("+ a"), init).worked < 0.2
expect after(20.0, editing("+ a"), init).worked > 0.4
expect (init |> after(20.0, editing("+ a")) |> after(1.0, editing("+ b"))).worked == 0.0
expect (let m = after(25.0, editing("+ a"), init) in let eye = Vec3.make(0.0, 1.0, 5.0) in not Frame.equals(draw(m, eye, false), draw({ m with worked: 0.0 }, eye, false)))
// A helper comes once Lop is there, and leaves alone when it is done.
let helping = (moods: List<Mood>) => to_(origin, up, 1.0, Neon.Focused, [], moods)
let shownOf = (m: Model): List<float> => m.helpers |> List.map((h: Helper) => h.shown)
expect shownOf(init |> after(14.0, helping([Neon.Focused]))) == [0.0, 0.0, 0.0]
expect shownOf(init |> after(40.0, helping([Neon.Focused, Neon.Curious]))) == [1.0, 1.0, 0.0]
expect (init |> after(40.0, helping([Neon.Focused])) |> after(12.0, helping([]))).shown == 1.0
expect shownOf(init |> after(40.0, helping([Neon.Focused])) |> after(12.0, helping([]))) == [0.0, 0.0, 0.0]
expect away(init |> after(40.0, helping([Neon.Focused])) |> after(12.0, leave))
// It faces the player along a floor, and down a wall seen head on.
expect Vec3.distance(ahead(up, Vec3.make(0.0, 3.0, 5.0)), Vec3.make(0.0, 0.0, 1.0)) < 0.001
expect Vec3.distance(ahead(Vec3.make(0.0, 0.0, 1.0), Vec3.make(0.0, 0.0, 5.0)), Vec3.make(0.0, -1.0, 0.0)) < 0.001
expect Vec3.y(turned(up, Vec3.make(0.0, -1.0, 0.0), 0.1)) == -1.0
// Straight up from a floor, down from a ceiling, and up along a wall.
expect Vec3.y(stemOf(Vec3.make(0.0, 1.0, 0.0))) == 1.0
expect Vec3.y(stemOf(Vec3.make(0.0, -1.0, 0.0))) == -1.0
expect Vec3.y(stemOf(Vec3.make(0.0, 0.0, 1.0))) > 0.7
expect nearer(3.0, 1.0) == 1.0
expect Math.abs(nearer(3.0, -1.0) - 0.735) < 0.001
