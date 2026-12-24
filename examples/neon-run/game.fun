// A chrome ball rolls down a neon track and has to clear a gap.
open Neon

let speed = 5.0
let gravity = 9.8
let ramps = []
let towers = 0.0

// The track: two slabs with a gap between them.
let deck = 1.0
let gapFrom = -1.0
let gapTo = 2.4
let startX = -9.5
let endX = 10.5
let radius = 0.34

type Ramp = { at: float, run: float, rise: float }
let rampAt = (x: float): List<Ramp> => ramps |> List.filter((r: Ramp) => x >= r.at && x < r.at + r.run)
let ground = (x: float): float =>
  if x > gapFrom && x < gapTo then -10.0 else
  match rampAt(x) with
  | [r, ..rest] => deck + r.rise * (x - r.at) / r.run
  | _ => deck

// `who` is Gyro's step: 0 away, 1 listening, 2 proposing, 3 building, 4 done.
type Model = { t: float, x: float, y: float, vy: float, spin: float, who: float, since: float, spot: float, fell: float }
let init: Model = { t: 0.0, x: startX, y: deck, vy: 0.0, spin: 0.0, who: 0.0, since: -9.0, spot: 0.0, fell: -9.0 }

let toStep = (m: Model, who: float): Model =>
  { m with who: who, since: if m.who == 0.0 || who == 0.0 then m.t else m.since }
let input = (m: Model, key, isDown): Model =>
  if not isDown then m else
  match key with
  | Key.Num0 => toStep(m, 0.0)
  | Key.Num1 => toStep({ m with spot: 0.0 }, 1.0)
  | Key.Num2 => toStep(m, 2.0)
  | Key.Num3 => toStep(m, 3.0)
  | Key.Num4 => toStep(m, 4.0)
  | Key.Num5 => toStep({ m with spot: 1.0 }, 1.0)
  | Key.Num6 => toStep({ m with spot: 2.0 }, 1.0)
  | Key.Space => if m.y <= ground(m.x) + 0.01 then { m with vy: 2.6, y: m.y + 0.02 } else m
  | _ => m

let tick = (was: Model, dt, tts): Model =>
  let m = { was with t: was.t + dt, spin: was.spin + speed * dt / radius } in
  // Below the deck, the far slab stops the ball.
  let x = if m.y < deck - 0.12 && m.x + speed * dt + radius > gapTo then m.x else m.x + speed * dt in
  let floorNow = ground(m.x) in
  let floorNext = ground(x) in
  // Out of sight below the floor: wait a moment, then start again.
  if m.y < -0.9 then (if m.t - m.fell < 0.7 then m else { m with x: startX, y: deck, vy: 0.0 })
  else if x > endX then { m with x: startX, y: deck, vy: 0.0 }
  // On the floor, or a ramp just appeared under it: follow the floor.
  else if m.y >= deck - 0.005 && m.y < floorNow + 0.005 && floorNext >= floorNow then { m with x: x, y: floorNext, vy: (floorNext - floorNow) / dt }
  else
    let vy = m.vy - gravity * dt in
    let y = m.y + vy * dt in
    if y < floorNext && m.y >= floorNext - 0.12 then { m with x: x, y: floorNext, vy: 0.0 }
    else { m with x: x, y: y, vy: vy, fell: if m.y >= 0.0 && y < 0.0 then m.t else m.fell }

// Pictures
let depth = 1.3
let slab = (from: float, to_: float) =>
  let w = to_ - from in let mid = (from + to_) / 2.0 in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(w, 0.34, depth) |> Scene.lit(Color.rgb(0.10, 0.07, 0.22)) |> at(mid, deck - 0.17, 0.0),
    edge(from, to_, deck, depth / 2.0, cyan), edge(from, to_, deck, 0.0 - depth / 2.0, cyan),
    edge(from, to_, deck - 0.34, depth / 2.0, pink)])
// A neon line along X: a bright core inside wider, fainter ones.
let edge = (from: float, to_: float, y: float, z: float, c) =>
  let line = (k) => Scene.cube() |> Scene.scaleXYZ(to_ - from, k, k) in
  Scene.group([line(0.022) |> Scene.emissive(hot(c)), Scene.group([0.05, 0.09, 0.15] |> List.map((k) => line(k) |> Scene.additive(times(0.16, c))))])
    |> at((from + to_) / 2.0, y, z)
let beam = (a, b, w: float, c) =>
  let (ax, ay, az) = a in let (bx, by, bz) = b in
  let from = Vec3.make(ax, ay, az) in let to_ = Vec3.make(bx, by, bz) in
  let len = Vec3.length(to_ |> Vec3.sub(from)) in
  let mid = Vec3.make((ax + bx) / 2.0, (ay + by) / 2.0, (az + bz) / 2.0) in
  let rod = (k) => Scene.cube() |> Scene.scaleXYZ(k, k, len) in
  let dir = to_ |> Vec3.sub(from) |> Vec3.normalize in
  Scene.group([rod(w) |> Scene.emissive(hot(c)), rod(w * 2.6) |> Scene.additive(times(0.22, c)), rod(w * 5.0) |> Scene.additive(times(0.10, c))])
    |> pose(mid, dir, if Math.abs(Vec3.y(dir)) > 0.9 then Vec3.make(0.0, 0.0, 1.0) else up)
let ribs = (r: Ramp, c) =>
  let h = depth / 2.0 in
  let x1 = r.at + r.run in let y1 = deck + r.rise in
  Scene.group([
    beam((r.at, deck, h), (x1, y1, h), 0.022, c), beam((r.at, deck, 0.0 - h), (x1, y1, 0.0 - h), 0.022, c),
    beam((x1, deck, h), (x1, y1, h), 0.022, c), beam((x1, deck, 0.0 - h), (x1, y1, 0.0 - h), 0.022, c),
    beam((x1, y1, h), (x1, y1, 0.0 - h), 0.022, c), beam((x1, deck, h), (x1, deck, 0.0 - h), 0.022, c),
    beam((r.at, deck, h), (r.at, deck, 0.0 - h), 0.022, c)])
