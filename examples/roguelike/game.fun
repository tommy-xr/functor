// Neon depths: every foe shows where it hits next. Don't be there.
let hearts = 4.0
let crowd = 1.0
let rubble = 0.2

type Cell = { x: float, y: float }

// A guard hits beside itself, a brute all round, slowly. An archer shoots along
// a row or a column, and a bomber throws at where you stand.
type Kind =
  | Guard
  | Archer
  | Bomber
  | Brute

// `aim` is what it hits next, and `was` where it came from. After a shot an
// archer or a bomber rests a turn; a brute rests every other one.
type Foe = { id: float, kind: Kind, at: Cell, was: Cell, aim: List<Cell>, hp: float, rest: bool }

type Boon =
  | Heart
  | Reach
  | Spin
  | Shield
  | Drain

type Phase =
  | Playing
  | Choosing
  | Fallen

// `cuts` and `blasts` are what was hit this turn, and `since` is how long ago that was.
type Model = {
  phase: Phase,
  depth: float,
  best: float,
  seed: Random.Seed,
  walls: List<Cell>,
  exit: Cell,
  at: Cell,
  was: Cell,
  foes: List<Foe>,
  hp: float,
  most: float,
  guarded: bool,
  boons: List<Boon>,
  offer: List<Boon>,
  pick: float,
  kills: float,
  cleared: bool,
  cuts: List<Cell>,
  blasts: List<Cell>,
  hurt: bool,
  // Whether it just tried to walk into a foe.
  bumped: bool,
  turn: float,
  since: float,
  sinceTouch: float,
  aspect: float,
}

let columns = 7.0
let rows = 9.0
let start: Cell = { x: 3.0, y: 0.0 }
let cells: List<Cell> =
  List.range(columns * rows) |> List.map((i) => { x: Math.mod(i, columns), y: Math.floor(i / columns) })

let has = (list: List<Cell>, c: Cell): bool => list |> List.any((d) => d == c)
let inside = (c: Cell): bool => c.x >= 0.0 && c.x < columns && c.y >= 0.0 && c.y < rows
let far = (a: Cell, b: Cell): float => Math.abs(a.x - b.x) + Math.abs(a.y - b.y)
let touching = (a: Cell, b: Cell): bool => Math.abs(a.x - b.x) <= 1.0 && Math.abs(a.y - b.y) <= 1.0
let plus = (c: Cell, x: float, y: float): Cell => { x: c.x + x, y: c.y + y }
let beside = (c: Cell): List<Cell> => [plus(c, 1.0, 0.0), plus(c, -1.0, 0.0), plus(c, 0.0, 1.0), plus(c, 0.0, -1.0)]
let around = (c: Cell): List<Cell> => cells |> List.filter((d) => touching(c, d) && d != c)
let owns = (b: Boon, m: Model): bool => m.boons |> List.any((c) => c == b)

// Floors

let roll = (seed: Random.Seed, n: float): float =>
  let (value, _) = Random.step(Random.fork(n, seed)) in
  value
let pickIn = (most: float, value: float): float => Math.min(most - 1.0, Math.floor(value * most))

// There is always a way up: each row has one stretch without walls, joined to the next.
let onTheWay = (seed: Random.Seed, c: Cell): bool =>
  let turnAt = (y: float): float => if y < 0.0 then start.x else pickIn(columns, roll(seed, y)) in
  let a = turnAt(c.y - 1.0) in
  let b = turnAt(c.y) in
  c.x >= Math.min(a, b) && c.x <= Math.max(a, b)

let kindOf = (depth: float, value: float): Kind =>
  if depth >= 5.0 && value > 0.86 then Brute
  else if depth >= 3.0 && value > 0.62 then Bomber
  else if depth >= 2.0 && value > 0.34 then Archer
  else Guard

