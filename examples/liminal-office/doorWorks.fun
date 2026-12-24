// A works that makes front doors: they glide by on chains either side of the
// aisle, bare on their way into the paint and red on their way out. The end
// wall is where they are tried, three storeys of them.
//
// One site (kit.fun): the building is one model, each row of doors another.
// doorWorks.mjs makes its sign.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 48.0, d: 62.0 }
let apron = Kit.apron
let yard = Kit.graded(size, IslandLayout.sinkOf.doors)
let red = v(0.46, 0.06, 0.05)
let bare = v(0.62, 0.46, 0.28)
let cream = v(0.66, 0.63, 0.54)

// ---- The building -----------------------------------------------------------------------------

// Inside its walls, to the foot of its saw-toothed roof.
let hall = { x: 20.0, z0: -16.0, z1: 28.0, h: 8.5 }
let thick = 0.4
let door = { x: 2.3, h: 4.2 }
let mid = (hall.z0 + hall.z1) / 2.0
let deep = hall.z1 - hall.z0
let outer = Kit.shell(door.x, door.h, hall.x, hall.z0, hall.z1, thick, hall.h)
// Each tooth is glazed to the south and slopes away north.
let teeth = 5.0
let tooth = { long: deep / teeth, rise: 3.0 }
let toothAt = List.range(teeth) |> List.map((k) => hall.z0 + tooth.long * k)
let slopes = toothAt |> List.map((z) => Parks.beam(v(0.0, hall.h + tooth.rise, z - 0.25), v(0.0, hall.h + 0.05, z + tooth.long), 2.0 * (hall.x + thick) + 0.4, 0.2))
// The triangle that closes a tooth's end: a box's, cut from its top south edge.
let wedge: Scene.t = Cars.loft([-0.5, 0.5] |> List.map((x) => [v(x, 0.5, -0.5), v(x, -0.5, 0.5), v(x, -0.5, -0.5)]))
let ends = toothAt |> List.concatMap((z) => sides |> List.map((s) => Kit.box(s * (hall.x + thick / 2.0), hall.h, z + tooth.long / 2.0, thick, tooth.rise, tooth.long)))
let panes = toothAt |> List.concatMap((z) => List.range(10.0) |> List.map((k) => (noise(17.0 * k + z) > 0.16, Kit.box(4.0 * (k - 4.5), hall.h + 0.35, z, 3.94, tooth.rise - 0.6, 0.06))))
let bars = toothAt |> List.concatMap((z) => List.append([Kit.box(0.0, hall.h + 0.05, z, 2.0 * hall.x, 0.3, 0.16), Kit.box(0.0, hall.h + 1.5, z, 2.0 * hall.x, 0.07, 0.12), Kit.box(0.0, hall.h + tooth.rise - 0.28, z, 2.0 * hall.x, 0.2, 0.16)],
  List.range(21.0) |> List.map((k) => Kit.box(2.0 * (k - 10.0), hall.h + 0.3, z, 0.08, tooth.rise - 0.5, 0.12))))
// What carries it: columns down each side, a beam across at every valley.
let columns = toothAt |> List.drop(1.0) |> List.concatMap((z) => sides |> List.map((s) => Kit.box(s * 10.6, 0.0, z, 0.34, hall.h, 0.34)))
let beams = toothAt |> List.drop(1.0) |> List.concatMap((z) => [Kit.box(0.0, hall.h - 0.55, z, 2.0 * hall.x, 0.09, 0.32), Kit.box(0.0, hall.h - 0.10, z, 2.0 * hall.x, 0.09, 0.32),
  ..List.range(20.0) |> List.map((k) => let (a, b) = if Math.mod(k, 2.0) == 0.0 then (-0.5, 0.0) else (0.0, -0.5) in
    Kit.bar(0.07, v(2.0 * (k - 10.0), hall.h + a, z), v(2.0 * (k - 9.0), hall.h + b, z)))])
