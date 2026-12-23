// The house's street side (exterior.fun's `Street`): the facade in siding up
// to the eaves, a gable, a porch with four posts and two rocking chairs, a
// porch light, a picket fence with a gate, a front path and lawns. Not
// baked, and not hashed into the house bakes.

open Layout
open Building

// A house's colours (`trim`: casings, posts, rails and fence), and whether a
// light is on in its attic (which has no stair up to it).
type Look = { siding: Color.t, trim: Color.t, roof: Hours.Rgb, shutter: Color.t, attic: bool }

let ochre = { siding: rgb(124.0, 108.0, 76.0), trim: rgb(190.0, 186.0, 176.0), roof: { r: 0.275, g: 0.212, b: 0.188 }, shutter: rgb(48.0, 60.0, 52.0), attic: false }
let magenta = { siding: rgb(132.0, 96.0, 110.0), trim: rgb(196.0, 190.0, 186.0), roof: { r: 0.235, g: 0.212, b: 0.275 }, shutter: rgb(56.0, 50.0, 66.0), attic: true }

let lawn = Finishes.on(Finishes.turf, rgb(86.0, 114.0, 64.0))
let paving = rgb(132.0, 126.0, 118.0)
let chairWood = rgb(70.0, 50.0, 36.0)
let deck = Finishes.on(Finishes.clapboard, rgb(116.0, 108.0, 98.0))
let brick = Finishes.on(Finishes.splitface, rgb(120.0, 72.0, 58.0))
let foundation = Finishes.on(Finishes.splitface, rgb(120.0, 118.0, 114.0))
let paneDark = rgb(22.0, 27.0, 34.0)

let street = Exterior.street
let box = Exterior.box

let half = Exterior.halfOf
let painted = (c: Color.t): Finishes.Surface => Finishes.on(Finishes.stucco, c)

// ---- The roof ----------------------------------------------------------------------

// A pitched roof along z: its eaves at the top storey's slab, rising `pitch`
// a metre, `over` past the side walls and `rake` past the front and back.
let pitch = 0.55
let over = 0.5
let rake = 0.45
let roofThick = 0.14
let angle = Math.atan2(pitch, 1.0)
let eaveOf = (l: Layout): float => l.levels * l.storey
// From the ridge line to a side wall's outer face.
let spanOf = (l: Layout): float => (l.footprint.x1 - l.footprint.x0) / 2.0 + half(l)
let ridgeOf = (l: Layout): float => eaveOf(l) + spanOf(l) * pitch
// A board lying along a roof slope (`side` -1 west, 1 east), from its eave to
// the ridge: `h` thick, its middle `lift` out from the slope's underside,
// over [z0, z1].
let along = (l: Layout, side: float, lift: float, h: float, z0: float, z1: float): Exterior.Slope =>
  let f = l.footprint in
  let run = spanOf(l) + over in
  let (c, s) = (Math.cos(angle), Math.sin(angle)) in
  { x: (f.x0 + f.x1) / 2.0 + side * (run / 2.0 + lift * s), y: ridgeOf(l) - run / 2.0 * pitch + lift * c, z: (z0 + z1) / 2.0,
    w: run / c + roofThick * pitch, h: h, d: z1 - z0, pitch: 0.0, roll: 0.0 - side * angle }
// Courses of shingles down a slope `length` long, as lapped strips: each
// one's lower edge kicked up over the next, so they run along the eaves
// whichever way the house faces (a finish's texture is mapped by the world's
// axes). `at(t, wide, past)` is the strip `wide` deep, centred `t` metres down
// and `past` longer than its deck; neighbours differ, so their ends don't
// share a plane.
let exposure = 0.28
let kick = 0.05
let shingled = (exposure: float, length: float, look: Look, at: (float, float, float) => Exterior.Slope): List<(Exterior.Slope, Finishes.Surface)> =>
  let n = Math.round(length / exposure) in
  let c = look.roof in
  List.range(n) |> List.map((k) =>
    let tone = 0.85 + 0.3 * noise(k + length) in
    (at((k + 0.5) * length / n, length / n + 0.05, 0.02 + 0.01 * Math.mod(k, 2.0)), painted(Color.rgb(tone * c.r, tone * c.g, tone * c.b))))
