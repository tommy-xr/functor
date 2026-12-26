// Slingshot: drag back anywhere and let go. The planets bend the shot.
let power = 1.0
let gravity = 9.0
let guide = 40.0

// Each list is a level. The shot starts at the bottom, at 0, -8, and the
// window shows at least 6 to each side and 9 up and down.
let levels = [
  [Planet(-1.2, -0.8, 1.8), Ship(0.6, 4.8)],
  [Planet(3.2, -2.4, 2.2), Ship(3.4, 6.2), Ship(-3.0, 5.8), Rock(-0.4, 2.2)],
  [Planet(-3.6, -2.4, 1.4), Planet(3.6, -1.2, 1.2), Ship(1.6, 3.6), Ship(1.6, 6.2), Rock(-2.8, 4.8)],
  [Planet(-0.4, -2.0, 2.2), Ship(4.0, 3.4), Ship(-3.6, 3.8), Ship(-4.8, 1.4), Rock(1.6, 2.6)],
  [
    Planet(-2.2, -1.4, 1.6), Planet(2.4, -1.6, 1.2),
    Ship(0.2, 6.2), Ship(-1.8, 5.2), Ship(0.6, 3.6), Rock(2.2, 1.4), Rock(2.8, 3.8),
  ],
]

// Where it is, across and up, and how big.
type Thing =
  | Planet(x: float, y: float, size: float)
  | Ship(x: float, y: float)
  | Rock(x: float, y: float)

type Phase =
  | Ready
  | Flying
  | Won
  | Done

type Shot = { x: float, y: float, vx: float, vy: float }
// Something that broke, `since` seconds ago.
type Burst = { x: float, y: float, since: float, ship: bool }

// `down` has the ships that were hit. `trail` is where the shot has been,
// newest first, and `last` the trail of the one before.
// While `aiming`, `pullX` and `pullY` are the shot it would make, and `finger`
// is the touch that aims, if it is one.
type Model = {
  phase: Phase,
  level: float,
  shot: Shot,
  down: List<Thing>,
  trail: List<Input.point2>,
  last: List<Input.point2>,
  bursts: List<Burst>,
  shots: float,
  total: float,
  since: float,
  aiming: bool,
  finger: Option.t<float>,
  fromX: float,
  fromY: float,
  pullX: float,
  pullY: float,
  sinceTouch: float,
  aspect: float,
}

let startX = 0.0
let startY = -8.0
let fastest = 15.0
let reach = 0.35
let shipSize = 0.85
let rockSize = 0.6
// A shot that goes round and round is over after this long.
let patience = 9.0
let resting: Shot = { x: startX, y: startY, vx: 0.0, vy: 1.0 }

let thingsIn = (level: float): List<Thing> => levels |> List.nth(level) |> Option.defaultValue([])

let begin = (level: float, m: Model): Model =>
  {
    m with
      phase: Ready, level: level, shot: resting, down: [], trail: [], last: [], bursts: [],
      shots: 0.0, since: 0.0, aiming: false, pullX: 0.0, pullY: 0.0
  }
let init: Model = begin(0.0, {
  phase: Ready, level: 0.0, shot: resting, down: [], trail: [], last: [], bursts: [],
  shots: 0.0, total: 0.0, since: 0.0, aiming: false, finger: Option.None, fromX: 0.0, fromY: 0.0,
  pullX: 0.0, pullY: 0.0, sinceTouch: 10.0, aspect: 1.6,
})

// The window, tall enough for 6 to each side however narrow it is.
let tallOf = (m: Model): float => Math.max(20.0, 12.6 / m.aspect)

// The shot

let fly = (things: List<Thing>, dt: float, s: Shot): Shot =>
  let pull = things |> List.map((thing) =>
    match thing with
    | Planet(x, y, size) =>
      let dx = x - s.x in
      let dy = y - s.y in
      let d = Math.max(0.3, Math.hypot(dx, dy)) in
      // Bigger planets pull harder.
      let a = gravity * size * size / (d * d * d) in
      { x: dx * a, y: dy * a }
    | _ => { x: 0.0, y: 0.0 }) in
  let limit = (v: float): float => Math.clamp(-40.0, 40.0, v) in
  let vx = limit(s.vx + (pull |> List.map((p) => p.x) |> List.sum) * dt) in
  let vy = limit(s.vy + (pull |> List.map((p) => p.y) |> List.sum) * dt) in
  { x: s.x + vx * dt, y: s.y + vy * dt, vx: vx, vy: vy }

