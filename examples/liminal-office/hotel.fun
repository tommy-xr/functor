// A tall hotel, and your room is ready. The lift can't shut its doors for a case
// left in them, so it's the stairs. Every landing is the fourth floor. It's the
// same corridor each time, but for the housekeeper's trolley: that's nearer.
// The fourth time you get to four, one door's open.
//
// One site (kit.fun): all but the lift's doors is one model. hotel.mjs makes
// its signs, carpet and wallpaper.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 34.0, d: 40.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.hotel)

// ---- Plan ------------------------------------------------------------------------------------------------

let half = { x: 13.0, z: 8.0 }
let thick = 0.3
let storey = 3.2
let clear = 2.9
let storeys = 14.0
let top = storey * storeys
let door = { x: 1.3, h: 2.4 }
// The floors you can walk: the lobby's, then four that are all the fourth.
let fourths = [1.0, 2.0, 3.0, 4.0]
let up = (k: float): float => floor + storey * k
let corridor = { x0: -12.7, z: 1.1 }
// The stairs' well, between two walls; each flight climbs half a storey to `turn`, or back.
let well = { x0: 8.2, x1: 11.0, z0: -5.1, z1: 1.0, head: -1.0, turn: -3.75 }
let flightWide = 1.3
// Your room, on the last of them.
let mine = { k: 4.0, door: -9.4, x0: -12.6, x1: -7.0, z1: 7.7 }
let window = { x: -10.4, w: 2.2, sill: 0.9, head: 2.4 }
let doorway: Kit.Gap = { a: mine.door - 0.5, b: mine.door + 0.5, sill: 0.0, head: 2.15 }
let raised = (y: float, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => Kit.shift(0.0, y, 0.0, b))
let onFourths = (bs: List<Parks.Turned>): List<Parks.Turned> => fourths |> List.concatMap((k) => raised(up(k), bs))

let outer = Kit.shell(door.x, door.h, half.x - thick, 0.0 - half.z + thick, half.z - thick, thick, storey)
let tower = List.flatten([
  [box(0.0, storey, 0.0 - half.z + thick / 2.0, 2.0 * half.x, top - storey, thick)], sides |> List.map((s) => box(s * (half.x - thick / 2.0), storey, 0.0, thick, top - storey, 2.0 * (half.z - thick))),
  // The back's, round your window.
  [box(0.0, storey, half.z - thick / 2.0, 2.0 * half.x, up(mine.k) + window.sill - storey, thick), box(0.0, up(mine.k) + window.head, half.z - thick / 2.0, 2.0 * half.x, top - up(mine.k) - window.head, thick)],
  [(0.0 - half.x, window.x - window.w / 2.0), (window.x + window.w / 2.0, half.x)] |> List.map((e) => let (a, b) = e in box((a + b) / 2.0, up(mine.k) + window.sill, half.z - thick / 2.0, b - a, window.head - window.sill, thick))])
let roof = box(0.0, top - 0.3, 0.0, 2.0 * (half.x - thick), 0.3, 2.0 * (half.z - thick))
// A storey's floor, but for the stairs' well; and the last ceiling, without.
// (Each runs on into the well's walls: no edge shares a face with one.)
let slabs =
  let (x, z) = (half.x - thick, half.z - thick) in
  let (w0, w1) = (well.x0 - 0.05, well.x1 + 0.05) in
  let at = (x0: float, x1: float, z0: float, z1: float): Parks.Turned => box((x0 + x1) / 2.0, -0.3, (z0 + z1) / 2.0, x1 - x0, 0.3, z1 - z0) in
  List.append([Kit.shift(0.0, up(5.0), 0.0, at(0.0 - x, x, 0.0 - z, z))], onFourths([at(0.0 - x, w0, 0.0 - z, z), at(w1, x, 0.0 - z, z), at(w0, w1, 0.0 - z, well.z0 - 0.05), at(w0, w1, well.head, z)]))
// The lobby's ceiling: the underside of the first.
let lid = up(1.0) - 0.3
let wellWalls =
  let h = up(5.0) - 0.3 in
  List.flatten([[box(well.x1 + 0.05, 0.0, (well.z0 + well.z1) / 2.0, 0.1, h, well.z1 - well.z0 + 0.2), box((well.x0 + well.x1) / 2.0, 0.0, well.z0 - 0.05, well.x1 - well.x0, h, 0.1), box((well.x0 + well.x1) / 2.0, 0.0, well.z1 + 0.05, well.x1 - well.x0, h, 0.1),
    box(well.x0 - 0.05, 0.0, (well.z0 + well.head) / 2.0, 0.1, h, well.head - well.z0 + 0.1), box((well.x0 + well.x1) / 2.0, 0.0, (well.turn + well.head) / 2.0, 0.12, h, well.head - well.turn)],
    [0.0, ..fourths] |> List.map((k) => box(well.x0 - 0.05, up(k) + 2.4, (well.head + well.z1) / 2.0, 0.1, storey - 2.7, well.z1 - well.head)), [box(well.x0 - 0.05, 0.0, well.z1 + 0.03, 0.1, h, 0.14)]])
let corridorWalls = fourths |> List.concatMap((k) =>
  List.append([box(corridor.x0 + 0.05, 0.0, 0.0, 0.1, clear, 2.0 * corridor.z)], List.append(Kit.alongX(0.0 - corridor.z - 0.1, corridor.x0, well.x0 - 0.1, clear, []), Kit.alongX(corridor.z + 0.1, corridor.x0, well.x0 - 0.1, clear, if k == mine.k then [doorway] else []))) |> raised(up(k)))