let strip = 0.03
// The strips on slope `side`, over [z0, z1].
let coursesOf = (l: Layout, look: Look, exposure: float, side: float, z0: float, z1: float): List<(Exterior.Slope, Finishes.Surface)> =>
  let (c, s) = (Math.cos(angle), Math.sin(angle)) in
  let lift = roofThick + strip / 2.0 in
  shingled(exposure, (spanOf(l) + over) / c, look, (t, wide, past) =>
    { x: (l.footprint.x0 + l.footprint.x1) / 2.0 + side * (t * c + lift * s), y: ridgeOf(l) - t * s + lift * c, z: (z0 + z1) / 2.0,
      w: wide, h: strip, d: z1 - z0 + past, pitch: 0.0, roll: side * (kick - angle) })
// Its slopes: shingles on a deck over a painted soffit, a rake board along
// each edge.
let roofOf = (l: Layout, look: Look, exposure: float): List<(Exterior.Slope, Finishes.Surface)> =>
  let z0 = l.footprint.z0 - half(l) - rake in
  let z1 = l.footprint.z1 + half(l) + rake in
  let trim = painted(look.trim) in
  [-1.0, 1.0] |> List.concatMap((side) => List.append(coursesOf(l, look, exposure, side, z0, z1), [
    (along(l, side, roofThick / 2.0, roofThick, z0, z1), painted(Hours.color(look.roof))),
    (along(l, side, -0.02, 0.04, z0 + 0.02, z1 - 0.02), trim),
    (along(l, side, 0.0, 0.22, z0 - 0.03, z0 + 0.01), trim),
    (along(l, side, 0.0, 0.22, z1 - 0.01, z1 + 0.03), trim),
  ]))
// The gable ends' siding, in courses stepped up under the slopes: a course's
// top corners hide inside the roof's thickness.
let siding = 0.15
let shellSiding = 0.19
let gableEndsOf = (l: Layout, course: float): List<Exterior.Box> =>
  let f = l.footprint in
  let mid = (f.x0 + f.x1) / 2.0 in
  List.range(Math.ceil(spanOf(l) * pitch / course)) |> List.concatMap((k) =>
    let y = eaveOf(l) + k * course in
    let w = spanOf(l) - ((k + 1.0) * course - siding) / pitch in
    let top = Math.min(y + course, ridgeOf(l)) in
    if w <= 0.0 then [] else [box(mid - w, y, f.z0 - half(l), mid + w, top, f.z0), box(mid - w, y, f.z1, mid + w, top, f.z1 + half(l))])
// The ridge's cap, a gutter along each eave, and a downspout at each corner.
let gutterY = (l: Layout): float => eaveOf(l) - over * pitch
let guttersOf = (l: Layout): List<Exterior.Box> =>
  let f = l.footprint in
  let (z0, z1) = (f.z0 - half(l) - rake, f.z1 + half(l) + rake) in
  let y = gutterY(l) in
  let (w0, w1) = (f.x0 - half(l), f.x1 + half(l)) in
  List.flatten([
    [box(w0 - over - 0.12, y - 0.02, z0, w0 - over + 0.01, y + 0.1, z1), box(w1 + over - 0.01, y - 0.02, z0, w1 + over + 0.12, y + 0.1, z1)],
    [f.z0 + 0.3, f.z1 - 0.3] |> List.concatMap((z) => [
      box(w0 - 0.1, street, z - 0.04, w0 - 0.02, y - 0.12, z + 0.04), box(w0 - over - 0.08, y - 0.12, z - 0.04, w0 - 0.02, y, z + 0.04),
      box(w1 + 0.02, street, z - 0.04, w1 + 0.1, y - 0.12, z + 0.04), box(w1 + 0.02, y - 0.12, z - 0.04, w1 + over + 0.08, y, z + 0.04)]),
  ])
let ridgeCapOf = (l: Layout): Exterior.Box =>
  let f = l.footprint in
  let mid = (f.x0 + f.x1) / 2.0 in
  let y = ridgeOf(l) + roofThick / Math.cos(angle) in
  box(mid - 0.12, y - 0.1, f.z0 - half(l) - rake, mid + 0.12, y + 0.02, f.z1 + half(l) + rake)
// A brick chimney through the east slope, with a stone cap.
let chimneyOf = (l: Layout): Exterior.Box =>
  let f = l.footprint in
  let x = f.x0 + 0.72 * (f.x1 - f.x0) in
  let z = f.z0 + 0.62 * (f.z1 - f.z0) in
  box(x - 0.45, eaveOf(l), z - 0.32, x + 0.45, ridgeOf(l) + 0.7, z + 0.32)