// Twice as often as the screen, to follow a tight bend.
let step = (things: List<Thing>, dt: float, s: Shot): Shot =>
  fly(things, dt / 2.0, fly(things, dt / 2.0, s))

// What stops it: a planet or a rock.
let crashes = (things: List<Thing>, s: Shot): bool =>
  things |> List.any((thing) =>
    match thing with
    | Planet(x, y, size) => Math.hypot(x - s.x, y - s.y) < size + reach * 0.6
    | Rock(x, y) => Math.hypot(x - s.x, y - s.y) < rockSize + reach
    | Ship(_, _) => false)
let isShip = (thing: Thing): bool =>
  match thing with
  | Ship(_, _) => true
  | _ => false
let hits = (thing: Thing, s: Shot): bool =>
  match thing with
  | Ship(x, y) => Math.hypot(x - s.x, y - s.y) < shipSize + reach
  | _ => false
// Far enough out that it isn't coming back.
let lost = (s: Shot): bool => Math.abs(s.x) > 24.0 || Math.abs(s.y) > 16.0

let shoot = (m: Model): Model =>
  { m with phase: Flying, shot: { resting with vx: m.pullX, vy: m.pullY }, last: m.trail, trail: [],
    shots: m.shots + 1.0, since: 0.0, aiming: false }

let isIn = (down: List<Thing>, thing: Thing): bool => down |> List.any((d) => d == thing)
let left = (things: List<Thing>, down: List<Thing>): float =>
  things |> List.filter((thing) => isShip(thing) && not isIn(down, thing)) |> List.length

let win = (m: Model): Model => { m with phase: Won, since: 0.0, aiming: false, total: m.total + m.shots }

let flying = (things: List<Thing>, m: Model, dt: float): Model =>
  let s = step(things, dt, m.shot) in
  let struck = things |> List.filter((thing) => hits(thing, s) && not isIn(m.down, thing)) in
  let down = List.append(struck, m.down) in
  let bursts = List.append(struck |> List.map((_) => { x: s.x, y: s.y, since: 0.0, ship: true }), m.bursts) in
  let trail =
    if Math.mod(Math.round(m.since * 60.0), 4.0) == 0.0 then [{ x: s.x, y: s.y }, ..m.trail] else m.trail in
  let moved = { m with shot: s, down: down, bursts: bursts, trail: trail } in
  if left(things, down) == 0.0 then win(moved)
  else if crashes(things, s) then
    { moved with phase: Ready, shot: resting, since: 0.0, bursts: [{ x: s.x, y: s.y, since: 0.0, ship: false }, ..bursts] }
  else if lost(s) || m.since > patience then { moved with phase: Ready, shot: resting, since: 0.0 }
  else moved

let tick = (was: Model, dt: float, tts: float): Model =>
  let final = List.length(levels) - 1.0 in
  let things = thingsIn(was.level) in
  let m = {
    was with
      since: was.since + dt,
      sinceTouch: was.sinceTouch + dt,
      bursts: was.bursts |> List.map((b: Burst) => { b with since: b.since + dt }) |> List.filter((b) => b.since < 0.8)
  } in
  // The levels may have changed since the last tick.
  if m.level > final then begin(0.0, { m with total: 0.0 })
  else
    match m.phase with
    // An edit may have taken away the last ship.
    | Ready => if m.shots > 0.0 && left(things, m.down) == 0.0 then win(m) else m
    | Flying => flying(things, m, dt)
    | Won =>
      // The shot flies on while the ship breaks up.
      if m.since < 1.4 then { m with shot: if crashes(things, m.shot) then m.shot else step(things, dt, m.shot) }
      else if m.level < final then begin(m.level + 1.0, m)
      else { m with phase: Done, since: 0.0 }
    | Done => m

// Dragging

type Finger = { x: float, y: float, down: bool, up: bool }

