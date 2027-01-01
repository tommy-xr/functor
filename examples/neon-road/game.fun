// Neon road: steer, and jump over what's missing. The road never ends.
// Change a number or redraw a piece and the road follows as you type.
let speed = 9.0
let faster = 0.12
let leap = 5.0
let lift = 1.6
let springs = 2.0

// The road is made of these, in a new order every time. You drive up them, from
// the last line to the first: = road, # a block, ^ a spring, * a spark, and a
// space is a hole.
let pieces = [
  [
    "=====",
    "     ",
    "     ",
    "==*==",
  ],
  [
    "=====",
    "##*##",
    "=====",
    "=====",
    "=====",
    "*####",
    "=====",
  ],
  [
    "=====",
    "== ==",
    "=   =",
    "*   *",
    "=   =",
    "== ==",
  ],
  [
    "=====",
    "     ",
    "     ",
    "   =*",
    "   ==",
    "   ==",
    "     ",
    "     ",
    "==   ",
    "*=   ",
    "==   ",
    "     ",
    "     ",
  ],
  [
    "=====",
    "     ",
    "     ",
    " ### ",
    " ### ",
    " ### ",
    "     ",
    "==*==",
  ],
  [
    "==*==",
    "     ",
    "     ",
    "     ",
    "     ",
    "     ",
    "     ",
    "  ^  ",
    "=====",
  ],
  [
    "  =  ",
    "  *  ",
    "  =  ",
    "  *  ",
    "  =  ",
  ],
]

type Tile =
  | Hole
  | Road
  | Block
  | Spring
  | Spark

type Phase =
  | Demo
  | Riding
  | Lost

// What steers: held keys from -1 to 1, or a place across the road to go to.
type Steer =
  | Turn(way: float)
  | To(x: float)
// The finger that steers, where it counts from, for how long, and whether it did
// more than tap.
type Thumb = { id: float, x: float, y: float, from: float, held: float, moved: bool }

// `at` counts squares along the road and `x` squares from its middle. `y` is in
// blocks, and `vy` how much it grows in a square.
type Model = {
  phase: Phase,
  // Which road it is.
  road: float,
  at: float,
  x: float,
  y: float,
  vy: float,
  // Squares since it last touched the road, and seconds since a jump was asked for.
  air: float,
  asked: float,
  steer: Steer,
  lean: float,
  thumb: Option.t<Thumb>,
  // The sparks taken lately, and how many in all.
  got: List<float>,
  sparks: float,
  score: float,
  best: float,
  crashed: bool,
  time: float,
  since: float,
  sinceTouch: float,
  aspect: float,
}

let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value

// The road

let tileOf = (letter: string): Tile =>
  match letter with
  | " " => Hole
  | "#" => Block
  // A spring with no strength is road.
  | "^" => if springs > 0.0 then Spring else Road
  | "*" => Spark
  | _ => Road
// The nearest line first, up to 60 lines of 15.
let laid = pieces |> List.map((piece: List<string>) =>
  piece |> List.reverse |> List.take(60.0) |> List.map((line) => line |> Text.chars |> List.take(15.0) |> List.map(tileOf)))
let most = (sizes: List<float>): float => sizes |> List.maximum |> Option.defaultValue(0.0)
let wide = laid |> List.map((piece) => piece |> List.map(List.length) |> most) |> most |> Math.max(3.0)
// Every piece gets as much road as the longest, and some to land on. It grows by
// eight, so most edits don't move the road.
let long = Math.ceil(((laid |> List.map(List.length) |> most) + 3.0) / 8.0) * 8.0
let plain = List.range(wide) |> List.map((_) => Road)

// The lines of the piece in a place. The road starts plain. Every piece draws a
// number and the highest wins, so a new last piece only changes the places it takes.
let pieceAt = (road: float, place: float): List<List<Tile>> =>
  if place < 1.0 then []
  else
    let (_, _, best) = laid |> List.fold((won, piece) =>
      let (n, high, kept) = won in
      let drawn = noise(road * 91.0 + place * 7.3 + n * 1013.7) in
      if drawn > high then (n + 1.0, drawn, piece) else (n + 1.0, high, kept), (0.0, -1.0, [])) in
    best
let lineIn = (piece: List<List<Tile>>, n: float): List<Tile> =>
  piece |> List.nth(n) |> Option.defaultValue(plain)
let lineAt = (road: float, row: float): List<Tile> =>
  let place = Math.floor(row / long) in
  lineIn(pieceAt(road, place), row - place * long)