let stackAt = { x: 22.5, z: 18.0, r: 1.15, h: 25.0 }
let chimney: Scene.t = Rounds.turned(16.0, [(0.5, -0.5), (0.40, 0.42), (0.45, 0.43), (0.45, 0.46), (0.39, 0.47), (0.39, 0.5)])
// Its front: brick piers, windows between them, and a lamp over each window.
let frontZ = hall.z0 - thick
let piers = sides |> List.concatMap((s) => [4.6, 9.8, 15.0, 20.1] |> List.map((x) => Kit.box(s * x, 0.0, frontZ - 0.12, 0.7, hall.h - 0.16, 0.26)))
let windows = sides |> List.concatMap((s) => [7.2, 12.4, 17.6] |> List.map((x) => { x: s * x, on: noise(x + 7.0 * s) > 0.45 }))
let glazed = (on: bool): List<Parks.Turned> => windows |> List.filter((w) => w.on == on) |> List.map((w) => Kit.box(w.x, 1.6, frontZ - 0.02, 3.0, 2.9, 0.06))
let frontScene: Scene.t = Scene.group([
  Kit.clad(Finishes.splitface, c(0.38, 0.21, 0.17), piers),
  Kit.glowing(c(0.62, 0.66, 0.44), glazed(true)), Kit.painted(c(0.07, 0.08, 0.10), glazed(false)),
  Kit.painted(c(0.13, 0.16, 0.15), windows |> List.concatMap((w) => List.append(
    [1.56, 2.54, 3.52, 4.46] |> List.map((y) => Kit.box(w.x, y, frontZ - 0.05, 3.1, 0.07, 0.10)), [-1.5, -0.75, 0.0, 0.75, 1.5] |> List.map((x) => Kit.box(w.x + x, 1.6, frontZ - 0.05, 0.06, 2.9, 0.10))))),
  Kit.concrete(grey(0.50), windows |> List.map((w) => Kit.box(w.x, 1.40, frontZ - 0.08, 3.3, 0.16, 0.24))),
  Kit.painted(grey(0.08), List.append(windows |> List.map((w) => Kit.box(w.x, 5.62, frontZ - 0.35, 0.05, 0.05, 0.7)), sides |> List.map((s) => Kit.box(s * 2.4, 7.9, frontZ - 0.5, 0.05, 0.05, 1.0)))),
  Kit.covered(Rounds.turned(12.0, [(0.5, -0.5), (0.42, -0.1), (0.12, 0.5)]), Kit.paintTexture, 3.0, c(0.20, 0.30, 0.26),
    List.append(windows |> List.map((w) => Kit.box(w.x, 5.5, frontZ - 0.7, 0.55, 0.3, 0.55)), sides |> List.map((s) => Kit.box(s * 2.4, 7.8, frontZ - 1.0, 0.55, 0.3, 0.55)))),
  Kit.glowing(c(1.0, 0.88, 0.62), List.append(windows |> List.filter((w) => w.on) |> List.map((w) => Kit.box(w.x, 5.34, frontZ - 0.7, 0.24, 0.04, 0.24)), sides |> List.map((s) => Kit.box(s * 2.4, 7.64, frontZ - 1.0, 0.24, 0.04, 0.24)))),
])
let dado = sides |> List.map((s) => Kit.box(s * (hall.x - 0.02), 0.0, mid, 0.04, 1.5, deep))
let buildingScene: Scene.t = Scene.group([
  frontScene,
  Kit.clad(Finishes.splitface, c(0.42, 0.24, 0.19), outer),
  Kit.covered(wedge, Finishes.splitface.texture, Finishes.splitface.tile, c(0.42, 0.24, 0.19), ends),
  Kit.clad(Finishes.roofing, grey(0.26), slopes),
  Kit.glowing(c(0.74, 0.80, 0.56), Kit.flagged(true, panes)), Kit.painted(c(0.10, 0.12, 0.13), Kit.flagged(false, panes)),
  Kit.painted(c(0.16, 0.20, 0.18), List.flatten([bars, columns, beams])),
  // The coping, and a painted dado inside.
  Kit.painted(c(0.52, 0.48, 0.42), [Kit.box(0.0, hall.h - 0.16, hall.z0 - thick, 2.0 * (hall.x + thick) + 0.3, 0.24, 0.3), ..sides |> List.map((s) => Kit.box(s * (door.x + 0.13), 0.0, hall.z0 - 0.2, 0.3, door.h, 0.56))]),
  Kit.painted(c(0.52, 0.48, 0.42), [Kit.box(0.0, door.h - 0.05, hall.z0 - 0.2, 2.0 * door.x + 0.56, 0.32, 0.56)]),
  Kit.painted(c(0.20, 0.30, 0.26), List.append(dado, sides |> List.concatMap((s) => [Kit.box(s * (hall.x + door.x + 0.28) / 2.0, 0.0, hall.z0 + 0.02, hall.x - door.x - 0.28, 1.5, 0.04)]))),
  // The shutter, rolled up inside.
  Rounds.drums(grey(0.42), [Kit.bar(0.6, v(0.0 - door.x - 0.3, door.h + 0.5, hall.z0 + 0.4), v(door.x + 0.3, door.h + 0.5, hall.z0 + 0.4))]),
  Kit.covered(chimney, Finishes.splitface.texture, Finishes.splitface.tile, c(0.40, 0.22, 0.17), [Kit.box(stackAt.x, 0.0, stackAt.z, 2.0 * stackAt.r, stackAt.h, 2.0 * stackAt.r)]),
  Kit.picture(Asset.texture("doors-sign.png"), 0.0, 6.5, hall.z0 - thick - 0.13, 8.8, 2.2),
  Kit.painted(grey(0.10), [Kit.box(0.0, 5.3, hall.z0 - thick - 0.06, 9.1, 2.4, 0.12)]),
])

