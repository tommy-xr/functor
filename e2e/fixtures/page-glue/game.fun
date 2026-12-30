// page-glue e2e fixture: the model echoes every kind of input the web pages
// deliver, so e2e/page-glue.mjs can read it back with `__state`.

type Msg =
  | Hit
  | SetName(name: string)
  | SetTitle(title: string)
  | WebHit

type Model = {
  keys: float, left: float, right: float, middle: float, wheel: float, x: float, y: float,
  fingers: float, hits: float, name: string, title: string, webHits: float
}

let init: Model = {
  keys: 0.0, left: 0.0, right: 0.0, middle: 0.0, wheel: 0.0, x: 0.0, y: 0.0,
  fingers: 0.0, hits: 0.0, name: "", title: "", webHits: 0.0
}

let update = (m: Model, msg: Msg): Model =>
  match msg with
  | Hit => { m with hits: m.hits + 1.0 }
  | SetName(name) => { m with name: name }
  | SetTitle(title) => { m with title: title }
  | WebHit => { m with webHits: m.webHits + 1.0 }

let input = (m: Model, key, isDown): Model =>
  if isDown then { m with keys: m.keys + 1.0 } else m

let mouseMove = (m: Model, x, y): Model => { m with x: x, y: y }
let mouseWheel = (m: Model, delta): Model => { m with wheel: m.wheel + delta }
let mouseButton = (m: Model, button, isDown): Model =>
  if not isDown then m
  else if button == Mouse.Left then { m with left: m.left + 1.0 }
  else if button == Mouse.Right then { m with right: m.right + 1.0 }
  else { m with middle: m.middle + 1.0 }

let sampledInput = (m: Model, snap: Input.snapshot): Model =>
  match snap.touch with
  | Option.Some(t) => { m with fingers: List.length(t.touches) }
  | Option.None => m

let tick = (m: Model, dt: float, tts: float): Model => m

let draw = (m: Model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 1.5, -4.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube() |> Scene.emissive(Color.rgb(0.35, 0.75, 0.55)) |> Scene.rotateY(Angle.degrees(m.x))
  )

let ui = (m: Model) =>
  Ui.column([
    Ui.button("a wide button", Hit),
    Ui.textInput(m.name, SetName),
    Ui.text($"keys {m.keys}  left {m.left}  wheel {m.wheel}"),
    Ui.text($"look {m.x}  {m.y}"),
    Ui.text($"hits {m.hits}  name {m.name}  title {m.title}"),
  ]) |> Ui.panel(Ui.topLeft())

let webview = (m: Model) =>
  Html.div([Attr.styles([Style.marginPx(200.0)])], [
    Html.input([Attr.value(m.title), Attr.placeholder("title"), Attr.onInput(SetTitle)]),
    Html.button([Attr.onClick(WebHit)], [Html.text("web")]),
    Html.button([Attr.attr("disabled", ""), Attr.onClick(WebHit)], [Html.text("off")]),
  ])
