// text3d — text in the world: a hundred labels that face the camera, and a
// sign set flat on a wall, all drawn from one signed-distance-field atlas.
//
// Every label is `Scene.text`; `Scene.facing` turns it to the camera, so the
// orbit never shows an edge. The sign is a `Scene.textBlock` wrapped to the
// panel's width and seen at a glancing angle. The terminal is
// `Scene.textMono`: a grid of cells whose box-drawing strokes join. All of it
// is one draw.
//
//   functor -d examples/text3d run native
//   functor -d examples/text3d test

let side = 10.0
let spacing = 3.4

let lots = List.range(side * side)

let at = (i: float): Vec3.t =>
  Vec3.make((Math.mod(i, side) - (side - 1.0) / 2.0) * spacing, 0.0,
    (Math.floor(i / side) - (side - 1.0) / 2.0) * spacing)

// A stable pseudo-random 0–1 per lot.
let hash = (i: float): float =>
  let s = Math.sin(i * 12.9898) * 43758.5453 in
  s - Math.floor(s)

let height = (i: float): float => 0.6 + 2.4 * hash(i)

let names = ["main", "draw", "tick", "scene", "layout", "parse", "lower", "check", "eval", "render"]

let nameOf = (i: float): string =>
  match List.nth(Math.mod(i, 10.0), names) with
  | Option.Some(name) => $"{name}.fun:{Math.floor(i / 10.0) * 10.0 + 12.0}"
  | Option.None => "?"

let towers =
  Scene.cube()
  |> Scene.lit(Color.rgb(0.32, 0.4, 0.62))
  |> Scene.instanced(lots |> List.map((i) =>
      Instance.at(Vec3.add(at(i), Vec3.make(0.0, height(i) / 2.0, 0.0)))
      |> Instance.scaleXYZ(1.2, height(i), 1.2)))

let label = (i: float) =>
  Scene.text(nameOf(i))
  |> Scene.scale(0.4)
  |> Scene.facing
  |> Scene.translate(Vec3.add(at(i), Vec3.make(0.0, height(i) + 0.45, 0.0)))

let labels = Scene.group(lots |> List.map(label)) |> Scene.emissive(Color.rgb(1.0, 0.93, 0.75))

let signText = "TEXT3D\nEvery label here is Scene.text from one atlas: crisp near and far, at any angle, in one draw."

let sign =
  Scene.group([
    Scene.quad() |> Scene.scaleXYZ(9.0, 4.4, 1.0) |> Scene.emissive(Color.rgb(0.06, 0.05, 0.12)),
    Scene.textBlock(19.0, 6.0, signText)
      |> Scene.scale(0.42)
      |> Scene.translate(Vec3.make(0.0, 0.0, 0.02))
      |> Scene.emissive(Color.rgb(0.55, 0.95, 1.0)),
  ])
  |> Scene.rotateY(Angle.degrees(35.0))
  |> Scene.translate(Vec3.make(-8.0, 8.0, -22.0))

// A terminal: one leaf for the frame, one per coloured run, on the same grid.
let screen = "╭─ zsh ──────────────────╮\n│                        │\n│                        │\n│                        │\n│                        │\n╰────────────────────────╯"

let run = (row: float, column: float, color, s: string) =>
  Scene.textMono(s)
    |> Scene.translate(Vec3.make(0.75 * column, -1.45 * row, 0.0))
    |> Scene.emissive(color)

let terminal =
  Scene.group([
    Scene.quad() |> Scene.scaleXYZ(9.0, 4.2, 1.0) |> Scene.emissive(Color.rgb(0.04, 0.05, 0.07)),
    // The grid starts at its top-left cell: 26 columns by 6 rows, centred on the panel.
    Scene.group([
      Scene.textMono(screen) |> Scene.emissive(Color.rgb(0.45, 0.5, 0.6)),
      run(1.0, 2.0, Color.rgb(0.85, 0.88, 0.95), "$ cargo test"),
      run(2.0, 2.0, Color.rgb(0.45, 0.9, 0.55), "✓ 14 passed"),
      run(2.0, 14.0, Color.rgb(0.95, 0.75, 0.3), "█▓▒░ → ●"),
      run(3.0, 2.0, Color.rgb(0.85, 0.88, 0.95), "iiiiiiii|"),
      run(4.0, 2.0, Color.rgb(0.85, 0.88, 0.95), "mmmmmmmm|"),
    ])
      |> Scene.scale(0.42)
      |> Scene.translate(Vec3.make(-0.42 * 0.75 * 13.0, 0.42 * 1.45 * 3.0, 0.02)),
  ])
  |> Scene.rotateY(Angle.degrees(-35.0))
  |> Scene.translate(Vec3.make(10.0, 7.0, -20.0))

let init = 0.0
let tick = (model: float, dt: float, tts: float) => tts

let draw = (model: float, tts: float) =>
  let a = tts * 0.15 in
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(Math.sin(a) * 26.0, 15.0, Math.cos(a) * 26.0 + 2.0),
      Vec3.make(0.0, 1.0, -4.0)),
    Scene.group([
      Scene.plane() |> Scene.scale(40.0) |> Scene.lit(Color.rgb(0.08, 0.08, 0.1)),
      towers,
      labels,
      sign,
      terminal,
    ]),
    [
      Light.ambient(Color.rgb(0.2, 0.2, 0.26)),
      Light.directional(Vec3.make(0.3, -1.0, -0.4), Color.rgb(0.9, 0.9, 1.0), 0.7),
    ])
  |> Frame.withClearColor(Color.rgb(0.02, 0.02, 0.05))

expect nameOf(0.0) == "main.fun:12"
expect nameOf(23.0) == "scene.fun:32"
