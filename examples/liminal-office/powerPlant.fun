// A power plant that has been made into a swimming bath, or the other way
// round: what glows at the bottom of the pool is fuel. Across the water,
// somebody's living room is drawn up to the controls.
//
// One site (kit.fun): all but a ball is one model. powerPlant.mjs makes
// its sign, its water and what's on.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 56.0, d: 58.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.plant)

// ---- The hall ------------------------------------------------------------------------------------

let hall = { x: 12.6, z0: -14.0, z1: 25.0, h: 11.0 }
let thick = 0.5
let top = hall.h + 0.9
let door = { x: 1.6, h: 3.0 }
let mid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
let frontZ = hall.z0 - thick
let outer = Kit.shell(door.x, door.h, hall.x, hall.z0, hall.z1, thick, top)
let lining = Kit.shell(door.x, door.h, hall.x - 0.06, hall.z0 + 0.06, hall.z1 - 0.06, 0.06, hall.h)
let ribs = sides |> List.concatMap((s) => List.range(6.0) |> List.map((k) => Kit.box(s * (hall.x - 0.3), 0.0, -10.2 + 6.4 * k, 0.6, hall.h, 0.5)))
let girders = List.range(6.0) |> List.concatMap((k) => [Kit.box(0.0, hall.h - 0.8, -10.2 + 6.4 * k, 2.0 * hall.x, 0.8, 0.18), Kit.box(0.0, hall.h - 0.84, -10.2 + 6.4 * k, 2.0 * hall.x, 0.08, 0.5)])
let buttresses = sides |> List.concatMap((s) => [4.2, 8.4, 12.7] |> List.map((x) => Kit.box(s * x, 0.0, frontZ - 0.25, 0.9, top + 0.2, 0.52)))
// The crane that moves the fuel, stopped over the shallow end.
let crane = List.append([-1.1, 1.1] |> List.map((z) => Kit.box(0.0, 8.2, 6.0 + z, 2.0 * hall.x - 0.8, 0.9, 0.42)),
  [Kit.box(-4.2, 7.9, 6.0, 1.9, 1.3, 1.7), ..sides |> List.map((s) => Kit.box(s * (hall.x - 0.55), 7.8, mid, 0.3, 0.4, deep - 0.4))])
let strips = [-7.6, 7.6] |> List.concatMap((x) => List.range(6.0) |> List.map((k) => (noise(5.0 * k + x) > 0.4, Kit.box(x, hall.h - 1.3, -7.0 + 6.4 * k, 0.35, 0.10, 2.6))))
let pipes = sides |> List.concatMap((s) => [0.55, 1.50] |> List.map((y) => Kit.bar(0.8, v(s * hall.x, y, 12.0), v(s * 17.4, y, 12.0))))
let hallScene: Scene.t = Scene.group([
  Kit.concrete(c(0.58, 0.57, 0.55), List.append(outer, buttresses)),
  Kit.clad(Finishes.tiles, c(0.56, 0.62, 0.62), lining), Kit.concrete(grey(0.50), ribs),
  Kit.concrete(grey(0.42), [Kit.box(0.0, hall.h, mid, 2.0 * hall.x, 0.3, deep)]),
  Kit.painted(c(0.24, 0.28, 0.28), girders), Kit.painted(c(0.58, 0.43, 0.08), crane),
  Kit.painted(grey(0.10), [Kit.box(-4.2, 4.4, 6.0, 0.06, 3.5, 0.06), Kit.box(-4.2, 4.0, 6.0, 0.5, 0.42, 0.5), Kit.box(0.0, door.h - 0.05, hall.z0 - 0.22, 2.0 * door.x + 0.3, 0.16, 0.66),
    ..sides |> List.map((s) => Kit.box(s * (door.x + 0.06), 0.0, hall.z0 - 0.22, 0.18, door.h, 0.66))]),
  Kit.glowing(c(0.80, 0.94, 0.96), Kit.flagged(true, strips)), Kit.painted(grey(0.34), Kit.flagged(false, strips)),
  Kit.painted(grey(0.08), [Kit.box(0.0, 4.75, frontZ - 0.06, 6.4, 2.4, 0.12)]),
  Kit.picture(Asset.texture("plant-sign.png"), 0.0, 5.95, frontZ - 0.13, 6.1, 2.1),
  // Pipes from the hall to its towers.
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, c(0.46, 0.47, 0.45), pipes),
])

