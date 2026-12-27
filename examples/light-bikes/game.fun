// Light bikes: tap beside your bike, or use the arrow keys, to turn.
// Change a number and the game follows as you type.
let speed = 9.0
let size = 24.0
let rivals = 2.0
let tail = 14.0
let grow = 4.0

type Turn =
  | Straight
  | Left
  | Right

// How a rival thinks, once for every square. `ahead`, `left` and `right` are how
// many squares are free that way, and `whim` is a new number from 0 to 1.
let think = (ahead: float, left: float, right: float, whim: float): Turn =>
  // Now and then it isn't looking.
  if whim < 0.1 then Straight
  else if ahead > 0.0 && whim < 0.93 then Straight
  else if left > right && left > ahead then Left
  else if right > ahead then Right
  else Straight

// `squares` are the ones behind the bike, the newest first, and the bike is
// riding into the first. `way` is 0 up the screen, 1 right, 2 down, 3 left.
type Square = { x: float, z: float }
type Bike = {
  squares: List<Square>,
  way: float,
  // What sparks have added to its tail.
  grown: float,
  // How long ago it crashed.
  crashed: Option.t<float>,
}

type Phase =
  | Demo
  | Riding
  | Lost

// The first bike is yours.
type Model = {
  phase: Phase,
  bikes: List<Bike>,
  spark: Square,
  // Turns waiting for the next squares.
  turns: List<float>,
  score: float,
  best: float,
  step: float,
  part: float,
  since: float,
  sinceTouch: float,
  aspect: float,
}

let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value
// The arena is this many squares from side to side.
let across = Math.clamp(8.0, 60.0, Math.floor(size))
let along = (s: Square, way: float): Square =>
  if way == 0.0 then { s with z: s.z - 1.0 }
  else if way == 1.0 then { s with x: s.x + 1.0 }
  else if way == 2.0 then { s with z: s.z + 1.0 }
  else { s with x: s.x - 1.0 }
let keyOf = (s: Square): float => s.x * 1000.0 + s.z

// The first number from `n` on that gives something `good`, of twelve.
let pick = (make: (float) => 'a, good: ('a) => bool, n: float): Option.t<'a> =>
  List.range(12.0) |> List.map((k) => make(n + k * 0.37)) |> List.find(good)
let anySquare = (n: float): Square =>
  { x: Math.floor(noise(n * 3.7) * across), z: Math.floor(noise(n * 5.3 + 9.0) * across) }

let bikeAt = (from: Square, way: float): Bike =>
  { squares: [along(from, way), from], way: way, grown: 0.0, crashed: Option.None }

let lengthOf = (b: Bike): float => Math.clamp(1.0, across * across, Math.floor(tail + b.grown))
// The squares of its wall. It is pulling the last one in as it rides.
let solid = (b: Bike): List<Square> => b.squares |> List.take(lengthOf(b) + 1.0)

// Every square a bike can't enter.
let walls = (bikes: List<Bike>): Map<float, bool> =>
  bikes
    |> List.filter((b) => b.crashed == Option.None)
    |> List.concatMap(solid)
    |> List.map((s) => (keyOf(s), true))
    |> Map.fromList
let blocked = (taken: Map<float, bool>, s: Square): bool =>
  s.x < 0.0 || s.z < 0.0 || s.x >= across || s.z >= across || Map.member(keyOf(s), taken)
// How many squares are free that way, up to 12.
type Look = { at: Square, free: float }
let free = (taken: Map<float, bool>, from: Square, way: float): float =>
  let far = Loop.until(
    (l: Look) => l.free >= 12.0 || blocked(taken, l.at),
    (l: Look) => { at: along(l.at, way), free: l.free + 1.0 },
    { at: along(from, way), free: 0.0 }) in
  far.free

