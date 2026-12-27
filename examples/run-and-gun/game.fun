// Run and gun: the F runs and jumps, and its arm points where it shoots.
// Change a number or redraw the level and the game follows as you type.
let speed = 8.0
let gravity = 48.0
let jump = 20.0
let lives = 3
let fireRate = 9.0
let shotSpeed = 24.0
// The angles one pull of the trigger shoots at, before and after the capsule.
let gun = [0.0]
let spreadGun = [-16.0, -8.0, 0.0, 8.0, 16.0]
let foeShotSpeed = 7.0
let coreHits = 60.0

// The level, floor over floor. Every letter but o is a piece of floor:
// = floor, r a runner, t a turret, s the spread gun, X the core, and o a drone.
let level = [
  "               o         ==t=        o        =t==        o                 ",
  "          ===r===      =s=     o  ==r===    ===    ===t==     =s==   o      ",
  "=============   ===r====  ===t====   ====r=====  ====  ==r==========r====X==",
]

type Kind =
  | Runner
  | Turret
  | Drone
  | Core
  | Capsule

// `x` and `y` are its middle at rest; a runner paces from `low` to `high`.
type Foe = { id: string, kind: Kind, x: float, y: float, low: float, high: float }
type Shot = { x: float, y: float, vx: float, vy: float }
type Burst = { x: float, y: float, size: float, age: float }
type Aim =
  // From the middle of the view to the mouse or a finger.
  | Pointer(x: float, y: float)
  | Along(x: float, y: float)
// A finger that runs or aims, and where it counts from.
type Thumb = { id: float, x: float, y: float }

// `y` is the height above floor `floor`, the last one stood on, and `air` how
// long since. `hits` counts what each foe has taken, and what was picked up.
type Model = {
  x: float,
  floor: float,
  y: float,
  vx: float,
  vy: float,
  air: float,
  run: float,
  sinceJump: float,
  drop: bool,
  aim: Aim,
  shooting: bool,
  // Where a press aimed, until the gun is ready for it.
  waiting: Option.t<Aim>,
  cool: float,
  spread: bool,
  shots: List<Shot>,
  foeShots: List<Shot>,
  hits: Map<string, float>,
  bursts: List<Burst>,
  hurts: float,
  sinceHurt: float,
  wonFor: float,
  eyeX: float,
  eyeY: float,
  clock: float,
  thumb: Option.t<Thumb>,
  aimer: Option.t<Thumb>,
  mouseX: float,
  mouseY: float,
  sinceTouch: float,
  thumbs: bool,
  aspect: float,
}

// The level, worked out from its letters

let cell = 2.0
let rise = 3.2
let floors: List<List<string>> = level |> List.map(Text.chars) |> List.reverse
let letterAt = (floor: float, col: float): string =>
  if floor < 0.0 || col < 0.0 then " "
  else
    floors |> List.nth(floor) |> Option.defaultValue([]) |> List.nth(col) |> Option.defaultValue(" ")
let isFloor = (letter: string): bool => letter != " " && letter != "o"
let endX = cell * (floors |> List.map(List.length) |> List.maximum |> Option.defaultValue(0.0))
let middleOf = (col: float): float => (col + 0.5) * cell

// How many pieces of floor follow this one in a row, up to four.
let reach = (floor: float, col: float, way: float): float =>
  List.range(4.0) |> List.fold((n: float, k) =>
    if n == k && isFloor(letterAt(floor, col + way * (k + 1.0))) then n + 1.0 else n, 0.0)

let foeFrom = (letter: string, floor: float, col: float): List<Foe> =>
  let foe = (kind: Kind, up: float): List<Foe> => [{
    id: $"{letter}{floor},{col}",
    kind: kind,
    x: middleOf(col),
    y: floor * rise + up,
    low: middleOf(col - reach(floor, col, -1.0)),
    high: middleOf(col + reach(floor, col, 1.0)),
  }] in
  match letter with
  | "r" => foe(Runner, 0.9)
  | "t" => foe(Turret, 0.6)
  | "o" => foe(Drone, 1.4)
  | "X" => foe(Core, 2.0)
  | "s" => foe(Capsule, 1.0)
  | _ => []
let foes: List<Foe> =
  floors
    |> List.indexedMap((floor, letters) =>
      letters |> List.indexedMap((col, letter) => foeFrom(letter, floor, col)) |> List.flatten)
    |> List.flatten
let ids: Map<string, bool> = foes |> List.map((f) => (f.id, true)) |> Map.fromList
let cores: List<Foe> = foes |> List.filter((f) => f.kind == Core)

// Every piece of floor, to come back on after a fall.
type Place = { floor: float, x: float }
let places: List<Place> =
  floors
    |> List.indexedMap((floor, letters) =>
      letters
        |> List.indexedMap((col, letter) => if isFloor(letter) then [{ floor: floor, x: middleOf(col) }] else [])
        |> List.flatten)
    |> List.flatten

let healthOf = (kind: Kind): float =>
  match kind with
  | Turret => 5.0
  | Core => Math.max(1.0, coreHits)
  | _ => 1.0
let sizeOf = (kind: Kind): float =>
  match kind with
  | Core => 1.7
  | Runner => 0.8
  | _ => 0.7
let hitsOn = (m: Model, f: Foe): float => m.hits |> Map.get(f.id) |> Option.defaultValue(0.0)
let standing = (m: Model, f: Foe): bool => hitsOn(m, f) < healthOf(f.kind)

// Where a foe is now. Worked out from the clock, so none of it is stored.
let placeOf = (f: Foe, clock: float): Input.point2 =>
  match f.kind with
  | Runner =>
    let wide = f.high - f.low in
    if wide <= 0.0 then { x: f.x, y: f.y }
    else
      let along = Math.mod(clock * 3.2 + f.x - f.low, wide * 2.0) in
      { x: f.low + (if along < wide then along else wide * 2.0 - along), y: f.y }
  | Drone => { x: f.x + 2.2 * Math.sin(clock * 1.1 + f.x), y: f.y + 0.7 * Math.sin(clock * 2.3 + f.x) }
  | _ => { x: f.x, y: f.y }

// It starts at the left, on the lowest floor there.
let start: Place =
  places |> List.minBy((p: Place) => p.x + p.floor * 0.1) |> Option.defaultValue({ floor: 0.0, x: 0.5 })