// ---- The towers ----------------------------------------------------------------------------------

let towers = sides |> List.map((s) => { x: s * 20.6, z: 12.0 })
let tower = { r: 6.6, h: 25.0, foot: 2.2 }
let waist = (y: float): float => let t = (y - 0.74) / 0.74 in tower.r * 0.60 * Math.sqrt(1.0 + 1.78 * t * t)
let hyperbola: Scene.t = Rounds.turned(28.0, List.append([(waist(1.0) - 0.3, tower.h), (waist(0.92) - 0.3, 0.92 * tower.h)],
  List.range(11.0) |> List.map((k) => let y = k / 10.0 in (waist(y), tower.foot + y * (tower.h - tower.foot)))))
let legs = towers |> List.concatMap((t) => Rounds.around(18.0) |> List.concatMap((a) => sides |> List.map((s) =>
  let at = (r: float, y: float, b: float) => Rounds.out(r, y, b) |> Vec3.add(v(t.x, 0.0, t.z)) in Kit.bar(0.30, at(tower.r + 0.3, 0.0, a), at(waist(0.0) - 0.15, tower.foot + 0.1, a + 0.174 * s)))))
let towerScene: Scene.t = Scene.group([
  Kit.covered(hyperbola, Kit.concreteTexture, 4.5, c(0.55, 0.54, 0.53), towers |> List.map((t) => Kit.box(t.x, -0.5, t.z, 1.0, 1.0, 1.0))),
  Kit.concrete(grey(0.46), legs),
  Kit.painted(grey(0.05), towers |> List.map((t) => Kit.box(t.x, 0.0, t.z, 7.0, tower.foot, 7.0))),
  Kit.glowing(c(0.95, 0.10, 0.06), towers |> List.concatMap((t) => [0.78, 2.36, 3.93, 5.50] |> List.map((a) => let p = Rounds.out(waist(1.0), tower.h, a) in Kit.box(t.x + Vec3.x(p), tower.h, t.z + Vec3.z(p), 0.28, 0.34, 0.28)))),
])

// ---- The bath --------------------------------------------------------------------------------------

// The poolside stands `deck` up, so that there is somewhere for the pool to go.
let deck = 1.6
let edge = -4.4
let bath = { x: 5.6, z0: 1.0, z1: 15.6, water: 1.36 }
let bathMid = (bath.z0 + bath.z1) / 2.0
let bathLong = bath.z1 - bath.z0
let decks = [
  Kit.box(0.0, 0.0, (edge + bath.z0) / 2.0, 2.0 * hall.x, deck, bath.z0 - edge), Kit.box(0.0, 0.0, (bath.z1 + hall.z1) / 2.0, 2.0 * hall.x, deck, hall.z1 - bath.z1),
  ..sides |> List.map((s) => Kit.box(s * (bath.x + hall.x) / 2.0, 0.0, bathMid, hall.x - bath.x, deck, bathLong))]
let steps = Kit.stairs(v(0.0, apron, edge - 3.0), v(0.0, deck, edge), 3.0, 9.0)
// A rail along the edge you climb to, and all round the water.
let round = bath.x + 0.35
let south = bath.z0 - 0.35
let north = bath.z1 + 0.35
let guards = List.append(
  sides |> List.map((s) => Kit.railing(v(s * 1.5, deck, edge + 0.06), v(s * (hall.x - 0.1), deck, edge + 0.06))),
  [Kit.railing(v(0.0 - round, deck, south), v(round, deck, south)), Kit.railing(v(0.0 - round, deck, north), v(round, deck, north)), ..sides |> List.map((s) => Kit.railing(v(s * round, deck, south), v(s * round, deck, north)))])
