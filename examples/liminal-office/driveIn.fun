// The drive-in: a blank screen, lit, and four rows of cars left facing it.
// By the way in, a marquee a letter short, and a snack bar no one is in.
//
// One site (kit.fun): the cars and all that stands still are one model.
// driveIn.mjs makes the drive-*.png.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let noise = Building.noise
let size: Kit.Plot = { w: 46.0, d: 52.0 }

let apron = 0.02
let slab = let deep = IslandLayout.sinkOf.drive in Kit.box(0.0, 0.0 - deep, 0.0, size.w, deep + apron, size.d)
let black = grey(0.02)
let maroon = c(0.32, 0.06, 0.08)

// ---- The rows -----------------------------------------------------------------------

let rows = [15.0, 8.2, 1.4, -5.4]
let bay = 3.7
let columns = List.range(9.0) |> List.map((k) => (k - 4.0) * bay)
// A bay in four is empty, and the middle one of the last row, so you can
// walk in. None is parked quite straight.
let cars: List<Cars.Parked> = rows |> List.indexedMap((r, z) => columns |> List.indexedMap((k, x) => (k, x))
  |> List.filter((e) => let (k, _) = e in noise(500.0 + 13.0 * r + k) < 0.74 && not (r == 3.0 && k == 4.0))
  |> List.map((e) =>
    let (k, x) = e in
    let (turn, along, paint) = (noise(600.0 + 13.0 * r + k), noise(700.0 + 13.0 * r + k), noise(800.0 + 13.0 * r + k)) in
    { x: x, y: apron, z: z + 0.5 * (along - 0.5), yaw: 0.06 * (turn - 0.5) - x * 0.008, paint: Math.floor(6.0 * paint) })) |> List.flatten
// A speaker post between every two bays.
let speakers: List<(float, float)> = rows |> List.concatMap((z) => List.range(10.0) |> List.map((k) => ((k - 4.5) * bay, z + 0.6)))
let speakerPosts = speakers |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.06, 1.25, 0.06))

let rowsScene: Scene.t = Scene.group([
  Scene.group(cars |> List.map(Cars.sceneOf)),
  Kit.steel(grey(0.34), speakerPosts),
  Kit.painted(grey(0.30), speakers |> List.concatMap((e) => let (x, z) = e in [-0.13, 0.13] |> List.map((dx) => Kit.box(x + dx, 1.0, z, 0.18, 0.24, 0.13)))),
  Kit.concrete(grey(0.55), speakers |> List.map((e) => let (x, z) = e in Kit.box(x, 0.0, z, 0.42, 0.16, 0.42))),
])

// ---- The screen -----------------------------------------------------------------------

// Its face, z; how wide, how high, and how far off the ground.
let screen = { z: 21.0, w: 28.0, h: 13.5, foot: 3.6 }
let screenBase = Kit.box(0.0, 0.0, screen.z + 0.4, screen.w + 1.4, screen.foot, 0.3)
let screenScene: Scene.t =
  let edge = screen.w / 2.0 + 0.35 in
  let struts = List.range(7.0) |> List.map((k) => (k - 3.0) * 4.5) in
  let bar = (w: float, a: Vec3.t, b: Vec3.t) => Parks.beam(a, b, w, w) in
  Scene.group([
    Kit.picture(Asset.texture("drive-screen.png"), 0.0, screen.foot + screen.h / 2.0, screen.z, screen.w, screen.h),
    Kit.painted(black, List.append(
      [screen.foot - 0.35, screen.foot + screen.h - 0.35] |> List.map((y) => Kit.box(0.0, y, screen.z + 0.1, screen.w + 1.4, 0.7, 0.3)),
      [0.0 - edge, edge] |> List.map((x) => Kit.box(x, screen.foot, screen.z + 0.1, 0.7, screen.h, 0.3)))),
    Kit.clad(Finishes.fascia, c(0.20, 0.20, 0.22), [screenBase]),
    // Its back: sheet steel on a frame, propped.
    Kit.steel(grey(0.24), [Kit.box(0.0, screen.foot, screen.z + 0.3, screen.w, screen.h, 0.1), ..struts |> List.concatMap((x) =>
      [bar(0.35, v(x, 0.0, screen.z + 0.8), v(x, screen.foot + screen.h, screen.z + 0.8)), bar(0.25, v(x, 0.0, 25.5), v(x, 12.0, screen.z + 0.9))])]),
  ])

// ---- The way in ------------------------------------------------------------------------