let roomWalls = raised(up(mine.k), [box(mine.x1 + 0.05, 0.0, (corridor.z + mine.z1) / 2.0 + 0.1, 0.1, clear, mine.z1 - corridor.z - 0.2)])
// Its other two are the tower's own, so they're lined, the north round the window.
let linings =
  let (x0, z) = (thick - half.x, mine.z1 - 0.02) in
  let (a, b) = (window.x - window.w / 2.0, window.x + window.w / 2.0) in
  let part = (lo: float, hi: float, y0: float, y1: float): Parks.Turned => box((lo + hi) / 2.0, y0, z, hi - lo, y1 - y0, 0.04) in
  raised(up(mine.k), [box(x0 + 0.075, 0.0, (corridor.z + mine.z1) / 2.0 + 0.1, 0.15, clear, mine.z1 - corridor.z - 0.2),
    part(x0, a, 0.0, clear), part(b, mine.x1, 0.0, clear), part(a, b, 0.0, window.sill), part(a, b, window.head, clear)])

// ---- Stairs ----------------------------------------------------------------------------------------------

type Flight = { a: Vec3.t, b: Vec3.t }
let flightX = { up: (well.x0 + well.x1) / 2.0 - 0.72, back: (well.x0 + well.x1) / 2.0 + 0.72 }
let flights: List<Flight> = [0.0, 1.0, 2.0, 3.0] |> List.concatMap((k) => let mid = up(k) + storey / 2.0 in
  [{ a: v(flightX.up, up(k), well.head), b: v(flightX.up, mid, well.turn) }, { a: v(flightX.back, mid, well.turn), b: v(flightX.back, up(k + 1.0), well.head) }])
let turns = [0.0, 1.0, 2.0, 3.0] |> List.map((k) => box((well.x0 + well.x1) / 2.0, up(k) + storey / 2.0 - 0.2, (well.z0 + well.turn) / 2.0, well.x1 - well.x0, 0.2, well.turn - well.z0))
// (Each at the slope's height in its middle, so nobody's feet sink into one.)
let treads = flights |> List.concatMap((f) => List.range(9.0) |> List.map((k) =>
  let p = Vec3.lerp(f.b, (k + 0.5) / 9.0, f.a) in
  let y = Vec3.y(f.a) + (Vec3.y(f.b) - Vec3.y(f.a)) * (k + 0.5) / 9.0 in
  box(Vec3.x(p), y - 0.36, Vec3.z(p), flightWide, 0.36, Math.abs(Vec3.z(f.b) - Vec3.z(f.a)) / 9.0)))
let ramps = flights |> List.map((f) => Kit.ramp(f.a, f.b, flightWide))
// No more of them after yours: a rail where they'd go on.
let last = Kit.railing(v(well.x0, up(mine.k), well.head - 0.03), v((well.x0 + well.x1) / 2.0 - 0.06, up(mine.k), well.head - 0.03))

// ---- What it's built of ----------------------------------------------------------------------------------

let paper = Asset.texture("hot-paper.png")
let carpet = Asset.texture("hot-carpet.png")
// Every window but yours, each with a number: somebody's in, over 0.72.
let columns = List.range(7.0) |> List.map((k) => -10.4 + 3.47 * k)
let levels = List.range(storeys - 1.0) |> List.map((k) => k + 1.0)
let panes = levels |> List.concatMap((k) => List.append(
  columns |> List.concatMap((x) => sides |> List.map((s) => (s, k, x))) |> List.filter((e) => let (s, k, x) = e in not (s > 0.0 && k == mine.k && Math.abs(x - window.x) < 0.1)) |> List.map((e) => let (s, k, x) = e in (noise(17.0 * k + 5.0 * x + s), box(x, up(k) + window.sill, s * (half.z + 0.01), window.w, window.head - window.sill, 0.06))),
  [-4.2, 0.0, 4.2] |> List.concatMap((z) => sides |> List.map((s) => (noise(13.0 * k + 3.0 * z + 40.0 * s), box(s * (half.x + 0.01), up(k) + window.sill, z, 0.06, window.head - window.sill, window.w))))))
let lit = panes |> List.filter((e) => let (n, _) = e in n > 0.72) |> List.map((e) => let (_, b) = e in b)
let dark = panes |> List.filter((e) => let (n, _) = e in n <= 0.72) |> List.map((e) => let (_, b) = e in b)
let shellScene: Scene.t = Scene.group([
  Kit.clad(Finishes.precast, c(0.60, 0.52, 0.42), List.append(outer, tower)), Kit.concrete(grey(0.36), [roof]),
  // A band at every floor.
  Kit.painted(c(0.40, 0.33, 0.26), levels |> List.concatMap((k) => sides |> List.map((s) => box(0.0, up(k) - 0.18, s * (half.z + 0.04), 2.0 * half.x + 0.2, 0.18, 0.10)))),
  Kit.glowing(c(0.70, 0.42, 0.18), lit), Kit.painted(c(0.03, 0.035, 0.05), dark),
  // The bars across each: dark on the light ones, pale on the rest.
  Kit.painted(grey(0.16), panes |> List.map((e) => let (_, b) = e in if b.d < 0.1 then { b with w: 0.07, d: 0.10 } else { b with d: 0.07, w: 0.10 })),
  // Inside: paper to the picture rail, carpet, plain ceilings.
  Kit.skinned(paper, 1.4, c(0.86, 0.84, 0.78), List.flatten([corridorWalls, roomWalls, linings])), Kit.painted(c(0.56, 0.54, 0.46), wellWalls), Kit.steel(c(0.62, 0.48, 0.24), last.bars),
  Kit.painted(c(0.62, 0.60, 0.52), slabs), Kit.painted(c(0.34, 0.33, 0.30), List.append(treads, turns)), Kit.painted(c(0.74, 0.58, 0.26), treads |> List.map((b) => { b with y: b.y + 0.176, h: 0.012, d: 0.05, z: b.z + (if b.x < (well.x0 + well.x1) / 2.0 then 1.0 else -1.0) * (b.d / 2.0 - 0.03) })),
  Kit.skinned(carpet, 1.8, c(0.9, 0.9, 0.9), List.append(onFourths([box((corridor.x0 + well.x0) / 2.0, 0.0, 0.0, well.x0 - corridor.x0, 0.012, 2.0 * corridor.z), box((well.x0 + well.x1) / 2.0, 0.0, (well.head + well.z1) / 2.0, well.x1 - well.x0, 0.012, well.z1 - well.head)]),
    [box((mine.x0 + mine.x1) / 2.0, up(mine.k), (corridor.z + mine.z1) / 2.0, mine.x1 - mine.x0 + 0.2, 0.012, mine.z1 - corridor.z), box(0.0, floor, -1.0, 5.0, 0.012, 12.0)])),
  Kit.painted(c(0.22, 0.12, 0.07), onFourths(sides |> List.concatMap((s) => [box((corridor.x0 + well.x0) / 2.0, 0.0, s * (corridor.z - 0.01), well.x0 - corridor.x0, 0.16, 0.03), box((corridor.x0 + well.x0) / 2.0, 2.3, s * (corridor.z - 0.01), well.x0 - corridor.x0, 0.05, 0.03)]) |> List.filter((b) => b.z < 0.0 || b.y > 1.0))),
  Kit.painted(c(0.22, 0.12, 0.07), fourths |> List.concatMap((k) => (if k == mine.k then [(corridor.x0, doorway.a - 0.08), (doorway.b + 0.08, well.x0)] else [(corridor.x0, well.x0)]) |> List.map((e) => let (a, b) = e in box((a + b) / 2.0, up(k), corridor.z - 0.01, b - a, 0.16, 0.03)))),
  Kit.clad(Finishes.tiles, c(0.40, 0.33, 0.25), [box(0.0, 0.0, 0.0, 2.0 * (half.x - thick), floor, 2.0 * (half.z - thick))])])

