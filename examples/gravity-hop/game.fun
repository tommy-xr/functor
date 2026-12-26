// Gravity hop: tap, click or press Space to let go of one planet and be caught by the next.
// Change a number and the game follows as you type.
let gravity = 40.0
let launch = 9.0
let turn = 2.5
let spacing = 6.2
let sway = 2.8

type Phase =
  | Ready
  | Orbiting
  | Flying
  | Lost

// `home` is the planet the F left last or is going round, `angle` where on its
// orbit, and `way` 1 for anticlockwise or -1 for clockwise. `x`, `y` and `eye`,
// the height of the view, count from that planet, so moving the planets takes
// the F along.
type Model = {
  phase: Phase,
  home: float,
  angle: float,
  way: float,
  x: float,
  y: float,
  vx: float,
  vy: float,
  best: float,
  since: float,
  sinceTouch: float,
  eye: float,
  aspect: float,
}

let height = 20.0

// Planets are worked out from their number, so none are stored.
let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value
// Never so close that planets touch.
let gap = Math.max(3.5, spacing)
let planetX = (i: float): float =>
  if i == 0.0 then 0.0
  else (if Math.mod(i, 2.0) == 0.0 then -1.0 else 1.0) * sway * (0.35 + 0.65 * noise(i))
let planetY = (i: float): float => i * gap
// How far out the F goes round. The planet itself is about half that.
let orbit = (i: float): float => 1.7 + 0.5 * noise(i * 3.1)

let onOrbit = (m: Model): Model =>
  let r = orbit(m.home) in
  // Facing along the orbit.
  let vx = 0.0 - Math.sin(m.angle) * m.way in
  let vy = Math.cos(m.angle) * m.way in
  {
    m with
      x: Math.cos(m.angle) * r,
      y: Math.sin(m.angle) * r,
      vx: vx * Math.abs(launch),
      vy: vy * Math.abs(launch)
  }

let init: Model = onOrbit({
  phase: Ready, home: 0.0, angle: 0.0, way: 1.0, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0,
  best: 0.0, since: 0.0, sinceTouch: 10.0, eye: 0.0, aspect: 1.6,
})

let press = (m: Model): Model =>
  match m.phase with
  | Ready => { m with phase: Flying, since: 0.0 }
  | Orbiting => { m with phase: Flying, since: 0.0 }
  | Flying => m
  // A moment to see the score before a tap starts over.
  | Lost =>
    if m.since < 0.5 then m
    else { init with best: m.best, aspect: m.aspect, sinceTouch: m.sinceTouch }

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let (touched, touching) =
    match snapshot.touch with
    | Option.Some(touch) =>
      (not List.isEmpty(touch.pressed),
       not (List.isEmpty(touch.touches) && List.isEmpty(touch.released)))
    | Option.None => (false, false) in
  // Browsers follow a tap with a click. Only the tap counts.
  let clicked = snapshot.mouse.pressed.left && m.sinceTouch > 0.6 in
  let keyed = snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Up) in
  let wide = snapshot.mouse.surfaceWidth in
  let tall = snapshot.mouse.surfaceHeight in
  let seen = {
    m with
      aspect: if wide > 0.0 && tall > 0.0 then wide / tall else m.aspect,
      sinceTouch: if touched || touching then 0.0 else m.sinceTouch
  } in
  if touched || clicked || keyed then press(seen) else seen

// The planets near enough to a height to matter, from the top down.
let around = (y: float): List<float> =>
  List.range(6.0) |> List.map((k) => Math.floor(y / gap) + 3.0 - k) |> List.filter((i) => i >= 0.0)