let tileIn = (line: List<Tile>, lane: float): Tile =>
  if lane < 0.0 then Hole else line |> List.nth(lane) |> Option.defaultValue(Hole)
// Where the middle of a lane is, and the lane something is over.
let across = (lane: float): float => lane - (wide - 1.0) / 2.0
let laneOf = (x: float): float => Math.floor(x + wide / 2.0)

// How far below everything a hole is.
let gone = -1000.0
let top = (tile: Tile): float =>
  match tile with
  | Hole => gone
  | Block => 1.0
  | _ => 0.0

// How wide the board is on each side of its middle, and how much of a ledge it
// slides up on.
let half = 0.24
let ledge = 0.3
let under = (line: List<Tile>, x: float): List<Tile> =>
  [tileIn(line, laneOf(x - half)), tileIn(line, laneOf(x + half))]
let highest = (tiles: List<Tile>): float =>
  tiles |> List.fold((high, tile) => Math.max(high, top(tile)), gone)

// Driving. Everything is counted in squares, so what can be jumped at one speed
// can be jumped at any.

let reach = Math.clamp(0.5, 100.0, leap)
let height = Math.clamp(0.1, 40.0, lift)
let pull = 8.0 * height / (reach * reach)
let push = 4.0 * height / reach
let bounce = push * Math.sqrt(Math.clamp(0.0, 30.0, springs))
// How many squares to the side in one ahead.
let nimble = 0.75
// It never quite stops, so it can always steer and fall.
let quick = (m: Model): float => Math.clamp(1.0, 60.0, speed + (if m.phase == Riding then faster * m.time else 0.0))

let edge = wide / 2.0 + 1.0
let wanted = (m: Model, d: float): float =>
  let to =
    match m.steer with
    | Turn(way) => m.x + way * nimble * d
    | To(x) => m.x + Math.clamp(0.0 - nimble * d, nimble * d, x - m.x) in
  Math.clamp(0.0 - edge, edge, to)

let keyOf = (row: float, lane: float): float => row * 100.0 + lane

// `d` squares on.
let step = (m: Model, d: float): Model =>
  let row = Math.floor(m.at) in
  let line = lineAt(m.road, row) in
  // The side of a block only stops it sideways.
  let aside = wanted(m, d) in
  let x = if highest(under(line, aside)) > m.y + ledge && highest(under(line, m.x)) <= m.y + ledge then m.x else aside in
  let at = m.at + d in
  let next = if Math.floor(at) == row then line else lineAt(m.road, Math.floor(at)) in
  let tiles = under(next, x) in
  let floor = highest(tiles) in
  if floor > m.y + ledge && m.y > 0.0 - ledge then { m with crashed: true }
  else
    // However long a leap is, off the road it drops.
    let down = if m.y <= 0.0 && m.vy <= 0.0 then Math.max(pull, 0.4) else pull in
    // A leap just edited can't carry it higher than one begun now.
    let from = Math.min(Math.max(push, bounce), m.vy) in
    let y = m.y + from * d - down * d * d / 2.0 in
    let vy = from - down * d in
    let moved = { m with at: at, x: x } in
    if y > floor || m.y < 0.0 - ledge then
      // A little late is still in time.
      if m.asked < 0.15 && m.air < 0.7 && m.vy <= 0.0 && m.y > 0.0 - ledge then { moved with vy: push, air: 1.0, asked: 10.0 }
      else { moved with y: y, vy: vy, air: m.air + d }
    else if List.any((t) => t == Spring, tiles) then
      { moved with y: floor, vy: if m.asked < 0.15 then Math.max(push, bounce) else bounce, air: 1.0, asked: 10.0 }
    else if m.asked < 0.15 then { moved with y: floor, vy: push, air: 1.0, asked: 10.0 }
    else
      let lane = laneOf(x) in
      let key = keyOf(Math.floor(at), lane) in
      if tileIn(next, lane) == Spark && not List.any((k) => k == key, m.got) then
        { moved with y: floor, vy: 0.0, air: 0.0, got: [key, ..List.take(7.0, m.got)], sparks: m.sparks + 1.0 }
      else { moved with y: floor, vy: 0.0, air: 0.0 }

let over = (m: Model): bool => m.crashed || m.y < -9.0
let drive = (m: Model, far: float): Model =>
  let steps = Math.ceil(far / 0.12) in
  if steps < 1.0 then m
  else
    let (_, end) = Loop.until(
      (s) => let (n, now) = s in n <= 0.0 || over(now),
      (s) => let (n, now) = s in (n - 1.0, step(now, far / steps)),
      (steps, m)) in
    end

// The demo's driver.

