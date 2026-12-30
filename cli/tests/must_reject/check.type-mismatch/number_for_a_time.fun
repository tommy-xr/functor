type Msg = | Tick
let init = 0.0
let tick = (m, dt, tts) => m
let update = (m, msg: Msg) => m
let subscriptions = (m) => Sub.every(0.5, Tick)
let draw = (m, tts) => 0.0