let drag = (f: Finger, unit: float, m: Model): Model =>
  if f.down then
    match m.phase with
    | Ready => { m with aiming: true, fromX: f.x, fromY: f.y, pullX: 0.0, pullY: 0.0 }
    | Done => if m.since > 0.5 then begin(0.0, { m with total: 0.0 }) else m
    | _ => m
  else if m.aiming then
    let dx = (m.fromX - f.x) / unit in
    let dy = (f.y - m.fromY) / unit in
    let long = Math.hypot(dx, dy) in
    // A short pull is no shot: it is how to change your mind.
    let strength = if long < 0.03 then 0.0 else Math.min(1.0, long / 0.38) * fastest * power in
    let aimed = {
      m with
        pullX: if long == 0.0 then 0.0 else dx / long * strength,
        pullY: if long == 0.0 then 0.0 else dy / long * strength
    } in
    if not f.up then aimed
    else if strength == 0.0 then { aimed with aiming: false }
    else shoot(aimed)
  else m

// Only the finger that started a drag moves it, so another one can't shoot.
let touched = (touch: Input.touch, unit: float, m: Model): Model =>
  let begun =
    match m.finger with
    | Option.Some(_) => m
    | Option.None =>
      (match List.head(touch.pressed) with
      | Option.Some(t) => drag({ x: t.x, y: t.y, down: true, up: false }, unit, { m with finger: Option.Some(t.id) })
      | Option.None => m) in
  match begun.finger with
  | Option.None => m
  | Option.Some(id) =>
    let mine = (t) => t.id == id in
    (match touch.released |> List.find(mine) with
    | Option.Some(t) => drag({ x: t.x, y: t.y, down: false, up: true }, unit, { begun with finger: Option.None })
    | Option.None =>
      (match touch.touches |> List.find(mine) with
      | Option.Some(t) => drag({ x: t.x, y: t.y, down: false, up: false }, unit, begun)
      | Option.None => { begun with finger: Option.None, aiming: false }))

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let wide = mouse.surfaceWidth in
  let tall = mouse.surfaceHeight in
  let seen = { m with aspect: if wide > 0.0 && tall > 0.0 then wide / tall else m.aspect } in
  let unit = Math.max(1.0, Math.min(wide, tall)) in
  let byMouse = (m: Model): Model =>
    drag({ x: mouse.x, y: mouse.y, down: mouse.pressed.left, up: not mouse.buttons.left }, unit, m) in
  match snapshot.touch with
  | Option.None => byMouse(seen)
  | Option.Some(touch) =>
    let idle = List.isEmpty(touch.pressed) && List.isEmpty(touch.touches) && List.isEmpty(touch.released) in
    if not idle || m.finger != Option.None then touched(touch, unit, { seen with sinceTouch: 0.0 })
    // Browsers follow a touch with a click. Only the touch counts.
    else if m.sinceTouch < 0.6 then seen
    else byMouse(seen)

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.72)

let violet = Color.rgb(0.42, 0.24, 0.72)
let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value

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


let planet = (i: float, x: float, y: float, given: float): Sprite.t =>
  let size = Math.max(0.05, given) in
  let look = lookOf(i) in
  let band = (at: float, tall: float): Sprite.t =>
    let half = Math.sqrt(Math.max(0.0, 1.0 - at * at)) * size * 0.94 in
    Sprite.rectangle(look.dark, half * 2.0, tall * size) |> Sprite.opacity(0.5) |> Sprite.moveY(at * size) in
  Sprite.group([
    // How far it pulls, in rings.
    Sprite.circle(look.light, size * 2.2) |> Sprite.opacity(0.07),
    Sprite.circle(look.light, size * 1.55) |> Sprite.opacity(0.10),
    Sprite.circle(look.dark, size),
    Sprite.circle(look.light, size * 0.86) |> Sprite.move(size * -0.10, size * 0.10),
    band(0.28, 0.16), band(-0.14, 0.22),
    Sprite.circle(white, size * 0.12) |> Sprite.opacity(0.75) |> Sprite.move(size * -0.42, size * 0.46),
  ])
    |> Sprite.move(x, y)

