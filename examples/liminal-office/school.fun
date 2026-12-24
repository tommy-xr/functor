// A school at night, with term about to start. Somebody's chalked a hopscotch from the
// kerb, and it doesn't stop at the door. In the classroom every chair has its
// back to the board. In the infants' room the desks go down in size, and so
// does the room. In the hall they're ready for the photograph, all but one,
// and the hopscotch ends where that one stands.
//
// One site (kit.fun): all but the clock's hands is one model. school.mjs draws
// what's on its walls.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 42.0, d: 56.0 }
let apron = Kit.apron
let floor = apron + 0.02
let yard = Kit.graded(size, IslandLayout.sinkOf.school)
let grown = (k: float, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => { b with x: k * b.x, y: k * b.y, z: k * b.z, w: k * b.w, h: k * b.h, d: k * b.d })

// ---- Plan ------------------------------------------------------------------------------------------------

let half = 11.0
let front = -12.0
let back = 27.0
let tall = 3.0
let roof = 3.9
let thick = 0.3
let lobby = { x: 4.6, z1: -5.2 }
let hallway = { x: 1.9, z1: 13.0 }
let class = { x0: -10.6, z0: 0.4, z1: 10.4 }
let hall = { x: 9.0, z0: 13.3, h: 6.4 }
let door = { x: 1.3, h: 2.4 }
let classDoor = 8.9
let smallDoor = 2.0
let open = (at: float): Kit.Gap => { a: at - 0.62, b: at + 0.62, sill: 0.0, head: 2.2 }
let outer = Kit.shell(door.x, door.h, half, front, back, thick, roof)
let walls = List.flatten([
  sides |> List.map((s) => box(s * (lobby.x + 0.1), 0.0, (front + lobby.z1) / 2.0, 0.2, tall, lobby.z1 - front + 0.2)),
  Kit.alongX(lobby.z1 + 0.1, 0.0 - lobby.x, lobby.x, tall, [{ a: 0.0 - hallway.x, b: hallway.x, sill: 0.0, head: 2.6 }]),
  Kit.alongZ(0.0 - hallway.x - 0.1, lobby.z1, hallway.z1, tall, [open(classDoor)]), Kit.alongZ(hallway.x + 0.1, lobby.z1, hallway.z1, tall, [open(smallDoor)]),
  Kit.alongX(class.z0 - 0.1, class.x0, 0.0 - hallway.x, tall, []), Kit.alongX(class.z1 + 0.1, class.x0, 0.0 - hallway.x, tall, []), Kit.alongZ(class.x0 - 0.1, class.z0 - 0.2, class.z1 + 0.2, tall, []),
  Kit.alongX(hallway.z1 + 0.15, 0.0 - half, half, roof, [{ a: -1.1, b: 1.1, sill: 0.0, head: 2.3 }]) |> List.map((b) => { b with d: 0.3 }),
  [box(0.0, roof, hallway.z1 + 0.15, 2.0 * hall.x + 0.4, hall.h - roof, 0.3)],
  sides |> List.map((s) => box(s * (hall.x + 0.1), 0.0, (hall.z0 + back) / 2.0, 0.2, hall.h, back - hall.z0)), [box(0.0, roof, back + 0.15, 2.0 * hall.x + 0.4, hall.h - roof, 0.3)]])
let lids = [box(0.0, tall, (front + hall.z0) / 2.0 - 0.15, 2.0 * half, roof - tall, hall.z0 - front - 0.3)]
let lofty = [box(0.0, hall.h, (hall.z0 + back) / 2.0, 2.0 * hall.x + 0.6, 0.3, back - hall.z0 + 0.8)]
// Brick on what of the hall stands over the rest.
let raised = List.append([hallway.z1 - 0.02, back + 0.32] |> List.map((z) => box(0.0, roof, z, 2.0 * hall.x + 0.48, hall.h - roof, 0.04)),
  sides |> List.map((s) => box(s * (hall.x + 0.22), roof, (hall.z0 + back) / 2.0, 0.04, hall.h - roof, back - hall.z0 + 0.6)))
let shoulders = sides |> List.map((s) => box(s * (hall.x + 0.2 + half) / 2.0, roof - 0.3, (hall.z0 + back) / 2.0, half - hall.x - 0.2, 0.3, back - hall.z0))
let shellScene: Scene.t = Scene.group([
  Kit.clad(Finishes.splitface, c(0.50, 0.25, 0.19), List.append(outer, raised)), Kit.painted(c(0.62, 0.60, 0.50), walls),
  // Gloss paint to the shoulder, as they all have.
  Kit.painted(c(0.22, 0.36, 0.30), List.flatten([
    [(0.0 - hallway.x, classDoor), (hallway.x, smallDoor)] |> List.concatMap((e) => let (x, at) = e in [(lobby.z1 + 0.2, at - 0.66), (at + 0.66, hallway.z1)] |> List.map((r) => let (a, b) = r in box(x, 0.0, (a + b) / 2.0, 0.03, 1.25, b - a))),
    sides |> List.map((s) => box(s * lobby.x, 0.0, (front + lobby.z1) / 2.0, 0.03, 1.25, lobby.z1 - front))])),
  Kit.skinned(Finishes.tiles.texture, 2.4, c(0.82, 0.82, 0.76), lids), Kit.painted(grey(0.30), lofty), Kit.concrete(grey(0.40), shoulders),
  Kit.clad(Finishes.tiles, c(0.52, 0.47, 0.38), [box(0.0, 0.0, (front + hall.z0) / 2.0, 2.0 * half, floor, hall.z0 - front)]),
  Kit.clad(Finishes.clapboard, c(0.56, 0.36, 0.18), [box(0.0, 0.0, (hall.z0 + back) / 2.0, 2.0 * half, floor, back - hall.z0)])])