// The fuel: racks on the bottom, most cells alight.
let racks = List.range(4.0) |> List.concatMap((i) => List.range(6.0) |> List.map((j) => { x: 2.5 * (i - 1.5), z: bath.z0 + 1.5 + 2.32 * j, seed: 11.0 * i + 5.0 * j }))
let cells = racks |> List.concatMap((r) => List.range(16.0) |> List.map((q) => (noise(r.seed + 7.0 * q) > 0.22, Kit.box(r.x + 0.5 * (Math.mod(q, 4.0) - 1.5), 0.62, r.z + 0.5 * (Math.floor(q / 4.0) - 1.5), 0.34, 0.03, 0.34))))
let bathScene: Scene.t = Scene.group([
  Kit.clad(Finishes.tiles, c(0.66, 0.72, 0.72), decks),
  Kit.clad(Finishes.tiles, c(0.12, 0.34, 0.48), List.append(
    [Kit.box(0.0, 0.0, bathMid, 2.0 * bath.x, 0.05, bathLong), Kit.box(0.0, 0.0, bath.z0 + 0.03, 2.0 * bath.x, deck - 0.02, 0.06), Kit.box(0.0, 0.0, bath.z1 - 0.03, 2.0 * bath.x, deck - 0.02, 0.06)],
    sides |> List.map((s) => Kit.box(s * (bath.x - 0.03), 0.0, bathMid, 0.06, deck - 0.02, bathLong)))),
  Kit.painted(c(0.07, 0.24, 0.40), List.append([bath.z0 - 0.15, bath.z1 + 0.15] |> List.map((z) => Kit.box(0.0, deck, z, 2.0 * bath.x + 0.6, 0.03, 0.3)), sides |> List.map((s) => Kit.box(s * (bath.x + 0.15), deck, bathMid, 0.3, 0.03, bathLong)))),
  // The line the water leaves.
  Kit.painted(c(0.62, 0.74, 0.76), List.append([bath.z0 + 0.065, bath.z1 - 0.065] |> List.map((z) => Kit.box(0.0, bath.water + 0.01, z, 2.0 * bath.x, 0.05, 0.02)), sides |> List.map((s) => Kit.box(s * (bath.x - 0.065), bath.water + 0.01, bathMid, 0.02, 0.05, bathLong)))),
  Kit.painted(c(0.03, 0.08, 0.12), racks |> List.map((r) => Kit.box(r.x, 0.05, r.z, 2.1, 0.56, 2.1))),
  Kit.glowing(c(0.36, 0.80, 1.0), Kit.flagged(true, cells)), Kit.painted(c(0.02, 0.05, 0.08), Kit.flagged(false, cells)),
  Kit.painted(c(0.60, 0.62, 0.60), List.append(guards, steps.rails) |> List.concatMap((r) => r.bars)),
  Kit.clad(Finishes.tiles, c(0.60, 0.66, 0.66), steps.treads), Kit.painted(grey(0.30), steps.stringers),
])
// Lane ropes: floats strung the length of it.
let ropes = sides |> List.concatMap((s) => List.range(48.0) |> List.map((k) => (Math.mod(Math.floor(k / 3.0), 2.0) == 0.0, Kit.box(1.87 * s, bath.water - 0.03, bath.z0 + 0.3 + 0.298 * k, 0.12, 0.09, 0.22))))
// A diving board, the attendant's chair, and loungers with their towels out.
let board = { x: 0.0, z: bath.z0 }
let chairAt = { x: -9.0, z: 5.4 }
let loungers = sides |> List.concatMap((s) => [8.2, 10.4, 12.6] |> List.map((z) => { x: s * 8.4, z: z, s: s, towel: noise(z + 3.0 * s) }))
let onLounger = (l, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => Rounds.set((0.0 - l.s) * Math.pi / 2.0, 0.0, b) |> Kit.shift(l.x, deck, l.z))
let frameOf = [Kit.box(0.0, 0.28, 0.35, 0.66, 0.05, 1.3), Kit.bar(0.05, v(-0.31, 0.30, -0.30), v(-0.31, 0.78, -0.86)), Kit.bar(0.05, v(0.31, 0.30, -0.30), v(0.31, 0.78, -0.86)), Parks.beam(v(0.0, 0.30, -0.30), v(0.0, 0.78, -0.86), 0.60, 0.04),
  ..[-0.28, 0.28] |> List.concatMap((x) => [-0.25, 0.92] |> List.map((z) => Kit.box(x, 0.0, z, 0.05, 0.28, 0.05)))]