// ---- Windows and doors ----------------------------------------------------------------

// A window on side `side`'s face, [lo, hi] along it and [y0, y1] up. `blind`:
// only a dark pane on the wall, with no room behind it.
type Light = { side: Side, lo: float, hi: float, y0: float, y1: float, blind: bool }
let realLights = (l: Layout): List<Light> => l.windows |> List.map((w) =>
  let y = roomAt(l, w.room).level * l.storey in
  { side: w.side, lo: w.at - w.width / 2.0, hi: w.at + w.width / 2.0, y0: y + w.sill, y1: y + w.head, blind: false })
// The windows no room has, as (side, level, at, width): they square up each
// face from the street. Indoors those walls are bare.
let blindSpots = [
  (South, 0.0, 6.1, 1.2), (South, 0.0, 8.5, 1.2), (South, 1.0, 2.2, 1.2), (South, 1.0, 8.8, 1.2),
  (West, 0.0, 2.0, 1.0), (West, 0.0, 9.8, 1.2), (West, 1.0, 2.0, 1.0), (West, 1.0, 5.8, 1.2), (West, 1.0, 9.8, 1.2),
  (East, 0.0, 9.8, 1.2), (East, 1.0, 2.4, 1.0), (East, 1.0, 10.2, 1.0),
  (North, 0.0, 2.6, 1.2), (North, 1.0, 2.6, 1.2), (North, 1.0, 6.6, 1.2),
]
let blindLights = (l: Layout): List<Light> => blindSpots |> List.map((e) =>
  let (s, level, at, w) = e in
  let y = level * l.storey in
  { side: s, lo: at - w / 2.0, hi: at + w / 2.0, y0: y + 0.9, y1: y + 2.1, blind: true })
// The attic's, high in the front gable.
let atticLight = (l: Layout): Light =>
  let mid = (l.footprint.x0 + l.footprint.x1) / 2.0 in
  { side: South, lo: mid - 0.4, hi: mid + 0.4, y0: eaveOf(l) + 0.75, y1: eaveOf(l) + 1.65, blind: true }
let paneOf = (l: Layout, w: Light): Exterior.Box => Facade.onFace(l, w.side, w.lo, w.hi, w.y0, w.y1, 0.0, 0.02)

// Its casing: jambs, a head under a drip cap, a sill on an apron; and its two
// sashes, meeting halfway, the upper one split. A real window's sashes sit
// back in the wall.
let casing = 0.11
let casingOf = (l: Layout, w: Light): List<Exterior.Box> =>
  let (s0, s1) = if w.blind then (0.02, 0.035) else (-0.06, -0.03) in
  List.append(frameOf(l, w), sashesOf(l, w, s0, s1))
let sashesOf = (l: Layout, w: Light, s0: float, s1: float): List<Exterior.Box> =>
  let at = (u0: float, u1: float, y0: float, y1: float, d0: float, d1: float) => Facade.onFace(l, w.side, u0, u1, y0, y1, d0, d1) in
  let (u, y) = ((w.lo + w.hi) / 2.0, (w.y0 + w.y1) / 2.0) in
  [
    at(w.lo, w.hi, y - 0.03, y + 0.03, s0, s1), at(u - 0.015, u + 0.015, y + 0.03, w.y1, s0, s1),
    at(w.lo, w.lo + 0.05, w.y0, w.y1, s0, s1), at(w.hi - 0.05, w.hi, w.y0, w.y1, s0, s1),
    at(w.lo + 0.05, w.hi - 0.05, w.y0, w.y0 + 0.06, s0, s1), at(w.lo + 0.05, w.hi - 0.05, w.y1 - 0.05, w.y1, s0, s1),
  ]
let frameOf = (l: Layout, w: Light): List<Exterior.Box> =>
  let at = (u0: float, u1: float, y0: float, y1: float, d: float) => Facade.onFace(l, w.side, u0, u1, y0, y1, 0.0, d) in
  [
    at(w.lo - casing, w.lo, w.y0, w.y1, 0.05), at(w.hi, w.hi + casing, w.y0, w.y1, 0.05),
    at(w.lo - 0.14, w.hi + 0.14, w.y1, w.y1 + 0.13, 0.06), at(w.lo - 0.18, w.hi + 0.18, w.y1 + 0.13, w.y1 + 0.16, 0.1),
    at(w.lo - 0.16, w.hi + 0.16, w.y0 - 0.05, w.y0, 0.11), at(w.lo - casing, w.hi + casing, w.y0 - 0.15, w.y0 - 0.05, 0.03),
  ]
