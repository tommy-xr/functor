// Sky jump: the F bounces by itself. Point, touch or use the arrow keys to steer.
// Change a number and the game follows as you type.
let gravity = 30.0
let bounce = 18.0
let speed = 15.0
let gap = 2.6
let width = 3.4

type Kind =
  | Plain
  | Sliding
  | Spring
  | Crumbly

// The tower from the ground up, over and over. Rewrite it as you climb.
let tower: List<Kind> = [
  Plain, Plain, Sliding,
  Plain, Crumbly, Plain,
  Spring, Crumbly, Sliding,
]

// `home` is the platform the F landed on last. `y` and `eye`, the height of the
// view, count from it, so moving the platforms takes the F along.
type Model = {
  lost: bool,
  home: float,
  x: float,
  y: float,
  vx: float,
  vy: float,
  eye: float,
  top: float,
  best: float,
  clock: float,
  since: float,
  broken: List<float>,
  aim: Option.t<float>,
  keys: float,
  mouseX: float,
  sinceTouch: float,
  aspect: float,
}

// The tower is this far from the middle to each side.
let side = 7.0
// How much is in view: taller where the window is too narrow for the tower.
let tallOf = (aspect: float): float => Math.max(20.0, (side * 2.0 + 0.6) / aspect)

// The view's middle is this much of its height above `eye`, so more of it shows what is ahead.
let lookUp = 0.2

// Platforms are worked out from their number, so none are stored.
let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value
let step = Math.max(1.2, gap)
let platformY = (i: float): float => i * step
let kindOf = (i: float): Kind =>
  if i <= 0.0 || List.isEmpty(tower) then Plain
  else tower |> List.nth(Math.mod(i - 1.0, List.length(tower))) |> Option.defaultValue(Plain)
// The one at the bottom is the ground.
let halfOf = (i: float): float =>
  if i == 0.0 then side else Math.clamp(0.3, side, width / 2.0)
let platformX = (i: float, clock: float): float =>
  let room = side - halfOf(i) in
  match kindOf(i) with
  | Sliding => room * Math.sin(clock * 1.3 + i)
  | _ => room * (noise(i) * 2.0 - 1.0)

let init: Model = {
  lost: false, home: 0.0, x: 0.0, y: 0.0, vx: 0.0, vy: Math.abs(bounce), eye: 0.0,
  top: 0.0, best: 0.0, clock: 0.0, since: 0.0, broken: [],
  aim: Option.None, keys: 0.0, mouseX: -1.0, sinceTouch: 10.0, aspect: 1.6,
}

// A crumbly platform the F has already landed on.
let gone = (m: Model, i: float): bool =>
  kindOf(i) == Crumbly && (m.broken |> List.any((b) => b == i))

// The lowest height in view, counted from `home`.
let viewBottom = (m: Model): float => m.eye - tallOf(m.aspect) * (0.5 - lookUp)

let again = (m: Model): Model =>
  // A moment to see the score before a tap starts over.
  if m.lost && m.since > 0.5 then
    { init with best: m.best, aspect: m.aspect, aim: m.aim, mouseX: m.mouseX, sinceTouch: m.sinceTouch }
  else m

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let aspect =
    if mouse.surfaceWidth > 0.0 && mouse.surfaceHeight > 0.0 then mouse.surfaceWidth / mouse.surfaceHeight
    else m.aspect in
  let across = (x: float): float =>
    (x / Math.max(1.0, mouse.surfaceWidth) - 0.5) * tallOf(aspect) * aspect in
  let (tapped, touching, finger) =
    match snapshot.touch with
    | Option.Some(touch) =>
      (not List.isEmpty(touch.pressed),
       not (List.isEmpty(touch.touches) && List.isEmpty(touch.released)),
       touch.touches |> List.head |> Option.map((t) => across(t.x)))
    | Option.None => (false, false, Option.None) in
  let held = (a: Key.t, b: Key.t): float =>
    if snapshot.heldKeys |> List.any((k) => k == a || k == b) then 1.0 else 0.0 in
  let keys = held(Key.Right, Key.D) - held(Key.Left, Key.A) in
  // Browsers follow a touch with mouse events. Only the touch counts.
  let mouseCounts = m.sinceTouch > 0.6 && not touching && not tapped in
  let moved = mouseCounts && (mouse.pressed.left || (m.mouseX >= 0.0 && mouse.x != m.mouseX)) in
  let aim =
    if tapped || touching then finger
    else if keys != 0.0 then Option.None
    else if moved then Option.Some(across(mouse.x))
    else m.aim in
  let seen = {
    m with
      aspect: aspect,
      aim: aim,
      keys: keys,
      mouseX: mouse.x,
      sinceTouch: if tapped || touching then 0.0 else m.sinceTouch
  } in
  let pressed =
    snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Up || k == Key.Enter) in
  if tapped || pressed || (mouseCounts && mouse.pressed.left) then again(seen) else seen

