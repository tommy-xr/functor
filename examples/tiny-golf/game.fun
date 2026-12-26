// Tiny golf: drag back anywhere and let go to putt.
let power = 1.0
let roll = 0.9
let bounce = 0.8
let push = 14.0
let guide = 26.0

// Draw a hole with letters and play it as you type:
// # wall, o start, u cup, ~ sand, w water, and < > ^ v push the ball.
let holes = [
  [
    "#########",
    "#   u   #",
    "#       #",
    "#  ###  #",
    "#       #",
    "#       #",
    "#   o   #",
    "#########",
  ],
  [
    "#########",
    "#    #u #",
    "#    #  #",
    "#  ~~#  #",
    "#  ~~#  #",
    "#    #  #",
    "# o  #  #",
    "###     #",
    "#########",
  ],
  [
    "#########",
    "#   u   #",
    "#       #",
    "#www www#",
    "#www www#",
    "#       #",
    "#   #   #",
    "#   o   #",
    "#########",
  ],
  [
    "#########",
    "#>>>>>>v#",
    "#^#####v#",
    "#^#u  #v#",
    "#^#   #v#",
    "#^### #v#",
    "#^#   #v#",
    "#o#     #",
    "#########",
  ],
  [
    "#########",
    "#  ~u~  #",
    "#  ~ ~  #",
    "#w     w#",
    "#ww^#^ww#",
    "#  ^#^  #",
    "#   #   #",
    "# #   # #",
    "#   o   #",
    "#########",
  ],
]

// A hole, worked out from its letters: what is where, and its size.
type Hole = { at: Map<string, string>, wide: float, tall: float, startX: float, startZ: float, cupX: float, cupZ: float }
type Phase =
  | Ready
  | Rolling
  | Sunk
  | Done

// `x` and `z` count squares from the hole's top left corner. `slow` is how
// long the ball has hardly moved, `lieX` and `lieZ` where it was last hit from.
// While `aiming`, `pullX` and `pullZ` are the putt it would make, and `finger`
// is the touch that aims, if it is one.
type Model = {
  phase: Phase,
  hole: float,
  x: float,
  z: float,
  vx: float,
  vz: float,
  lieX: float,
  lieZ: float,
  slow: float,
  strokes: float,
  total: float,
  since: float,
  aiming: bool,
  finger: Option.t<float>,
  fromX: float,
  fromY: float,
  pullX: float,
  pullZ: float,
  sinceTouch: float,
  eye: float,
  aspect: float,
}

let radius = 0.24
let cupSize = 0.38
let fastest = 17.0
// Longer than any putt takes, but not a ball that is pushed round and round.
let patience = 15.0

let key = (col: float, row: float): string => $"{col},{row}"
let survey = (rows: List<string>): Hole =>
  let squares =
    rows |> List.indexedMap((row, line) =>
      Text.chars(line) |> List.indexedMap((col, letter) => { col: col, row: row, letter: letter }))
      |> List.flatten in
  // The middle of the first square with this letter, or far away without one.
  let find = (letter: string) =>
    match squares |> List.find((s) => s.letter == letter) with
    | Option.Some(s) => (s.col + 0.5, s.row + 0.5)
    | Option.None => (0.5, -999.5) in
  let (startX, startZ) = find(if squares |> List.any((s) => s.letter == "o") then "o" else " ") in
  let (cupX, cupZ) = find("u") in
  {
    at: squares |> List.map((s) => (key(s.col, s.row), s.letter)) |> Map.fromList,
    wide: rows |> List.map(Text.length) |> List.maximum |> Option.defaultValue(1.0),
    tall: List.length(rows),
    startX: startX, startZ: startZ, cupX: cupX, cupZ: cupZ
  }
let course = holes |> List.map(survey)
let nowhere = survey(["#"])
let holeAt = (i: float): Hole => course |> List.nth(i) |> Option.defaultValue(nowhere)

// Past the edge of a hole everything is wall.
let letterAt = (h: Hole, x: float, z: float): string =>
  h.at |> Map.get(key(Math.floor(x), Math.floor(z))) |> Option.defaultValue("#")