// ---- A door -------------------------------------------------------------------------------------

let leaf = { w: 0.94, h: 2.06 }
// One facing south at (0, 0), its foot at `y`: a slab, four panels, a rail of
// little lights, a letterplate and a knob, on both faces if it `hangs`.
let leafAt = (y: float, hangs: bool): List<(Parks.Turned, float)> =>
  let faces = if hangs then sides else [-1.0] in
  let on = (x: float, up: float, w: float, h: float, out: float, tone: float) => faces |> List.map((s) => (Kit.box(x, y + up, s * (0.025 + out / 2.0), w, h, out), tone)) in
  List.flatten([
    [(Kit.box(0.0, y, 0.0, leaf.w, leaf.h, 0.05), 1.0)],
    sides |> List.concatMap((s) => List.append(on(0.21 * s, 0.16, 0.30, 0.62, 0.012, 0.80), on(0.21 * s, 1.02, 0.30, 0.56, 0.012, 0.80))),
    [-0.27, -0.09, 0.09, 0.27] |> List.concatMap((x) => on(x, 1.70, 0.14, 0.20, 0.008, 0.12)),
    on(0.0, 0.86, 0.26, 0.06, 0.014, 1.9), on(0.40, 0.95, 0.06, 0.06, 0.06, 1.9)])
// Its parts' shades of its paint; past 1.5 they are brass.
let toned = (paint: Vec3.t, k: float): Color.t => if k > 1.5 then c(0.55, 0.45, 0.22) else c(k * Vec3.x(paint), k * Vec3.y(paint), k * Vec3.z(paint))

// Their grain repeats a `pitch` on, so that a door takes over from the next unseen.
let leavesOf = (paint: Vec3.t, parts: List<(Parks.Turned, float)>): Scene.t => Scene.cube() |> Scene.litWorldTexture(Finishes.stucco.texture, pitch)
  |> Scene.instanced(parts |> List.map((e) => let (b, tone) = e in Parks.instanceOf(b) |> Instance.tint(toned(paint, tone))))

// ---- The lines ------------------------------------------------------------------------------------

