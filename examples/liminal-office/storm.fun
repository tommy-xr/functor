// The danger: a ball of storm that charges, discharges and charges again.
//
// Nothing in it blinks, which can harm people: its arcs crawl, rise out of the
// cloud and sink back into it, and there is one flash each time round.

let v = Vec3.make
let c = Color.rgb
let noise = Furniture.noise
let hot = c(0.90, 0.80, 1.0)
// Seconds from one discharge to the next, how far through it is, from 0 to 1
// (it begins part charged), and how charged: up slowly, and down at once but smoothly.
let period = 9.0
let begun = 6.0
let phaseAt = (tts: float): float => Math.mod(tts + begun, period) / period
let fall = 0.08
let chargeAt = (tts: float): float => let k = phaseAt(tts) in Math.max(k, 1.0 - k / fall)
// It strikes as it falls.
let strikes = (tts: float): bool => phaseAt(tts) < 0.06
// How bright it burns, 0.8 on average (as island.mjs paints a `fire`): more
// with its charge, and a flash that dies away as it strikes.
let brightAt = (tts: float): float => let k = chargeAt(tts) in 0.39 + 0.95 * k * k + 0.8 * Math.exp(-14.0 * phaseAt(tts))
// How far out the `k`th of its parts is, 0 to 1, the next as each is done.
let outAt = (charge: float, k: float, of: float): float => Math.clamp(0.0, 1.0, of * charge - k)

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
let arcs: List<Model.t> = List.range(5.0) |> List.map((k) =>
  Model.fromScene(Kit.glowing(hot, List.range(4.0) |> List.concatMap((i) => arc(100.0 * k + 23.0 * i)))))
let cloud: Model.t = Model.fromScene(Scene.sphere() |> Scene.emissiveTexture(Asset.texture("storm-cloud.png")))
// Three clouds a little apart, each turning its own way, so its edge boils.
let clouds = (tts: float): List<Scene.t> => List.range(3.0) |> List.map((k) =>
  let a = 2.1 * k + 0.7 * tts in
  Scene.modelOf(cloud) |> Scene.scale(0.93) |> Scene.rotateX(Angle.radians(1.3 * k + 0.3 * tts)) |> Scene.rotateY(Angle.radians(2.0 * k + (0.5 - 0.4 * k) * tts))
    |> Scene.translate(v(0.09 * Math.sin(a), 0.08 * Math.sin(1.7 * a), 0.09 * Math.cos(a))))
// One `r` in radius about (x, y, z).
let at = (tts: float, x: float, y: float, z: float, r: float): Scene.t =>
  let charge = chargeAt(tts) in
  Scene.group(List.append(
    arcs |> List.indexedMap((k, m) =>
      Scene.modelOf(m) |> Scene.scale(0.88 + 0.16 * outAt(charge, k - 1.0, 5.0)) |> Scene.rotateX(Angle.radians(1.9 * k + 0.55 * tts)) |> Scene.rotateY(Angle.radians((0.9 - 0.4 * k) * tts))),
    clouds(tts)))
    |> Scene.scale(r * (0.88 + 0.12 * charge)) |> Scene.translate(v(x, y, z))
