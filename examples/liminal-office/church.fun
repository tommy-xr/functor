// A small white country church, upside down: the ridge ploughed into the
// ground, the front door overhead with its steps and doormat. Everything
// round it is the right way up, but for one headstone. Somebody has built
// steps to the vent in the back gable. Inside you
// walk on the ceiling, the lamps standing up on their chains and the pews
// overhead; the candles are lit, and burn down. One pew is on the floor, facing the altar.
//
// Built the right way up, in its own space (its front to the south, its floor
// `floorAt` up), then turned over about z (`over`, `turnOver`). island.mjs
// places it; church.mjs makes its boards.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let churchSize: Kit.Plot = { w: 20.0, d: 34.0 }

// ---- Its shape, the right way up -------------------------------------------------------------------

let floorAt = 0.7
let eave = 4.9
let ridge = 9.4
let half = 4.2
let inner = 4.0
let front = -7.0
let back = 7.0
let mid = (front + back) / 2.0
let long = back - front
// The ceiling: flat in the middle, sloped down to the walls.
let ceiling = { y: 7.0, half: 1.9, low: 4.95 }
// The vent in the back gable, and the tower before the front one.
let vent = { half: 0.62, y0: 4.95, y1: 7.0 }
let tower = { w: 2.8, z: front - 1.55, top: 9.0, belfry: 7.1 }
let face = tower.z - tower.w / 2.0
// How high the roof is, `x` out; and how far out it is at `y`.
let pitch = (ridge - eave) / half
let roofY = (x: float): float => ridge - pitch * Math.abs(x)
let roofX = (y: float): float => (ridge - y) / pitch

// Turned over, its ridge this far in the ground.
let sunk = 0.5
let height = ridge - sunk
let over = (s: Scene.t): Scene.t => s |> Scene.rotateZ(180deg) |> Scene.translate(v(0.0, height, 0.0))
let turnOver = (b: Parks.Turned): Parks.Turned => { b with x: 0.0 - b.x, y: height - b.y, yaw: 0.0 - b.yaw, tilt: 0.0 - b.tilt }
// What you walk on inside: the ceiling.
let level = height - ceiling.y

let white = c(0.70, 0.70, 0.66)
let trim = c(0.78, 0.78, 0.74)
let oak = c(0.20, 0.10, 0.05)
let plaster = c(0.62, 0.58, 0.48)
let brass = c(0.62, 0.44, 0.16)

// ---- Outside ------------------------------------------------------------------------------------------

// The gable at `z` as you bump into it, in courses, round the vent if it's the back one.
let course = 0.15
let courses = List.range((ridge - eave) / course) |> List.map((k) => eave + k * course)
let gable = (z: float, vented: bool): List<Parks.Turned> => courses |> List.concatMap((y) =>
  let x = roofX(y + course) + 0.05 in
  if vented && y + course > vent.y0 + 0.01 && y < vent.y1 - 0.01 && x > vent.half then sides |> List.map((s) => box(s * (x + vent.half) / 2.0, y, z, x - vent.half, course, 0.2))
  else [box(0.0, y, z, 2.0 * x, course, 0.2)])
// And as you see it, whole: seams between the courses would sparkle.
let slab = (z: float, edge: List<(float, float)>): Scene.t => Cars.loft([z - 0.1, z + 0.1] |> List.map((at) => edge |> List.map((e) => let (x, y) = e in v(x, y, at))))
let gables = let x = roofX(vent.y1) in [
  slab(front, [(0.0 - half, eave), (half, eave), (0.0, ridge)]),
  slab(back, [(0.0 - x, vent.y1), (x, vent.y1), (0.0, ridge)]),
  slab(back, [(vent.half, eave), (half, eave), (x, vent.y1), (vent.half, vent.y1)]),
  slab(back, [(0.0 - half, eave), (0.0 - vent.half, eave), (0.0 - vent.half, vent.y1), (0.0 - x, vent.y1)])]
let straight = List.append(
  sides |> List.map((s) => box(s * (half + inner) / 2.0, floorAt, mid, half - inner, eave - floorAt, long)),
  [front, back] |> List.map((z) => box(0.0, floorAt, z, 2.0 * half, eave - floorAt, 0.2)))
