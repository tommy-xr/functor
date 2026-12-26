// Stack: tap, click or press Space to drop the block. What hangs over is lost.
// Change a number and the game follows as you type.
let speed = 3.6
let faster = 0.05
let size = 2.8
let thick = 0.5
let perfect = 0.12
let colorStep = 0.06

type Phase =
  | Ready
  | Playing
  | Over

// `x` and `z` are the middle of the block, `w` and `d` how wide and deep it is.
// All four are parts of `size`, so changing it resizes the whole tower.
type Block = { x: float, z: float, w: float, d: float }
// A piece that was cut off, falling since `at` seconds into the game.
type Scrap = { block: Block, level: float, at: float, away: float, alongX: bool }

// `tower` has the newest block first. `slid` is how far the moving block has
// come, and `streak` how many blocks in a row landed exactly.
type Model = {
  phase: Phase,
  tower: List<Block>,
  scraps: List<Scrap>,
  slid: float,
  streak: float,
  best: float,
  time: float,
  since: float,
  sinceTouch: float,
  eye: float,
  aspect: float,
}

let base: Block = { x: 0.0, z: 0.0, w: 1.0, d: 1.0 }
// How far from the middle a block turns back: always far enough to miss.
let reach = Math.max(4.2, size * 1.5)

let init: Model = {
  phase: Ready, tower: [base], scraps: [], slid: 0.0, streak: 0.0, best: 0.0,
  time: 0.0, since: 0.0, sinceTouch: 10.0, eye: 0.0, aspect: 1.6,
}

let score = (m: Model): float => List.length(m.tower) - 1.0
let top = (m: Model): Block => m.tower |> List.head |> Option.defaultValue(base)
// Blocks take turns coming from the left and from the back.
let alongX = (m: Model): bool => Math.mod(score(m), 2.0) == 0.0

// Back and forth between -reach and reach, starting at -reach.
let slide = (slid: float): float =>
  let t = Math.mod(slid, reach * 4.0) in
  if t < reach * 2.0 then t - reach else reach * 3.0 - t

// The block that is moving: as big as the top one, on its own line.
let moving = (m: Model): Block =>
  let under = top(m) in
  let at = slide(m.slid) / Math.max(0.1, size) in
  if alongX(m) then { under with x: at } else { under with z: at }

let start = (m: Model): Model =>
  { init with phase: Playing, best: m.best, aspect: m.aspect, sinceTouch: m.sinceTouch }

let drop = (m: Model): Model =>
  let under = top(m) in
  let block = moving(m) in
  let x = alongX(m) in
  let off = if x then block.x - under.x else block.z - under.z in
  let across = if x then under.w else under.d in
  let left = across - Math.abs(off) in
  let away = if off < 0.0 then -1.0 else 1.0 in
  let scrap = (piece: Block): Scrap =>
    { block: piece, level: List.length(m.tower), at: m.time, away: away, alongX: x } in
  if left <= 0.0 then
    { m with phase: Over, since: 0.0, scraps: [scrap(block), ..m.scraps] }
  else
    let exact = Math.abs(off) * size <= perfect in
    // The part that rests on the block below, and the part that doesn't.
    let kept =
      if exact then under
      else if x then { under with x: under.x + off / 2.0, w: left }
      else { under with z: under.z + off / 2.0, d: left } in
    let over = Math.abs(off) in
    let cut =
      if x then { block with x: under.x + away * (across + over) / 2.0, w: over }
      else { block with z: under.z + away * (across + over) / 2.0, d: over } in
    let next = {
      m with
        tower: [kept, ..m.tower],
        scraps: if exact then m.scraps else [scrap(cut), ..m.scraps],
        streak: if exact then m.streak + 1.0 else 0.0,
        slid: 0.0,
        since: 0.0
    } in
    { next with best: Math.max(m.best, score(next)) }

let press = (m: Model): Model =>
  match m.phase with
  | Ready => start(m)
  | Playing => drop(m)
  // A moment to see the tower before a tap starts over.
  | Over => if m.since < 0.6 then m else start(m)

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let (touched, touching) =
    match snapshot.touch with
    | Option.Some(touch) =>
      (not List.isEmpty(touch.pressed),
       not (List.isEmpty(touch.touches) && List.isEmpty(touch.released)))
    | Option.None => (false, false) in
  // Browsers follow a tap with a click. Only the tap counts.
  let clicked = snapshot.mouse.pressed.left && m.sinceTouch > 0.6 in
  let keyed = snapshot.pressedKeys |> List.any((k) => k == Key.Space || k == Key.Enter) in
  let wide = snapshot.mouse.surfaceWidth in
  let tall = snapshot.mouse.surfaceHeight in
  let seen = {
    m with
      aspect: if wide > 0.0 && tall > 0.0 then wide / tall else m.aspect,
      sinceTouch: if touched || touching then 0.0 else m.sinceTouch
  } in
  if touched || clicked || keyed then press(seen) else seen