let towelOf = [Kit.box(0.0, 0.33, 0.32, 0.56, 0.015, 1.24), Parks.beam(v(0.0, 0.345, -0.30), v(0.0, 0.79, -0.82), 0.56, 0.02)]
let towels = [c(0.62, 0.20, 0.14), c(0.70, 0.60, 0.30), c(0.22, 0.42, 0.44)]
let poolsideScene: Scene.t = Scene.group([
  Kit.painted(c(0.62, 0.12, 0.09), Kit.flagged(true, ropes)), Kit.painted(c(0.72, 0.72, 0.68), Kit.flagged(false, ropes)),
  Kit.painted(c(0.52, 0.68, 0.70), [Kit.box(board.x, deck + 1.02, board.z + 0.35, 0.52, 0.06, 3.3)]),
  Kit.painted(grey(0.50), [-0.3, 0.3] |> List.concatMap((x) => [Kit.box(board.x + x, deck, board.z - 1.2, 0.06, 1.9, 0.06), Kit.box(board.x + x, deck, board.z - 0.42, 0.06, 1.02, 0.06)])),
  Kit.painted(grey(0.50), [0.3, 0.6, 0.9] |> List.map((y) => Kit.box(board.x, deck + y, board.z - 1.2, 0.6, 0.05, 0.10))),
  Kit.painted(c(0.70, 0.70, 0.66), List.append([Kit.box(chairAt.x, deck + 1.8, chairAt.z, 0.62, 0.05, 0.6), Kit.box(chairAt.x - 0.3, deck + 1.85, chairAt.z, 0.05, 0.62, 0.6), ..[0.45, 0.9, 1.35] |> List.map((y) => Kit.box(chairAt.x + 0.42 - 0.12 * y, deck + y, chairAt.z, 0.06, 0.05, 0.62))],
    sides |> List.concatMap((a) => sides |> List.map((b) => Kit.bar(0.06, v(chairAt.x + 0.42 * a, deck, chairAt.z + 0.36 * b), v(chairAt.x + 0.27 * a, deck + 1.8, chairAt.z + 0.28 * b)))))),
  Kit.painted(c(0.64, 0.64, 0.60), loungers |> List.concatMap((l) => onLounger(l, frameOf))),
  Scene.group(towels |> List.indexedMap((i, tint) => Kit.clad(Finishes.stucco, tint, loungers |> List.filter((l) => Math.floor(3.0 * l.towel) == i) |> List.concatMap((l) => onLounger(l, towelOf))))),
])
// The ways in and out of it: a wall of lockers either side of the stairs.
let lockerBacks = sides |> List.map((s) => Kit.box(s * 6.85, 0.0, edge - 0.25, 9.0, 1.86, 0.5))
let lockers = sides |> List.concatMap((s) => List.range(18.0) |> List.map((k) => { x: s * (2.6 + 0.5 * k), open: noise(k + 40.0 * s) > 0.93 }))
let lockerScene: Scene.t = Scene.group([
  Kit.painted(grey(0.05), lockerBacks),
  Kit.painted(c(0.20, 0.42, 0.44), lockers |> List.map((l) => if l.open then Kit.box(l.x - 0.23, 0.12, edge - 0.74, 0.02, 1.7, 0.46) else Kit.box(l.x, 0.12, edge - 0.51, 0.47, 1.7, 0.03))),
  Kit.painted(grey(0.62), lockers |> List.filter((l) => not l.open) |> List.map((l) => Kit.box(l.x + 0.16, 0.95, edge - 0.535, 0.035, 0.12, 0.02))),
  Kit.painted(c(0.40, 0.26, 0.14), sides |> List.concatMap((s) => [Kit.box(s * 6.8, 0.40, -8.0, 6.0, 0.06, 0.42), Kit.box(s * 4.4, 0.0, -8.0, 0.08, 0.40, 0.38), Kit.box(s * 9.2, 0.0, -8.0, 0.08, 0.40, 0.38)])),
])