// The platforms the F could have come down on between two heights.
let between = (low: float, high: float): List<float> =>
  let first = Math.max(0.0, Math.ceil(low / step - 0.0001)) in
  List.range(Math.max(0.0, Math.floor(high / step + 0.0001) - first + 1.0)) |> List.map((k) => first + k)

let land = (m: Model, i: float): Model =>
  let push = match kindOf(i) with | Spring => 1.6 | _ => 1.0 in
  {
    m with
      home: i,
      y: 0.0,
      vy: Math.abs(bounce) * push,
      eye: m.eye + platformY(m.home) - platformY(i),
      top: Math.max(m.top, i),
      best: Math.max(m.best, i),
      since: 0.0,
      broken: match kindOf(i) with
        | Crumbly => [i, ..m.broken |> List.filter((b) => b > i - 20.0)]
        | _ => m.broken
  }

let climb = (m: Model, dt: float): Model =>
  let most = Math.abs(speed) in
  let want =
    match m.aim with
    | Option.Some(x) => Math.clamp(0.0 - most, most, (x - m.x) * 9.0)
    | Option.None => m.keys * most in
  let vx = Math.lerp(want, Math.min(1.0, dt * 14.0), m.vx) in
  // Never so fast that it drops past a platform unseen.
  let vy = Math.max(-45.0, m.vy - Math.max(1.0, gravity) * dt) in
  let ground = platformY(m.home) in
  let next = {
    m with
      x: Math.clamp(0.5 - side, side - 0.5, m.x + vx * dt),
      y: m.y + vy * dt,
      vx: vx,
      vy: vy
  } in
  let under =
    if vy > 0.0 then Option.None
    else between(ground + next.y, ground + m.y) |> List.find((i) =>
      Math.abs(next.x - platformX(i, m.clock)) < halfOf(i) + 0.45
        && not gone(m, i)
        // Only a platform in view can catch it.
        && platformY(i) - ground >= viewBottom(m)) in
  match under with
  | Option.Some(i) => land(next, i)
  | Option.None =>
    // Lost once all of it is below the view.
    if next.y + 2.0 < viewBottom(m) then { next with lost: true, since: 0.0 } else next

let tick = (was: Model, dt: float, tts: float): Model =>
  let m = { was with since: was.since + dt, sinceTouch: was.sinceTouch + dt } in
  if m.lost then m
  else
    let next = climb({ m with clock: m.clock + dt }, dt) in
    // The view only ever goes up, but keeps the last platform in sight, so it is there to land on.
    let most = tallOf(next.aspect) * (0.5 - lookUp) - 0.5 in
    let goal = Math.max(next.eye, Math.min(next.y, most)) in
    { next with eye: Math.lerp(goal, Math.min(1.0, dt * 5.0), next.eye) }

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.72)
let violet = Color.rgb(0.60, 0.50, 1.0)

// The sky in thin strips, one unit wide and 20 tall, to stretch. Built once: it doesn't change.
let sky =
  List.range(40.0)
    |> List.map((i) =>
      let t = Math.pow(1.0 - (i + 0.5) / 40.0, 2.0) in
      Sprite.rectangle(Color.rgb(0.04 + 0.34 * t, 0.025 + 0.06 * t, 0.14 + 0.28 * t), 1.0, 0.52)
        |> Sprite.moveY((i + 0.5) * 0.5 - 10.0))
    |> Sprite.group