let walls = List.flatten([straight, gable(front, false), gable(back, true)])
let towerWalls = [box(0.0, 0.0, tower.z, tower.w, tower.belfry, tower.w)]
// Shingles, each course lapped over the one below.
let slopeLong = 0.45 + Math.hypot(half, ridge - eave)
let shingles = sides |> List.concatMap((s) => List.range(24.0) |> List.map((k) =>
  let at = (t: float, up: float): Vec3.t => let x = t * half / Math.hypot(half, ridge - eave) in v(s * x, roofY(x) + up, mid) in
  let t = k * slopeLong / 24.0 in
  Parks.beam(at(t, 0.08), at(t + slopeLong / 24.0 + 0.04, 0.13), long + 0.9, 0.035)))
let roofDeck = sides |> List.map((s) => Parks.beam(v(0.0, ridge, mid), v(s * (half + 0.3), roofY(half + 0.3), mid), long + 0.8, 0.12))
let barges = sides |> List.concatMap((s) => [front - 0.44, back + 0.44] |> List.map((z) => Parks.beam(v(0.0, ridge - 0.02, z), v(s * (half + 0.34), roofY(half + 0.34) - 0.02, z), 0.05, 0.26)))
let corners = List.append(
  sides |> List.concatMap((s) => [front - 0.02, back + 0.02] |> List.map((z) => box(s * half, floorAt, z, 0.18, eave - floorAt, 0.22))),
  sides |> List.concatMap((sx) => sides |> List.map((sz) => box(sx * tower.w / 2.0, 0.0, tower.z + sz * tower.w / 2.0, 0.18, tower.top, 0.18))))
let skirt = List.append(sides |> List.map((s) => box(s * (half + 0.01), floorAt - 0.02, mid, 0.06, 0.2, long + 0.28)),
  [front - 0.12, back + 0.12] |> List.map((z) => box(0.0, floorAt - 0.02, z, 2.0 * half + 0.08, 0.2, 0.04)))
let bands = [box(0.0, tower.belfry - 0.12, tower.z, tower.w + 0.16, 0.16, tower.w + 0.16),
  box(0.0, tower.top - 0.02, tower.z, tower.w + 0.3, 0.14, tower.w + 0.3), box(0.0, tower.top + 0.12, tower.z, tower.w + 0.5, 0.1, tower.w + 0.5)]
// The belfry: a dark room behind louvres.
let louvres = Rounds.around(4.0) |> List.concatMap((a) => List.range(9.0) |> List.map((k) =>
  { Rounds.set(a, tower.w / 2.0 - 0.02, box(0.0, tower.belfry + 0.16 + 0.17 * k, 0.0, 1.5, 0.025, 0.2)) |> Kit.shift(0.0, 0.0, tower.z) with tilt: 0.6 }))
let belfry = Rounds.around(4.0) |> List.concatMap((a) => sides |> List.map((s) =>
  Rounds.set(a, tower.w / 2.0 - 0.1, box(s * 1.07, tower.belfry, 0.0, 0.62, tower.top - tower.belfry, 0.18)) |> Kit.shift(0.0, 0.0, tower.z)))
let dark = box(0.0, tower.belfry, tower.z, tower.w - 0.5, tower.top - tower.belfry, tower.w - 0.5)
// The foundation, open to the sky once it's over: a ring of stone and the joists across it.
let footing = List.append(sides |> List.map((s) => box(s * (half - 0.2), 0.0, mid, 0.4, floorAt - 0.02, long)),
  [front + 0.2, back - 0.2] |> List.map((z) => box(0.0, 0.0, z, 2.0 * half - 0.8, floorAt - 0.02, 0.4)))
let joists = List.range(9.0) |> List.map((k) => box(0.0, floorAt - 0.3, front + 1.4 + 1.4 * k, 2.0 * half - 0.8, 0.22, 0.09))
// The ground it brought with it.
let clods = List.range(46.0) |> List.map((k) =>
  let (t, w) = (4.0 * noise(3.0 * k) , 0.2 + 0.4 * noise(7.0 * k + 1.0)) in
  let along = 2.0 * noise(5.0 * k + 2.0) - 1.0 in
  let (x, z) = if t < 1.6 then (half - 0.2, along * long / 2.0) else if t < 3.2 then (0.2 - half, along * long / 2.0) else (along * half, if t < 3.6 then back - 0.2 else front + 0.2) in
  { box(x, -0.24 * w, z, w, 0.6 * w, 1.2 * w) with yaw: 6.0 * noise(k + 0.5) })