// Doors `pitch` apart hang along each line, their feet just off the floor. A
// line steps back a pitch once it has gone one: its ends are out of sight, in
// the booths. Bare ones come south on the inner lines and leave the paint red;
// the outer lines take white ones back.
let pitch = 1.5
let speed = 0.3
let inner = 3.7
let outside = 6.4
let track = 3.3
let foot = 0.08
let booths = { south: { z0: -12.6, z1: -9.4 }, paint: { z0: 4.0, z1: 7.2 }, north: { z0: 20.4, z1: 23.6 } }
let hung = List.append(leafAt(foot, true), [-0.3, 0.3] |> List.map((x) => (Kit.box(x, foot + leaf.h, 0.0, 0.025, track - foot - leaf.h, 0.025), 0.3)))
  |> List.map((e) => let (b, tone) = e in (Rounds.set(Math.pi / 2.0, 0.0, b), tone))
let rowOf = (paint: Vec3.t, n: float): Model.t => Model.fromScene(leavesOf(paint, List.range(n) |> List.concatMap((k) =>
  hung |> List.map((e) => let (b, tone) = e in (Kit.shift(0.0, 0.0, 0.0 - pitch * k, b), tone)))))
// How many each has, and where the first of them, the furthest north, sets out.
let lines = { bare: 10.0, red: 10.0, white: 21.0 }
let starts = { bare: 21.1, red: 4.6, white: 19.6 }
let bareRow = rowOf(bare, lines.bare)
let redRow = rowOf(red, lines.red)
let whiteRow = rowOf(cream, lines.white)
let moving = (tts: float): Scene.t =>
  let gone = Math.mod(speed * tts, pitch) in
  Scene.group(sides |> List.concatMap((s) => [
    Scene.modelOf(bareRow) |> Scene.translate(v(s * inner, 0.0, starts.bare - gone)),
    Scene.modelOf(redRow) |> Scene.translate(v(s * inner, 0.0, starts.red - gone)),
    Scene.modelOf(whiteRow) |> Scene.translate(v(s * outside, 0.0, starts.white + gone))]))
// Over the track, so that the hangers' ends are hidden too.
let boothTop = track + 0.25
let boothOf = (x0: float, x1: float, b): List<Parks.Turned> => sides |> List.map((s) => Kit.box(s * (x0 + x1) / 2.0, 0.0, (b.z0 + b.z1) / 2.0, x1 - x0, boothTop, b.z1 - b.z0))
let cabinets = List.flatten([boothOf(3.0, 7.1, booths.south), boothOf(3.0, 4.4, booths.paint), boothOf(3.0, 7.1, booths.north)])
// The slots doors go through, hung with rubber, and the slits their hangers do.
let slotAt = (x: float, z: float): List<Parks.Turned> => sides |> List.concatMap((s) => [Kit.box(s * x, 0.0, z, 0.44, 2.4, 0.03), Kit.box(s * x, 2.4, z, 0.14, boothTop - 2.28, 0.14)])
let slots = List.flatten([
  [inner, outside] |> List.concatMap((x) => List.append(slotAt(x, booths.south.z1), slotAt(x, booths.north.z0))),
  slotAt(inner, booths.paint.z0), slotAt(inner, booths.paint.z1)])
let long = booths.north.z1 - booths.south.z0
let lineMid = (booths.north.z1 + booths.south.z0) / 2.0
// Hung from a bearer over each, under the roof's beams.
let bearer = hall.h - 0.71
let tracks = sides |> List.concatMap((s) => [inner, outside] |> List.concatMap((x) => [
  Kit.box(s * x, track, lineMid, 0.12, 0.16, long), Kit.box(s * x, bearer, mid, 0.14, 0.16, deep),
  ..List.range(9.0) |> List.map((k) => Kit.box(s * x, track + 0.16, booths.south.z0 + 2.0 + 4.0 * k, 0.05, bearer - track - 0.16, 0.05))]))