// A shell's window: a plainer casing, and the sashes' meeting rail and
// upper muntin.
let shellCasingOf = (l: Layout, w: Light): List<Exterior.Box> =>
  let at = (u0: float, u1: float, y0: float, y1: float, d: float) => Facade.onFace(l, w.side, u0, u1, y0, y1, 0.0, d) in
  [
    at(w.lo - casing, w.lo, w.y0, w.y1, 0.05), at(w.hi, w.hi + casing, w.y0, w.y1, 0.05),
    at(w.lo - 0.16, w.hi + 0.16, w.y1, w.y1 + 0.16, 0.08), at(w.lo - 0.13, w.hi + 0.13, w.y0 - 0.15, w.y0, 0.08),
  ]
let shellSashOf = (l: Layout, w: Light, d: float): List<Exterior.Box> =>
  let (u, y) = ((w.lo + w.hi) / 2.0, (w.y0 + w.y1) / 2.0) in
  [Facade.onFace(l, w.side, w.lo, w.hi, y - 0.03, y + 0.03, 0.0, d), Facade.onFace(l, w.side, u - 0.015, u + 0.015, y + 0.03, w.y1, 0.0, d)]
// Its real windows are opaque panels, proud of its walls: their sashes go in front.
let shellSashesOf = (l: Layout): List<Exterior.Box> => realLights(l) |> List.concatMap((w) => shellSashOf(l, w, 0.225))
// A pair of shutters: each a frame with a middle rail, on a panel set back
// in it; and the slats, for close by.
let shutterWide = 0.38
let leavesOf = (w: Light): List<(float, float)> =>
  [(w.lo - casing - 0.02 - shutterWide, w.lo - casing - 0.02), (w.hi + casing + 0.02, w.hi + casing + 0.02 + shutterWide)]
let shuttersOf = (l: Layout, w: Light): List<Exterior.Box> => leavesOf(w) |> List.concatMap((leaf) =>
  let (a, b) = leaf in
  let m = (w.y0 + w.y1) / 2.0 in
  let at = (u0: float, u1: float, y0: float, y1: float, d: float) => Facade.onFace(l, w.side, u0, u1, y0, y1, 0.0, d) in
  [at(a, b, w.y0, w.y1, 0.02), at(a, a + 0.05, w.y0, w.y1, 0.05), at(b - 0.05, b, w.y0, w.y1, 0.05),
   at(a + 0.05, b - 0.05, w.y0, w.y0 + 0.07, 0.05), at(a + 0.05, b - 0.05, m - 0.03, m + 0.03, 0.05), at(a + 0.05, b - 0.05, w.y1 - 0.06, w.y1, 0.05)])
let slatsOf = (l: Layout, w: Light): List<Exterior.Box> => leavesOf(w) |> List.concatMap((leaf) =>
  let (a, b) = leaf in
  let n = 14.0 in
  List.range(n) |> List.map((k) =>
    let y = w.y0 + 0.07 + (k + 0.5) * (w.y1 - w.y0 - 0.13) / n in Facade.onFace(l, w.side, a + 0.05, b - 0.05, y - 0.02, y + 0.02, 0.0, 0.035)))
let shellShuttersOf = (l: Layout, w: Light): List<Exterior.Box> =>
  leavesOf(w) |> List.map((leaf) => let (a, b) = leaf in Facade.onFace(l, w.side, a, b, w.y0, w.y1, 0.0, 0.045))
// A frame round each outside door.
let doorCasings = (l: Layout): List<Exterior.Box> => Facade.sides |> List.concatMap((s) =>
  openingsIn(l, 0.0, s) |> List.filter((h) => h.bottom <= 0.0) |> List.concatMap((h) => [
    Facade.onFace(l, s, h.lo - casing, h.lo, street, h.top, 0.0, 0.05), Facade.onFace(l, s, h.hi, h.hi + casing, street, h.top, 0.0, 0.05),
    Facade.onFace(l, s, h.lo - 0.14, h.hi + 0.14, h.top, h.top + 0.16, 0.0, 0.06), Facade.onFace(l, s, h.lo - 0.18, h.hi + 0.18, h.top + 0.16, h.top + 0.2, 0.0, 0.1)]))

// ---- The walls' trim ---------------------------------------------------------------------