let rock = (i: float, x: float, y: float): Sprite.t =>
  let edge = (grow: float): List<Input.point2> =>
    List.range(8.0) |> List.map((k) =>
      let a = k * Math.pi / 4.0 in
      let r = rockSize * grow * (0.85 + 0.35 * noise(i * 3.3 + k)) in
      { x: Math.cos(a) * r, y: Math.sin(a) * r }) in
  Sprite.group([
    Sprite.polygon(Color.rgb(0.30, 0.24, 0.44), edge(1.0)),
    Sprite.polygon(Color.rgb(0.50, 0.42, 0.66), edge(0.78)) |> Sprite.move(-0.05, 0.06),
    Sprite.circle(Color.rgb(0.30, 0.24, 0.44), 0.12) |> Sprite.move(0.12, -0.08),
  ])
    |> Sprite.move(x, y)

let oval = (color: Color.t, w: float, h: float): Sprite.t =>
  Sprite.circle(color, 1.0) |> Sprite.scaleXY(w, h)

let ship = (x: float, y: float): Sprite.t =>
  Sprite.group([
    oval(pink, 1.15, 0.75) |> Sprite.opacity(0.13),
    Sprite.circle(ice, 0.36) |> Sprite.opacity(0.85) |> Sprite.moveY(0.12),
    oval(Color.rgb(0.62, 0.10, 0.46), 0.80, 0.27) |> Sprite.moveY(-0.06),
    oval(pink, 0.80, 0.20),
    Sprite.group([-0.48, -0.16, 0.16, 0.48] |> List.map((at) => Sprite.circle(amber, 0.065) |> Sprite.move(at, -0.03))),
  ])
    |> Sprite.move(x, y)

let burst = (b: Burst): Sprite.t =>
  let t = b.since / 0.8 in
  let color = if b.ship then pink else amber in
  List.range(if b.ship then 14.0 else 8.0)
    |> List.map((k) =>
      let a = k * 2.4 in
      let far = t * (1.0 + 1.6 * noise(k * 5.1)) in
      Sprite.circle(if Math.mod(k, 3.0) == 0.0 then ice else color, 0.17 * (1.0 - t))
        |> Sprite.move(b.x + Math.cos(a) * far, b.y + Math.sin(a) * far))
    |> Sprite.group

// The Functor mark, as convex pieces, 100 units tall and centred.
let mark: List<List<Input.point2>> = [
  [{ x: -24.0, y: 25.4 }, { x: 0.8, y: 50.0 }, { x: 1.2, y: 31.6 }, { x: -24.0, y: 6.4 }],
  [{ x: 0.8, y: 50.0 }, { x: 29.6, y: 50.0 }, { x: 11.4, y: 31.6 }, { x: 1.2, y: 31.6 }],
  [{ x: -24.0, y: 2.3 }, { x: -6.5, y: 19.5 }, { x: -6.5, y: -36.5 }, { x: -24.0, y: -50.0 }],
  [{ x: -3.3, y: 12.5 }, { x: 23.3, y: 12.5 }, { x: 8.7, y: -2.1 }, { x: -3.3, y: -2.1 }],
]
let markIn = (color: Color.t): Sprite.t =>
  mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group


let rocket = (s: Shot, going: bool): Sprite.t =>
  Sprite.group([
    if going then Sprite.polygon(amber, [{ x: -0.4, y: -0.68 }, { x: 0.0, y: -0.56 }, { x: -0.24, y: -1.7 }])
    else Sprite.blank(),
    markIn(ink) |> Sprite.scale(0.0180) |> Sprite.move(0.06, -0.06),
    markIn(cyan) |> Sprite.scale(0.0172),
  ])
    |> Sprite.rotate(Angle.radians(Math.atan2(s.vy, s.vx) - Math.pi / 2.0))
    |> Sprite.move(s.x, s.y)

let dotted = (color: Color.t, size: float, spots: List<Input.point2>): Sprite.t =>
  spots |> List.map((p) => Sprite.circle(color, size) |> Sprite.move(p.x, p.y)) |> Sprite.group