// ---- The fourth floor, four times --------------------------------------------------------------------------

// Its doors, each side; the lift's is where the north side's last would be.
let doors = List.range(5.0) |> List.concatMap((k) => sides |> List.map((s) => (s, -9.4 + 3.6 * k))) |> List.filter((e) => let (s, x) = e in s < 0.0 || x < 4.0)
let lift = { x: 5.7, w: 1.5, h: 2.15, back: 2.9 }
let eachDoor = (f: (float, float) => List<Parks.Turned>): List<Parks.Turned> => fourths |> List.concatMap((k) => doors |> List.filter((e) => let (s, x) = e in not (k == mine.k && s > 0.0 && x == mine.door)) |> List.concatMap((e) => let (s, x) = e in f(s, x)) |> raised(up(k)))
let frameOf = (s: float, x: float): List<Parks.Turned> => [box(x, 2.12, s * (corridor.z - 0.01), 1.12, 0.08, 0.07), ..sides |> List.map((t) => box(x + 0.52 * t, 0.0, s * (corridor.z - 0.01), 0.08, 2.12, 0.07))]
let sconces = onFourths([-11.2, -7.6, -4.0, -0.4, 3.2] |> List.concatMap((x) => sides |> List.map((s) => box(x, 1.72, s * (corridor.z - 0.05), 0.16, 0.24, 0.10))))
let brass = c(0.40, 0.32, 0.17)
let liftDoors = [box(lift.x, 0.0, corridor.z - 0.02, lift.w, lift.h, 0.03)]
let plates = fourths |> List.concatMap((k) => doors |> List.map((e) => let (s, x) = e in (s, k, x)))
let numberAt = (s: float, x: float, y: float, w: float, h: float, tex: Asset.Texture): Scene.t =>
  Kit.pictureAt(if s > 0.0 then 180deg else 0deg, tex, x, y, s * (corridor.z - 0.045), w, h)
let floorsScene: Scene.t = Scene.group([
  Kit.painted(c(0.30, 0.16, 0.09), eachDoor((s, x) => [box(x, 0.0, s * (corridor.z - 0.01), 0.96, 2.12, 0.06)])), Kit.painted(c(0.18, 0.10, 0.06), List.append(eachDoor(frameOf), raised(up(mine.k), frameOf(1.0, mine.door)))),
  Kit.steel(c(0.70, 0.56, 0.28), eachDoor((s, x) => [box(x + 0.38, 1.0, s * (corridor.z - 0.06), 0.05, 0.05, 0.07)])),
  Scene.group(plates |> List.filter((e) => let (s, k, x) = e in not (k == mine.k && s > 0.0 && x == mine.door)) |> List.map((e) => let (s, k, x) = e in numberAt(s, x, up(k) + 1.62, 0.22, 0.11, Asset.texture("hot-414.png")))),
  Kit.glowing(c(1.0, 0.72, 0.38), sconces), Kit.steel(c(0.62, 0.48, 0.24), sconces |> List.map((b) => { b with y: b.y - 0.15, h: 0.05, w: 0.10 })),
  // The lift's doors, shut; and what it says over them.
  Kit.painted(brass, onFourths(liftDoors)), Kit.painted(grey(0.05), List.append(onFourths([box(lift.x, 0.0, corridor.z - 0.036, 0.015, lift.h, 0.012)]), [0.0, ..fourths] |> List.map((k) => box(lift.x, up(k) + 2.30, corridor.z - 0.02, 0.34, 0.22, 0.04)))),
  Scene.group([0.0, ..fourths] |> List.map((k) => numberAt(1.0, lift.x, up(k) + 2.41, 0.18, 0.18, Asset.texture("hot-4.png")))),
  // On the wall as you come up to it.
  Scene.group(fourths |> List.map((k) => Kit.picture(Asset.texture("hot-4.png"), flightX.back, up(k) + 1.75, well.z1 - 0.01, 0.6, 0.6))),
  Kit.glowing(c(0.86, 0.90, 0.80), [0.0, ..fourths] |> List.map((k) => box((well.x0 + well.x1) / 2.0, up(k) + clear - 0.03, 0.1, 0.9, 0.03, 0.3))),
  // A chair at the far end, and a telephone on the wall over it.
  Kit.painted(grey(0.05), onFourths([box(corridor.x0 + 0.14, 1.34, 0.0, 0.08, 0.28, 0.18), box(corridor.x0 + 0.20, 1.37, 0.0, 0.05, 0.22, 0.06)])),
  Kit.painted(c(0.40, 0.10, 0.09), onFourths([box(corridor.x0 + 0.46, 0.40, 0.0, 0.50, 0.10, 0.52), box(corridor.x0 + 0.20, 0.48, 0.0, 0.09, 0.60, 0.52)])), Kit.painted(c(0.18, 0.10, 0.06), onFourths(sides |> List.concatMap((s) => [box(corridor.x0 + 0.26, 0.0, 0.21 * s, 0.05, 0.40, 0.05), box(corridor.x0 + 0.66, 0.0, 0.21 * s, 0.05, 0.40, 0.05)])))])

