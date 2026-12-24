// The floor: a neon grid that sinks into a singularity under the gap.

// Where the singularity is, and how far out it bends the floor.
let hole = 0.8
let reach = 7.0
/// The floor's height, `x` and `z` from the singularity.
let sink = (x: float, z: float): float =>
  let r = Math.sqrt(x * x + z * z) in
  if r >= reach then 0.0 else
  let near = 1.0 - r / reach in 0.0 - 3.0 * near * near / (r + 0.25)

let dark = Neon.rgb(0.022, 0.012, 0.050)
// The bent part is one heightmap; four slabs around it carry on flat.
let bent =
  let n = 65.0 in
  let along = (i: float) => (i / (n - 1.0) - 0.5) * 2.0 * reach in
  Scene.heightmap(List.range(n) |> List.map((r) => List.range(n) |> List.map((c) => sink(along(c), along(r)))))
    |> Scene.scaleXYZ(2.0 * reach, 1.0, 2.0 * reach)
let flat = [(-31.0, 0.0, 48.0, 110.0), (31.0, 0.0, 48.0, 110.0), (0.0, -31.0, 14.0, 48.0), (0.0, 31.0, 14.0, 48.0)]
  |> List.map((slab) => let (x, z, w, d) = slab in Scene.cube() |> Scene.scaleXYZ(w, 0.1, d) |> Neon.at(x, -0.05, z)) |> Scene.group

// Grid lines are short bars that follow the floor. They fade out far away, and
// brighten on the way down until the singularity swallows them.
let bar = 0.25
let line = (within: float, x: float, z: float, dx: float, dz: float) =>
  let mx = x + dx / 2.0 in let mz = z + dz / 2.0 in
  let r = Math.sqrt(mx * mx + mz * mz) in
  let away = Math.sqrt(mx * mx / 3.0 + mz * mz) / 12.0 in
  if away >= 1.0 || r < 0.3 || r > within then [] else
  let y0 = sink(x, z) in let y1 = sink(x + dx, z + dz) in
  let len = Math.sqrt(bar * bar + (y1 - y0) * (y1 - y0)) in
  let far = Math.pow(1.0 - away, 1.5) * Math.clamp01((within - r) / 1.6) in
  let deep = Math.clamp01(1.0 - r / 4.0) in
  let tint = Neon.rgb(Math.lerp(0.85, deep, 0.24) * far, Math.lerp(0.22, deep, 0.05) * far, Math.lerp(1.0, deep, 0.32) * far) in
  let w = 0.02 + 0.035 * away in
  [Instance.at(Vec3.make(mx, (y0 + y1) / 2.0 + 0.03, mz)) |> Instance.scaleXYZ(w, w, len + 0.01)
    |> Instance.rotateX(Angle.radians(0.0 - Math.atan2(y1 - y0, bar))) |> Instance.rotateY(if dx > 0.0 then 90deg else 0deg)
    |> Instance.tint(Color.rgb(tint.r + dark.r, tint.g + dark.g, tint.b + dark.b))]
let every = (from: float, to_: float, step: float) => List.range((to_ - from) / step) |> List.map((i) => from + i * step)
let lines = (within: float, x0: float, x1: float, z0: float, z1: float) => List.append(
  every(x0, x1 + 1.0, 1.0) |> List.map((x) => every(z0, z1, bar) |> List.map((z) => line(within, x, z, 0.0, bar)) |> List.flatten) |> List.flatten,
  every(z0, z1 + 1.0, 1.0) |> List.map((z) => every(x0, x1, bar) |> List.map((x) => line(within, x, z, bar, 0.0)) |> List.flatten) |> List.flatten)
// Twice as many lines fade in where the floor falls away fastest.
let grid = Scene.cube() |> Scene.emissive(Color.rgb(1.0, 1.0, 1.0))
  |> Scene.instanced(List.append(lines(99.0, -17.0, 17.0, -11.0, 7.0), lines(3.5, -3.5, 3.5, -3.5, 3.5)))

let abyss = Scene.group([Scene.group([bent, flat]) |> Scene.emissive(Neon.times(1.0, dark)), grid]) |> Neon.at(hole, 0.0, 0.0)
