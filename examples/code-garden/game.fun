// Code garden: each line is a plant, from the ground up.
// Change a word and that plant regrows. Add a line and a new one sprouts.
let sprig = [Stem, Flower(Gold)]
let garden = [
  [Stem, Leaf, Stem, Leaf, Stem, Flower(Pink)],
  [Again(6.0, [Stem, Leaf]), Bud],
  [Stem, Stem, Left(sprig), Right(sprig), Stem, Bud],
  [Again(4.0, [Stem, Left([Leaf]), Right([Leaf])]), Flower(Cyan)],
  [Again(3.0, [Stem, Left(sprig), Right(sprig)]), Flower(Cyan)],
  [Stem, Left([Stem, Leaf, Bud]), Stem, Flower(Pink)],
]
let stemLength = 2.1
let bend = 34.0
let wind = 1.0
let growth = 2.2

type Paint =
  | Pink
  | Gold
  | Cyan

// The words a plant can be made of, from the ground up. Left and Right grow a
// branch, and Again repeats its list.
type Part =
  | Stem
  | Leaf
  | Bud
  | Flower(paint: Paint)
  | Left(parts: List<Part>)
  | Right(parts: List<Part>)
  | Again(times: float, parts: List<Part>)

// `parts` is the recipe spelled out, with how far each part has opened. `place`
// is where it stands in the row. `lean` and `spread` (degrees) are springs: what
// the breeze and `bend` pull on.
type Growing = { part: Part, open: float }
type Spring = { at: float, speed: float }
type Plant = {
  recipe: List<Part>,
  parts: List<Growing>,
  place: float,
  lean: Spring,
  spread: Spring,
}

// A push that travels out from `from` along the row.
type Ripple = { from: float, reach: float, push: float }

type Model = {
  plants: List<Plant>,
  ripples: List<Ripple>,
  time: float,
  sinceTouch: float,
  aspect: float,
}

let height = 20.0
let floor = -8.2

// Recipes

// The most parts one list can spell out to: more would only slow the game.
let most = 60.0

// The same recipe with every Again written out.
let spelled = (parts: List<Part>): List<Part> =>
  parts
    |> List.concatMap((part) =>
      match part with
      | Again(times, inner) =>
        let once = spelled(inner) in
        List.range(Math.min(times, most)) |> List.concatMap((_) => once)
      | Left(inner) => [Left(spelled(inner))]
      | Right(inner) => [Right(spelled(inner))]
      | _ => [part])
    |> List.take(most)

// How far a part opens before the next one starts.
let takes = (part: Part): float =>
  match part with
  | Stem => 1.0
  | Leaf => 0.2
  | _ => 0.0

// How many items two lists share from the start.
let shared = (xs, ys): float =>
  let (count, _) =
    List.zip(ys, xs)
      |> List.fold((soFar, pair) =>
        let (count, same) = soFar in
        let (x, y) = pair in
        if same && x == y then (count + 1.0, true) else (count, false), (0.0, true)) in
  count

// The plant with a new recipe: what comes before the first change stays as it
// is, and the rest starts over.
let regrown = (p: Plant, recipe: List<Part>): Plant =>
  let parts = spelled(recipe) in
  let same = shared(p.parts |> List.map((g: Growing) => g.part), parts) in
  let fresh = parts |> List.drop(same) |> List.map((part): Growing => { part: part, open: 0.0 }) in
  { p with recipe: recipe, parts: p.parts |> List.take(same) |> List.append(fresh) }

let seed = (place: float, recipe: List<Part>): Plant =>
  regrown({
    recipe: [], parts: [], place: place,
    lean: { at: 0.0, speed: 0.0 }, spread: { at: bend, speed: 0.0 },
  }, recipe)

let init: Model = {
  plants: garden |> List.indexedMap(seed),
  ripples: [], time: 0.0, sinceTouch: 10.0, aspect: 1.6,
}