// ---- The hopscotch ----------------------------------------------------------------------------------------------

// One, one, two; one, one, two: from the kerb, in at the door, down the hallway to
// the front of the photograph, where there's a cross.
let hop = 0.5
let mark = { x: 0.0, z: 22.3 }
let rowsOf = List.range(87.0) |> List.map((k) => (k, -23.4 + 0.52 * k))
let squares = rowsOf |> List.concatMap((e) => let (k, z) = e in if Math.mod(k, 3.0) == 2.0 then [(-0.27, z), (0.27, z)] else [(0.0, z)])
// Paint flat on the ground, the size of each box from above, at its middle's height.
let flat = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => Scene.plane() |> Scene.lit(tint) |> Scene.instanced(bs |> List.map(Parks.instanceOf))
let lineOf = (x0: float, z0: float, x1: float, z1: float): Parks.Turned => box((x0 + x1) / 2.0, if z1 > front then floor else apron, (z0 + z1) / 2.0, Math.abs(x1 - x0) + 0.035, 0.012, Math.abs(z1 - z0) + 0.035)
// (A square's far side is the next one's near side, but for a pair's.)
let chalkScene: Scene.t = flat(c(0.86, 0.86, 0.80), List.append(
  squares |> List.concatMap((e) => let (x, z) = e in
    let r = hop / 2.0 in
    List.append([lineOf(x - r, z - r, x + r, z - r), lineOf(x - r, z - r, x - r, z + r), lineOf(x + r, z - r, x + r, z + r)], if x == 0.0 then [] else [lineOf(x - r, z + r, x + r, z + r)])),
  [0.78, -0.78] |> List.map((a) => Parks.turned(mark.x, mark.z, floor, floor + 0.012, 0.05, 0.62, a))))

// ---- The lobby and hallway --------------------------------------------------------------------------------------

// A row of pegs, a small yellow raincoat on each; the last coat's your size.
let pegs = List.range(11.0) |> List.map((k) => (k == 10.0, -11.3 + 0.52 * k))
let coatOf = (z: float, k: float): List<Parks.Turned> =>
  let top = 1.62 in
  [box(4.47, top - 0.62 * k, z, 0.12, 0.62 * k, 0.30 * k), box(4.45, top - 0.10, z, 0.15, 0.17, 0.17), ..sides |> List.map((s) => Parks.beam(v(4.47, top - 0.06, z + 0.15 * k * s), v(4.46, top - 0.52 * k, z + 0.21 * k * s), 0.09 * k, 0.09 * k))]
// Lockers down both sides, but for the doorways, all shut but one.
let lockerWide = 0.46
let deep = 0.34
type Locker = { s: float, z: float, yours: bool }
let lockers: List<Locker> = sides |> List.concatMap((s) => List.range(38.0) |> List.map((k) => lobby.z1 + 0.6 + lockerWide * k) |> List.filter((z) => Math.abs(z - (if s > 0.0 then smallDoor else classDoor)) > 1.18 && z < hallway.z1 - 0.3)
  |> List.map((z): Locker => { s: s, z: z, yours: s > 0.0 && Math.abs(z - 6.0) < lockerWide / 2.0 }))
let shutOnes = lockers |> List.filter((l) => not l.yours)
let mine = lockers |> List.filter((l) => l.yours)
let leafOf = (l: Locker): Parks.Turned => box(hallway.x - deep - 0.21, floor + 0.02, l.z + lockerWide / 2.0 - 0.02, 0.42, 1.78, 0.02)
let clock = { x: 0.0, y: 2.66, z: hallway.z1, r: 0.24 }
// A hand of the clock at `a` round from noon, from `r0` to `r1` out.
let handAt = (a: float, r0: float, r1: float, w: float): Parks.Turned =>
  let p = (r: float) => v(clock.x - r * Math.sin(a), clock.y + r * Math.cos(a), clock.z - 0.062) in Parks.beam(p(r0), p(r1), 0.006, w)
