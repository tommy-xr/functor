// Flappy Functor: tap, click or press Space to flap through the gates.
// Change a number and the game follows as you type.
let gravity = 42.0
let flap = 12.5
let speed = 6.5
let gap = 6.0
let spacing = 9.0

type Phase =
  | Ready
  | Flying
  | Crashed

// `x` is how far the F has flown. `since` counts seconds in this phase, and
// `sinceTouch` seconds since a finger last landed.
type Model = {
  phase: Phase,
  x: float,
  y: float,
  vy: float,
  score: float,
  best: float,
  since: float,
  sinceTouch: float,
  aspect: float,
}

// The world is 20 tall and as wide as the window.
let height = 20.0
let ceiling = height / 2.0
let floor = -8.2
// A little smaller than the F looks, so a near miss is a miss.
let birdRadius = 0.9
let gateWidth = 2.2
// How far left of centre the F flies, and how far away the first gate is.
let birdAt = (aspect: float): float => 0.0 - Math.min(height * aspect * 0.22, 6.0)
let firstGate = 20.0

let init: Model = {
  phase: Ready, x: 0.0, y: 1.0, vy: 0.0, score: 0.0, best: 0.0,
  since: 0.0, sinceTouch: 10.0, aspect: 1.6,
}

// Gates are worked out from their number, so none are stored.
let gateX = (i: float): float => firstGate + i * spacing
let noise = (n: float): float =>
  let s = Math.sin(n * 12.9898 + 4.1) * 43758.5453 in
  s - Math.floor(s)
// The middle of gate `i`'s gap. The first one is an easy, level start.
let gateY = (i: float): float =>
  let room = Math.max(0.0, (ceiling - floor - gap) / 2.0 - 2.4) in
  let middle = (ceiling + floor) / 2.0 in
  if i == 0.0 then middle else middle + (noise(i) * 2.0 - 1.0) * room

let nearestGate = (x: float): float =>
  Math.max(0.0, Math.round((x - firstGate) / spacing))

let hitsGate = (x: float, y: float): bool =>
  let i = nearestGate(x) in
  Math.abs(x - gateX(i)) < gateWidth / 2.0 + birdRadius * 0.7
    && Math.abs(y - gateY(i)) > gap / 2.0 - birdRadius

let press = (m: Model): Model =>
  match m.phase with
  | Ready => { m with phase: Flying, vy: flap, since: 0.0 }
  | Flying => { m with vy: flap }
  // A moment to see the score before a tap starts over.
  | Crashed =>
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
  let keyed =
    snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Up || k == Key.W) in
  let wide = snapshot.mouse.surfaceWidth in
  let tall = snapshot.mouse.surfaceHeight in
  let seen = {
    m with
      aspect: if wide > 0.0 && tall > 0.0 then wide / tall else m.aspect,
      sinceTouch: if touched || touching then 0.0 else m.sinceTouch
  } in
  if touched || clicked || keyed then press(seen) else seen

let tick = (was: Model, dt: float, tts: float): Model =>
  let m = { was with since: was.since + dt, sinceTouch: was.sinceTouch + dt } in
  match m.phase with
  | Ready => { m with y: 1.0 + 0.35 * Math.sin(m.since * 4.0) }
  | Flying =>
    let vy = m.vy - gravity * dt in
    let y = Math.min(ceiling - birdRadius, m.y + vy * dt) in
    let x = m.x + speed * dt in
    let i = nearestGate(x) in
    let passed = m.x <= gateX(i) && x > gateX(i) in
    let score = m.score + (if passed then 1.0 else 0.0) in
    if hitsGate(x, y) || y < floor + birdRadius then
      { m with phase: Crashed, since: 0.0, vy: 5.0, y: y }
    else { m with x: x, y: y, vy: vy, score: score, best: Math.max(m.best, score) }
  | Crashed =>
    let vy = m.vy - gravity * dt in
    { m with vy: vy, y: Math.max(floor + birdRadius, m.y + vy * dt) }

