// The danger: a ball of storm that charges, discharges and charges again.
//
// Its arcs are drawn once, a few to a model, and shown a set at a time, each
// turned some way of its own.

let v = Vec3.make
let c = Color.rgb
let noise = Furniture.noise
let hot = c(0.90, 0.80, 1.0)
// Seconds from one discharge to the next, and how charged it is, from 0 to 1.
let period = 9.0
let chargeAt = (tts: float): float => Math.mod(tts + 6.0, period) / period
// The last of that, when it strikes.
let striking = 0.95
// How bright it burns, 0.8 on average (as island.mjs paints a `fire`): more with its charge, and a flash that dies away
// slowly. Never a strobe, which can harm people.
let brightAt = (tts: float): float => let k = chargeAt(tts) in 0.40 + 0.95 * k * k + 1.2 * Math.exp(-14.0 * k) * (if tts < period - 6.0 then 0.0 else 1.0)

// A jagged line `w` thick from `a` to `b` in `n` lengths, straying `off`.
let bolt = (seed: float, n: float, w: float, off: float, a: Vec3.t, b: Vec3.t): List<Parks.Turned> =>
  let stray = (k: float, i: float): float => off * 2.0 * (noise(seed + 7.0 * k + i) - 0.5) in
  Rounds.run(w, List.range(n + 1.0) |> List.map((k) =>
    let p = Vec3.lerp(b, k / n, a) in if k == 0.0 || k == n then p else p |> Vec3.add(v(stray(k, 1.0), stray(k, 2.0), stray(k, 3.0)))))
// One arc over a ball 1 in radius.
let arc = (seed: float): List<Parks.Turned> =>
  let (lat, lon, turn) = (1.8 * noise(seed) - 0.9, 2.0 * Math.pi * noise(seed + 1.0), 2.0 * Math.pi * noise(seed + 2.0)) in
  let points = List.range(9.0) |> List.map((i) =>
    let up = lat + 0.15 * i * Math.sin(turn) + 0.22 * (noise(seed + 3.0 * i + 5.0) - 0.5) in
    let round = lon + 0.19 * i * Math.cos(turn) + 0.28 * (noise(seed + 3.0 * i + 6.0) - 0.5) in
    v(Math.cos(up) * Math.sin(round), Math.sin(up), Math.cos(up) * Math.cos(round)) |> Vec3.scale(1.03 + 0.05 * noise(seed + 3.0 * i + 7.0))) in
  Rounds.pairs(points) |> List.indexedMap((i, e) => let (a, b) = e in Kit.bar(0.034 - 0.003 * i, a, b))
let sets: List<Model.t> = List.range(6.0) |> List.map((k) =>
  Model.fromScene(Kit.glowing(hot, List.range(4.0) |> List.concatMap((i) => arc(100.0 * k + 23.0 * i)))))
let cloud: Model.t = Model.fromScene(Scene.sphere() |> Scene.emissiveTexture(Asset.texture("storm-cloud.png")))
// One `r` in radius about (x, y, z).
let at = (tts: float, x: float, y: float, z: float, r: float): Scene.t =>
  let charge = chargeAt(tts) in
  let shown = 1.0 + Math.floor(3.99 * charge) in
  // How often a set gives way to the next.
  let beat = Math.floor(tts * 8.0) in
  Scene.group(List.append(
    List.range(shown) |> List.concatMap((k) =>
      let r = (i: float): float => noise(31.0 * Math.mod(beat, 997.0) + 211.0 * k + i) in
      sets |> List.nth(Math.floor(6.0 * r(0.0))) |> Option.map((m) =>
        [Scene.modelOf(m) |> Scene.rotateX(Angle.radians(6.28 * r(1.0))) |> Scene.rotateY(Angle.radians(6.28 * r(2.0)))]) |> Option.defaultValue([])),
    [Scene.modelOf(cloud) |> Scene.rotateY(Angle.radians(0.5 * tts)) |> Scene.rotateZ(Angle.radians(0.4 + 0.2 * Math.sin(0.3 * tts))),
     Scene.sphere() |> Scene.scale(1.12) |> Scene.additive(c(0.05 * charge, 0.03 * charge, 0.09 * charge))]))
    |> Scene.scale(r * (0.88 + 0.12 * charge)) |> Scene.translate(v(x, y + 0.10 * Math.sin(0.9 * tts), z))