// Block showing under the siding, broken at the doors.
let foundationOf = (l: Layout): List<Exterior.Box> => Facade.sides |> List.concatMap((s) =>
  let (s0, s1) = Facade.spanOf(l, s) in
  let doors = openingsIn(l, 0.0, s) |> List.filter((h) => h.bottom <= 0.0) in
  let wrap = if s == South || s == North then 0.03 else 0.0 in
  Facade.runs(s0 - wrap, s1 + wrap, street, 0.24, doors, casing) |> List.map((r) => let (u0, u1) = r in Facade.onFace(l, s, u0, u1, street, 0.24, 0.0, 0.03)))
// A board up each corner, and one round the top of the walls.
let wallTrimOf = (l: Layout): List<Exterior.Box> => Facade.sides |> List.concatMap((s) =>
  let (s0, s1) = Facade.spanOf(l, s) in
  let top = eaveOf(l) in
  let wrap = if s == South || s == North then 0.04 else 0.0 in
  [Facade.onFace(l, s, s0 - wrap, s0 + 0.12, 0.24, top - 0.2, 0.0, 0.04), Facade.onFace(l, s, s1 - 0.12, s1 + wrap, 0.24, top - 0.2, 0.0, 0.04),
   Facade.onFace(l, s, s0 - wrap - 0.01, s1 + wrap + 0.01, top - 0.2, top + 0.02, 0.0, 0.05)])

// ---- The porch -----------------------------------------------------------------------------

// The porch: the entrance's outside room. Its ceiling (the street side's
// canopy) runs the facade's width just over the front door, on a beam and
// four posts along its front edge.
let porchRectOf = (l: Layout): Rect =>
  Exterior.entranceDoorOf(l) |> Option.map((d) => roomAt(l, d.a).rect) |> Option.defaultValue(rect(0.0, 0.0, 0.0, 0.0))
let porchTop = 2.62
let porchRoofOf = (l: Layout): Exterior.Box =>
  let p = porchRectOf(l) in
  box(p.x0 - half(l) - 0.2, porchTop, p.z0 - 0.3, p.x1 + half(l) + 0.2, porchTop + 0.15, p.z1 - half(l))
// The shingled lean-to over it, up to the wall under the upstairs sills, and
// the siding closing its ends.
let leanRise = 0.5
let leanOf = (l: Layout): Exterior.Slope =>
  let c = porchRoofOf(l) in
  let a = Math.atan2(leanRise, c.z1 - c.z0) in
  let run = c.z1 - c.z0 + 0.12 in
  { x: (c.x0 + c.x1) / 2.0, y: c.y1 + leanRise / 2.0 + 0.03, z: (c.z0 + c.z1) / 2.0 - 0.06, w: c.x1 - c.x0 + 0.2, h: 0.1, d: run / Math.cos(a), pitch: 0.0 - a, roll: 0.0 }
let leanCoursesOf = (l: Layout, look: Look, exposure: float): List<(Exterior.Slope, Finishes.Surface)> =>
  let s = leanOf(l) in
  let a = 0.0 - s.pitch in
  let lift = (s.h + strip) / 2.0 in
  shingled(exposure, s.d, look, (t, wide, past) =>
    let u = s.d / 2.0 - t in
    { s with y: s.y + u * Math.sin(a) + lift * Math.cos(a), z: s.z + u * Math.cos(a) - lift * Math.sin(a), w: s.w + past, h: strip, d: wide, pitch: kick - a })
let leanEndsOf = (l: Layout): List<Exterior.Box> =>
  let c = porchRoofOf(l) in
  let n = 10.0 in
  List.range(n) |> List.concatMap((k) =>
    let z0 = c.z0 + (c.z1 - c.z0) * k / n in
    let (y0, y1) = (c.y1 + leanRise * k / n, c.y1 + leanRise * (k + 1.0) / n) in
    [box(c.x0, y0, z0, c.x0 + 0.06, y1, c.z1), box(c.x1 - 0.06, y0, z0, c.x1, y1, c.z1)])
let postsOf = (l: Layout): List<Exterior.Box> =>
  let p = porchRectOf(l) in
  let z = p.z0 + 0.1 in
  List.range(4.0) |> List.map((k) =>
    let x = p.x0 + 0.2 + k * (p.x1 - p.x0 - 0.4) / 3.0 in
    box(x - 0.07, street, z - 0.07, x + 0.07, porchTop, z + 0.07))
