// Five suburban houses, one on another, each a little off from the last, and a
// sixth over them upside down. A fire escape climbs to a deck between.
//
// One site (kit.fun): all of it is one model. The houses are the island's own
// (shells.fun), empty.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let size: Kit.Plot = { w: 40.0, d: 40.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.houses)
let sides = [-1.0, 1.0]

// ---- The houses ----------------------------------------------------------------------------

// Which, how far off centre, how far round (degrees), its floor, and over.
type House = { name: string, x: float, z: float, turn: float, y: float, over: bool }
let storeys = 7.3
let ochre = "house-ochre"
let magenta = "house-magenta"
let stack: List<House> = [
  { name: ochre, x: 0.0, z: 0.0, turn: 0.0, y: 0.0, over: false },
  { name: magenta, x: 1.0, z: 0.6, turn: 94.0, y: storeys, over: false },
  { name: ochre, x: -0.9, z: 0.2, turn: 187.0, y: 2.0 * storeys, over: false },
  { name: ochre, x: 0.6, z: -1.0, turn: 78.0, y: 3.0 * storeys, over: false },
  { name: magenta, x: -0.4, z: 0.8, turn: 5.0, y: 4.0 * storeys, over: false },
  { name: ochre, x: 0.3, z: 0.4, turn: 172.0, y: 57.8, over: true },
]
// A house's own boxes, off its lot, about the middle of its floor.
let onHouse = (b: Exterior.Box): bool => b.x0 > -1.2 && b.x1 < 11.2 && b.z0 > -3.4 && b.z1 < 13.2
let boxOf = (b: Exterior.Box): Instance.t => Parks.instanceOf(Parks.flat(b))
// Its lit windows warm, the rest dark: `lit` of them.
let houseScene = (h: House, seed: float, lit: float): Scene.t =>
  let shell = Shells.shellAt(h.name) in
  let glows = shell.openings |> List.indexedMap((i, b) => (noise(seed + 3.0 * i) < lit, b)) in
  let of = (on: bool): List<Instance.t> => glows |> List.filter((e) => let (g, _) = e in g == on) |> List.map((e) => let (_, b) = e in boxOf(b)) in
  Scene.group([
    Finishes.instancedBy(List.append(
      shell.slopes |> List.map((e) => let (s, f) = e in (Exterior.slopeInstance(v(s.x, s.y, s.z), s), f)),
      shell.skinned |> List.filter((e) => let (b, _) = e in onHouse(b)) |> List.map((e) => let (b, f) = e in (boxOf(b), f)))),
    Scene.cube() |> Scene.emissive(c(0.96, 0.72, 0.36)) |> Scene.instanced(of(true)),
    Scene.cube() |> Scene.lit(c(0.07, 0.08, 0.10)) |> Scene.instanced(of(false)),
  ]) |> Scene.translate(v(-5.0, 0.0, -6.0)) |> Scene.rotateZ(if h.over then 180deg else 0deg) |> Scene.rotateY(Angle.degrees(h.turn)) |> Scene.translate(v(h.x, h.y, h.z))
let houses = Scene.group(stack |> List.indexedMap((i, h) => houseScene(h, 40.0 * i, if h.over then 0.12 else 0.4)))
// Each one's walls, but the one overhead's.
let walls = stack |> List.filter((h) => not h.over) |> List.map((h) => Parks.turned(h.x, h.z, h.y, h.y + storeys, 10.4, 12.4, h.turn * Math.pi / 180.0))

// ---- The fire escape --------------------------------------------------------------------------

// Two lanes of flights east of it, turning on landings.
let lanes = { x0: 10.2, x1: 11.5 }
let wide = 1.15
// A flight's, so that ten of them clear the last ridge.
let rise = 3.83
let run = 5.2
let zs = { south: -0.6 - run / 2.0, north: -0.6 + run / 2.0 }
let flights = 10.0
let deckY = flights * rise
let flightOf = (k: float): Kit.Stairs =>
  let up = Math.mod(k, 2.0) == 0.0 in
  let (x, z0, z1) = if up then (lanes.x0, zs.south, zs.north) else (lanes.x1, zs.north, zs.south) in
  Kit.stairs(v(x, k * rise, z0), v(x, (k + 1.0) * rise, z1), wide, 19.0)
