// The calls the editor marks with `!`, and the ones it doesn't.

type Msg =
  | Jump

let level = World.load("level.bin")

let player = Physics.tag("player")

let height = () => Physics.position(player).y

let grounded = () => height() < 1.0

let init = { jumps: 0.0 }

let tick = (model, dt: float, tts: float) =>
  if grounded() then { jumps: 0.0 } else model

let update = (model, msg: Msg) =>
  ({ model with jumps: model.jumps + 1.0 }, Physics.applyImpulse(player, Vec3.make(0.0, 5.0, 0.0)))

let ui = (model) => Ui.button("Jump", Jump)