let fly = (m: Model, dt: float): Model =>
  let homeX = planetX(m.home) in
  let homeY = planetY(m.home) in
  let near = around(homeY + m.y) in
  let pull = near |> List.map((i) =>
    let dx = planetX(i) - homeX - m.x in
    let dy = planetY(i) - homeY - m.y in
    let d = Math.max(1.0, Math.hypot(dx, dy)) in
    let a = gravity / (d * d * d) in
    { x: dx * a, y: dy * a }) in
  let vx = m.vx + (pull |> List.map((p) => p.x) |> List.sum) * dt in
  let vy = m.vy + (pull |> List.map((p) => p.y) |> List.sum) * dt in
  let moved = { m with x: m.x + vx * dt, y: m.y + vy * dt, vx: vx, vy: vy } in
  // The planet it just left can only catch it again after a moment.
  let catcher = near |> List.find((i) =>
    (i != m.home || m.since > 0.5)
      && Math.hypot(homeX + moved.x - planetX(i), homeY + moved.y - planetY(i)) <= orbit(i)) in
  match catcher with
  | Option.Some(i) =>
    let dx = homeX + moved.x - planetX(i) in
    let dy = homeY + moved.y - planetY(i) in
    onOrbit({
      moved with
        phase: Orbiting,
        home: i,
        angle: Math.atan2(dy, dx),
        // Keep going round the way it came in.
        way: if dx * vy - dy * vx >= 0.0 then 1.0 else -1.0,
        eye: m.eye + homeY - planetY(i),
        best: Math.max(m.best, i),
        since: 0.0
    })
  | Option.None =>
    // A little past the side of the window, or of the planets where they are wider.
    let side = Math.max(height / 2.0 * m.aspect, Math.abs(sway) + 2.2) + 2.0 in
    let gone = Math.abs(homeX + moved.x) > side || moved.y < m.eye - 11.0 || m.since > 6.0 in
    if gone then { moved with phase: Lost, since: 0.0 } else moved

let tick = (was: Model, dt: float, tts: float): Model =>
  // Follow the F while it flies, but not below its planet.
  let goal = if was.phase == Flying then Math.max(0.0, was.y) else 0.0 in
  let m = {
    was with
      since: was.since + dt,
      sinceTouch: was.sinceTouch + dt,
      eye: Math.lerp(goal, Math.min(1.0, dt * 3.0), was.eye)
  } in
  match m.phase with
  | Ready => onOrbit({ m with angle: m.angle + Math.abs(turn) * m.way * dt })
  | Orbiting => onOrbit({ m with angle: m.angle + Math.abs(turn) * m.way * dt })
  | Flying => fly(m, dt)
  | Lost => m

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.72)

// The sky in thin strips, one unit wide, to stretch. Built once: it doesn't change.
let sky =
  List.range(40.0)
    |> List.map((i) =>
      let t = Math.pow(1.0 - (i + 0.5) / 40.0, 2.0) in
      Sprite.rectangle(Color.rgb(0.04 + 0.24 * t, 0.025 + 0.05 * t, 0.14 + 0.30 * t), 1.0, 0.52)
        |> Sprite.moveY((i + 0.5) * 0.5 - 10.0))
    |> Sprite.group

type Look = { light: Color.t, dark: Color.t }
let looks: List<Look> = [
  { light: Color.rgb(1.0, 0.36, 0.70), dark: Color.rgb(0.62, 0.12, 0.52) },
  { light: Color.rgb(1.0, 0.66, 0.36), dark: Color.rgb(0.78, 0.30, 0.34) },
  { light: Color.rgb(0.52, 0.46, 1.0), dark: Color.rgb(0.28, 0.18, 0.70) },
  { light: Color.rgb(0.30, 0.78, 0.86), dark: Color.rgb(0.12, 0.40, 0.62) },
]
let lookOf = (i: float): Look =>
  looks |> List.nth(Math.mod(i, List.length(looks))) |> Option.defaultValue({ light: pink, dark: ink })

// Dots along a circle.
let dots = (color: Color.t, count: float, r: float, size: float): Sprite.t =>
  List.range(count)
    |> List.map((k) =>
      let a = k * 2.0 * Math.pi / count in
      Sprite.circle(color, size) |> Sprite.move(Math.cos(a) * r, Math.sin(a) * r))
    |> Sprite.group