let tee = (i: float, m: Model): Model =>
  let h = holeAt(i) in
  {
    m with
      phase: Ready, hole: i, x: h.startX, z: h.startZ, vx: 0.0, vz: 0.0,
      lieX: h.startX, lieZ: h.startZ, slow: 0.0, strokes: 0.0, since: 0.0,
      aiming: false, pullX: 0.0, pullZ: 0.0
  }
let init: Model = tee(0.0, {
  phase: Ready, hole: 0.0, x: 0.0, z: 0.0, vx: 0.0, vz: 0.0, lieX: 0.0, lieZ: 0.0,
  slow: 0.0, strokes: 0.0, total: 0.0, since: 0.0, aiming: false, finger: Option.None,
  fromX: 0.0, fromY: 0.0, pullX: 0.0, pullZ: 0.0, sinceTouch: 10.0, eye: 0.0, aspect: 1.6,
})

// The ball

type Ball = { x: float, z: float, vx: float, vz: float }

// Bounces off one square of wall if the ball is in it.
let knock = (b: Ball, col: float, row: float): Ball =>
  let dx = b.x - Math.clamp(col, col + 1.0, b.x) in
  let dz = b.z - Math.clamp(row, row + 1.0, b.z) in
  let d = Math.hypot(dx, dz) in
  if d >= radius || d == 0.0 then b
  else
    let nx = dx / d in
    let nz = dz / d in
    let into = Math.min(0.0, b.vx * nx + b.vz * nz) * (1.0 + Math.clamp01(bounce)) in
    {
      x: b.x + nx * (radius - d),
      z: b.z + nz * (radius - d),
      vx: b.vx - nx * into,
      vz: b.vz - nz * into
    }

let around = [
  (0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0),
  (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0),
]

let glide = (h: Hole, dt: float, b: Ball): Ball =>
  let ground = letterAt(h, b.x, b.z) in
  let ax = if ground == ">" then push else if ground == "<" then 0.0 - push else 0.0 in
  let az = if ground == "v" then push else if ground == "^" then 0.0 - push else 0.0 in
  let drag = Math.exp(0.0 - dt * Math.max(0.0, roll) * (if ground == "~" then 6.0 else 1.0)) in
  let speed = Math.hypot(b.vx, b.vz) in
  // Rolling friction, so that it comes to a stop.
  let keep = drag * Math.max(0.0, 1.0 - dt * 0.8 / Math.max(0.001, speed)) in
  let limit = (v: float): float => Math.clamp(-30.0, 30.0, v) in
  let vx = limit(b.vx * keep + ax * dt) in
  let vz = limit(b.vz * keep + az * dt) in
  let moved = { x: b.x + vx * dt, z: b.z + vz * dt, vx: vx, vz: vz } in
  let col = Math.floor(moved.x) in
  let row = Math.floor(moved.z) in
  around |> List.fold((ball: Ball, side) =>
    let (dc, dr) = side in
    if letterAt(h, col + dc + 0.5, row + dr + 0.5) == "#" then knock(ball, col + dc, row + dr) else ball, moved)

// Never more than a fifth of a square at a time, so it can't jump a wall.
let steps = (h: Hole, dt: float, ball: Ball): Ball =>
  let count = Math.clamp(1.0, 12.0, Math.ceil(Math.hypot(ball.vx, ball.vz) * dt * 5.0)) in
  List.range(count) |> List.fold((b: Ball, _) => glide(h, dt / count, b), ball)

let ballOf = (m: Model): Ball => { x: m.x, z: m.z, vx: m.vx, vz: m.vz }

let putt = (m: Model): Model =>
  { m with phase: Rolling, vx: m.pullX, vz: m.pullZ, lieX: m.x, lieZ: m.z,
    strokes: m.strokes + 1.0, slow: 0.0, since: 0.0, aiming: false }