let hallwayScene: Scene.t = Scene.group([
  Kit.painted(c(0.40, 0.30, 0.20), [box(4.57, 1.62, -8.7, 0.06, 0.12, 6.0), box(4.30, 0.40, -8.7, 0.34, 0.05, 6.0), ..[-11.6, -8.96, -5.8] |> List.map((z) => box(4.30, 0.0, z, 0.30, 0.40, 0.05))]),
  Kit.painted(c(0.86, 0.66, 0.08), pegs |> List.concatMap((e) => let (yours, z) = e in coatOf(if yours then z + 0.12 else z, if yours then 1.72 else 1.0))),
  // Small boots under each, and a large pair.
  Kit.painted(c(0.66, 0.10, 0.08), pegs |> List.concatMap((e) => let (yours, z) = e in let k = if yours then 1.6 else 1.0 in sides |> List.map((s) => box(4.24, floor, z + 0.07 * k * s, 0.18 * k, 0.17 * k, 0.08 * k)))),
  // A case of cups, and what's on today.
  Kit.painted(c(0.26, 0.16, 0.09), [box(-4.30, 0.0, -8.6, 0.56, 0.86, 3.4), box(-4.30, 2.20, -8.6, 0.56, 0.08, 3.4), box(-4.56, 0.86, -8.6, 0.05, 1.34, 3.4), ..[-10.27, -6.93] |> List.map((z) => box(-4.30, 0.86, z, 0.56, 1.34, 0.06))]),
  Kit.covered(Rounds.turned(10.0, [(0.075, 0.0), (0.065, 0.03), (0.016, 0.06), (0.016, 0.13), (0.075, 0.19), (0.095, 0.32), (0.088, 0.32)]), Kit.paintTexture, 3.0, c(0.74, 0.58, 0.22), List.range(9.0) |> List.map((k) => box(-4.30 + 0.05 * noise(k), 0.86 - 0.5, -10.0 + 0.35 * k, 1.0, 1.0, 1.0))),
  Kit.painted(grey(0.20), [box(-3.1, 1.36, lobby.z1 - 0.03, 1.90, 0.88, 0.05)]), Kit.picture(Asset.texture("sch-notice.png"), -3.1, 1.80, lobby.z1 - 0.07, 1.78, 0.78),
  Kit.painted(c(0.30, 0.40, 0.46), shutOnes |> List.map((l) => box(l.s * (hallway.x - deep / 2.0), floor, l.z, deep, 1.82, lockerWide - 0.02))),
  Kit.painted(grey(0.10), shutOnes |> List.concatMap((l) => [1.44, 1.52, 1.60] |> List.map((y) => box(l.s * (hallway.x - deep), y, l.z, 0.012, 0.025, 0.22)))),
  Kit.steel(grey(0.66), shutOnes |> List.map((l) => box(l.s * (hallway.x - deep - 0.01), 0.96, l.z + 0.15, 0.03, 0.10, 0.03))),
  // The open one: a light on in it, and a card.
  Kit.painted(c(0.30, 0.40, 0.46), mine |> List.concatMap((l) => [box(hallway.x - 0.01, floor, l.z, 0.02, 1.82, lockerWide - 0.02), box(hallway.x - deep / 2.0, 1.80, l.z, deep, 0.04, lockerWide - 0.02), ..sides |> List.map((s) => box(hallway.x - deep / 2.0, floor, l.z + s * (lockerWide / 2.0 - 0.02), deep, 1.82, 0.02))])),
  Kit.painted(c(0.30, 0.40, 0.46), mine |> List.map(leafOf)),
  Kit.glowing(c(1.0, 0.88, 0.62), mine |> List.map((l) => box(hallway.x - deep / 2.0, 1.78, l.z, 0.14, 0.02, 0.26))),
  Scene.group(mine |> List.map((l) => Kit.pictureAt(-90deg, Asset.texture("hos-you.png"), hallway.x - 0.03, 1.42, l.z, 0.26, 0.12))),
  // Something to eat, on its shelf.
  Kit.painted(c(0.70, 0.18, 0.14), mine |> List.map((l) => box(hallway.x - 0.17, floor + 0.62, l.z - 0.04, 0.20, 0.13, 0.24))), Kit.painted(c(0.30, 0.40, 0.46), mine |> List.map((l) => box(hallway.x - deep / 2.0, floor + 0.60, l.z, deep, 0.02, lockerWide - 0.03))),
  Kit.glowing(c(0.96, 0.94, 0.80), List.append([-10.0, -7.2] |> List.concatMap((z) => sides |> List.map((s) => box(2.4 * s, tall - 0.03, z, 0.6, 0.03, 1.3))), [-3.2, 4.6] |> List.map((z) => box(0.0, tall - 0.03, z, 0.5, 0.03, 1.4)))),
  Kit.painted(grey(0.34), [0.7, 8.6, 11.6] |> List.map((z) => box(0.0, tall - 0.03, z, 0.5, 0.03, 1.4))),
  // The clock over the hall's doors.
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, grey(0.14), [Parks.beam(v(clock.x, clock.y, clock.z), v(clock.x, clock.y, clock.z - 0.05), 2.0 * clock.r + 0.05, 2.0 * clock.r + 0.05)]),
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, c(0.92, 0.91, 0.84), [Parks.beam(v(clock.x, clock.y, clock.z - 0.05), v(clock.x, clock.y, clock.z - 0.056), 2.0 * clock.r, 2.0 * clock.r)]),
  Kit.painted(grey(0.05), Rounds.around(12.0) |> List.map((a) => handAt(a, clock.r - 0.05, clock.r - 0.02, 0.012)))])
// Five to nine, and ticking; but the second hand only ever gets as far as the hour, and starts back.
let secondAt = (tts: float): float =>
  let t = Math.mod(Math.floor(tts), 20.0) in
  let k = if t < 10.0 then t else 20.0 - t in (50.0 + k) * Math.pi / 30.0
