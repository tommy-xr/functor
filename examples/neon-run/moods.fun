// Lop alone, in any mood, for the landing page. Keys 1 to 5 set the mood.
open Neon
type Model = { mood: Mood, pose: Lop.Pose, t: float, since: float }
let init: Model = { mood: Curious, pose: Lop.pose(Curious, 0.0, 0.0), t: 0.0, since: 0.0 }
let input = (m: Model, key, isDown): Model =>
  let feel = (mood: Mood): Model => if isDown && mood != m.mood then { m with mood: mood, since: 0.0 } else m in
  match key with
  | Key.Num1 => feel(Curious)
  | Key.Num2 => feel(Focused)
  | Key.Num3 => feel(Pleased)
  | Key.Num4 => feel(Waiting)
  | Key.Num5 => feel(Stuck)
  | _ => m
let tick = (m: Model, dt, tts): Model =>
  { m with pose: m.pose |> Lop.blend(Lop.pose(m.mood, m.t, m.since), 1.0 - Math.exp(-9.0 * dt)), t: m.t + dt, since: m.since + dt }
/// Lop on the spot at the origin, turned a little from side to side.
let lop = (m: Model): Scene.t =>
  let p = m.pose in
  let arm = Vec3.make(p.x, p.y, p.z) in
  let along = Vec3.normalize(arm) in
  Scene.group([
    Lop.probe(m.mood, Vec3.length(arm)) |> pose(Vec3.make(0.0, 0.0, 0.0), Vec3.make(1.0, 0.0, 0.0) |> Vec3.cross(along), along),
    Lop.mark(m.mood) |> Scene.rotateX(-90deg) |> at(0.0, 0.5, 0.0),
    Lop.head(m.mood, m.t, p) |> at(p.x, p.y, p.z)])
    |> Scene.rotateY(deg(8.0 * Math.sin(m.t * 0.7))) |> Scene.scale(scale)
let draw = (m: Model, tts) =>
  shot(Vec3.make(0.0, 1.05, 3.7), Vec3.make(0.0, 0.8, 0.0), [pool(0.0, 0.0, if m.mood == Waiting then amber else cyan)], [lop(m)])

let after = (key, m: Model): Model => List.range(60.0) |> List.fold((m: Model, _) => tick(m, 1.0 / 60.0, 0.0), input(m, key, true))
expect after(Key.Num4, init).mood == Waiting
expect after(Key.Num4, init).pose.y > init.pose.y + 10.0