// The plants for the lines as they are now. The lines above and below an edit
// keep their plants, and lines added between them are seeds.
let tended = (plants: List<Plant>, lines: List<List<Part>>): List<Plant> =>
  let was = recipes(plants) in
  let before = List.length(was) in
  let now = List.length(lines) in
  let above = shared(was, lines) in
  let below =
    Math.min(Math.min(before, now) - above, shared(List.reverse(was), List.reverse(lines))) in
  lines |> List.indexedMap((i, recipe) =>
    let old =
      if i >= now - below then plants |> List.nth(i - now + before)
      else if i < before - below then plants |> List.nth(i)
      else Option.None in
    match old with
    | Option.Some(p) => regrown(p, recipe)
    | Option.None => seed(i, recipe))

let recipes = (plants: List<Plant>): List<List<Part>> =>
  plants |> List.map((p: Plant) => p.recipe)

let pulled = (s: Spring, to: float, stiff: float, damp: float, dt: float): Spring =>
  let speed = s.speed + ((to - s.at) * stiff - s.speed * damp) * dt in
  { at: s.at + speed * dt, speed: speed }

// Each part opens once the one before it has opened far enough.
let opened = (parts: List<Growing>, more: float): List<Growing> =>
  let (_, all) =
    parts |> List.fold((soFar, g: Growing) =>
      let (ready, done) = soFar in
      let next = if ready then { g with open: Math.max(0.0, g.open + more) } else g in
      (ready && g.open >= takes(g.part), done |> List.cons(next)), (true, [])) in
  List.reverse(all)

let rippleSpeed = 5.0

let tick = (was: Model, dt: float, tts: float): Model =>
  let changed = recipes(was.plants) != garden in
  let plants = if changed then tended(was.plants, garden) else was.plants in
  // An edit sends a ripple out from the first line it changed.
  let edits =
    if changed then [{ from: shared(recipes(was.plants), garden), reach: 0.0, push: 60.0 }] else [] in
  let ripples =
    was.ripples |> List.append(edits)
      |> List.map((r: Ripple) => { r with reach: r.reach + rippleSpeed * dt })
      |> List.filter((r: Ripple) => r.reach < 12.0) in
  let grow = (i: float, p: Plant): Plant =>
    // The ripples whose edge passes the plant in this step.
    let push =
      ripples
        |> List.map((r: Ripple) =>
          let away = p.place - r.from in
          let far = Math.abs(away) in
          if far < r.reach && far >= r.reach - rippleSpeed * dt then
            r.push * (if away < 0.0 then 1.0 else -1.0) / (1.0 + far * 0.4)
          else 0.0)
        |> List.sum in
    // Each plant follows its neighbour, so a new `bend` runs along the row.
    let to =
      if i == 0.0 then bend
      else plants |> List.nth(i - 1.0) |> Option.map((q: Plant) => q.spread.at)
        |> Option.defaultValue(bend) in
    {
      p with
        place: p.place + (i - p.place) * Math.min(1.0, dt * 5.0),
        parts: opened(p.parts, growth * dt),
        lean: pulled({ p.lean with speed: p.lean.speed + push }, 0.0, 40.0, 3.0, dt),
        spread: pulled(p.spread, to, 90.0, 11.0, dt)
    } in
  {
    was with
      plants: plants |> List.indexedMap(grow),
      ripples: ripples,
      time: was.time + dt,
      sinceTouch: was.sinceTouch + dt
  }

let wideOf = (m: Model): float => height * m.aspect
let stepOf = (m: Model): float =>
  Math.min(5.2, wideOf(m) * 0.94 / Math.max(1.0, List.length(m.plants)))
// Smaller where the row is tight, as on a phone.
let sizeOf = (m: Model): float => Math.clamp(0.55, 1.0, stepOf(m) / 2.7)
let middle = (m: Model): float => (List.length(m.plants) - 1.0) / 2.0
// How much a plant shrinks to stay under the top of the window.
let fit = (p: Plant): float =>
  let tall =
    p.parts |> List.filter((g: Growing) => g.part == Stem)
      |> List.map((g: Growing) => stemLength * Math.smoothstep(0.0, 1.0, g.open)) |> List.sum in
  Math.min(1.0, 15.5 / Math.max(1.0, tall))

