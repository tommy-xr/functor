// Stations: where each station stands in the lab, what it is built from, and
// the rig at it. World space is metres, Y up, the floor at y = 0; the hub is
// the origin and stations sit 4-5 m out from it.

type Box = { center: Input.point3, size: Input.point3 }

/// A station: the floor point the player stands on (`feet`, the floor-locked
/// rig's origin) and the way they face (`yaw`, radians about +Y; 0 = +Z).
type Station = { id: float, name: string, feet: Input.point3, yaw: float }

let grabTable: Station = { id: 1.0, name: "grab table", feet: Point.v3(0.0, 0.0, 4.0), yaw: 0.0 }

// Facing -Z, so its rig-local frame is the world's, moved to its feet.
let inventory: Station = { id: 2.0, name: "inventory", feet: Point.v3(0.0, 0.0, -4.0), yaw: Math.pi }

// Facing +X, beside the hub: the pistol range.
let armory: Station = { id: 3.0, name: "armory", feet: Point.v3(4.0, 0.0, 0.0), yaw: Math.pi / 2.0 }

// The glove station: nothing of the lab, only the hands over the real room
// (`Calibrate`).
let glove: Station = { id: 4.0, name: "glove", feet: Point.v3(-4.0, 0.0, 0.0), yaw: 0.0 }

let all = [grabTable, inventory, armory, glove]

/// Whether the body slots are worn there.
let worn = (s: Station): bool => s.id == inventory.id || s.id == armory.id

/// The armory's spare magazines, two of each kind, full, each in its cradle
/// on the bench (`Slots.cradle`).
let spares: List<Props.Kind> =
  [Props.Mag(Ammo.PistolMag, 1.0), Props.Mag(Ammo.PistolMag, 2.0), Props.Mag(Ammo.RifleMag, 3.0), Props.Mag(Ammo.RifleMag, 4.0)]


/// The props a station spawns.
let props = (s: Station): List<Props.Kind> =>
  if s.id == armory.id then List.append(spares, [Props.Pistol, Props.Rifle, Props.Shotgun])
  else if s.id == glove.id then []
  else [Props.Ball, Props.Stick, Props.Brick, Props.Bottle]

/// The armory's box of shotgun shells: how many it starts with. A hand
/// squeezing in it takes one out, a prop (`Game`).
let shellsInBox = 12.0

let find = (id: float): Station =>
  all |> List.find((s) => s.id == id) |> Option.defaultValue(grabTable)

/// The station after `id`, wrapping (the headset's cycle button).
let after = (id: float): float =>
  let later = all |> List.filter((s) => s.id > id) in
  match List.head(later) with
  | Option.Some(s) => s.id
  | Option.None => List.head(all) |> Option.map((s) => s.id) |> Option.defaultValue(id)

expect after(grabTable.id) == inventory.id && after(inventory.id) == armory.id && after(armory.id) == glove.id && after(glove.id) == grabTable.id

// --- the rig ---
// Tracked space is +X right, -Z forward; a station faces +Z turned by its
// yaw, so rig-local is the world turned a half turn more about +Y.

let turnAt = (yaw: float) => Turn.yaw(yaw + Math.pi)
// Each station's turn, computed once: the transforms below run many times a step.
let grabTableTurn = turnAt(grabTable.yaw)
let inventoryTurn = turnAt(inventory.yaw)
let armoryTurn = turnAt(armory.yaw)
let turn = (s: Station) =>
  if s.yaw == grabTable.yaw then grabTableTurn
  else if s.yaw == inventory.yaw then inventoryTurn
  else if s.yaw == armory.yaw then armoryTurn
  else turnAt(s.yaw)
let toWorld = (s: Station, p: Input.point3): Input.point3 => Point.add(s.feet, Quat.rotate(turn(s), p))
let toRig = (s: Station, p: Input.point3): Input.point3 => Quat.rotate(Quat.conjugate(turn(s)), Point.sub(p, s.feet))
let dirToWorld = (s: Station, v: Input.point3): Input.point3 => Quat.rotate(turn(s), v)
let dirToRig = (s: Station, v: Input.point3): Input.point3 => Quat.rotate(Quat.conjugate(turn(s)), v)

/// The authored rig camera: level, at the feet, as `Xr.floorLocked` wants.
let rigAt = (s: Station) =>
  Camera3D.firstPerson(Point.toVec3(s.feet), Angle.radians(s.yaw), 0rad, 90deg) |> Camera3D.clip(0.05, 60.0)
// Each station's rig, built once.
let grabTableRig = rigAt(grabTable)
let inventoryRig = rigAt(inventory)
let armoryRig = rigAt(armory)
let rig = (s: Station) =>
  if s == grabTable then grabTableRig
  else if s == inventory then inventoryRig
  else if s == armory then armoryRig
  else rigAt(s)

