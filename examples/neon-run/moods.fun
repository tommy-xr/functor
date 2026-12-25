// Gyro alone, in any mood, for the landing page. Keys 1 to 5 set the mood.
open Neon
type Model = { mood: float, t: float }
let init: Model = { mood: 0.0, t: 0.0 }
let input = (m: Model, key, isDown): Model =>
  if not isDown then m else
  match key with
  | Key.Num1 => { m with mood: 0.0 }
  | Key.Num2 => { m with mood: 1.0 }
  | Key.Num3 => { m with mood: 2.0 }
  | Key.Num4 => { m with mood: 3.0 }
  | Key.Num5 => { m with mood: 4.0 }
  | _ => m
let tick = (m: Model, dt, tts): Model => { m with t: m.t + dt }
let draw = (m: Model, tts) =>
  let mood = moods |> List.nth(m.mood) |> Option.defaultValue(Neon.Curious) in
  shot(Vec3.make(0.0, 1.1, 3.1), Vec3.make(0.0, 0.92, 0.0), [pool(0.0, 0.0, lamp(mood, cyan))], [stand(Gyro.agent, mood, m.t, 0.0, 0.0, 1.0, 10.0 * Math.sin(m.t * 0.7))])