let planet = (i: float, home: float): Sprite.t =>
  let r = orbit(i) * 0.52 in
  let look = lookOf(i) in
  let band = (y: float, tall: float): Sprite.t =>
    let half = Math.sqrt(Math.max(0.0, 1.0 - y * y)) * r * 0.94 in
    Sprite.rectangle(look.dark, half * 2.0, tall * r) |> Sprite.opacity(0.55) |> Sprite.moveY(y * r) in
  Sprite.group([
    Sprite.circle(look.light, orbit(i)) |> Sprite.opacity(0.10),
    dots(if i == home then cyan else white, 28.0, orbit(i), 0.05) |> Sprite.opacity(if i > home then 0.8 else 0.45),
    Sprite.circle(look.dark, r),
    Sprite.circle(look.light, r * 0.86) |> Sprite.move(r * -0.10, r * 0.10),
    if noise(i * 7.7) > 0.45 then Sprite.group([band(0.28, 0.16), band(-0.12, 0.22)]) else Sprite.blank(),
    if noise(i * 5.3) > 0.6 then
      Sprite.circle(look.light, 1.0) |> Sprite.scaleXY(r * 1.75, r * 0.16) |> Sprite.rotate(Angle.degrees(18.0))
    else Sprite.blank(),
    Sprite.circle(white, r * 0.13) |> Sprite.opacity(0.75) |> Sprite.move(r * -0.42, r * 0.44),
  ])
    |> Sprite.move(planetX(i), planetY(i))

// The Functor mark, as convex pieces, 100 units tall and centred.
let mark = [
  [{ x: -24.0, y: 25.4 }, { x: 0.8, y: 50.0 }, { x: 1.2, y: 31.6 }, { x: -24.0, y: 6.4 }],
  [{ x: 0.8, y: 50.0 }, { x: 29.6, y: 50.0 }, { x: 11.4, y: 31.6 }, { x: 1.2, y: 31.6 }],
  [{ x: -24.0, y: 2.3 }, { x: -6.5, y: 19.5 }, { x: -6.5, y: -36.5 }, { x: -24.0, y: -50.0 }],
  [{ x: -3.3, y: 12.5 }, { x: 23.3, y: 12.5 }, { x: 8.7, y: -2.1 }, { x: -3.3, y: -2.1 }],
]
let markIn = (color: Color.t): Sprite.t =>
  mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group

// The F, its top the way it is going, with a flame while it flies.
let rocket = (m: Model): Sprite.t =>
  let flame =
    if m.phase == Flying then
      Sprite.polygon(amber, [{ x: -0.5, y: -0.85 }, { x: 0.0, y: -0.7 }, { x: -0.3, y: -2.1 }])
    else Sprite.blank() in
  Sprite.group([
    flame,
    markIn(ink) |> Sprite.scale(0.0225) |> Sprite.move(0.07, -0.07),
    markIn(cyan) |> Sprite.scale(0.0215),
  ])
    |> Sprite.rotate(Angle.radians(Math.atan2(m.vy, m.vx) - Math.pi / 2.0))
    |> Sprite.move(planetX(m.home) + m.x, planetY(m.home) + m.y)

// Fills a view `tall` high, centred on `along`, with a row of `one` every
// `step` units. A row stays put as the view moves, and one that leaves at the
// bottom comes back at the top, so none of them seem to move along a path.
let rows = (tall: float, step: float, along: float, one: (float) => Sprite.t): Sprite.t =>
  let first = Math.floor((along - tall / 2.0) / step) - 1.0 in
  let count = Math.ceil(tall / step) + 3.0 in
  List.range(count)
    |> List.map((slot) => one(first + Math.mod(slot - first, count)))
    |> Sprite.group