// Each post's plinth and capital, and the beam they carry.
let postTrimOf = (l: Layout): List<Exterior.Box> =>
  let c = porchRoofOf(l) in
  let z = porchRectOf(l).z0 + 0.1 in
  List.append(postsOf(l) |> List.concatMap((b) => [
      box(b.x0 - 0.04, street, b.z0 - 0.04, b.x1 + 0.04, 0.2, b.z1 + 0.04), box(b.x0 - 0.02, 0.2, b.z0 - 0.02, b.x1 + 0.02, 0.24, b.z1 + 0.02),
      box(b.x0 - 0.02, porchTop - 0.32, b.z0 - 0.02, b.x1 + 0.02, porchTop - 0.28, b.z1 + 0.02), box(b.x0 - 0.04, porchTop - 0.28, b.z0 - 0.04, b.x1 + 0.04, porchTop - 0.2, b.z1 + 0.04)]),
    [box(c.x0 + 0.1, porchTop - 0.2, z - 0.06, c.x1 - 0.1, porchTop, z + 0.06)])
// The railing: along the front past the first bay (the way in), and down
// both ends to the wall; as (x0, z0, x1, z1).
let railRuns = (l: Layout): List<(float, float, float, float)> =>
  let p = porchRectOf(l) in
  let z = p.z0 + 0.1 in
  let x = (k: float) => p.x0 + 0.2 + k * (p.x1 - p.x0 - 0.4) / 3.0 in
  let g = 0.07 in
  let back = p.z1 - half(l) in
  [(x(1.0) + g, z, x(2.0) - g, z), (x(2.0) + g, z, x(3.0) - g, z), (x(0.0), z + g, x(0.0), back), (x(3.0), z + g, x(3.0), back)]
let railsOf = (l: Layout): List<Exterior.Box> => railRuns(l) |> List.concatMap((r) =>
  let (x0, z0, x1, z1) = r in
  let bar = (y0: float, y1: float, t: float) => if z0 == z1 then box(x0, y0, z0 - t, x1, y1, z0 + t) else box(x0 - t, y0, z0, x0 + t, y1, z1) in
  [bar(0.84, 0.9, 0.045), bar(0.8, 0.84, 0.025), bar(0.1, 0.16, 0.025)])
let balustersOf = (l: Layout): List<Exterior.Box> => railRuns(l) |> List.concatMap((r) =>
  let (x0, z0, x1, z1) = r in
  let n = Math.floor((x1 - x0 + z1 - z0) / 0.13) in
  List.range(n) |> List.map((k) =>
    let t = (k + 0.5) / n in
    let (x, z) = (x0 + (x1 - x0) * t, z0 + (z1 - z0) * t) in box(x - 0.015, 0.16, z - 0.015, x + 0.015, 0.8, z + 0.015)))
// The deck's boards, on the apron.
let deckOf = (l: Layout): Exterior.Box =>
  let p = porchRectOf(l) in box(p.x0 - 0.1, street, p.z0 - 0.05, p.x1 + 0.1, street + 0.015, p.z1 - half(l))
// Two rocking chairs facing the street: a slatted back and seat, arms on
// four legs, two rockers.
let chairAt = (x: float, z: float): List<Exterior.Box> => List.flatten([
  List.range(4.0) |> List.map((k) => box(x - 0.24, 0.4, z - 0.24 + 0.12 * k, x + 0.24, 0.42, z - 0.14 + 0.12 * k)),
  List.range(5.0) |> List.map((k) => let u = x - 0.2 + 0.1 * k in box(u - 0.025, 0.46, z + 0.22, u + 0.025, 1.08, z + 0.24)),
  [box(x - 0.25, 1.08, z + 0.21, x + 0.25, 1.16, z + 0.25), box(x - 0.25, 0.46, z + 0.21, x + 0.25, 0.5, z + 0.25)],
  [x - 0.27, x + 0.27] |> List.concatMap((u) => [
    box(u - 0.02, 0.02, z - 0.23, u + 0.02, 0.62, z - 0.19), box(u - 0.02, 0.02, z + 0.21, u + 0.02, 1.12, z + 0.25),
    box(u - 0.04, 0.62, z - 0.27, u + 0.04, 0.65, z + 0.25), box(u - 0.02, street, z - 0.38, u + 0.02, 0.02, z + 0.4)]),
])
let chairsOf = (l: Layout): List<(float, float)> =>
  let p = porchRectOf(l) in [(p.x0 + 5.4, p.z0 + 1.4), (p.x0 + 6.6, p.z0 + 1.4)]