// Fills a view `tall` high, centred on `along`, with a row of `one` every
// `apart` units. A row stays put as the view moves, and one that leaves at the
// bottom comes back at the top, so none of them seem to move along a path.
let rows = (tall: float, apart: float, along: float, one: (float) => Sprite.t): Sprite.t =>
  let first = Math.floor((along - tall / 2.0) / apart) - 1.0 in
  let count = Math.ceil(tall / apart) + 3.0 in
  List.range(count)
    |> List.map((slot) => one(first + Math.mod(slot - first, count)))
    |> Sprite.group

let stars = (wide: float, i: float): Sprite.t =>
  List.range(Math.ceil(wide / 7.0))
    |> List.map((k) =>
      let n = i * 7.13 + k * 3.7 in
      Sprite.circle(ice, 0.05 * (0.5 + noise(n * 1.9)))
        |> Sprite.opacity(0.35 + 0.5 * noise(n * 2.7))
        |> Sprite.move((k + noise(n)) * 7.0 - wide / 2.0, (i + noise(n * 1.3)) * 2.0))
    |> Sprite.group

// The city the tower stands in, far enough away to sink slowly.
let city = (wide: float): Sprite.t =>
  List.range(Math.ceil(wide / 1.6) + 1.0)
    |> List.map((k) =>
      let tall = 2.0 + 5.0 * noise(k * 2.3) in
      let lit = List.range(5.0) |> List.map((w) =>
        if noise(k * 9.1 + w) > 0.5 then
          Sprite.rectangle(amber, 0.16, 0.22) |> Sprite.opacity(0.55)
            |> Sprite.move(if noise(k + w * 3.3) > 0.5 then 0.35 else -0.35, tall - 0.6 - w * 0.75)
        else Sprite.blank()) in
      Sprite.group([
        Sprite.rectangle(Color.rgb(0.13, 0.05, 0.24), 1.5, tall + 12.0) |> Sprite.moveY(tall / 2.0 - 6.0),
        Sprite.group(lit),
      ])
        |> Sprite.moveX(k * 1.6 - wide / 2.0))
    |> Sprite.group

let platform = (m: Model, i: float): Sprite.t =>
  let half = halfOf(i) in
  let slab = (color: Color.t, wide: float): Sprite.t =>
    Sprite.group([
      Sprite.rectangle(ink, wide, 0.5) |> Sprite.moveY(-0.27),
      Sprite.rectangle(color, wide, 0.42) |> Sprite.opacity(0.45) |> Sprite.moveY(-0.25),
      Sprite.rectangle(color, wide, 0.14) |> Sprite.moveY(-0.07),
    ]) in
  let look =
    match kindOf(i) with
    | Plain => slab(violet, half * 2.0)
    | Sliding =>
      Sprite.group([
        slab(amber, half * 2.0),
        Sprite.polygon(amber, [{ x: 0.0 - half + 0.15, y: -0.3 }, { x: 0.4 - half, y: -0.17 }, { x: 0.4 - half, y: -0.43 }]),
        Sprite.polygon(amber, [{ x: half - 0.15, y: -0.3 }, { x: half - 0.4, y: -0.43 }, { x: half - 0.4, y: -0.17 }]),
      ])
    | Spring =>
      Sprite.group([
        slab(pink, half * 2.0) |> Sprite.moveY(-0.45),
        List.range(3.0) |> List.map((k) =>
          Sprite.rectangle(white, 0.9, 0.09) |> Sprite.rotate(12deg) |> Sprite.moveY(-0.38 + k * 0.12)) |> Sprite.group,
        Sprite.rectangle(pink, 1.3, 0.14) |> Sprite.moveY(-0.03),
      ])
    | Crumbly =>
      if gone(m, i) then Sprite.blank()
      else
        List.range(4.0) |> List.map((k) =>
          slab(white, half * 0.42) |> Sprite.opacity(0.75)
            |> Sprite.move((k - 1.5) * half * 0.5, if Math.mod(k, 2.0) == 0.0 then 0.0 else -0.06))
          |> Sprite.group in
  look |> Sprite.move(platformX(i, m.clock), platformY(i))

