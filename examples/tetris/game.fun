// gallery: NEON STACK — a deterministic falling-block puzzle with ghost pieces, wall kicks, line-clear flashes, scoring, and increasing gravity.
// gallery-controls: A/D or arrows move · W/Up rotate clockwise · Z rotate counter-clockwise · S/Down soft drop · Space hard drop · R restart

// The board is plain data: a list of occupied { x, y, kind } cells.
// No physics world or hidden mutable grid is involved.
let boardWidth = 10.0
let boardHeight = 20.0
let boardLeft = -8.0
let boardBottom = -10.0
let boardMiddle = boardLeft + boardWidth / 2.0

type Phase =
  | Playing
  | Clearing
  | GameOver

let dark = Color.rgb(0.025, 0.03, 0.09)
let well = Color.rgb(0.055, 0.065, 0.15)
let gridColor = Color.rgb(0.12, 0.14, 0.26)
let ink = Color.rgb(0.88, 0.94, 1.0)
let cyan = Color.rgb(0.15, 0.9, 1.0)
let pink = Color.rgb(1.0, 0.2, 0.62)
let white = Color.rgb(1.0, 1.0, 1.0)

let kindColor = (kind) =>
  if kind == 0.0 then Color.rgb(0.1, 0.9, 1.0)
  else if kind == 1.0 then Color.rgb(1.0, 0.82, 0.18)
  else if kind == 2.0 then Color.rgb(0.75, 0.3, 1.0)
  else if kind == 3.0 then Color.rgb(0.2, 0.95, 0.48)
  else if kind == 4.0 then Color.rgb(1.0, 0.22, 0.36)
  else if kind == 5.0 then Color.rgb(0.25, 0.42, 1.0)
  else Color.rgb(1.0, 0.52, 0.16)

// Seven deterministic pieces. Rotation is reduced modulo four, and every
// offset remains integral so collision checks are exact structural comparisons.
let pieceOffsets = (kind, rotation) =>
  let r = Math.mod(rotation, 4.0) in
  if kind == 0.0 then
    if r == 0.0 || r == 2.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 2.0, y: 0.0 }]
    else
      [{ x: 0.0, y: -1.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: 1.0 }, { x: 0.0, y: 2.0 }]
  else if kind == 1.0 then
    [{ x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 0.0, y: 1.0 }, { x: 1.0, y: 1.0 }]
  else if kind == 2.0 then
    if r == 0.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 0.0, y: 1.0 }]
    else if r == 1.0 then
      [{ x: 0.0, y: -1.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 0.0, y: 1.0 }]
    else if r == 2.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 0.0, y: -1.0 }]
    else
      [{ x: 0.0, y: -1.0 }, { x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: 1.0 }]
  else if kind == 3.0 then
    if r == 0.0 || r == 2.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: 1.0 }, { x: 1.0, y: 1.0 }]
    else
      [{ x: 0.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 1.0, y: -1.0 }]
  else if kind == 4.0 then
    if r == 0.0 || r == 2.0 then
      [{ x: -1.0, y: 1.0 }, { x: 0.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }]
    else
      [{ x: 1.0, y: 1.0 }, { x: 1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: -1.0 }]
  else if kind == 5.0 then
    if r == 0.0 then
      [{ x: -1.0, y: 1.0 }, { x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }]
    else if r == 1.0 then
      [{ x: 0.0, y: 1.0 }, { x: 1.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: -1.0 }]
    else if r == 2.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 1.0, y: -1.0 }]
    else
      [{ x: 0.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: -1.0, y: -1.0 }, { x: 0.0, y: -1.0 }]
  else
    if r == 0.0 then
      [{ x: 1.0, y: 1.0 }, { x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }]
    else if r == 1.0 then
      [{ x: 0.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: -1.0 }, { x: 1.0, y: -1.0 }]
    else if r == 2.0 then
      [{ x: -1.0, y: 0.0 }, { x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: -1.0, y: -1.0 }]
    else
      [{ x: -1.0, y: 1.0 }, { x: 0.0, y: 1.0 }, { x: 0.0, y: 0.0 }, { x: 0.0, y: -1.0 }]

