// The first shed: a road tunnel, 120 metres of it. At the far end stands the
// shed, shut.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box

let long = 120.0
let half = 4.6
let high = 6.4
// The arch: walls to `spring`, then half a ring.
let spring = high - half
let sodium = c(1.0, 0.56, 0.18)
let panels = 12.0
let ring = (r: float, z: float, d: float, t: float): List<Kit.Box> => List.range(panels) |> List.map((k) =>
  let a = Math.pi * (k + 0.5) / panels in
  { x: r * Math.cos(a), y: spring + r * Math.sin(a), z: z, w: t, h: 2.0 * (r + t / 2.0) * Math.tan(Math.pi / panels / 2.0), d: d, roll: a })
let uprights = (x: float, z: float, d: float, t: float): List<Kit.Box> => Kit.sides |> List.map((s) => box(s * x, 0.0, z, t, spring, d))
let ribs = List.range(20.0) |> List.map((k) => 6.0 * k + 3.0)
// A lamp each side, every 8 metres.
let lamps = List.range(15.0) |> List.map((k) => 8.0 * k + 3.0)
let wall = (z: float): List<Kit.Box> => [box(0.0, Kit.door.h, z, 2.0 * Kit.door.half, high - Kit.door.h, Kit.thick), ..Kit.sides |> List.map((s) => box(s * (half + Kit.door.half) / 2.0, 0.0, z, half - Kit.door.half, high, Kit.thick))]
let scene: Scene.t = Scene.group([
  Kit.clad(Kit.concrete, Kit.grey(0.50), List.flatten([ring(half + 0.15, long / 2.0, long, 0.3), uprights(half + 0.15, long / 2.0, long, 0.3), wall(Kit.thick / 2.0), [box(0.0, 0.0, long, 2.0 * half, high, 0.2)]])),
  Kit.clad(Kit.concrete, Kit.grey(0.36), ribs |> List.concatMap((z) => List.append(ring(half - 0.05, z, 0.35, 0.16), uprights(half - 0.05, z, 0.35, 0.16)))),
  // The road, its kerbs and paint.
  Kit.clad(Kit.roofing, Kit.grey(0.17), [box(0.0, -0.1, long / 2.0, 2.0 * half, 0.1, long)]),
  Kit.clad(Kit.concrete, Kit.grey(0.42), Kit.sides |> List.map((s) => box(s * (half - 0.4), 0.0, long / 2.0, 0.8, 0.16, long))),
  Kit.painted(c(0.62, 0.60, 0.52), List.append(List.range(19.0) |> List.map((k) => box(0.0, 0.0, 5.0 + 6.0 * k, 0.13, 0.006, 3.0)), Kit.sides |> List.map((s) => box(s * (half - 1.05), 0.0, long / 2.0, 0.11, 0.006, long)))),
  // Lamps, their trunking, and pipes along the wall.
  Kit.glowing(c(1.0, 0.66, 0.26), lamps |> List.concatMap((z) => Kit.sides |> List.map((s) => { box(s * 2.75, 4.92, z, 0.36, 0.06, 1.3) with roll: s * -0.62 }))),
  Kit.clad(Kit.steel, Kit.grey(0.22), List.append(Kit.sides |> List.map((s) => { box(s * 2.86, 5.02, long / 2.0, 0.44, 0.08, long) with roll: s * -0.62 }), [1.35, 1.52] |> List.map((y) => box(0.0 - half + 0.12, y, long / 2.0, 0.09, 0.09, long)))),
  Shed.shut |> Scene.translate(v(0.0, 0.0, long - 5.0))])
let solids: List<Kit.Solid> = List.append(Kit.enclosing(half - 0.1, long), [Kit.under(box(0.0, 0.0, long - 5.0 + Shed.depth / 2.0, 2.0 * Shed.half, 1.0, Shed.depth))])
// The six lamps ahead of, and about, someone at `z`: a frame's lights are few.
let lights = (x: float, z: float): List<Light.t> =>
  let first = Math.clamp(0.0, 9.0, Math.floor((z - 3.0) / 8.0) - 1.0) in
  List.append([Light.ambient(c(0.16, 0.085, 0.03))], List.take(6.0, List.drop(first, lamps)) |> List.map((at) => Light.point(v(x, 4.3, at), sodium, 1.5, 11.0)))
let frame = (camera: Camera3D.t, x: float, z: float): Frame.t => Frame.createLit(camera, scene |> Scene.translate(v(x, 0.0, 0.0)), lights(x, z))
  |> Frame.withFog(Fog.linear(20.0, 150.0, c(0.30, 0.15, 0.04)))