let sinks = (h: Hole, b: Ball): bool =>
  letterAt(h, b.x, b.z) == "u" && Math.hypot(b.x - h.cupX, b.z - h.cupZ) < cupSize && Math.hypot(b.vx, b.vz) < 9.0

let rolling = (h: Hole, m: Model, dt: float): Model =>
  let b = steps(h, dt, ballOf(m)) in
  let speed = Math.hypot(b.vx, b.vz) in
  let slow = if speed < 0.3 then m.slow + dt else 0.0 in
  let moved = { m with x: b.x, z: b.z, vx: b.vx, vz: b.vz, slow: slow } in
  if sinks(h, b) then
    { moved with phase: Sunk, vx: 0.0, vz: 0.0, since: 0.0, total: m.total + m.strokes }
  // Back to where it was hit from, for one more stroke.
  else if letterAt(h, b.x, b.z) == "w" then
    { moved with phase: Ready, x: m.lieX, z: m.lieZ, vx: 0.0, vz: 0.0, strokes: m.strokes + 1.0, since: 0.0 }
  else if slow > 0.25 || m.since > patience then { moved with phase: Ready, vx: 0.0, vz: 0.0, since: 0.0 }
  else moved

// In a wall or waiting on water, where only an edit can put the ball.
let stranded = (h: Hole, m: Model): bool =>
  let ground = letterAt(h, m.x, m.z) in
  match m.phase with
  | Ready => ground == "#" || ground == "w"
  | Rolling => ground == "#"
  | _ => false

let tick = (was: Model, dt: float, tts: float): Model =>
  let last = List.length(course) - 1.0 in
  let m = {
    was with
      since: was.since + dt,
      sinceTouch: was.sinceTouch + dt,
      eye: Math.lerp(was.hole, Math.min(1.0, dt * 4.0), was.eye)
  } in
  let h = holeAt(m.hole) in
  // The holes may have been drawn again since the last tick.
  if m.hole > last then tee(0.0, { m with total: 0.0 })
  else if stranded(h, m) then tee(m.hole, m)
  else
    match m.phase with
    | Ready => if m.strokes == 0.0 && not m.aiming then { m with x: h.startX, z: h.startZ } else m
    | Rolling => rolling(h, m, dt)
    | Sunk =>
      if m.since < 1.3 then m
      else if m.hole < last then tee(m.hole + 1.0, m)
      else { m with phase: Done, since: 0.0 }
    | Done => m

// Dragging

type Finger = { x: float, y: float, down: bool, up: bool }

let drag = (f: Finger, unit: float, m: Model): Model =>
  if f.down then
    match m.phase with
    | Ready => { m with aiming: true, fromX: f.x, fromY: f.y, pullX: 0.0, pullZ: 0.0 }
    | Done => if m.since > 0.5 then tee(0.0, { m with total: 0.0 }) else m
    | _ => m
  else if m.aiming then
    let dx = (m.fromX - f.x) / unit in
    let dz = (m.fromY - f.y) / unit in
    let long = Math.hypot(dx, dz) in
    // A short pull is no putt: it is how to change your mind.
    let strength = if long < 0.03 then 0.0 else Math.min(1.0, long / 0.38) * fastest * power in
    let aimed = {
      m with
        pullX: if long == 0.0 then 0.0 else dx / long * strength,
        pullZ: if long == 0.0 then 0.0 else dz / long * strength
    } in
    if not f.up then aimed
    else if strength == 0.0 then { aimed with aiming: false }
    else putt(aimed)
  else m

// Only the finger that started a drag moves it, so another one can't putt.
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
let night = Color.rgb(0.05, 0.03, 0.16)
let white = Color.rgb(0.97, 0.96, 1.0)
let ice = Color.rgb(0.82, 0.99, 1.0)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let amber = Color.rgb(0.98, 0.72, 0.36)
let pink = Color.rgb(1.0, 0.24, 0.72)

let box = (color: Color.t, x: float, y: float, z: float, w: float, h: float, d: float): Scene.t =>
  Scene.cube() |> Scene.scaleXYZ(w, h, d) |> Scene.lit(color) |> Scene.translate(Vec3.make(x, y, z))