// The engine maps a tracked pose the same way.
expect (
  let s = { grabTable with feet: Point.v3(1.0, 0.0, -2.0), yaw: 0.6 } in
  let p = Point.v3(0.2, 1.3, -0.5) in
  let mapped = Camera3D.mapTrackedPose(rig(s), { position: p, orientation: Quat.identity }) in
  Hold.near3(toWorld(s, p), mapped.position)
    && Hold.near3(dirToWorld(s, Point.v3(0.0, 0.0, -1.0)), mapped.forward)
    && Hold.near3(toRig(s, toWorld(s, p)), p)
)

// --- the grab table ---
// Ahead of the feet: a counter-height table with the props on it, a wall
// against its left end (the player's left is world +X here) to push them
// into, and a basket on the floor a throw away.

let tableTop = 0.9
let table: Box = { center: Point.v3(-0.125, tableTop / 2.0, 4.6), size: Point.v3(1.45, tableTop, 0.6) }
let wall: Box = { center: Point.v3(0.65, 1.0, 4.6), size: Point.v3(0.1, 2.0, 1.6) }

/// Where each prop rests on the table (rig-local, as `Hold` holds it): the
/// ball ahead, the stick between it and the wall pointing away with its near
/// end over the table's edge, and on the right a brick, turned, and a bottle
/// standing.
let spawn = (k: Props.Kind): Input.pose =>
  let on = (x: float, z: float, q: Input.quaternion) => Hold.at(Point.v3(x, tableTop + (Props.extent(k)).y / 2.0, z), q) in
  match k with
  | Props.Ball => on(0.2, -0.55, Quat.identity)
  | Props.Stick => on(-0.3, -0.6, Quat.identity)
  | Props.Brick => on(0.6, -0.5, Turn.yaw(35.0 * Math.pi / 180.0))
  | Props.Bottle => on(0.62, -0.8, Quat.identity)
  // On the armory's bench, upright, pointing down range.
  | Props.Pistol => on(0.15, -0.5, Quat.identity)
  // In its rack on the bench, level, pointing down range.
  | Props.Rifle => rifleRack
  | Props.Shotgun => shotgunRack
  // The spares stand in a row on the bench's left, their counts to the player.
  | Props.Mag(_, id) => on(-0.51 + 0.09 * id, -0.5, Quat.identity)
  // A loose round (or hull) is placed where its rack threw it out, or a
  // shell where the box gave it (`Game`).
  | Props.Round(_, _) => on(0.0, -0.5, Quat.identity)
  | Props.Hull(_) => on(0.0, -0.5, Quat.identity)

/// The spares' cradles, where they stand.
let cradles: List<Slots.Placed> =
  spares |> List.concatMap((k) =>
    match k with
    | Props.Mag(fits, id) => [{ slot: Slots.cradle(id, fits), pose: spawn(k) }]
    | _ => [])

/// The slot a prop starts in: the rifle and the shotgun in their racks, a
/// spare in its cradle.
let startSlot = (k: Props.Kind): Option.t<float> =>
  match k with
  | Props.Rifle => Option.Some(Slots.rack.id)
  | Props.Shotgun => Option.Some(Slots.shotgunRack.id)
  | Props.Mag(fits, id) => if spares |> List.any((s) => s == k) then Option.Some((Slots.cradle(id, fits)).id) else Option.None
  | _ => Option.None

expect startSlot(Props.Mag(Ammo.RifleMag, 4.0)) == Option.Some(Slots.rack.id + 4.0) && startSlot(Props.Mag(Ammo.RifleMag, 9.0)) == Option.None

// The basket: an open box, its inside `basketInner` wide and `basketDepth` deep.
let basketAt = Point.v3(-0.2, 0.0, 7.1)
let basketInner = 0.6
let basketDepth = 0.35
let basketWall = 0.03
let basket: List<Box> =
  let half = (basketInner + basketWall) / 2.0 in
  let side = (dx: float, dz: float, sx: float, sz: float): Box =>
    { center: Point.add(basketAt, Point.v3(dx, basketDepth / 2.0, dz)), size: Point.v3(sx, basketDepth, sz) } in
  [
    { center: Point.add(basketAt, Point.v3(0.0, basketWall / 2.0, 0.0)), size: Point.v3(basketInner, basketWall, basketInner) },
    side(half, 0.0, basketWall, basketInner + 2.0 * basketWall),
    side(0.0 - half, 0.0, basketWall, basketInner + 2.0 * basketWall),
    side(0.0, half, basketInner, basketWall),
    side(0.0, 0.0 - half, basketInner, basketWall),
  ]

/// Inside the basket, below its rim.
let inBasket = (p: Input.point3): bool =>
  Math.abs(p.x - basketAt.x) < basketInner / 2.0
    && Math.abs(p.z - basketAt.z) < basketInner / 2.0
    && p.y < basketAt.y + basketDepth