// A wedge one unit long, high and deep, stretched to fit each ramp.
let wedge = Sketch.polygon([{ x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 1.0, y: 1.0 }])
  |> Solid.extrude(1.0) |> Solid.translate(Vec3.make(0.0, 0.0, -0.5)) |> Solid.rotateX(90deg) |> part
let ramp = (r: Ramp) =>
  // Struts under the slope, each as tall as the slope is there.
  let strut = (k) => beam((r.at + r.run * k, deck, depth / 2.0 + 0.01), (r.at + r.run * k, deck + r.rise * k, depth / 2.0 + 0.01), 0.012, pink) in
  Scene.group([
    wedge |> Scene.scaleXYZ(r.run, r.rise, depth) |> Scene.emissive(Color.rgb(0.17, 0.05, 0.36)) |> at(r.at, deck, 0.0),
    Scene.group([0.4, 0.6, 0.8] |> List.map(strut)), ribs(r, violet)])

let seam = hoop(9.9, 0.55)
let marble = (m: Model) =>
  // On a slope the ball touches uphill of its lowest point, so its centre sits higher.
  let lift = match rampAt(m.x) with | [r, ..rest] => radius * Math.sqrt(1.0 + (r.rise / r.run) * (r.rise / r.run)) | _ => radius in
  Scene.group([
    Scene.sphere() |> Scene.lit(Color.rgb(0.46, 0.40, 0.62)),
    Scene.sphere() |> Scene.reflection(Color.rgb(3.4, 3.2, 3.8), 0.35),
    seam |> glow(amber, 0.9) |> Scene.scale(0.1) |> Scene.rotateY(Angle.degrees(62.0))
      |> Scene.rotateZ(Angle.radians(0.0 - m.spin))])
    |> Scene.scale(radius) |> at(m.x, m.y + lift, 0.0)

let legs = Scene.group([-7.6, -4.6, -1.5, 2.9, 5.9, 8.9] |> List.map((x) => Scene.group([
  Scene.cube() |> Scene.scaleXYZ(0.16, deck - 0.34, 0.7) |> Scene.lit(Color.rgb(0.10, 0.07, 0.22)) |> at(x, (deck - 0.34) / 2.0, 0.0),
  beam((x, 0.02, 0.36), (x, deck - 0.36, 0.36), 0.016, violet)])))

let tower = (i: float) =>
  let h = 1.6 + 3.4 * Math.abs(Math.sin(i * 12.9898)) in
  let w = 1.0 + 0.5 * Math.abs(Math.sin(i * 7.3)) in
  let x = -1.5 + i * 17.0 / towers in
  let lit = List.range(Math.floor(h * 2.2)) |> List.map((k) =>
    if Math.sin(i * 3.1 + k * 5.7) < -0.3 then none else
    Scene.cube() |> Scene.scaleXYZ(w * 0.62, 0.06, 0.02) |> Scene.emissive(times(0.75, if Math.mod(i, 3.0) == 0.0 then pink else cyan)) |> at(0.0, 0.35 + k * 0.42, w / 2.0 + 0.02)) in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(w, h, w) |> Scene.emissive(Color.rgb(0.035, 0.02, 0.09)) |> at(0.0, h / 2.0, 0.0),
    Scene.group(lit)]) |> at(x, 0.0, -13.0 - 2.0 * Math.abs(Math.sin(i * 2.1)))

// Gyro: what it is asked to do, and where.
// `planned` is the ramp the landing page adds (site/src/landing.ts).
let planned: Ramp = { at: -2.6, run: 1.6, rise: 0.9 }
let eye = Vec3.make(0.4, 3.0, 8.6)
let look = Vec3.make(0.4, 1.9, 0.0)
let gyro = (m: Model, tts) =>
  if m.who == 0.0 then none else
  let mood = if m.who == 4.0 then Pleased else if m.who == 3.0 then Focused else Curious in
  let landed = Math.clamp01((m.t - m.since) / 1.1) in
  let place = if m.spot == 0.0 then Vec3.make(-3.5, deck, -0.5) else if m.spot == 1.0 then Vec3.make(5.2, deck, -0.5) else Vec3.make(3.6, deck, -0.5) in
  Scene.group([
    perch(Gyro.parts(mood, tts), mood, tts, 0.92, landed, place, eye) |> Scene.castShadows(false),
    (if m.spot == 0.0 && (m.who == 2.0 || m.who == 3.0) then ribs(planned, pink) else none)])
  // Look ahead leaves instances alone, so it draws the ball's path and one Gyro.
  |> Scene.instanced([Instance.at(Vec3.make(0.0, 0.0, 0.0))])

let draw = (m: Model, tts) =>
  Frame.createLit(Camera3D.lookAt(eye, look), Scene.group([
    floor, legs, Scene.group(List.range(towers) |> List.map(tower)),
    slab(-14.0, gapFrom), slab(gapTo, 15.0),
    Scene.group(ramps |> List.map(ramp)), (if m.y < -0.9 then none else marble(m)), gyro(m, tts)]),
    lights([Light.point(Vec3.make(m.x, m.y + 0.9, 0.9), times(if m.y < 0.0 then 0.0 else 1.0, amber), 1.1, 2.4)]))
    |> Frame.withFog(Fog.linear(12.0, 52.0, horizon)) |> Frame.withSkyGradient(zenith)
