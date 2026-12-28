// Lop on black, for a page to blend over itself. Same keys as moods.fun.
open Neon
let init = Moods.init
let input = Moods.input
let tick = Moods.tick
let draw = (m: Moods.Model, tts) =>
  Frame.createLit(Camera3D.lookAt(Vec3.make(0.0, 1.0, 3.4), Vec3.make(0.0, 0.93, 0.0)), Moods.lop(m), lights([]))
    |> Frame.withClearColor(Color.rgb(0.0, 0.0, 0.0))