// A bike somewhere with room to ride, well away from `me`. With no such place it
// tries again later.
let arrive = (taken: Map<float, bool>, me: Square, n: float): Bike =>
  let away = Math.min(9.0, across * 0.4) in
  pick(
    (k) => bikeAt(anySquare(k), Math.floor(noise(k * 7.1) * 4.0)),
    (b) => b.squares |> List.all((s) =>
      not blocked(taken, s) && free(taken, s, b.way) >= 4.0 && Math.hypot(s.x - me.x, s.z - me.z) >= away),
    n) |> Option.defaultValue({ squares: [], way: 0.0, grown: 0.0, crashed: Option.Some(0.0) })

// Never right beside the edge, where it would be a trap.
let sparkAt = (taken: Map<float, bool>, n: float): Square =>
  let inside = (v: float): bool => v >= 2.0 && v < across - 2.0 in
  pick(anySquare, (s) => inside(s.x) && inside(s.z) && not blocked(taken, s), n) |> Option.defaultValue(anySquare(n))

let init: Model = {
  phase: Demo,
  bikes: [bikeAt({ x: Math.floor(across / 2.0), z: Math.floor(across * 0.75) }, 0.0)],
  spark: sparkAt(Map.empty(), 1.0), turns: [], score: 0.0, best: 0.0,
  step: 0.0, part: 0.0, since: 0.0, sinceTouch: 10.0, aspect: 1.6,
}

let start = (m: Model): Model =>
  // Going on from `step` makes the rivals and sparks different every time.
  { init with phase: Riding, best: m.best, step: m.step, aspect: m.aspect, sinceTouch: m.sinceTouch }

let turned = (way: float, turn: Turn): float =>
  match turn with
  | Straight => way
  | Left => Math.mod(way + 3.0, 4.0)
  | Right => Math.mod(way + 1.0, 4.0)

// Whether riding into `next` is a crash, where `all` is what every bike rides into.
let crash = (taken: Map<float, bool>, all: List<Square>, next: Square): bool =>
  blocked(taken, next) || (all |> List.filter((s) => s == next) |> List.length) > 1.0

type Move = { bike: Bike, next: Square }

let ride = (m: Model): Model =>
  let taken = walls(m.bikes) in
  let step = m.step + 1.0 in
  let moves = m.bikes |> List.indexedMap((i, b) =>
    let here = b.squares |> List.head |> Option.defaultValue({ x: 0.0, z: 0.0 }) in
    let look = (turn: Turn): float => free(taken, here, turned(b.way, turn)) in
    let way =
      if i == 0.0 && m.phase == Riding then m.turns |> List.head |> Option.defaultValue(b.way)
      else turned(b.way, think(look(Straight), look(Left), look(Right), noise(step * 1.7 + i * 31.0))) in
    { bike: { b with way: way }, next: along(here, way) }) in
  let alive = moves |> List.filter((v) => v.bike.crashed == Option.None) in
  let all = alive |> List.map((v) => v.next) in
  let hit = (v: Move): bool => v.bike.crashed == Option.None && crash(taken, all, v.next) in
  let moved = moves |> List.map((v) =>
    if hit(v) then { v.bike with squares: solid(v.bike), crashed: Option.Some(0.0) }
    else if v.bike.crashed != Option.None then v.bike
    else {
      v.bike with
        grown: v.bike.grown + (if v.next == m.spark then Math.max(0.0, grow) else 0.0),
        squares: [v.next, ..solid(v.bike)]
    }) in
  let me = moves |> List.head |> Option.map((v) => v.next) |> Option.defaultValue(m.spark) in
  // Whether the bike in a place is gone, and another can come.
  let empty = (b: Bike, i: float): bool =>
    (i > 0.0 || m.phase == Demo) && (b.crashed |> Option.defaultValue(0.0)) > 1.5 in
  let bikes = List.range(1.0 + Math.clamp(0.0, 7.0, Math.floor(rivals))) |> List.fold((made: List<Bike>, i) =>
    let next = moved |> List.nth(i) |> Option.filter((b) => not empty(b, i))
      |> Option.defaultWith(() => arrive(walls(made |> List.append(moved)), me, step + i * 0.53)) in
    made |> List.append([next]), []) in
  let mine = moves |> List.take(1.0) |> List.any(hit) in
  let theirs = moves |> List.drop(1.0) |> List.filter(hit) |> List.length in
  let got = not mine && me == m.spark in
  let next = {
    m with
      bikes: bikes,
      step: step,
      turns: m.turns |> List.drop(1.0),
      spark: if List.any((s) => s == m.spark, all) || blocked(Map.empty(), m.spark) then sparkAt(walls(bikes), step) else m.spark
  } in
  match m.phase with
  | Riding =>
    if mine then { next with phase: Lost, since: 0.0, turns: [] }
    else
      let score = m.score + theirs + (if got then 1.0 else 0.0) in
      { next with score: score, best: Math.max(m.best, score) }
  | _ => next