// Pictures

let far = Color.rgb(0.20, 0.06, 0.38)
let near = Color.rgb(0.09, 0.03, 0.22)
let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.72)
let plum = Color.rgb(0.45, 0.07, 0.42)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)

// The sky from the horizon up, as { up: 0 to 1, r, g, b }.
let sky = [
  { up: 0.0, r: 1.0, g: 0.50, b: 0.36 },
  { up: 0.16, r: 0.86, g: 0.20, b: 0.52 },
  { up: 0.40, r: 0.36, g: 0.10, b: 0.56 },
  { up: 0.70, r: 0.13, g: 0.06, b: 0.36 },
  { up: 1.0, r: 0.05, g: 0.03, b: 0.18 },
]
let skyColor = (up: float): Color.t =>
  let above = sky |> List.find((s) => s.up >= up) in
  let below = sky |> List.filter((s) => s.up <= up) |> List.last in
  let lo = below |> Option.defaultValue({ up: 0.0, r: 0.0, g: 0.0, b: 0.0 }) in
  let hi = above |> Option.defaultValue(lo) in
  let t = if hi.up > lo.up then (up - lo.up) / (hi.up - lo.up) else 0.0 in
  Color.rgb(lo.r |> Math.lerp(hi.r, t), lo.g |> Math.lerp(hi.g, t), lo.b |> Math.lerp(hi.b, t))
// Thin strips, built once: the sky doesn't change. One unit wide, to stretch.
let strips = 48.0
let skyStrips =
  let tall = (ceiling - floor) / strips in
  List.range(strips)
    |> List.map((i) =>
      Sprite.rectangle(skyColor((i + 0.5) / strips), 1.0, tall + 0.02)
        |> Sprite.moveY(floor + (i + 0.5) * tall))
    |> Sprite.group

// The Functor mark, as convex pieces, 100 units tall and centred.
let mark = [
  [{ x: -24.0, y: 25.4 }, { x: 0.8, y: 50.0 }, { x: 1.2, y: 31.6 }, { x: -24.0, y: 6.4 }],
  [{ x: 0.8, y: 50.0 }, { x: 29.6, y: 50.0 }, { x: 11.4, y: 31.6 }, { x: 1.2, y: 31.6 }],
  [{ x: -24.0, y: 2.3 }, { x: -6.5, y: 19.5 }, { x: -6.5, y: -36.5 }, { x: -24.0, y: -50.0 }],
  [{ x: -3.3, y: 12.5 }, { x: 23.3, y: 12.5 }, { x: 8.7, y: -2.1 }, { x: -3.3, y: -2.1 }],
]
let markIn = (color: Color.t): Sprite.t =>
  mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group

let bird = (m: Model): Sprite.t =>
  let beat =
    match m.phase with
    | Ready => Math.sin(m.since * 9.0) * 0.5
    | Flying => Math.clamp(-0.6, 0.9, m.vy / flap)
    | Crashed => -0.6 in
  let tilt =
    match m.phase with
    | Ready => 0.0
    | Flying => Math.clamp(-60.0, 22.0, m.vy * 2.6)
    | Crashed => Math.max(-95.0, 0.0 - m.since * 420.0) in
  let wing =
    Sprite.group([
      Sprite.polygon(amber, [{ x: 0.0, y: -0.28 }, { x: 0.0, y: 0.28 }, { x: -1.25, y: 0.75 }, { x: -1.0, y: 0.1 }]),
      Sprite.polygon(white, [{ x: 0.0, y: 0.1 }, { x: 0.0, y: 0.28 }, { x: -1.25, y: 0.75 }]),
    ])
      |> Sprite.rotate(Angle.radians(0.0 - beat * 0.9)) in
  Sprite.group([
    markIn(ink) |> Sprite.scale(0.025) |> Sprite.move(0.09, -0.11),
    markIn(cyan) |> Sprite.scale(0.024),
    wing |> Sprite.scale(0.9) |> Sprite.move(-0.09, -0.05),
  ])
    |> Sprite.rotate(Angle.degrees(tilt))

