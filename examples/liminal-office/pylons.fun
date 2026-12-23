// A power line that marches over the island to the monolith and goes into it:
// what it carries runs one way. On the island its pylons stand where
// island.mjs puts them, from the shore; a few more cross the ground west of the
// park town, to that park's monolith.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey

// ---- A pylon --------------------------------------------------------------------------

// Lattice, in its own space: the line runs along z, its arms along x. `half` is
// half its width at a height.
let waist = 22.0
let peak = 36.0
let feet = 3.4
let half = (y: float): float =>
  if y < waist then feet |> Math.lerp(1.0, y / waist) else 1.0 |> Math.lerp(0.15, (y - waist) / (peak - waist))
// Each arm's height and reach; a wire hangs `drop` under each end.
let arms = [(22.0, 8.0), (27.0, 6.4), (32.0, 5.0)]
let drop = 1.6
let floors = [0.0, 4.4, 8.8, 13.2, 17.6, 22.0, 27.0, 32.0]
let sides = [-1.0, 1.0]
let legs = sides |> List.concatMap((sx) => sides |> List.concatMap((sz) => [(0.0, waist, 0.24), (waist, peak, 0.18)] |> List.map((e) =>
  let (y0, y1, w) = e in Kit.bar(w, v(sx * half(y0), y0, sz * half(y0)), v(sx * half(y1), y1, sz * half(y1))))))
// Crossed on every face between floors, and a ring at each.
let braces = List.zip(List.drop(1.0, floors), List.take(List.length(floors) - 1.0, floors)) |> List.concatMap((e) =>
  let (y0, y1) = e in
  let (a, b) = (half(y0), half(y1)) in
  let w = if y0 < waist then 0.11 else 0.07 in
  sides |> List.concatMap((s) => List.flatten([
    [Kit.bar(w, v(0.0 - a, y0, s * a), v(b, y1, s * b)), Kit.bar(w, v(a, y0, s * a), v(0.0 - b, y1, s * b))],
    [Kit.bar(w, v(s * a, y0, 0.0 - a), v(s * b, y1, b)), Kit.bar(w, v(s * a, y0, a), v(s * b, y1, 0.0 - b))],
    [Kit.bar(w, v(0.0 - b, y1, s * b), v(b, y1, s * b)), Kit.bar(w, v(s * b, y1, 0.0 - b), v(s * b, y1, b))]])))
let armBars = arms |> List.concatMap((e) =>
  let (y, reach) = e in
  let (low, high) = (half(y), half(y + 2.0)) in
  sides |> List.concatMap((sx) => sides |> List.concatMap((sz) => [
    Kit.bar(0.12, v(sx * low, y, sz * low), v(sx * reach, y, 0.0)),
    Kit.bar(0.09, v(sx * high, y + 2.0, sz * high), v(sx * reach, y, 0.0)),
    Kit.bar(0.06, v(sx * (low + reach) / 2.0, y, sz * low / 2.0), v(sx * (high + reach) / 2.0, y + 1.0, sz * high / 2.0))])))
// Where its wires hang, and the bare one at its peak.
let ends: List<Vec3.t> = [v(0.0, peak, 0.0), ..arms |> List.concatMap((e) => let (y, reach) = e in sides |> List.map((s) => v(s * reach, y - drop, 0.0)))]
let strings = List.drop(1.0, ends)
// The island's ground falls up to 2 m under one (island.mjs's TOWER_RELIEF).
let footings = sides |> List.concatMap((sx) => sides |> List.map((sz) => Kit.box(sx * feet, -2.2, sz * feet, 1.1, 2.75, 1.1)))
let pylon: Model.t = Model.fromScene(Scene.group([
  Kit.steel(grey(0.52), List.flatten([legs, braces, armBars])),
  Kit.concrete(grey(0.56), footings),
  Kit.painted(c(0.30, 0.20, 0.15), strings |> List.concatMap((p) => List.range(7.0) |> List.map((k) =>
    Kit.box(Vec3.x(p), Vec3.y(p) + 0.1 + 0.2 * k, 0.0, 0.30, 0.08, 0.30)))),
  Kit.painted(grey(0.1), strings |> List.map((p) => Kit.box(Vec3.x(p), Vec3.y(p), 0.0, 0.05, drop, 0.05))),
  Kit.steel(grey(0.4), [Kit.box(0.0, 2.425, 0.0 - half(2.4) - 0.11, 1.0, 0.75, 0.02), Kit.box(0.0, 2.3, 0.0 - half(2.3), 2.0 * half(2.3), 0.12, 0.12)]),
  Kit.picture(Asset.texture("pylon-plate.png"), 0.0, 2.8, 0.0 - half(2.4) - 0.13, 1.0, 0.75),
  Kit.glowing(c(1.0, 0.12, 0.06), [Kit.box(0.0, peak, 0.0, 0.32, 0.4, 0.32)]),
]))
// What you'd bump into: its feet, and its legs as high as you reach.
let solids: List<Parks.Turned> = List.append(footings, sides |> List.concatMap((sx) => sides |> List.map((sz) =>
  let (a, b) = (half(0.0), half(4.4)) in Kit.bar(0.24, v(sx * a, 0.0, sz * a), v(sx * b, 4.4, sz * b)))))