let tick = (was: Model, dt: float, tts: float): Model =>
  let aged = was.bikes |> List.map((b) => { b with crashed: b.crashed |> Option.map((ago) => ago + dt) }) in
  let m = { was with bikes: aged, since: was.since + dt, sinceTouch: was.sinceTouch + dt } in
  if m.phase == Lost then m
  else
    Loop.until(
      (n: Model) => n.part < 1.0 || n.phase == Lost,
      (n: Model) => ride({ n with part: n.part - 1.0 }),
      { m with part: m.part + Math.clamp(0.0, 60.0, speed) * dt })

// The camera, and what is under a point of the window.

let place = (x: float, y: float, z: float): Vec3.t =>
  Vec3.make(x - across / 2.0 + 0.5, y, z - across / 2.0 + 0.5)
// Looks down at the arena, from further away in a narrow window.
let camera = (aspect: float): Camera3D.t =>
  let far = (across + 2.0) * Math.max(1.3, 1.42 / aspect) in
  Camera3D.lookAt(Vec3.make(0.0, far * 0.90, far * 0.44), Vec3.make(0.0, 0.0, 0.0))
    |> Camera3D.clip(1.0, 1000.0)

// Where a bike is between its two newest squares.
let between = (a: Square, b: Square, part: float): Square =>
  { x: a.x + (b.x - a.x) * part, z: a.z + (b.z - a.z) * part }
let spot = (b: Bike, part: float): Square =>
  match b.squares with
  | [to, from, .._] => between(from, to, if b.crashed == Option.None then part else 1.0)
  | _ => { x: 0.0, z: 0.0 }

let myWay = (m: Model): float =>
  m.turns |> List.last |> Option.defaultWith(() =>
    m.bikes |> List.head |> Option.map((b) => b.way) |> Option.defaultValue(0.0))

// Only a turn to the side counts: a bike can't go back into its own wall.
let ask = (m: Model, way: float): Model =>
  if Math.mod(way - myWay(m), 2.0) == 0.0 || List.length(m.turns) >= 3.0 then m
  else { m with turns: m.turns |> List.append([way]) }

let press = (m: Model, way: (Model) => float): Model =>
  match m.phase with
  | Demo => start(m)
  | Riding => ask(m, way(m))
  // A moment to see the score before a tap starts over.
  | Lost => if m.since < 0.5 then m else start(m)

// The turn that leads towards a point of the window.
let towards = (mouse: Input.mouse, m: Model): float =>
  match camera(m.aspect) |> Camera3D.toWorldRay(mouse) with
  | Option.None => myWay(m)
  | Option.Some(ray) =>
    let down = 0.0 - Vec3.y(ray.origin) / Vec3.y(ray.direction) in
    let ground = Vec3.add(ray.origin, ray.direction |> Vec3.scale(down)) in
    let me = m.bikes |> List.head |> Option.map((b) => spot(b, m.part)) |> Option.defaultValue({ x: 0.0, z: 0.0 }) in
    let bike = place(me.x, 0.0, me.z) in
    if Math.mod(myWay(m), 2.0) == 0.0 then
      (if Vec3.x(ground) > Vec3.x(bike) then 1.0 else 3.0)
    else if Vec3.z(ground) > Vec3.z(bike) then 2.0
    else 0.0