let handsAt = (tts: float): List<Parks.Turned> => [handAt(8.92 * Math.pi / 6.0, 0.0, 0.12, 0.016), handAt(55.0 * Math.pi / 30.0, 0.0, 0.18, 0.012), handAt(secondAt(tts), -0.03, 0.20, 0.005)]

// ---- The classroom -------------------------------------------------------------------------------------------------

// A desk and a chair at the middle, sat at to face north; both full size.
let deskTop = [box(0.0, 0.66, 0.0, 0.62, 0.035, 0.46)]
let deskLegs = List.append([box(0.0, 0.54, 0.02, 0.56, 0.02, 0.38)], sides |> List.concatMap((s) => sides |> List.map((t) => box(0.27 * s, 0.0, 0.19 * t, 0.028, 0.66, 0.028))))
let seat = [box(0.0, 0.40, 0.0, 0.38, 0.03, 0.36), Parks.beam(v(0.0, 0.56, -0.18), v(0.0, 0.78, -0.21), 0.36, 0.02)]
let seatLegs = sides |> List.concatMap((s) => [box(0.16 * s, 0.0, 0.15, 0.022, 0.40, 0.022), Parks.beam(v(0.16 * s, 0.0, -0.19), v(0.16 * s, 0.76, -0.20), 0.022, 0.022)])
type Place = { x: float, z: float, k: float, yaw: float, out: float }
let at = (p: Place, back: float, bs: List<Parks.Turned>): List<Parks.Turned> => bs |> List.map((b) => Kit.shift(0.0, 0.0, 0.0 - back, b)) |> grown(p.k) |> List.map((b) => Rounds.set(p.yaw, 0.0, b) |> Kit.shift(p.x, floor, p.z))
// Yours is drawn out for you.
let yourDesk = { x: -5.6, z: 5.2 }
let class4 = [-9.2, -7.4, -5.6, -3.8]
let places: List<Place> = class4 |> List.concatMap((x) => [2.6, 3.9, 5.2, 6.5] |> List.map((z): Place => { x: x, z: z, k: 1.0, yaw: 0.0, out: if x == yourDesk.x && z == yourDesk.z then 0.75 else 0.42 }))
let furniture = (ps: List<Place>, wood: Color.t, seatTint: Color.t): Scene.t => Scene.group([
  Kit.painted(wood, ps |> List.concatMap((p) => at(p, 0.0, deskTop))), Kit.steel(grey(0.36), ps |> List.concatMap((p) => List.append(at(p, 0.0, deskLegs), at(p, p.out, seatLegs)))),
  Kit.painted(seatTint, ps |> List.concatMap((p) => at(p, p.out, seat)))])
let drawings = List.range(6.0) |> List.map((k) => (k, -4.2 - 1.10 * k))
let classScene: Scene.t = Scene.group([
  furniture(places, c(0.60, 0.44, 0.26), c(0.16, 0.26, 0.42)),
  // The board they've their backs to, its ledge, and chalk.
  Kit.painted(c(0.34, 0.24, 0.14), [box(-6.3, 0.86, class.z0 + 0.02, 4.3, 1.42, 0.05), box(-6.3, 0.84, class.z0 + 0.08, 4.3, 0.04, 0.12)]),
  Scene.quad() |> Scene.scaleXYZ(4.1, 1.26, 1.0) |> Scene.litTexture(Asset.texture("sch-lines.png")) |> Scene.translate(v(-6.3, 1.57, class.z0 + 0.052)),
  Kit.painted(c(0.90, 0.90, 0.84), [box(-5.2, 0.88, class.z0 + 0.09, 0.07, 0.012, 0.012), box(-7.1, 0.88, class.z0 + 0.09, 0.04, 0.012, 0.012)]),
  // What they've been set to look at.
  Kit.painted(c(0.44, 0.34, 0.22), [box(-6.95, 1.02, class.z1 - 0.02, 6.8, 1.0, 0.04)]),
  Scene.group(drawings |> List.map((e) => let (k, x) = e in Scene.quad() |> Scene.scaleXYZ(0.88, 0.66, 1.0) |> Scene.rotateY(180deg) |> Scene.rotateZ(Angle.radians(0.05 * (noise(3.0 * k) - 0.5))) |> Scene.litTexture(Asset.texture($"sch-drawn-{k}.png")) |> Scene.translate(v(x, 1.52, class.z1 - 0.05)))),
  // Your name on your desk.
  Kit.painted(c(0.92, 0.90, 0.80), [box(yourDesk.x, floor + 0.695, yourDesk.z + 0.08, 0.26, 0.10, 0.02)]), Kit.picture(Asset.texture("hos-you.png"), yourDesk.x, floor + 0.745, yourDesk.z + 0.066, 0.24, 0.09),
  Kit.painted(c(0.90, 0.90, 0.88), [Parks.turned(yourDesk.x, yourDesk.z - 0.08, floor + 0.695, floor + 0.70, 0.21, 0.29, 0.06)]), Kit.painted(c(0.86, 0.66, 0.10), [Parks.turned(yourDesk.x + 0.17, yourDesk.z - 0.08, floor + 0.695, floor + 0.705, 0.01, 0.17, 0.2)]),
  Kit.glowing(c(0.96, 0.96, 0.86), [-8.3, -4.7] |> List.concatMap((x) => [3.3, 7.2] |> List.map((z) => box(x, tall - 0.03, z, 0.4, 0.03, 1.5))))])