let roots = List.range(16.0) |> List.map((k) =>
  let (x, z) = (if Math.mod(k, 2.0) == 0.0 then half - 0.2 else 0.2 - half, front + 0.6 + 0.85 * k) in
  Kit.bar(0.03 + 0.03 * noise(k), v(x, 0.1, z), v(x + 0.7 * (noise(k + 4.0) - 0.5), -0.5 - 0.7 * noise(k + 8.0), z + 0.7 * (noise(k + 6.0) - 0.5))))

// The front door, its steps and mat, and the lamp over it.
let door = { half: 0.62, h: 2.2 }
let doorway = Kit.doorframe(door.half, floorAt + door.h, face - 0.01, 0.10)
let leaves = sides |> List.map((s) => box(s * door.half / 2.0, floorAt, face - 0.01, door.half - 0.02, door.h, 0.05))
let panels = leaves |> List.concatMap((b) => [(0.16, 0.7), (1.0, 1.0)] |> List.map((e) => let (y, h) = e in box(b.x, floorAt + y, face - 0.045, 0.36, h, 0.03)))
let stoop = List.range(4.0) |> List.map((k) => box(0.0, 0.0, face - 1.1 + 0.28 * k, 2.0, floorAt * (k + 1.0) / 4.0, 0.28))
  |> List.append([box(0.0, 0.0, face - 0.03, 2.0, floorAt, 0.3)])
let stoopRails = sides |> List.map((s) => Kit.railing(v(s * 0.92, floorAt / 4.0, face - 1.15), v(s * 0.92, floorAt, face - 0.1)))
let porch = v(0.0, floorAt + door.h + 0.42, face - 0.24)

// Windows: a pointed arch filling a box one across, its flat back and front along z.
let archEdge = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.14), (0.44, 0.26), (0.30, 0.38), (0.0, 0.5), (-0.30, 0.38), (-0.44, 0.26), (-0.5, 0.14)]
let arch: Scene.t = Cars.loft([-0.5, 0.5] |> List.map((z) => archEdge |> List.map((e) => let (x, y) = e in v(x, y, z))))
let windowZ = [-4.8, -1.6, 1.6, 4.8]
let sill = floorAt + 1.15
let pane = { w: 0.95, h: 2.5 }
// One through each side wall, `thick` through and `more` bigger all round; and one over the front door.
let windowsOf = (more: float, thick: float): List<Parks.Turned> => sides |> List.concatMap((s) => windowZ |> List.map((z) =>
  Parks.turned(s * (half + inner) / 2.0, z, sill - more, sill + pane.h + more, pane.w + 2.0 * more, thick, Math.pi / 2.0)))
let towerPane = (more: float, thick: float): Parks.Turned => box(0.0, 4.2 - more, face, 0.7 + 2.0 * more, 1.9 + 2.0 * more, thick)
// Their leads.
let leads = [towerPane(0.0, 0.18), ..windowsOf(0.0, 0.34)] |> List.concatMap((b) => List.append([{ b with w: 0.035 }],
  [0.22, 0.42, 0.62] |> List.map((t) => { b with y: b.y + (t - 0.5) * b.h, h: 0.03 })))

// ---- Inside -------------------------------------------------------------------------------------------

// A length of the ceiling's section, from `z0` to `z1`, `off` in from it and `h` thick.
let vault = (off: float, h: float, z: float, d: float): List<Parks.Turned> => List.append([box(0.0, ceiling.y - off, z, 2.0 * ceiling.half + 0.1, h, d)],
  sides |> List.map((s) => Parks.beam(v(s * ceiling.half, ceiling.y - off + h / 2.0, z), v(s * inner, ceiling.low - off + h / 2.0, z), d, h)))