let keyWay = (k: Key.t): Option.t<float> =>
  match k with
  | Key.Up => Option.Some(0.0)
  | Key.W => Option.Some(0.0)
  | Key.Right => Option.Some(1.0)
  | Key.D => Option.Some(1.0)
  | Key.Down => Option.Some(2.0)
  | Key.S => Option.Some(2.0)
  | Key.Left => Option.Some(3.0)
  | Key.A => Option.Some(3.0)
  | _ => Option.None

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let (tap, touching) =
    match snapshot.touch with
    | Option.Some(touch) =>
      (touch.pressed |> List.head |> Option.map((t) => { mouse with x: t.x, y: t.y }),
       not (List.isEmpty(touch.pressed) && List.isEmpty(touch.touches) && List.isEmpty(touch.released)))
    | Option.None => (Option.None, false) in
  // Browsers follow a tap with a click. Only the tap counts.
  let clicked = mouse.pressed.left && not touching && m.sinceTouch > 0.6 in
  let seen = {
    m with
      aspect:
        if mouse.surfaceWidth > 0.0 && mouse.surfaceHeight > 0.0 then mouse.surfaceWidth / mouse.surfaceHeight
        else m.aspect,
      sinceTouch: if touching then 0.0 else m.sinceTouch
  } in
  let pointed =
    match tap with
    | Option.Some(at) => press(seen, towards(at))
    | Option.None => if clicked then press(seen, towards(mouse)) else seen in
  snapshot.pressedKeys |> List.fold((n: Model, k) =>
    match keyWay(k) with
    | Option.Some(way) => press(n, (_) => way)
    | Option.None => if k == Key.Space && n.phase != Riding then press(n, myWay) else n, pointed)

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let violet = Color.rgb(0.40, 0.28, 0.80)

// Yours first.
type Paint = { bright: Color.t, wall: Color.t, glow: Color.t }
let paint = (r: float, g: float, b: float): Paint => {
  bright: Color.rgb(0.55 + r * 0.45, 0.55 + g * 0.45, 0.55 + b * 0.45),
  wall: Color.rgb(r * 0.8, g * 0.8, b * 0.8),
  glow: Color.rgb(r * 0.13, g * 0.13, b * 0.13),
}
let paints = [
  paint(0.20, 0.90, 1.0), paint(1.0, 0.20, 0.68), paint(1.0, 0.52, 0.16), paint(0.55, 0.38, 1.0),
]
// Rivals share the others.
let paintNumber = (i: float): float =>
  if i == 0.0 then 0.0 else 1.0 + Math.mod(i - 1.0, List.length(paints) - 1.0)
let paintOf = (i: float): Paint =>
  paints |> List.nth(paintNumber(i)) |> Option.defaultValue(paint(1.0, 1.0, 1.0))

// The straight stretches of a trail, from the bike back.
type Run = { from: Square, to: Square }
let runs = (b: Bike, part: float): List<Run> =>
  let full = List.length(b.squares) >= lengthOf(b) + 2.0 in
  let back = b.squares |> List.reverse in
  let last =
    match back with
    | [end, before, .._] =>
      [if full && b.crashed == Option.None then between(end, before, part) else end, before]
    | _ => [] in
  let points =
    [spot(b, part), ..b.squares |> List.drop(1.0) |> List.take(Math.max(0.0, List.length(b.squares) - 2.0))]
      |> List.append(last |> List.take(1.0)) in
  points |> List.fold((made: List<Run>, p) =>
    match made with
    | [] => [{ from: p, to: p }]
    | [run, ..rest] =>
      if (run.from.x == p.x && run.to.x == p.x) || (run.from.z == p.z && run.to.z == p.z) then
        [{ run with to: p }, ..rest]
      else [{ from: run.to, to: p }, ..made], [])