let init: Model = {
  x: start.x, floor: start.floor, y: 0.0, vx: 0.0, vy: 0.0, air: 0.0, run: 0.0, sinceJump: 10.0, drop: false,
  aim: Along(1.0, 0.0), shooting: false, waiting: Option.None, cool: 0.0, spread: false,
  shots: [], foeShots: [], hits: Map.empty(), bursts: [], hurts: 0.0, sinceHurt: 10.0, wonFor: 0.0,
  eyeX: 0.0, eyeY: 0.0, clock: 0.0,
  thumb: Option.None, aimer: Option.None, mouseX: -1.0, mouseY: -1.0, sinceTouch: 10.0, thumbs: false, aspect: 1.6,
}

// As far as the level goes.
let within = (x: float): float => Math.clamp(0.5, Math.max(0.5, endX - 0.5), x)
let livesLeft = (m: Model): float => Math.max(0.0, Math.max(1.0, Math.ceil(lives)) - m.hurts)
let lost = (m: Model): bool => livesLeft(m) <= 0.0
let won = (m: Model): bool =>
  not lost(m) && endX > 0.0
    && (if List.isEmpty(cores) then m.x > endX - 1.5 else cores |> List.all((f) => not standing(m, f)))
let heightOf = (m: Model): float => m.floor * rise + m.y

// How much is in view: taller where the window is narrow.
let tallOf = (aspect: float): float => Math.max(13.0, 15.0 / aspect)
let wideOf = (aspect: float): float => tallOf(aspect) * aspect
// The middle of the view. It stops at the ends of the level.
let viewOf = (m: Model): Input.point2 =>
  let half = wideOf(m.aspect) / 2.0 in
  { x: Math.max(half, Math.min(endX - half, m.eyeX)), y: 4.0 + m.eyeY }
let inView = (m: Model, x: float, y: float, edge: float): bool =>
  let view = viewOf(m) in
  Math.abs(x - view.x) < wideOf(m.aspect) / 2.0 + edge && Math.abs(y - view.y) < tallOf(m.aspect) / 2.0 + edge

// The arm turns about the shoulder, and the shots leave from its tip.
let shoulder = 1.05
let armLength = 0.85
let aimOf = (m: Model): Input.point2 =>
  let (x, y) =
    match m.aim with
    | Along(x, y) => (x, y)
    | Pointer(x, y) =>
      let view = viewOf(m) in
      (view.x + x - m.x, view.y + y - heightOf(m) - shoulder) in
  let far = Math.hypot(x, y) in
  if far < 0.01 then { x: 1.0, y: 0.0 } else { x: x / far, y: y / far }

// Input

let again = (m: Model): Model =>
  // A moment to see how it ended before a tap starts over.
  if (lost(m) && m.sinceHurt > 0.8) || m.wonFor > 0.8 then
    { init with aspect: m.aspect, aim: m.aim, mouseX: m.mouseX, mouseY: m.mouseY, sinceTouch: m.sinceTouch, thumbs: m.thumbs,
      // Fingers already down keep their jobs.
      thumb: m.thumb, aimer: m.aimer }
  else m

// The left thumb: drag to run, flick up to jump. Where it counts from follows it,
// so turning back answers at once.
let follow = (m: Model, point: Input.touchPoint, size: float): Model =>
  let from = m.thumb |> Option.filter((t: Thumb) => t.id == point.id) |> Option.defaultValue({ id: point.id, x: point.x, y: point.y }) in
  let far = size * 0.09 in
  let across = point.x - from.x in
  let flicked = from.y - point.y > size * 0.07 in
  {
    m with
      thumb: Option.Some({
        id: point.id,
        x: from.x + across - Math.clamp(0.0 - far, far, across),
        y: if flicked then point.y else Math.max(from.y, point.y),
      }),
      run: if Math.abs(across) < far * 0.25 then 0.0 else Math.clamp(-1.0, 1.0, across / far * 1.6),
      sinceJump: if flicked then 0.0 else m.sinceJump
  }

let fingers = (was: Model, touch: Input.touch, wide: float, tall: float): Model =>
  // A new press can reuse the id of a finger that just lifted.
  let old = (t: Thumb): bool => not (touch.pressed |> List.any((p) => p.id == t.id)) in
  let m = { was with thumb: was.thumb |> Option.filter(old), aimer: was.aimer |> Option.filter(old) } in
  let isLeft = (p: Input.touchPoint): bool => p.x < wide * 0.45 in
  let held = (id: Option.t<float>): Option.t<Input.touchPoint> =>
    touch.touches |> List.find((p) => id == Option.Some(p.id)) in
  let busy = (id: float): bool =>
    [m.thumb, m.aimer] |> List.any((job) => job |> Option.map((t: Thumb) => t.id == id) |> Option.defaultValue(false)) in
  let fresh = (p: Input.touchPoint): bool => touch.pressed |> List.any((q) => q.id == p.id) in
  // Who gets a free job: a finger already down, then a new one, then a tap that is over.
  let waiting = List.flatten([
    touch.touches |> List.filter((p) => not fresh(p)), touch.touches |> List.filter(fresh),
    touch.pressed |> List.filter((p) => held(Option.Some(p.id)) == Option.None)]) in
  // A finger keeps its job until it lifts; a new one gets the job of its side.
  let pick = (id: Option.t<float>, side: (Input.touchPoint) => bool): Option.t<Input.touchPoint> =>
    match held(id) with
    | Option.Some(p) => Option.Some(p)
    | Option.None => waiting |> List.find((p) => side(p) && not busy(p.id)) in
  let runner = pick(m.thumb |> Option.map((t: Thumb) => t.id), isLeft) in
  let aimer = pick(m.aimer |> Option.map((t: Thumb) => t.id), (p) => not isLeft(p)) in
  let ran =
    match runner with
    | Option.Some(p) => follow(m, p, Math.min(wide, tall))
    | Option.None => { m with thumb: Option.None, run: 0.0 } in
  match aimer with
  // It aims at what it lands on, and dragging turns the arm that way.
  | Option.Some(p) =>
    let held = m.aimer |> Option.filter((t: Thumb) => t.id == p.id) in
    let from = held |> Option.defaultValue({ id: p.id, x: p.x, y: p.y }) in
    let (x, y) = (p.x - from.x, from.y - p.y) in
    let far = Math.hypot(x, y) in
    let most = Math.min(wide, tall) * 0.09 in
    let slack = if far > most then 1.0 - most / far else 0.0 in
    let aim =
      if far > most * 0.4 then Along(x, y)
      else if held == Option.None then Pointer((p.x / wide - 0.5) * wideOf(m.aspect), (0.5 - p.y / tall) * tallOf(m.aspect))
      else m.aim in
    { ran with
        aimer: Option.Some({ id: p.id, x: from.x + x * slack, y: from.y - y * slack }),
        shooting: true,
        aim: aim,
        waiting: if held == Option.None then Option.Some(aim) else ran.waiting }
  | Option.None => { ran with aimer: Option.None, shooting: false }