// How far it gets on the road heading for `lane`, up to 9 squares. A block needs
// a square to jump up.
let survives = (m: Model, lane: float, jump: bool): float =>
  let set = { m with steer: To(across(lane)), asked: if jump then 0.0 else 10.0 } in
  let (_, end) = Loop.until(
    (s) => let (n, now) = s in n <= 0.0 || now.crashed || now.y < 0.0 - ledge,
    (s) => let (n, now) = s in (n - 1.0, step(now, 0.25)),
    (36.0, set)) in
  end.at - m.at - (if end.crashed then 1.0 else end.air)
let steered = (m: Model): Model =>
  if m.air > 0.0 then m
  else
    let mine = Math.clamp(0.0, wide - 1.0, match m.steer with | To(x) => laneOf(x) | _ => laneOf(m.x)) in
    let ahead = survives(m, mine, false) in
    if ahead > 3.0 then m
    else
      let jump = ahead < 0.9 in
      let choices = List.range(wide) |> List.map((lane) => (lane, survives(m, lane, jump) - Math.abs(lane - mine) * 0.1)) in
      let (lane, far) = choices |> List.fold((a, b) =>
        let (_, best) = a in
        let (_, now) = b in
        if now > best then b else a, (mine, ahead + 0.3)) in
      { m with steer: To(across(lane)), asked: if jump && far > ahead + 0.3 then 0.0 else m.asked }

let init: Model = {
  phase: Demo, road: 1.0,
  at: 2.0, x: 0.0, y: 0.0, vy: 0.0, air: 0.0, asked: 10.0, steer: To(0.0), lean: 0.0, thumb: Option.None,
  got: [], sparks: 0.0, score: 0.0, best: 0.0, crashed: false,
  time: 0.0, since: 0.0, sinceTouch: 10.0, aspect: 1.6,
}

let fresh = (m: Model, phase: Phase): Model =>
  { init with phase: phase, road: m.road + 1.0, best: m.best, aspect: m.aspect, sinceTouch: m.sinceTouch }

let tick = (was: Model, dt: float, tts: float): Model =>
  let m = {
    was with
      time: was.time + dt, since: was.since + dt, sinceTouch: was.sinceTouch + dt, asked: was.asked + dt,
      thumb: was.thumb |> Option.map((t) => { t with held: t.held + dt })
  } in
  let far = quick(m) * dt in
  match m.phase with
  | Lost => if m.crashed || m.y < -9.0 then m else drive(m, far)
  | _ =>
    let set = if m.phase == Demo then steered(m) else m in
    let on = drive(set, far) in
    // How hard it is turning, smoothed.
    let side = if far > 0.0 then (on.x - m.x) / (nimble * far) else 0.0 in
    let now = {
      on with
        lean: m.lean + (side - m.lean) * Math.min(1.0, dt * 10.0),
        // Squares driven, and ten for a spark. It stops counting when the ride ends.
        score: Math.floor(on.at - 2.0) + 10.0 * on.sparks
    } in
    if m.phase == Demo then (if over(now) then fresh(now, Demo) else now)
    else if now.crashed || now.y < -1.5 then
      { now with phase: Lost, since: 0.0, best: Math.max(now.best, now.score) }
    else now

// Input

let start = (m: Model): Model =>
  match m.phase with
  | Demo => fresh(m, Riding)
  | Riding => { m with asked: 0.0 }
  // A moment to see the score before a tap starts over.
  | Lost => if m.since < 0.5 then m else fresh(m, Riding)

let square = 1.5
let rise = 0.62
let place = (x: float, y: float, at: float): Vec3.t => Vec3.make(x * 1.2, y * rise, at * (0.0 - square))
// Behind the board, further back in a narrow window so the road still fits.
let back = (aspect: float): float => Math.clamp(1.0, 2.6, 1.15 / aspect)
let camera = (m: Model): Camera3D.t =>
  let far = back(m.aspect) in
  let x = m.x * 1.2 * 0.6 in
  let z = m.at * (0.0 - square) in
  let up = Math.max(0.0, m.y) * rise * 0.35 in
  Camera3D.lookAt(Vec3.make(x, 3.3 * far + up, z + 5.6 * far), Vec3.make(x, 0.7 + up, z - 5.0))
    |> Camera3D.clip(0.2, 700.0)

// The place across the road under a point of the window, level with the board.
let pointed = (m: Model, mouse: Input.mouse): float =>
  match camera(m) |> Camera3D.toWorldRay(mouse) with
  | Option.None => m.x
  | Option.Some(ray) =>
    let far = (m.at * (0.0 - square) - Vec3.z(ray.origin)) / Vec3.z(ray.direction) in
    (Vec3.x(ray.origin) + Vec3.x(ray.direction) * far) / 1.2