// The Functor mark, as convex pieces, 100 units tall, its foot at 0.
let mark = [
  [{ x: -24.0, y: 75.4 }, { x: 0.8, y: 100.0 }, { x: 1.2, y: 81.6 }, { x: -24.0, y: 56.4 }],
  [{ x: 0.8, y: 100.0 }, { x: 29.6, y: 100.0 }, { x: 11.4, y: 81.6 }, { x: 1.2, y: 81.6 }],
  [{ x: -24.0, y: 52.3 }, { x: -6.5, y: 69.5 }, { x: -6.5, y: 13.5 }, { x: -24.0, y: 0.0 }],
  [{ x: -3.3, y: 62.5 }, { x: 23.3, y: 62.5 }, { x: 8.7, y: 47.9 }, { x: -3.3, y: 47.9 }],
]
let markIn = (color: Color.t): Sprite.t =>
  mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group

// The F squashes as it lands and leans the way it goes.
let jumper = (m: Model): Sprite.t =>
  let squash = if m.lost then 0.0 else 0.35 * Math.max(0.0, 1.0 - m.since * 6.0) in
  Sprite.group([
    markIn(ink) |> Sprite.scale(0.0195) |> Sprite.move(0.09, -0.06),
    markIn(cyan) |> Sprite.scale(0.019),
  ])
    |> Sprite.scaleXY(1.0 + squash * 0.6, 1.0 - squash)
    |> Sprite.rotate(Angle.degrees(Math.clamp(-22.0, 22.0, m.vx * -1.6)))
    |> Sprite.move(m.x, platformY(m.home) + m.y)

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over a platform.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let tall = tallOf(m.aspect) in
  let size = Math.min(most * tall / 20.0, tall * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.12, y * size * 0.12) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y * tall / 20.0)