let ceilingBoards = vault(0.0, 0.08, mid, long)
let ribs = List.range(6.0) |> List.concatMap((k) => vault(0.10, 0.10, front + 1.0 + 2.4 * k, 0.16))
let plastered = List.append(sides |> List.map((s) => box(s * (inner - 0.02), floorAt, mid, 0.04, ceiling.low - floorAt, long - 0.2)),
  List.append([front + 0.12, back - 0.12] |> List.map((z) => box(0.0, floorAt, z, 2.0 * inner, ceiling.low - floorAt, 0.04)),
    // Over them, narrowing with the ceiling, round the vent.
    List.range(14.0) |> List.concatMap((k) =>
      let h = (ceiling.y - ceiling.low) / 14.0 in
      let y = ceiling.low + k * h in
      let x = inner - (inner - ceiling.half) * k / 14.0 in
      [box(0.0, y, front + 0.12, 2.0 * x, h, 0.04), ..sides |> List.map((s) => box(s * (x + vent.half) / 2.0, y, back - 0.12, x - vent.half, h, 0.04))])))
let wainscot = sides |> List.map((s) => box(s * (inner - 0.05), floorAt, mid, 0.05, 0.95, long - 0.2))
let floorBoards = [box(0.0, floorAt - 0.08, mid, 2.0 * inner, 0.08, long)]
let aisle = [box(0.0, floorAt, -0.6, 1.1, 0.015, long - 3.6)]
// A pew `w` long on the floor, facing north, about (0, 0).
let pew = (w: float): List<Parks.Turned> => List.append([box(0.0, 0.42, 0.0, w, 0.05, 0.42), { box(0.0, 0.44, -0.24, w, 0.56, 0.04) with tilt: -0.14 }, box(0.0, 0.96, -0.30, w, 0.05, 0.08), box(0.0, 0.70, -0.34, w, 0.03, 0.10)],
  sides |> List.map((s) => box(s * w / 2.0, 0.0, -0.06, 0.06, 0.92, 0.56)))
let pewW = 2.7
let pews = List.range(7.0) |> List.concatMap((k) => sides |> List.concatMap((s) => pew(pewW) |> List.map((b) => Kit.shift(s * 2.1, floorAt, front + 2.0 + 1.15 * k, b))))
// The altar on its step, under a cross; and the hymn board.
let altarZ = back - 1.3
let step = box(0.0, floorAt, back - 1.2, 2.0 * inner - 0.2, 0.18, 2.2)
let altar = { y: floorAt + 0.18, h: 0.95 }
let altarParts = [box(0.0, altar.y, altarZ, 1.8, altar.h - 0.06, 0.7), box(0.0, altar.y + altar.h - 0.06, altarZ, 2.0, 0.06, 0.8)]
let cloth = [box(0.0, altar.y + altar.h, altarZ, 0.8, 0.008, 0.82), box(0.0, altar.y + 0.45, altarZ - 0.405, 0.8, altar.h - 0.45, 0.01)]
let cross = [box(0.0, altar.y + 1.35, back - 0.2, 0.12, 1.7, 0.08), box(0.0, altar.y + 2.4, back - 0.2, 0.95, 0.12, 0.08)]
let candles = [-0.8, -0.62, 0.62, 0.8] |> List.indexedMap((k, x) => (x, 0.20 + 0.16 * noise(k + 3.0)))
let waxAt = altar.y + altar.h + 0.06
let wax = candles |> List.map((e) => let (x, h) = e in box(x, waxAt, altarZ, 0.05, h, 0.05))
let sticks = candles |> List.map((e) => let (x, _) = e in box(x, waxAt - 0.06, altarZ, 0.12, 0.06, 0.12))
let flames = candles |> List.map((e) => let (x, h) = e in box(x, waxAt + h + 0.01, altarZ, 0.032, 0.11, 0.032))
// Lamps down the middle, on chains.
let lampZ = [-4.4, -0.6, 3.0]
let hang = 1.75
let chains = lampZ |> List.concatMap((z) => List.range(12.0) |> List.map((k) => { box(0.0, ceiling.y - 0.13 * (k + 1.0), z, 0.045, 0.12, 0.014) with yaw: Math.pi / 2.0 * Math.mod(k, 2.0) }))
let roses = lampZ |> List.concatMap((z) => [box(0.0, ceiling.y - 0.05, z, 0.24, 0.05, 0.24), box(0.0, ceiling.y - hang + 0.12, z, 0.16, 0.08, 0.16)])
let globes = lampZ |> List.map((z) => box(0.0, ceiling.y - hang - 0.20, z, 0.34, 0.34, 0.34))