// One finger steers by how far it moves. Another, a tap or a flick up jumps.
let fingers = (m: Model, touch: Input.touch, size: float, tall: float): Model =>
  let first = touch.pressed |> List.head in
  let holds = (id: float): Option.t<Input.touchPoint> => touch.touches |> List.find((p) => p.id == id) in
  let hold = (m: Model, p: Input.touchPoint, moved: bool): Model =>
    { m with steer: To(m.x), thumb: Option.Some({ id: p.id, x: p.x, y: p.y, from: m.x, held: 0.0, moved: moved }) } in
  // A new press can reuse the id of a finger that just lifted.
  let steering = m.thumb |> Option.filter((t: Thumb) =>
    holds(t.id) != Option.None && not (touch.pressed |> List.any((p) => p.id == t.id))) in
  if m.phase != Riding then
    match first with
    | Option.None => m
    | Option.Some(p) =>
      let next = start(m) in
      // It goes on to steer, and letting go isn't a jump.
      if next.phase == Riding && holds(p.id) != Option.None then hold(next, p, true) else next
  else
    match steering with
    | Option.Some(t) =>
      let p = holds(t.id) |> Option.defaultValue({ id: t.id, x: t.x, y: t.y }) in
      let flicked = t.y - p.y > tall * 0.06 in
      {
        m with
          steer: To(t.from + (p.x - t.x) / size * wide * 1.3),
          asked: if flicked || first != Option.None then 0.0 else m.asked,
          // A finger going down again can flick once more.
          thumb: Option.Some({
            t with
              y: if flicked then p.y else Math.max(t.y, p.y),
              moved: t.moved || flicked || Math.abs(p.x - t.x) > size * 0.03
          })
      }
    | Option.None =>
      let left =
        match m.thumb with
        | Option.None => m
        | Option.Some(t) =>
          // It can lift somewhere else than it was last seen.
          let ended = (test: (Input.touchPoint) => bool): bool => touch.released |> List.any((p) => p.id == t.id && test(p)) in
          let swiped = t.moved || ended((p) => Math.abs(p.x - t.x) > size * 0.03) in
          let flicked = ended((p) => t.y - p.y > tall * 0.06) in
          let jumps = flicked || first != Option.None || t.held < 0.2 && not swiped in
          { m with thumb: Option.None, asked: if jumps then 0.0 else m.asked } in
      match first with
      | Option.None => left
      | Option.Some(p) =>
        // Down and up again since the last frame.
        if holds(p.id) == Option.None then { left with asked: 0.0 }
        else hold(left, p, m.thumb != Option.None)

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let held = (a: Key.t, b: Key.t): float =>
    if snapshot.heldKeys |> List.any((k) => k == a || k == b) then 1.0 else 0.0 in
  let touching = snapshot.touch |> Option.map((t) =>
    not (List.isEmpty(t.pressed) && List.isEmpty(t.touches) && List.isEmpty(t.released))) |> Option.defaultValue(false) in
  let sized = mouse.surfaceWidth > 0.0 && mouse.surfaceHeight > 0.0 in
  let seen = {
    m with
      // The road may just have been drawn narrower.
      x: Math.clamp(0.0 - edge, edge, m.x),
      aspect: if sized then mouse.surfaceWidth / mouse.surfaceHeight else m.aspect,
      sinceTouch: if touching then 0.0 else m.sinceTouch
  } in
  let touched =
    match snapshot.touch with
    | Option.Some(touch) => if sized && touching || m.thumb != Option.None then fingers(seen, touch, mouse.surfaceWidth, mouse.surfaceHeight) else seen
    | Option.None => seen in
  let turn = held(Key.Right, Key.D) - held(Key.Left, Key.A) in
  let turned = [Key.Left, Key.Right, Key.A, Key.D] |> List.any((k) =>
    List.any((p) => p == k, snapshot.pressedKeys) || List.any((p) => p == k, snapshot.releasedKeys)) in
  let jumped = snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Up || k == Key.W) in
  // Browsers follow a tap with a click. Only the tap counts.
  let clicked = mouse.pressed.left && m.sinceTouch > 0.6 && not touching in
  let asked = if jumped || clicked then start(touched) else touched in
  if asked.phase != Riding then asked
  else if turned || turn != 0.0 then { asked with steer: Turn(turn) }
  else if mouse.buttons.left && m.sinceTouch > 0.6 && not touching then { asked with steer: To(pointed(asked, mouse)) }
  else asked