// ---- The living room ----------------------------------------------------------------------------------

// The controls: cabinets along the end wall, a desk of switches before them.
let boardZ = hall.z1 - 0.55
let bays = List.range(9.0) |> List.map((k) => 2.3 * (k - 4.0))
let dialsAt = bays |> List.concatMap((x) => [-0.72, 0.0, 0.72] |> List.map((d) => { x: x + d, y: deck + 2.0, turn: 5.0 * noise(3.0 * x + 7.0 * d) - 2.5 }))
let dial = (z: float, r: float): List<Instance.t> => dialsAt |> List.map((d) => Parks.instanceOf(Kit.box(d.x, d.y - r, z, 2.0 * r, 2.0 * r, 0.04)))
let tileLamps = bays |> List.concatMap((x) => List.range(14.0) |> List.map((k) => { kind: Math.floor(8.0 * noise(9.0 * x + k)), at: Kit.box(x + 0.28 * (Math.mod(k, 7.0) - 3.0), deck + 2.62 + 0.18 * Math.floor(k / 7.0), boardZ - 0.31, 0.25, 0.14, 0.04) }))
let lampsOf = (kind: float): List<Parks.Turned> => tileLamps |> List.filter((l) => l.kind == kind) |> List.map((l) => l.at)
let controlScene: Scene.t = Scene.group([
  Kit.painted(c(0.44, 0.50, 0.42), List.append(bays |> List.map((x) => Kit.box(x, deck, boardZ, 2.26, 3.3, 0.6)), bays |> List.map((x) => Kit.box(x, deck, boardZ - 0.55, 2.26, 0.86, 0.6)))),
  Kit.painted(grey(0.10), [Kit.box(0.0, deck, boardZ + 0.05, 20.7, 3.36, 0.56), Kit.box(0.0, deck, boardZ - 0.5, 20.72, 0.08, 0.72)]),
  Rounds.drum |> Scene.lit(grey(0.06)) |> Scene.instanced(dial(boardZ - 0.31, 0.27)),
  Rounds.drum |> Scene.emissive(c(0.60, 0.56, 0.42)) |> Scene.instanced(dial(boardZ - 0.32, 0.23)),
  Kit.painted(c(0.30, 0.03, 0.02), dialsAt |> List.map((d) => Kit.bar(0.022, v(d.x, d.y, boardZ - 0.35), v(d.x + 0.19 * Math.sin(d.turn), d.y + 0.19 * Math.cos(d.turn), boardZ - 0.35)))),
  Kit.glowing(c(0.90, 0.66, 0.24), lampsOf(0.0)), Kit.glowing(c(0.85, 0.12, 0.06), lampsOf(1.0)), Kit.glowing(c(0.30, 0.78, 0.36), lampsOf(2.0)),
  Kit.painted(c(0.20, 0.19, 0.15), [3.0, 4.0, 5.0, 6.0, 7.0] |> List.concatMap(lampsOf)),
  Kit.painted(grey(0.07), bays |> List.concatMap((x) => List.range(20.0) |> List.map((k) => Kit.box(x + 0.2 * (Math.mod(k, 10.0) - 4.5), deck + 0.86, boardZ - 0.70 + 0.22 * Math.floor(k / 10.0), 0.05, 0.06, 0.05)))),
])
// Drawn up to them: a rug, a sofa with its back to the pool, and the set on.
let home = { x: 0.0, z: 20.7 }
let walnut = c(0.27, 0.15, 0.08)
let mustard = c(0.56, 0.36, 0.09)
let set = { x: 0.0, z: 23.0 }
let lampPost = { x: -2.1, z: 20.6 }
let inRoom = (b: Parks.Turned): Parks.Turned => b |> Kit.shift(0.0, deck, 0.0)
let armchair = [Kit.box(0.0, 0.14, 0.0, 0.86, 0.30, 0.80), Kit.box(0.0, 0.44, -0.33, 0.86, 0.50, 0.18), ..sides |> List.map((s) => Kit.box(0.36 * s, 0.44, 0.04, 0.14, 0.20, 0.72))]
let homeScene: Scene.t = Scene.group([
  Kit.clad(Finishes.stucco, c(0.46, 0.17, 0.09), [inRoom(Kit.box(home.x, 0.0, 21.5, 5.4, 0.022, 3.4))]),
  Kit.clad(Finishes.stucco, c(0.64, 0.46, 0.20), [inRoom(Kit.box(home.x, 0.022, 21.5, 4.7, 0.004, 2.7))]),
  Kit.clad(Finishes.stucco, c(0.36, 0.15, 0.08), [inRoom(Kit.box(home.x, 0.026, 21.5, 4.3, 0.004, 2.3))]),
  Kit.clad(Finishes.stucco, mustard, List.flatten([
    [Kit.box(home.x, 0.14, home.z, 2.3, 0.30, 0.86), Kit.box(home.x, 0.44, home.z - 0.34, 2.3, 0.46, 0.20)], sides |> List.map((s) => Kit.box(home.x + 1.08 * s, 0.44, home.z + 0.02, 0.18, 0.22, 0.82)),
    [-0.66, 0.0, 0.66] |> List.map((x) => Kit.box(home.x + x, 0.44, home.z + 0.10, 0.62, 0.12, 0.62)),
    armchair |> List.map((b) => Rounds.set(-0.95, 0.0, b) |> Kit.shift(2.35, 0.0, 21.7))]) |> List.map(inRoom)),
  Kit.painted(walnut, List.flatten([
    [Kit.box(home.x, 0.34, 21.85, 1.2, 0.05, 0.52), Kit.box(set.x, 0.0, set.z, 1.5, 0.50, 0.46), Kit.box(set.x, 0.50, set.z, 0.96, 0.66, 0.44)],
    sides |> List.concatMap((a) => sides |> List.concatMap((b) => [Kit.box(home.x + 0.52 * a, 0.0, 21.85 + 0.2 * b, 0.05, 0.34, 0.05), Kit.box(home.x + 1.05 * a, 0.0, home.z + 0.34 * b, 0.06, 0.14, 0.06),
      Rounds.set(-0.95, 0.0, Kit.box(0.36 * a, 0.0, 0.32 * b, 0.05, 0.14, 0.05)) |> Kit.shift(2.35, 0.0, 21.7)]))]) |> List.map(inRoom)),
  // It shows the pool.
  Kit.painted(grey(0.05), [inRoom(Kit.box(set.x - 0.10, 0.56, set.z - 0.225, 0.68, 0.54, 0.02))]),
  Kit.picture(Asset.texture("plant-set.png"), set.x - 0.10, deck + 0.83, set.z - 0.24, 0.60, 0.46),
  Kit.painted(c(0.60, 0.52, 0.30), [inRoom(Kit.box(set.x + 0.36, 0.92, set.z - 0.235, 0.08, 0.08, 0.04)), inRoom(Kit.box(set.x + 0.36, 0.78, set.z - 0.235, 0.08, 0.08, 0.04)), inRoom(Kit.box(lampPost.x, 0.0, lampPost.z, 0.34, 0.04, 0.34)), inRoom(Kit.box(lampPost.x, 0.0, lampPost.z, 0.04, 1.40, 0.04))]),
  Rounds.turned(14.0, [(0.5, -0.5), (0.30, 0.5)]) |> Scene.emissive(c(1.0, 0.74, 0.40)) |> Scene.instanced([Parks.instanceOf(inRoom(Kit.box(lampPost.x, 1.36, lampPost.z, 0.50, 0.36, 0.50)))]),
  // Two cups, and slippers.
  Kit.painted(c(0.62, 0.58, 0.48), [-0.25, 0.22] |> List.map((x) => inRoom(Kit.box(home.x + x, 0.39, 21.85, 0.08, 0.09, 0.08)))),
  Kit.painted(c(0.40, 0.14, 0.15), [-0.42, -0.30] |> List.map((x) => inRoom(Kit.box(home.x + x, 0.03, 21.32, 0.095, 0.05, 0.27)))),
])