// The start of the way it would go, in dots.
let ahead = (things: List<Thing>, m: Model): Sprite.t =>
  if not m.aiming || (m.pullX == 0.0 && m.pullY == 0.0) then Sprite.blank()
  else
    let (_, spots) =
      List.range(Math.clamp(0.0, 400.0, guide)) |> List.fold((so, i) =>
        let (s, spots) = so in
        if crashes(things, s) then so
        else
          let next = step(things, 1.0 / 60.0, s) in
          (next, if Math.mod(i, 3.0) == 0.0 then [{ x: next.x, y: next.y }, ..spots] else spots),
        ({ resting with vx: m.pullX, vy: m.pullY }, [])) in
    dotted(white, 0.10, spots)

// How far the band is pulled back: further for a harder shot.
let pulled = (m: Model): Input.point2 =>
  let back = 1.1 / Math.max(1.0, fastest) / Math.max(1.0, Math.abs(power)) in
  if m.aiming then { x: 0.0 - m.pullX * back, y: 0.0 - m.pullY * back } else { x: 0.0, y: 0.0 }

let band = (m: Model): Sprite.t =>
  let at = pulled(m) in
  let strap = (side: float): Sprite.t =>
    Sprite.line(pink, 0.12, { x: side * 0.9, y: 0.0 }, { x: at.x, y: at.y - 0.3 }) in
  let post = (side: float): Sprite.t =>
    Sprite.group([
      Sprite.line(violet, 0.26, { x: side * 0.9, y: 0.1 }, { x: side * 0.5, y: -1.1 }),
      Sprite.circle(ice, 0.17) |> Sprite.move(side * 0.9, 0.1),
    ]) in
  Sprite.group([post(-1.0), post(1.0), strap(-1.0), strap(1.0)]) |> Sprite.move(startX, startY)

let stars =
  List.range(150.0)
    |> List.map((i) =>
      Sprite.circle(ice, 0.03 + 0.05 * noise(i * 1.9))
        |> Sprite.opacity(0.3 + 0.5 * noise(i * 2.7))
        |> Sprite.move(noise(i * 1.3) * 48.0 - 24.0, noise(i * 3.1) * 40.0 - 20.0))
    |> Sprite.group

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over a planet.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most, tallOf(m) * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.12, y * size * 0.12) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let count = (n: float, one: string): string =>
  if n == 1.0 then $"1 {one}" else $"{Text.fixed(n, 0.0)} {one}s"

let words = (m: Model): Sprite.t =>
  let top = tallOf(m) / 2.0 - 1.2 in
  let hint = top - 1.5 in
  match m.phase with
  | Won => line(m, amber, 1.1, top, if m.shots == 1.0 then "One shot!" else $"Down in {Text.fixed(m.shots, 0.0)}")
  | Done =>
    Sprite.group([
      line(m, white, 1.1, top, $"All {count(List.length(levels), "level")}, {count(m.total, "shot")}"),
      line(m, ice, 0.7, hint, "Tap to play again"),
    ])
  | _ =>
    let number = $"Level {Text.fixed(m.level + 1.0, 0.0)} of {Text.fixed(List.length(levels), 0.0)}" in
    let begun = m.level > 0.0 || m.shots > 0.0 || m.aiming in
    Sprite.group([
      line(m, white, 0.85, top, if m.shots == 0.0 then number else $"{number}, {count(m.shots, "shot")}"),
      if begun then Sprite.blank() else line(m, ice, 0.7, hint, "Drag back and let go"),
    ])

