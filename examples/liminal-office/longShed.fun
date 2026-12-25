// A garden shed like the others (outbuildings.fun), its door ajar. Inside it goes on for
// forty metres: the same boards and rafters, then paper and carpet, a pair of
// boots by every door, and at the far end its back wall, with the tools hung on it.
//
// The inside is a space of its own (`Frame.withPortal`), sharing the island's
// coordinates and the shed's doorway. Its bodies stand `aloft` over it, clear
// of the ground, and so does the player's while indoors; everything else goes
// by where the player seems to be. island.mjs places the shed.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let sides = [-1.0, 1.0]
let longshedSize: Kit.Plot = { w: 4.6, d: 5.2 }

let shape = Outbuildings.shedShape
let floor = 0.05
// The opening, in the middle of its front wall.
let plane = shape.z0
// Where the shed ought to stop, and where it does.
let ought = shape.z1
let end = 40.0
// The inside walls' faces.
let half = shape.half - 0.07
let oak = c(0.22, 0.15, 0.09)
let bare = c(0.36, 0.28, 0.20)
let trim = Outbuildings.shedTrim

// Pairs of boots at (x, z), toes to -x, each turned `yaw`: soles and uppers, shafts, and toes.
type Pair = { x: float, z: float, yaw: float }
let boots = (pairs: List<Pair>): Scene.t =>
  let placed = (f: (float) => List<Parks.Turned>): List<Parks.Turned> => pairs |> List.concatMap((p) => sides |> List.concatMap((s) => f(0.08 * s)) |> List.map((b) => Rounds.set(p.yaw, 0.0, b) |> Kit.shift(p.x, floor, p.z))) in
  Scene.group([Kit.painted(grey(0.05), placed((z) => [box(-0.05, 0.0, z, 0.28, 0.025, 0.10)])),
    Kit.painted(c(0.045, 0.055, 0.04), placed((z) => [box(-0.03, 0.025, z, 0.20, 0.075, 0.09)])),
    Rounds.drums(c(0.09, 0.11, 0.08), placed((z) => [Kit.bar(0.115, v(0.04, 0.08, z), v(0.04, 0.36, z))])), Rounds.balls(c(0.09, 0.11, 0.08), placed((z) => [box(-0.13, 0.02, z, 0.12, 0.10, 0.10)])),
    Kit.painted(grey(0.01), placed((z) => [box(0.04, 0.358, z, 0.07, 0.004, 0.065)]))])
let sill = box(0.0, 0.0, plane, 2.0 * shape.gap, floor, 0.12)

// ---- Outside -------------------------------------------------------------------------

let butt = { x: -1.72, z: 1.1 }
let still = Scene.group([
  Outbuildings.shedOutside, Kit.painted(bare, [sill]),
  // As the doorway looks from too far to see in.
  Kit.glowing(c(0.07, 0.025, 0.008), [box(0.0, floor, plane + 0.12, 2.0 * shape.gap + 0.02, shape.lintel - floor, 0.01)]),
  // Its window, the curtain drawn; a water butt under the eaves.
  Kit.painted(trim, [box(shape.half + 0.005, 1.02, 0.7, 0.05, 0.62, 0.72)]), Kit.glowing(c(0.30, 0.20, 0.10), [box(shape.half + 0.02, 1.07, 0.7, 0.04, 0.52, 0.62)]),
  Kit.painted(trim, [box(shape.half + 0.03, 1.07, 0.7, 0.04, 0.52, 0.035), box(shape.half + 0.03, 1.31, 0.7, 0.04, 0.035, 0.62)]),
  Rounds.drums(c(0.05, 0.09, 0.07), [Kit.bar(0.52, v(butt.x, 0.0, butt.z), v(butt.x, 0.86, butt.z))]), Kit.painted(grey(0.02), [box(butt.x, 0.86, butt.z, 0.40, 0.02, 0.40)]),
  // Stones up to it, and somebody's boots.
  Kit.concrete(grey(0.44), [box(0.06, 0.0, -1.35, 0.52, 0.05, 0.40), box(-0.05, 0.0, -1.98, 0.48, 0.045, 0.42)]),
  boots([{ x: -0.74, z: -0.86, yaw: Math.pi / 2.0 }]) |> Scene.translate(v(0.0, Kit.apron - floor, 0.0)),
])
let outside = List.flatten([Outbuildings.shedWalls, Outbuildings.shedRoof, [Outbuildings.shedLeaf, box(0.0, 0.0, (plane + shape.z1) / 2.0, 2.0 * half, floor, shape.z1 - plane + 0.1), box(butt.x, 0.0, butt.z, 0.46, 0.86, 0.46)]])
let kind: Kit.Kind =
  let k = Outbuildings.kindOf(longshedSize, still, Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, Kit.apron + 0.012, (plane + shape.z1) / 2.0, 3.6, 3.2, 0.0)]), outside,
    [Outbuildings.lampOf(0.0, 1.5, plane - 0.5, Outbuildings.warm, 0.8, 5.0)]) in
  { k with view: (0.5, -7.0, -0.06, 0.02) }