let tick = (m: Model, dt: float, tts: float): Model =>
  let pace = speed * (1.0 + faster * score(m)) in
  {
    m with
      time: m.time + dt,
      since: m.since + dt,
      sinceTouch: m.sinceTouch + dt,
      slid: if m.phase == Playing then m.slid + pace * dt else m.slid,
      eye: Math.lerp(score(m) * thick, Math.min(1.0, dt * 5.0), m.eye),
      scraps: m.scraps |> List.filter((s: Scrap) => m.time - s.at < 2.0)
  }

// Pictures

type Rgb = { r: float, g: float, b: float }
let toColor = (c: Rgb): Color.t => Color.rgb(c.r, c.g, c.b)
let mix = (t: float, a: Rgb, b: Rgb): Rgb =>
  { r: Math.lerp(b.r, t, a.r), g: Math.lerp(b.g, t, a.g), b: Math.lerp(b.b, t, a.b) }

let night: Rgb = { r: 0.05, g: 0.03, b: 0.16 }
let ink = Color.rgb(0.03, 0.015, 0.08)
let white = Color.rgb(0.97, 0.96, 1.0)
let ice = Color.rgb(0.82, 0.99, 1.0)
let amber = Color.rgb(0.98, 0.72, 0.36)

// The tower's colours, from the bottom up and round again.
let stops: List<Rgb> = [
  { r: 0.20, g: 0.86, b: 0.95 },
  { r: 0.36, g: 0.42, b: 0.98 },
  { r: 0.72, g: 0.28, b: 0.95 },
  { r: 1.00, g: 0.25, b: 0.66 },
  { r: 1.00, g: 0.52, b: 0.36 },
  { r: 0.98, g: 0.80, b: 0.38 },
  { r: 1.00, g: 0.46, b: 0.50 },
  { r: 0.62, g: 0.30, b: 0.92 },
]
let paint = (level: float): Rgb =>
  let count = List.length(stops) in
  let at = Math.mod(level * colorStep, 1.0) * count in
  let i = Math.floor(at) in
  let stop = (n: float): Rgb =>
    stops |> List.nth(Math.mod(n, count)) |> Option.defaultValue(night) in
  mix(at - i, stop(i), stop(i + 1.0))

let slab = (b: Block, level: float, c: Rgb): Scene.t =>
  Scene.cube()
    |> Scene.scaleXYZ(b.w * size, thick, b.d * size)
    |> Scene.lit(toColor(c))
    |> Scene.translate(Vec3.make(b.x * size, level * thick, b.z * size))

// Under the first block the tower fades into the night.
let roots =
  List.range(16.0)
    |> List.map((i) => slab(base, 0.0 - i - 1.0, mix((i + 1.0) / 16.0, paint(0.0), night)))
    |> Scene.group

let falling = (time: float, s: Scrap): Scene.t =>
  let t = time - s.at in
  let turn = s.away * t * 110.0 in
  let slip = s.away * t * 1.4 in
  let piece =
    Scene.cube()
      |> Scene.scaleXYZ(s.block.w * size, thick, s.block.d * size)
      |> Scene.lit(toColor(paint(s.level))) in
  (if s.alongX then piece |> Scene.rotateZ(Angle.degrees(0.0 - turn)) else piece |> Scene.rotateX(Angle.degrees(turn)))
    |> Scene.translate(Vec3.make(
      s.block.x * size + (if s.alongX then slip else 0.0),
      s.level * thick - 7.0 * t * t,
      s.block.z * size + (if s.alongX then 0.0 else slip)))

// A white rim that spreads from a block that landed exactly.
let ring = (m: Model): Scene.t =>
  let t = m.since / 0.45 in
  if m.streak == 0.0 || t >= 1.0 || m.phase != Playing then Scene.group([])
  else
    let b = top(m) in
    let wide = 0.25 + t * 0.7 in
    Scene.cube()
      |> Scene.scaleXYZ(b.w * size + wide, 0.03, b.d * size + wide)
      |> Scene.emissive(white)
      |> Scene.opacity(0.8 * (1.0 - t))
      |> Scene.translate(Vec3.make(b.x * size, score(m) * thick - thick / 2.0, b.z * size))