let churchScene: Scene.t = Scene.group([
  Kit.clad(Finishes.clapboard, white, List.append(straight, towerWalls)),
  Scene.group(gables |> List.map((g) => Kit.covered(g, Finishes.clapboard.texture, Finishes.clapboard.tile, white, Kit.once))),
  Kit.painted(trim, List.flatten([barges, corners, skirt, bands, belfry, doorway])),
  Kit.painted(c(0.52, 0.52, 0.50), louvres),
  Kit.painted(c(0.02, 0.02, 0.025), [dark]),
  Kit.clad(Finishes.roofing, c(0.16, 0.16, 0.18), shingles),
  Kit.painted(c(0.30, 0.27, 0.22), roofDeck),
  Kit.clad(Finishes.splitface, c(0.40, 0.39, 0.37), List.append(footing, stoop)),
  Kit.steel(c(0.34, 0.25, 0.16), joists),
  Rounds.balls(c(0.20, 0.14, 0.09), clods),
  Kit.painted(c(0.09, 0.06, 0.035), roots),
  Kit.painted(c(0.30, 0.05, 0.045), leaves), Kit.painted(c(0.36, 0.07, 0.06), panels),
  Kit.steel(grey(0.10), stoopRails |> List.concatMap((r) => r.bars)),
  Kit.clad(Finishes.turf, c(0.30, 0.17, 0.07), [box(0.0, floorAt, face - 0.36, 0.9, 0.02, 0.5)]),
  Kit.painted(brass, List.append([box(0.0, Vec3.y(porch) + 0.12, face - 0.12, 0.05, 0.05, 0.28), box(-0.06, floorAt + 1.05, face - 0.08, 0.05, 0.05, 0.05), box(0.06, floorAt + 1.05, face - 0.08, 0.05, 0.05, 0.05)], roses)),
  Kit.glowing(c(1.0, 0.80, 0.48), [box(0.0, Vec3.y(porch) - 0.14, Vec3.z(porch), 0.16, 0.26, 0.16)]),
  // The windows, their glass lit from inside.
  arch |> Scene.lit(trim) |> Scene.instanced([towerPane(0.12, 0.10), ..windowsOf(0.12, 0.26)] |> List.map(Parks.instanceOf)),
  arch |> Scene.emissive(c(0.62, 0.38, 0.13)) |> Scene.instanced([towerPane(0.0, 0.14), ..windowsOf(0.0, 0.30)] |> List.map(Parks.instanceOf)),
  Kit.painted(grey(0.05), leads),
  // Inside.
  Kit.clad(Finishes.clapboard, c(0.66, 0.63, 0.54), ceilingBoards),
  Kit.clad(Finishes.stucco, plaster, plastered),
  Kit.steel(oak, List.flatten([ribs, wainscot, pews, [step], altarParts])),
  Kit.steel(c(0.30, 0.18, 0.09), floorBoards),
  Kit.clad(Finishes.turf, c(0.40, 0.04, 0.05), aisle),
  Kit.painted(c(0.72, 0.70, 0.62), cloth),
  Kit.painted(brass, List.append(cross, sticks)),
  Kit.painted(c(0.80, 0.76, 0.64), wax),
  Rounds.ball |> Scene.emissive(c(1.0, 0.74, 0.30)) |> Scene.instanced(flames |> List.map(Parks.instanceOf)),
  Kit.painted(grey(0.14), chains),
  Rounds.ball |> Scene.emissive(c(1.0, 0.86, 0.60)) |> Scene.instanced(globes |> List.map(Parks.instanceOf)),
  Kit.picture(Asset.texture("church-hymns.png"), 2.9, floorAt + 2.2, back - 0.15, 0.62, 0.82),
])

// ---- What's the right way up -----------------------------------------------------------------------------

// Steps up to the vent, knocked together out of planks.
let ventZ = back + 0.1
let deckZ = ventZ + 1.3
let run = 3.4
// They go on down into the ground, which falls away here.
let below = 0.6
let climb = Kit.stairs(v(0.0, 0.0 - below, deckZ + run * (1.0 + below / level)), v(0.0, level, deckZ), 1.2, 15.0)
let deck = box(0.0, level - 0.08, (ventZ + deckZ) / 2.0 - 0.05, 1.3, 0.08, deckZ - ventZ + 0.1)
let deckRails = sides |> List.map((s) => Kit.railing(v(s * 0.6, level, ventZ + 0.35), v(s * 0.6, level, deckZ)))
let props = sides |> List.concatMap((s) => [ventZ + 0.5, deckZ, deckZ + 0.5 * run] |> List.map((z) =>
  let top = if z > deckZ then level * (1.0 - (z - deckZ) / run) else level in box(s * 0.56, -0.9, z, 0.09, 0.9 + top - 0.1, 0.09)))