let keysAndMouse = (m: Model, snapshot: Input.snapshot, wide: float, tall: float): Model =>
  let mouse = snapshot.mouse in
  let held = (a: Key.t, b: Key.t): float =>
    if snapshot.heldKeys |> List.any((k) => k == a || k == b) then 1.0 else 0.0 in
  let tapped = (a: Key.t, b: Key.t): bool => snapshot.pressedKeys |> List.any((k) => k == a || k == b) in
  let run = held(Key.Right, Key.D) - held(Key.Left, Key.A) in
  // The arrows aim as well as run. The mouse aims once it moves.
  let across = held(Key.Right, Key.Right) - held(Key.Left, Key.Left) in
  let up = held(Key.Up, Key.Up) - held(Key.Down, Key.Down) in
  let moved = mouse.buttons.left || mouse.pressed.left || (m.mouseX >= 0.0 && (mouse.x != m.mouseX || mouse.y != m.mouseY)) in
  let down = held(Key.Down, Key.Down) > 0.0 && tapped(Key.Space, Key.Z) in
  let drop = tapped(Key.S, Key.S) || down in
  let aim =
    if moved then Pointer((mouse.x / wide - 0.5) * wideOf(m.aspect), (0.5 - mouse.y / tall) * tallOf(m.aspect))
    else if across != 0.0 || up != 0.0 then Along(across, up)
    else
      match m.aim with
      // Let go of the arrows and the arm comes level.
      | Along(x, _) => Along(if x < 0.0 then -1.0 else 1.0, 0.0)
      | _ => m.aim in
  {
    m with
      run: run,
      sinceJump: if tapped(Key.Space, Key.Z) && not down || tapped(Key.W, Key.W) then 0.0 else m.sinceJump,
      drop: m.drop || drop,
      shooting: mouse.buttons.left || held(Key.X, Key.J) > 0.0,
      // A quick press counts, even one that is over already.
      waiting: if mouse.pressed.left || tapped(Key.X, Key.J) then Option.Some(aim) else m.waiting,
      aim: aim
  }

let sampledInput = (was: Model, snapshot: Input.snapshot): Model =>
  let mouse = snapshot.mouse in
  let wide = Math.max(1.0, mouse.surfaceWidth) in
  let tall = Math.max(1.0, mouse.surfaceHeight) in
  let sized = {
    was with
      aspect: if mouse.surfaceWidth > 0.0 && mouse.surfaceHeight > 0.0 then wide / tall else was.aspect,
      // The level may just have been cut short behind it.
      x: within(was.x)
  } in
  let touch = snapshot.touch |> Option.defaultValue({ touches: [], pressed: [], released: [] }) in
  let touching = not (List.isEmpty(touch.touches) && List.isEmpty(touch.pressed) && List.isEmpty(touch.released)) in
  let pressed = snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Enter) in
  // Browsers follow a touch with mouse events. Only the touch counts.
  let clicked = not touching && was.sinceTouch >= 0.6 && mouse.pressed.left in
  let m = if not List.isEmpty(touch.pressed) || pressed || clicked then again(sized) else sized in
  let next =
    if touching then { fingers(m, touch, wide, tall) with sinceTouch: 0.0 }
    else if m.sinceTouch < 0.6 then { m with run: 0.0, shooting: false, thumb: Option.None, aimer: Option.None }
    else keysAndMouse(m, snapshot, wide, tall) in
  { next with mouseX: mouse.x, mouseY: mouse.y, thumbs: snapshot.touch != Option.None }

// The F

let standsOn = (floor: float, x: float): bool =>
  let on = (at: float): bool => isFloor(letterAt(floor, Math.floor(at / cell))) in
  on(x - 0.35) || on(x + 0.35)

// The highest floor it comes down on between two heights.
let landing = (x: float, low: float, high: float): Option.t<float> =>
  let first = Math.max(0.0, Math.ceil(low / rise - 0.0001)) in
  let last = Math.min(List.length(floors) - 1.0, Math.floor(high / rise + 0.0001)) in
  List.range(Math.max(0.0, last - first + 1.0)) |> List.map((k) => last - k) |> List.find((f) => standsOn(f, x))

// Lost a life: a moment when nothing hurts, and the spread gun is gone.
let hurt = (m: Model): Model =>
  if m.sinceHurt < 2.0 || won(m) || lost(m) then m
  else {
    m with
      hurts: m.hurts + 1.0, sinceHurt: 0.0, spread: false,
      bursts: [{ x: m.x, y: heightOf(m) + 1.0, size: 1.6, age: 0.0 }, ..m.bursts]
  }

// Fell off the level: back over the floor nearest to where it last stood.
let comeBack = (m: Model): Model =>
  let next = hurt({ m with sinceHurt: 10.0 }) in
  if lost(next) then next
  else
    match places |> List.minBy((p: Place) => Math.abs(p.x - m.x) + Math.abs(p.floor - m.floor) * 4.0) with
    | Option.Some(p) => { next with x: p.x, floor: p.floor, y: 5.0, vx: 0.0, vy: 0.0, air: 1.0 }
    | Option.None => { next with y: 5.0, vy: 0.0 }

let move = (m: Model, dt: float): Model =>
  let vx = Math.lerp(m.run * Math.abs(speed), Math.min(1.0, dt * 16.0), m.vx) in
  let x = within(m.x + vx * dt) in
  let jumps = m.sinceJump < 0.12 && m.air < 0.1 in
  let from = heightOf(m) in
  // Down through this floor, if there is one below.
  let drops = m.drop && m.air < 0.1 && not jumps && landing(m.x, 0.0, from - 0.2) != Option.None in
  let vy = if jumps then Math.abs(jump) else Math.max(-28.0, m.vy - Math.max(1.0, gravity) * dt) in
  let start = if drops then from - 0.1 else from in
  let to = start + vy * dt in
  let next = {
    m with
      x: x, vx: vx, vy: vy, y: to - m.floor * rise, drop: false,
      air: if jumps || drops then 1.0 else m.air + dt,
      sinceJump: if jumps then 10.0 else m.sinceJump + dt
  } in
  if vy > 0.0 then next
  else
    match landing(x, to, start) with
    | Option.Some(floor) => { next with floor: floor, y: 0.0, vy: 0.0, air: 0.0 }
    | Option.None => if to < -5.0 then comeBack(next) else next

let turned = (way: Input.point2, degrees: float): Input.point2 =>
  let a = degrees * Math.pi / 180.0 in
  { x: way.x * Math.cos(a) - way.y * Math.sin(a), y: way.x * Math.sin(a) + way.y * Math.cos(a) }