let words = (m: Model): Sprite.t =>
  if m.lost then
    Sprite.group([
      line(m, white, 1.8, 8.2, Text.fixed(m.top, 0.0)),
      line(m, amber, 0.85, 6.4, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.5 then line(m, ice, 0.75, -8.6, "Tap to try again") else Sprite.blank(),
    ])
  else if m.top == 0.0 then
    Sprite.group([line(m, white, 1.5, 8.2, "Sky jump"), line(m, ice, 0.75, -8.9, "Point where to go")])
  else line(m, white, 1.8, 8.2, Text.fixed(m.top, 0.0))

// The view climbs with the F; the platforms stay where they are.
let draw = (m: Model, tts: float): Frame.t =>
  let tall = tallOf(m.aspect) in
  let wide = tall * m.aspect in
  let still = Camera2D.create(wide, tall) in
  let up = platformY(m.home) + m.eye + tall * lookUp in
  let edge = (x: float): Sprite.t =>
    Sprite.rectangle(violet, 0.08, tall) |> Sprite.opacity(0.35) |> Sprite.moveX(x) in
  Frame.create2D(still, sky |> Sprite.scaleXY(wide, tall / 20.0))
    |> Frame.with2D(still |> Camera2D.at(0.0, up * 0.1), rows(tall, 2.0, up * 0.1, (i) => stars(wide, i)))
    |> Frame.with2D(still |> Camera2D.at(0.0, up * 0.2), city(wide) |> Sprite.moveY(-7.0))
    |> Frame.with2D(still, Sprite.group([
      Sprite.rectangle(ink, side * 2.0, tall) |> Sprite.opacity(0.35), edge(0.0 - side), edge(side),
    ]))
    |> Frame.with2D(still |> Camera2D.at(0.0, up), Sprite.group([
      rows(tall + 2.0, step, up, (i) => if i < 0.0 then Sprite.blank() else platform(m, i)),
      jumper(m),
    ]))
    |> Frame.with2D(still, words(m))

let invariant = (m: Model): bool => m.home >= 0.0 && m.top >= m.home && m.best >= m.top

let dt60 = 1.0 / 60.0
// Plays by itself: heads for the highest platform it can still come down on.
let steer = (m: Model): Model =>
  let rise = Math.max(0.0, m.vy) in
  let peak = platformY(m.home) + m.y + rise * rise / (2.0 * Math.max(1.0, gravity)) - 0.4 in
  let goal =
    between(peak - 30.0, peak)
      |> List.filter((i) => not gone(m, i))
      |> List.last
      |> Option.defaultValue(m.home) in
  { m with aim: Option.Some(platformX(goal, m.clock)) }
let play = (seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((m: Model, _) => tick(steer(m), dt60, 0.0), init)

expect invariant(init)
// The ground sends it back up.
expect climb({ init with y: 0.05, vy: -10.0 }, dt60).vy == Math.abs(bounce)
// It lands on a platform from above, and passes it from below.
expect (
  let over = { init with x: platformX(1.0, 0.0), y: step + 0.05, vy: -10.0, eye: step } in
  climb(over, dt60).home == 1.0 && climb({ over with y: step - 0.05, vy: 10.0 }, dt60).home == 0.0
)
// However high it bounces, the platform it left is still in view.
expect (
  let m = List.range(120.0) |> List.fold((n: Model, _) =>
    tick({ n with y: 30.0, vy: 9.0 }, dt60, 0.0), { init with home: 1.0 }) in
  m.eye > 1.0 && viewBottom(m) < 0.0
)
// A crumbly platform holds once. One rewritten as another kind is whole again.
expect (
  let over = { init with x: platformX(1.0, 0.0), y: step + 0.05, vy: -10.0, eye: step, broken: [1.0] } in
  climb(over, dt60).home == (if kindOf(1.0) == Crumbly then 0.0 else 1.0)
)
// Landing leaves the view where it was.
expect (
  let m = land({ init with eye: 1.0 }, 1.0) in
  Math.abs(platformY(m.home) + m.eye - 1.0) < 0.0001
)
// Falling below the view loses, and a tap starts over with the best kept.
expect (
  let from = { init with top: 9.0, best: 9.0, vy: 0.0 } in
  let edge = viewBottom(from) in
  let m = climb({ from with y: edge - 2.1 }, 0.0) in
  let next = again({ m with since: 1.0 }) in
  m.lost && not climb({ from with y: edge - 1.0 }, 0.0).lost && not next.lost && next.best == 9.0
)
// A platform below the view doesn't catch it.
expect (
  let over = { init with home: 2.0, x: platformX(1.0, 0.0), y: 0.05 - step, vy: -10.0 } in
  let at = (eye: float): float => climb({ over with eye: eye }, dt60).home in
  let low = tallOf(init.aspect) * (0.5 - lookUp) - step in
  at(low - 0.1) == 1.0 && at(low + 0.1) == 2.0
)
// A held finger steers. Once it lifts nothing does, not even the mouse events a browser adds.
expect (
  let none = { left: false, right: false, middle: false } in
  let see = (mouseX: float, touches: List<Input.touchPoint>): Input.snapshot => {
    heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None,
    mouse: { x: mouseX, y: 50.0, surfaceWidth: 160.0, surfaceHeight: 100.0, buttons: none, pressed: none, released: none },
    touch: Option.Some({ touches: touches, pressed: [], released: [] }),
  } in
  let held = sampledInput(init, see(10.0, [{ id: 1.0, x: 120.0, y: 50.0 }])) in
  let lifting = see(10.0, []) in
  let up = { lifting with touch: Option.Some({ touches: [], pressed: [], released: [{ id: 1.0, x: 120.0, y: 50.0 }] }) } in
  let lifted = sampledInput(sampledInput(held, up), see(120.0, [])) in
  held.aim == Option.Some(8.0) && lifted.aim == Option.None
)
// It can be climbed, unless the numbers make that hard.
expect (
  let easy =
    bounce * bounce > Math.max(1.0, gravity) * step * 4.0 && Math.abs(bounce) < gravity && gravity < 50.0
      && speed > 14.0 && width > 3.0 && step > 1.4 in
  not easy || play(8.0).top >= 1.0
)