let enter = (depth: float, m: Model): Model =>
  let (_, seed) = Random.step(m.seed) in
  let exit = { x: pickIn(columns, roll(seed, rows - 1.0)), y: rows - 1.0 } in
  let walls =
    cells |> List.filter((c) => not onTheWay(seed, c) && roll(seed, 100.0 + c.x + c.y * columns) < rubble) in
  let foes =
    cells
      |> List.filter((c) => c.y >= 3.0 && c != exit && not has(walls, c))
      |> List.sortBy((c) => roll(seed, 200.0 + c.x + c.y * columns))
      |> List.take(Math.clamp(1.0, 9.0, Math.floor((1.5 + depth * 0.75) * crowd)))
      |> List.indexedMap((i, c) =>
        let kind = kindOf(depth, roll(seed, 300.0 + i)) in
        { id: i, kind: kind, at: c, was: c, aim: [], hp: if kind == Brute then 2.0 else 1.0, rest: false }) in
  {
    m with
      phase: Playing, depth: depth, best: Math.max(depth, m.best), seed: seed, walls: walls, exit: exit,
      at: start, was: start, foes: foes, guarded: owns(Shield, m), cleared: false, cuts: [], blasts: [],
      hurt: false, bumped: false, turn: 0.0, since: 0.0
  }

let begin = (m: Model): Model => enter(1.0, { m with hp: hearts, most: hearts, boons: [], kills: 0.0 })
let init: Model = begin({
  phase: Playing, depth: 1.0, best: 0.0, seed: Random.seed(4.0), walls: [], exit: start, at: start, was: start,
  foes: [], hp: hearts, most: hearts, guarded: false, boons: [], offer: [], pick: 0.0, kills: 0.0, cleared: false,
  cuts: [], blasts: [], hurt: false, bumped: false, turn: 0.0, since: 0.0, sinceTouch: 10.0, aspect: 1.6,
})

// What the foes do

// From `from`, the cells an arrow crosses to hit `to` and beyond; none if a wall is in the way.
let shot = (walls: List<Cell>, from: Cell, to: Cell): List<Cell> =>
  if from == to || (from.x != to.x && from.y != to.y) then []
  else
    let dx = Math.sign(to.x - from.x) in
    let dy = Math.sign(to.y - from.y) in
    let (_, line) =
      List.range(rows) |> List.fold((so, i) =>
        let (going, line) = so in
        let c = plus(from, dx * (i + 1.0), dy * (i + 1.0)) in
        if going && inside(c) && not has(walls, c) then (true, [c, ..line]) else (false, line),
        (true, [])) in
    if has(line, to) then line else []

let think = (m: Model, foes: List<Foe>, f: Foe): Foe =>
  let free = (c: Cell): bool =>
    c == f.at || (inside(c) && not has(m.walls, c) && c != m.at && c != m.exit && not (foes |> List.any((g) => g.at == c))) in
  // The neighbouring cell it likes most, or where it is.
  let best = (score: (Cell) => float): Cell =>
    [f.at, ..beside(f.at)] |> List.filter(free) |> List.minBy(score) |> Option.defaultValue(f.at) in
  let near = (c: Cell): float => far(c, m.at) in
  match f.kind with
  | Guard =>
    let to = if near(f.at) <= 1.0 then f.at else best(near) in
    { f with at: to, aim: beside(to) |> List.filter(inside) }
  | Brute =>
    let to = if f.rest || near(f.at) <= 1.0 then f.at else best(near) in
    { f with at: to, aim: around(to), rest: not f.rest }
  | Archer =>
    let to = best((c) =>
      Math.abs(near(c) - 4.0) + (if List.isEmpty(shot(m.walls, c, m.at)) then 6.0 else 0.0)) in
    let aim = if f.rest then [] else shot(m.walls, to, m.at) in
    { f with at: to, aim: aim, rest: not List.isEmpty(aim) }
  | Bomber =>
    if not f.rest && near(f.at) <= 5.0 then
      { f with aim: [m.at, ..beside(m.at)] |> List.filter((c) => inside(c) && not has(m.walls, c)), rest: true }
    else { f with at: best((c) => Math.abs(near(c) - 4.0)), aim: [], rest: false }

let foesMove = (m: Model): Model =>
  let ids = m.foes |> List.map((f) => f.id) in
  let set = m.foes |> List.map((f) => { f with was: f.at }) in
  { m with foes: ids |> List.fold((foes, id) =>
      foes |> List.map((f) => if f.id == id then think(m, foes, f) else f), set) }

// A turn

// An arrow or a bomb hits whoever is there. Guards and brutes know their friends.
let strays = (f: Foe): bool => f.kind == Archer || f.kind == Bomber

