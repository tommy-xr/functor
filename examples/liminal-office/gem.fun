// The power-up: a dark diamond, its edges lit, turning in the air.

let v = Vec3.make
// Its height either way for each metre out to a corner.
let high = 1.72
// How far it bobs, and so how far it reaches from its middle.
let bob = 0.16
let reach = high + bob + 0.03
let ice = Color.rgb(0.35, 0.94, 1.0)
let model: Model.t =
  let corners = Rounds.around(4.0) |> List.map((a) => Rounds.out(1.0, 0.0, a)) in
  let edges = corners |> List.indexedMap((k, p) =>
    [(p, Rounds.out(1.0, 0.0, (k + 1.0) * Math.pi / 2.0)), (p, v(0.0, high, 0.0)), (p, v(0.0, 0.0 - high, 0.0))]) |> List.flatten in
  Model.fromScene(Scene.group([
    Rounds.turned(4.0, [(0.0, 0.0 - high), (1.0, 0.0), (0.0, high)]) |> Scene.lit(Color.rgb(0.10, 0.16, 0.20)),
    Kit.glowing(ice, edges |> List.map((e) => let (a, b) = e in Kit.bar(0.055, a, b))),
  ]))
// One `r` out to its corners about (x, y, z).
let at = (tts: float, x: float, y: float, z: float, r: float): Scene.t =>
  Scene.modelOf(model) |> Scene.scale(r) |> Scene.rotateY(Angle.radians(tts * 0.5)) |> Scene.translate(v(x, y + bob * r * Math.sin(tts * 1.1), z))
