// Outside: a field at night, a street lamp with no street, and four sheds in a
// row, all the same; and two door frames (gate.fun).

let v = Vec3.make
let c = Color.rgb
let box = Kit.box

// Where each shed's door is; left to right, as you face them.
let at = { tunnel: 9.0, warehouse: 3.0, room: -3.0, shaft: -9.0 }
let sheds = [at.tunnel, at.warehouse, at.room, at.shaft]
// Each door is hinged on the side away from the middle.
let hinge = (x: float): float => if x > 0.0 then 1.0 else -1.0
let mist = c(0.20, 0.13, 0.28)
let lamp = { x: 0.0, z: 0.6, h: 4.4 }
// Somebody sat here to watch the doors.
let chair = { x: 0.9, z: -6.4 }

let posts = List.range(17.0) |> List.map((k) => -24.0 + 3.0 * k)
let fence = List.append(
  posts |> List.map((x) => box(x, 0.0, 9.0, 0.09, 1.25, 0.09)),
  [0.35, 0.75, 1.12] |> List.map((y) => box(0.0, y, 8.95, 48.0, 0.10, 0.025)))
let scene: Scene.t = Scene.group(List.append(sheds |> List.map((x) => Shed.open(hinge(x)) |> Scene.translate(v(x, 0.0, 0.0))), [
  Kit.clad(Kit.grass, c(0.20, 0.27, 0.15), [box(0.0, -0.2, 0.0, 160.0, 0.2, 160.0)]),
  // Slabs to each door.
  Kit.clad(Kit.concrete, Kit.grey(0.42), sheds |> List.concatMap((x) => List.range(4.0) |> List.map((k) => box(x + 0.05 * Math.sin(5.0 * k + x), 0.0, -0.55 - 0.75 * k, 0.62, 0.025, 0.48)))),
  Kit.clad(Kit.boards, c(0.28, 0.24, 0.20), fence),
  Kit.clad(Kit.steel, Kit.grey(0.20), [box(lamp.x, 0.0, lamp.z, 0.11, lamp.h, 0.11), box(lamp.x, lamp.h - 0.08, lamp.z - 0.5, 0.07, 0.07, 1.1)]),
  Kit.painted(Kit.grey(0.10), [box(lamp.x, lamp.h - 0.09, lamp.z - 1.05, 0.22, 0.09, 0.5)]),
  Kit.glowing(c(1.0, 0.72, 0.36), [box(lamp.x, lamp.h - 0.13, lamp.z - 1.05, 0.18, 0.04, 0.42)]),
  Furniture.chair |> Scene.translate(v(chair.x, 0.0, chair.z)), Gate.scene]))

// How far into the field you can walk; the grass goes on into the mist.
let field = 45.0
let solids: List<Kit.Solid> = List.append([Kit.under(box(lamp.x, 0.0, lamp.z, 0.2, 1.0, 0.2)), Kit.under(box(chair.x, 0.0, chair.z, 0.4, 1.0, 0.4)), Kit.under(box(0.0, 0.0, 9.0, 48.0, 1.0, 0.3)),
  ..Kit.sides |> List.concatMap((s) => [Kit.under(box(s * field, 0.0, 0.0, 1.0, 1.0, 2.0 * field)), Kit.under(box(0.0, 0.0, s * field, 2.0 * field, 1.0, 1.0))])],
  List.append(Gate.solids, sheds |> List.concatMap((x) => Shed.solids(hinge(x)) |> List.map((s) => Kit.shifted(x, 0.0, s)))))

// What each shed lets out at its door: sodium, cold, warm, and pool light.
let spills = [c(1.0, 0.55, 0.18), c(0.70, 0.85, 1.0), c(1.0, 0.76, 0.46), c(0.45, 1.0, 0.88)]
let lights: List<Light.t> = List.append(
  List.zip(spills, sheds) |> List.map((e) => let (x, tint) = e in Light.point(v(x, 1.2, -0.7), tint, 1.0, 4.5)),
  [Light.ambient(c(0.15, 0.13, 0.22)), Light.directional(v(0.3, -0.8, 0.5), c(0.35, 0.38, 0.55), 0.6),
   Light.point(v(lamp.x, lamp.h - 0.4, lamp.z - 1.05), c(1.0, 0.68, 0.34), 1.8, 14.0)])
// With the balls at `balls` that got out here.
let frame = (camera: Camera3D.t, balls: List<Vec3.t>): Frame.t => Frame.createLit(camera, Scene.group([scene, Kit.balls(balls)]), lights)
  |> Frame.withFog(Fog.height(0.03, 0.3, 0.0, 30.0, 75.0, mist)) |> Frame.withSkyGradient(c(0.02, 0.02, 0.05))