let wound = (hit: (Foe) => bool, foes: List<Foe>): List<Foe> =>
  foes |> List.map((f) => if hit(f) then { f with hp: f.hp - 1.0 } else f)
let alive = (foes: List<Foe>): List<Foe> => foes |> List.filter((f) => f.hp > 0.0)

let offers = (m: Model): List<Boon> =>
  let others =
    [Reach, Spin, Shield, Drain]
      |> List.filter((b) => not owns(b, m))
      |> List.indexedMap((i, b) => (roll(m.seed, 400.0 + i), b))
      |> List.sortBy((pair) => let (value, _) = pair in value)
      |> List.map((pair) => let (_, b) = pair in b)
      |> List.take(2.0) in
  [Heart, ..others]

let act = (dx: float, dy: float, m: Model): Model =>
  let to = plus(m.at, dx, dy) in
  let waits = dx == 0.0 && dy == 0.0 in
  let bumped = m.foes |> List.any((f) => f.at == to) in
  if not waits && (bumped || not inside(to) || has(m.walls, to)) then { m with bumped: bumped }
  else if to == m.exit then
    { m with phase: Choosing, was: m.at, at: to, since: 0.0, offer: offers(m), pick: 0.0, cuts: [], blasts: [], hurt: false, bumped: false }
  else
    // Run at a foe to stab it, or slide past one to cut it.
    let ahead = plus(to, dx, dy) in
    let struck = (f: Foe): bool =>
      if waits then owns(Spin, m) && touching(f.at, to)
      else (touching(f.at, m.at) && touching(f.at, to)) || f.at == ahead
        || (owns(Reach, m) && f.at == plus(ahead, dx, dy) && not has(m.walls, ahead)) in
    let left = alive(wound(struck, m.foes)) in
    let hurt = left |> List.any((f) => has(f.aim, to)) in
    let caught = (g: Foe): bool => left |> List.any((f) => strays(f) && f.id != g.id && has(f.aim, g.at)) in
    let after = alive(wound(caught, left)) in
    let kills = List.length(m.foes) - List.length(after) in
    let cleared = List.isEmpty(after) in
    let drained =
      if owns(Drain, m) then Math.floor((m.kills + kills) / 4.0) - Math.floor(m.kills / 4.0) else 0.0 in
    let healed = drained + (if cleared && not m.cleared then 1.0 else 0.0) in
    let lost = if hurt && not m.guarded then 1.0 else 0.0 in
    let hp = if m.hp <= lost then 0.0 else Math.min(m.most, m.hp - lost + healed) in
    foesMove({
      m with
        phase: if hp <= 0.0 then Fallen else Playing,
        was: m.at, at: to, foes: after, hp: hp, kills: m.kills + kills, cleared: cleared,
        guarded: m.guarded && not hurt, hurt: hurt, bumped: false,
        cuts: m.foes |> List.filter(struck) |> List.map((f) => f.at),
        blasts: left |> List.concatMap((f) => if strays(f) || has(f.aim, to) then f.aim else []),
        turn: m.turn + 1.0, since: 0.0
    })

let take = (m: Model): Model =>
  match List.nth(m.pick, m.offer) with
  | Option.None => m
  | Option.Some(b) =>
    let more = if b == Heart then { m with most: m.most + 1.0, hp: Math.min(m.most + 1.0, m.hp + 2.0) } else m in
    enter(m.depth + 1.0, { more with boons: [b, ..m.boons] })

let tick = (m: Model, dt: float, tts: float): Model =>
  { m with since: m.since + dt, sinceTouch: m.sinceTouch + dt }

// The window, with room for the board, a line above it and one below.
let tallOf = (m: Model): float => Math.max(12.8, 7.6 / m.aspect)
let boardY = -0.25
let placeOf = (x: float, y: float): Input.point2 =>
  { x: x - (columns - 1.0) / 2.0, y: y - (rows - 1.0) / 2.0 + boardY }
let cardY = (i: float): float => 1.7 - i * 2.1