let stairs = List.range(flights) |> List.map(flightOf)
let mid = (lanes.x0 + lanes.x1) / 2.0
let over = lanes.x1 - lanes.x0 + wide
// The landing after flight `k`, railed on its three open sides.
let landingAt = (k: float) =>
  let y = (k + 1.0) * rise in
  let s = if Math.mod(k, 2.0) == 0.0 then 1.0 else -1.0 in
  let edge = if s > 0.0 then zs.north else zs.south in
  let (far, lo, hi) = (edge + s * 1.3, mid - over / 2.0, mid + over / 2.0) in
  { plate: Kit.box(mid, y - 0.08, edge + s * 0.65, over, 0.08, 1.3),
    rails: [Kit.railing(v(lo, y, far), v(hi, y, far)), Kit.railing(v(hi, y, edge), v(hi, y, far)), ..if k == flights - 1.0 then [] else [Kit.railing(v(lo, y, edge), v(lo, y, far))]] }
let landings = List.range(flights) |> List.map(landingAt)
let escapePosts = [mid - over / 2.0, mid + over / 2.0] |> List.concatMap((x) => [zs.south - 1.3, zs.south, zs.north, zs.north + 1.3] |> List.map((z) => Kit.box(x, 0.0, z, 0.12, deckY, 0.12)))
// Ties back into each house.
let ties = List.range(4.0) |> List.concatMap((k) => [zs.south, zs.north] |> List.map((z) => Kit.bar(0.10, v(lanes.x0 - wide / 2.0, 2.0 * (k + 1.0) * rise - 0.25, z), v(4.0, 2.0 * (k + 1.0) * rise - 0.25, z))))

// ---- The deck -----------------------------------------------------------------------------------

// Over the last roof's ridge, on posts, with the garden furniture out.
let deck = { x0: -5.4, x1: mid - over / 2.0, z0: -5.6, z1: 5.6 }
let deckMid = (deck.x0 + deck.x1) / 2.0
let boards = List.range(28.0) |> List.map((k) => Kit.box(deckMid, deckY - 0.05, deck.z0 + 0.2 + 0.4 * k, deck.x1 - deck.x0, 0.05, 0.385))
let joists = [deck.x0 + 0.3, -2.0, 1.6, 5.2, deck.x1 - 0.3] |> List.map((x) => Kit.box(x, deckY - 0.30, 0.0, 0.12, 0.25, 11.0))
let props = [deck.x0 + 0.3, 5.2] |> List.concatMap((x) => [-5.2, 5.2] |> List.map((z) => Kit.box(x, 4.0 * storeys + 4.0, z, 0.18, deckY - 4.3 - 4.0 * storeys, 0.18)))
let last = landingAt(flights - 1.0)
let gapZ = { lo: zs.south - 1.3, hi: zs.south }
let deckRails = [
  Kit.railing(v(deck.x0, deckY, deck.z0), v(deck.x1, deckY, deck.z0)), Kit.railing(v(deck.x0, deckY, deck.z1), v(deck.x1, deckY, deck.z1)),
  Kit.railing(v(deck.x0, deckY, deck.z0), v(deck.x0, deckY, deck.z1)),
  Kit.railing(v(deck.x1, deckY, deck.z0), v(deck.x1, deckY, gapZ.lo)), Kit.railing(v(deck.x1, deckY, gapZ.hi), v(deck.x1, deckY, deck.z1))]
