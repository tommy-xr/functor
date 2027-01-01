// The F has to clear the gap. Change a number and the game follows as you type.
open Neon

let speed = 5.0
let gravity = 9.8
let ramps = []
let towers = 0.0

// The track: two slabs with a gap between them.
let deck = 1.0
let gapFrom = -1.4
let gapTo = 3.0
let startX = -9.5
let endX = 10.5
let radius = 0.34
// Falling this far, it is gone.
let bottom = -7.0

type Ramp = { at: float, run: float, rise: float }
let rampAt = (x: float): List<Ramp> => ramps |> List.filter((r: Ramp) => x >= r.at && x < r.at + r.run)
let ground = (x: float): float =>
  if x > gapFrom && x < gapTo then -10.0 else
  match rampAt(x) with
  | [r, ..rest] => deck + r.rise * (x - r.at) / r.run
  | _ => deck

// `plan` shows the outline of the ramp Lop is about to add; `gone` is when it fell in.
type Model = { t: float, x: float, y: float, vy: float, plan: bool, gone: float }
let init: Model = { t: 0.0, x: startX, y: deck, vy: 0.0, plan: false, gone: 0.0 }

let input = (m: Model, key, isDown): Model =>
  if not isDown then m else
  match key with
  | Key.Num1 => { m with plan: true }
  | Key.Num0 => { m with plan: false }
  | Key.Space => if m.y <= ground(m.x) + 0.01 then { m with vy: 2.6, y: m.y + 0.02 } else m
  | _ => m

let tick = (was: Model, dt, tts): Model =>
  let m = { was with t: was.t + dt } in
  let again = { m with x: startX, y: deck, vy: 0.0 } in
  // Below the deck the singularity takes over: less forward, more inward.
  let pull = Math.clamp01((deck - 0.3 - m.y) / 2.5) in
  let ahead = m.x + (speed * (1.0 - pull) + 6.0 * pull * (Abyss.hole - m.x)) * dt in
  // The far slab stops anything that comes in too low.
  let x = if m.y < deck - 0.12 && m.x < gapTo && ahead + radius > gapTo then m.x else ahead in
  let floorNow = ground(m.x) in
  let floorNext = ground(x) in
  if m.y < bottom then (if m.t - m.gone < 0.6 then m else again)
  else if x > endX then again
  // On the floor, or a ramp just appeared under it: follow the floor.
  else if m.y >= deck - 0.005 && m.y < floorNow + 0.005 && floorNext >= floorNow then { m with x: x, y: floorNext, vy: (floorNext - floorNow) / dt }
  else
    let vy = m.vy - gravity * dt in
    let y = m.y + vy * dt in
    if y < floorNext && m.y >= floorNext - 0.12 then { m with x: x, y: floorNext, vy: 0.0 }
    else { m with x: x, y: y, vy: vy, gone: m.t }

// Pictures
let depth = 1.3
let slab = (from: float, to_: float) =>
  let h = depth / 2.0 in let low = deck - 0.34 in
  // The outline of the end that faces the gap.
  let lip = if to_ == gapFrom then to_ else from in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(to_ - from, 0.34, depth) |> Scene.lit(Color.rgb(0.06, 0.04, 0.14)) |> at((from + to_) / 2.0, deck - 0.17, 0.0),
    beam((from, deck, h), (to_, deck, h), 0.05, cyan), beam((from, deck, 0.0 - h), (to_, deck, 0.0 - h), 0.035, cyan),
    beam((from, low, h), (to_, low, h), 0.04, pink),
    beam((lip, deck, h), (lip, deck, 0.0 - h), 0.05, cyan), beam((lip, low, h), (lip, deck, h), 0.05, cyan),
    beam((lip, low, 0.0 - h), (lip, deck, 0.0 - h), 0.035, cyan), beam((lip, low, h), (lip, low, 0.0 - h), 0.04, pink)])