// ---- The infants' room ---------------------------------------------------------------------------------------------

// From a room's size at the door to a cupboard's at the far end: how far along, 0 to 1, gives how big.
let infants = { x0: hallway.x + 0.2, x1: 10.5 }
let shrunk = (t: float): float => Math.lerp(0.30, t, 1.0)
let along = (t: float): float => Math.lerp(infants.x1, t, infants.x0)
let broad = (t: float): float => 2.7 * shrunk(t)
let high = (t: float): float => 2.9 * shrunk(t)
let funnel = List.append([Parks.beam(v(along(0.0), high(0.0) + 0.05, smallDoor), v(along(1.0), high(1.0) + 0.05, smallDoor), 5.8, 0.1)],
  sides |> List.map((s) => Parks.beam(v(along(0.0), 1.5, smallDoor + s * (broad(0.0) + 0.05)), v(along(1.0), 1.5, smallDoor + s * (broad(1.0) + 0.05)), 0.1, 3.0)))
// (Its end wall, either side of a little door and over it.)
let little = { w: 0.42, h: 0.62 }
let farEnd = List.append(sides |> List.map((s) => box(along(1.0), 0.0, smallDoor + s * (little.w / 2.0 + broad(1.0)) / 2.0, 0.08, 1.0, broad(1.0) - little.w / 2.0)), [box(along(1.0), little.h, smallDoor, 0.08, 0.4, little.w)])
let nearEnd = sides |> List.map((s) => box(infants.x0 + 0.02, 0.0, smallDoor + s * 1.72, 0.04, tall, 2.16))
let tots: List<Place> = [0.20, 0.36, 0.50, 0.62, 0.72, 0.81] |> List.concatMap((t) => sides |> List.map((s): Place => { x: along(t), z: smallDoor + s * 0.56 * broad(t), k: 0.95 * shrunk(t), yaw: Math.pi / 2.0, out: 0.40 }))
let infantsScene: Scene.t = Scene.group([
  Kit.painted(c(0.72, 0.62, 0.34), List.flatten([funnel |> List.drop(1.0), farEnd, nearEnd])), Kit.painted(c(0.80, 0.79, 0.72), funnel |> List.take(1.0)),
  furniture(tots, c(0.66, 0.50, 0.30), c(0.62, 0.16, 0.12)),
  // The little door, ajar, and a light on behind it.
  Kit.painted(c(0.20, 0.40, 0.44), [Parks.turned(along(1.0) - 0.14, smallDoor + 0.30, floor, little.h, 0.03, 0.40, -0.70)]),
  Kit.glowing(c(1.0, 0.80, 0.48), [box(along(1.0) + 0.05, 0.0, smallDoor, 0.02, little.h, little.w)]),
  // Lamps down the middle, each smaller than the last.
  Kit.glowing(c(0.96, 0.94, 0.80), [0.16, 0.42, 0.64, 0.82] |> List.map((t) => let k = shrunk(t) in
    let end = (s: float) => let at = t + 0.55 * k * s / (infants.x1 - infants.x0) in v(along(at), high(at) - 0.012, smallDoor) in Parks.beam(end(-1.0), end(1.0), 0.4 * k, 0.03)))])

// ---- The hall --------------------------------------------------------------------------------------------------------

// Three rows of five, each a step over the last and taller; the front row's middle is free.
let tiers = List.range(3.0) |> List.map((k) => (k, 22.3 + 0.75 * k))
type Pupil = { x: float, y: float, z: float, k: float }
let pupils: List<Pupil> = tiers |> List.concatMap((e) => let (r, z) = e in List.range(5.0) |> List.map((i): Pupil => { x: 0.68 * (i - 2.0) + 0.10 * (noise(7.0 * r + i) - 0.5), y: floor + 0.28 * r, z: z, k: 0.62 + 0.05 * r + 0.03 * noise(5.0 * r + 3.0 * i) }))
  |> List.filter((p) => not (p.z < 22.4 && Math.abs(p.x) < 0.2))