// The front yard: a picket fence `yard` metres out from the facade, `side`
// metres past each side of the footprint, with a gate where the path from
// the front door meets it; the path runs on to the road.
let yard = 6.0
let side = 3.0
let road = 9.0
type Gate = { lo: float, hi: float }
let gateOf = (l: Layout): Gate =>
  let e = Exterior.entranceOf(l) in { lo: e.lo - 0.1, hi: e.hi + 0.1 }
let fenceZ = (l: Layout): float => l.footprint.z0 - yard
// Pickets every 0.25 m, two rails, each side of the gate.
let fenceRuns = (l: Layout): List<(float, float)> =>
  let f = l.footprint in
  let g = gateOf(l) in [(f.x0 - side, g.lo), (g.hi, f.x1 + side)]
let picketsOf = (l: Layout): List<Exterior.Box> =>
  let z = fenceZ(l) in
  fenceRuns(l) |> List.concatMap((run) =>
    let (x0, x1) = run in
    let n = Math.floor((x1 - x0) / 0.25) in
    List.flatten([
      List.range(n) |> List.map((k) =>
        let x = x0 + 0.125 + k * (x1 - x0) / n in box(x - 0.035, street, z - 0.02, x + 0.035, 0.95, z + 0.02)),
      [box(x0, 0.3, z + 0.02, x1, 0.36, z + 0.05), box(x0, 0.7, z + 0.02, x1, 0.76, z + 0.05)],
    ]))
// The path, front door to road; lawns round the house, inside the fence.
let pathOf = (l: Layout): Exterior.Box =>
  let g = gateOf(l) in
  let p = porchRectOf(l) in
  box(g.lo, street - 0.02, l.footprint.z0 - road, g.hi, street, p.z0)
let lawnsOf = (l: Layout): List<Exterior.Box> =>
  let f = l.footprint in
  let g = gateOf(l) in
  let p = porchRectOf(l) in
  let z = fenceZ(l) in
  let y0 = street - 0.02 in
  [
    box(f.x0 - side, y0, z, g.lo, street, p.z0),
    box(g.hi, y0, z, f.x1 + side, street, p.z0),
    box(f.x0 - side, y0, p.z0, f.x0, street, f.z1 + 2.0),
    box(f.x1, y0, p.z0, f.x1 + side, street, f.z1 + 2.0),
    box(f.x0, y0, f.z1, f.x1, street, f.z1 + 2.0),
  ]

// The porch light's glow, round its lamp (building.fun lights the bake from
// the same lamp).
let porchLightsOf = (l: Layout): List<Exterior.Box> =>
  l.lamps |> List.filter((lamp) => not isInside(roomAt(l, lamp.room))) |> List.map((lamp) =>
    let c = lampFace(l, lamp).q in
    let mid = c.o |> Vec3.add(Vec3.scale(0.5, c.a)) |> Vec3.add(Vec3.scale(0.5, c.b)) in
    box(Vec3.x(mid) - 0.08, Vec3.y(mid) - 0.1, Vec3.z(mid) - 0.1, Vec3.x(mid) + 0.08, Vec3.y(mid) + 0.1, Vec3.z(mid) + 0.04))