// A neon line: a bright core inside two wider, fainter ones.
let beam = (a, b, w: float, c) =>
  let (ax, ay, az) = a in let (bx, by, bz) = b in
  let from = Vec3.make(ax, ay, az) in let to_ = Vec3.make(bx, by, bz) in
  let len = Vec3.length(to_ |> Vec3.sub(from)) in
  let mid = Vec3.make((ax + bx) / 2.0, (ay + by) / 2.0, (az + bz) / 2.0) in
  let rod = (k) => Scene.cube() |> Scene.scaleXYZ(k, k, len) in
  let dir = to_ |> Vec3.sub(from) |> Vec3.normalize in
  Scene.group([rod(w) |> Scene.emissive(hot(c)), rod(w * 1.9) |> Scene.additive(Color.scale(0.22, c)), rod(w * 3.2) |> Scene.additive(Color.scale(0.08, c))])
    |> pose(mid, dir, if Math.abs(Vec3.y(dir)) > 0.9 then Vec3.make(0.0, 0.0, 1.0) else up)
let ribs = (r: Ramp, c) =>
  let h = depth / 2.0 in
  let x1 = r.at + r.run in let y1 = deck + r.rise in
  Scene.group([
    beam((r.at, deck, h), (x1, y1, h), 0.04, c), beam((r.at, deck, 0.0 - h), (x1, y1, 0.0 - h), 0.04, c),
    beam((x1, deck, h), (x1, y1, h), 0.04, c), beam((x1, deck, 0.0 - h), (x1, y1, 0.0 - h), 0.04, c),
    beam((x1, y1, h), (x1, y1, 0.0 - h), 0.04, c), beam((x1, deck, h), (x1, deck, 0.0 - h), 0.04, c),
    beam((r.at, deck, h), (r.at, deck, 0.0 - h), 0.04, c)])
// A wedge one unit long, high and deep, stretched to fit each ramp.
let wedge = Sketch.polygon([{ x: 0.0, y: 0.0 }, { x: 1.0, y: 0.0 }, { x: 1.0, y: 1.0 }])
  |> Solid.extrude(1.0) |> Solid.translate(Vec3.make(0.0, 0.0, -0.5)) |> Solid.rotateX(90deg) |> part
let ramp = (r: Ramp) =>
  // Struts under the slope, each as tall as the slope is there.
  let strut = (k) => beam((r.at + r.run * k, deck, depth / 2.0 + 0.01), (r.at + r.run * k, deck + r.rise * k, depth / 2.0 + 0.01), 0.012, pink) in
  Scene.group([
    wedge |> Scene.scaleXYZ(r.run, r.rise, depth) |> Scene.emissive(Color.rgb(0.17, 0.05, 0.36)) |> at(r.at, deck, 0.0),
    Scene.group([0.4, 0.6, 0.8] |> List.map(strut)), ribs(r, violet)])

// The Functor mark in 3D: three sharp pieces, one unit tall, standing at the origin.
let pieces = [
  Sketch.polygon([{ x: -24.01, y: 75.38 }, { x: 0.76, y: 100.00 }, { x: 29.64, y: 100.00 }, { x: 11.40, y: 81.61 }, { x: 1.22, y: 81.61 }, { x: -24.01, y: 56.38 }]),
  Sketch.polygon([{ x: -24.01, y: 52.28 }, { x: -6.53, y: 69.45 }, { x: -6.53, y: 13.53 }, { x: -24.01, y: 0.00 }]),
  Sketch.polygon([{ x: -3.34, y: 62.46 }, { x: 23.25, y: 62.46 }, { x: 8.66, y: 47.87 }, { x: -3.34, y: 47.87 }])]