// (No stands: they're on their own feet.)
let pupil = Mannequins.bodyOf([Mannequins.trunk, Mannequins.head, Mannequins.straight, Mannequins.both(Mannequins.armDown)])
let risers = tiers |> List.drop(1.0) |> List.map((e) => let (r, z) = e in box(0.0, 0.0, z + 0.05, 3.9, floor + 0.28 * r, 0.75))
let tripod = { x: 1.15, y: 1.32, z: 17.0 }
let stands = [(-3.4, 18.4), (3.6, 18.6)]
let backdrop = box(0.0, 0.0, 25.7, 5.6, 3.3, 0.06)
let hallScene: Scene.t = Scene.group([
  Kit.painted(c(0.40, 0.30, 0.20), risers), Kit.painted(c(0.30, 0.36, 0.44), [backdrop]), Kit.steel(grey(0.4), [box(0.0, 3.3, 25.7, 5.8, 0.06, 0.06), ..sides |> List.map((s) => box(2.9 * s, 0.0, 25.7, 0.05, 3.3, 0.05))]),
  Scene.group(pupils |> List.map((p) => pupil |> Scene.rotateY(180deg) |> Scene.scale(p.k) |> Scene.translate(v(p.x, p.y, p.z)))),
  // Their teacher, a hand out for whoever's late.
  Mannequins.offering |> Scene.rotateY(Angle.radians(Math.pi + 0.25)) |> Scene.translate(v(2.3, floor, 22.2)),
  // The camera, and two lamps on stands.
  Kit.painted(grey(0.05), [Parks.turned(tripod.x, tripod.z, tripod.y, tripod.y + 0.24, 0.30, 0.20, -0.21), Parks.beam(v(tripod.x, tripod.y + 0.12, tripod.z + 0.1), v(tripod.x - 0.035, tripod.y + 0.12, tripod.z + 0.27), 0.12, 0.12)]),
  Kit.steel(grey(0.16), List.append(Rounds.around(3.0) |> List.map((a) => Kit.bar(0.025, v(tripod.x, tripod.y, tripod.z), v(tripod.x + 0.42 * Math.sin(a), floor, tripod.z + 0.42 * Math.cos(a)))),
    stands |> List.concatMap((e) => let (x, z) = e in [box(x, 0.0, z, 0.035, 2.2, 0.035), ..Rounds.around(3.0) |> List.map((a) => Kit.bar(0.02, v(x, 0.5, z), v(x + 0.4 * Math.sin(a), floor, z + 0.4 * Math.cos(a))))]))),
  Kit.painted(grey(0.05), stands |> List.map((e) => let (x, z) = e in Parks.turned(x, z - 0.05, 2.1, 2.62, 0.52, 0.12, 0.0 - 0.7 * x / 3.4))),
  Kit.glowing(c(1.0, 0.96, 0.86), stands |> List.map((e) => let (x, z) = e in Parks.turned(x - 0.02 * x, z + 0.03, 2.14, 2.58, 0.44, 0.06, 0.0 - 0.7 * x / 3.4))),
  Kit.glowing(c(0.95, 0.05, 0.03), [Parks.turned(tripod.x + 0.08, tripod.z - 0.04, tripod.y + 0.24, tripod.y + 0.26, 0.03, 0.03, 0.0)]),
  // Wall bars; a court's lines on the floor.
  Kit.painted(c(0.52, 0.36, 0.20), sides |> List.concatMap((s) => List.append(List.range(12.0) |> List.map((k) => box(s * (hall.x - 0.09), 0.3 + 0.22 * k, 17.6, 0.04, 0.04, 5.6)), List.range(5.0) |> List.map((k) => box(s * (hall.x - 0.06), 0.0, 14.8 + 1.4 * k, 0.12, 2.9, 0.06))))),
  flat(c(0.72, 0.68, 0.56), sides |> List.concatMap((s) => [box(4.2 * s, floor, 20.1, 6.6, 0.01, 0.05), box(7.5 * s, floor, 20.1, 0.05, 0.01, 12.4)]))])

// ---- Outside ------------------------------------------------------------------------------------------------------------

let canopy = { x: 4.4, z0: -16.4, h: 2.9 }
let posts = sides |> List.map((s) => box(s * (canopy.x - 0.3), 0.0, canopy.z0 + 0.3, 0.12, canopy.h, 0.12))
let windows = sides |> List.concatMap((s) => [5.6, 8.6] |> List.map((x) => box(s * x, 1.1, front - thick - 0.02, 2.4, 1.3, 0.08)))
// A bus at the kerb, its door open. All its seats are taken by satchels.
let bus = { x: 8.6, z0: -26.0, z1: -17.4, w: 2.4 }
let busMid = (bus.z0 + bus.z1) / 2.0
let long = bus.z1 - bus.z0
let bays = List.range(7.0) |> List.map((k) => bus.z0 + 1.55 + 1.15 * k)
let busRows = List.range(6.0) |> List.map((k) => bus.z0 + 2.5 + 1.0 * k)
let busBody = List.flatten([[box(bus.x, 0.50, busMid, bus.w, 0.10, long), box(bus.x, 2.66, busMid, bus.w, 0.14, long), box(bus.x, 0.55, bus.z1 - 0.04, bus.w, 2.1, 0.08), box(bus.x, 0.55, bus.z0 + 0.04, bus.w, 0.85, 0.08), box(bus.x, 2.40, bus.z0 + 0.04, bus.w, 0.30, 0.08), box(bus.x, 0.42, bus.z0 - 0.35, bus.w - 0.3, 0.85, 0.8)],
  // A pillar at each front corner; its near side has a doorway behind one.
  sides |> List.map((s) => box(bus.x + s * (bus.w / 2.0 - 0.02), 0.55, bus.z0 + 0.06, 0.09, 1.9, 0.12)),
  [box(bus.x + bus.w / 2.0, 0.55, busMid, 0.07, 0.95, long), box(bus.x - bus.w / 2.0, 0.55, busMid + 0.75, 0.07, 0.95, long - 1.5)],
  sides |> List.concatMap((s) => List.append([box(bus.x + s * bus.w / 2.0, 2.40, busMid, 0.07, 0.30, long)], bays |> List.map((z) => box(bus.x + s * bus.w / 2.0, 1.4, z, 0.07, 1.05, 0.10))))])