// A tap sends a breeze out from the finger.
let tapped = (m: Model, x: float): Model =>
  { m with ripples: m.ripples |> List.append([{ from: x / stepOf(m) + middle(m), reach: 0.0, push: 85.0 }]) }

let sampledInput = (m: Model, snapshot: Input.snapshot): Model =>
  let wide = snapshot.mouse.surfaceWidth in
  let tall = snapshot.mouse.surfaceHeight in
  let (landed, touching) =
    match snapshot.touch with
    | Option.Some(touch) =>
      (touch.pressed |> List.map((t) => t.x),
       not (List.isEmpty(touch.touches) && List.isEmpty(touch.released)))
    | Option.None => ([], false) in
  // Browsers follow a tap with a click. Only the tap counts.
  let clicked =
    if snapshot.mouse.pressed.left && m.sinceTouch > 0.6 then [snapshot.mouse.x] else [] in
  let seen = {
    m with
      aspect: if wide > 0.0 && tall > 0.0 then wide / tall else m.aspect,
      sinceTouch: if touching || not List.isEmpty(landed) then 0.0 else m.sinceTouch
  } in
  landed |> List.append(clicked)
    |> List.fold((g, x) => tapped(g, (x / Math.max(1.0, wide) - 0.5) * wideOf(g)), seen)

// Pictures

let ink = Color.rgb(0.03, 0.02, 0.09)
let stalk = Color.rgb(0.10, 0.55, 0.50)
let light = Color.rgb(0.30, 0.93, 0.76)
let leafDark = Color.rgb(0.06, 0.40, 0.42)
let white = Color.rgb(1.0, 0.97, 0.90)

let paints = (paint: Paint): (Color.t, Color.t) =>
  match paint with
  | Pink => (Color.rgb(1.0, 0.26, 0.70), Color.rgb(0.62, 0.10, 0.52))
  | Gold => (Color.rgb(1.0, 0.76, 0.32), Color.rgb(0.82, 0.38, 0.18))
  | Cyan => (Color.rgb(0.42, 0.92, 1.0), Color.rgb(0.14, 0.44, 0.78))

let ring = (count: float, one: Sprite.t): Sprite.t =>
  List.range(count)
    |> List.map((k) => one |> Sprite.rotate(Angle.degrees(k * 360.0 / count)))
    |> Sprite.group

let flowerIn = (paint: Paint): Sprite.t =>
  let (bright, deep) = paints(paint) in
  let petal = (color: Color.t, long: float): Sprite.t =>
    Sprite.circle(color, 0.3) |> Sprite.scaleXY(1.0, long) |> Sprite.moveY(0.3 * long + 0.12) in
  Sprite.group([
    Sprite.circle(bright, 1.9) |> Sprite.opacity(0.07),
    Sprite.circle(bright, 1.35) |> Sprite.opacity(0.08),
    ring(6.0, petal(deep, 1.95)) |> Sprite.rotate(30deg),
    ring(6.0, petal(bright, 1.7)),
    Sprite.circle(white, 0.27),
  ])
let pinkFlower = flowerIn(Pink)
let goldFlower = flowerIn(Gold)
let cyanFlower = flowerIn(Cyan)
let flowerOf = (paint: Paint): Sprite.t =>
  match paint with
  | Pink => pinkFlower
  | Gold => goldFlower
  | Cyan => cyanFlower

let bud =
  Sprite.group([
    Sprite.circle(light, 0.7) |> Sprite.opacity(0.1),
    Sprite.circle(leafDark, 0.3) |> Sprite.scaleXY(0.9, 1.5) |> Sprite.moveY(0.3),
    Sprite.circle(light, 0.2) |> Sprite.scaleXY(0.8, 1.6) |> Sprite.moveY(0.4),
  ])