// The snack bar, its middle at (x, z): lit, shutter up, no one there; the
// projector's box on its roof.
let bar = { x: 13.0, z: -14.0 }
let barSolid = Kit.box(bar.x, 0.0, bar.z, 9.0, 3.3, 6.0)
let barScene: Scene.t =
  let front = bar.z - 3.0 in
  Scene.group([
    Kit.clad(Finishes.splitface, c(0.44, 0.40, 0.33), [
      Kit.box(bar.x, 0.0, bar.z, 9.0, 1.0, 6.0), Kit.box(bar.x, 2.4, bar.z, 9.0, 0.9, 6.0), Kit.box(bar.x, 0.9, bar.z + 2.6, 8.0, 1.6, 0.4),
      Kit.box(bar.x - 4.1, 0.9, bar.z, 0.8, 1.6, 6.0), Kit.box(bar.x + 4.1, 0.9, bar.z, 0.8, 1.6, 6.0), Kit.box(bar.x + 1.0, 3.7, bar.z + 1.0, 3.6, 2.0, 3.2)]),
    Kit.clad(Finishes.fascia, maroon, [Kit.box(bar.x, 3.3, bar.z - 0.4, 10.2, 0.45, 7.6)]),
    Kit.picture(Asset.texture("gas-shelves.png"), bar.x, 1.72, bar.z + 2.38, 7.4, 1.4),
    Kit.painted(grey(0.45), [Kit.box(bar.x, 0.98, front - 0.1, 7.6, 0.06, 0.6)]),
    Kit.glowing(c(0.95, 0.97, 0.88), [-2.0, 2.0] |> List.map((dx) => Kit.box(bar.x + dx, 2.36, bar.z - 1.0, 1.6, 0.04, 0.24))),
    Kit.painted(black, [Kit.box(bar.x, 3.75, front - 0.9, 5.8, 1.5, 0.12)]),
    Kit.picture(Asset.texture("drive-snacks.png"), bar.x, 4.5, front - 0.97, 5.6, 1.4),
    // The projector's port, still lit, toward the screen.
    Kit.glowing(c(0.9, 0.95, 1.0), [Kit.box(bar.x + 1.0, 4.8, bar.z + 2.61, 0.34, 0.26, 0.05)]),
  ])

let marquee = { x: -11.0, z: -14.0 }
let marqueePosts = [-2.4, 2.4] |> List.map((dx) => Kit.box(marquee.x + dx, 0.0, marquee.z, 0.3, 8.6, 0.3))
let marqueeScene: Scene.t = Scene.group([
  Kit.steel(grey(0.24), marqueePosts),
  Kit.steel(maroon, [Kit.box(marquee.x, 3.0, marquee.z, 7.2, 3.1, 0.5), Kit.box(marquee.x, 6.1, marquee.z, 8.2, 2.2, 0.55)]),
  Kit.picture(Asset.texture("drive-marquee.png"), marquee.x, 4.55, marquee.z - 0.26, 6.6, 2.8),
  Kit.picture(Asset.texture("drive-starlite.png"), marquee.x, 7.2, marquee.z - 0.29, 7.8, 1.95),
])

// ---- The site ------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([
  Kit.clad(Finishes.asphalt, grey(0.62), [slab]), rowsScene, screenScene, barScene, marqueeScene,
]))
// Under each car, and at the walls' feet; then runs down the screen's skirt.
let marks: Scene.t = Scene.group([
  Kit.stains(Asset.texture("gas-shade.png"), List.append(
    [Kit.laid(bar.x, apron + 0.008, bar.z, 11.5, 8.5, 0.0), Kit.laid(0.0, apron + 0.008, screen.z, screen.w + 3.0, 2.4, 0.0)],
    cars |> List.map((p) => Kit.laid(p.x, apron + 0.012, p.z, Cars.shadow.w, Cars.shadow.d, p.yaw)))),
  Kit.stains(Asset.texture("gas-oil.png"), List.range(14.0) |> List.map((k) =>
    let s = 0.8 + 2.0 * noise(900.0 + k) in
    Kit.laid(36.0 * (noise(920.0 + k) - 0.5), apron + 0.004 + 0.0002 * k, 44.0 * (noise(940.0 + k) - 0.6), s, s, k))),
  Kit.stains(Asset.texture("gas-drip.png"), [-7.3, 7.3] |> List.map((x) => Kit.hung(x, screen.foot - 0.35, screen.z + 0.24, 14.6, 2.8))),
])
let solids: List<Parks.Turned> = List.flatten([[slab, screenBase, barSolid], marqueePosts, speakerPosts, cars |> List.map(Cars.solidOf)])
// The screen lights the rows, and its glow comes back off them; the marquee and the bar what is by them.
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 9.0, z: 14.0, r: 0.7, g: 0.8, b: 1.0, intensity: 1.6, range: 30.0 },
  { x: 0.0, y: 6.5, z: -14.0, r: 0.75, g: 0.82, b: 1.0, intensity: 1.3, range: 26.0 },
  { x: marquee.x, y: 5.0, z: marquee.z - 3.5, r: 1.0, g: 0.5, b: 0.65, intensity: 0.9, range: 13.0 },
  { x: bar.x, y: 2.4, z: bar.z - 4.5, r: 1.0, g: 0.86, b: 0.62, intensity: 1.1, range: 11.0 },
]
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: (_) => Scene.group([]), solids: solids, lights: lights, view: (0.0, -32.0, 0.0, 0.08) }