let box = (color: Color.t, left: float, right: float, bottom: float, top: float): Sprite.t =>
  Sprite.rectangle(color, right - left, top - bottom)
    |> Sprite.move((left + right) / 2.0, (top + bottom) / 2.0)

// One half of a gate, its open end at `lip`. `away` is 1 for the top half, -1
// for the bottom one.
let pillar = (lip: float, away: float): Sprite.t =>
  let half = gateWidth / 2.0 in
  let end_ = lip + away * height in
  let low = Math.min(lip, end_) in
  let high = Math.max(lip, end_) in
  Sprite.group([
    box(plum, 0.0 - half, half, low, high),
    box(pink, 0.0 - half + 0.18, 0.0 - half + 0.5, low, high),
    box(ink, half - 0.45, half, low, high) |> Sprite.opacity(0.35),
    // The rim, so the edge that counts is the brightest.
    Sprite.group([
      Sprite.rectangle(pink, gateWidth + 0.7, 0.9),
      Sprite.rectangle(white, gateWidth + 0.7, 0.14) |> Sprite.moveY(0.0 - away * 0.38),
    ])
      |> Sprite.moveY(lip + away * 0.45),
  ])

let gate = (i: float): Sprite.t =>
  let y = gateY(i) in
  Sprite.group([pillar(y + gap / 2.0, 1.0), pillar(y - gap / 2.0, -1.0)])

// Fills a view `wide` across, centred on `along`, with a copy of `one` every
// `step` units. A copy stays put as the view moves, and one that leaves on the
// left comes back on the right, so the path preview sees that none of them move.
let across = (wide: float, step: float, along: float, one: (float) => Sprite.t): Sprite.t =>
  let first = Math.floor((along - wide / 2.0) / step) - 1.0 in
  let count = Math.ceil(wide / step) + 3.0 in
  List.range(count)
    |> List.map((slot) =>
      let i = first + Math.mod(slot - first, count) in
      one(i) |> Sprite.moveX(i * step))
    |> Sprite.group

let tower = (color: Color.t, lit: Color.t, wide: float, tall: float, i: float): Sprite.t =>
  let h = tall * (0.45 + 0.55 * noise(i * 1.7)) in
  Sprite.group([
    box(color, 0.0 - wide / 2.0, wide / 2.0, floor, floor + h),
    Sprite.group(List.range(3.0) |> List.map((k) =>
      if noise(i * 3.3 + k) < 0.45 then Sprite.blank()
      else Sprite.rectangle(lit, wide * 0.5, 0.12)
        |> Sprite.opacity(0.55)
        |> Sprite.moveY(floor + h - 0.7 - k * 0.8))),
  ])

// A piece of the ground, a little wider than its step so no gap shows.
let ground = (i: float): Sprite.t =>
  Sprite.group([
    box(ink, -1.01, 1.01, 0.0 - ceiling, floor),
    box(cyan, -1.01, 1.01, floor - 0.12, floor),
    Sprite.rectangle(plum, 1.0, 0.22) |> Sprite.moveY(floor - 0.55),
  ])

