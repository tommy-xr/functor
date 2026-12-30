let level = () => File.exists(Path.of("a"))
let init = 0.0
let tick = (m, dt, tts) => m
let draw = (m, tts) => if level() then 0.0 else 1.0
