// Writing nobody can read: a stroke or two a letter, some left out.

type Stroke = { x: float, y: float, w: float, h: float }
// `n` letters' strokes along x, centred, in letters' heights: each its middle
// (x, y) and its size.
let strokes = (seed: float, n: float): List<Stroke> => List.range(n) |> List.concatMap((k) =>
  let r = (i: float) => Furniture.noise(seed + 11.0 * k + i) in
  let stroke = (dx: float, dy: float, w: float, h: float) => { x: (k - (n - 1.0) / 2.0) * 1.5 + dx, y: dy, w: w, h: h } in
  if r(0.0) < 0.15 then [] else List.flatten([
    [stroke(-0.35 + 0.7 * Math.floor(2.0 * r(1.0)), 0.0, 0.16, 1.0)],
    if r(2.0) < 0.7 then [stroke(0.0, -0.4 + 0.4 * Math.floor(3.0 * r(3.0)), 0.8, 0.16)] else [],
    if r(4.0) < 0.45 then [stroke(0.0, 0.42, 0.8, 0.16)] else [],
    if r(5.0) < 0.35 then [stroke(0.12, 0.0, 0.2, 0.2)] else []]))