// Two garden chairs, looking out, and a barbecue nobody lit.
let chairParts = List.flatten([
  [-0.2, -0.07, 0.07, 0.2] |> List.map((x) => Kit.box(x, 0.38, 0.0, 0.10, 0.03, 0.50)),
  [-0.2, -0.07, 0.07, 0.2] |> List.map((x) => Kit.bar(0.05, v(x, 0.40, -0.24), v(x, 0.98, -0.46))),
  sides |> List.concatMap((s) => [Kit.box(s * 0.30, 0.0, 0.22, 0.05, 0.62, 0.05), Kit.box(s * 0.30, 0.0, -0.24, 0.05, 0.62, 0.05), Kit.box(s * 0.30, 0.62, 0.0, 0.08, 0.03, 0.56)])])
let chairs = [(-3.6, -3.9, 2.9), (-2.1, -4.1, 3.4)] |> List.map((e) => let (x, z, turn) = e in chairParts |> List.map((b) => Rounds.set(turn, 0.0, b) |> Kit.shift(x, deckY, z)))
let grill = { x: -4.2, z: 3.8 }
// The top house's chimney, carried up through the boards.
let chimney = Parks.turned(1.92, 2.04, deckY - 0.3, deckY + 1.1, 0.9, 0.64, 5.0 * Math.pi / 180.0)

// ---- The lot ------------------------------------------------------------------------------------

// A letterbox for each of them.
let postboxes = List.range(6.0) |> List.map((k) => 4.6 + 0.85 * k)
let boxZ = -15.4
let pathTo = [Kit.box(-3.4, 0.0, -11.6, 1.6, apron + 0.03, 8.2)]
let lampAt = { x: 9.0, z: -7.6 }
let floods = [Kit.flood(-7.0, -9.0)]
// A lamp on the fire escape's outer corner, half way up.
let wallLamp = { x: mid + over / 2.0 + 0.45, y: 17.2, z: zs.south }