// ---- A line of them -------------------------------------------------------------------

type Spot = { x: float, y: float, z: float }
type Wire = { from: Vec3.t, to: Vec3.t, sag: float }
// The wires between two pylons (or the last and the stone), each running the
// way its light does.
type Span = { middle: Vec3.t, wires: List<Wire>, drawn: Scene.t, pulses: List<List<Pulse>> }
// Lights as one moment has them, and how far they go before the next.
type Pulse = { drawn: Scene.t, step: Vec3.t }
type Line = { stone: Vec3.t, pylons: List<Kit.Placement>, spans: List<Span> }
let segments = 10.0
let along = (w: Wire, t: float): Vec3.t =>
  Vec3.lerp(w.to, t, w.from) |> Vec3.sub(v(0.0, 4.0 * w.sag * t * (1.0 - t), 0.0))
let headingTo = (a: Vec3.t, b: Vec3.t): float => Math.atan2(Vec3.x(b) - Vec3.x(a), Vec3.z(b) - Vec3.z(a))
let nearest = (l: Line): Vec3.t => List.head(l.pylons) |> Option.map((p) => v(p.x, p.y, p.z)) |> Option.defaultValue(l.stone)

let wireScene = (wires: List<Wire>): Scene.t => Kit.painted(grey(0.07), wires |> List.concatMap((w) =>
  List.range(segments) |> List.map((i) => Kit.bar(0.11, along(w, i / segments), along(w, (i + 1.02) / segments)))))
// A light runs down each wire, every span in step, so one leaves a pylon as
// the next arrives: always towards the stone. Working them out costs too much
// a frame, so `beats` moments of each arm's pair are built once and slid from
// one to the next.
let pace = 0.4 // spans a second
let beats = 128.0
let glint = 1.6 // m, a light's length
let ice = { r: 0.55, g: 0.92, b: 1.0 }
// The light on a wire, `t` of the way along.
let pulseAt = (w: Wire, t: float): Parks.Turned =>
  let part = glint / 2.0 / Vec3.distance(w.from, w.to) in
  Kit.bar(0.27, along(w, Math.max(0.0, t - part)), along(w, Math.min(1.0, t + part)))
let pulsesAt = (wires: List<Wire>, turn: float): List<Pulse> => List.range(List.length(arms)) |> List.map((k) =>
  let t = Math.mod(turn + 0.37 * k, 1.0) in
  let pair = wires |> List.drop(1.0 + 2.0 * k) |> List.take(2.0) in
  let steps = pair |> List.map((w) => along(w, t + 1.0 / beats) |> Vec3.sub(along(w, t))) in
  { drawn: Kit.glowing(c(ice.r, ice.g, ice.b), pair |> List.map((w) => pulseAt(w, t))),
    step: steps |> List.fold((sum, s) => sum |> Vec3.add(s), v(0.0, 0.0, 0.0)) |> Vec3.scale(0.5) })
// A line called `name` into the monolith of `park`, its pylons at `spots` from
// the nearest out; past the farthest its wires go down to `down`, and under.
let lineOf = (name: string, park: Parks.Placement, spots: List<Spot>, down: float): Line =>
  let spot = { x: Parks.monolithSpot.x, z: Parks.monolithSpot.z - Parks.monolithSize.d / 2.0 } in
  let stone = Site.toWorld(park, v(spot.x, 0.0, spot.z)) in
  let places = spots |> List.map((s) => v(s.x, s.y, s.z)) in
  let stops = [stone, ..places] in
  let nthStop = (k: float): Vec3.t => List.nth(k, stops) |> Option.defaultValue(stone) in
  let (last, before) = (nthStop(List.length(spots)), nthStop(List.length(spots) - 1.0)) in
  let out = last |> Vec3.sub(before) |> Vec3.normalize in
  let beyond = v(Vec3.x(last) + 60.0 * Vec3.x(out), down, Vec3.z(last) + 60.0 * Vec3.z(out)) in
  let pylons = List.zip(List.append([beyond], List.drop(1.0, places)), List.zip(places, stops)) |> List.indexedMap((k, e) =>
    let (pair, out) = e in
    let (next, at) = pair in
    { name: $"{name}/{k}", x: Vec3.x(at), y: Vec3.y(at), z: Vec3.z(at), yaw: headingTo(out, next) * 180.0 / Math.pi }) in
  // Into the stone's top, a pair at a time.
  let slots = [v(0.0, 4.75, 0.0), ..[3.0, 3.7, 4.4] |> List.concatMap((y) => sides |> List.map((s) => v(0.35 * s, y, 0.0)))] in
  let inStone = slots |> List.map((s) => Site.toWorld(park, v(spot.x + Vec3.x(s), Vec3.y(s), spot.z))) in
  let hung = pylons |> List.map((p) => ends |> List.map((e) => Site.toWorld(p, e))) in
  let under = pylons |> List.last |> Option.map((p) => ends |> List.map((e) =>
    Site.toWorld({ p with x: Vec3.x(beyond), y: down, z: Vec3.z(beyond) }, v(0.3 * Vec3.x(e), 0.0, 0.0)))) |> Option.defaultValue([]) in
  let ports = List.append(List.append([under], hung), [inStone]) in
  let spans = List.zip(List.drop(1.0, ports), List.take(List.length(ports) - 1.0, ports)) |> List.indexedMap((k, e) =>
    let (to, from) = e in
    let sag = if k == 0.0 then 1.2 else 3.6 in
    let wires = List.zip(from, to) |> List.map((w) => let (b, a) = w in { from: a, to: b, sag: sag }) in
    { middle: List.head(wires) |> Option.map((w) => along(w, 0.5)) |> Option.defaultValue(stone), wires: wires, drawn: wireScene(wires), pulses: List.range(beats) |> List.map((n) => pulsesAt(wires, n / beats)) }) in
  { stone: stone, pylons: pylons, spans: spans }