// Rails keep you off them, all but where the booths do.
let rails = { inner: 2.75, outer: 7.35 }
let guards = sides |> List.concatMap((s) => [rails.inner, rails.outer] |> List.map((x) => Kit.railing(v(s * x, 0.0, booths.south.z1 + 0.1), v(s * x, 0.0, booths.north.z0 - 0.1))))
let paintMid = (booths.paint.z0 + booths.paint.z1) / 2.0
let linesScene: Scene.t = Scene.group([
  Kit.steel(c(0.40, 0.46, 0.42), cabinets), Kit.painted(grey(0.05), slots),
  Kit.painted(c(0.18, 0.18, 0.17), cabinets |> List.concatMap((b) => [Kit.box(b.x, boothTop, b.z, b.w + 0.1, 0.10, b.d + 0.1), Kit.box(b.x, 0.0, b.z, b.w + 0.06, 0.16, b.d + 0.06)])),
  // The paint's: windows on red, and its flue.
  Kit.glowing(c(0.34, 0.045, 0.025), sides |> List.map((s) => Kit.box(s * 3.0, 1.45, paintMid, 0.03, 0.55, 2.0))),
  Kit.painted(grey(0.10), sides |> List.concatMap((s) => List.append([1.40, 1.98] |> List.map((y) => Kit.box(s * 2.99, y, paintMid, 0.07, 0.06, 2.12)), [-1.03, -0.34, 0.34, 1.03] |> List.map((z) => Kit.box(s * 2.99, 1.42, paintMid + z, 0.07, 0.6, 0.06))))),
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, grey(0.44), sides |> List.map((s) => Kit.bar(0.6, v(s * 4.05, boothTop, 5.6), v(s * 4.05, hall.h + 1.6, 5.6)))),
  Kit.painted(c(0.14, 0.15, 0.14), tracks),
  Kit.painted(c(0.72, 0.55, 0.10), guards |> List.concatMap((r) => r.bars)),
  Kit.painted(c(0.60, 0.48, 0.12), sides |> List.map((s) => Kit.box(s * 2.45, 0.0, mid, 0.10, apron + 0.026, deep - 1.0))),
])

// ---- The end wall -----------------------------------------------------------------------------------

// A house's front, but for the house: doors where nobody could stand. Two
// have been left with their light on.
let tried = List.range(3.0) |> List.concatMap((r) => List.range(5.0) |> List.map((k) => { x: 3.4 * (k - 2.0), y: 0.18 + 2.72 * r, on: (r == 0.0 && k == 2.0) || (r == 2.0 && k == 3.0) }))
let face = hall.z1 - 0.3
let endScene: Scene.t = Scene.group([
  Kit.clad(Finishes.clapboard, c(0.60, 0.58, 0.48), [Kit.box(0.0, 0.0, hall.z1 - 0.15, 17.6, hall.h - 0.1, 0.3)]),
  leavesOf(red, tried |> List.concatMap((t) => leafAt(t.y, false) |> List.map((e) => let (b, tone) = e in (Kit.shift(t.x, 0.0, face - 0.03, b), tone)))),
  Kit.painted(c(0.74, 0.72, 0.66), tried |> List.concatMap((t) => [
    Kit.box(t.x - 0.55, t.y, face - 0.05, 0.13, leaf.h + 0.03, 0.1), Kit.box(t.x + 0.55, t.y, face - 0.05, 0.13, leaf.h + 0.03, 0.1),
    Kit.box(t.x, t.y + leaf.h + 0.03, face - 0.07, 1.4, 0.15, 0.14), Kit.box(t.x, t.y - 0.08, face - 0.09, 1.3, 0.08, 0.2)])),
  Kit.painted(grey(0.07), tried |> List.map((t) => Kit.box(t.x - 0.82, t.y + 1.62, face - 0.07, 0.10, 0.30, 0.14))),
  Kit.painted(grey(0.24), tried |> List.filter((t) => not t.on) |> List.map((t) => Kit.box(t.x - 0.82, t.y + 1.66, face - 0.15, 0.13, 0.20, 0.10))),
  Kit.glowing(c(1.0, 0.76, 0.42), tried |> List.filter((t) => t.on) |> List.map((t) => Kit.box(t.x - 0.82, t.y + 1.66, face - 0.15, 0.13, 0.20, 0.10))),
  // A step and a mat, for the one you can reach.
  Kit.concrete(grey(0.55), [Kit.box(0.0, 0.0, face - 0.55, 1.9, 0.12, 1.0)]),
  Kit.painted(c(0.30, 0.20, 0.11), [Kit.box(0.0, 0.12, face - 0.62, 0.9, 0.02, 0.5)]),
])