// A flat arrow head, pointing up the screen before it is turned.
let arrow = (turn: float): Scene.t =>
  let arm = (side: float): Scene.t =>
    Scene.cube()
      |> Scene.scaleXYZ(0.12, 0.02, 0.5)
      |> Scene.emissive(cyan)
      |> Scene.rotateY(Angle.degrees(side * 45.0))
      |> Scene.translate(Vec3.make(side * 0.16, 0.0, 0.0)) in
  Scene.group([arm(1.0), arm(-1.0)]) |> Scene.rotateY(Angle.degrees(turn))

let square = (letter: string, col: float, row: float): Scene.t =>
  let x = col + 0.5 in
  let z = row + 0.5 in
  let floor = (color: Color.t, top: float): Scene.t => box(color, x, top - 0.3, z, 1.0, 0.6, 1.0) in
  let even = Math.mod(col + row, 2.0) == 0.0 in
  let grass = floor(if even then Color.rgb(0.13, 0.60, 0.52) else Color.rgb(0.11, 0.54, 0.48), 0.0) in
  let pushed = (turn: float): Scene.t =>
    Scene.group([floor(Color.rgb(0.13, 0.26, 0.58), 0.0), arrow(turn) |> Scene.translate(Vec3.make(x, 0.02, z))]) in
  match letter with
  | "#" =>
    Scene.group([
      box(Color.rgb(0.34, 0.14, 0.62), x, -0.05, z, 1.0, 1.1, 1.0),
      box(Color.rgb(0.66, 0.30, 0.88), x, 0.54, z, 1.0, 0.1, 1.0),
    ])
  | "~" => floor(Color.rgb(0.95, 0.72, 0.42), 0.01)
  | "w" => floor(Color.rgb(0.10, 0.30, 0.85), -0.22)
  | "^" => pushed(0.0)
  | "v" => pushed(180.0)
  | "<" => pushed(90.0)
  | ">" => pushed(-90.0)
  | _ => grass

// The Functor mark in boxes, as a flag.
let flag =
  let bar = (x: float, y: float, w: float, h: float): Scene.t =>
    Scene.cube() |> Scene.scaleXYZ(w, h, 0.08) |> Scene.emissive(cyan) |> Scene.translate(Vec3.make(x, y, 0.0)) in
  Scene.group([
    Scene.cylinder() |> Scene.scaleXYZ(0.07, 1.9, 0.07) |> Scene.lit(white) |> Scene.translate(Vec3.make(0.0, 0.95, 0.0)),
    bar(0.42, 1.78, 0.74, 0.2),
    bar(0.32, 1.42, 0.54, 0.2),
    bar(0.14, 1.5, 0.2, 0.76),
  ])

// Each hole is built once: only the ball and the flag move.
let picture = (rows: List<string>): Scene.t =>
  rows
    |> List.indexedMap((row, line) =>
      Text.chars(line) |> List.indexedMap((col, letter) => square(letter, col, row)) |> Scene.group)
    |> Scene.group
let pictures = holes |> List.map(picture)

// Holes lie side by side, and the view moves from one to the next.
let apart = 24.0
let place = (i: float, scene: Scene.t): Scene.t =>
  let h = holeAt(i) in
  scene |> Scene.translate(Vec3.make(i * apart - h.wide / 2.0, 0.0, 0.0 - h.tall / 2.0))

let disc = (color: Color.t, r: float, y: float, x: float, z: float): Scene.t =>
  Scene.cylinder()
    |> Scene.scaleXYZ(r * 2.0, 0.02, r * 2.0)
    |> Scene.emissive(color)
    |> Scene.translate(Vec3.make(x, y, z))

let cup = (i: float, m: Model): Scene.t =>
  let h = holeAt(i) in
  // The flag comes out for a ball that is in or nearly in.
  let near = i == m.hole && Math.hypot(m.x - h.cupX, m.z - h.cupZ) < 1.2 in
  Scene.group([
    disc(white, cupSize + 0.06, 0.01, h.cupX, h.cupZ),
    disc(ink, cupSize, 0.02, h.cupX, h.cupZ),
    if near then Scene.group([]) else flag |> Scene.translate(Vec3.make(h.cupX, 0.0, h.cupZ)),
  ])

