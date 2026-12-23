// What the roadside sites (roadside.fun) are built of: boxes in
// plain, lit and worn materials, lit pictures, and stains. All but the stains
// merge (`Model.fromScene`). gasStation.mjs makes the textures.

let v = Vec3.make
let grey = (k: float) => Color.rgb(k, k * 0.98, k * 1.04)

// A box standing on `y`, centred on (x, z).
let box = (x: float, y: float, z: float, w: float, h: float, d: float): Parks.Turned => Parks.turned(x, z, y, y + h, w, d, 0.0)
// Four walls `t` thick round a floor `x` either way and from `z0` to `z1`, open
// to the south at a doorway `gap` either way and `lintel` high.
let shell = (gap: float, lintel: float, x: float, z0: float, z1: float, t: float, high: float): List<Parks.Turned> => List.append(
  [box(0.0, 0.0, z1 + t / 2.0, 2.0 * (x + t), high, t), box(0.0, lintel, z0 - t / 2.0, 2.0 * gap, high - lintel, t)],
  [-1.0, 1.0] |> List.concatMap((s) => [
    box(s * (x + t / 2.0), 0.0, (z0 + z1) / 2.0, t, high, z1 - z0),
    box(s * (x + t + gap) / 2.0, 0.0, z0 - t / 2.0, x + t - gap, high, t)]))
// A frame proud of a doorway like that, `t` from front to back about `z`.
let doorframe = (gap: float, lintel: float, z: float, t: float): List<Parks.Turned> => [box(0.0, lintel - 0.02, z, 2.0 * gap + 0.2, 0.14, t),
  ..[-1.0, 1.0] |> List.map((s) => box(s * (gap + 0.04), 0.0, z, 0.12, lintel - 0.02, t))]
// Of things each with a flag, those whose flag is `on`.
let flagged = (on: bool, es) => es |> List.filter((e) => let (flag, _) = e in flag == on) |> List.map((e) => let (_, x) = e in x)
// A bar `w` square from `a` to `b`.
let bar = (w: float, a: Vec3.t, b: Vec3.t): Parks.Turned => Parks.beam(a, b, w, w)
// A lattice boom from `a` to `b`, `w` across, laced `n` times; not along z.
let lattice = (w: float, n: float, a: Vec3.t, b: Vec3.t): List<Parks.Turned> =>
  let along = b |> Vec3.sub(a) |> Vec3.normalize in
  let side = along |> Vec3.cross(v(0.0, 0.0, 1.0)) |> Vec3.normalize in
  let up = side |> Vec3.cross(along) in
  let corner = (k: float, t: float): Vec3.t =>
    let (s, u) = (if k == 0.0 || k == 3.0 then -0.5 else 0.5, if k < 1.5 then -0.5 else 0.5) in
    Vec3.lerp(b, t, a) |> Vec3.add(side |> Vec3.scale(s * w)) |> Vec3.add(up |> Vec3.scale(u * w)) in
  List.range(4.0) |> List.concatMap((k) => [bar(0.15 * w, corner(k, 0.0), corner(k, 1.0)), ..List.range(n) |> List.map((i) =>
    let next = Math.mod(k + 1.0, 4.0) in
    let (p, q) = if Math.mod(i, 2.0) == 0.0 then (k, next) else (next, k) in
    bar(0.08 * w, corner(p, i / n), corner(q, (i + 1.0) / n)))])
// What a flight of stairs is to walk up: one slope `w` wide, its top the line
// from `a` to `b` through the steps' nosings.
let ramp = (a: Vec3.t, b: Vec3.t, w: float): Parks.Turned =>
  let (dx, dy, dz) = (Vec3.x(b) - Vec3.x(a), Vec3.y(b) - Vec3.y(a), Vec3.z(b) - Vec3.z(a)) in
  let run = Math.sqrt(dx * dx + dz * dz) in
  let down = v(0.0, 0.05 * Math.sqrt(run * run + dy * dy) / run, 0.0) in
  Parks.beam(a |> Vec3.sub(down), b |> Vec3.sub(down), w, 0.1)