// A box over a stretch, or a flat strip where `tall` is 0.
let box = (run: Run, y: float, wide: float, tall: float, color: Color.t): Instance.t =>
  Instance.trs(
    place((run.from.x + run.to.x) / 2.0, y, (run.from.z + run.to.z) / 2.0),
    0deg,
    Math.abs(run.to.x - run.from.x) + wide, tall, Math.abs(run.to.z - run.from.z) + wide)
    |> Instance.tint(color)

// How much of a crashed bike's wall still stands.
let standing = (b: Bike): float =>
  match b.crashed with
  | Option.None => 1.0
  | Option.Some(ago) => Math.max(0.0, 1.0 - ago * 2.5)

let floorOf = (n: float): Scene.t =>
  let edge = n / 2.0 in
  let bar = (x: float, z: float, wide: float, deep: float, tall: float): Instance.t =>
    Instance.trs(Vec3.make(x, tall / 2.0, z), 0deg, wide, tall, deep) in
  let lines = List.range(n - 1.0) |> List.concatMap((k) =>
    let at = k + 1.0 - edge in
    [bar(at, 0.0, 0.04, n, 0.02), bar(0.0, at, n, 0.04, 0.02)]) in
  Scene.group([
    Scene.plane() |> Scene.color(Color.rgb(0.045, 0.03, 0.11)) |> Scene.scaleXYZ(n, 1.0, n),
    Scene.cube() |> Scene.emissive(Color.rgb(0.13, 0.09, 0.27)) |> Scene.instanced(lines),
    Scene.cube() |> Scene.emissive(violet) |> Scene.instanced([
      bar(0.0, 0.0 - edge - 0.1, n + 0.4, 0.2, 0.7), bar(0.0, edge + 0.1, n + 0.4, 0.2, 0.7),
      bar(0.0 - edge - 0.1, 0.0, 0.2, n, 0.7), bar(edge + 0.1, 0.0, 0.2, n, 0.7),
    ]),
  ])

// Built facing up the screen, larger than its square so it shows.
let bikeIn = (look: Paint): Scene.t =>
  let part = (color: Color.t, wide: float, tall: float, long: float, y: float, z: float): Scene.t =>
    Scene.cube() |> Scene.emissive(color) |> Scene.scaleXYZ(wide, tall, long) |> Scene.translate(Vec3.make(0.0, y, z)) in
  let wheel = (z: float): Scene.t =>
    Scene.cylinder() |> Scene.emissive(look.bright) |> Scene.scaleXYZ(0.8, 0.5, 0.8)
      |> Scene.rotateZ(90deg) |> Scene.translate(Vec3.make(0.0, 0.4, z)) in
  Scene.group([
    wheel(-0.85), wheel(0.55),
    part(ink, 0.84, 0.3, 1.5, 0.75, -0.15),
    part(look.wall, 0.56, 0.2, 1.7, 0.95, -0.15),
    part(ink, 0.34, 0.1, 0.7, 1.08, 0.05),
    part(white, 0.6, 0.2, 0.14, 0.85, -1.02),
  ])
let bikesIn = paints |> List.map(bikeIn)

let bike = (b: Bike, i: float, part: float): Scene.t =>
  let at = spot(b, part) in
  match b.crashed with
  | Option.None =>
    bikesIn |> List.nth(paintNumber(i)) |> Option.defaultValue(Scene.group([]))
      |> Scene.rotateY(Angle.degrees(b.way * -90.0))
      |> Scene.translate(place(at.x, 0.0, at.z))
  | Option.Some(ago) =>
    // Bits of it fly off and shrink.
    if ago > 0.8 || List.isEmpty(b.squares) then Scene.group([])
    else
      Scene.cube() |> Scene.emissive((paintOf(i)).bright) |> Scene.instanced(List.range(14.0) |> List.map((k) =>
        let way = noise(k * 3.1) * 2.0 * Math.pi in
        let out = ago * (2.0 + 5.0 * noise(k * 7.7)) in
        Instance.at(place(at.x + Math.cos(way) * out, 0.4 + ago * 3.0 * noise(k * 1.3), at.z + Math.sin(way) * out))
          |> Instance.scale(0.34 * (1.0 - ago / 0.8))))