// ---- Down the sides -------------------------------------------------------------------------------

// Doors stacked flat on pallets, `n` of them.
let stackOf = (x: float, z: float, n: float): Kit.Railing =>
  { solid: Kit.box(x, 0.0, z, 1.0, 0.15 + 0.055 * n, 2.1),
    bars: List.range(n) |> List.map((k) => Kit.box(x + 0.05 * (noise(9.0 * k + x) - 0.5), apron + 0.14 + 0.055 * k, z + 0.07 * (noise(7.0 * k + z) - 0.5), leaf.w, 0.05, leaf.h)) }
let stacks = sides |> List.concatMap((s) => List.range(7.0) |> List.concatMap((k) => [13.4, 15.2, 17.0] |> List.concatMap((x) =>
  let r = noise(53.0 * k + 11.0 * x + 5.0 * s) in if r < 0.35 then [] else [stackOf(s * x, -8.0 + 4.6 * k, Math.floor(6.0 + 20.0 * r))])))
let pallets = stacks |> List.concatMap((s) => let b = s.solid in [-0.4, 0.0, 0.4] |> List.map((x) => Kit.box(b.x + x, 0.0, b.z, 0.10, apron + 0.13, 2.1)))
// High lamps over the aisles, some out.
let bells = [-11.0, 0.0, 11.0] |> List.concatMap((x) => toothAt |> List.indexedMap((k, z) => (x == 0.0 || noise(x + 3.0 * k) > 0.3, v(x, 6.7, z + tooth.long / 2.0))))
let shade: Scene.t = Rounds.turned(12.0, [(0.5, -0.5), (0.42, -0.2), (0.14, 0.3), (0.10, 0.5)])
let bulb = (on: bool): List<Parks.Turned> => Kit.flagged(on, bells) |> List.map((p) => Kit.box(Vec3.x(p), Vec3.y(p) - 0.03, Vec3.z(p), 0.36, 0.04, 0.36))
let sideScene: Scene.t = Scene.group([
  Kit.clad(Finishes.stucco, toned(bare, 1.0), stacks |> List.concatMap((s) => s.bars)), Kit.painted(c(0.34, 0.25, 0.15), pallets),
  Kit.covered(shade, Kit.paintTexture, 3.0, c(0.24, 0.34, 0.29), bells |> List.map((e) => let (_, p) = e in Kit.box(Vec3.x(p), Vec3.y(p), Vec3.z(p), 0.9, 0.5, 0.9))),
  Kit.painted(grey(0.10), bells |> List.map((e) => let (_, p) = e in Kit.box(Vec3.x(p), Vec3.y(p) + 0.5, Vec3.z(p), 0.03, hall.h + tooth.rise / 2.0 - 7.25, 0.03))),
  Kit.glowing(c(1.0, 0.94, 0.72), bulb(true)), Kit.painted(grey(0.3), bulb(false)),
])

// ---- On its walls ----------------------------------------------------------------------------------