// Those within `reach` (the far clip) of the eye.
let span = 45.0 // m, half a span and its height
let near = (eye: Vec3.t, reach: float, at: Vec3.t): bool => Vec3.distance(eye, at) < reach + span
let scenesAt = (lines: List<Line>, eye: Vec3.t, reach: float, tts: float): Scene.t => Scene.group(lines |> List.concatMap((l) =>
  let spans = l.spans |> List.filter((s) => near(eye, reach, s.middle)) in
  let turn = Math.mod(tts * pace, 1.0) * beats in
  let beat = Math.floor(turn) in
  List.flatten([
    l.pylons |> List.filter((p) => near(eye, reach, v(p.x, p.y, p.z))) |> List.map((p) => Scene.modelOf(pylon) |> Site.placed(p)),
    spans |> List.map((s) => s.drawn),
    spans |> List.concatMap((s) => List.nth(beat, s.pulses) |> Option.defaultValue([]))
      |> List.map((p) => p.drawn |> Scene.translate(p.step |> Vec3.scale(turn - beat)))])))
// By the stone, on the side it all goes in. island.mjs reads `glow` and paints
// the island's into the night map.
let glow = { up: 4.4, out: 1.6, intensity: 1.1, range: 16.0 }
let lampOf = (l: Line): Kit.Lamp =>
  let first = nearest(l) in
  let out = headingTo(l.stone, first) in
  { x: Vec3.x(l.stone) + glow.out * Math.sin(out), y: Vec3.y(l.stone) + glow.up, z: Vec3.z(l.stone) + glow.out * Math.cos(out),
    r: ice.r, g: ice.g, b: ice.b, intensity: glow.intensity, range: glow.range }
let lightsOf = (lamps: float, lines: List<Line>): List<(Vec3.t, Light.t)> => lines |> List.map((l) =>
  let p = lampOf(l) in
  let at = v(p.x, p.y, p.z) in (at, Light.point(at, c(p.r, p.g, p.b), p.intensity * lamps, p.range) |> Light.baked))
let bodiesNear = (lines: List<Line>, at: Input.point3): List<Physics.body> =>
  lines |> List.concatMap((l) => l.pylons) |> List.filter((p) => Math.hypot(p.x - at.x, p.z - at.z) < Site.solidReach)
    |> List.map((p) => Physics.memo(p.name, p, (q) => Site.bodiesOf(q, solids)))
// From beside the stone and behind it, out along the line: (x, z, yaw, pitch).
let viewOf = (l: Line): (float, float, float, float) =>
  let yaw = headingTo(l.stone, nearest(l)) * 180.0 / Math.pi in
  Site.viewIn({ x: Vec3.x(l.stone), y: 0.0, z: Vec3.z(l.stone), yaw: yaw }, 9.0, -7.0, -0.45, 0.3)

// The park town's comes out of the ground in the west; the island's, out of the sea.
let withStone = (line: (Parks.Placement) => Line, parks: List<Parks.Placement>): List<Line> =>
  parks |> List.filter((p) => p.monolith) |> List.map(line)
let town = Parks.townParks |> withStone((p) => lineOf("town-line", p, [
  { x: -146.0, y: Exterior.street, z: -24.0 }, { x: -222.0, y: Exterior.street, z: -34.0 }, { x: -298.0, y: Exterior.street, z: -38.0 }], -3.0))
let island = Parks.islandParks |> withStone((p) => lineOf("island-line", p,
  IslandLayout.pylons |> List.map((s) => { x: s.x, y: s.y + Island.lift, z: s.z }), IslandLayout.seaLevel - 3.0 + Island.lift))