let busSeats = busRows |> List.concatMap((z) => sides |> List.map((s) => (bus.x + 0.68 * s, z)))
let outScene: Scene.t = Scene.group([
  Kit.concrete(grey(0.62), [box(0.0, canopy.h, (canopy.z0 + front) / 2.0 - 0.15, 2.0 * canopy.x, 0.26, front - canopy.z0 - 0.3)]), Kit.steel(c(0.30, 0.40, 0.46), posts),
  Kit.painted(grey(0.05), [box(0.0, canopy.h + 0.26, canopy.z0 + 0.2, 5.2, 0.98, 0.14)]), Kit.picture(Asset.texture("sch-sign.png"), 0.0, canopy.h + 0.75, canopy.z0 + 0.12, 5.0, 0.9),
  Kit.glowing(c(1.0, 0.95, 0.82), sides |> List.map((s) => box(2.2 * s, canopy.h - 0.03, -14.3, 1.0, 0.03, 0.4))),
  Kit.steel(grey(0.36), Kit.doorframe(door.x, door.h, front - 0.15, 0.36)),
  // Classrooms with their lights off.
  Kit.painted(c(0.03, 0.04, 0.05), windows), Kit.painted(c(0.80, 0.78, 0.70), windows |> List.concatMap((b) => [Kit.box(b.x, 1.02, b.z - 0.03, 2.6, 0.08, 0.16), Kit.box(b.x, 2.40, b.z - 0.02, 2.6, 0.08, 0.10), Kit.box(b.x, 1.1, b.z - 0.02, 0.06, 1.3, 0.10)])),
  // A pole with nothing up it.
  Kit.steel(grey(0.66), [box(-6.6, 0.0, -20.0, 0.08, 7.0, 0.08)]),
  Kit.painted(c(0.84, 0.56, 0.06), busBody), Kit.painted(grey(0.05), [box(bus.x + bus.w / 2.0 + 0.04, 1.22, busMid, 0.012, 0.07, long), box(bus.x - bus.w / 2.0 - 0.04, 1.22, busMid + 0.75, 0.012, 0.07, long - 1.5)]),
  Kit.covered(Rounds.drum, Kit.paintTexture, 3.0, grey(0.06), sides |> List.concatMap((s) => [bus.z0 + 2.2, bus.z1 - 1.9] |> List.map((z) => Parks.beam(v(bus.x + 0.92 * s, 0.46, z), v(bus.x + 1.22 * s, 0.46, z), 0.92, 0.92)))),
  Kit.painted(c(0.16, 0.22, 0.20), busSeats |> List.concatMap((e) => let (x, z) = e in [box(x, 0.60, z, 0.86, 0.42, 0.42), box(x, 1.0, z + 0.22, 0.86, 0.62, 0.09)])),
  Kit.painted(c(0.52, 0.14, 0.12), busSeats |> List.filter((e) => let (x, z) = e in noise(x + 3.0 * z) > 0.4) |> List.map((e) => let (x, z) = e in Parks.turned(x + 0.15, z, 1.02, 1.36, 0.32, 0.16, 0.3))), Kit.painted(c(0.14, 0.24, 0.46), busSeats |> List.filter((e) => let (x, z) = e in noise(x + 3.0 * z) <= 0.4) |> List.map((e) => let (x, z) = e in Parks.turned(x - 0.12, z, 1.02, 1.36, 0.32, 0.16, -0.2))),
  Kit.glowing(c(1.0, 0.86, 0.60), [box(bus.x, 2.63, busMid, 0.24, 0.03, long - 2.0)]), Kit.glowing(c(1.0, 0.95, 0.80), sides |> List.map((s) => box(bus.x + 0.75 * s, 0.86, bus.z0 - 0.77, 0.22, 0.22, 0.05)))])

// ---- What's on the walls ---------------------------------------------------------------------------------

let fittings: Fittings.Parts = Fittings.all([
  // Over the lockers, conduit and the heating's pipes; and four gashes in their doors.
  Fittings.on(Fittings.facingWest(hallway.x), [Fittings.conduit([(lobby.z1 + 0.2, 2.45), (hallway.z1, 2.45)]), Fittings.switch(smallDoor + 0.85, 1.4), Fittings.alarm(smallDoor - 0.85)]),
  Fittings.on(Fittings.facingEast(0.0 - hallway.x), [Fittings.switch(0.85 - classDoor, 1.4), Fittings.thermostat(0.0 - classDoor - 0.85)]),
  { Fittings.none with metal: List.range(8.0) |> List.map((k) => box(0.06 - hallway.x, 2.56, lobby.z1 + 1.2 + 2.2 * k, 0.12, 0.31, 0.03)),
    round: [2.62, 2.80] |> List.map((y) => Kit.bar(0.07, v(0.12 - hallway.x, y, lobby.z1 + 0.2), v(0.12 - hallway.x, y, hallway.z1))) },
  Fittings.on(Fittings.facingWest(hallway.x - deep - 0.004), [Fittings.gashes(9.9, 1.40, 1.25)]),
  Fittings.smoke(-0.9, tall, 1.4), Fittings.smoke(-0.9, tall, 9.0),
  Fittings.on(Fittings.facingNorth(front), [Fittings.extinguisher(1.9), Fittings.switch(-1.7, 1.4)]),
  Fittings.on(Fittings.facingEast(class.x0), [Fittings.outlet(-2.0, 0.35), Fittings.outlet(-8.6, 0.35), Fittings.grille(-5.4, 2.4, 0.9, 0.36)]), Fittings.on(Fittings.facingWest(0.0 - hallway.x - 0.2), [Fittings.switch(classDoor - 0.85, 1.4), Fittings.outlet(4.0, 0.35)]),
  Fittings.on(Fittings.facingWest(hall.x), [Fittings.outlet(14.1, 0.35), Fittings.grille(19.0, 4.6, 1.4, 0.6)]), Fittings.on(Fittings.facingEast(0.0 - hall.x), [Fittings.outlet(-14.1, 0.35), Fittings.grille(-19.0, 4.6, 1.4, 0.6)]),
  Fittings.on(Fittings.facingNorth(hall.z0), [Fittings.switch(1.5, 1.4), Fittings.alarm(1.9)])])