// A handrail from `a` to `b`, level or down a flight: what stops you, and what shows.
type Railing = { solid: Parks.Turned, bars: List<Parks.Turned> }
let railing = (a: Vec3.t, b: Vec3.t): Railing =>
  let over = (p: Vec3.t, dy: float): Vec3.t => p |> Vec3.add(v(0.0, dy, 0.0)) in
  let gaps = Math.floor(Vec3.distance(a, b) / 2.4) + 1.0 in
  { solid: Parks.beam(over(a, 0.5), over(b, 0.5), 0.05, 0.9),
    bars: List.append([0.95, 0.5] |> List.map((dy) => bar(0.045, over(a, dy), over(b, dy))),
      List.range(gaps + 1.0) |> List.map((k) => let p = Vec3.lerp(b, k / gaps, a) in box(Vec3.x(p), Vec3.y(p), Vec3.z(p), 0.045, 0.95, 0.045))) }
// Open stairs up from `a` to `b`, `wide` across: the slope to walk, treads,
// the beams that hold them, and a handrail either side.
type Stairs = { ramp: Parks.Turned, treads: List<Parks.Turned>, stringers: List<Parks.Turned>, rails: List<Railing> }
let stairs = (a: Vec3.t, b: Vec3.t, wide: float, steps: float): Stairs =>
  let (dx, dz) = (Vec3.x(b) - Vec3.x(a), Vec3.z(b) - Vec3.z(a)) in
  let across = v(0.0 - dz, 0.0, dx) |> Vec3.normalize |> Vec3.scale(wide / 2.0) in
  let sides = [(a |> Vec3.add(across), b |> Vec3.add(across)), (a |> Vec3.sub(across), b |> Vec3.sub(across))] in
  let sunk = v(0.0, -0.1, 0.0) in
  { ramp: ramp(a, b, wide),
    treads: List.range(steps) |> List.map((k) => let p = Vec3.lerp(b, (k + 0.5) / steps, a) in
      Parks.turned(Vec3.x(p), Vec3.z(p), Vec3.y(p) - 0.04, Vec3.y(p), wide - 0.06, 0.27, Math.atan2(dx, dz))),
    stringers: sides |> List.map((e) => let (p, q) = e in Parks.beam(p |> Vec3.add(sunk), q |> Vec3.add(sunk), 0.06, 0.2)),
    rails: sides |> List.map((e) => let (p, q) = e in railing(p, q)) }
// A wire fence `w` long about (x, z), along x.
let fence = (x: float, z: float, w: float): Railing =>
  let (posts, wires) = (Math.floor(w / 2.8) + 1.0, Math.floor(w / 0.4)) in
  { solid: box(x, 0.0, z, w, 2.3, 0.06),
    bars: List.flatten([
      [0.08, 1.15, 2.22] |> List.map((y) => box(x, y, z, w, 0.05, 0.05)),
      List.range(posts + 1.0) |> List.map((k) => box(x + w * (k / posts - 0.5), 0.0, z, 0.08, 2.5, 0.08)),
      List.range(wires) |> List.map((k) => box(x + w * ((k + 0.5) / wires - 0.5), 0.1, z, 0.018, 2.1, 0.018)),
      // Wire leaning out over the top.
      [2.4, 2.55] |> List.map((y) => box(x, y, z - 0.1, w, 0.02, 0.02))]) }
// A plot's front fence along `z`, either side of a gap `gate` to each side of its middle.
let gated = (size: Plot, z: float, gate: float): List<Railing> =>
  [-1.0, 1.0] |> List.map((s) => fence(s * (size.w / 2.0 + gate) / 2.0, z, size.w / 2.0 - gate))
let shift = (x: float, y: float, z: float, b: Parks.Turned): Parks.Turned => { b with x: b.x + x, y: b.y + y, z: b.z + z }
let painted = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => Scene.cube() |> Scene.lit(tint) |> Scene.instanced(bs |> List.map(Parks.instanceOf))
let glowing = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => Scene.cube() |> Scene.emissive(tint) |> Scene.instanced(bs |> List.map(Parks.instanceOf))
// Writing (glyphs.fun), `high` a letter and `thick`, along (0, 0).
let letters = (seed: float, n: float, high: float, thick: float): List<Parks.Turned> =>
  Glyphs.strokes(seed, n) |> List.map((s) => box(s.x * high, (s.y - s.h / 2.0) * high, 0.0, s.w * high, s.h * high, thick))
// Floodlights on the ground at (x, z), aimed up.
let flood = (x: float, z: float): Parks.Turned => box(x, 0.0, z, 0.8, 0.5, 0.6)
let floodsScene = (tint: Color.t, floods: List<Parks.Turned>): Scene.t => Scene.group([
  painted(grey(0.06), floods), glowing(tint, floods |> List.map((b) => box(b.x, 0.5, b.z, 0.66, 0.03, 0.46)))])