// Where the ball would go, in dots, as far as water or the cup.
let ahead = (m: Model): Scene.t =>
  if not m.aiming || m.pullX == 0.0 && m.pullZ == 0.0 then Scene.group([])
  else
    let h = holeAt(m.hole) in
    let start = { x: m.x, z: m.z, vx: m.pullX, vz: m.pullZ } in
    let (_, dots) =
      List.range(Math.clamp(0.0, 200.0, guide)) |> List.fold((so, i) =>
        let (ball, dots) = so in
        let next = steps(h, 1.0 / 60.0, ball) in
        if letterAt(h, ball.x, ball.z) == "w" || sinks(h, ball) then so
        else (next, if Math.mod(i, 2.0) == 0.0 then [disc(white, 0.09, 0.05, next.x, next.z), ..dots] else dots),
        (start, [])) in
    Scene.group(dots)

let ball = (m: Model): Scene.t =>
  let down = if m.phase == Sunk || m.phase == Done then Math.min(1.0, m.since * 5.0) else 0.0 in
  if down >= 1.0 then Scene.group([])
  else
    Scene.sphere()
      |> Scene.scale(radius * (1.0 - down * 0.5))
      |> Scene.lit(white)
      |> Scene.translate(Vec3.make(m.x, radius - down * 0.3, m.z))

// One line of text, made smaller where the window is too narrow for it.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most, 20.0 * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.1, y * size * 0.1) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let count = (n: float, one: string): string =>
  if n == 1.0 then $"1 {one}" else $"{Text.fixed(n, 0.0)} {one}s"

let words = (m: Model): Sprite.t =>
  let number = $"Hole {Text.fixed(m.hole + 1.0, 0.0)} of {Text.fixed(List.length(course), 0.0)}" in
  let status = if m.strokes == 0.0 then number else $"{number}, {count(m.strokes, "stroke")}" in
  match m.phase with
  | Sunk =>
    line(m, amber, 1.2, 8.6, if m.strokes == 1.0 then "Hole in one!" else $"In with {Text.fixed(m.strokes, 0.0)}")
  | Done =>
    Sprite.group([
      line(m, white, 1.2, 8.6, $"All {count(List.length(course), "hole")}, {count(m.total, "stroke")}"),
      line(m, ice, 0.75, -8.8, "Tap to play again"),
    ])
  | _ =>
    let begun = m.hole > 0.0 || m.strokes > 0.0 || m.aiming in
    Sprite.group([
      line(m, white, 0.9, 8.8, status),
      if begun then Sprite.blank() else line(m, ice, 0.75, -8.8, "Drag back and let go"),
    ])

let draw = (m: Model, tts: float): Frame.t =>
  let h = holeAt(m.hole) in
  // Far enough back for the whole hole and the words above and below it.
  let back = Math.max(h.tall + 2.2, (h.wide + 0.8) / m.aspect) / 2.0 / 0.364 in
  let middle = m.eye * apart in
  let camera =
    Camera3D.lookAt(
      Vec3.make(middle, back * 0.92, back * 0.40),
      Vec3.make(middle, 0.0, 0.1))
      |> Camera3D.clip(0.1, 400.0) in
  let near = List.range(List.length(course)) |> List.filter((i) => Math.abs(i - m.eye) < 1.6) in
  Frame.createLit(
    camera,
    Scene.group([
      near
        |> List.map((i) =>
          place(i, Scene.group([
            pictures |> List.nth(i) |> Option.defaultValue(Scene.group([])),
            cup(i, m),
          ])))
        |> Scene.group,
      place(m.hole, Scene.group([ahead(m), ball(m)])),
    ]),
    [
      Light.ambient(Color.rgb(0.52, 0.48, 0.60)),
      Light.directional(Vec3.make(-0.5, -1.0, -0.35), Color.rgb(1.0, 0.96, 0.92), 0.75) |> Light.castShadows,
    ])
    |> Frame.withClearColor(night)
    |> Frame.with2D(Camera2D.create(20.0 * m.aspect, 20.0), words(m))