// ---- Inside --------------------------------------------------------------------------

let long = end - plane
let middle = (end + plane) / 2.0
let papered = { z: (ought + end) / 2.0, d: end - ought }
// Its doors: planks, like the shed's own, shut.
let doors = List.range(9.0) |> List.concatMap((k) => sides |> List.map((s) => (s, 4.4 + 3.6 * k + 0.9 * s)))
// The lengths of each wall between their frames.
let between = sides |> List.concatMap((s) =>
  let at = doors |> List.filter((e) => let (t, _) = e in t == s) |> List.map((e) => let (_, z) = e in z) in
  List.zip(List.append([end], at |> List.map((z) => z - 0.51)), [ought, ..at |> List.map((z) => z + 0.51)]) |> List.map((e) => let (a, b) = e in (s, a, b)))
// The end's bulb, one half way, and the shed's.
let bulbs = [0.7, 20.0, 37.6]
let hang = 2.02
let rafters = List.range(Math.floor(long / 0.9)) |> List.map((k) => plane + 0.3 + 0.9 * k)
// The underside of the roof, `x` out.
let under = (x: float): float => shape.eave + shape.rise * (1.0 - Math.abs(x) / shape.half) - 0.05
let slopes = (z: float, d: float, drop: float, thick: float): List<Parks.Turned> => sides |> List.map((s) => Parks.beam(v(0.0, under(0.0) - drop, z), v(s * (half + 0.1), under(half + 0.1) - drop, z), d, thick))
let wallsAt = (z: float, d: float): List<Parks.Turned> => sides |> List.map((s) => box(s * (half + 0.035), 0.0, z, 0.07, shape.eave + 0.06, d))
// One turned to face the way out, its feet clear of the wall.
let chair = { z: end - 2.4, seat: 0.45 }

// The tools on the back wall, each hung on its outline; one's gone.
let rack = end - 0.015
let tools = List.flatten([[-0.80, -0.48, 0.52] |> List.map((x) => box(x, 0.62, rack - 0.03, 0.035, 1.15, 0.035)),
  [box(-0.80, 0.34, rack - 0.03, 0.20, 0.30, 0.02), box(0.52, 0.56, rack - 0.03, 0.40, 0.04, 0.03), box(-0.48, 0.58, rack - 0.03, 0.22, 0.03, 0.03)],
  [-0.08, -0.025, 0.03, 0.085] |> List.map((x) => box(-0.48 + x, 0.32, rack - 0.03, 0.014, 0.27, 0.02)), List.range(8.0) |> List.map((k) => box(0.345 + 0.05 * k, 0.48, rack - 0.03, 0.014, 0.08, 0.02))])
let gone = [box(0.02, 0.62, end - 0.004, 0.05, 1.15, 0.006), box(0.02, 0.40, end - 0.004, 0.09, 0.24, 0.006), box(0.02, 1.72, end - 0.004, 0.26, 0.09, 0.006)]
let pegs = [-0.80, -0.48, 0.02, 0.52] |> List.map((x) => box(x, 1.79, rack - 0.04, 0.03, 0.03, 0.08))
let shelf = box(0.0 - half + 0.17, 1.12, 0.75, 0.32, 0.03, 1.7)
let pots = List.range(5.0) |> List.map((k) => box(0.0 - half + 0.17, 1.15, 0.15 + 0.29 * k, 0.15, 0.13 + 0.03 * Math.mod(k, 2.0), 0.15))

let insideWalls = List.append(Kit.shell(shape.gap, shape.lintel, half, plane + 0.035, end, 0.07, shape.eave), [box(0.0, shape.eave, plane, 2.0 * half, shape.rise, 0.07), box(0.0, shape.eave, end + 0.035, 2.0 * half, shape.rise, 0.07)])
let front = insideWalls |> List.filter((b) => b.z < plane + 0.2)
let back = insideWalls |> List.filter((b) => b.z > end)
let fittings = Fittings.all(sides |> List.map((s) => Fittings.on(if s < 0.0 then Fittings.facingEast(0.0 - half) else Fittings.facingWest(half),
  [Fittings.conduit([(s * 0.2, 1.80), (s * (end - 0.2), 1.80)]), ..List.range(3.0) |> List.map((k) => Fittings.outlet(s * (6.6 + 10.8 * k + 1.2 * s), 0.34))])))
