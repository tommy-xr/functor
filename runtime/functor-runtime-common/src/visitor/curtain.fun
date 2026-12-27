// A curtain of code round the character, on a grid: characters switch on and off
// and never move. Columns of it fill and empty to beam Lop in and out; rows of it
// type themselves above and below while it works, the lines it is changing.
// Units are Lop's, centred on its head, +Z front.
let signs = ["{", "}", "(", ")", "=", ">", "|", "0", "1", "+", "[", "]", "<", ";", "*", "/", "f", "x", "→", "1", "0"]
let columns = 11.0
let rows = 13.0
/// How far it reaches from its middle, across and up.
let across = 45.0
let high = 64.0
// A steady 0–1 for a number.
let hash = (n: float): float => let s = Math.sin(n * 12.9898) * 43758.5453 in s - Math.floor(s)
let sign = (n: float): string => signs |> List.nth(Math.floor(hash(n) * List.length(signs))) |> Option.defaultValue("0")
let white = Color.rgb(0.95, 1.0, 1.0)
let dim = 0.45

// How bright a character is: 0 off, 1 dim, 2 lit, 3 the white one that leads.
/// `along` (0 to 1) down column `c`, `shown` of the way in: the column fills
/// before half way, and empties after.
let beam = (shown: float, c: float, along: float): float =>
  let filled = shown - 0.26 * hash(c) - 0.22 * along in
  let emptied = shown - 0.5 - 0.26 * hash(c + 20.0) - 0.22 * along in
  if filled <= 0.0 || emptied >= 0.0 then 0.0 else if filled < 0.03 then 3.0 else if emptied > -0.05 then 1.0 else 2.0
let fall = (t: float, shown: float, light: Neon.Rgb): Scene.t =>
  let one = (c: float, r: float) =>
    // Every other column runs up.
    let level = beam(shown, c, (if Math.mod(c, 2.0) < 0.5 then r else rows - 1.0 - r) / rows) in
    if level < 1.0 then [] else
    let n = c * 31.0 + r * 7.0 in
    let kind = hash(n + 3.0) in
    // Now and then it changes to another.
    [Scene.text(sign(n + Math.floor(t * 4.0 + 9.0 * kind))) |> Scene.scale(5.6)
      |> Neon.at((c - (columns - 1.0) / 2.0) * 6.4, (r - (rows - 1.0) / 2.0) * -7.0, 27.0)
      |> Scene.emissive(if level > 2.0 then white else Neon.times(if level > 1.0 then 1.0 else dim, if kind < 0.08 then Neon.pink else light))] in
  Scene.group(List.range(columns) |> List.map((c) => List.range(rows) |> List.map((r) => one(c, r)) |> List.flatten) |> List.flatten)

// Half of the slots are above the head, half below.
let slots = 8.0
let wide = 22.0
// A row types itself, stays, and is wiped, both from the left.
let cycle = 3.4
let speed = 30.0
/// Which line of `count` slot `i` shows on its `turn`: they go by in order.
let lineOf = (i: float, turn: float, count: float): float => Math.mod(i + slots * turn, Math.max(slots, count))
/// How far slot `i` is after `t`, in turns: each starts a little after the one above.
let turnOf = (t: float, i: float): float => t / cycle - i * 0.06
/// `t`: how long it has been at it. `diff`: lines that start with + or -. Without any, made-up signs.
let typed = (t: float, diff: List<string>, light: Neon.Rgb): Scene.t =>
  let one = (i: float) =>
    let u = turnOf(t, i) in
    if u < 0.0 then [] else
    let turn = Math.floor(u) in let f = (u - turn) * cycle in
    let line = if List.isEmpty(diff) then Option.Some(List.range(6.0 + Math.floor(hash(i + turn) * 14.0)) |> List.map((k) => if hash(k + i + turn) < 0.2 then " " else sign(k * 3.0 + i * 41.0 + turn)))
      else diff |> List.nth(lineOf(i, turn, List.length(diff))) |> Option.map(Text.chars) in
    match line with
    | Option.None => []
    | Option.Some(all) =>
      let long = List.length(all) in
      let on = Math.min(long, Math.floor(f * speed)) in
      let off = Math.max(0.0, Math.floor((f - 2.4) * speed)) in
      let color = if List.head(all) == Option.Some("-") then Neon.pink else light in
      let y = if i < slots / 2.0 then 27.0 + (slots / 2.0 - i) * 8.0 else -31.0 - (i - slots / 2.0) * 8.0 in
      let run = (from: float, s: string) => Scene.textMono(s) |> Scene.scale(5.2) |> Neon.at((from - wide / 2.0) * 3.9, y, 0.0) in
      // A dark strip keeps a line readable over a bright game.
      let strip = Scene.billboard() |> Scene.scaleXYZ((on - off + 1.0) * 3.9, 7.4, 1.0) |> Neon.at((off + on - wide) / 2.0 * 3.9, y - 2.9, 0.0)
        |> Scene.emissive(Color.rgb(0.05, 0.02, 0.12)) |> Scene.opacity(0.82) in
      List.append(
        if on < long then [run(on, sign(on + i * 7.0)) |> Scene.emissive(white)] else [],
        if off >= on then [] else [strip, run(off, all |> List.take(on) |> List.drop(off) |> Text.join("")) |> Scene.emissive(Neon.times(if f > 2.2 then dim else 1.0, color))]) in
  Scene.group(List.range(slots) |> List.map(one) |> List.flatten)

/// `shown`: how far in it is, 0 to 1; `work`: whether it is at work, for `worked` so far.
let draw = (t: float, shown: float, work: bool, worked: float, diff: List<string>, light: Neon.Rgb): Scene.t =>
  (if shown < 1.0 then fall(t, shown, light) else if work then typed(worked, diff, light) else Neon.none) |> Scene.facing

// Empty before and after, and full half way, when Lop turns solid.
expect List.range(columns) |> List.all((c) => beam(0.0, c, 0.0) == 0.0 && beam(1.0, c, 1.0) == 0.0 && beam(0.5, c, 1.0) > 0.0 && beam(0.5, c, 0.0) > 0.0)
// The first line starts alone.
expect turnOf(0.0, 0.0) == 0.0 && turnOf(0.0, 1.0) < 0.0 && lineOf(0.0, 0.0, 10.0) == 0.0
// Ten lines go round; three are never shown twice at once.
expect [lineOf(1.0, 0.0, 10.0), lineOf(1.0, 1.0, 10.0), lineOf(2.0, 1.0, 10.0), lineOf(4.0, 1.0, 3.0)] == [1.0, 9.0, 0.0, 4.0]