let shoot = (x: float, y: float, way: Input.point2, fast: float, angles: List<float>): List<Shot> =>
  angles |> List.map((degrees) =>
    let to = turned(way, degrees) in
    { x: x, y: y, vx: to.x * fast, vy: to.y * fast })

let fire = (m: Model, dt: float): Model =>
  let cool = m.cool - dt in
  if not m.shooting && m.waiting == Option.None || cool > 0.0 then { m with cool: Math.max(0.0, cool) }
  else
    // A press goes where it was aimed. Held on, the next ones follow the arm.
    let way = aimOf({ m with aim: m.waiting |> Option.defaultValue(m.aim) }) in
    let tip = { x: m.x + way.x * armLength, y: heightOf(m) + shoulder + way.y * armLength } in
    { m with
        waiting: Option.None,
        cool: 1.0 / Math.clamp(0.5, 30.0, fireRate),
        shots: m.shots |> List.append(shoot(tip.x, tip.y, way, Math.max(1.0, Math.abs(shotSpeed)), if m.spread then spreadGun else gun)) }

let fly = (m: Model, shots: List<Shot>, dt: float): List<Shot> =>
  shots
    |> List.map((s: Shot) => { s with x: s.x + s.vx * dt, y: s.y + s.vy * dt })
    |> List.filter((s: Shot) => inView(m, s.x - s.vx * dt, s.y - s.vy * dt, 0.5))

let near = (ax: float, ay: float, bx: float, by: float, far: float): bool =>
  (ax - bx) * (ax - bx) + (ay - by) * (ay - by) < far * far
// Whether a shot came this near anywhere on its last step, so a fast one can't skip past.
let struck = (s: Shot, dt: float, x: float, y: float, far: float): bool =>
  let along = (s.x - x) * s.vx + (s.y - y) * s.vy in
  let back = Math.clamp(0.0, dt, along / Math.max(0.01, s.vx * s.vx + s.vy * s.vy)) in
  near(s.x - s.vx * back, s.y - s.vy * back, x, y, far)

// How long a foe waits between shots, and the angles it shoots at.
let volley = (kind: Kind): (float, List<float>) =>
  match kind with
  | Runner => (2.6, [0.0])
  | Turret => (1.7, [0.0])
  | Drone => (3.1, [0.0])
  | Core => (1.5, [-30.0, -10.0, 10.0, 30.0])
  | Capsule => (1.0, [])

let foeStep = (was: Model, f: Foe, dt: float): Model =>
  let at = placeOf(f, was.clock) in
  let size = sizeOf(f.kind) in
  // Only what is in view takes part.
  if not standing(was, f) || not inView(was, at.x, at.y, 0.0) then was
  else
    let bodyY = heightOf(was) + 0.95 in
    let touches = near(at.x, at.y, was.x, bodyY, size + 0.5) in
    if f.kind == Capsule then
      if touches then { was with spread: true, hits: was.hits |> Map.insert(f.id, 1.0) } else was
    else
      let hits = was.shots |> List.filter((s: Shot) => struck(s, dt, at.x, at.y, size + 0.15)) |> List.length in
      let taken = hitsOn(was, f) + hits in
      let m =
        if hits == 0.0 then was
        else {
          was with
            shots: was.shots |> List.filter((s: Shot) => not struck(s, dt, at.x, at.y, size + 0.15)),
            hits: was.hits |> Map.insert(f.id, taken),
            bursts:
              if taken >= healthOf(f.kind) then [{ x: at.x, y: at.y, size: size * 1.8, age: 0.0 }, ..was.bursts]
              else was.bursts
        } in
      if taken >= healthOf(f.kind) then m
      else
        let (wait, angles) = volley(f.kind) in
        let beat = (clock: float): float => Math.floor((clock + f.x * 0.37) / wait) in
        let armed =
          if beat(m.clock) == beat(m.clock - dt) then m
          else
            let far = Math.max(0.1, Math.hypot(m.x - at.x, bodyY - at.y)) in
            let way = { x: (m.x - at.x) / far, y: (bodyY - at.y) / far } in
            { m with foeShots: m.foeShots |> List.append(
                shoot(at.x + way.x * size, at.y + way.y * size, way, Math.max(1.0, Math.abs(foeShotSpeed)), angles)) } in
        if touches then hurt(armed) else armed

let fight = (m: Model, dt: float): Model =>
  let bodyY = heightOf(m) + 0.95 in
  let reached = (s: Shot): bool => struck(s, dt, m.x, bodyY, 0.6) in
  let middle = viewOf(m).x in
  let after = foes
    |> List.filter((f: Foe) => Math.abs(f.x - middle) < wideOf(m.aspect) + 10.0)
    |> List.fold((n: Model, f: Foe) => foeStep(n, f, dt), { m with shots: fly(m, m.shots, dt), foeShots: fly(m, m.foeShots, dt) }) in
  if after.foeShots |> List.any(reached) then
    hurt({ after with foeShots: after.foeShots |> List.filter((s) => not reached(s)) })
  else after

// The view leads the way to the right, and rises with the F.
let look = (m: Model, dt: float): Model =>
  let ahead = m.x + wideOf(m.aspect) * 0.14 in
  let up = Math.max(0.0, Math.max((m.floor - 1.5) * rise, heightOf(m) - 7.0)) in
  { m with
      eyeX: Math.lerp(ahead, Math.min(1.0, dt * 5.0), m.eyeX),
      eyeY: Math.lerp(up, Math.min(1.0, dt * 4.0), m.eyeY) }

let tick = (was: Model, dt: float, tts: float): Model =>
  let m = {
    was with
      clock: was.clock + dt,
      // A foe taken out of the level comes back whole.
      hits: Map.keys(was.hits) |> List.filter((id) => not Map.member(id, ids)) |> List.fold((left, id) => Map.remove(id, left), was.hits),
      sinceHurt: was.sinceHurt + dt,
      sinceTouch: was.sinceTouch + dt,
      bursts: was.bursts |> List.map((b: Burst) => { b with age: b.age + dt }) |> List.filter((b: Burst) => b.age < 0.45)
  } in
  if lost(m) then { m with cool: 0.0, wonFor: 0.0 }
  else if won(m) then { look(move({ m with run: 0.0 }, dt), dt) with foeShots: [], shots: fly(m, m.shots, dt), cool: 0.0, wonFor: m.wonFor + dt }
  // The view moves before the shot leaves, so the arm is drawn the way it went.
  else { fight(fire(look(move(m, dt), dt), dt), dt) with wonFor: 0.0 }

// Pictures