let insideStill: Model.t = Model.fromScene(Scene.group([
  // The shed: boards all round, as far as it ought to go.
  Kit.clad(Finishes.clapboard, bare, List.flatten([wallsAt((plane + ought) / 2.0, ought - plane), front, back])), Kit.painted(bare, [box(0.0, 0.0, (plane + ought) / 2.0 - 0.5, 2.0 * half, floor, ought - plane + 1.0)]),
  Kit.clad(Finishes.clapboard, c(0.24, 0.18, 0.12), slopes(middle, long, 0.0, 0.03)), Kit.painted(oak, rafters |> List.concatMap((z) => slopes(z, 0.05, 0.05, 0.09))), Kit.painted(oak, [box(0.0, under(0.0) - 0.16, middle, 0.04, 0.16, long)]),
  Kit.painted(trim, Kit.doorframe(shape.gap, shape.lintel, plane + 0.06, 0.05)),
  Kit.painted(oak, [shelf, ..List.range(3.0) |> List.map((k) => box(0.0 - half + 0.13, 0.95, 0.1 + 0.65 * k, 0.24, 0.17, 0.03))]), Rounds.drums(c(0.42, 0.17, 0.08), pots),
  // Then the hall: paper, a rail, skirting, and carpet under a brass strip.
  Kit.skinned(Asset.texture("hot-paper.png"), 1.4, c(0.86, 0.84, 0.78), wallsAt(papered.z, papered.d)),
  Kit.painted(oak, sides |> List.concatMap((s) => [box(s * (half - 0.02), shape.eave - 0.03, middle, 0.05, 0.09, long)])),
  Kit.painted(oak, between |> List.concatMap((e) => let (s, a, b) = e in [(floor, 0.15), (0.92, 0.06)] |> List.map((r) => let (y, h) = r in box(s * (half - 0.01), y, (a + b) / 2.0, 0.03, h, b - a)))),
  Kit.painted(grey(0.05), [box(0.0, 0.0, papered.z, 2.0 * half, floor - 0.012, papered.d)]), Kit.skinned(Asset.texture("hot-carpet.png"), 1.8, c(0.9, 0.9, 0.9), [box(0.0, 0.03, papered.z, 2.0 * half - 0.02, floor - 0.03, papered.d)]),
  Kit.steel(c(0.76, 0.60, 0.28), [box(0.0, 0.03, ought, 2.0 * half, floor - 0.024, 0.05)]),
  // The doors, and what's outside each.
  Kit.clad(Finishes.clapboard, c(0.25, 0.27, 0.22), doors |> List.map((e) => let (s, z) = e in box(s * (half - 0.005), floor, z, 0.05, 1.78, 0.86))),
  Kit.painted(trim, doors |> List.concatMap((e) => let (s, z) = e in [box(s * (half - 0.01), 1.78 + floor, z, 0.07, 0.08, 1.02), ..sides |> List.map((t) => box(s * (half - 0.01), floor, z + 0.47 * t, 0.07, 1.80, 0.08))])),
  Kit.steel(grey(0.25), doors |> List.concatMap((e) => let (s, z) = e in [box(s * (half - 0.045), 1.02, z + 0.33, 0.03, 0.14, 0.03), box(s * (half - 0.035), 0.42, z - 0.22, 0.012, 0.05, 0.40), box(s * (half - 0.035), 1.45, z - 0.22, 0.012, 0.05, 0.40)])),
  boots(doors |> List.map((e) => let (s, z) = e in { x: s * (half - 0.32), z: z - 0.1, yaw: if s < 0.0 then 0.0 else Math.pi })),
  // The bulbs.
  Kit.painted(grey(0.03), bulbs |> List.map((z) => box(0.0, hang + 0.10, z, 0.012, under(0.0) - hang - 0.10, 0.012))), Rounds.ball |> Scene.emissive(c(1.0, 0.84, 0.54)) |> Scene.instanced(bulbs |> List.map((z) => Parks.instanceOf(box(0.0, hang, z, 0.075, 0.10, 0.075)))),
  Fittings.scene(fittings),
  // The end.
  Kit.painted(oak, [box(0.0, 1.76, rack, 2.2, 0.10, 0.03)]), Kit.steel(grey(0.30), List.append(tools, pegs)), Kit.painted(c(0.47, 0.38, 0.28), gone),
  Kit.painted(c(0.30, 0.17, 0.08), [box(0.0, chair.seat, chair.z, 0.42, 0.04, 0.42), box(0.0, 0.80, chair.z + 0.19, 0.42, 0.16, 0.03), ..sides |> List.concatMap((s) => [box(0.19 * s, floor, chair.z - 0.19, 0.04, chair.seat - floor, 0.04), box(0.19 * s, floor, chair.z + 0.19, 0.04, 0.92, 0.04)])]),
  // Yours.
  boots([{ x: 0.0, z: chair.z - 0.42, yaw: 0.0 - Math.pi / 2.0 }]),
]))
// Prints from the doorway to the chair; and none back.
let paces = List.range(Math.floor((chair.z - 1.0 - plane) / 0.72)) |> List.map((k) => { k: k, z: plane + 0.4 + 0.72 * k })
let insideScene: Scene.t = Scene.group([Scene.modelOf(insideStill), Fittings.prints(paces |> List.map((p) =>
  let s = if Math.mod(p.k, 2.0) == 0.0 then 1.0 else -1.0 in Instance.at(v(0.12 * s, floor + 0.006, p.z)) |> Instance.scaleXYZ(0.13 * s, 0.31, 1.0) |> Instance.rotateX(90deg)))])