// The housekeeper's trolley: down the far end, then halfway, then by the stairs; and last,
// outside your room.
type Cart = { x: float, z: float, k: float }
let carts: List<Cart> = [{ x: -10.6, z: -0.62, k: 1.0 }, { x: -4.2, z: -0.62, k: 2.0 }, { x: 5.2, z: -0.62, k: 3.0 }, { x: -7.7, z: 0.62, k: 4.0 }]
let atCarts = (bs: List<Parks.Turned>): List<Parks.Turned> => carts |> List.concatMap((e) => bs |> List.map((b) => Kit.shift(e.x, up(e.k), e.z, b)))
let cartScene: Scene.t = Scene.group([
  Kit.painted(c(0.42, 0.44, 0.42), atCarts([box(0.0, 0.16, 0.0, 1.0, 0.05, 0.46), box(0.0, 0.58, 0.0, 1.0, 0.03, 0.46), box(0.0, 0.98, 0.0, 1.0, 0.04, 0.48), ..sides |> List.map((s) => box(0.5 * s, 0.16, 0.0, 0.03, 0.86, 0.46))])),
  Kit.painted(grey(0.05), atCarts(sides |> List.concatMap((s) => sides |> List.map((t) => box(0.42 * s, 0.0, 0.18 * t, 0.06, 0.14, 0.04))))),
  Kit.painted(c(0.90, 0.90, 0.86), atCarts(List.append(List.range(5.0) |> List.map((k) => box(-0.30, 0.22 + 0.06 * k, 0.0, 0.34, 0.05, 0.38)), List.append(List.range(4.0) |> List.map((k) => box(0.18, 0.62 + 0.07 * k, 0.0, 0.52, 0.06, 0.36)), List.range(3.0) |> List.map((k) => box(-0.24, 1.02 + 0.05 * k, 0.0, 0.30, 0.045, 0.30)))))),
  // The sack on its end, full.
  Kit.painted(c(0.30, 0.34, 0.40), atCarts([box(0.685, 0.12, 0.0, 0.34, 0.90, 0.44)])), Kit.painted(c(0.80, 0.80, 0.76), atCarts([Parks.turned(0.685, 0.02, 1.0, 1.10, 0.26, 0.34, 0.3)])),
  Kit.painted(c(0.16, 0.44, 0.52), atCarts([box(0.10, 1.02, 0.12, 0.07, 0.22, 0.07), box(0.22, 1.02, 0.10, 0.07, 0.20, 0.07)]))])

// ---- Your room ---------------------------------------------------------------------------------------------