// Where it was pressed, in the picture: towards there, or on the F to wait.
let press = (x: float, y: float, m: Model): Model =>
  match m.phase with
  | Fallen => if m.since > 0.8 then begin(m) else m
  | Choosing =>
    (match m.offer |> List.indexedMap((i, _) => i) |> List.find((i) => Math.abs(y - cardY(i)) < 0.95) with
    | Option.Some(i) => if m.since > 0.4 then take({ m with pick: i }) else m
    | Option.None => m)
  | Playing =>
    let me = placeOf(m.at.x, m.at.y) in
    let dx = x - me.x in
    let dy = y - me.y in
    if Math.abs(dx) < 0.5 && Math.abs(dy) < 0.5 then act(0.0, 0.0, m)
    else if Math.abs(dx) > Math.abs(dy) then act(Math.sign(dx), 0.0, m)
    else act(0.0, Math.sign(dy), m)

let keyed = (keys: List<Key.t>, m: Model): Model =>
  let on = (a: Key.t, b: Key.t): bool => keys |> List.any((k) => k == a || k == b) in
  let steer = (up: Model, down: Model, left: Model, right: Model, go: Model): Model =>
    if on(Key.Up, Key.W) then up
    else if on(Key.Down, Key.S) then down
    else if on(Key.Left, Key.A) then left
    else if on(Key.Right, Key.D) then right
    else if on(Key.Space, Key.Enter) then go
    else m in
  match m.phase with
  | Playing => steer(act(0.0, 1.0, m), act(0.0, -1.0, m), act(-1.0, 0.0, m), act(1.0, 0.0, m), act(0.0, 0.0, m))
  | Choosing =>
    let to = (by: float): Model =>
      { m with pick: Math.clamp(0.0, List.length(m.offer) - 1.0, m.pick + by) } in
    steer(to(-1.0), to(1.0), m, m, take(m))
  | Fallen => steer(m, m, m, m, if m.since > 0.8 then begin(m) else m)

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let wide = mouse.surfaceWidth in
  let tall = mouse.surfaceHeight in
  if not (wide > 0.0 && tall > 0.0) then keyed(snapshot.pressedKeys, m)
  else
    let seen = keyed(snapshot.pressedKeys, { m with aspect: wide / tall }) in
    let unit = tallOf(seen) / tall in
    let at = (x: float, y: float, n: Model): Model => press((x - wide / 2.0) * unit, (tall / 2.0 - y) * unit, n) in
    let byMouse = if mouse.pressed.left then at(mouse.x, mouse.y, seen) else seen in
    match snapshot.touch with
    | Option.None => byMouse
    | Option.Some(touch) =>
      (match List.head(touch.pressed) with
      | Option.Some(t) => at(t.x, t.y, { seen with sinceTouch: 0.0 })
      // Browsers follow a touch with a click. Only the touch counts.
      | Option.None => if m.sinceTouch < 0.6 then seen else byMouse)

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.72)
let red = Color.rgb(1.0, 0.27, 0.30)
let violet = Color.rgb(0.60, 0.46, 1.0)
let dim = Color.rgb(0.62, 0.60, 0.80)

let ease = (from: float, long: float, t: float): float =>
  let p = Math.clamp(0.0, 1.0, (t - from) / long) in
  p * p * (3.0 - 2.0 * p)
let between = (a: Cell, b: Cell, p: float): Input.point2 =>
  placeOf(a.x + (b.x - a.x) * p, a.y + (b.y - a.y) * p)
let on = (c: Cell, s: Sprite.t): Sprite.t => let p = placeOf(c.x, c.y) in s |> Sprite.move(p.x, p.y)

let tile = (c: Cell): Sprite.t =>
  let odd = Math.mod(c.x + c.y, 2.0) == 1.0 in
  Sprite.group([
    Sprite.square(Color.rgb(0.06, 0.03, 0.16), 0.94) |> Sprite.moveY(-0.10),
    Sprite.square(if odd then Color.rgb(0.15, 0.09, 0.32) else Color.rgb(0.17, 0.11, 0.36), 0.94),
  ])
    |> on(c)
let ground = cells |> List.map(tile) |> Sprite.group

let block = Sprite.group([
  Sprite.rectangle(Color.rgb(0.20, 0.13, 0.46), 0.94, 1.04) |> Sprite.moveY(0.02),
  Sprite.rectangle(Color.rgb(0.40, 0.29, 0.78), 0.94, 0.72) |> Sprite.moveY(0.30),
  Sprite.rectangle(Color.rgb(0.52, 0.42, 0.92), 0.94, 0.07) |> Sprite.moveY(0.63),
])