// ---- On its walls ----------------------------------------------------------------------------------

let lined = hall.x - 0.06
let upTo = Fittings.mapped(List.map(inRoom))
// Between the ribs down a side: air, sockets by the pool, and panels by the way in.
let down = (w: Fittings.Wall, s: float): Fittings.Parts => Fittings.on(w, List.flatten([
  [Fittings.panel(s * -12.3, 0.9, hall.h), Fittings.grille(s * -7.0, 4.5, 1.8, 0.8), upTo(Fittings.extinguisher(s * -1.6)), upTo(Fittings.alarm(s * -1.2))],
  [-0.6, 5.8, 12.2, 18.6] |> List.map((z) => Fittings.grille(s * z, 5.4, 1.8, 0.8)), [0.4, 6.6, 17.4] |> List.map((z) => Fittings.outlet(s * z, deck + 0.4))]))
let fittings: Fittings.Parts = Fittings.all([
  down(Fittings.facingWest(lined), 1.0), down(Fittings.facingEast(0.0 - lined), -1.0),
  Fittings.all(sides |> List.map((s) => Fittings.duct(0.7, hall.h, v(10.6 * s, 9.65, hall.z0 + 0.06), v(10.6 * s, 9.65, hall.z1 - 0.06)))),
  Fittings.on(Fittings.facingNorth(hall.z0 + 0.06), [Fittings.switch(2.1, 1.3), Fittings.alarm(2.5), Fittings.extinguisher(3.1)]),
  // The set is plugged into the controls.
  Fittings.on(Fittings.facingSouth(boardZ - 0.85), [Fittings.outlet(-0.95, deck + 0.30)]),
  { Fittings.none with dark: Rounds.run(0.016, [v(set.x + 0.5, deck + 0.20, set.z + 0.23), v(set.x + 0.62, deck + 0.03, set.z + 0.28), v(0.95, deck + 0.03, boardZ - 0.93), v(0.95, deck + 0.29, boardZ - 0.87)]) },
  Fittings.on(Fittings.facingEast(hall.x + thick), [Fittings.downpipe(12.0, top), Fittings.downpipe(-23.0, top), Fittings.grille(4.0, 4.0, 2.4, 1.2)]),
  Fittings.on(Fittings.facingWest(0.0 - hall.x - thick), [Fittings.downpipe(-12.0, top), Fittings.downpipe(23.0, top), Fittings.grille(-4.0, 4.0, 2.4, 1.2)])])