let cellsFor = (piece) =>
  pieceOffsets(piece.kind, piece.rotation)
  |> List.map((offset) => {
      x: piece.x + offset.x,
      y: piece.y + offset.y,
      kind: piece.kind
    })

let occupies = (board, x, y) =>
  board |> List.any((cell) => cell.x == x && cell.y == y)

let inWell = (cell) =>
  cell.x >= 0.0 && cell.x < boardWidth && cell.y >= 0.0 && cell.y < boardHeight

let validPiece = (board, piece) =>
  cellsFor(piece)
  |> List.all((cell) => inWell(cell) && not occupies(board, cell.x, cell.y))

// Multiplication by five permutes all seven kinds before repeating. Starting
// with O gives the opening well an immediately readable two-line solution.
let nextKind = (index) => Math.mod(index * 5.0 + 1.0, 7.0)

let spawned = (kind) => {
  kind: kind,
  rotation: 0.0,
  x: 4.0,
  y: 18.0
}

// A small deterministic opening stack makes the game readable immediately and
// creates useful decisions without requiring an asset or a prerecorded replay.
let openingBoard =
  List.grid(
    (row, col) => { x: col, y: row, kind: Math.mod(col + row * 3.0, 7.0) },
    4.0,
    boardWidth)
  |> List.flatten
  |> List.filter((cell) =>
      (cell.y == 0.0 && cell.x != 4.0 && cell.x != 5.0) ||
      (cell.y == 1.0 && cell.x != 4.0 && cell.x != 5.0) ||
      (cell.y == 2.0 && (cell.x == 1.0 || cell.x == 2.0 || cell.x == 6.0 || cell.x == 7.0)) ||
      (cell.y == 3.0 && (cell.x == 2.0 || cell.x == 7.0)))

let fresh = {
  board: openingBoard,
  active: spawned(nextKind(0.0)),
  pieceIndex: 0.0,
  score: 0.0,
  lines: 0.0,
  level: 0.0,
  fallTimer: 0.0,
  phase: Playing,
  clearTimer: 0.0,
  flashRows: [],
  heldKeys: [],
  aspect: 4.0 / 3.0,
  keys: true
}

let init = fresh

let tryMove = (model, dx, dy) =>
  let moved = { model.active with x: model.active.x + dx, y: model.active.y + dy } in
  if validPiece(model.board, moved) then { model with active: moved } else model

let tryRotate = (model, direction) =>
  let turned = { model.active with rotation: model.active.rotation + direction } in
  let kicks =
    if model.active.kind == 0.0 then [
      turned,
      { turned with x: turned.x - 1.0 },
      { turned with x: turned.x + 1.0 },
      { turned with x: turned.x - 2.0 },
      { turned with x: turned.x + 2.0 },
      { turned with y: turned.y - 1.0 },
      { turned with y: turned.y + 1.0 }
    ]
    else [
      turned,
      { turned with x: turned.x - 1.0 },
      { turned with x: turned.x + 1.0 },
      { turned with y: turned.y - 1.0 },
      { turned with y: turned.y + 1.0 }
    ] in
  match kicks |> List.find((piece) => validPiece(model.board, piece)) with
  | Option.Some(piece) => { model with active: piece }
  | Option.None => model

let completeRows = (board) =>
  List.range(boardHeight)
  |> List.filter((row) =>
      List.length(board |> List.filter((cell) => cell.y == row)) == boardWidth)