let invariant = (m: Model): bool =>
  m.hole >= 0.0 && m.strokes >= 0.0 && m.total >= 0.0 && (m.phase != Rolling || m.strokes > 0.0)

// A small course of its own, so that the tests hold however the real one changes.
let yard = survey(["######", "#o  u#", "#^  w#", "######"])
let dt60 = 1.0 / 60.0
let from = (x: float, z: float, vx: float, vz: float): Model =>
  { init with phase: Rolling, strokes: 1.0, x: x, z: z, vx: vx, vz: vz, lieX: 1.5, lieZ: 1.5 }
let rest = (m: Model): Model =>
  Loop.until((n: Model) => n.phase != Rolling, (n: Model) => rolling(yard, { n with since: n.since + dt60 }, dt60), m)
let at = (x: float, y: float): Finger => { x: x, y: y, down: false, up: false }
let pull = (x: float, y: float): Model =>
  init |> drag({ at(0.0, 0.0) with down: true }, 100.0) |> drag({ at(x, y) with up: true }, 100.0)

expect invariant(init)
expect yard.wide == 6.0 && yard.tall == 4.0 && yard.startX == 1.5 && yard.cupX == 4.5
// However hard it is hit, it stays inside the walls and comes to rest.
expect [5.0, 17.0, 29.0] |> List.all((v) =>
  let m = rest(from(2.5, 1.5, 0.0 - v, v * 0.7)) in
  m.phase != Rolling && letterAt(yard, m.x, m.z) != "#")
// Slow enough, it drops into the cup; too fast, it runs over.
expect rolling(yard, from(4.5, 1.5, 1.0, 0.0), dt60).phase == Sunk
expect roll > 10.0 || rolling(yard, from(4.5, 1.5, 12.0, 0.0), dt60).phase == Rolling
// Water costs a stroke and sends it back.
expect (
  let m = rolling(yard, from(4.5, 2.5, 0.0, 0.0), dt60) in
  m.phase == Ready && m.x == 1.5 && m.strokes == 2.0
)
// An arrow pushes the way it points.
expect push <= 0.0 || glide(yard, dt60, { x: 1.5, z: 2.5, vx: 0.0, vz: 0.0 }).vz < 0.0
// Pulling back putts forward, and a short pull doesn't putt.
expect power <= 0.0 || (pull(0.0, 20.0).phase == Rolling && pull(0.0, 20.0).vz < 0.0)
expect pull(0.0, 1.0).phase == Ready && pull(0.0, 1.0).strokes == 0.0
// A second finger doesn't take over the first one's drag.
expect (
  let at = (id: float, y: float) => { id: id, x: 0.0, y: y } in
  let one = init |> touched({ touches: [at(7.0, 0.0)], pressed: [at(7.0, 0.0)], released: [] }, 100.0) in
  let two = one |> touched({ touches: [at(7.0, 20.0), at(8.0, 90.0)], pressed: [at(8.0, 90.0)], released: [] }, 100.0) in
  let up = two |> touched({ touches: [at(7.0, 20.0)], pressed: [], released: [at(8.0, 90.0)] }, 100.0) in
  two.fromY == 0.0 && up.aiming && up.phase == Ready
)
// A hole drawn again: the ball waits where it now starts, and is put back if a
// wall or water is now under it. Without the hole, the course starts over.
expect (
  let m = tick({ init with x: init.x + 0.5 }, dt60, 0.0) in
  m.x == init.x || m.phase != Ready
)
expect stranded(yard, { init with x: 4.5, z: 2.5 }) && stranded(yard, { init with x: 0.5, z: 0.5 })
expect not stranded(yard, { init with x: 1.5, z: 1.5 })
expect tick({ init with hole: List.length(course), total: 12.0 }, dt60, 0.0).total == 0.0