// Pictures

let v = Vec3.make
let white = Color.rgb(1.0, 1.0, 1.0)
let ink = Color.rgb(0.025, 0.012, 0.075)
let ice = Color.rgb(0.62, 0.97, 1.0)
let cyan = Color.rgb(0.16, 0.86, 1.0)
let pink = Color.rgb(1.0, 0.20, 0.68)
let amber = Color.rgb(1.0, 0.72, 0.30)
let block = (x: float, y: float, z: float, w: float, h: float, d: float, color: Color.t): Instance.t =>
  Instance.trs(v(x, y, z), 0deg, w, h, d) |> Instance.tint(color)
let glowing = (color: Color.t, node: Scene.t): Scene.t => node |> Scene.emissive(color)

// One place's stretch of road, built once. Its near end is at 0.
let stretch = (piece: List<List<Tile>>): Scene.t =>
  let line = (n: float): List<Tile> => if n < 0.0 || n >= long then plain else lineIn(piece, n) in
  let boxes = List.range(long) |> List.concatMap((n) =>
    let here = line(n) in
    let z = (0.0 - square) * (n + 0.5) in
    List.range(wide) |> List.concatMap((lane) =>
      let tile = tileIn(here, lane) in
      if tile == Hole then []
      else
        let x = across(lane) * 1.2 in
        let h = top(tile) * rise in
        let even = Math.mod(n + lane, 2.0) == 0.0 in
        let face =
          if tile == Block then (if even then Color.rgb(0.42, 0.06, 0.36) else Color.rgb(0.36, 0.05, 0.32))
          else if tile == Spring then Color.rgb(0.75, 0.42, 0.10)
          else if even then Color.rgb(0.13, 0.07, 0.33)
          else Color.rgb(0.10, 0.05, 0.27) in
        let edge = if tile == Block then pink else if tile == Spring then amber else cyan in
        // A bright edge wherever the next tile is lower.
        let drop = (other: Tile): bool => top(other) < top(tile) in
        let side = (on: bool, dx: float): List<Instance.t> =>
          if on then [block(x + dx * 0.58, h + 0.01, z, 0.05, 0.05, square, edge)] else [] in
        let end = (on: bool, dz: float): List<Instance.t> =>
          if on then [block(x, h + 0.01, z + dz * (square / 2.0 - 0.025), 1.2, 0.05, 0.05, edge)] else [] in
        [
          block(x, h / 2.0 - 0.09, z, 1.2, h + 0.18, square, face),
          // The end you see coming.
          ..(if tile == Block && drop(tileIn(line(n - 1.0), lane)) then [block(x, h / 2.0, z + square / 2.0, 1.2, h, 0.02, Color.rgb(0.66, 0.08, 0.46))] else [])
        ]
          |> List.append(side(drop(tileIn(here, lane - 1.0)), -1.0))
          |> List.append(side(drop(tileIn(here, lane + 1.0)), 1.0))
          |> List.append(end(drop(tileIn(line(n - 1.0), lane)), 1.0))
          |> List.append(end(drop(tileIn(line(n + 1.0), lane)), -1.0)))) in
  Scene.cube() |> glowing(white) |> Scene.instanced(boxes)

let ahead = Math.ceil(90.0 / long)
let placesFrom = (m: Model): List<float> =>
  let here = Math.floor((m.at - 5.0) / long) in
  List.range(ahead + 2.0) |> List.map((k) => here + k)
let stretches = (m: Model): Scene.t =>
  placesFrom(m) |> List.map((n) =>
    Scene.memo($"stretch {Math.mod(n, ahead + 2.0)}", pieceAt(m.road, n), stretch)
      |> Scene.translate(place(0.0, 0.0, n * long)))
    |> Scene.group

let gem = Scene.cube() |> Scene.rotateX(45deg) |> Scene.rotateZ(35deg)
let sparks = (m: Model, tts: float): Scene.t =>
  let spots = placesFrom(m) |> List.take(5.0) |> List.concatMap((n) =>
    pieceAt(m.road, n) |> List.indexedMap((r, line) => line |> List.indexedMap((lane, tile) =>
      let row = n * long + r in
      if tile != Spark || List.any((k) => k == keyOf(row, lane), m.got) then []
      else [place(across(lane), 0.75, row + 0.5)]) |> List.flatten) |> List.flatten) in
  Scene.group([
    gem |> glowing(ice) |> Scene.instanced(spots |> List.map((p) =>
      Instance.at(p) |> Instance.scale(0.3) |> Instance.rotateY(Angle.radians(tts * 3.0)))),
    Scene.plane() |> Scene.additive(Color.rgb(0.10, 0.24, 0.28)) |> Scene.instanced(spots |> List.map((p) =>
      Instance.at(Vec3.add(p, v(0.0, 0.04 - 0.75 * rise, 0.0))) |> Instance.scaleXYZ(0.8, 1.0, 1.0))),
  ])