// ---- The site ------------------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([shellScene, chalkScene, hallwayScene, classScene, infantsScene, hallScene, outScene, Fittings.scene(fittings)]))
let marks: Scene.t = Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.36), yard),
  Kit.stains(Asset.texture("gas-shade.png"), [Kit.laid(bus.x, apron + 0.01, busMid, 3.4, long + 1.4, 0.0), Kit.laid(0.0, apron + 0.012, front - 0.6, 2.0 * half + 1.0, 2.6, 0.0)]),
  Glass.panesOf([Instance.at(v(-4.02, 1.53, -8.6)) |> Instance.scaleXYZ(3.3, 1.34, 1.0) |> Instance.rotateY(90deg)])])
let moving = (tts: float): Scene.t => Kit.painted(c(0.10, 0.05, 0.05), handsAt(tts))
let standing = (p: Place): Parks.Turned => Kit.box(p.x, floor, p.z, 0.62 * p.k, 0.74 * p.k, 0.62 * p.k)
// (And the chair at each.)
let chairs = List.append(places, tots) |> List.concatMap((p) => at(p, p.out, [box(0.0, 0.0, 0.0, 0.38, 0.8, 0.38)]))
let solids: List<Parks.Turned> = List.flatten([yard, outer, walls, lids, lofty, shoulders, funnel, farEnd, risers, [backdrop],
  sides |> List.concatMap((s) => let mid = (if s > 0.0 then smallDoor else classDoor) in [(lobby.z1 + 0.35, mid - 0.95), (mid + 0.95, hallway.z1 - 0.1)] |> List.map((e) => let (a, b) = e in box(s * (hallway.x - deep / 2.0), 0.0, (a + b) / 2.0, deep, 1.84, b - a))),
  List.append(places, tots) |> List.map(standing), chairs, mine |> List.map(leafOf), pupils |> List.map((p) => Kit.box(p.x, p.y, p.z, 0.32, 1.8 * p.k, 0.32)),
  [box(2.3, 0.0, 22.2, 0.4, 1.8, 0.4), box(tripod.x, 0.0, tripod.z, 0.6, 1.5, 0.6), box(-4.30, 0.0, -8.6, 0.56, 2.28, 3.4), box(4.36, 0.0, -8.7, 0.44, 1.7, 6.0), box(-6.6, 0.0, -20.0, 0.1, 6.0, 0.1), box(bus.x, 0.0, busMid - 0.3, bus.w + 0.1, 2.8, long + 0.9)],
  stands |> List.map((e) => let (x, z) = e in box(x, 0.0, z, 0.5, 2.6, 0.5)), posts, [box(0.0, canopy.h, (canopy.z0 + front) / 2.0 - 0.15, 2.0 * canopy.x, 0.26, front - canopy.z0 - 0.3)]])
// The first three are under its roof: island.mjs keeps them off the grass.
let indoors = 3.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 2.5, z: -6.8, r: 1.0, g: 0.96, b: 0.80, intensity: 1.2, range: 13.0 },
  { x: -6.2, y: 2.5, z: 5.0, r: 1.0, g: 0.98, b: 0.86, intensity: 1.4, range: 8.5 },
  { x: 0.4, y: 3.0, z: 17.6, r: 1.0, g: 0.95, b: 0.84, intensity: 2.2, range: 14.0 },
  { x: 0.0, y: 2.7, z: -15.2, r: 1.0, g: 0.94, b: 0.80, intensity: 1.5, range: 20.0 },
]
// Only once you're in: the hallway's other lamp, and the infants' room's.
let live = (_: float, eye: Vec3.t): List<Kit.Lamp> =>
  let inside = Math.clamp(0.0, 1.0, (Vec3.z(eye) + 13.0) / 3.0) in
  [{ x: 0.0, y: 2.5, z: 4.8, r: 1.0, g: 0.96, b: 0.80, intensity: 0.9 * inside, range: 9.0 }, { x: 4.4, y: 1.9, z: smallDoor, r: 1.0, g: 0.90, b: 0.66, intensity: 1.0 * inside, range: 7.0 }]
    |> List.filter((l) => l.intensity > 0.0)
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: live, view: (-1.0, -26.0, 0.04, 0.08) }