expect inBasket(Point.add(basketAt, Point.v3(0.1, 0.1, -0.1)))
expect not inBasket(Point.add(basketAt, Point.v3(0.4, 0.1, 0.0)))
expect not inBasket(toWorld(grabTable, (spawn(Props.Ball)).position))

// The scoreboard hangs behind the basket, facing the player.
let boardAt = Point.add(basketAt, Point.v3(0.0, 1.5, 0.6))

let floor: Box = { center: Point.v3(0.0, -0.05, 0.0), size: Point.v3(30.0, 0.1, 30.0) }

// --- the inventory ---
// The same table at the same place ahead of the feet, so the props spawn on
// it; no wall, no basket.

let bench: Box = { center: toWorld(inventory, toRig(grabTable, table.center)), size: table.size }

expect Hold.near3(bench.center, Point.v3(0.125, tableTop / 2.0, -4.6))

// --- the armory ---
// The table again ahead of the feet (the bench, with the pistol on it), the
// grab table's wall at its left end to poke the barrel into, and down range
// three targets on a backstop, their faces 5.5 m ahead.

/// A box placed rig-local at the armory: a quarter turn, so its size's x and
/// z swap in the world.
let atArmory = (c: Input.point3, size: Input.point3): Box =>
  { center: toWorld(armory, c), size: Point.v3(size.z, size.y, size.x) }

let armoryBench = atArmory(toRig(grabTable, table.center), table.size)
let armoryWall = atArmory(toRig(grabTable, wall.center), wall.size)

let targetFace = 0.0 - 5.5
let targetSize = 0.3
/// Each target's name and centre (rig-local): left, middle (higher), right.
let targetsAt: List<(string, Input.point3)> =
  [Point.v3(-0.7, 1.15, targetFace - 0.02), Point.v3(0.0, 1.45, targetFace - 0.02), Point.v3(0.7, 1.15, targetFace - 0.02)]
    |> List.indexedMap((i, c) => ($"target-{i}", c))
let targets: List<(string, Box)> =
  targetsAt |> List.map((nc) => let (n, c) = nc in (n, atArmory(c, Point.v3(targetSize, targetSize, 0.04))))
let backstop = atArmory(Point.v3(0.0, 1.25, -5.65), Point.v3(4.0, 2.5, 0.1))
// The armory's scoreboard: on the backstop, above the targets.
let rangeBoardAt = Point.v3(0.0, 2.05, -5.57)

/// The racked rifle's pose (rig-local): on the bench's right, its pistol
/// grip 11 cm above the bench, a hand's reach ahead.
let rifleRack: Input.pose = Hold.p(0.55, 1.05, -0.62)
/// The racked shotgun's, between the rifle and the pistol: its fist 6 cm
/// above the bench (its pistol grip clear of it).
let shotgunRack: Input.pose = Hold.p(0.35, 1.01, -0.62)
/// The racks' cradles (drawn only, not solid), from the bench up to each gun:
/// under the rifle's stock front and handguard, and under the shotgun's stock
/// and receiver.
let rackPosts: List<Box> =
  let posts = (at: Input.pose, size: Input.point3, dzs: List<float>) =>
    dzs |> List.map((dz) =>
      let top = at.position.y - size.y / 2.0 in
      atArmory(Point.v3(at.position.x, (tableTop + top) / 2.0, at.position.z + dz), Point.v3(0.06, top - tableTop, 0.03))) in
  List.append(posts(rifleRack, Longarm.size, [0.0 - 0.26, 0.16]), posts(shotgunRack, Pump.size, [0.0 - 0.08, 0.27]))

/// The shell box at the back of the bench, behind and left of the pistol: its centre
/// (rig-local), its size, and where a hand reaches into it (its top, within
/// `shellBoxReach`).
let shellBoxAt = Point.v3(0.0, tableTop + 0.025, -0.7)
let shellBoxSize = Point.v3(0.12, 0.05, 0.07)
let shellBoxTop = Point.add(shellBoxAt, Point.v3(0.0, 0.025, 0.0))
let shellBoxReach = 0.07

let isTarget = (name: string): bool => targets |> List.any((t) => let (n, _) = t in n == name)

/// A target's centre (rig-local), by name.
let targetCentre = (name: string): Option.t<Input.point3> =>
  targetsAt |> List.find((nc) => let (n, _) = nc in n == name) |> Option.map((nc) => let (_, c) = nc in c)

expect isTarget("target-1") && not isTarget("backstop")
// The bench stands where the table does at the grab table, seen from the feet.
expect Hold.near3(toRig(armory, armoryBench.center), toRig(grabTable, table.center))

/// The lab's fixed geometry, tagged for the `physics` hook.
let solids: List<(string, Box)> =
  [("floor", floor), ("table", table), ("wall", wall), ("bench", bench),
   ("armory-bench", armoryBench), ("armory-wall", armoryWall), ("backstop", backstop)]
    |> List.append(basket |> List.indexedMap((i, b) => ($"basket-{i}", b)))
    |> List.append(targets)