let beginLock = (model, extraScore) =>
  let joined = model.board |> List.append(cellsFor(model.active)) in
  let rows = completeRows(joined) in
  if List.isEmpty(rows) then
    let nextIndex = model.pieceIndex + 1.0 in
    let nextPiece = spawned(nextKind(nextIndex)) in
    if validPiece(joined, nextPiece) then
      { model with
          board: joined,
          active: nextPiece,
          pieceIndex: nextIndex,
          score: model.score + extraScore,
          fallTimer: 0.0 }
    else
      { model with
          board: joined,
          active: nextPiece,
          pieceIndex: nextIndex,
          score: model.score + extraScore,
          phase: GameOver,
          fallTimer: 0.0 }
  else
    { model with
        board: joined,
        score: model.score + extraScore,
        phase: Clearing,
        clearTimer: 0.32,
        flashRows: rows,
        fallTimer: 0.0 }

let clearAward = (count)
  requires count >= 1.0
  requires count <= 4.0
  =>
  if count == 1.0 then 100.0
  else if count == 2.0 then 300.0
  else if count == 3.0 then 500.0
  else 800.0

let finishClear = (model) =>
  let count = List.length(model.flashRows) in
  let collapsed =
    model.board
    |> List.filter((cell) => not (model.flashRows |> List.any((row) => row == cell.y)))
    |> List.map((cell) =>
        let below = model.flashRows |> List.filter((row) => row < cell.y) |> List.length in
        { cell with y: cell.y - below }) in
  let nextIndex = model.pieceIndex + 1.0 in
  let nextPiece = spawned(nextKind(nextIndex)) in
  let newLines = model.lines + count in
  let newLevel = Math.floor(newLines / 10.0) in
  let scored = model.score + clearAward(count) * (model.level + 1.0) in
  if validPiece(collapsed, nextPiece) then
    { model with
        board: collapsed,
        active: nextPiece,
        pieceIndex: nextIndex,
        score: scored,
        lines: newLines,
        level: newLevel,
        phase: Playing,
        clearTimer: 0.0,
        flashRows: [] }
  else
    { model with
        board: collapsed,
        active: nextPiece,
        pieceIndex: nextIndex,
        score: scored,
        lines: newLines,
        level: newLevel,
        phase: GameOver,
        clearTimer: 0.0,
        flashRows: [] }

let dropDistance = (model) =>
  List.range(boardHeight)
  |> List.fold(
      (distance, step) =>
        let next = distance + 1.0 in
        if validPiece(
             model.board,
             { model.active with y: model.active.y - next })
        then next
        else distance,
      0.0)

// Regression: hard drop must stop at the first obstruction, even when a
// deeper position would be independently valid.
let coveredCavity = {
  fresh with
    board: [{ x: 4.0, y: 10.0, kind: 5.0 }],
    active: { kind: 1.0, rotation: 0.0, x: 4.0, y: 12.0 }
}

expect dropDistance(coveredCavity) == 1.0
expect (List.range(7.0) |> List.map(nextKind)) == [1.0, 6.0, 4.0, 2.0, 0.0, 5.0, 3.0]
expect completeRows(
  openingBoard
  |> List.append(cellsFor({ kind: 1.0, rotation: 0.0, x: 4.0, y: 0.0 }))) == [0.0, 1.0]

let hardDrop = (model) =>
  let distance = dropDistance(model) in
  let landed = { model with active: { model.active with y: model.active.y - distance } } in
  beginLock(landed, distance * 2.0)

let softDrop = (model) =>
  let moved = tryMove(model, 0.0, -1.0) in
  if moved.active.y != model.active.y
  then { moved with score: moved.score + 1.0, fallTimer: 0.0 }
  else beginLock(model, 0.0)

let keyHeld = (model, key) => model.heldKeys |> List.any((held) => held == key)

let handlePress = (model, key) =>
  if key == Key.R then { fresh with heldKeys: model.heldKeys, aspect: model.aspect, keys: model.keys }
  else if model.phase != Playing then model
  else if key == Key.A || key == Key.Left then tryMove(model, -1.0, 0.0)
  else if key == Key.D || key == Key.Right then tryMove(model, 1.0, 0.0)
  else if key == Key.W || key == Key.Up then tryRotate(model, 1.0)
  else if key == Key.Z then tryRotate(model, -1.0)
  else if key == Key.S || key == Key.Down then softDrop(model)
  else if key == Key.Space then hardDrop(model)
  else model