// The mark, standing on a board. Three pieces, one unit tall.
let mark = [
  [{ x: -24.01, y: 75.38 }, { x: 0.76, y: 100.00 }, { x: 29.64, y: 100.00 }, { x: 11.40, y: 81.61 }, { x: 1.22, y: 81.61 }, { x: -24.01, y: 56.38 }],
  [{ x: -24.01, y: 52.28 }, { x: -6.53, y: 69.45 }, { x: -6.53, y: 13.53 }, { x: -24.01, y: 0.00 }],
  [{ x: -3.34, y: 62.46 }, { x: 23.25, y: 62.46 }, { x: 8.66, y: 47.87 }, { x: -3.34, y: 47.87 }],
]
let cut = (depth: float, grow: float): Scene.t =>
  mark |> List.map((piece) =>
    Sketch.polygon(piece) |> Sketch.offset(grow) |> Solid.extrude(depth)
      |> Solid.translate(v(0.0, 0.0, 0.0 - depth / 2.0)) |> Solid.rotateX(90deg)
      |> Solid.toScene |> Scene.scale(1000.0)) |> Scene.group
let rider = Scene.group([
  cut(22.0, 2.4) |> glowing(Color.rgb(0.10, 0.03, 0.26)),
  cut(23.0, 0.0) |> glowing(Color.rgb(0.30, 0.92, 1.0)),
]) |> Scene.scale(0.0095)
let board =
  let slab = (w: float, h: float, d: float, y: float, z: float, color: Color.t): Scene.t =>
    Scene.cube() |> glowing(color) |> Scene.scaleXYZ(w, h, d) |> Scene.translate(v(0.0, y, z)) in
  Scene.group([
    slab(0.62, 0.08, 1.15, 0.16, 0.0, Color.rgb(0.95, 0.94, 1.0)),
    slab(0.44, 0.09, 0.95, 0.165, 0.0, Color.rgb(0.20, 0.10, 0.42)),
    slab(0.52, 0.06, 0.05, 0.15, 0.58, pink),
    slab(0.50, 0.04, 1.0, 0.09, 0.0, pink),
  ])

let hero = (m: Model): Scene.t =>
  if m.crashed && m.phase == Lost then
    // Bits of it fly off and shrink.
    if m.since > 0.9 then Scene.group([])
    else
      Scene.cube() |> glowing(ice) |> Scene.instanced(List.range(18.0) |> List.map((k) =>
        let way = noise(k * 3.1) * 2.0 * Math.pi in
        let out = m.since * (1.0 + 4.0 * noise(k * 7.7)) in
        Instance.at(v(Math.cos(way) * out, 0.6 + m.since * 4.0 * noise(k * 1.3), Math.sin(way) * out + m.since * 2.0))
          |> Instance.scale(0.2 * (1.0 - m.since / 0.9)))) |> Scene.translate(place(m.x, m.y, m.at))
  else
    let nose = Math.clamp(-30.0, 30.0, m.vy * 26.0) in
    Scene.group([board, rider |> Scene.translate(v(0.0, 0.2, 0.0))])
      |> Scene.rotateZ(Angle.degrees(m.lean * -16.0))
      |> Scene.rotateX(Angle.degrees(if m.air > 0.0 then nose else 0.0))
      |> Scene.translate(place(m.x, m.y, m.at))

// What is right under it, to land by.
let shadow = (m: Model): Scene.t =>
  let floor = highest(under(lineAt(m.road, Math.floor(m.at)), m.x)) in
  if floor < 0.0 || m.y < floor || m.crashed then Scene.group([])
  else
    let small = 1.0 / (1.0 + (m.y - floor) * 0.35) in
    Scene.plane() |> Scene.additive(Color.rgb(0.55, 0.12, 0.42) |> Color.scale(small)) |> Scene.scaleXYZ(0.95 * small, 1.0, 1.5 * small)
      |> Scene.translate(Vec3.add(place(m.x, floor, m.at), v(0.0, 0.03, 0.0)))