// One line of text, made smaller where the window is too narrow for it.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most, height * m.aspect * 0.92 / Text.length(words)) in
  Sprite.group([
    Sprite.text(ink, size, words) |> Sprite.move(size * 0.07, 0.0 - size * 0.09),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let words = (m: Model): Sprite.t =>
  let score = line(m, white, 2.4, 7.0, Text.fixed(m.score, 0.0)) in
  match m.phase with
  | Ready =>
    Sprite.group([
      // Two lines where one won't fit.
      if height * m.aspect > 24.0 then line(m, white, 1.5, 6.2, "Flappy Functor")
      else Sprite.group([line(m, white, 1.4, 7.4, "Flappy"), line(m, white, 1.4, 5.4, "Functor")]),
      line(m, ice, 0.75, -3.2, "Tap to start"),
    ])
  | Flying => score
  | Crashed =>
    Sprite.group([
      score,
      line(m, amber, 0.85, 4.8, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.5 then line(m, ice, 0.75, 1.0, "Tap to try again") else Sprite.blank(),
    ])

// Only the F moves. Each layer behind it is a still picture whose camera flies
// past at its own speed, so the path preview draws the F's path and nothing else.
let draw = (m: Model, tts: float): Frame.t =>
  let wide = height * m.aspect in
  let still = Camera2D.create(wide, height) in
  // The middle of the view, along the flight.
  let along = m.x - birdAt(m.aspect) in
  let layer = (pace: float, picture: (float) => Sprite.t, frame: Frame.t): Frame.t =>
    let x = along * pace in
    frame |> Frame.with2D(still |> Camera2D.at(x, 0.0), picture(x)) in
  Frame.create2D(still, skyStrips |> Sprite.scaleXY(wide, 1.0))
    |> layer(0.08, (x) => across(wide, 3.1, x, (i) =>
      Sprite.circle(ice, 0.05 + 0.05 * noise(i * 5.1))
        |> Sprite.opacity(0.7)
        |> Sprite.moveY(2.2 + 7.4 * noise(i * 2.3))))
    |> layer(0.2, (x) => across(wide, 2.6, x, (i) => tower(far, pink, 2.0, 7.5, i)))
    |> layer(0.45, (x) => across(wide, 3.4, x, (i) => tower(near, cyan, 2.5, 5.0, i + 90.0)))
    |> layer(1.0, (x) => Sprite.group([
      across(wide, spacing, x - firstGate, (i) => if i < 0.0 then Sprite.blank() else gate(i))
        |> Sprite.moveX(firstGate),
      across(wide, 2.0, x, ground),
      bird(m) |> Sprite.move(m.x, m.y),
    ]))
    |> Frame.with2D(still, words(m))

// The F stays in the picture, and the best score is never behind.
let invariant = (m: Model): bool =>
  m.y <= ceiling && m.y >= floor && m.best >= m.score && m.score >= 0.0

// Flies by itself: flaps whenever it drops below the middle of the next gap.
let autopilot = (m: Model): Model =>
  let next = Math.max(0.0, Math.ceil((m.x - gateWidth / 2.0 - birdRadius - firstGate) / spacing)) in
  let steered = if m.phase == Flying && m.y < gateY(next) - gap / 2.0 + 1.9 && m.vy < flap * 0.4 then press(m) else m in
  tick(steered, 1.0 / 60.0, 0.0)
let fly = (seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((m, _) => autopilot(m), press(init))

expect invariant(init)
expect press(init).phase == Flying
expect press(press(init)).vy == flap
expect hitsGate(gateX(0.0), gateY(0.0)) == false
expect hitsGate(gateX(3.0), gateY(3.0) + gap / 2.0)
// The tip of the F touching the rim counts.
expect hitsGate(gateX(0.0), gateY(0.0) + gap / 2.0 - 0.8)
expect hitsGate(gateX(0.0) + spacing / 2.0, 9.0) == false
// Left alone, it falls and stops on the ground.
expect (
  let fallen = List.range(200.0) |> List.fold((m, _) => tick(m, 1.0 / 60.0, 0.0), press(init)) in
  fallen.phase == Crashed && fallen.y == floor + birdRadius && fallen.score == 0.0
)
// A crash ignores a tap at first, then a tap starts over and keeps the best score.
expect press({ init with phase: Crashed, since: 0.1 }).phase == Crashed
expect press({ init with phase: Crashed, since: 1.0, score: 4.0, best: 7.0 })
  == { init with best: 7.0 }
// These numbers can be flown: the autopilot is still going after a minute.
// It is a simple one, so harder numbers can defeat it.
expect (
  let m = fly(60.0) in
  m.phase == Flying && m.score > 0.0 && m.score == Math.floor((m.x - firstGate) / spacing) + 1.0
)