// One line of text, made smaller where the window is too narrow for it.
let line = (m: Model, color: Color.t, most: float, y: float, words: string): Sprite.t =>
  let size = Math.min(most, 20.0 * m.aspect * 0.92 / Sprite.measure(1.0, words).width) in
  Sprite.group([
    Sprite.text(ink, size, words) |> Sprite.move(size * 0.07, 0.0 - size * 0.09),
    Sprite.text(color, size, words),
  ])
    |> Sprite.nearest
    |> Sprite.moveY(y)

let words = (m: Model): Sprite.t =>
  let count = line(m, white, 2.4, 7.0, Text.fixed(score(m), 0.0)) in
  match m.phase with
  | Ready => Sprite.group([line(m, white, 1.9, 6.8, "Stack"), line(m, ice, 0.75, -7.6, "Tap to start")])
  | Playing =>
    if m.streak > 1.0 then
      Sprite.group([count, line(m, amber, 0.75, 4.9, $"{Text.fixed(m.streak, 0.0)} in a row")])
    else count
  | Over =>
    Sprite.group([
      count,
      line(m, amber, 0.85, 4.8, $"Best {Text.fixed(m.best, 0.0)}"),
      if m.since > 0.6 then line(m, ice, 0.75, -7.6, "Tap to try again") else Sprite.blank(),
    ])

let draw = (m: Model, tts: float): Frame.t =>
  // Step back on a narrow window, and at the end to show the whole tower.
  let narrow = Math.max(1.0, 1.15 / m.aspect) in
  let calm = if m.phase == Over then Math.smoothstep(0.0, 0.8, m.since) else 0.0 in
  let back = narrow * (1.0 + calm * (0.2 + m.eye * 0.085)) in
  let look = m.eye * (1.0 - calm * 0.35) + calm * 0.8 in
  let camera =
    Camera3D.lookAt(
      Vec3.make(7.0 * back, look + 6.6 * back, 7.0 * back),
      Vec3.make(0.0, look - 0.4, 0.0))
      // Far enough to see all of a tall tower.
      |> Camera3D.clip(0.1, 2000.0) in
  let blocks =
    m.tower |> List.indexedMap((i: float, b: Block) => let level = score(m) - i in slab(b, level, paint(level))) in
  let next =
    if m.phase == Playing then slab(moving(m), score(m) + 1.0, paint(score(m) + 1.0))
    else Scene.group([]) in
  Frame.createLit(
    camera,
    Scene.group([
      roots, Scene.group(blocks), next, ring(m),
      Scene.group(m.scraps |> List.map((s) => falling(m.time, s))),
    ]),
    [
      Light.ambient(Color.rgb(0.40, 0.36, 0.52)),
      Light.directional(Vec3.make(-0.45, -1.0, -0.2), Color.rgb(1.0, 0.96, 0.92), 0.85),
    ])
    |> Frame.withClearColor(toColor(night))
    |> Frame.with2D(Camera2D.create(20.0 * m.aspect, 20.0), words(m))

// Every point is a block, and no block is wider than the one it rests on.
let invariant = (m: Model): bool =>
  let b = top(m) in
  b.w > 0.0 && b.d > 0.0 && b.w <= 1.0 && b.d <= 1.0 && m.best >= score(m)

// Drops each block `late` past the middle.
let place = (late: float, m: Model): Model =>
  let under = top(m) in
  drop({ m with slid: reach + (if alongX(m) then under.x else under.z) * size + late })
let build = (blocks: float, late: float): Model =>
  List.range(blocks) |> List.fold((m, _) => place(late, m), start(init))
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.0001

expect invariant(init)
expect slide(0.0) == 0.0 - reach
expect near(slide(reach), 0.0) && near(slide(reach * 3.0), 0.0)
expect score(build(10.0, 0.0)) == 10.0
// Landing exactly keeps the block whole and counts; being late cuts that much off.
expect top(build(6.0, perfect / 2.0)) == base && build(6.0, perfect / 2.0).streak == 6.0
let late = (perfect + size) / 2.0
expect perfect >= size || near(top(build(1.0, late)).w * size, size - late)
expect perfect >= size || near(top(build(2.0, late)).d * size, size - late)
expect perfect >= size || build(1.0, late).streak == 0.0
expect build(1.0, size + 0.2).phase == Over
expect score(build(1.0, size + 0.2)) == 0.0
// A tap right after a miss doesn't start over, and a later one does.
expect press({ init with phase: Over, since: 0.1 }).phase == Over
expect press({ init with phase: Over, since: 1.0 }).phase == Playing