// The held-key latch turns OS key repeat into one deterministic action per edge.
let input = (model, key, isDown) =>
  if isDown then
    if keyHeld(model, key) then model
    else
      let pressed = handlePress(model, key) in
      { pressed with heldKeys: pressed.heldKeys |> List.append([key]) }
  else
    { model with heldKeys: model.heldKeys |> List.filter((held) => held != key) }

// A phone, upright or on its side, has no keys to name.
let hasKeys = (width, height) => width >= 500.0 && height >= 360.0

expect hasKeys(640.0, 400.0)
expect not hasKeys(390.0, 440.0)
expect not hasKeys(850.0, 330.0)

// The window's shape decides the layout.
let sampledInput = (model, snapshot: Input.snapshot) =>
  let mouse = snapshot.mouse in
  if mouse.surfaceWidth > 0.0 && mouse.surfaceHeight > 0.0
  then { model with aspect: mouse.surfaceWidth / mouse.surfaceHeight, keys: hasKeys(mouse.surfaceWidth, mouse.surfaceHeight) }
  else model

let gravityStep = (interval, model) =>
  if model.phase != Playing || model.fallTimer < interval then model
  else
    let moved = tryMove(model, 0.0, -1.0) in
    if moved.active.y != model.active.y
    then { moved with fallTimer: model.fallTimer - interval }
    else beginLock(model, 0.0)

let tick = (model, dt, tts) =>
  if model.phase == GameOver then model
  else if model.phase == Clearing then
    if model.clearTimer - dt <= 0.0
    then finishClear(model)
    else { model with clearTimer: model.clearTimer - dt }
  else
    let interval = Math.max(0.1, 0.72 - model.level * 0.055) in
    let elapsed = model.fallTimer + dt in
    // Consume every due gravity interval after a hitch. The board-height fold
    // is a natural safety cap: one piece can never descend farther than this.
    List.range(boardHeight)
    |> List.fold(
        (state, step) => gravityStep(interval, state),
        { model with fallTimer: elapsed })

// The model contract, checked live on every settled model: settled cells stay
// in the well, and a falling piece never overlaps them. (While clearing, or at
// game over, `active` is the locked or blocked piece, so it may overlap.)
let invariant = (model) =>
  (model.board |> List.all(inWell)) &&
  (model.phase != Playing || validPiece(model.board, model.active))

expect invariant(init)

// Every action, from every valid placement of every piece in the bottom six
// rows, where pieces meet the opening stack.
expect forall (kind in List.range(7.0),
               rotation in List.range(4.0),
               x in List.range(boardWidth),
               y in List.range(6.0),
               key in [Key.A, Key.D, Key.W, Key.Z, Key.S, Key.Space]) =>
  let start = { fresh with active: { kind: kind, rotation: rotation, x: x, y: y } } in
  not invariant(start) || invariant(handlePress(start, key))

// A line clear keeps it too: hard-drop an O (x = 4 clears two rows), then tick
// on both sides of the 0.32s clear flash.
expect forall (x in List.range(boardWidth), dt in [0.1, 0.32]) =>
  let start = { fresh with active: { kind: 1.0, rotation: 0.0, x: x, y: 8.0 } } in
  not invariant(start) || invariant(tick(tick(hardDrop(start), dt, 0.0), dt, 0.0))

let cellCenterX = (x) => boardLeft + 0.5 + x
let cellCenterY = (y) => boardBottom + 0.5 + y

let blockPicture = (kind, clearing) =>
  let color = if clearing then white else kindColor(kind) in
  Sprite.group([
    Sprite.square(Color.rgb(0.015, 0.02, 0.07), 0.94),
    Sprite.square(color, 0.82),
    Sprite.rectangle(white, 0.62, 0.08)
      |> Sprite.opacity(if clearing then 0.9 else 0.28)
      |> Sprite.moveY(0.28),
    Sprite.rectangle(dark, 0.62, 0.07)
      |> Sprite.opacity(0.32)
      |> Sprite.moveY(-0.29)
  ])

