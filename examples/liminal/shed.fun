// The garden shed: 2.6 by 2.8 metres, whatever is in it. Its doorway is at
// z = 0 and it stands behind that, its door open or shut.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box
let sides = Kit.sides
let door = Kit.door

let half = 1.3
let depth = 2.8
let eave = 2.2
let rise = 0.8
let brown = c(0.30, 0.20, 0.13)
let trim = c(0.50, 0.46, 0.38)

// The gables: boards, each shorter than the one under it.
let courses = 7.0
let gables = [Kit.thick / 2.0, depth] |> List.concatMap((z) => List.range(courses) |> List.map((k) =>
  box(0.0, eave + rise * k / courses, z, 2.0 * half * (1.0 - (k + 0.5) / courses) + 0.1, rise / courses + 0.002, Kit.thick)))
// The roof's slopes, past the walls all round.
let over = 0.2
let span = half + over
let slopes = sides |> List.map((s) =>
  let drop = rise * span / half in
  { box(s * span / 2.0, eave + rise - drop / 2.0 + 0.02, depth / 2.0, Math.hypot(span, drop) + 0.04, 0.06, depth + 2.0 * over) with roll: 0.0 - s * Math.atan2(drop, span) })
let frame = [box(0.0, door.h, -0.01, 2.0 * door.half + 0.2, 0.1, 0.06), ..sides |> List.map((s) => box(s * (door.half + 0.05), 0.0, -0.01, 0.1, door.h, 0.06))]
let corners = sides |> List.map((s) => box(s * (half + 0.02), 0.0, 0.0, 0.12, eave, 0.12))
// The door's planks and its two ledges, about its hinge; shut, or swung out at a right angle.
let leaf = Scene.group([
  Kit.clad(Kit.boards, c(0.24, 0.26, 0.21), List.range(6.0) |> List.map((k) => box(-0.075 - 0.15 * k, 0.03, 0.0, 0.146, door.h - 0.05, 0.035))),
  Kit.painted(c(0.17, 0.19, 0.15), [0.35, 1.55] |> List.map((y) => box(-0.45, y, -0.03, 0.80, 0.12, 0.03))),
  Kit.painted(Kit.grey(0.03), [box(-0.82, 0.95, -0.05, 0.03, 0.16, 0.05)])])
let body = Scene.group([
  Kit.clad(Kit.boards, brown, List.append(Kit.walls(half, depth, eave), gables)),
  Kit.clad(Kit.roofing, Kit.grey(0.16), slopes), Kit.painted(trim, List.append(frame, corners))])
// Hinged on its `side`: 1 the west (x > 0), -1 the east.
let open = (side: float): Scene.t => Scene.group([body, leaf |> Scene.rotateY(-90deg) |> Scene.translate(v(side * (door.half + 0.03), 0.0, -0.02))])
let shut = Scene.group([body, leaf |> Scene.translate(v(door.half, 0.0, 0.02))])

// The open door's, to scale.
let ajar = (side: float): Kit.Box => box(side * (door.half + 0.03), 0.0, -0.45, 0.05, door.h, 0.9)
// Its footprint, but for the first steps in at the door; and the open door's.
let solids = (side: float): List<Kit.Solid> => List.append(
  [Kit.under(box(0.0, 0.0, (depth + 0.4) / 2.0, 2.0 * door.half, 1.0, depth - 0.4)), Kit.under(ajar(side))],
  sides |> List.map((s) => Kit.under(box(s * (half + Kit.thick + door.half) / 2.0, 0.0, depth / 2.0, half + Kit.thick - door.half, 1.0, depth))))
