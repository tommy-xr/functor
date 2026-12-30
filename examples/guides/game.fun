// examples/guides — lines and rings that show a player something: an enemy's
// route, a tower's range and view, where a shot will go, and the trail it left.
// Everything derives from tts, so it renders the same under --fixed-time.

let at = (x: float, z: float): Vec3.t => Vec3.make(x, 0.12, z)

// Fixed, so it is built and uploaded once.
let route =
  [at(-5.4, -3.0), at(-2.0, -3.0), at(-2.0, 2.5), at(2.0, 2.5), at(2.0, -1.0), at(5.4, -1.0)]
  |> Scene.polyline(0.18)
  |> Scene.lit(Color.rgb(0.95, 0.65, 0.25))

let ground =
  Scene.plane() |> Scene.lit(Color.rgb(0.16, 0.19, 0.27)) |> Scene.scaleXYZ(14.0, 1.0, 9.0)

let tower = (color: Color.t, facing: Angle.t): Scene.t =>
  Scene.group([
    Scene.cylinder() |> Scene.lit(Color.rgb(0.6, 0.64, 0.75)) |> Scene.scaleXYZ(0.7, 1.4, 0.7)
      |> Scene.translate(Vec3.make(0.0, 0.7, 0.0)),
    // How far it reaches, and the 60° it watches.
    Scene.ring(0.05, 2.0) |> Scene.emissive(color) |> Scene.opacity(0.45),
    Scene.arc(0.14, 2.0, Angle.degrees(60.0)) |> Scene.emissive(color)
      |> Scene.rotateY(Angle.degrees(-30.0)) |> Scene.rotateY(facing),
  ]) |> Scene.castShadows(false)

// Where a ball thrown from the tower is after `t` seconds.
let throwAt = (t: float): Vec3.t =>
  Vec3.make(-4.4 + t * 3.4, 1.5 + t * 4.0 - t * t * 2.4, 0.4 + t * 0.7)

// The throw to come. It never changes, so this too is built once.
let preview =
  List.range(25.0) |> List.map((i) => throwAt(i / 12.0)) |> Scene.polyline(0.03)
  |> Scene.emissive(Color.rgb(1.0, 0.85, 0.35)) |> Scene.opacity(0.35) |> Scene.castShadows(false)

let init = {}
let tick = (m, dts, tts) => m

let draw = (m, tts) =>
  let turn = Angle.degrees(90.0 * Math.sin(tts * 1.5707963)) in
  let t = Math.mod(tts, 2.0) in
  let ball = throwAt(t) in
  let trail = List.range(24.0) |> List.map((i) => throwAt(Math.max(0.0, t - i * 0.02))) in
  let gold = Color.rgb(1.0, 0.85, 0.35) in
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(0.0, 9.0, -11.0), Vec3.make(0.0, 0.4, -0.3)),
    Scene.group([
      ground,
      route,
      tower(Color.rgb(0.35, 1.0, 0.65), turn) |> Scene.translate(Vec3.make(-4.4, 0.08, 0.4)),
      tower(Color.rgb(0.45, 0.75, 1.0), Angle.degrees(180.0)) |> Scene.translate(Vec3.make(4.2, 0.08, 1.8)),
      preview,
      // The trail moves with the ball, so it is rebuilt every frame.
      trail |> Scene.polyline(0.12) |> Scene.emissive(gold),
      Scene.sphere() |> Scene.lit(gold) |> Scene.scale(0.4) |> Scene.translate(ball),
      Scene.line(0.06, Vec3.make(4.2, 1.3, 1.8), ball) |> Scene.emissive(Color.rgb(1.0, 0.35, 0.4)),
    ]),
    [Light.ambient(Color.rgb(0.45, 0.45, 0.55)),
     Light.directional(Vec3.make(-0.4, -1.0, 0.5), Color.rgb(1.0, 0.95, 0.85), 1.6) |> Light.castShadows])