let stars = (wide: float, size: float, salt: float, i: float): Sprite.t =>
  List.range(Math.ceil(wide / 7.0))
    |> List.map((k) =>
      let n = i * 7.13 + k * 3.7 + salt in
      Sprite.circle(ice, size * (0.5 + noise(n * 1.9)))
        |> Sprite.opacity(0.35 + 0.5 * noise(n * 2.7))
        |> Sprite.move((k + noise(n)) * 7.0 - wide / 2.0, (i + noise(n * 1.3)) * 2.0))
    |> Sprite.group

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over a planet.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most, height * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.12, y * size * 0.12) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let words = (m: Model): Sprite.t =>
  let score = line(m, white, 1.8, 8.2, Text.fixed(m.home, 0.0)) in
  match m.phase with
  | Ready =>
    Sprite.group([
      line(m, white, 1.4, 8.2, "Gravity"), line(m, white, 1.4, 6.3, "hop"),
      line(m, ice, 0.75, -8.6, "Tap to let go"),
    ])
  | Orbiting => score
  | Flying => score
  | Lost =>
    Sprite.group([
      score,
      line(m, amber, 0.85, 6.4, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.5 then line(m, ice, 0.75, -8.6, "Tap to try again") else Sprite.blank(),
    ])

// The view climbs with the F; the planets stay where they are.
let draw = (m: Model, tts: float): Frame.t =>
  let wide = height * m.aspect in
  let still = Camera2D.create(wide, height) in
  let up = planetY(m.home) + m.eye + 3.2 in
  Frame.create2D(still, sky |> Sprite.scaleXY(wide, 1.0))
    |> Frame.with2D(still |> Camera2D.at(0.0, up * 0.15), rows(height, 2.0, up * 0.15, (i) => stars(wide, 0.05, 0.0, i)))
    |> Frame.with2D(still |> Camera2D.at(0.0, up * 0.4), rows(height, 2.0, up * 0.4, (i) => stars(wide, 0.08, 50.0, i)))
    |> Frame.with2D(still |> Camera2D.at(0.0, up), Sprite.group([
      rows(height + 5.0, gap, up, (i) => if i < 0.0 then Sprite.blank() else planet(i, m.home)),
      rocket(m),
    ]))
    |> Frame.with2D(still, words(m))

let invariant = (m: Model): bool => m.home >= 0.0 && m.best >= m.home

let dt60 = 1.0 / 60.0
// Where letting go right now ends: caught, or lost.
let outcome = (m: Model): Model =>
  Loop.until((n: Model) => n.phase != Flying, (n: Model) => tick(n, dt60, 0.0), press(m))
// Plays by itself: lets go once that leads to a planet further on.
let play = (seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((m: Model, _) =>
    let ready = m.phase == Ready || (m.phase == Orbiting && m.since > 0.2) in
    tick(if ready && outcome(m).home > m.home then press(m) else m, dt60, 0.0), init)

expect invariant(init)
expect press(init).phase == Flying
expect press(press(init)) == press(init)
// Going round never leaves the orbit.
expect (
  let m = List.range(300.0) |> List.fold((n, _) => tick(n, dt60, 0.0), init) in
  Math.abs(Math.hypot(m.x, m.y) - orbit(0.0)) < 0.0001
)
// It faces the way it is going round.
expect (
  let m = tick(init, 0.001, 0.0) in
  turn == 0.0 || launch == 0.0 || (m.x - init.x) * m.vx + (m.y - init.y) * m.vy > 0.0
)
// Moving to another planet leaves the view where it was.
expect (
  let above = { init with phase: Flying, y: gap, x: planetX(1.0), eye: gap / 2.0, vx: 0.0, vy: 0.0 } in
  let caught = fly(above, dt60) in
  caught.home == 1.0 && Math.abs(caught.eye + gap / 2.0) < 0.0001
)
// Flying off to the side loses.
expect tick({ init with phase: Flying, x: 100.0 + Math.abs(sway) }, dt60, 0.0).phase == Lost
// The next planet can be reached.
expect play(10.0).home >= 1.0