let ink = Color.rgb(0.03, 0.015, 0.08)
let cyan = Color.rgb(0.27, 0.90, 0.96)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)
let white = Color.rgb(0.97, 0.96, 1.0)
let pink = Color.rgb(1.0, 0.24, 0.62)
let wine = Color.rgb(0.46, 0.07, 0.34)
let violet = Color.rgb(0.60, 0.50, 1.0)

let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value

// The sky in thin strips, one unit wide and 20 tall, to stretch. Built once: it doesn't change.
let sky =
  List.range(40.0)
    |> List.map((i) =>
      let t = Math.pow(1.0 - (i + 0.5) / 40.0, 1.6) in
      Sprite.rectangle(Color.rgb(0.05 + 0.62 * t * t, 0.025 + 0.14 * t * t, 0.16 + 0.26 * t), 1.0, 0.52)
        |> Sprite.moveY((i + 0.5) * 0.5 - 10.0))
    |> Sprite.group

// One of these every `apart` units across the view.
let across = (wide: float, x: float, apart: float, one: (float) => Sprite.t): Sprite.t =>
  let first = Math.floor((x - wide / 2.0) / apart) - 1.0 in
  List.range(Math.ceil(wide / apart) + 3.0)
    |> List.map((k) => one(first + k) |> Sprite.moveX((first + k) * apart))
    |> Sprite.group

let hill = (i: float): Sprite.t =>
  let tall = 3.0 + 3.5 * noise(i * 3.1) in
  Sprite.polygon(Color.rgb(0.20, 0.05, 0.30), [{ x: -5.0, y: -14.0 }, { x: 5.0, y: -14.0 }, { x: 0.6, y: tall }, { x: -0.6, y: tall }])

let palmInk = Color.rgb(0.09, 0.025, 0.18)
let palm = (i: float): Sprite.t =>
  let tall = 4.5 + 3.0 * noise(i * 5.3) in
  let lean = noise(i * 2.9) * 1.6 - 0.8 in
  let leaf = (degrees: float): Sprite.t =>
    Sprite.group([
      Sprite.polygon(palmInk, [{ x: 0.0, y: 0.12 }, { x: 0.0, y: -0.12 }, { x: 1.2, y: 0.1 }, { x: 1.1, y: 0.42 }]),
      Sprite.polygon(palmInk, [{ x: 1.1, y: 0.42 }, { x: 1.2, y: 0.1 }, { x: 2.3, y: -0.5 }]),
    ]) |> Sprite.rotate(Angle.degrees(degrees)) in
  Sprite.group([
    Sprite.line(palmInk, 0.3, { x: 0.0, y: -14.0 }, { x: 0.0, y: tall * 0.5 }),
    Sprite.line(palmInk, 0.24, { x: 0.0, y: tall * 0.5 - 0.1 }, { x: lean, y: tall }),
    Sprite.group([leaf(-35.0), leaf(5.0), leaf(45.0), leaf(35.0) |> Sprite.scaleXY(-1.0, 1.0),
      leaf(-5.0) |> Sprite.scaleXY(-1.0, 1.0), leaf(-42.0) |> Sprite.scaleXY(-1.0, 1.0)]) |> Sprite.move(lean, tall),
  ]) |> Sprite.moveX(noise(i * 7.7) * 2.0)

// The floors in view. Only the bright top is solid.
let ground = (m: Model): Sprite.t =>
  let view = viewOf(m) in
  let wide = wideOf(m.aspect) in
  let first = Math.floor((view.x - wide / 2.0) / cell) in
  List.range(List.length(floors))
    |> List.map((floor) =>
      List.range(Math.ceil(wide / cell) + 1.0)
        |> List.map((k) =>
          let col = first + k in
          if not isFloor(letterAt(floor, col)) then Sprite.blank()
          else
            Sprite.group([
              Sprite.rectangle(Color.rgb(0.16, 0.07, 0.33), cell + 0.02, 0.55) |> Sprite.moveY(-0.3),
              Sprite.rectangle(Color.rgb(0.30, 0.17, 0.58), 0.10, 0.36) |> Sprite.move(-0.5, -0.36),
              Sprite.rectangle(Color.rgb(0.30, 0.17, 0.58), 0.10, 0.36) |> Sprite.move(0.5, -0.36),
              Sprite.rectangle(violet, cell + 0.02, 0.13) |> Sprite.moveY(-0.065),
            ]) |> Sprite.move(middleOf(col), floor * rise))
        |> Sprite.group)
    |> Sprite.group

// The way from a foe to the F, in degrees.
let towards = (m: Model, at: Input.point2): Angle.t =>
  Angle.radians(Math.atan2(heightOf(m) + 0.95 - at.y, m.x - at.x))

let foePicture = (m: Model, f: Foe): Sprite.t =>
  let at = placeOf(f, m.clock) in
  let barrel = (long: float, thick: float): Sprite.t =>
    Sprite.group([
      Sprite.rectangle(ink, long + 0.12, thick + 0.12) |> Sprite.moveX(long / 2.0),
      Sprite.rectangle(amber, long, thick) |> Sprite.moveX(long / 2.0),
    ]) |> Sprite.rotate(towards(m, at)) in
  let look =
    match f.kind with
    | Runner =>
      let stride = Math.sin(m.clock * 11.0) * 0.28 in
      Sprite.group([
        Sprite.line(wine, 0.2, { x: 0.0, y: -0.25 }, { x: stride, y: -0.9 }),
        Sprite.line(wine, 0.2, { x: 0.0, y: -0.25 }, { x: 0.0 - stride, y: -0.9 }),
        Sprite.rectangle(ink, 0.78, 0.92) |> Sprite.moveY(0.08),
        Sprite.rectangle(pink, 0.66, 0.8) |> Sprite.moveY(0.08),
        Sprite.rectangle(ink, 0.66, 0.5) |> Sprite.moveY(0.68),
        Sprite.rectangle(pink, 0.54, 0.38) |> Sprite.moveY(0.68),
        Sprite.rectangle(white, 0.4, 0.1) |> Sprite.moveY(0.7),
        barrel(0.7, 0.14),
      ])
    | Turret =>
      Sprite.group([
        barrel(1.0, 0.24),
        Sprite.circle(ink, 0.62),
        Sprite.circle(wine, 0.55),
        Sprite.circle(pink, 0.32),
        Sprite.rectangle(wine, 1.5, 0.3) |> Sprite.moveY(-0.45),
      ])
    | Drone =>
      let wing = Math.sin(m.clock * 40.0) * 0.12 in
      Sprite.group([
        Sprite.line(ice, 0.07, { x: -0.9, y: 0.42 + wing }, { x: 0.9, y: 0.42 - wing }) |> Sprite.opacity(0.7),
        Sprite.polygon(ink, [{ x: -0.78, y: 0.05 }, { x: 0.0, y: 0.5 }, { x: 0.78, y: 0.05 }, { x: 0.0, y: -0.5 }]),
        Sprite.polygon(pink, [{ x: -0.62, y: 0.05 }, { x: 0.0, y: 0.38 }, { x: 0.62, y: 0.05 }, { x: 0.0, y: -0.38 }]),
        Sprite.circle(amber, 0.16),
      ])
    | Core =>
      let left = Math.clamp01(1.0 - hitsOn(m, f) / healthOf(Core)) in
      let beat = 0.9 + 0.1 * Math.sin(m.clock * 7.0) in
      Sprite.group([
        Sprite.rectangle(ink, 3.5, 4.3) |> Sprite.moveY(0.1),
        Sprite.rectangle(wine, 3.2, 4.0) |> Sprite.moveY(0.1),
        Sprite.circle(ink, 1.4),
        Sprite.circle(Color.rgb(1.0, 0.24 + 0.5 * left, 0.62 * left), 1.2 * beat),
        Sprite.circle(white, 0.5 * beat),
        // What is left of it.
        Sprite.rectangle(ink, 3.2, 0.36) |> Sprite.moveY(2.5),
        if left > 0.0 then Sprite.rectangle(amber, 3.0 * left, 0.2) |> Sprite.move(1.5 * left - 1.5, 2.5) else Sprite.blank(),
      ])
    | Capsule =>
      Sprite.group([
        Sprite.circle(ink, 0.72), Sprite.circle(amber, 0.62), Sprite.circle(ink, 0.5),
        Sprite.text(amber, 0.75, "S") |> Sprite.nearest,
      ]) |> Sprite.moveY(0.12 * Math.sin(m.clock * 4.0)) in
  look |> Sprite.move(at.x, at.y)