// Far away, and always as far: a sun in stripes that thin out towards the bottom.
let sun =
  let bars = 26.0 in
  let size = 58.0 in
  Scene.cube() |> glowing(white) |> Scene.instanced(List.range(bars) |> List.map((k) =>
    let y = (k + 0.5) / bars * 2.0 - 1.0 in
    let mix = (k + 0.5) / bars in
    Instance.trs(v(0.0, y * size, 0.0), 0deg, 2.0 * size * Math.sqrt(1.0 - y * y), 2.0 * size / bars * Math.clamp(0.25, 1.02, 0.25 + mix * 1.25), 0.5)
      |> Instance.tint(Color.rgb(1.0, 0.22, 0.62) |> Color.lerp(Color.rgb(1.0, 0.80, 0.36), mix))))
    |> Scene.translate(v(0.0, 18.0, -480.0))
let stars =
  Scene.cube() |> glowing(white) |> Scene.instanced(List.range(130.0) |> List.map((k) =>
    let way = (noise(k * 1.7) - 0.5) * 2.4 in
    let bright = 0.3 + 0.7 * noise(k * 5.1) in
    Instance.trs(v(Math.sin(way) * 560.0, 40.0 + 330.0 * noise(k * 2.9), Math.cos(way) * -560.0), 45deg, 1.7, 1.7, 1.7)
      |> Instance.tint(Color.rgb(0.75, 0.7, 0.95) |> Color.scale(bright))))

// The ground far below. It goes along, a whole line at a time, so it looks still.
let cell = 12.0
let ground =
  let faded = (away: float): Color.t =>
    let k = Math.clamp01(1.0 - away) in
    let bright = k * k in
    Color.rgb(0.20, 0.04, 0.27) |> Color.lerp(Color.rgb(0.62, 0.09, 0.60), bright) in
  let along = List.range(41.0) |> List.map((k) =>
    let x = (k - 20.0) * cell in
    Instance.trs(v(x, 0.0, -190.0), 0deg, 0.35, 0.05, 460.0) |> Instance.tint(faded(Math.abs(x) / 260.0 + 0.35))) in
  let over = List.range(38.0) |> List.map((k) =>
    Instance.trs(v(0.0, 0.0, 36.0 - k * cell), 0deg, 500.0, 0.05, 0.35) |> Instance.tint(faded(k / 22.0 + 0.1))) in
  Scene.cube() |> glowing(white) |> Scene.instanced(List.append(over, along))