let inRoom = (bs: List<Parks.Turned>): List<Parks.Turned> => raised(up(mine.k), bs)
let bed = { x: -11.2, z: 4.3 }
let table = { x: -8.2, z: 6.3 }
let roomScene: Scene.t = Scene.group([
  // Its door, wide open; its bed, its head to the west, turned down on the side by you.
  Kit.painted(c(0.30, 0.16, 0.09), inRoom([box(doorway.b + 0.04, 0.0, corridor.z + 0.66, 0.05, 2.12, 0.94)])),
  Kit.painted(c(0.22, 0.12, 0.07), inRoom([box(-12.5, 0.0, bed.z, 0.10, 1.15, 1.9), box(bed.x, 0.0, bed.z, 2.2, 0.26, 1.7), box(-12.25, 0.0, bed.z - 1.15, 0.44, 0.52, 0.42), box(-12.25, 0.0, bed.z + 1.15, 0.44, 0.52, 0.42)])),
  Kit.painted(c(0.95, 0.93, 0.88), inRoom([box(bed.x, 0.26, bed.z, 2.14, 0.26, 1.64), box(-12.0, 0.52, bed.z - 0.42, 0.42, 0.13, 0.66), box(-12.0, 0.52, bed.z + 0.42, 0.42, 0.13, 0.66)])),
  Kit.painted(c(0.44, 0.10, 0.12), inRoom([box(bed.x + 0.36, 0.28, bed.z + 0.42, 1.52, 0.29, 0.84), box(bed.x + 0.62, 0.28, bed.z - 0.42, 1.00, 0.29, 0.84)])), Kit.painted(c(0.95, 0.93, 0.88), inRoom([box(bed.x + 0.02, 0.54, bed.z - 0.42, 0.24, 0.05, 0.84)])),
  // A card on the pillow; a robe laid over the bed's foot; slippers.
  Kit.painted(c(0.94, 0.92, 0.84), inRoom([Parks.beam(v(-11.90, 0.66, bed.z - 0.42), v(-11.98, 0.80, bed.z - 0.42), 0.26, 0.012)])),
  Kit.pictureAt(90deg, Asset.texture("hos-you.png"), 0.0, 0.0, 0.0, 0.24, 0.12) |> Scene.rotateZ(Angle.radians(0.52)) |> Scene.translate(v(-11.932, up(mine.k) + 0.735, bed.z - 0.42)),
  Kit.painted(c(0.88, 0.88, 0.86), inRoom([box(bed.x + 0.86, 0.57, bed.z - 0.1, 0.40, 0.05, 1.2), Parks.turned(-10.9, bed.z - 1.12, 0.012, 0.06, 0.27, 0.095, 0.0), Parks.turned(-10.9, bed.z - 1.26, 0.012, 0.06, 0.27, 0.095, 0.0)])),
  Kit.painted(c(0.50, 0.38, 0.18), inRoom(sides |> List.map((s) => box(-12.25, 0.52, bed.z + 1.15 * s, 0.08, 0.22, 0.08)))), Kit.glowing(c(1.0, 0.76, 0.42), inRoom(sides |> List.map((s) => box(-12.25, 0.74, bed.z + 1.15 * s, 0.26, 0.24, 0.26)))),
  // A table by the window, laid for one, the cover still on; one chair drawn out.
  Kit.painted(c(0.92, 0.91, 0.86), inRoom([box(table.x, 0.0, table.z, 0.84, 0.74, 0.84)])), Kit.painted(c(0.40, 0.10, 0.09), inRoom([box(table.x, 0.40, table.z - 0.95, 0.46, 0.09, 0.46), box(table.x, 0.49, table.z - 1.15, 0.46, 0.52, 0.07)])), Kit.painted(c(0.18, 0.10, 0.06), inRoom(sides |> List.concatMap((s) => sides |> List.map((t) => box(table.x + 0.19 * s, 0.0, table.z - 0.95 + 0.19 * t, 0.04, 0.40, 0.04))))),
  Kit.covered(Rounds.turned(14.0, [(0.20, 0.0), (0.19, 0.06), (0.13, 0.13), (0.02, 0.16), (0.025, 0.19), (0.0, 0.20)]), Kit.paintTexture, 3.0, c(0.74, 0.74, 0.76), [Kit.shift(table.x, up(mine.k) + 0.74 - 0.5, table.z, box(0.0, 0.0, 0.0, 1.0, 1.0, 1.0))]),
  Kit.steel(grey(0.8), inRoom([box(table.x - 0.28, 0.745, table.z - 0.04, 0.02, 0.008, 0.20), box(table.x + 0.28, 0.745, table.z - 0.04, 0.02, 0.008, 0.20)])),
  // Curtains, drawn back.
  Kit.painted(c(0.44, 0.10, 0.12), inRoom(sides |> List.concatMap((s) => List.range(5.0) |> List.map((k) => box(window.x + s * (1.02 + 0.11 * k), 0.10, mine.z1 - 0.10 - 0.05 * Math.mod(k, 2.0), 0.11, 2.6, 0.08))))), Kit.steel(c(0.62, 0.48, 0.24), inRoom([box(window.x, 2.70, mine.z1 - 0.12, 3.4, 0.04, 0.04)])),
  // The telephone, by the bed.
  Kit.painted(grey(0.05), inRoom([box(-12.2, 0.52, bed.z - 1.02, 0.18, 0.09, 0.18), box(-12.2, 0.61, bed.z - 1.02, 0.07, 0.05, 0.24)]))])

// ---- The lobby ---------------------------------------------------------------------------------------------