// Points right from where it joins the stem.
let leaf =
  Sprite.group([
    Sprite.polygon(light, [{ x: 0.0, y: 0.0 }, { x: 0.55, y: 0.36 }, { x: 1.1, y: 0.34 }, { x: 1.6, y: 0.0 }]),
    Sprite.polygon(leafDark, [{ x: 0.0, y: 0.0 }, { x: 1.6, y: 0.0 }, { x: 1.05, y: -0.26 }, { x: 0.5, y: -0.24 }]),
  ])

let shown = (open: float, picture: Sprite.t): Sprite.t =>
  if open <= 0.0 then Sprite.blank()
  else picture |> Sprite.scale(Math.smoothstep(0.0, 1.0, open) * (1.0 + 0.25 * Math.sin(Math.min(open, 1.0) * Math.pi)))

// A branch's parts, once the branch itself has opened this far.
let within = (parts: List<Part>, open: float): List<Growing> =>
  let (_, all) =
    parts |> List.fold((soFar, part) =>
      let (left, done) = soFar in
      (left - takes(part), done |> List.append([{ part: part, open: left }])), (open, [])) in
  all

// A branch to the right, a little smaller than what it grows from.
let branch = (parts: List<Part>, open: float, sway: float, spread: float): Sprite.t =>
  picture(within(parts, open), sway, spread)
    |> Sprite.scale(0.84)
    |> Sprite.rotate(Angle.degrees(0.0 - spread))

// Draws a plant from the top down, each part carrying what grows above it.
// `sway` is how far each stem leans, in degrees.
let picture = (parts: List<Growing>, sway: float, spread: float): Sprite.t =>
  // Leaves take turns, right then left.
  let (_, steps) =
    parts |> List.fold((soFar, g: Growing) =>
      let (side, all) = soFar in
      (if g.part == Leaf then 0.0 - side else side,
       all |> List.cons({ part: g.part, open: g.open, side: side })), (1.0, [])) in
  steps |> List.fold((above, step) =>
    if step.open <= 0.0 then above
    else
      match step.part with
      | Stem =>
        let long = stemLength * Math.smoothstep(0.0, 1.0, step.open) in
        Sprite.group([
          Sprite.line(stalk, 0.3, { x: 0.0, y: -0.06 }, { x: 0.0, y: long + 0.06 }),
          Sprite.line(light, 0.1, { x: -0.06, y: -0.06 }, { x: -0.06, y: long + 0.06 }),
          above |> Sprite.moveY(long),
        ])
          |> Sprite.rotate(Angle.degrees(sway))
      | Leaf =>
        Sprite.group([
          leaf |> Sprite.rotate(24deg) |> Sprite.scaleXY(step.side, 1.0) |> shown(step.open * 1.6),
          above,
        ])
      | Bud => Sprite.group([above, bud |> shown(step.open)])
      | Flower(paint) => Sprite.group([above, flowerOf(paint) |> shown(step.open)])
      | Right(inner) => Sprite.group([branch(inner, step.open, sway, spread), above])
      | Left(inner) =>
        // The mirror image, which still sways with the rest.
        Sprite.group([branch(inner, step.open, 0.0 - sway, spread) |> Sprite.scaleXY(-1.0, 1.0), above])
      | Again(_, _) => above, // spelled out already
    Sprite.blank())

let noise = (n: float): float =>
  let (value, _) = Random.step(Random.seed(n)) in
  value

// The sky, built once in thin strips one unit wide, to stretch.
let strips = 40.0
let sky =
  let tall = (height / 2.0 - floor) / strips in
  List.range(strips)
    |> List.map((i) =>
      let up = (i + 0.5) / strips in
      let low = Math.pow(1.0 - up, 2.6) in
      Sprite.rectangle(Color.rgb(0.045 + 0.36 * low, 0.03 + 0.10 * low, 0.15 + 0.27 * low), 1.0, tall + 0.03)
        |> Sprite.moveY(floor + (i + 0.5) * tall))
    |> Sprite.group