let stairs = (tts: float): Sprite.t =>
  Sprite.group([
    Sprite.square(cyan, 0.94) |> Sprite.opacity(0.28 + 0.12 * Math.sin(tts * 3.0)),
    Sprite.group([0.0, 1.0, 2.0] |> List.map((i) =>
      Sprite.rectangle(cyan, 0.70 - i * 0.18, 0.13) |> Sprite.opacity(1.0 - i * 0.25) |> Sprite.moveY(i * 0.21 - 0.24))),
  ])

// The Functor mark, as convex pieces, 100 units tall and centred.
let mark: List<List<Input.point2>> = [
  [{ x: -24.0, y: 25.4 }, { x: 0.8, y: 50.0 }, { x: 1.2, y: 31.6 }, { x: -24.0, y: 6.4 }],
  [{ x: 0.8, y: 50.0 }, { x: 29.6, y: 50.0 }, { x: 11.4, y: 31.6 }, { x: 1.2, y: 31.6 }],
  [{ x: -24.0, y: 2.3 }, { x: -6.5, y: 19.5 }, { x: -6.5, y: -36.5 }, { x: -24.0, y: -50.0 }],
  [{ x: -3.3, y: 12.5 }, { x: 23.3, y: 12.5 }, { x: 8.7, y: -2.1 }, { x: -3.3, y: -2.1 }],
]
let markIn = (color: Color.t): Sprite.t =>
  mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group

let hero = (m: Model): Sprite.t =>
  let p = ease(0.0, 0.12, m.since) in
  let at = between(m.was, m.at, p) in
  let hop = Math.sin(p * Math.pi) * 0.18 in
  let color = if m.hurt && m.since > 0.12 && m.since < 0.34 then white else cyan in
  Sprite.group([
    Sprite.circle(ink, 0.34) |> Sprite.scaleXY(1.0, 0.36) |> Sprite.opacity(0.5) |> Sprite.moveY(-0.36),
    if m.guarded then Sprite.circle(ice, 0.56) |> Sprite.opacity(0.22) |> Sprite.moveY(0.12) else Sprite.blank(),
    Sprite.group([markIn(ink) |> Sprite.move(7.0, -6.0), markIn(color)])
      |> Sprite.scale(0.0098)
      |> Sprite.moveY(0.12 + hop),
  ])
    |> Sprite.move(at.x, at.y)

let eyes = (look: float): Sprite.t =>
  Sprite.group([-0.13, 0.13] |> List.map((x) =>
    Sprite.group([Sprite.circle(white, 0.10), Sprite.circle(ink, 0.05) |> Sprite.moveX(look * 0.04)]) |> Sprite.moveX(x)))

let point = (x: float, y: float): Input.point2 => { x: x, y: y }
let points = (list: List<(float, float)>): List<Input.point2> =>
  list |> List.map((p) => let (x, y) = p in point(x, y))

let body = (kind: Kind): Sprite.t =>
  match kind with
  // A shield.
  | Guard =>
    let shape = points([(-0.34, 0.34), (0.34, 0.34), (0.34, -0.06), (0.0, -0.40), (-0.34, -0.06)]) in
    Sprite.group([Sprite.polygon(Color.rgb(0.62, 0.08, 0.44), shape) |> Sprite.moveY(-0.07), Sprite.polygon(pink, shape)])
  // A bow, drawn.
  | Archer =>
    let shape = points([(0.0, 0.42), (0.36, -0.30), (0.0, -0.16), (-0.36, -0.30)]) in
    let half = (side: float): Sprite.t => Sprite.polygon(amber, points([(0.0, 0.44), (side * 0.38, -0.32), (0.0, -0.18)])) in
    Sprite.group([half(-1.0), half(1.0), Sprite.line(white, 0.05, { x: -0.44, y: -0.36 }, { x: 0.44, y: -0.36 })])
  // A bomb with a fuse.
  | Bomber =>
    Sprite.group([
      Sprite.line(dim, 0.08, { x: 0.12, y: 0.26 }, { x: 0.28, y: 0.48 }),
      Sprite.circle(amber, 0.09) |> Sprite.move(0.30, 0.50),
      Sprite.circle(Color.rgb(0.34, 0.22, 0.74), 0.36) |> Sprite.moveY(-0.06),
      Sprite.circle(violet, 0.36),
    ])
  // Horns.
  | Brute =>
    let horn = (side: float): Sprite.t => Sprite.polygon(white, points([(side * 0.16, 0.30), (side * 0.44, 0.62), (side * 0.42, 0.24)])) in
    Sprite.group([
      horn(-1.0), horn(1.0),
      Sprite.rectangle(Color.rgb(0.58, 0.08, 0.16), 0.90, 0.74) |> Sprite.moveY(-0.10),
      Sprite.rectangle(red, 0.90, 0.70),
    ])

