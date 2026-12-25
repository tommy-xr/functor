// Gyro on black, for a page to blend over itself. Same keys as moods.fun.
open Neon
let init = Moods.init
let input = Moods.input
let tick = Moods.tick
let draw = (m: Moods.Model, tts) =>
  let mood = moods |> List.nth(m.mood) |> Option.defaultValue(Neon.Curious) in
  Frame.createLit(Camera3D.lookAt(Vec3.make(0.0, 1.1, 3.1), Vec3.make(0.0, 0.92, 0.0)),
    stand(Gyro.agent, mood, m.t, 0.0, 0.0, 1.0, 14.0 * Math.sin(m.t * 0.7)), lights([pool(0.0, 0.0, lamp(mood, cyan))]))
    |> Frame.withClearColor(Color.rgb(0.0, 0.0, 0.0))