let desk = { x: -3.0, z: 4.6, w: 6.4 }
let columnsAt = [-7.6, 3.6] |> List.concatMap((x) => [-3.6, 2.9] |> List.map((z) => box(x, 0.0, z, 0.6, lid, 0.6)))
// Keys, one hook empty: its key's on the desk.
let hooks = List.range(4.0) |> List.concatMap((r) => List.range(14.0) |> List.map((k) => (r == 1.0 && k == 8.0, desk.x - 2.6 + 0.4 * k, 1.05 + 0.36 * r)))
let sofa = [box(0.0, 0.0, 0.0, 2.2, 0.42, 0.80), box(0.0, 0.42, -0.32, 2.2, 0.46, 0.18), box(-1.0, 0.42, 0.06, 0.20, 0.22, 0.68), box(1.0, 0.42, 0.06, 0.20, 0.22, 0.68)]
let sofas = [(-9.6, -5.2, 0.0), (-9.6, -2.2, Math.pi)]
let seated = (bs: List<Parks.Turned>): List<Parks.Turned> => sofas |> List.concatMap((e) => let (x, z, yaw) = e in bs |> List.map((b) => Rounds.set(yaw, 0.0, b) |> Kit.shift(x, floor, z)))
let luggage = { x: 5.4, z: -4.6 }
let shaft = [box(lift.x, 0.0, lift.back + 0.05, lift.w + 1.6, lid, 0.1), ..sides |> List.map((s) => box(lift.x + s * (lift.w / 2.0 + 0.40), 0.0, (corridor.z + lift.back) / 2.0, 0.8, lid, lift.back - corridor.z))]
let lobbyScene: Scene.t = Scene.group([
  Kit.skinned(paper, 1.4, c(0.86, 0.84, 0.78), List.flatten([shaft, [box(lift.x, lift.h, corridor.z + 0.1, lift.w, lid - lift.h, 0.2)]])),
  Kit.clad(Finishes.precast, c(0.50, 0.40, 0.28), columnsAt), Kit.painted(c(0.62, 0.48, 0.24), columnsAt |> List.concatMap((b) => [Kit.box(b.x, 0.0, b.z, 0.72, 0.22, 0.72), Kit.box(b.x, lid - 0.22, b.z, 0.72, 0.22, 0.72)])),
  // The desk, its top, the bell, the book, and a key for you.
  Kit.painted(c(0.26, 0.14, 0.08), [box(desk.x, 0.0, desk.z, desk.w, 1.04, 0.7), box(desk.x, 0.92, 7.6, 6.4, 1.62, 0.2)]), Kit.concrete(grey(0.62), [box(desk.x, 1.04, desk.z, desk.w + 0.2, 0.06, 0.84)]),
  Kit.covered(Rounds.turned(12.0, [(0.07, 0.0), (0.07, 0.015), (0.05, 0.05), (0.012, 0.065), (0.012, 0.08), (0.0, 0.082)]), Kit.paintTexture, 3.0, c(0.80, 0.64, 0.28), [box(desk.x + 0.7, 1.10 - 0.5, desk.z - 0.1, 1.0, 1.0, 1.0)]),
  Kit.painted(c(0.92, 0.90, 0.82), [Parks.turned(desk.x - 0.5, desk.z, 1.10, 1.13, 0.56, 0.36, 0.08)]), Kit.painted(c(0.40, 0.08, 0.08), [Parks.turned(desk.x - 0.5, desk.z, 1.10, 1.115, 0.62, 0.42, 0.08)]),
  Kit.steel(c(0.76, 0.60, 0.28), List.append([Parks.turned(desk.x + 0.16, desk.z - 0.16, 1.10, 1.108, 0.03, 0.13, 0.9)], hooks |> List.filter((e) => let (gone, _, _) = e in not gone) |> List.map((e) => let (_, x, y) = e in box(x, y, 7.47, 0.03, 0.12, 0.012)))),
  Kit.painted(c(0.50, 0.08, 0.07), List.append([Parks.turned(desk.x + 0.26, desk.z - 0.24, 1.10, 1.112, 0.07, 0.13, 0.9)], hooks |> List.filter((e) => let (gone, _, _) = e in not gone) |> List.map((e) => let (_, x, y) = e in box(x, y - 0.13, 7.47, 0.06, 0.13, 0.014)))),
  Kit.steel(c(0.76, 0.60, 0.28), hooks |> List.map((e) => let (_, x, y) = e in box(x, y + 0.12, 7.48, 0.03, 0.03, 0.05))),
  // A notice on a stand, as you come in.
  Kit.steel(c(0.62, 0.48, 0.24), [box(-2.2, 0.0, -4.4, 0.05, 1.05, 0.05), box(-2.2, floor, -4.4, 0.42, 0.03, 0.42)]), Kit.painted(c(0.62, 0.48, 0.24), [box(-2.2, 1.05, -4.4, 1.06, 0.52, 0.05)]), Kit.picture(Asset.texture("hot-ready.png"), -2.2, 1.31, -4.435, 0.98, 0.44),
  Kit.painted(c(0.40, 0.09, 0.09), seated(sofa)), Kit.painted(c(0.24, 0.13, 0.07), [box(-9.6, 0.36, -3.7, 1.3, 0.05, 0.6), ..sides |> List.map((s) => box(-9.6 + 0.5 * s, 0.0, -3.7, 0.06, 0.36, 0.5))]), Kit.painted(c(0.90, 0.88, 0.80), [box(-9.3, 0.41, -3.7, 0.10, 0.09, 0.10), box(-9.9, 0.41, -3.7, 0.10, 0.09, 0.10)]),
  // Cases on a brass trolley, nobody's.
  Kit.steel(c(0.76, 0.60, 0.28), [Kit.bar(0.04, v(luggage.x - 0.55, 0.25, luggage.z), v(luggage.x - 0.55, 1.75, luggage.z)), Kit.bar(0.04, v(luggage.x + 0.55, 0.25, luggage.z), v(luggage.x + 0.55, 1.75, luggage.z)), Kit.bar(0.04, v(luggage.x - 0.55, 1.75, luggage.z), v(luggage.x + 0.55, 1.75, luggage.z))]),
  Kit.painted(grey(0.05), sides |> List.concatMap((s) => sides |> List.map((t) => box(luggage.x + 0.5 * s, floor, luggage.z + 0.26 * t, 0.12, 0.15, 0.05)))),
  Kit.painted(c(0.40, 0.09, 0.09), [box(luggage.x, 0.17, luggage.z, 1.24, 0.08, 0.68)]), Kit.painted(c(0.30, 0.19, 0.10), [box(luggage.x - 0.12, 0.25, luggage.z, 0.86, 0.26, 0.56), box(luggage.x + 0.02, 0.70, luggage.z, 0.60, 0.20, 0.42)]), Kit.painted(c(0.16, 0.24, 0.26), [box(luggage.x + 0.04, 0.51, luggage.z, 0.74, 0.19, 0.50)]),
  // The lift's car, its light on, and the case in its doors.
  Kit.painted(c(0.46, 0.34, 0.20), [box(lift.x, 0.0, lift.back - 0.03, lift.w, lift.h, 0.05), box(lift.x, lift.h, (corridor.z + 0.2 + lift.back) / 2.0, lift.w, 0.05, lift.back - corridor.z - 0.2)]), Kit.painted(c(0.40, 0.09, 0.09), [box(lift.x, 0.0, (corridor.z + lift.back) / 2.0, lift.w, floor + 0.006, lift.back - corridor.z)]), Kit.glowing(c(1.0, 0.92, 0.74), [box(lift.x, lift.h - 0.03, 2.1, 0.9, 0.03, 0.9)]),
  Kit.painted(c(0.34, 0.20, 0.10), [Parks.turned(lift.x, corridor.z - 0.02, floor, floor + 0.52, 0.24, 0.72, 0.05)]), Kit.painted(grey(0.06), [Parks.turned(lift.x, corridor.z - 0.02, floor + 0.52, floor + 0.56, 0.03, 0.18, 0.05)]),
  Kit.steel(c(0.60, 0.50, 0.32), [box(lift.x, lift.h, corridor.z - 0.02, lift.w + 0.24, 0.12, 0.10), ..sides |> List.map((s) => box(lift.x + s * (lift.w / 2.0 + 0.06), 0.0, corridor.z - 0.02, 0.12, lift.h, 0.10))]),
  Kit.glowing(c(1.0, 0.82, 0.54), [-9.6, -3.0, 3.0] |> List.concatMap((x) => [-4.4, 1.6] |> List.map((z) => box(x, lid - 0.04, z, 0.7, 0.04, 0.7))))])
