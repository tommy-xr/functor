// A curtain of code round the character: columns of characters that scroll up and
// down. It beams Lop in and out, and shimmers above and below while it works.
// Units are Lop's, centred on its head.
let signs = ["{", "}", "(", ")", "=", ">", "|", "0", "1", "+", "[", "]", "<", ";", "*", "/", "f", "x", "→", "1", "0"]
let columns = 14.0
let rows = 11.0
let gap = 9.0
// A steady 0–1 for a number.
let hash = (n: float): float => let s = Math.sin(n * 12.9898) * 43758.5453 in s - Math.floor(s)
let sign = (n: float): string => signs |> List.drop(Math.floor(hash(n) * List.length(signs))) |> List.head |> Option.defaultValue("0")

/// How big a character is `y` from the middle, 0 to 1: `beam` opens the whole
/// curtain from the middle out, `work` only the parts above and below the head.
let share = (y: float, beam: float, work: float): float =>
  let far = Math.abs(y) in
  Math.max(beam * (1.0 - Math.smoothstep(0.5, 1.0, far / (12.0 + 40.0 * beam))),
    0.8 * work * Math.smoothstep(16.0, 25.0, far) * (1.0 - Math.smoothstep(30.0, 50.0, far)))

let draw = (t: float, beam: float, work: float, light: Neon.Rgb): Scene.t =>
  if beam < 0.01 && work < 0.01 then Neon.none else
  let one = (c: float, r: float) =>
    let n = c * 31.0 + r * 7.0 in
    let speed = (0.9 + 1.4 * hash(c)) * (if Math.mod(c, 2.0) < 0.5 then 1.0 else -1.0) in
    let y = gap * (Math.mod(r + t * speed + hash(c + 50.0), rows) - rows / 2.0) in
    let size = share(y, beam, work) * (0.6 + 0.4 * Math.sin(t * 9.0 + n)) in
    if size < 0.12 then [] else
    let a = (c + 0.5) / columns * 2.0 * Math.pi in
    let radius = 27.0 + 5.0 * hash(c + 9.0) in
    // Now and then a character changes; a few are white, a few pink.
    let kind = hash(n + 3.0) in
    [Scene.text(sign(n + Math.floor(t * 3.0 + kind))) |> Scene.scale(7.5 * size) |> Neon.at(radius * Math.sin(a), y, radius * Math.cos(a))
      |> Scene.emissive(if kind > 0.75 then Color.rgb(0.95, 1.0, 1.0) else if kind < 0.12 then Neon.times(1.0, Neon.pink) else Neon.times(1.0, light))] in
  Scene.group(List.range(columns) |> List.map((c) => List.range(rows) |> List.map((r) => one(c, r)) |> List.flatten) |> List.flatten) |> Scene.facing

// The beam fills it, work leaves the head clear.
expect share(0.0, 1.0, 0.0) == 1.0
expect share(0.0, 0.0, 1.0) == 0.0
expect share(27.0, 0.0, 1.0) == 0.8
