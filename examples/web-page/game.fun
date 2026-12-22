// A live web page on a panel (`Frame.withWebPage`; Quest only). Point the right
// controller at it: the trigger is a finger (a pull taps, a drag scrolls), the
// thumbstick scrolls.
let pageUrl = "http://127.0.0.1:8777/"
let wide = 1.6
let high = 1.0
let away = 1.5

let init = { at: Option.None, pressed: false, scroll: 0.0 }

let eye = Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0), Vec3.make(0.0, 0.0, away))
let page = RenderTarget.named("page") |> RenderTarget.sized(1600.0, 1000.0)

// Where a ray meets the panel, 0..1 from its top left. The view looks along
// +Z, so the panel's left is +X.
let hit = (p: Camera3D.mappedPose) =>
  if p.forward.z <= 0.001 then Option.None
  else
    let t = (away - p.position.z) / p.forward.z in
    let x = 0.5 - (p.position.x + p.forward.x * t) / wide in
    let y = 0.5 - (p.position.y + p.forward.y * t) / high in
    if x >= 0.0 && x <= 1.0 && y >= 0.0 && y <= 1.0 then Option.Some({ x: x, y: y }) else Option.None

let sampledInput = (m, snapshot: Input.snapshot) =>
  match snapshot.xr with
  | Option.None => m
  | Option.Some(xr) =>
    let at = xr.right.aim |> Option.bind((aim) => hit(Camera3D.mapTrackedPose(eye, aim))) in
    { m with at: at, pressed: xr.right.trigger > 0.5, scroll: 0.0 - xr.right.thumbstick.y * 2000.0 }

let tick = (m, dt, tts) => m

let panel = Scene.quad() |> Scene.rotateY(Angle.degrees(180.0)) |> Scene.scaleXYZ(wide, high, 1.0)

let cursor = (at) =>
  Scene.sphere() |> Scene.scale(0.012) |> Scene.emissive(Color.rgb(0.2, 0.9, 1.0))
    |> Scene.translate(Vec3.make((0.5 - at.x) * wide, (0.5 - at.y) * high, away - 0.005))

let draw = (m, tts) =>
  // Shown until the page paints, and where there is no browser.
  let standIn = Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 1.0), Vec3.make(0.0, 0.0, 0.0)), Scene.group([])) |> Frame.withClearColor(Color.rgb(0.1, 0.12, 0.2)) in
  Frame.create(eye, Scene.group(
    [panel |> Scene.screen(page) |> Scene.translate(Vec3.make(0.0, 0.0, away))]
      |> List.append(m.at |> Option.map((at) => [cursor(at)]) |> Option.defaultValue([]))))
    |> Frame.withRenderTarget(page, standIn)
    |> Frame.withWebPage(page, { url: pageUrl, pointer: m.at, pressed: m.pressed, scroll: m.scroll })