// Down a side: conduit, sockets off it, breaker panels. (A dado stands 4 cm out.)
let down = (w: Fittings.Wall, s: float): Fittings.Parts => Fittings.on(w, List.flatten([
  [Fittings.conduit([(s * hall.z0, 3.6), (s * hall.z1, 3.6)]), Fittings.panel(s * -12.6, 0.9, 3.6), Fittings.panel(s * -11.8, 0.9, 3.6), Fittings.extinguisher(s * -10.4)],
  [-6.0, 2.0, 10.0, 18.0, 25.0] |> List.map((z) => Fittings.boxed(s * z, 1.1, 3.6))]))
let extract = 15.6
let fittings: Fittings.Parts = Fittings.all([
  down(Fittings.facingWest(hall.x - 0.04), 1.0), down(Fittings.facingEast(0.04 - hall.x), -1.0),
  Fittings.on(Fittings.facingWest(hall.x), [Fittings.grille(12.0, 5.2, 2.4, 1.2)]), Fittings.on(Fittings.facingEast(0.0 - hall.x), [Fittings.grille(-12.0, 5.2, 2.4, 1.2)]),
  // What works the shutter.
  Fittings.on(Fittings.facingNorth(hall.z0 + 0.04), [Fittings.buttons(3.4, 1.35, door.h + 0.5), Fittings.alarm(3.9), Fittings.extinguisher(4.4)]),
  // Ducts over the stacks, each hung from a bearer under the roof's beams.
  Fittings.all(sides |> List.map((s) => Fittings.duct(0.7, bearer, v(s * extract, 7.0, hall.z0), v(s * extract, 7.0, hall.z1)))),
  { Fittings.none with dark: sides |> List.map((s) => Kit.box(s * extract, bearer, mid, 0.14, 0.16, deep)) },
  Fittings.on(Fittings.facingEast(hall.x + thick), [Fittings.downpipe(10.0, hall.h), Fittings.downpipe(-7.0, hall.h)]), Fittings.on(Fittings.facingWest(0.0 - hall.x - thick), [Fittings.downpipe(-10.0, hall.h), Fittings.downpipe(7.0, hall.h), Fittings.panel(-6.0, 0.9, 3.6)])])
// Boots, up the end wall beside the doors, as far as the one with its light on.
let prints = Fittings.climb(Fittings.facingSouth(face), -4.25, apron + 0.02, 1.8, 6.2, 0.0)

// ---- The site ----------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([buildingScene, linesScene, endScene, sideScene, Fittings.scene(fittings),
  Kit.concrete(c(0.36, 0.37, 0.34), [Kit.box(0.0, 0.0, mid, 2.0 * hall.x, apron + 0.02, deep)])]))
let marks: Scene.t = Scene.group([
  Fittings.prints(prints),
  Kit.clad(Finishes.asphalt, grey(0.34), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(0.0, apron + 0.008, hall.z0 - thick, 2.0 * hall.x, 3.6, 0.0), Kit.laid(stackAt.x, apron + 0.009, stackAt.z, 2.9, 4.6, 0.0)]),
])
let solids: List<Parks.Turned> = List.flatten([
  yard, outer, piers, columns, cabinets, guards |> List.map((r) => r.solid), stacks |> List.map((s) => s.solid), Rounds.standing(stackAt.x, stackAt.z, stackAt.r, stackAt.h),
  [Kit.box(0.0, 0.0, hall.z1 - 0.15, 17.6, hall.h, 0.3), Kit.box(0.0, 0.0, face - 0.55, 1.9, 0.12, 1.0)]])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 6.4, z: -7.0, r: 1.0, g: 0.95, b: 0.74, intensity: 1.4, range: 24.0 },
  { x: 0.0, y: 6.4, z: 10.6, r: 1.0, g: 0.95, b: 0.74, intensity: 1.4, range: 24.0 },
  { x: 0.0, y: 3.4, z: 24.8, r: 1.0, g: 0.78, b: 0.46, intensity: 1.2, range: 15.0 },
  { x: 0.0, y: 7.4, z: -22.0, r: 1.0, g: 0.88, b: 0.66, intensity: 2.0, range: 30.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: Kit.steady, view: (0.0, -11.0, 0.0, 0.04) }