// A pew, facing the altar: a hymn book open on it.
let waiting = { z: 2.1, w: 1.5 }
let ownPew = pew(waiting.w) |> List.map((b) => Kit.shift(0.0, level, waiting.z, b))
let book = sides |> List.map((s) => box(-0.35 + s * 0.075, level + 0.475, waiting.z, 0.145, 0.018, 0.21))
// Earth heaped along the ridge and where the steeple goes in.
let heaps = List.append(List.range(9.0) |> List.map((k) => let w = 2.6 + 1.2 * noise(2.0 * k + 1.0) in { box(0.3 * (noise(k) - 0.5), -0.75, front + 0.2 + 1.75 * k, w, 1.05 + 0.2 * noise(k + 5.0), 3.2) with yaw: 0.5 * (noise(k + 2.0) - 0.5) }),
  Rounds.around(9.0) |> List.map((a) => let w = 1.9 + 0.8 * noise(3.0 * a) in Rounds.set(a, 1.5, box(0.0, -0.75, 0.0, w, 0.95 + 0.25 * noise(a), 1.9)) |> Kit.shift(0.0, 0.0, tower.z)))
// Flagstones up to where the door was.
let flags = List.range(9.0) |> List.map((k) => { box(0.12 * (noise(k) - 0.5), -0.75, face - 1.5 - 0.68 * k, 0.95 + 0.2 * noise(k + 3.0), 0.71, 0.56) with yaw: 0.16 * (noise(k + 6.0) - 0.5) })
let board = { x: 2.6, z: -15.2, y: 1.0, w: 1.9, h: 1.04 }
// Headstones in rows, all facing the path's end; and the odd one, its point in the ground.
let stones = [(-7.6, -12.6), (-5.7, -12.4), (-4.2, -12.7), (-7.4, -9.6), (-5.7, -9.4), (6.0, -12.5), (7.7, -12.3), (7.5, -9.5), (-7.5, -6.5), (7.6, -6.4)]
let odd = (5.8, -9.4)
let stoneAt = (k: float): Parks.Turned => let (x, z) = List.nth(k, stones) |> Option.defaultValue(odd) in
  { box(x, -0.55, z, 0.62 + 0.14 * noise(k), 1.4 + 0.3 * noise(k + 2.0), 0.13) with yaw: 0.16 * (noise(k + 5.0) - 0.5), tilt: 0.12 * (noise(k + 9.0) - 0.5) }
let standing = List.range(List.length(stones)) |> List.map(stoneAt)
let oddOne = let (x, z) = odd in box(x, -0.32, z, 0.70, 1.55, 0.13)
let carved = (b: Parks.Turned, seed: float): List<Parks.Turned> => List.range(3.0) |> List.concatMap((line) =>
  Kit.letters(41.0 * seed + 9.0 * line, if line == 0.0 then 5.0 else 4.0, if line == 0.0 then 0.075 else 0.055, 0.012)
    |> List.map((t) =>
      let (y, z) = (t.y + 0.5 * b.h - 0.34 - 0.15 * line, 0.5 * b.d + 0.002) in
      { t with y: y * Math.cos(b.tilt) - z * Math.sin(b.tilt), z: z * Math.cos(b.tilt) + y * Math.sin(b.tilt), tilt: b.tilt } |> Rounds.set(b.yaw, 0.0) |> Kit.shift(b.x, b.y, b.z)))