// The Functor mark, as convex pieces, 100 units tall, its foot at 0. The arm is
// apart, with the shoulder at its middle left.
let mark = [
  [{ x: -24.0, y: 75.4 }, { x: 0.8, y: 100.0 }, { x: 1.2, y: 81.6 }, { x: -24.0, y: 56.4 }],
  [{ x: 0.8, y: 100.0 }, { x: 29.6, y: 100.0 }, { x: 11.4, y: 81.6 }, { x: 1.2, y: 81.6 }],
  [{ x: -24.0, y: 52.3 }, { x: -6.5, y: 69.5 }, { x: -6.5, y: 13.5 }, { x: -24.0, y: 0.0 }],
]
let arm = [{ x: 0.0, y: 7.3 }, { x: 26.6, y: 7.3 }, { x: 12.0, y: -7.3 }, { x: 0.0, y: -7.3 }]
let small = 0.019

// The F leans the way it runs. Its arm turns to where it shoots, and kicks.
let hero = (m: Model): Sprite.t =>
  let way = aimOf(m) in
  let flip = if way.x < 0.0 then -1.0 else 1.0 in
  let lean = Math.clamp(-12.0, 12.0, m.vx * -1.4) in
  let bob = if m.air < 0.05 then Math.abs(Math.sin(m.x * 1.7)) * 0.16 else 0.0 in
  let kick = 6.0 * Math.clamp01(m.cool * fireRate) in
  let turn = Math.atan2(way.y, way.x * flip) * 180.0 / Math.pi - lean * flip in
  let body = (color: Color.t): Sprite.t =>
    mark |> List.map((piece) => Sprite.polygon(color, piece)) |> Sprite.group in
  let armIn = (color: Color.t, size: float): Sprite.t =>
    Sprite.polygon(color, arm) |> Sprite.scale(size) |> Sprite.moveX(0.0 - kick)
      |> Sprite.rotate(Angle.degrees(turn)) |> Sprite.move(-3.3, 55.2) in
  let blink = m.sinceHurt < 2.0 && Math.mod(m.sinceHurt * 10.0, 1.0) < 0.4 in
  if lost(m) then Sprite.blank()
  else
    Sprite.group([
      body(ink) |> Sprite.move(4.0, -3.0),
      body(cyan),
      armIn(ink, 1.6), armIn(white, 1.35),
    ])
      |> Sprite.scaleXY(small * flip, small)
      |> Sprite.rotate(Angle.degrees(lean))
      |> Sprite.opacity(if blink then 0.25 else 1.0)
      |> Sprite.move(m.x, heightOf(m) + bob)

let shotPicture = (s: Shot): Sprite.t =>
  Sprite.group([
    Sprite.rectangle(cyan, 0.75, 0.26),
    Sprite.rectangle(white, 0.6, 0.12),
  ])
    |> Sprite.rotate(Angle.radians(Math.atan2(s.vy, s.vx)))
    |> Sprite.move(s.x, s.y)

let foeShot = Sprite.group([Sprite.circle(ink, 0.34), Sprite.circle(amber, 0.27), Sprite.circle(white, 0.13)])

let burstPicture = (b: Burst): Sprite.t =>
  let t = b.age / 0.45 in
  let bit = (k: float): Sprite.t =>
    let a = k * Math.pi / 4.0 + b.x in
    let far = b.size * (0.3 + 0.9 * t) in
    Sprite.circle(if Math.mod(k, 2.0) == 0.0 then amber else white, 0.22 * b.size * (1.02 - t))
      |> Sprite.move(Math.cos(a) * far, Math.sin(a) * far) in
  Sprite.group([
    Sprite.circle(amber, b.size * (0.35 + 0.4 * t)) |> Sprite.opacity(0.6 * (1.0 - t)),
    List.range(8.0) |> List.map(bit) |> Sprite.group,
  ]) |> Sprite.move(b.x, b.y)

