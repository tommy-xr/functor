// The second shed: a warehouse, stacked to its roof. Tape on the floor marks
// where the shed's walls should be.

let v = Vec3.make
let c = Color.rgb
let box = Kit.box

let half = 17.0
let deep = 52.0
let high = 11.0
// Racks: rows along z either side of a middle aisle, in bays, on levels.
let rows = [3.4, 7.6, 11.8, 15.9]
let start = 6.0
let bays = 14.0
let bay = 3.0
let levels = [0.12, 2.3, 4.5, 6.7]
let rackDepth = 1.2
let end = start + bay * bays
let cold = c(0.80, 0.90, 1.0)
// 0 to 1, by place.
let noise = (n: float): float => let x = Math.sin(n * 12.9898) * 43758.547 in x - Math.floor(x)

let all = Kit.sides |> List.concatMap((s) => rows |> List.map((x) => s * x))
let uprights = all |> List.concatMap((x) => List.range(bays + 1.0) |> List.concatMap((k) => Kit.sides |> List.map((s) => box(x + s * rackDepth / 2.0, 0.0, start + bay * k, 0.09, 8.6, 0.09))))
let beams = all |> List.concatMap((x) => levels |> List.concatMap((y) => Kit.sides |> List.map((s) => box(x + s * rackDepth / 2.0, y - 0.11, (start + end) / 2.0, 0.05, 0.11, end - start))))
let shelves = all |> List.concatMap((x) => levels |> List.map((y) => box(x, y - 0.03, (start + end) / 2.0, rackDepth, 0.03, end - start)))
// Two boxes a bay on every level; some gone.
let boxes = all |> List.concatMap((x) => List.indexedMap((l, y) => (l, y), levels) |> List.concatMap((e) => let (l, y) = e in
  List.range(2.0 * bays) |> List.concatMap((k) =>
    let n = noise(x * 7.1 + 31.0 * l + 1.7 * k) in
    if n < 0.14 then [] else
      [(n, box(x + 0.12 * (n - 0.5), y, start + bay * (k + 0.5) / 2.0, 0.80 + 0.3 * noise(n * 9.0), 0.65 + 0.95 * noise(n * 5.0), 0.95 + 0.3 * noise(n * 3.0)))])))
let shade = (n: float): float => Math.floor(noise(n * 77.0) * 3.0)
let cartons = (k: float): List<Kit.Box> => boxes |> List.filter((e) => let (n, _) = e in shade(n) == k) |> List.map((e) => let (_, b) = e in b)
let bulbs = [5.0, 17.0, 29.0, 41.0]
let tape = [box(0.0, 0.0, Shed.depth, 2.0 * Shed.half, 0.006, 0.07), ..Kit.sides |> List.map((s) => box(s * Shed.half, 0.0, Shed.depth / 2.0, 0.07, 0.006, Shed.depth))]
let scene: Scene.t = Scene.group([
  Kit.clad(Kit.block, Kit.grey(0.42), Kit.walls(half, deep, high)),
  Kit.clad(Kit.concrete, Kit.grey(0.40), [box(0.0, -0.1, deep / 2.0, 2.0 * half, 0.1, deep)]),
  Kit.clad(Kit.steel, Kit.grey(0.20), [box(0.0, high, deep / 2.0, 2.0 * half, 0.1, deep), ..List.range(9.0) |> List.map((k) => box(0.0, high - 0.5, 3.0 + 6.0 * k, 2.0 * half, 0.5, 0.2))]),
  Kit.clad(Kit.steel, c(0.12, 0.20, 0.42), uprights), Kit.clad(Kit.steel, c(0.72, 0.26, 0.05), beams), Kit.painted(c(0.30, 0.24, 0.16), shelves),
  Kit.clad(Kit.concrete, c(0.52, 0.36, 0.20), cartons(0.0)), Kit.clad(Kit.concrete, c(0.42, 0.29, 0.17), cartons(1.0)), Kit.clad(Kit.concrete, c(0.56, 0.44, 0.29), cartons(2.0)),
  Kit.painted(c(0.80, 0.60, 0.06), tape),
  // Lamps over each aisle.
  Kit.painted(Kit.grey(0.08), bulbs |> List.concatMap((z) => [-9.7, 0.0, 9.7] |> List.map((x) => box(x, 9.2, z, 0.5, 0.3, 1.7)))),
  Kit.glowing(cold, bulbs |> List.concatMap((z) => [-9.7, 0.0, 9.7] |> List.map((x) => box(x, 9.17, z, 0.42, 0.03, 1.6)))),
  Furniture.chair |> Scene.translate(v(0.0, 0.0, deep - 3.0))])
let solids: List<Kit.Solid> = List.flatten([Kit.enclosing(half, deep), all |> List.map((x) => Kit.under(box(x, 0.0, (start + end) / 2.0, rackDepth, 1.0, end - start))), [Kit.under(box(0.0, 0.0, deep - 3.0, 0.4, 1.0, 0.4))]])
let lights = (x: float): List<Light.t> => List.append([Light.ambient(c(0.11, 0.13, 0.17)), Light.directional(v(0.25, -1.0, 0.35), cold, 0.35)],
  bulbs |> List.map((z) => Light.point(v(x, 8.6, z), cold, 1.7, 17.0)))
let frame = (camera: Camera3D.t, x: float): Frame.t => Frame.createLit(camera, scene |> Scene.translate(v(x, 0.0, 0.0)), lights(x)) |> Frame.withFog(Fog.linear(25.0, 90.0, c(0.05, 0.06, 0.08)))