// Its doors try, and find the case, and think again: 0 open to 1 on it.
let shutting = (tts: float): float =>
  let t = Math.mod(tts, 7.0) in
  if t < 2.5 then t / 2.5 else if t < 2.9 then 1.0 else if t < 4.4 then 1.0 - (t - 2.9) / 1.5 else 0.0
let leaf = lift.w / 2.0 - 0.02
let leavesAt = (tts: float): List<Parks.Turned> => sides |> List.map((s) => box(lift.x + s * (leaf / 2.0 + 0.14 + (leaf - 0.16) * (1.0 - shutting(tts))), floor, corridor.z + 0.12, leaf, lift.h - floor, 0.03))

// ---- Outside -------------------------------------------------------------------------------------------------

let canopy = { x: 4.6, z0: -14.0, h: 3.0 }
let posts = sides |> List.map((s) => box(s * (canopy.x - 0.4), 0.0, canopy.z0 + 0.4, 0.34, canopy.h, 0.34))
let sign = { w: 11.0, h: 2.75, y: top + 1.0 }
let tubs = sides |> List.map((s) => (2.1 * s, -8.8))
let outScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.60), [box(0.0, canopy.h, (canopy.z0 - half.z) / 2.0, 2.0 * canopy.x, 0.5, 0.0 - half.z - canopy.z0)]), Kit.steel(c(0.62, 0.48, 0.24), posts),
  Kit.glowing(c(1.0, 0.84, 0.56), [-3.0, -1.0, 1.0, 3.0] |> List.concatMap((x) => [-12.8, -11.0, -9.2] |> List.map((z) => box(x, canopy.h - 0.03, z, 0.26, 0.03, 0.26)))),
  Kit.skinned(carpet, 1.8, c(0.9, 0.9, 0.9), [box(0.0, 0.0, -11.2, 2.2, apron + 0.012, 6.6)]),
  Kit.steel(c(0.62, 0.48, 0.24), Kit.doorframe(door.x, door.h, 0.0 - half.z + 0.15, 0.36)),
  Kit.painted(c(0.30, 0.20, 0.13), tubs |> List.map((e) => let (x, z) = e in box(x, 0.0, z, 0.6, 0.55, 0.6))), Kit.clad(Finishes.foliage, c(0.16, 0.26, 0.12), tubs |> List.concatMap((e) => let (x, z) = e in [box(x, 0.55, z, 0.56, 0.9, 0.56), Parks.turned(x, z, 0.6, 1.62, 0.36, 0.36, 0.78)])),
  // Its name, up on the roof on legs.
  Kit.steel(grey(0.24), List.range(6.0) |> List.concatMap((k) => let x = -5.0 + 2.0 * k in [box(x, top, -7.14, 0.10, sign.h + 1.0, 0.10), Kit.bar(0.08, v(x, top, -5.4), v(x, sign.y + 1.6, -7.1))])),
  Kit.painted(grey(0.04), [box(0.0, sign.y, -7.25, sign.w + 0.2, sign.h + 0.1, 0.12)]), Kit.picture(Asset.texture("hot-sign.png"), 0.0, sign.y + sign.h / 2.0 + 0.05, -7.32, sign.w, sign.h),
  // A tank and the lift's house.
  Kit.concrete(grey(0.46), [box(6.2, top, 2.6, 4.0, 2.8, 3.6)]), Kit.painted(grey(0.30), sides |> List.concatMap((s) => [box(0.0, top, s * (half.z - 0.15), 2.0 * half.x, 0.9, 0.3), box(s * (half.x - 0.15), top, 0.0, 0.3, 0.9, 2.0 * half.z - 0.6)]))])

// ---- What's on the walls ---------------------------------------------------------------------------------

let fourth: Fittings.Parts = Fittings.all([
  Fittings.on(Fittings.facingSouth(corridor.z), [Fittings.outlet(-3.4, 0.3), Fittings.outlet(3.4, 0.3), Fittings.outlet(7.6, 0.3), Fittings.thermostat(-6.8), Fittings.alarm(-7.4)]),
  Fittings.on(Fittings.facingNorth(0.0 - corridor.z), [Fittings.outlet(-7.6, 0.3), Fittings.outlet(-0.4, 0.3), Fittings.extinguisher(7.2), Fittings.switch(7.8, 1.2)]),
  ..[-10.6, -3.6, 3.4] |> List.concatMap((x) => [Fittings.vent(x, clear, 0.0, 0.4), Fittings.smoke(x + 1.9, clear, 0.0)])])
let fittings: Fittings.Parts = Fittings.all([
  Fittings.all(fourths |> List.map((k) => fourth |> Fittings.mapped((bs) => raised(up(k), bs)))),
  // Your room's, either side of the bed and by the door, and its air.
  Fittings.on(Fittings.facingEast(thick - half.x + 0.15), [Fittings.outlet(0.0 - bed.z - 1.5, 0.35), Fittings.outlet(1.5 - bed.z, 0.35)]) |> Fittings.mapped((bs) => raised(up(mine.k), bs)),
  Fittings.on(Fittings.facingNorth(corridor.z + 0.2), [Fittings.switch(mine.door + 1.15, 1.2), Fittings.thermostat(mine.door + 1.45), Fittings.grille(mine.door, 2.35, 0.9, 0.3)]) |> Fittings.mapped((bs) => raised(up(mine.k), bs)),
  // The lobby's.
  Fittings.on(Fittings.facingNorth(thick - half.z), [Fittings.switch(1.8, 1.2), Fittings.alarm(2.2), Fittings.outlet(5.0, 0.3), Fittings.outlet(-5.6, 0.3)]),
  Fittings.vent(-5.0, lid, -4.6, 0.5), Fittings.vent(4.0, lid, -4.6, 0.5), Fittings.smoke(0.0, lid, -4.0)])