// (Its floor comes out past the opening, for whoever is half way through it.)
let inside = List.flatten([insideWalls, [box(0.0, floor - 0.2, middle - 0.75, 2.0 * half + 0.2, 0.2, long + 1.5), box(shelf.x, 0.9, shelf.z, shelf.w, 0.5, shelf.d), box(0.0, floor, chair.z, 0.42, 0.9, 0.42)]])
let lamps = bulbs |> List.map((z) => Outbuildings.lampOf(0.0, hang - 0.06, z, Outbuildings.warm, 1.3, 9.0))

// ---- The way in ----------------------------------------------------------------------

let aloft = (indoors: bool): float => if indoors then 200.0 else 0.0
let raised = (at: Kit.Placement): Kit.Placement => { at with name: $"{at.name}-inside", y: at.y + aloft(true) }
// Its bodies, while the player is near it, or in it.
let bodiesNear = (s: Kit.Placed, indoors: bool, at: Input.point3): List<Physics.body> =>
  if indoors || Kit.away(s, at.x, at.z) < Site.solidReach then [Physics.memo($"{s.at.name}-inside", raised(s.at), (at) => Site.bodiesOf(at, inside))] else []
// Whether the player is indoors, having gone from `was` to `now`.
let near = 1.0
let isIn = (s: Kit.Placed, indoors: bool, was: Vec3.t, now: Vec3.t): bool =>
  let (a, b) = (Site.toLocal(s.at, was), Site.toLocal(s.at, now)) in
  let (from, to) = (Vec3.z(a) - plane, Vec3.z(b) - plane) in
  if Vec3.distance(a, b) > near || (from >= 0.0) == (to >= 0.0) || indoors != (from >= 0.0) then indoors
  else if Math.abs(Math.lerp(Vec3.x(b), from / (from - to), Vec3.x(a))) < shape.gap then not indoors else indoors
// The opening, counter-clockwise from outside.
let opening = (s: Kit.Placed): List<Vec3.t> => [(1.0, floor), (-1.0, floor), (-1.0, shape.lintel), (1.0, shape.lintel)] |> List.map((e) => let (x, y) = e in Site.toWorld(s.at, v(x * shape.gap, y, plane)))
// How far off you can see in.
let seen = 60.0
let insideFrame = (s: Kit.Placed, camera: Camera3D.t, extra: List<Light.t>): Frame.t =>
  Frame.createLit(camera, insideScene |> Site.placed(s.at), List.flatten([[Light.ambient(c(0.12, 0.10, 0.08))], lamps |> List.map((l) => let (_, light) = Kit.litAt(1.0, s, l) in light), extra]))
    |> Frame.withClearColor(c(0.0, 0.0, 0.0))
// The frame for a player who was at `from` when it was settled whether they were `indoors`.
let through = (s: Kit.Placed, indoors: bool, from: Vec3.t, camera: Camera3D.t, extra: List<Light.t>, island: Frame.t): Frame.t =>
  if indoors then insideFrame(s, camera, extra) |> Frame.withPortal(List.reverse(opening(s)), island) |> Frame.withPortalsFrom(from)
  else if Kit.away(s, Vec3.x(from), Vec3.z(from)) < seen then island |> Frame.withPortal(opening(s), insideFrame(s, camera, extra)) |> Frame.withPortalsFrom(from)
  else island
