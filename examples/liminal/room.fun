// The third shed: a papered room, and in it, the shed. The room in that is this
// one, and so on down. Room `n` stands `n * apart` metres in, so walking
// through moves nobody: only which room you are in changes. In each the chair
// has turned a little farther round to the door.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box

// From one room's door to the next's.
let apart = 5.0
let half = 3.1
let deep = 9.6
let high = 3.3
let bulb = { x: 0.0, y: 2.45, z: 2.6 }
let chair = { x: -0.86, z: 3.3 }
let cream = c(0.80, 0.70, 0.50)
let wood = c(0.17, 0.10, 0.06)

let still: Scene.t = Scene.group([
  Kit.clad(Kit.paper, cream, Kit.walls(half, deep, high)), Kit.clad(Kit.carpet, c(0.85, 0.80, 0.80), [box(0.0, -0.1, deep / 2.0, 2.0 * half, 0.1, deep)]),
  Kit.painted(c(0.58, 0.54, 0.46), [box(0.0, high, deep / 2.0, 2.0 * half, 0.1, deep)]),
  // Skirting and rail; the doorway's frame.
  Kit.painted(wood, [(0.0, 0.16), (2.25, 0.05)] |> List.concatMap((e) => let (y, h) = e in
    [box(0.0, y, deep - 0.015, 2.0 * half, h, 0.03), ..Kit.sides |> List.concatMap((s) => [box(s * (half - 0.015), y, deep / 2.0, 0.03, h, deep), box(s * (half + Kit.door.half + 0.1) / 2.0, y, Kit.thick + 0.015, half - Kit.door.half - 0.1, h, 0.03)])])),
  Kit.painted(wood, [box(0.0, Kit.door.h, Kit.thick + 0.01, 2.0 * Kit.door.half + 0.2, 0.1, 0.05), ..Kit.sides |> List.map((s) => box(s * (Kit.door.half + 0.05), 0.0, Kit.thick + 0.01, 0.1, Kit.door.h, 0.05))]),
  // A bulb on its flex.
  Kit.painted(Kit.grey(0.03), [box(bulb.x, bulb.y + 0.1, bulb.z, 0.012, high - bulb.y - 0.1, 0.012)]),
  Scene.sphere() |> Scene.scale(0.11) |> Scene.translate(v(bulb.x, bulb.y, bulb.z)) |> Scene.emissive(c(1.0, 0.86, 0.58)),
  Shed.open(1.0) |> Scene.translate(v(0.0, 0.0, apart))])
let solids: List<Kit.Solid> = List.flatten([Kit.enclosing(half, deep), [Kit.under(box(chair.x, 0.0, chair.z, 0.4, 1.0, 0.4))], Shed.solids(1.0) |> List.map((s) => { s with z0: s.z0 + apart, z1: s.z1 + apart })])
// How far round room `n`'s chair has turned: from its back to you, to facing you.
let turnOf = (n: float): float => 180.0 * (1.0 - Math.min(1.0, n / 6.0))
let frame = (camera: Camera3D.t, x: float, n: float): Frame.t =>
  let z = n * apart in
  Frame.createLit(camera, Scene.group([still, Furniture.chair |> Scene.rotateY(Angle.degrees(turnOf(n))) |> Scene.translate(v(chair.x, 0.0, chair.z))]) |> Scene.translate(v(x, 0.0, z)),
    [Light.ambient(c(0.17, 0.13, 0.09)), Light.point(v(x + bulb.x, bulb.y - 0.1, bulb.z + z), c(1.0, 0.78, 0.48), 1.3, 9.0)])