let moon =
  Sprite.group([
    Sprite.circle(white, 3.1) |> Sprite.opacity(0.05),
    Sprite.circle(white, 2.3) |> Sprite.opacity(0.07),
    Sprite.circle(Color.rgb(0.98, 0.90, 0.84), 1.5),
    Sprite.circle(Color.rgb(0.88, 0.76, 0.78), 0.34) |> Sprite.move(-0.45, 0.35),
    Sprite.circle(Color.rgb(0.88, 0.76, 0.78), 0.2) |> Sprite.move(0.5, -0.4),
    Sprite.circle(Color.rgb(0.88, 0.76, 0.78), 0.15) |> Sprite.move(0.35, 0.65),
  ])

// Wide enough for any window.
let land = 60.0
let stars =
  List.range(70.0)
    |> List.map((i) =>
      Sprite.circle(white, 0.03 + 0.05 * noise(i * 5.1))
        |> Sprite.opacity(0.75)
        |> Sprite.move((noise(i * 1.3) - 0.5) * land, 0.5 + 9.3 * noise(i * 2.3)))
    |> Sprite.group
let hill = (color: Color.t, x: float, wide: float, tall: float): Sprite.t =>
  Sprite.circle(color, 1.0) |> Sprite.scaleXY(wide, tall) |> Sprite.move(x, floor - 0.2)
let hills =
  List.range(9.0)
    |> List.map((i) =>
      let x = (i - 4.0) * 7.2 in
      hill(Color.rgb(0.19, 0.07, 0.33), x + 2.0, 6.5, 2.6 + 2.2 * noise(i * 3.1)))
    |> List.append(List.range(9.0) |> List.map((i) =>
      hill(Color.rgb(0.10, 0.045, 0.23), (i - 4.0) * 6.6 - 1.0, 6.2, 1.2 + 1.5 * noise(i * 7.7))))
    |> Sprite.group
// The ground: a lit edge, with blades of grass along it.
let ground =
  let blade = (i: float): Sprite.t =>
    let tall = 0.3 + 0.75 * noise(i * 3.7) in
    Sprite.polygon(if noise(i * 9.2) > 0.72 then stalk else leafDark,
      [{ x: -0.07, y: 0.0 }, { x: 0.07, y: 0.0 }, { x: (noise(i * 2.1) - 0.5) * 0.7, y: tall }])
      |> Sprite.move((i / 240.0 - 0.5) * land + noise(i) * 0.2, floor - 0.05) in
  Sprite.group([
    List.range(240.0) |> List.map(blade) |> Sprite.group,
    Sprite.rectangle(ink, land, 3.0) |> Sprite.moveY(floor - 1.5),
    Sprite.rectangle(stalk, land, 0.1) |> Sprite.moveY(floor - 0.05),
  ])

let firefly = (time: float, wide: float, i: float): Sprite.t =>
  let x = (noise(i * 4.7) - 0.5) * wide + 1.5 * Math.sin(time * 0.31 + i * 2.0) in
  let y = floor + 1.0 + 7.0 * noise(i * 8.3) + 0.8 * Math.sin(time * 0.47 + i) in
  let glow = 0.5 + 0.5 * Math.sin(time * 1.7 + i * 2.4) in
  Sprite.group([
    Sprite.circle(Color.rgb(1.0, 0.86, 0.45), 0.24) |> Sprite.opacity(0.22 * glow),
    Sprite.circle(Color.rgb(1.0, 0.92, 0.62), 0.07) |> Sprite.opacity(0.25 + 0.75 * glow),
  ])
    |> Sprite.move(x, y)

let draw = (m: Model, tts: float): Frame.t =>
  let wide = wideOf(m) in
  let plant = (p: Plant): Sprite.t =>
    let breeze = wind * (1.6 * Math.sin(m.time * 1.1 - p.place * 0.8) + 0.7 * Math.sin(m.time * 2.3 + p.place)) in
    picture(p.parts, breeze + p.lean.at, p.spread.at)
      |> Sprite.scale(sizeOf(m) * fit(p))
      |> Sprite.move((p.place - middle(m)) * stepOf(m), floor) in
  Frame.create2D(Camera2D.create(wide, height),
    Sprite.group([
      sky |> Sprite.scaleXY(wide, 1.0),
      stars,
      moon |> Sprite.scale(Math.min(1.0, wide / 18.0)) |> Sprite.move(wide * 0.28, 6.4),
      hills,
      ground,
      m.plants |> List.map(plant) |> Sprite.group,
      List.range(9.0) |> List.map((i) => firefly(m.time, wide, i)) |> Sprite.group,
    ]))