let foe = (m: Model, f: Foe): Sprite.t =>
  let at = between(f.was, f.at, ease(0.16, 0.14, m.since)) in
  let breath = 1.0 + 0.03 * Math.sin(m.since * 4.0 + f.id * 2.0) in
  Sprite.group([
    Sprite.circle(ink, 0.36) |> Sprite.scaleXY(1.0, 0.36) |> Sprite.opacity(0.5) |> Sprite.moveY(-0.36),
    Sprite.group([body(f.kind), eyes(Math.sign(m.at.x - f.at.x)) |> Sprite.moveY(0.06)])
      |> Sprite.scaleXY(1.0, breath)
      // Hurt, but standing.
      |> Sprite.opacity(if f.kind == Brute && f.hp < 2.0 then 0.72 else 1.0)
      |> Sprite.moveY(0.10),
  ])
    |> Sprite.move(at.x, at.y)

// The tiles that get hit next. Two foes on one tile are no worse than one.
let danger = (m: Model): Sprite.t =>
  let glow = ease(0.18, 0.12, m.since) * (0.62 + 0.10 * Math.sin(m.since * 5.0)) in
  cells
    |> List.filter((c) => not has(m.walls, c) && (m.foes |> List.any((f) => has(f.aim, c))))
    |> List.map((c) => Sprite.square(red, 0.86) |> Sprite.opacity(glow) |> on(c))
    |> Sprite.group

let cut = (m: Model, c: Cell): Sprite.t =>
  let t = Math.clamp(0.0, 1.0, (m.since - 0.05) / 0.35) in
  let bits = List.range(9.0) |> List.map((k) =>
    let a = k * 0.7 + c.x in
    Sprite.square(if Math.mod(k, 2.0) == 0.0 then ice else pink, 0.15 * (1.0 - t))
      |> Sprite.move(Math.cos(a) * t * 0.9, Math.sin(a) * t * 0.9 + 0.1)) in
  Sprite.group([
    Sprite.line(white, 0.16 * (1.0 - t), { x: -0.7, y: -0.5 }, { x: 0.7, y: 0.6 }),
    ..bits
  ])
    |> on(c)

let blast = (m: Model, c: Cell): Sprite.t =>
  let t = Math.clamp(0.0, 1.0, (m.since - 0.12) / 0.22) in
  if t == 0.0 then Sprite.square(red, 0.86) |> Sprite.opacity(0.6) |> on(c)
  else Sprite.square(amber, 0.94) |> Sprite.opacity(0.9 * (1.0 - t)) |> on(c)

let text = (color: Color.t, size: float, x: float, y: float, words: string): Sprite.t =>
  Sprite.text(color, size, words) |> Sprite.nearest |> Sprite.move(x, y)

let heart = (full: bool): Sprite.t =>
  let color = if full then pink else Color.rgb(0.26, 0.16, 0.42) in
  Sprite.group([
    Sprite.circle(color, 0.15) |> Sprite.move(-0.125, 0.07),
    Sprite.circle(color, 0.15) |> Sprite.move(0.125, 0.07),
    Sprite.polygon(color, points([(-0.262, 0.01), (0.262, 0.01), (0.0, -0.29)])),
  ])

let whole = (n: float): string => Text.fixed(n, 0.0)

let top = (m: Model): Sprite.t =>
  let y = rows / 2.0 + boardY + 0.75 in
  let words = $"Depth {whole(m.depth)}" in
  Sprite.group([
    text(white, 0.52, Sprite.measure(0.52, words).width / 2.0 - 3.45, y, words),
    Sprite.group(List.range(m.most) |> List.map((i) => heart(i < m.hp) |> Sprite.move(3.2 - i * Math.min(0.62, 3.1 / m.most), y))),
  ])