let draw = (m: Model, tts: float): Frame.t =>
  let tall = tallOf(m) in
  let wide = tall * m.aspect in
  let things = thingsIn(m.level) in
  let pictures = things |> List.indexedMap((i, thing) =>
    match thing with
    | Planet(x, y, size) => planet(i + m.level, x, y, size)
    | Rock(x, y) => rock(i, x, y)
    | Ship(x, y) => if isIn(m.down, thing) then Sprite.blank() else ship(x, y)) in
  // On the band until it is let go.
  let at = pulled(m) in
  let loaded =
    if m.aiming then
      { x: startX + at.x, y: startY + at.y, vx: m.pullX, vy: if m.pullX == 0.0 && m.pullY == 0.0 then 1.0 else m.pullY }
    else m.shot in
  Frame.create2D(Camera2D.create(wide, tall), sky |> Sprite.scaleXY(wide, tall / 20.0))
    |> Frame.with2D(Camera2D.create(wide, tall), Sprite.group([
      stars,
      Sprite.group(pictures),
      dotted(ice, 0.07, if m.phase == Ready then m.trail else m.last) |> Sprite.opacity(0.35),
      dotted(cyan, 0.09, if m.phase == Ready then [] else m.trail) |> Sprite.opacity(0.8),
      band(m),
      ahead(things, m),
      if m.phase == Done then Sprite.blank() else rocket(loaded, m.phase == Flying || m.phase == Won),
      Sprite.group(m.bursts |> List.map(burst)),
      words(m),
    ]))

let invariant = (m: Model): bool =>
  m.level >= 0.0 && m.shots >= 0.0 && m.total >= 0.0 && (m.phase != Flying || m.shots > 0.0)

// A level of its own, so that the tests hold however the real ones change.
let yard = [Planet(5.0, 0.0, 1.0), Ship(0.0, -4.0), Ship(0.0, 0.0), Rock(-5.0, 0.0)]
let dt60 = 1.0 / 60.0
let from = (x: float, y: float, vx: float, vy: float): Model =>
  { init with phase: Flying, shots: 1.0, shot: { x: x, y: y, vx: vx, vy: vy } }
let settle = (m: Model): Model =>
  Loop.until((n: Model) => n.phase != Flying, (n: Model) => flying(yard, { n with since: n.since + dt60 }, dt60), m)
let pull = (x: float, y: float): Model =>
  init
    |> drag({ x: 0.0, y: 0.0, down: true, up: false }, 100.0)
    |> drag({ x: x, y: y, down: false, up: true }, 100.0)

expect invariant(init)
// Every shot ends, however it is fired.
expect [2.0, 12.0, 40.0] |> List.all((v) => settle(from(startX, startY, v, v * 0.6)).phase != Flying)
// It flies through a ship, and wins with the last one.
expect flying(yard, from(0.0, -4.0, 0.0, 1.0), dt60).phase == Flying
expect left(yard, flying(yard, from(0.0, -4.0, 0.0, 1.0), dt60).down) == 1.0
expect flying(yard, { from(0.0, 0.0, 0.0, 1.0) with down: [Ship(0.0, -4.0)] }, dt60).phase == Won
// A rock or a planet ends the shot.
expect flying(yard, from(-5.0, 0.0, 0.0, 1.0), dt60).phase == Ready
expect flying(yard, from(5.0, 0.5, 0.0, 1.0), dt60).phase == Ready
// Planets pull the shot towards them.
expect gravity <= 0.0 || fly(yard, dt60, { x: 0.0, y: 0.0, vx: 0.0, vy: 0.0 }).vx > 0.0
// Pulling back shoots forward, and a short pull doesn't shoot.
expect power <= 0.0 || (pull(0.0, 20.0).phase == Flying && pull(0.0, 20.0).shot.vy > 0.0)
expect pull(0.0, 1.0).phase == Ready && pull(0.0, 1.0).shots == 0.0
// A second finger doesn't take over the first one's drag.
expect (
  let at = (id: float, y: float) => { id: id, x: 0.0, y: y } in
  let one = init |> touched({ touches: [at(7.0, 0.0)], pressed: [at(7.0, 0.0)], released: [] }, 100.0) in
  let two = one |> touched({ touches: [at(7.0, 20.0), at(8.0, 90.0)], pressed: [at(8.0, 90.0)], released: [] }, 100.0) in
  let up = two |> touched({ touches: [at(7.0, 20.0)], pressed: [], released: [at(8.0, 90.0)] }, 100.0) in
  two.fromY == 0.0 && up.aiming && up.phase == Ready
)
// Without the level it was on, the game starts over.
expect tick({ init with level: List.length(levels), total: 12.0 }, dt60, 0.0).total == 0.0
// Taking away the last ship wins a level that was begun.
expect List.isEmpty(levels) || tick({ init with shots: 1.0, down: thingsIn(0.0) }, dt60, 0.0).phase == Won