// ---- The site --------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([hallScene, towerScene, bathScene, poolsideScene, lockerScene, controlScene, homeScene, Fittings.scene(fittings),
  Kit.clad(Finishes.tiles, c(0.40, 0.46, 0.46), [Kit.box(0.0, 0.0, (hall.z0 + edge) / 2.0, 2.0 * hall.x, apron + 0.02, edge - hall.z0)])]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.36), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, frontZ, 2.0 * hall.x, 3.4, 0.0), ..towers |> List.map((t) => Kit.laid(t.x, apron + 0.009, t.z, 14.2, 14.2, 0.0))]),
  // The water: its ripples darken what's under them, and it shines aslant.
  Kit.stains(Asset.texture("plant-water.png"), List.range(12.0) |> List.map((k) =>
    let (w, d) = ((2.0 * bath.x - 0.12) / 3.0, (bathLong - 0.12) / 4.0) in Kit.laid(w * (Math.mod(k, 3.0) - 1.0), bath.water, bathMid + d * (Math.floor(k / 3.0) - 1.5), w, d, 0.0))),
  Scene.quad() |> Scene.reflection(c(0.55, 0.85, 1.0), 0.06) |> Scene.instanced([Kit.laid(0.0, bath.water + 0.004, bathMid, 2.0 * bath.x - 0.12, bathLong - 0.12, 0.0)]),
])
// A ball, going round by itself.
let ball: Model.t = Model.fromScene(Rounds.ball |> Scene.lit(c(0.74, 0.72, 0.66)) |> Scene.scale(0.42))
let ballAt = (tts: float): (float, float) => (3.7 + 1.1 * Math.sin(0.11 * tts), bathMid + 5.2 * Math.sin(0.043 * tts + 2.0))
let moving = (tts: float): Scene.t => let (x, z) = ballAt(tts) in
  Scene.modelOf(ball) |> Scene.rotateY(Angle.radians(0.3 * tts)) |> Scene.translate(v(x, bath.water + 0.09 + 0.015 * Math.sin(1.3 * tts), z))