let spark = (m: Model): Scene.t =>
  Scene.group([
    Scene.cube() |> Scene.emissive(ice) |> Scene.scale(0.55) |> Scene.rotateX(45deg) |> Scene.rotateZ(35deg)
      |> Scene.translate(place(m.spark.x, 0.6, m.spark.z)),
    Scene.plane() |> Scene.additive(Color.rgb(0.16, 0.22, 0.24)) |> Scene.scaleXYZ(1.7, 1.0, 1.7) |> Scene.rotateY(45deg)
      |> Scene.translate(place(m.spark.x, 0.04, m.spark.z)),
  ])

let arena = floorOf(across)

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over a wall.
let height = 20.0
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
  let score = line(m, white, 1.8, 8.4, Text.fixed(m.score, 0.0)) in
  match m.phase with
  | Demo => Sprite.group([line(m, white, 1.5, 8.4, "Light bikes"), line(m, ice, 0.75, -9.0, "Tap to ride")])
  | Riding => score
  | Lost =>
    Sprite.group([
      score,
      line(m, amber, 0.85, 6.6, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.5 then line(m, ice, 0.75, -9.0, "Tap to try again") else Sprite.blank(),
    ])

let draw = (m: Model, tts: float): Frame.t =>
  let trails = m.bikes |> List.indexedMap((i, b) => (paintOf(i), standing(b), runs(b, m.part))) in
  let blocks = trails |> List.concatMap((trail) =>
    let (look, up, made) = trail in
    if up <= 0.0 then []
    else made |> List.concatMap((run) => [
      box(run, 0.36 * up, 0.22, 0.72 * up, look.wall),
      box(run, 0.74 * up, 0.26, 0.10, look.bright),
    ])) in
  let glows = trails |> List.concatMap((trail) =>
    let (look, up, made) = trail in
    if up <= 0.0 then [] else made |> List.concatMap((run) => [box(run, 0.03, 0.9, 1.0, look.glow), box(run, 0.04, 1.7, 1.0, look.glow)])) in
  let scene = Scene.group([
    arena,
    Scene.plane() |> Scene.additive(Color.rgb(1.0, 1.0, 1.0)) |> Scene.instanced(glows),
    Scene.cube() |> Scene.emissive(Color.rgb(1.0, 1.0, 1.0)) |> Scene.instanced(blocks),
    m.bikes |> List.indexedMap((i, b) => bike(b, i, m.part)) |> Scene.group,
    spark(m),
  ]) in
  Frame.create(camera(m.aspect), scene)
    |> Frame.withClearColor(ink)
    |> Frame.with2D(Camera2D.create(height * m.aspect, height), words(m))

let invariant = (m: Model): bool =>
  m.best >= m.score && m.part < 1.0 && List.length(m.turns) <= 3.0

let dt60 = 1.0 / 60.0
let run = (m: Model, seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((n, _) => tick(n, dt60, 0.0), m)
let lone = (from: Square, way: float): Model => { start(init) with bikes: [bikeAt(from, way)], spark: { x: 0.0, z: 0.0 } }

expect invariant(init)
// A tap starts the ride; the demo's score doesn't count.
expect press(init, myWay).phase == Riding
// Only turns to the side are kept, each from the one before.
expect ask(lone({ x: 4.0, z: 4.0 }, 0.0), 2.0).turns == []
expect ask(ask(lone({ x: 4.0, z: 4.0 }, 0.0), 1.0), 2.0).turns == [1.0, 2.0]
// One square on, and round the corner.
expect (
  let m = ride(ask(lone({ x: 4.0, z: 4.0 }, 0.0), 1.0)) in
  (m.bikes |> List.head |> Option.map((b) => b.squares |> List.take(2.0))) == Option.Some([{ x: 5.0, z: 3.0 }, { x: 4.0, z: 3.0 }])
)
// The edge ends the ride.
expect ride(lone({ x: 4.0, z: 1.0 }, 0.0)).phase == Lost
// So does a rival's wall, and a rival that crashes scores.
expect (
  let mine = bikeAt({ x: 4.0, z: 5.0 }, 0.0) in
  let across = { bikeAt({ x: 6.0, z: 3.0 }, 3.0) with squares: [{ x: 3.0, z: 3.0 }, { x: 4.0, z: 3.0 }] } in
  ride({ start(init) with bikes: [mine, across] }).phase == Lost
)
expect (
  let boxed = { bikeAt({ x: 0.0, z: 0.0 }, 0.0) with squares: [{ x: 0.0, z: 0.0 }, { x: 1.0, z: 0.0 }, { x: 0.0, z: 1.0 }] } in
  let m = ride({ lone({ x: 4.0, z: 5.0 }, 0.0) with bikes: [bikeAt({ x: 4.0, z: 5.0 }, 0.0), boxed], spark: { x: 7.0, z: 7.0 } }) in
  m.phase == Riding && m.score == 1.0
)
// Two bikes that ride into the same square both crash.
expect (
  let there = { x: 4.0, z: 4.0 } in
  crash(Map.empty(), [there, there], there) && not crash(Map.empty(), [there], there)
)
// It can follow right behind the end of its own wall.
expect (
  let b = bikeAt({ x: 1.0, z: 1.0 }, 1.0) in
  let long = lengthOf(b) in
  let squares = List.range(long + 2.0) |> List.map((k) => { x: k, z: 5.0 }) in
  let last = { x: long + 1.0, z: 5.0 } in
  let taken = walls([{ b with squares: squares }]) in
  not Map.member(keyOf(last), taken) && Map.member(keyOf({ last with x: long }), taken)
)
// A spark scores, makes the wall longer and moves.
expect (
  let m = ride({ lone({ x: 4.0, z: 5.0 }, 0.0) with spark: { x: 4.0, z: 3.0 } }) in
  m.score == 1.0 && m.spark != { x: 4.0, z: 3.0 }
    && (m.bikes |> List.take(1.0) |> List.all((b) => b.grown == Math.max(0.0, grow)))
)
// A tap turns towards that side. The click a browser adds after it does nothing.
expect (
  let none = { left: false, right: false, middle: false } in
  let mouse = { x: 159.0, y: 50.0, surfaceWidth: 160.0, surfaceHeight: 100.0, buttons: none, pressed: none, released: none } in
  let see = (click: bool, taps: List<Input.touchPoint>): Input.snapshot => {
    heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None,
    mouse: { mouse with pressed: { none with left: click } },
    touch: Option.Some({ touches: [], pressed: taps, released: [] }),
  } in
  let tapped = sampledInput(start(init), see(false, [{ id: 1.0, x: 159.0, y: 50.0 }])) in
  tapped.turns == [1.0] && sampledInput(tapped, see(true, [])).turns == [1.0]
)
// Left alone, the demo keeps playing.
expect (
  let m = run(init, 5.0) in
  m.phase == Demo && invariant(m)
)
// Rivals arrive clear of you and of each other, and none has your colour.
expect List.range(200.0) |> List.all((k) =>
  let m = ride(start({ init with step: k * 3.0 })) in
  let me = m.bikes |> List.head |> Option.map((b) => spot(b, 1.0)) |> Option.defaultValue(m.spark) in
  (m.bikes |> List.concatMap(solid) |> List.length) == Map.size(walls(m.bikes))
    && (m.bikes |> List.drop(1.0) |> List.concatMap(solid) |> List.all((s) => Math.hypot(s.x - me.x, s.z - me.z) > Math.min(6.0, across * 0.2))))
expect List.range(7.0) |> List.all((k) => paintNumber(k + 1.0) != 0.0)