let solidBox = (tag: string, b: Exterior.Box): Collider =>
  { tag: tag, shape: Physics.box(b.x1 - b.x0, b.y1 - b.y0, b.z1 - b.z0), at: Vec3.make((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0, (b.z0 + b.z1) / 2.0) }
// The fence's runs, the porch's posts and rails, and the chairs, in the house's space.
let ownCollidersOf = (l: Layout): List<Collider> =>
  let z = fenceZ(l) in
  List.flatten([
    fenceRuns(l) |> List.indexedMap((k, run) => let (x0, x1) = run in solidBox($"fence-{k}", box(x0, street, z - 0.05, x1, 1.0, z + 0.05))),
    postsOf(l) |> List.indexedMap((k, b) => solidBox($"porch-post-{k}", b)),
    railRuns(l) |> List.indexedMap((k, r) => let (x0, z0, x1, z1) = r in solidBox($"porch-rail-{k}", box(x0 - 0.04, street, z0 - 0.04, x1 + 0.04, 0.9, z1 + 0.04))),
    chairsOf(l) |> List.indexedMap((k, c) => let (x, cz) = c in solidBox($"chair-{k}", box(x - 0.31, street, cz - 0.38, x + 0.31, 1.16, cz + 0.4))),
  ])

// The house's street side, in its own space: clapboard walls up to the
// eaves, the roof, and all the trim, in the palette's colours. Shutter slats
// and balusters show only close by, not on shells, whose casings, shutters,
// shingles and gable courses are coarser too.
let streetOf = (l: Layout, look: Look): Exterior.Street =>
  let wall = Finishes.on(Finishes.clapboard, look.siding) in
  let trim = painted(look.trim) in
  let base = Exterior.streetWith({ l with facadeHeight: eaveOf(l) }, wall) in
  let ceiling = porchRoofOf(l) in
  let attic = atticLight(l) in
  let blinds = blindLights(l) in
  let lights = List.flatten([realLights(l), blinds, [attic]]) in
  let shuttered = List.append(realLights(l), blinds) |> List.filter((w) => w.side == South) in
  let chimney = chimneyOf(l) in
  let extra = List.flatten([
    [(pathOf(l), paving)],
    blinds |> List.map((w) => (paneOf(l, w), paneDark)),
    if look.attic then [] else [(paneOf(l, attic), paneDark)],
    chairsOf(l) |> List.concatMap((c) => let (x, cz) = c in chairAt(x, cz)) |> List.map((b) => (b, chairWood)),
  ]) in
  let lit = List.flatten([
    [(ceiling, look.trim)],
    base.postBoxes |> List.map((b) => (b, Exterior.postGrey)),
    extra,
    shuttered |> List.concatMap((w) => slatsOf(l, w)) |> List.map((b) => (b, look.shutter)),
    balustersOf(l) |> List.map((b) => (b, look.trim)),
  ]) in
  // What the house and its shell share, then what the shell has plainer.
  let both = List.flatten([
    lawnsOf(l) |> List.map((b) => (b, lawn)),
    [(deckOf(l), deck), (chimney, brick), (ridgeCapOf(l), painted(Hours.color(look.roof))),
     (box(chimney.x0 - 0.06, chimney.y1, chimney.z0 - 0.06, chimney.x1 + 0.06, chimney.y1 + 0.1, chimney.z1 + 0.06), foundation)],
    foundationOf(l) |> List.map((b) => (b, foundation)),
    leanEndsOf(l) |> List.map((b) => (b, wall)),
    List.flatten([doorCasings(l), wallTrimOf(l), guttersOf(l), postsOf(l), postTrimOf(l), railsOf(l), picketsOf(l)]) |> List.map((b) => (b, trim)),
  ]) in
  let dressed = (gables: List<Exterior.Box>, shutters: List<Exterior.Box>, casings: List<Exterior.Box>) => List.flatten([
    both, gables |> List.map((b) => (b, wall)), shutters |> List.map((b) => (b, painted(look.shutter))), casings |> List.map((b) => (b, trim))]) in
  let own = dressed(gableEndsOf(l, siding), shuttered |> List.concatMap((w) => shuttersOf(l, w)), lights |> List.concatMap((w) => casingOf(l, w))) in
  let plainer = dressed(gableEndsOf(l, shellSiding), shuttered |> List.concatMap((w) => shellShuttersOf(l, w)), List.flatten([
    lights |> List.concatMap((w) => shellCasingOf(l, w)), List.append(blinds, [attic]) |> List.concatMap((w) => shellSashOf(l, w, 0.035))])) in
  let slopesAt = (e: float) => List.flatten([roofOf(l, look, e), [(leanOf(l), painted(Hours.color(look.roof)))], leanCoursesOf(l, look, e)]) in
  let slopes = slopesAt(exposure) in
  let skinned = List.flatten([[(base.apronBox, Exterior.apronPaving)], own, base.facadeBoxes |> List.map((b) => (b, wall))]) in
  let shades = List.flatten([base.shadeBoxes, porchLightsOf(l), if look.attic then [paneOf(l, attic)] else []]) in
  { base with
    canopyBox: ceiling,
    neonBoxes: [],
    shadeBoxes: shades,
    streetBoxes: lit,
    skinned: skinned,
    streetSide: Exterior.slopedSideOf(lit, skinned, slopes),
    neonStrips: Scene.group([]),
    lampShades: shades |> List.map(Exterior.slabOf) |> Scene.group,
    siding: look.trim,
    extraBoxes: extra,
    extraSkinned: plainer,
    shellTrim: shellSashesOf(l) |> List.map((b) => (b, trim)),
    slopes: slopes,
    shellSlopes: slopesAt(2.0 * exposure) }