// Boots, up the corridor's end wall and along its ceiling. Each time you get to
// four they've come further; by the last they're nearly at the stairs.
let printsTo = (k: float): float => 0.6 + 4.8 * k
let prints = fourths |> List.concatMap((k) => Fittings.climb(Fittings.facingEast(corridor.x0 + 0.1), 0.5, up(k), 0.0, up(k) + clear, printsTo(k)))

// ---- The site ------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([shellScene, floorsScene, cartScene, roomScene, lobbyScene, outScene, Fittings.scene(fittings)]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.36), yard), Fittings.prints(prints),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.006, 0.0 - half.z - 0.5, 2.0 * half.x + 1.0, 2.4, 0.0)]),
  Glass.panesOf([Kit.hung(window.x, up(mine.k) + window.head, half.z - thick / 2.0, window.w, window.head - window.sill)])])
let moving = (tts: float): Scene.t => Kit.painted(brass, leavesAt(tts))
let glass = box(window.x, up(mine.k) + window.sill, half.z - thick / 2.0, window.w, window.head - window.sill, 0.1)
let solids: List<Parks.Turned> = List.flatten([yard, outer, tower, [roof, glass], slabs, wellWalls, corridorWalls, roomWalls, ramps, turns, [last.solid], columnsAt, shaft, posts,
  [box(0.0, canopy.h, (canopy.z0 - half.z) / 2.0, 2.0 * canopy.x, 0.5, 0.0 - half.z - canopy.z0), box(desk.x, 0.0, desk.z, desk.w + 0.2, 1.1, 0.84), box(-2.2, 0.0, -4.4, 1.06, 1.57, 0.2), box(luggage.x, 0.0, luggage.z, 1.24, 1.8, 0.68),
    // (The lift's no way in, past the case.)
    box(lift.x, 0.0, corridor.z - 0.02, 0.3, 0.6, 0.74),
    box(lift.x, 0.0, corridor.z + 0.1, lift.w, lift.h, 0.2)],
  sofas |> List.map((e) => let (x, z, _) = e in box(x, 0.0, z, 2.2, 0.9, 0.9)), [box(-9.6, 0.0, -3.7, 1.3, 0.42, 0.6)], tubs |> List.map((e) => let (x, z) = e in box(x, 0.0, z, 0.6, 1.5, 0.6)),
  onFourths([box(corridor.x0 + 0.42, 0.0, 0.0, 0.6, 1.0, 0.56)]), atCarts([box(0.16, 0.0, 0.0, 1.44, 1.2, 0.50)]),
  inRoom([box(bed.x, 0.0, bed.z, 2.3, 0.6, 1.7), box(table.x, 0.0, table.z, 0.84, 0.78, 0.84), box(table.x, 0.0, table.z - 0.98, 0.46, 1.0, 0.5), box(-12.25, 0.0, bed.z - 1.15, 0.44, 0.8, 0.42), box(-12.25, 0.0, bed.z + 1.15, 0.44, 0.8, 0.42), box(doorway.b + 0.04, 0.0, corridor.z + 0.66, 0.05, 2.12, 0.94)])])
// The first two are under its roof: island.mjs keeps them off the grass.
let indoors = 2.0
let lights: List<Kit.Lamp> = [
  { x: -5.0, y: 2.5, z: -1.6, r: 1.0, g: 0.84, b: 0.60, intensity: 1.5, range: 13.0 },
  { x: 4.6, y: 2.4, z: -2.4, r: 1.0, g: 0.84, b: 0.60, intensity: 1.0, range: 9.0 },
  { x: 0.0, y: 2.7, z: -11.6, r: 1.0, g: 0.86, b: 0.62, intensity: 1.6, range: 22.0 },
]
// Up on a fourth floor, its own lamps: two down the corridor, and in your room,
// that one's. On the stairs, the lamps at the floor below and the one above.
let live = (_: float, eye: Vec3.t): List<Kit.Lamp> =>
  let at = Math.clamp(0.0, 4.0, (Vec3.y(eye) - 1.6 - floor) / storey) in
  let (k, under) = (Math.floor(at + 0.5), Math.floor(at)) in
  let near = Math.clamp(0.0, 1.0, 2.0 * (1.0 - 2.0 * Math.abs(at - k))) in
  // (Coming on as you come in at the door.)
  let within = if Math.abs(Vec3.x(eye)) < half.x && Vec3.z(eye) < half.z then Math.clamp(0.0, 1.0, (Vec3.z(eye) + half.z) / 2.0) else 0.0 in
  let inside = near * within in
  let stair = (k: float, share: float): Kit.Lamp => { x: 9.6, y: up(k) + 2.4, z: 0.3, r: 0.94, g: 0.98, b: 0.86, intensity: 0.8 * within * Math.clamp(0.0, 1.0, share), range: 6.5 } in
  let room = if k == mine.k then inside * Math.clamp(0.0, 1.0, (-1.0 - Vec3.x(eye)) / 4.0) else 0.0 in
  let hall = if k > 0.0 then inside else 0.0 in
  [{ x: -7.8, y: up(k) + 2.2, z: 0.0, r: 1.0, g: 0.76, b: 0.48, intensity: 0.9 * hall, range: 8.0 }, { x: 1.4, y: up(k) + 2.2, z: 0.0, r: 1.0, g: 0.76, b: 0.48, intensity: 0.9 * hall, range: 8.0 },
    stair(under, 2.0 * (under + 1.0 - at)), stair(under + 1.0, if under < mine.k then 2.0 * (at - under) else 0.0), { x: -10.2, y: up(k) + 1.9, z: 4.6, r: 1.0, g: 0.80, b: 0.52, intensity: 1.2 * room, range: 6.0 }]
    |> List.filter((l) => l.intensity > 0.0)
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: live, view: (-1.0, -18.6, 0.04, 0.22) }