// Nothing in the garden bends out of shape or grows backwards.
let invariant = (m: Model): bool =>
  m.plants |> List.all((p: Plant) =>
    Math.abs(p.lean.at) < 60.0 && (p.parts |> List.all((g: Growing) => g.open >= 0.0)))

expect spelled([Again(2.0, [Stem, Leaf]), Bud]) == [Stem, Leaf, Stem, Leaf, Bud]
expect spelled([Left([Again(2.0, [Stem])])]) == [Left([Stem, Stem])]
expect List.length(spelled([Again(9999.0, [Again(9999.0, [Stem])])])) == most

// One plant per line, with every part open `open`, then the lines change. What's
// left is how open the parts are.
let edited = (was: List<List<Part>>, now: List<List<Part>>): List<List<float>> =>
  let full = was |> List.indexedMap((i, recipe) =>
    let p = seed(i, recipe) in
    { p with parts: p.parts |> List.map((g: Growing) => { g with open: 9.0 }) }) in
  tended(full, now)
    |> List.map((p: Plant) => p.parts |> List.map((g: Growing) => g.open))

// A plant keeps what comes before the change, branches and all, and its
// neighbours are left alone.
expect edited([[Stem, Left([Bud]), Bud], [Stem]], [[Stem, Left([Bud]), Flower(Pink)], [Stem]])
  == [[9.0, 9.0, 0.0], [9.0]]
expect edited([[Stem, Stem]], [[Leaf, Stem, Stem]]) == [[0.0, 0.0, 0.0]]
// A new line is a seed, also when it's a copy.
expect edited([[Stem], [Bud]], [[Stem], [Leaf], [Bud]]) == [[9.0], [0.0], [9.0]]
expect edited([[Stem], [Bud]], [[Stem], [Stem], [Bud]]) == [[9.0], [0.0], [9.0]]
// Changing one of two copies leaves the other.
expect edited([[Stem, Bud], [Stem, Bud]], [[Stem, Bud], [Stem, Leaf]]) == [[9.0, 9.0], [9.0, 0.0]]
// The lines left when one goes keep their plants.
expect edited([[Stem], [Leaf], [Bud, Bud]], [[Stem], [Bud, Bud]]) == [[9.0], [9.0, 9.0]]
expect edited([[Stem]], []) == []

let after = (seconds: float, m: Model): Model =>
  List.range(seconds * 60.0) |> List.fold((g, _) => tick(g, 1.0 / 60.0, 0.0), m)
// A plant grows from the ground up: what's above a stem waits for it.
let grownFor = (steps: float): List<float> =>
  List.range(steps)
    |> List.fold((parts, _) => opened(parts, 0.5), seed(0.0, [Stem, Left([Bud]), Stem, Bud]).parts)
    |> List.map((g: Growing) => g.open)
expect grownFor(2.0) == [1.0, 0.0, 0.0, 0.0]
expect grownFor(4.0) == [2.0, 1.0, 1.0, 0.0]
// A breeze reaches the near plants first, dies down, and is forgotten.
expect (
  let blown = tapped(after(1.0, init), -100.0) in
  let gust = { init with ripples: [{ from: 0.0, reach: 0.0, push: 85.0 }] } in
  let soon = after(0.25, gust) in
  List.length(blown.ripples) == 1.0
    && (soon.plants |> List.all((p: Plant) => (p.lean.at != 0.0) == (p.place < 1.5)))
    && after(4.0, gust).ripples == [] && invariant(after(4.0, gust))
)