let oddCarved = carved(oddOne, 23.0) |> List.map((t) => { t with x: 2.0 * oddOne.x - t.x, y: 2.0 * oddOne.y - t.y })
let flowers = List.range(9.0) |> List.map((k) => let a = 0.7 * k in box(oddOne.x + 0.14 * Math.sin(a), -0.20 + 0.05 * noise(k), oddOne.z + 0.30 + 0.08 * Math.cos(a), 0.11, 0.14, 0.11))
let groundScene: Scene.t = Scene.group([
  Kit.steel(c(0.44, 0.34, 0.22), List.flatten([climb.treads, climb.stringers, [deck], props, climb.rails |> List.concatMap((r) => r.bars), deckRails |> List.concatMap((r) => r.bars)])),
  Kit.steel(oak, ownPew),
  Kit.painted(c(0.74, 0.71, 0.62), book),
  Kit.covered(Rounds.ball, Finishes.turf.texture, 1.4, c(0.30, 0.21, 0.13), heaps),
  Kit.clad(Finishes.paving, c(0.42, 0.41, 0.38), flags),
  arch |> Scene.litWorldTexture(Kit.paintTexture, 1.7) |> Scene.instanced(standing |> List.map((b) => Parks.instanceOf(b) |> Instance.tint(c(0.42, 0.42, 0.40)))),
  arch |> Scene.litWorldTexture(Kit.paintTexture, 1.7) |> Scene.instanced([Instance.at(v(oddOne.x, oddOne.y, oddOne.z)) |> Instance.scaleXYZ(oddOne.w, oddOne.h, oddOne.d) |> Instance.rotateZ(180deg) |> Instance.tint(c(0.42, 0.42, 0.40))]),
  Kit.painted(grey(0.07), List.append(standing |> List.indexedMap((k, b) => carved(b, k)) |> List.flatten, oddCarved)),
  Rounds.balls(c(0.60, 0.50, 0.12), flowers),
  // The signboard, lit.
  Kit.painted(trim, List.append(sides |> List.map((s) => box(board.x + s * (board.w / 2.0 + 0.06), -0.7, board.z, 0.12, 0.7 + board.y + board.h + 0.2, 0.12)),
    [box(board.x, board.y - 0.10, board.z, board.w, 0.10, 0.14), box(board.x, board.y + board.h, board.z, board.w, 0.12, 0.14)])),
  Kit.painted(grey(0.05), [box(board.x, board.y, board.z, board.w, board.h, 0.08)]),
  Kit.picture(Asset.texture("church-sign.png"), board.x, board.y + board.h / 2.0, board.z - 0.045, board.w, board.h),
])

// ---- The site ------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([over(churchScene), groundScene]))
let lampSolids = lampZ |> List.map((z) => box(0.0, ceiling.y - hang - 0.2, z, 0.2, hang + 0.2, 0.2))
let shellSolids = List.flatten([walls, towerWalls, [box(0.0, tower.belfry, tower.z, tower.w, tower.top - tower.belfry + 0.3, tower.w)], ceilingBoards, floorBoards])
// All but the roof.
let indoors: List<Parks.Turned> = List.flatten([
  List.append(shellSolids, lampSolids) |> List.map(turnOver),
  [climb.ramp, deck, box(0.0, level, waiting.z - 0.05, waiting.w + 0.06, 0.95, 0.56), box(board.x, -0.7, board.z, board.w + 0.24, 2.9, 0.14)],
  climb.rails |> List.map((r) => r.solid), deckRails |> List.map((r) => r.solid), props, [oddOne, ..standing]])
let solids: List<Parks.Turned> = List.append(roofDeck |> List.map(turnOver), indoors)
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: level + hang + 0.3, z: -0.6, r: 1.0, g: 0.80, b: 0.52, intensity: 1.3, range: 11.0 },
  { x: 0.0, y: height - waxAt - 0.7, z: altarZ - 0.5, r: 1.0, g: 0.62, b: 0.28, intensity: 0.8, range: 5.0 },
  { x: board.x - 0.6, y: 2.3, z: board.z - 1.2, r: 0.95, g: 0.92, b: 0.80, intensity: 0.8, range: 9.0 },
  { x: 0.0, y: height - Vec3.y(porch) - 0.4, z: Vec3.z(porch) - 0.9, r: 1.0, g: 0.78, b: 0.48, intensity: 1.6, range: 13.0 },
]
let kind: Kit.Kind = { size: churchSize, still: still, marks: Scene.group([]), moving: (_) => Scene.group([]), solids: solids, lights: lights, live: Kit.steady, view: (-1.2, -16.6, 0.12, 0.24) }
let kinds: List<(string, Kit.Kind)> = [("church", kind)]