// One line of text, made smaller where the window is too narrow for it. Its dark
// edge keeps it readable over the game.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most * tallOf(m.aspect) / 20.0, wideOf(m.aspect) * 0.92 / Sprite.measure(1.0, words).width) in
  let edge = (x: float, y: float): Sprite.t =>
    Sprite.text(ink, size, words) |> Sprite.move(x * size * 0.12, y * size * 0.12) in
  Sprite.group([
    edge(-1.0, -1.0), edge(-1.0, 1.0), edge(1.0, -1.0), edge(1.0, 1.0),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y * tallOf(m.aspect) / 20.0)

let words = (m: Model): Sprite.t =>
  let over = (title: string, ready: bool): Sprite.t =>
    Sprite.group([line(m, white, 1.7, 5.0, title), if ready then line(m, ice, 0.8, 2.8, "Tap to play again") else Sprite.blank()]) in
  if lost(m) then over("Out of lives", m.sinceHurt > 0.8)
  else if won(m) then over("Cleared", m.wonFor > 0.8)
  else if m.x < init.x + 6.0 && m.hurts == 0.0 then
    Sprite.group([
      line(m, white, 1.5, 5.4, "Run and gun"),
      line(m, ice, 0.7, 3.6, if m.thumbs then "Left thumb runs, flick up to jump" else "A and D run, W jumps, S drops"),
      line(m, ice, 0.7, 2.6, if m.thumbs then "Right thumb aims and shoots" else "The mouse aims and shoots"),
    ])
  else Sprite.blank()

// One small F for each life left.
let livesPicture = (m: Model): Sprite.t =>
  let tall = tallOf(m.aspect) in
  let one = (k: float): Sprite.t =>
    [[{ x: -3.3, y: 62.5 }, { x: 23.3, y: 62.5 }, { x: 8.7, y: 47.9 }, { x: -3.3, y: 47.9 }], ..mark]
      |> List.map((piece) => Sprite.polygon(cyan, piece)) |> Sprite.group
      |> Sprite.scale(0.0006 * tall) |> Sprite.moveX(k * 0.055 * tall) in
  List.range(Math.min(8.0, livesLeft(m))) |> List.map(one) |> Sprite.group
    |> Sprite.move(wideOf(m.aspect) * -0.5 + 0.04 * tall, tall * 0.42)

// The view moves with the F; the level stays where it is.
let draw = (m: Model, tts: float): Frame.t =>
  let tall = tallOf(m.aspect) in
  let wide = wideOf(m.aspect) in
  let view = viewOf(m) in
  let still = Camera2D.create(wide, tall) in
  let seen = foes |> List.filter((f: Foe) => standing(m, f) && Math.abs(f.x - view.x) < wide / 2.0 + 12.0) in
  Frame.create2D(still, sky |> Sprite.scaleXY(wide, tall / 20.0))
    |> Frame.with2D(still |> Camera2D.at(view.x * 0.15, view.y), across(wide, view.x * 0.15, 5.0, hill))
    |> Frame.with2D(still |> Camera2D.at(view.x * 0.4, view.y), across(wide, view.x * 0.4, 3.7, palm))
    |> Frame.with2D(still |> Camera2D.at(view.x, view.y), Sprite.group([
      ground(m),
      seen |> List.map((f) => foePicture(m, f)) |> Sprite.group,
      m.shots |> List.map(shotPicture) |> Sprite.group,
      hero(m),
      m.foeShots |> List.map((s: Shot) => foeShot |> Sprite.move(s.x, s.y)) |> Sprite.group,
      m.bursts |> List.map(burstPicture) |> Sprite.group,
    ]))
    |> Frame.with2D(still, Sprite.group([livesPicture(m), words(m)]))

let invariant = (m: Model): bool =>
  m.hurts >= 0.0 && m.floor >= 0.0 && m.x >= 0.5 && m.x <= Math.max(0.5, endX)

let dt60 = 1.0 / 60.0
// Plays by itself: runs right, jumps gaps and shots, and shoots what is nearest.
let steer = (m: Model): Model =>
  let bodyY = heightOf(m) + shoulder in
  let far = (f: Foe): float => let at = placeOf(f, m.clock) in Math.hypot(at.x - m.x, at.y - bodyY) in
  let targets = foes |> List.filter((f: Foe) => f.kind != Capsule && standing(m, f) && inView(m, f.x, f.y, 0.0)) in
  let target = targets |> List.minBy(far) in
  let blocked = targets |> List.any((f: Foe) => (f.kind == Core || Math.abs(f.y - bodyY) < 1.6) && f.x > m.x - 1.0 && f.x - m.x < 6.0) in
  let gapAhead = not standsOn(m.floor, m.x + 1.0) in
  let shotAhead = m.foeShots |> List.any((s: Shot) => near(s.x, s.y, m.x, bodyY, 2.4)) in
  let onFloor = m.air < 0.05 in
  { m with
      run: if blocked && (not onFloor || not gapAhead) && standsOn(m.floor, m.x) then 0.0 else 1.0,
      sinceJump: if onFloor && (gapAhead || shotAhead) then 0.0 else m.sinceJump,
      shooting: target != Option.None,
      aim: match target with
        | Option.Some(f) => let at = placeOf(f, m.clock) in Along(at.x - m.x, at.y - bodyY)
        | Option.None => Along(1.0, 0.0) }
let play = (seconds: float): Model =>
  List.range(seconds * 60.0) |> List.fold((m: Model, _) => tick(steer(m), dt60, 0.0), init)


let near0 = (a: float, b: float): bool => Math.abs(a - b) < 0.001
let target: Foe = { id: "test", kind: Turret, x: init.x + 5.0, y: 1.0, low: 0.0, high: 0.0 }

let still: Input.snapshot =
  let none = { left: false, right: false, middle: false } in
  {
    heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None, touch: Option.None,
    mouse: { x: 0.0, y: 0.0, surfaceWidth: 160.0, surfaceHeight: 100.0, buttons: none, pressed: none, released: none },
  }

expect invariant(init)
// It stands where it starts, and a jump comes back down to a floor.
expect List.isEmpty(places) || move(init, dt60).y == 0.0
expect (let m = move({ init with sinceJump: 0.0 }, dt60) in jump == 0.0 || (m.y > 0.0 && m.vy > 0.0))
expect landing(init.x, 0.0, start.floor * rise + 1.0) == Option.Some(start.floor) || List.isEmpty(places)
// Shots leave from the tip of the arm, the way it points.
expect (
  let m = fire({ init with aim: Along(0.0, 2.0), shooting: true }, dt60) in
  let up = shoot(0.0, 0.0, aimOf(m), 10.0, [0.0]) |> List.head |> Option.defaultValue({ x: 9.0, y: 9.0, vx: 9.0, vy: 9.0 }) in
  near0(up.vx, 0.0) && near0(up.vy, 10.0)
    && (m.shots |> List.all((s: Shot) => near0(s.x, m.x) && near0(s.y, heightOf(m) + shoulder + armLength)))
)
// A shot counts on a foe once, however fast it goes, and only in view.
expect (
  let at = (x: float, vx: float): Model =>
    foeStep({ init with eyeX: init.x, shots: [{ x: x, y: 1.0, vx: vx, vy: 0.0 }] }, target, dt60) in
  let away = foeStep({ init with eyeX: init.x + 90.0 }, { target with x: init.x }, dt60) in
  hitsOn(at(target.x, 10.0), target) == 1.0 && hitsOn(at(target.x + 5.0, 600.0), target) == 1.0
    && hitsOn(at(target.x - 3.0, 10.0), target) == 0.0 && List.isEmpty(at(target.x, 10.0).shots)
    && (endX < 60.0 || away.hurts == 0.0)
)
// The arm stops kicking when it is over.
expect tick({ init with hurts: 1000.0, sinceHurt: 1.0, cool: 0.1 }, dt60, 0.0).cool == 0.0
// Being hurt takes one life, then nothing does for a moment.
expect won(init) || (let m = hurt(init) in m.hurts == 1.0 && hurt(m).hurts == 1.0 && not m.spread)
// After a fall it comes back over a floor.
expect (
  let m = comeBack({ init with floor: 0.0, y: -6.0 }) in
  lost(m) || List.isEmpty(places) || standsOn(m.floor, m.x)
)
// Whatever is changed above, it plays on.
expect invariant(play(12.0))
// The left thumb runs and jumps, the right one aims and shoots, and the mouse
// events a browser adds after a touch do nothing.
expect (
  let none = { left: false, right: false, middle: false } in
  let see = (touches: List<Input.touchPoint>, pressed: List<Input.touchPoint>): Input.snapshot => {
    heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None,
    mouse: { x: 150.0, y: 10.0, surfaceWidth: 160.0, surfaceHeight: 100.0, buttons: { none with left: true }, pressed: { none with left: true }, released: none },
    touch: Option.Some({ touches: touches, pressed: pressed, released: [] }),
  } in
  let left = (x: float, y: float): Input.touchPoint => { id: 1.0, x: x, y: y } in
  let right: Input.touchPoint = { id: 2.0, x: 120.0, y: 20.0 } in
  let down = sampledInput(init, see([left(30.0, 60.0)], [left(30.0, 60.0)])) in
  let ran = sampledInput(down, see([left(45.0, 60.0), right], [right])) in
  let flicked = sampledInput(ran, see([left(45.0, 45.0), right], [])) in
  // From anywhere on its side, dragging the right thumb left shoots left.
  let turned = sampledInput(ran, see([{ right with x: 105.0 }], [])) in
  let lifted = sampledInput({ flicked with sinceTouch: 0.1 }, see([], [])) in
  down.run == 0.0 && ran.run == 1.0 && ran.shooting && ran.sinceJump > 0.0
    && ran.aim == Pointer(0.25 * wideOf(1.6), 0.3 * tallOf(1.6))
    && flicked.sinceJump == 0.0 && lifted.run == 0.0 && not lifted.shooting
    && aimOf(turned) == { x: -1.0, y: 0.0 }
)
// The finger that starts it over goes on to run.
expect (
  let none = { left: false, right: false, middle: false } in
  let see = (x: float, pressed: bool): Input.snapshot =>
    let finger: Input.touchPoint = { id: 1.0, x: x, y: 60.0 } in
    {
      heldKeys: [], pressedKeys: [], releasedKeys: [], xr: Option.None, gamepad: Option.None,
      mouse: { x: 0.0, y: 0.0, surfaceWidth: 160.0, surfaceHeight: 100.0, buttons: none, pressed: none, released: none },
      touch: Option.Some({ touches: [finger], pressed: if pressed then [finger] else [], released: [] }),
    } in
  let m = sampledInput(sampledInput({ init with hurts: 1000.0, sinceHurt: 2.0 }, see(30.0, true)), see(45.0, false)) in
  m.hurts == 0.0 && m.run == 1.0
)
// The level can end behind it after an edit, and what it hit may be gone.
expect (
  let m = sampledInput({ init with x: endX + 50.0 }, still) in
  let kept = foes |> List.map((f: Foe) => (f.id, 0.0)) |> Map.fromList in
  let after = tick({ m with hits: Map.insert("gone", 9.0, kept) }, dt60, 0.0) in
  invariant(m) && not Map.member("gone", after.hits) && (foes |> List.all((f: Foe) => Map.member(f.id, after.hits)))
)
// A click that is over within one step waits for the gun and goes where it pointed,
// wherever the arrows turn the arm meanwhile.
expect (
  let over = { still.mouse with x: 160.0, y: 50.0 } in
  let m = sampledInput({ init with aim: Along(-1.0, 0.0), cool: 0.05 }, { still with mouse: { over with pressed: { left: true, right: false, middle: false } } }) in
  let on = (n: Model): Model => fire(sampledInput(n, { still with mouse: over, heldKeys: [Key.Left] }), dt60) in
  let turned = on(m) in
  let shot = List.range(5.0) |> List.fold((n, _) => on(n), turned) in
  let aimed = fire({ m with cool: 0.0, shooting: true }, dt60) in
  m.aim == Pointer(0.5 * wideOf(1.6), 0.0) && turned.aim == Along(-1.0, 0.0)
    && List.isEmpty(turned.shots) && shot.shots == aimed.shots
    // Another fire key held on doesn't change where it goes.
    && fire({ turned with cool: 0.0, shooting: true }, dt60).shots == aimed.shots
    && shot.waiting == Option.None && sampledInput(init, still).waiting == Option.None
)
// Of two fingers that land on one side, the one that stays down keeps the job,
// and a finger that lands on the other side under an old id gets a new one.
expect (
  let see = (touches: List<Input.touchPoint>, pressed: List<Input.touchPoint>): Input.snapshot =>
    { still with touch: Option.Some({ touches: touches, pressed: pressed, released: [] }) } in
  let at = (id: float, x: float): Input.touchPoint => { id: id, x: x, y: 60.0 } in
  let two = sampledInput(init, see([at(2.0, 30.0)], [at(1.0, 20.0), at(2.0, 30.0)])) in
  let swapped = sampledInput(two, see([at(2.0, 120.0)], [at(2.0, 120.0)])) in
  // The one that waited takes over when the first lifts, before a new tap.
  let both = sampledInput(init, see([at(1.0, 30.0), at(2.0, 30.0)], [at(1.0, 30.0), at(2.0, 30.0)])) in
  let handed = (touches: List<Input.touchPoint>): Model =>
    sampledInput(sampledInput(both, see(touches, [at(3.0, 20.0)])), see([at(2.0, 45.0)], [])) in
  // Down on one side and over to the other within a step, it gets one job.
  let crossed = sampledInput(init, see([at(4.0, 90.0)], [at(4.0, 60.0)])) in
  handed([at(2.0, 30.0)]).run == 1.0 && handed([at(3.0, 20.0), at(2.0, 30.0)]).run == 1.0
    && crossed.thumb == Option.None && crossed.shooting
    && sampledInput(two, see([at(2.0, 45.0)], [])).run == 1.0
    && swapped.run == 0.0 && swapped.thumb == Option.None && swapped.shooting
)