// The first floors say how to play, in lines short enough for a phone.
let hint = (m: Model): List<string> =>
  if m.bumped then ["Too close to stab.", "Slide past it"]
  else if m.hurt && m.depth <= 3.0 then ["Red tiles hit.", "End your turn off them"]
  else if m.cleared then ["Floor clear:", "a heart back"]
  else if m.depth == 1.0 then
    if m.kills == 0.0 && m.turn < 4.0 then ["Red tiles", "get hit next turn"]
    else if m.kills == 0.0 then ["Run at a foe,", "or slide past it"]
    else ["Take the stairs,", "or clear the floor"]
  else if m.depth == 2.0 && m.turn < 6.0 then ["Arrows and bombs", "hit foes too"]
  else []

let nameOf = (b: Boon): string =>
  match b with
  | Heart => "Heart"
  | Reach => "Long blade"
  | Spin => "Spin"
  | Shield => "Shield"
  | Drain => "Drain"
let what = (b: Boon): string =>
  match b with
  | Heart => "One more, and heal 2"
  | Reach => "Stab two tiles ahead"
  | Spin => "Wait to cut all round"
  | Shield => "Stops one hit a floor"
  | Drain => "Every 4 foes, a heart"

let cards = (m: Model): Sprite.t =>
  Sprite.group([
    text(white, 0.54, 0.0, 3.8, $"Depth {whole(m.depth)} done"),
    text(ice, 0.40, 0.0, 3.05, "Take one"),
    Sprite.group(m.offer |> List.indexedMap((i, b) =>
      Sprite.group([
        Sprite.rectangle(if i == m.pick then cyan else Color.rgb(0.36, 0.26, 0.66), 6.7, 1.84),
        Sprite.rectangle(Color.rgb(0.10, 0.06, 0.24), 6.56, 1.70),
        text(cyan, 0.52, 0.0, 0.34, nameOf(b)),
        text(white, 0.28, 0.0, -0.38, what(b)),
      ])
        |> Sprite.moveY(cardY(i)))),
  ])

let fallen = (m: Model): Sprite.t =>
  let foes = if m.kills == 1.0 then "1 foe" else $"{whole(m.kills)} foes" in
  Sprite.group([
    text(pink, 0.86, 0.0, 1.5, "You fell"),
    text(white, 0.46, 0.0, 0.4, $"Depth {whole(m.depth)}, {foes}"),
    text(dim, 0.40, 0.0, -0.4, $"Deepest: {whole(m.best)}"),
    text(ice, 0.42, 0.0, -1.6, "Tap to try again"),
  ])

let draw = (m: Model, tts: float): Frame.t =>
  let tall = tallOf(m) in
  let wide = tall * m.aspect in
  // Back to front.
  let row = (y: float): Sprite.t =>
    Sprite.group([
      Sprite.group(m.walls |> List.filter((c) => c.y == y) |> List.map((c) => block |> on(c))),
      Sprite.group(m.foes |> List.filter((f) => f.at.y == y) |> List.map((f) => foe(m, f))),
      if m.at.y == y && m.phase != Fallen then hero(m) else Sprite.blank(),
    ]) in
  let shake = if m.hurt && m.since < 0.4 then Math.sin(m.since * 90.0) * 0.10 * (1.0 - m.since / 0.4) else 0.0 in
  let over =
    match m.phase with
    | Playing => Sprite.blank()
    | Choosing => cards(m)
    | Fallen => fallen(m) in
  Frame.create2D(Camera2D.create(wide, tall), Sprite.group([
    Sprite.rectangle(ink, wide, tall),
    Sprite.group([
      ground,
      stairs(tts) |> on(m.exit),
      danger(m),
      if m.since < 0.34 then m.blasts |> List.map((c) => blast(m, c)) |> Sprite.group else Sprite.blank(),
      Sprite.group(List.range(rows) |> List.map((i) => row(rows - 1.0 - i))),
      if m.since < 0.4 then m.cuts |> List.map((c) => cut(m, c)) |> Sprite.group else Sprite.blank(),
    ])
      |> Sprite.moveX(shake),
    top(m),
    hint(m)
      |> List.indexedMap((i, line) => text(ice, 0.36, 0.0, boardY - rows / 2.0 - 0.55 - i * 0.55, line))
      |> Sprite.group,
    if m.phase == Playing then Sprite.blank()
    else Sprite.rectangle(ink, wide, tall) |> Sprite.opacity(0.84 * ease(0.1, 0.3, m.since)),
    over,
  ]))

