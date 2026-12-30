let config = if Map.isEmpty(Launch.args()) then Config.create() else Config.create()
let init = 0.0
let tick = (m, dt, tts) => m
let draw = (m, tts) => 0.0