let drawCell = (model, cell) =>
  let clearing = model.flashRows |> List.any((row) => row == cell.y) in
  blockPicture(cell.kind, clearing)
  |> Sprite.move(cellCenterX(cell.x), cellCenterY(cell.y))

let ghostCells = (model) =>
  let distance = dropDistance(model) in
  cellsFor({ model.active with y: model.active.y - distance })

let drawGhost = (model, cell) =>
  Sprite.group([
    Sprite.square(kindColor(cell.kind), 0.82) |> Sprite.opacity(0.22),
    Sprite.square(well, 0.62)
  ])
  |> Sprite.move(cellCenterX(cell.x), cellCenterY(cell.y))

let verticalGrid =
  List.range(boardWidth + 1.0)
  |> List.map((column) =>
      Sprite.rectangle(gridColor, 0.05, boardHeight)
      |> Sprite.move(boardLeft + column, 0.0))

let horizontalGrid =
  List.range(boardHeight + 1.0)
  |> List.map((row) =>
      Sprite.rectangle(gridColor, boardWidth, 0.05)
      |> Sprite.move(boardMiddle, boardBottom + row))

let label = (text, y) =>
  Sprite.text(Color.rgb(0.45, 0.55, 0.76), 0.44, text)
  |> Sprite.move(7.0, y)

let valueText = (text, y) =>
  Sprite.text(ink, 0.78, text)
  |> Sprite.move(7.0, y)

let controlRow = (key, action, y) =>
  Sprite.group([
    Sprite.text(cyan, 0.34, key) |> Sprite.move(4.8, y),
    Sprite.text(Color.rgb(0.58, 0.65, 0.82), 0.34, action) |> Sprite.move(7.7, y)
  ])

let preview = (kind) =>
  let centerX = if kind == 0.0 || kind == 1.0 then 0.5 else 0.0 in
  let centerY = if kind == 0.0 then 0.0 else 0.5 in
  pieceOffsets(kind, 0.0)
  |> List.map((cell) =>
      blockPicture(kind, false)
      |> Sprite.scale(0.78)
      |> Sprite.move(
          7.0 + (cell.x - centerX) * 0.78,
          5.7 + (cell.y - centerY) * 0.78))
  |> Sprite.group

let statusOverlay = (model) =>
  if model.phase == GameOver then
    Sprite.group([
      Sprite.rectangle(dark, 9.4, 4.4) |> Sprite.opacity(0.92) |> Sprite.move(boardMiddle, 0.0),
      Sprite.text(pink, 0.92, "STACK OVER") |> Sprite.move(boardMiddle, 0.65),
      Sprite.text(ink, 0.4, "PRESS RESTART (R)") |> Sprite.move(boardMiddle, -0.65)
    ])
  else if model.phase == Clearing then
    Sprite.text(white, 0.58, "LINE CLEAR")
    |> Sprite.opacity(0.35 + 0.65 * (model.clearTimer / 0.32))
    |> Sprite.move(boardMiddle, 0.0)
  else Sprite.blank()

// The next piece and the numbers, for a window too narrow for the panel.
let slimPanel = (model) =>
  let entry = (name, value, y) =>
    Sprite.group([
      Sprite.text(Color.rgb(0.45, 0.55, 0.76), 0.6, name) |> Sprite.moveY(y),
      Sprite.text(ink, 0.8, Text.fixed(value, 0.0)) |> Sprite.moveY(y - 1.05)
    ]) in
  Sprite.group([
    Sprite.rectangle(Color.rgb(0.045, 0.05, 0.13), 4.4, 20.8),
    Sprite.text(Color.rgb(0.45, 0.55, 0.76), 0.6, "NEXT") |> Sprite.moveY(9.0),
    preview(nextKind(model.pieceIndex + 1.0)) |> Sprite.move(-7.0, 1.2),
    entry("SCORE", model.score, 4.0),
    entry("LINES", model.lines, 1.0),
    entry("LEVEL", model.level + 1.0, -2.0),
    if not model.keys then Sprite.blank()
    else
      ["A/D MOVE", "W TURN", "Z BACK", "S DOWN", "SPACE DROP", "R RESTART"]
      |> List.indexedMap((i, keys) =>
          Sprite.text(Color.rgb(0.58, 0.65, 0.82), 0.4, keys) |> Sprite.moveY(-5.2 - i * 0.85))
      |> Sprite.group
  ])