// Any `shape` that fills a box one across.
let covered = (shape: Scene.t, tex: Asset.Texture, tile: float, tint: Color.t, bs: List<Parks.Turned>): Scene.t =>
  shape |> Scene.litWorldTexture(tex, tile) |> Scene.instanced(bs |> List.map((b) => Parks.instanceOf(b) |> Instance.tint(tint)))
// For a shape already its full size.
let once = [box(0.0, -0.5, 0.0, 1.0, 1.0, 1.0)]
let skinned = (tex: Asset.Texture, tile: float, tint: Color.t, bs: List<Parks.Turned>): Scene.t => covered(Scene.cube(), tex, tile, tint, bs)
let steelTexture = Asset.texture("gas-steel.png")
// White paint gone grey, with no joints to cut across a curve (telescope.mjs).
let paintTexture = Asset.texture("telescope-dish.png")
let concreteTexture = Asset.texture("gas-concrete.png")
let steel = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => skinned(steelTexture, 3.0, tint, bs)
let concrete = (tint: Color.t, bs: List<Parks.Turned>): Scene.t => skinned(concreteTexture, 4.5, tint, bs)
let clad = (f: Finishes.Finish, tint: Color.t, bs: List<Parks.Turned>): Scene.t => skinned(f.texture, f.tile, tint, bs)
// A lit picture `w` × `h` about (x, y, z), turned `yaw` from facing north; and one facing south.
let pictureAt = (yaw: Angle.t, tex: Asset.Texture, x: float, y: float, z: float, w: float, h: float): Scene.t =>
  Scene.quad() |> Scene.scaleXYZ(w, h, 1.0) |> Scene.rotateY(yaw) |> Scene.emissiveTexture(tex) |> Scene.translate(v(x, y, z))
let picture = (tex: Asset.Texture, x: float, y: float, z: float, w: float, h: float): Scene.t => pictureAt(180deg, tex, x, y, z, w, h)
// Stains `w` × `d` on the ground, and `w` × `h` hanging from `y` down a south face.
let stains = (tex: Asset.Texture, is: List<Instance.t>): Scene.t => Scene.quad() |> Scene.multiply(tex) |> Scene.instanced(is)
let laid = (x: float, y: float, z: float, w: float, d: float, yaw: float): Instance.t =>
  Instance.at(v(x, y, z)) |> Instance.scaleXYZ(w, d, 1.0) |> Instance.rotateX(-90deg) |> Instance.rotateY(Angle.radians(yaw))
let hung = (x: float, y: float, z: float, w: float, h: float): Instance.t =>
  Instance.at(v(x, y - h / 2.0, z)) |> Instance.scaleXYZ(w, h, 1.0) |> Instance.rotateY(180deg)

// ---- Sites -----------------------------------------------------------------------

type Plot = { w: float, d: float }
// A plot's ground, its top `apron` over the site's `y`, reaching `sink` down:
// deep enough for the island's slope, and out of sight under the town's.
let apron = 0.02
let slab = (size: Plot, sink: float): Parks.Turned => box(0.0, 0.0 - sink, 0.0, size.w, sink + apron, size.d)
// The same with its front sloped down to ground up to 0.4 m under it
// (island.mjs's `front`), so you can walk on anywhere: the flat and the slope.
let verge = 1.6
let frontRamp = (size: Plot, w: float): Parks.Turned =>
  let front = 0.0 - size.d / 2.0 in ramp(v(0.0, -0.42, front + 0.02), v(0.0, apron, front + verge), w)
let graded = (size: Plot, sink: float): List<Parks.Turned> =>
  let whole = slab(size, sink) in
  [{ whole with z: verge / 2.0, d: size.d - verge }, frontRamp(size, size.w)]