let still: Model.t = Model.fromScene(Scene.group([
  houses,
  Kit.steel(c(0.30, 0.27, 0.26), List.flatten([escapePosts, ties, stairs |> List.concatMap((s) => List.append(s.stringers, s.treads)), landings |> List.map((l) => l.plate)])),
  Kit.painted(grey(0.16), List.flatten([stairs |> List.concatMap((s) => s.rails), landings |> List.concatMap((l) => l.rails)]) |> List.concatMap((r) => r.bars)),
  // Boards weathered three ways.
  Scene.group([0.30, 0.34, 0.39] |> List.indexedMap((k, tone) =>
    Kit.clad(Finishes.stucco, c(tone, 0.78 * tone, 0.60 * tone), boards |> List.indexedMap((i, b) => if Math.floor(3.0 * noise(7.0 * i)) == k then [b] else []) |> List.flatten))),
  Kit.clad(Finishes.stucco, c(0.26, 0.20, 0.15), List.append(joists, props)),
  Kit.painted(c(0.72, 0.70, 0.66), deckRails |> List.concatMap((r) => r.bars)),
  Kit.painted(c(0.66, 0.64, 0.60), List.flatten(chairs)),
  Finishes.instancedBy([(Parks.instanceOf(chimney), HouseExterior.brick)]),
  Kit.concrete(grey(0.40), [{ chimney with y: deckY + 1.15, w: 1.04, h: 0.10, d: 0.78 }]),
  Rounds.balls(grey(0.10), [Kit.box(grill.x, deckY + 0.62, grill.z, 0.62, 0.50, 0.62)]),
  Kit.painted(grey(0.12), Rounds.around(3.0) |> List.map((a) => Kit.bar(0.03, v(grill.x + 0.34 * Math.sin(a), deckY, grill.z + 0.34 * Math.cos(a)), v(grill.x + 0.14 * Math.sin(a), deckY + 0.72, grill.z + 0.14 * Math.cos(a))))),
  // A bulb on a wire from the house overhead.
  Kit.painted(grey(0.05), [Kit.box(0.0, deckY + 2.95, -1.5, 0.02, 9.0, 0.02), Kit.box(0.0, deckY + 2.90, -1.5, 0.08, 0.12, 0.08)]),
  Rounds.ball |> Scene.emissive(c(1.0, 0.86, 0.56)) |> Scene.instanced([Parks.instanceOf(Kit.box(0.0, deckY + 2.74, -1.5, 0.16, 0.18, 0.16))]),
  Kit.concrete(grey(0.52), pathTo),
  Kit.painted(c(0.30, 0.22, 0.16), postboxes |> List.map((x) => Kit.box(x, 0.0, boxZ, 0.09, 1.05, 0.09))),
  Kit.steel(c(0.52, 0.52, 0.54), postboxes |> List.map((x) => Kit.box(x, 1.05, boxZ, 0.24, 0.26, 0.48))),
  Kit.painted(c(0.62, 0.10, 0.08), postboxes |> List.indexedMap((i, x) => if i == 3.0 then [Kit.box(x + 0.14, 1.14, boxZ, 0.02, 0.26, 0.05)] else [Kit.box(x + 0.14, 1.14, boxZ + 0.08, 0.02, 0.05, 0.24)]) |> List.flatten),
  Kit.painted(grey(0.12), [Kit.box(lampAt.x, 0.0, lampAt.z, 0.12, 5.0, 0.12), Kit.box(lampAt.x + 0.35, 5.0, lampAt.z, 0.95, 0.10, 0.22)]),
  Kit.glowing(c(1.0, 0.80, 0.50), [Kit.box(lampAt.x + 0.55, 4.96, lampAt.z, 0.40, 0.04, 0.16), Kit.box(wallLamp.x, wallLamp.y - 0.05, wallLamp.z, 0.30, 0.05, 0.20)]),
  Kit.painted(grey(0.10), [Kit.bar(0.06, v(wallLamp.x - 0.45, wallLamp.y + 0.06, wallLamp.z), v(wallLamp.x + 0.1, wallLamp.y + 0.06, wallLamp.z)), Kit.box(wallLamp.x, wallLamp.y, wallLamp.z, 0.36, 0.10, 0.26)]),
  Kit.floodsScene(c(1.0, 0.86, 0.66), floods),
]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.turf, c(0.38, 0.45, 0.29), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, 0.0, 14.5, 16.5, 0.0), Kit.laid(mid, apron + 0.010, -0.6, 3.6, 8.6, 0.0), Kit.laid(6.7, apron + 0.012, boxZ, 5.4, 1.2, 0.0)]),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, walls, stairs |> List.map((s) => s.ramp), landings |> List.map((l) => l.plate),
  List.flatten([stairs |> List.concatMap((s) => s.rails), landings |> List.concatMap((l) => l.rails), deckRails]) |> List.map((r) => r.solid),
  [Kit.box(deckMid, deckY - 0.3, 0.0, deck.x1 - deck.x0, 0.3, deck.z1 - deck.z0), Kit.box(grill.x, deckY, grill.z, 0.6, 1.1, 0.6)],
  [chimney], chairs |> List.map((ch) => let first = List.head(ch) |> Option.defaultValue(Kit.box(0.0, 0.0, 0.0, 1.0, 1.0, 1.0)) in Kit.box(first.x, deckY, first.z, 0.7, 0.9, 0.7)),
  escapePosts |> List.map((b) => { b with h: 2.4, y: 1.2 }),
  postboxes |> List.map((x) => Kit.box(x, 0.0, boxZ, 0.3, 1.3, 0.5)), floods, [Kit.box(lampAt.x, 0.0, lampAt.z, 0.16, 5.0, 0.16)]])
let lights: List<Kit.Lamp> = [
  { x: 9.5, y: 4.6, z: -7.6, r: 1.0, g: 0.76, b: 0.46, intensity: 1.5, range: 22.0 },
  { x: -7.0, y: 1.2, z: -9.0, r: 1.0, g: 0.84, b: 0.62, intensity: 1.6, range: 36.0 },
  { x: 13.0, y: 16.8, z: -3.4, r: 1.0, g: 0.80, b: 0.56, intensity: 1.2, range: 24.0 },
  { x: 0.0, y: 41.1, z: -1.5, r: 1.0, g: 0.84, b: 0.58, intensity: 1.5, range: 17.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (8.0, -44.0, -0.18, 0.32) }
