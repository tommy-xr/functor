// voice-note — hold to talk, release to send: `Sub.microphone` with every
// stage shown. Hold Space (desktop) or click and hold the left thumbstick
// (Quest). The clip goes to `url` as a 16 kHz WAV; the server's reply shows
// here. Any server that answers a POST will do.
//
//   functor -d examples/voice-note run native
//   functor -d examples/voice-note run vr      (adb reverse tcp:8765 tcp:8765)
//   functor -d examples/voice-note test

let url = "http://127.0.0.1:8765/clip"

type Msg = | Heard(event: Mic.event)

let init = { talking: false, status: "Hold Space or the left thumbstick to talk", level: 0.0, sending: false, reply: "" }

let held = (snapshot: Input.snapshot) =>
  List.any((k) => k == Key.Space, snapshot.heldKeys)
    || (match snapshot.xr with
        | Option.Some(xr) => xr.left.thumbstickPressed
        | Option.None => false)

let sampledInput = (model, snapshot: Input.snapshot) => { model with talking: held(snapshot) }

// Keep the sub declared after release, so its `Sent` arrives.
let subscriptions = (model) => Sub.microphone(url, model.talking, Heard)

let reply = (model, response) =>
  match response with
  | Net.Response(code, body) => { model with sending: false, status: $"Reply ({code})", reply: body }
  | Net.Failure(error) => { model with sending: false, status: "Not sent", reply: error }

let heard = (model, event) =>
  match event with
  | Mic.Listening(level, seconds, left) =>
    let listening = { model with level: level, status: $"Listening ({Math.ceil(left)} s left)" } in
    // A tick in the hand as the microphone opens.
    if seconds == 0.0 then (listening, Effect.haptic(Xr.Left, 0.4, 30ms)) else (listening, Effect.none())
  | Mic.Sending => ({ model with level: 0.0, sending: true, status: "Sending" }, Effect.none())
  | Mic.Sent(response) => (reply(model, response), Effect.none())
  | Mic.TooShort => ({ model with level: 0.0, status: "Too short: hold while you speak" }, Effect.none())
  | Mic.TooLong => ({ model with status: "That's the limit: sending" }, Effect.none())
  | Mic.Asking => ({ model with status: "Allow the microphone, then hold again" }, Effect.none())
  | Mic.Allowed => ({ model with status: "Microphone allowed: hold to talk" }, Effect.none())
  | Mic.Denied(how) => ({ model with status: how }, Effect.none())
  | Mic.Busy => ({ model with level: 0.0, status: "Push-to-talk has the microphone" }, Effect.none())
  | Mic.Unsupported => ({ model with status: "No microphone here yet" }, Effect.none())
  | Mic.Failed(message) => ({ model with level: 0.0, status: message }, Effect.none())

let update = (model, msg) =>
  match msg with
  | Heard(event) => heard(model, event)

let tick = (model, dt, tts) => model

let line = (text, y, color) =>
  Scene.text(text) |> Scene.scale(0.1) |> Scene.facing |> Scene.translate(Vec3.make(0.0, y, 2.0))
    |> Scene.emissive(color)

// The meter while listening, a turning cube while sending.
let indicator = (model, tts) =>
  if model.sending then
    Scene.cube() |> Scene.scale(0.12) |> Scene.rotateY(Angle.radians(tts * 4.0))
      |> Scene.translate(Vec3.make(0.0, 1.4, 2.0)) |> Scene.emissive(Color.rgb(0.25, 0.85, 0.9))
  else
    Scene.cube() |> Scene.scaleXYZ(0.02 + 1.2 * model.level, 0.06, 0.02)
      |> Scene.translate(Vec3.make(0.0, 1.4, 2.0)) |> Scene.emissive(Color.rgb(1.0, 0.3, 0.45))

let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.6, 0.0), Vec3.make(0.0, 1.5, 2.0)),
    Scene.group([
      line(model.status, 1.65, Color.rgb(1.0, 0.95, 0.8)),
      indicator(model, tts),
      Scene.textBlock(30.0, 4.0, model.reply) |> Scene.scale(0.07) |> Scene.facing
        |> Scene.translate(Vec3.make(0.0, 1.2, 2.0)) |> Scene.emissive(Color.rgb(0.8, 0.9, 1.0))
    ]))

// The stages a hold walks through.
let after = (model, event) =>
  match heard(model, event) with
  | (next, _) => next
let opened = after({ init with talking: true }, Mic.Listening(0.0, 0.0, 60.0))
expect opened.status == "Listening (60 s left)"
let sending = after(opened, Mic.Sending)
expect sending.sending
let replied = after(sending, Mic.Sent(Net.Response(200.0, "hello")))
expect replied.reply == "hello" && replied.sending == false