type Lamp = { x: float, y: float, z: float, r: float, g: float, b: float, intensity: float, range: float }
// A kind of site, in its own space (x east, z north, its front to the
// south): its plot, all that stands still as one model, what draws apart, what
// moves (by `tts`), what you'd bump into, its lights, any that move or hang far
// over it (by `tts` and the eye; the night map holds a steady one, if the module
// calls it `fire`), and a view of it as (x, z, yaw, pitch).
type Kind = {
  size: Plot,
  still: Model.t,
  marks: Scene.t,
  moving: (float) => Scene.t,
  solids: List<Parks.Turned>,
  lights: List<Lamp>,
  live: (float, Vec3.t) => List<Lamp>,
  view: (float, float, float, float),
}
let steady = (_, _eye): List<Lamp> => []
// Where one stands: its middle at (x, y, z), `y` the highest ground under
// it, turned `yaw` degrees about y (as `Scene.rotateY`).
type Placement = { name: string, x: float, y: float, z: float, yaw: float }
type Placed = { kind: Kind, at: Placement }

let away = (s: Placed, x: float, z: float): float => Site.away(s.at, s.kind.size, x, z)
// Those within `reach` (the far clip) of the eye.
let scenesAt = (sites: List<Placed>, eye: Vec3.t, reach: float, tts: float): Scene.t =>
  Scene.group(sites |> List.filter((s) => away(s, Vec3.x(eye), Vec3.z(eye)) < reach) |> List.concatMap((s) =>
    [Scene.memo(s.at.name, s.at, (at) => Scene.group([Scene.modelOf(s.kind.still), s.kind.marks]) |> Site.placed(at)),
     s.kind.moving(tts) |> Site.placed(s.at)]))
let litAt = (lamps: float, s: Placed, l: Lamp): (Vec3.t, Light.t) =>
  let at = Site.toWorld(s.at, v(l.x, l.y, l.z)) in (at, Light.point(at, Color.rgb(l.r, l.g, l.b), l.intensity * lamps, l.range))
let lightsOf = (lamps: float, sites: List<Placed>): List<(Vec3.t, Light.t)> => sites |> List.concatMap((s) =>
  s.kind.lights |> List.map((l) => let (at, light) = litAt(lamps, s, l) in (at, light |> Light.baked)))
// The live ones, once the eye is as near a site as they reach. They hang far
// over it, so by distance alone nearer lamps would crowd them out. They fade in.
let liveNear = (lamps: float, tts: float, sites: List<Placed>, eye: Vec3.t): List<Light.t> => sites |> List.concatMap((s) =>
  let from = away(s, Vec3.x(eye), Vec3.z(eye)) in
  s.kind.live(tts, Site.toLocal(s.at, eye)) |> List.filter((l) => from < l.range) |> List.map((l) => let (_, light) = litAt(lamps * Math.min(1.0, 2.5 * (1.0 - from / l.range)), s, l) in light))
// Solid only near the player.
let bodiesNear = (sites: List<Placed>, at: Input.point3): List<Physics.body> =>
  sites |> List.filter((s) => away(s, at.x, at.z) < Site.solidReach)
    |> List.map((s) => Physics.memo(s.at.name, s.at, (p) => Site.bodiesOf(p, s.kind.solids)))
let viewOf = (s: Placed): (float, float, float, float) => let (x, z, yaw, pitch) = s.kind.view in Site.viewIn(s.at, x, z, yaw, pitch)

// ---- Inside walls ----------------------------------------------------------------------------------------

// An inside wall along x at `z`, or along z at `x`, from `lo` to `hi`, but for its gaps, in order: each from `a` to `b`, `sill` to `head`.
type Gap = { a: float, b: float, sill: float, head: float }
let gapped = (lo: float, hi: float, h: float, gaps: List<Gap>, put: (float, float, float, float) => Parks.Turned): List<Parks.Turned> =>
  let (last, bs) = gaps |> List.fold((acc, g) =>
    let (at, bs) = acc in
    (g.b, List.flatten([bs, [put(at, g.a, 0.0, h)], if g.sill > 0.0 then [put(g.a, g.b, 0.0, g.sill)] else [], [put(g.a, g.b, g.head, h)]])), (lo, [])) in
  List.append([put(last, hi, 0.0, h)], bs)
let alongX = (z: float, lo: float, hi: float, h: float, gaps: List<Gap>): List<Parks.Turned> => gapped(lo, hi, h, gaps, (a, b, y0, y1) => box((a + b) / 2.0, y0, z, b - a, y1 - y0, 0.2))
let alongZ = (x: float, lo: float, hi: float, h: float, gaps: List<Gap>): List<Parks.Turned> => gapped(lo, hi, h, gaps, (a, b, y0, y1) => box(x, y0, (a + b) / 2.0, 0.2, y1 - y0, b - a))