let world = (m: Model): Scene.t =>
  let z = m.at * (0.0 - square) in
  Scene.group([
    Scene.group([sun, stars]) |> Scene.translate(v(m.x * 0.7, 0.0, z)),
    ground |> Scene.translate(v(0.0, -13.0, Math.ceil(z / cell) * cell)),
  ])

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over the sun.
let tall = 20.0
let line = (m: Model, color: Color.t, large: float, y: float, words: string): Sprite.t =>
  let size = Math.min(large, tall * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.12, y * size * 0.12) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let words = (m: Model): Sprite.t =>
  // In the corner, off the sun.
  let number = Text.fixed(m.score, 0.0) in
  let now = line(m, white, 1.3, 8.6, number)
    |> Sprite.moveX(Sprite.measure(1.3, number).width / 2.0 + 0.6 - tall * m.aspect / 2.0) in
  match m.phase with
  | Demo => Sprite.group([line(m, white, 1.5, 8.4, "Neon road"), line(m, ice, 0.75, -9.2, "Tap to drive")])
  | Riding =>
    if m.time > 4.0 || m.best > 0.0 then now
    else Sprite.group([now, line(m, ice, 0.75, -9.2, if m.sinceTouch < 9.0 then "Drag to steer, tap to jump" else "Arrows steer, Space jumps")])
  | Lost =>
    Sprite.group([
      now,
      line(m, amber, 0.85, 5.0, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.5 then line(m, ice, 0.75, -9.2, "Tap to try again") else Sprite.blank(),
    ])

let draw = (m: Model, tts: float): Frame.t =>
  Frame.create(camera(m), Scene.group([world(m), stretches(m), sparks(m, tts), shadow(m), hero(m)]))
    |> Frame.withClearColor(Color.rgb(0.20, 0.04, 0.27))
    |> Frame.withSkyGradient(ink)
    |> Frame.with2D(Camera2D.create(tall * m.aspect, tall), words(m))

let invariant = (m: Model): bool =>
  m.at >= 0.0 && Math.abs(m.x) <= edge && (m.phase != Lost || m.best >= m.score) && List.length(m.got) <= 8.0

let dt60 = 1.0 / 60.0
let run = (m: Model, seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((n, _) => tick(n, dt60, 0.0), m)
let riding = start(init)
let still: Input.snapshot =
  let none = { left: false, right: false, middle: false } in
  {
    heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None, touch: Option.None,
    mouse: { x: 90.0, y: 10.0, surfaceWidth: 100.0, surfaceHeight: 160.0, buttons: none, pressed: none, released: none },
  }

expect invariant(init)
// The demo plays by itself, and a tap starts a fresh road.
expect (let m = run(init, 4.0) in invariant(m) && m.phase == Demo && (m.at > init.at || m.road > init.road))
expect riding.phase == Riding && riding.score == 0.0 && riding.road != init.road
// A jump comes down again one leap on, where the road is still plain.
expect riding.at + reach > long - 1.0 || (
  let up = step({ riding with asked: 0.0 }, 0.01) in
  up.vy == push && drive({ up with asked: 10.0 }, reach / 2.0).air > 1.0 && drive({ up with asked: 10.0 }, reach + 0.1).air < 0.2
)
// Holding a side drives off the edge, and it drops.
expect wide > 5.0 || long < 15.0 || (
  let off = List.range(120.0) |> List.fold((m, _) => step(m, 0.1), { riding with steer: Turn(1.0) }) in
  off.y < -1.5
)
// A jump begun with other numbers slows to what one begun now can do.
expect step({ riding with y: 1.0, vy: 1000.0, air: 1.0 }, 0.01).vy < Math.max(push, bounce)
// The ride ends when it drops, and the score stays.
expect (
  let m = tick({ riding with x: edge, y: -2.0, at: 30.0 }, dt60, 0.0) in
  m.phase == Lost && m.score == m.best && invariant(run(m, 1.0)) && run(m, 1.0).score == m.score
)
// A narrower road takes it back in.
expect invariant(sampledInput({ riding with x: 9.0 }, still))
// A board reaches over two tiles, and stands on the higher one.
expect (
  let line = [Road, Block, Road] in
  highest(under(line, across(1.0))) == 1.0 && highest(under(line, across(0.0) + 0.4)) == 1.0 && highest(under(line, across(0.0))) == 0.0
)
// A finger steers by how far it moves, a second one jumps, and the click a
// browser adds after a touch does nothing.
expect (
  let see = (touches: List<Input.touchPoint>, pressed: List<Input.touchPoint>, click: bool): Input.snapshot =>
    { still with
        mouse: { still.mouse with pressed: { still.mouse.pressed with left: click } },
        touch: Option.Some({ touches: touches, pressed: pressed, released: [] }) } in
  let at = (x: float): Input.touchPoint => { id: 1.0, x: x, y: 80.0 } in
  let other: Input.touchPoint = { id: 2.0, x: 80.0, y: 80.0 } in
  let down = sampledInput(riding, see([at(50.0)], [at(50.0)], false)) in
  let moved = sampledInput(down, see([at(60.0)], [], false)) in
  let jumped = sampledInput(moved, see([at(60.0), other], [other], false)) in
  let tapped = sampledInput(down, see([], [], false)) in
  let swiped = sampledInput(moved, see([], [], false)) in
  let flicked = sampledInput({ down with thumb: down.thumb |> Option.map((t: Thumb) => { t with held: 1.0 }) },
    { still with touch: Option.Some({ touches: [], pressed: [], released: [{ id: 1.0, x: 50.0, y: 50.0 }] }) }) in
  // One lifts as the next lands, under a new id or the same one: a jump, and the next one steers.
  let handed = (next: Input.touchPoint): bool =>
    let after = sampledInput({ down with thumb: down.thumb |> Option.map((t: Thumb) => { t with held: 1.0 }) },
      { still with touch: Option.Some({ touches: [next], pressed: [next], released: [at(50.0)] }) }) in
    after.asked == 0.0 && (after.thumb |> Option.map((t: Thumb) => t.x)) == Option.Some(next.x) in
  let flung = sampledInput(down, { still with touch: Option.Some({ touches: [], pressed: [], released: [at(60.0)] }) }) in
  // The finger that starts a ride goes on to steer it.
  let again = sampledInput(sampledInput(init, see([at(50.0)], [at(50.0)], false)), see([at(60.0)], [], false)) in
  let left = sampledInput({ moved with thumb: Option.None }, see([], [], true)) in
  down.steer == To(0.0) && down.asked > 1.0
    && (match moved.steer with | To(x) => x > 0.2 && x < wide / 2.0 | _ => false)
    && jumped.asked == 0.0 && left.asked > 1.0 && tapped.asked == 0.0 && swiped.asked > 1.0 && flung.asked > 1.0 && flicked.asked == 0.0 && handed(other) && handed(at(80.0))
    && again.phase == Riding && again.steer == moved.steer
)