let body = pieces |> List.map((p) => p |> front(24.0, 1.6)) |> Scene.group
let face = pieces |> List.map((p) => p |> Sketch.offset(-1.8) |> front(25.0, 0.4)) |> Scene.group
// A thin glow behind the letter, so its three pieces stay apart.
let halo = [2.5, 5.0, 8.0, 12.0] |> List.map((k) => pieces |> List.map((p) => p |> Sketch.offset(k) |> front(1.0, 0.2)) |> Scene.group |> at(0.0, 0.0, -13.0))
let tall = 0.0145
let mark3d = (m: Model) =>
  // It leans the way it is moving: up the ramp, over the top, and down.
  let lean = (match rampAt(m.x) with | [r, ..rest] => Math.atan2(r.rise, r.run) | _ => if m.y > ground(m.x) + 0.01 || m.y < deck then Math.atan2(m.vy, speed) else 0.0) in
  Scene.group([
    body |> Scene.lit(Color.rgb(0.42, 0.10, 0.62)),
    body |> Scene.reflection(Color.rgb(2.8, 1.6, 3.2), 0.40),
    face |> Scene.emissive(Color.rgb(0.30, 0.90, 1.0)),
    halo |> List.map((h) => h |> Scene.additive(Color.scale(0.13, cyan))) |> Scene.group])
    |> Scene.scale(tall * Math.clamp01(1.0 - (deck - m.y) / (deck - bottom))) |> Scene.rotateY(-12deg) |> Scene.rotateZ(Angle.radians(lean))
    |> at(m.x, m.y + 0.07 + 0.03 * Math.sin(m.t * 6.0), 0.0)

let legs = [-8.2, -5.4, -2.6, 4.2, 7.0, 9.8] |> List.map((x) =>
  let foot = Abyss.sink(x - Abyss.hole, 0.36) in let top = deck - 0.34 in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(0.16, top - foot, 0.7) |> Scene.lit(Color.rgb(0.10, 0.07, 0.22)) |> at(x, (top + foot) / 2.0, 0.0),
    beam((x, foot, 0.36), (x, top, 0.36), 0.03, violet)])) |> Scene.group

let tower = (i: float) =>
  let h = 1.2 + 2.4 * Math.abs(Math.sin(i * 12.9898)) in
  let w = 1.0 + 0.5 * Math.abs(Math.sin(i * 7.3)) in
  let x = -16.5 + i * 35.0 / towers in
  let lit = List.range(Math.floor(h * 2.2)) |> List.map((k) =>
    if Math.sin(i * 3.1 + k * 5.7) < -0.3 then none else
    Scene.cube() |> Scene.scaleXYZ(w * 0.62, 0.06, 0.02) |> Scene.emissive(Color.scale(0.75, if Math.mod(i, 3.0) == 0.0 then pink else cyan)) |> at(0.0, 0.35 + k * 0.42, w / 2.0 + 0.02)) in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(w, h, w) |> Scene.emissive(Color.rgb(0.035, 0.02, 0.09)) |> at(0.0, h / 2.0, 0.0),
    Scene.group(lit)]) |> at(x, 0.0, -13.0 - 2.0 * Math.abs(Math.sin(i * 2.1)))

// The ramp the landing page adds (site/src/landing.ts), and its camera.
let planned: Ramp = { at: -3.2, run: 1.8, rise: 1.2 }
let eye = Vec3.make(0.8, 4.6, 9.2)
let look = Vec3.make(0.8, 1.3, 0.0)

let draw = (m: Model, tts) =>
  Frame.createLit(Camera3D.lookAt(eye, look), Scene.group([
    Abyss.abyss, legs, Scene.group(List.range(towers) |> List.map(tower)),
    slab(-14.0, gapFrom), slab(gapTo, 15.0),
    Scene.group(ramps |> List.map(ramp)), (if m.plan then ribs(planned, pink) else none),
    (if m.y < bottom then none else mark3d(m))]),
    lights([Light.point(Vec3.make(m.x, m.y + 0.9, 0.9), Color.scale(if m.y < deck then 0.0 else 1.0, amber), 1.1, 2.4)]))
    |> Frame.withFog(Fog.linear(14.0, 54.0, horizon)) |> Frame.withSkyGradient(zenith)