let draw = (model, tts) =>
  let playfield =
    Sprite.group([
      Sprite.rectangle(Color.rgb(0.11, 0.13, 0.3), 10.8, 20.8) |> Sprite.move(boardMiddle, 0.0),
      Sprite.rectangle(well, 10.2, 20.2) |> Sprite.move(boardMiddle, 0.0),
      Sprite.group(verticalGrid),
      Sprite.group(horizontalGrid),
      if model.phase == Playing
      then model |> ghostCells |> List.map((cell) => drawGhost(model, cell)) |> Sprite.group
      else Sprite.blank(),
      model.board |> List.map((cell) => drawCell(model, cell)) |> Sprite.group,
      if model.phase == Playing
      then cellsFor(model.active) |> List.map((cell) => drawCell(model, cell)) |> Sprite.group
      else Sprite.blank(),
      statusOverlay(model)
    ]) in
  let panel = () =>
    Sprite.group([
      Sprite.rectangle(Color.rgb(0.045, 0.05, 0.13), 9.0, 20.8) |> Sprite.move(7.0, 0.0),
      Sprite.text(cyan, 0.92, "NEON") |> Sprite.move(7.0, 9.0),
      Sprite.text(pink, 0.92, "STACK") |> Sprite.move(7.0, 8.0),
      label("NEXT", 6.8),
      preview(nextKind(model.pieceIndex + 1.0)),
      label("SCORE", 3.5),
      valueText(Text.fixed(model.score, 0.0), 2.65),
      label("LINES", 1.35),
      valueText(Text.fixed(model.lines, 0.0), 0.5),
      label("LEVEL", -0.8),
      valueText(Text.fixed(model.level + 1.0, 0.0), -1.65),
      Sprite.rectangle(gridColor, 7.2, 0.04) |> Sprite.move(7.0, -2.8),
      label("CONTROLS", -3.55),
      controlRow("A/D", "LEFT / RIGHT", -4.25),
      controlRow("W/UP", "ROTATE CW", -4.85),
      controlRow("Z", "ROTATE CCW", -5.45),
      controlRow("S/DN", "SOFT DROP", -6.05),
      controlRow("SPACE", "HARD DROP", -6.65),
      controlRow("R", "RESTART", -7.25),
      Sprite.text(Color.rgb(0.25, 0.78, 0.92), 0.3, "PURE DATA  //  ZERO PHYSICS")
      |> Sprite.move(7.0, -9.25)
    ]) in
  // A tall or small window drops the wide panel for a slim one, so the board fills it.
  let narrow = model.aspect < 4.0 / 3.0 || not model.keys in
  let tall = if narrow then Math.max(21.6, 16.2 / model.aspect) else 24.0 in
  let wide = tall * model.aspect in
  Frame.create2D(
    Camera2D.create(wide, tall),
    Sprite.group([
      Sprite.rectangle(dark, wide, tall),
      Sprite.circle(Color.rgb(0.08, 0.2, 0.42), 7.0) |> Sprite.opacity(0.18) |> Sprite.move(-11.0, 8.0),
      Sprite.circle(Color.rgb(0.5, 0.05, 0.3), 6.0) |> Sprite.opacity(0.14) |> Sprite.move(12.0, -8.0),
      if narrow
      then Sprite.group([playfield |> Sprite.moveX(-2.5 - boardMiddle), slimPanel(model) |> Sprite.moveX(5.4)])
      else Sprite.group([playfield, panel()])
    ]))
