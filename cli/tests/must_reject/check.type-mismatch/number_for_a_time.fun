type Msg = | Tick
let subscriptions = (m) => Sub.every(0.5, Tick)