// Tests: a floor of their own, so that they hold however the numbers change.
let foeAt = (kind: Kind, x: float, y: float, aim: List<Cell>): Foe =>
  { id: x * 10.0 + y, kind: kind, at: { x: x, y: y }, was: { x: x, y: y }, aim: aim, hp: if kind == Brute then 2.0 else 1.0, rest: false }
let yard = (foes: List<Foe>): Model =>
  { init with walls: [], exit: { x: 6.0, y: 8.0 }, at: { x: 3.0, y: 3.0 }, foes: foes, hp: 3.0, most: 3.0, boons: [], kills: 0.0 }
let left = (m: Model): float => List.length(m.foes)
// Running at a foe kills it, and so does passing it. Walking up to its side doesn't.
expect left(act(0.0, 1.0, yard([foeAt(Guard, 3.0, 5.0, [])]))) == 0.0
expect left(act(0.0, 1.0, yard([foeAt(Guard, 4.0, 4.0, [])]))) == 0.0
expect left(act(0.0, 1.0, yard([foeAt(Guard, 4.0, 5.0, [])]))) == 1.0
// A foe or an edge in the way costs no turn.
expect act(0.0, 1.0, yard([foeAt(Guard, 3.0, 4.0, [])])).turn == init.turn
expect act(0.0, -1.0, init).turn == 0.0
// A marked tile hurts who ends a turn there, and nobody else.
expect act(0.0, 1.0, yard([foeAt(Archer, 0.0, 4.0, [{ x: 3.0, y: 4.0 }])])).hp == 2.0
expect act(1.0, 0.0, yard([foeAt(Archer, 0.0, 4.0, [{ x: 3.0, y: 4.0 }])])).hp == 3.0
// An arrow kills a foe in its way; a guard doesn't hurt another.
expect left(act(0.0, -1.0, yard([foeAt(Archer, 0.0, 7.0, [{ x: 2.0, y: 7.0 }]), foeAt(Guard, 2.0, 7.0, [])]))) == 1.0
expect left(act(0.0, -1.0, yard([foeAt(Guard, 1.0, 7.0, [{ x: 2.0, y: 7.0 }]), foeAt(Guard, 2.0, 7.0, [])]))) == 2.0
// A brute takes two.
expect left(act(0.0, 1.0, yard([foeAt(Brute, 3.0, 5.0, [])]))) == 1.0
// Arrows stop at a wall.
expect List.isEmpty(shot([{ x: 2.0, y: 0.0 }], { x: 0.0, y: 0.0 }, { x: 4.0, y: 0.0 }))
expect List.length(shot([], { x: 0.0, y: 0.0 }, { x: 4.0, y: 0.0 })) == 6.0
// Losing the last heart ends the game, and the stairs lead on.
expect act(0.0, 1.0, { yard([foeAt(Archer, 0.0, 4.0, [{ x: 3.0, y: 4.0 }])]) with hp: 1.0 }).phase == Fallen
expect act(1.0, 0.0, { yard([]) with at: { x: 5.0, y: 8.0 } }).phase == Choosing
expect take(act(1.0, 0.0, { yard([]) with at: { x: 5.0, y: 8.0 } })).depth == init.depth + 1.0
// Every floor has a way from the start to the stairs, and room for its foes.
let walk = (m: Model): List<Cell> =>
  List.range(columns * rows) |> List.fold((seen, _) =>
    List.append(cells |> List.filter((c) => not has(m.walls, c) && not has(seen, c) && (beside(c) |> List.any((d) => has(seen, d)))), seen),
    [start])
expect List.range(12.0) |> List.all((i) =>
  let m = enter(i + 1.0, { init with seed: Random.seed(i) }) in
  has(walk(m), m.exit) && (m.foes |> List.all((f) => not has(m.walls, f.at) && f.at != m.exit)))