let solids: List<Parks.Turned> = List.flatten([
  yard, outer, buttresses, ribs, pipes, lockerBacks, decks, [steps.ramp], List.append(guards, steps.rails) |> List.map((r) => r.solid),
  sides |> List.concatMap((s) => [Kit.box(s * 6.8, 0.0, -8.0, 6.0, 0.46, 0.42)]),
  loungers |> List.map((l) => Kit.box(l.x, deck, l.z, 1.9, 0.6, 0.7)), [Kit.box(chairAt.x, deck, chairAt.z, 0.9, 2.4, 0.8), Kit.box(board.x, deck, board.z - 0.8, 0.7, 1.9, 0.9)],
  [Kit.box(0.0, deck, boardZ - 0.28, 20.7, 3.3, 1.2), Kit.box(home.x, deck, home.z, 2.34, 0.9, 0.86), Kit.box(set.x, deck, set.z, 1.5, 1.16, 0.46), Kit.box(home.x, deck, 21.85, 1.2, 0.4, 0.52), Kit.box(2.35, deck, 21.7, 0.95, 0.94, 0.95), Kit.box(lampPost.x, deck, lampPost.z, 0.3, 1.7, 0.3)],
  towers |> List.concatMap((t) => Rounds.standing(t.x, t.z, tower.r + 0.35, tower.h))])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 2.3, z: 8.3, r: 0.24, g: 0.68, b: 1.0, intensity: 2.0, range: 22.0 },
  { x: -1.7, y: 3.6, z: 21.0, r: 1.0, g: 0.72, b: 0.38, intensity: 1.5, range: 9.0 },
  { x: 0.0, y: 7.6, z: -8.0, r: 0.78, g: 0.95, b: 1.0, intensity: 1.0, range: 20.0 },
  { x: 0.0, y: 7.4, z: -20.5, r: 0.90, g: 0.95, b: 1.0, intensity: 1.9, range: 32.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (0.0, -12.4, 0.0, 0.06) }
