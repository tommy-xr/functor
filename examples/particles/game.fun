// particles — Scene.particles: chips off a wall, sparks off a grinder, smoke
// from a pipe. Every particle is described once, as it is born, and the engine
// places it from the clock: the model holds nothing that moves. SPACE throws
// another burst of chips; hold S for slow motion.
//
//   functor -d examples/particles run native

let noise = (n: float): float => let s = Math.sin(n * 127.1) * 43758.5453 in s - Math.floor(s)
let spread = (n: float): float => 2.0 * noise(n) - 1.0
let grey = (k: float) => Color.rgb(k, k, k)

// What each kind does once it is thrown.
let chips = Particle.motion() |> Particle.gravity(9.8) |> Particle.bounce(0.35) |> Particle.shrink(0.1)
let sparks = Particle.motion() |> Particle.gravity(9.8) |> Particle.shrink(1.0) |> Particle.fade(Color.rgb(1.0, 0.2, 0.02), 1.0)
let smoke = Particle.motion() |> Particle.drag(1.2) |> Particle.rise(0.5) |> Particle.grow(3.0)
  |> Particle.appear(0.1) |> Particle.fade(grey(0.0), 1.5)

let wallZ = 1.0
// One burst: each a slab of its own size and turn, off the wall and up.
let burst = (at: Vec3.t, born: float): List<Particle.t> => List.range(60.0) |> List.map((i) =>
  let k = born * 91.0 + i * 7.0 in
  Instance.at(Vec3.add(at, Vec3.make(0.15 * spread(k), 0.15 * spread(k + 1.0), 0.0)))
    |> Instance.scaleXYZ(0.05 + 0.12 * noise(k + 2.0), 0.05 + 0.09 * noise(k + 3.0), 0.03)
    |> Instance.rotateX(Angle.radians(6.3 * noise(k + 4.0))) |> Instance.rotateZ(Angle.radians(3.0 * spread(k + 5.0)))
    |> Instance.tint(grey(0.6 + 0.4 * noise(k + 6.0)))
    |> Particle.thrown(Vec3.make(2.0 * spread(k + 7.0), 1.0 + 2.5 * noise(k + 8.0), -1.0 - 2.5 * noise(k + 9.0)), Angle.radians(14.0 * spread(k + 10.0)), born, 8.0)
    |> Particle.landsAt(0.0))

// The grinder and the pipe never stop: a cycle of births, drawn again each time round.
let cycle = 4.0
let everywhen = (count: float, one: (float, float) => Particle.t): List<Particle.t> =>
  List.range(2.0 * count) |> List.map((i) => one(Math.mod(i, count), (i / count - 1.0) * cycle))
let flung = everywhen(600.0, (i, born) =>
  let v = Vec3.make(-3.0 - 2.0 * noise(i), 1.5 + 2.0 * noise(i + 0.3), 1.2 * spread(i + 0.6)) in
  Instance.at(Vec3.make(3.6, 1.0, -0.4)) |> Instance.scale(0.05) |> Instance.tint(Color.rgb(1.0, 0.85, 0.5))
    |> Particle.thrown(v, 0deg, born, 0.3 + 0.5 * noise(i + 0.9)))
let puffs = everywhen(80.0, (i, born) =>
  Instance.at(Vec3.make(-3.6, 1.6, 0.0)) |> Instance.scale(0.35) |> Instance.tint(grey(0.16))
    |> Particle.thrown(Vec3.make(0.5 * spread(i), 1.6 + 0.5 * noise(i + 0.4), 0.5 * spread(i + 0.7)), 0deg, born, 3.5))

type Model = { clock: float, slow: bool, thrown: List<Particle.t> }
let hitAt = (n: float): Vec3.t => Vec3.make(1.2 * spread(n + 0.2), 2.0 + 0.5 * spread(n + 0.8), wallZ - 0.12)
let init: Model = { clock: 0.0, slow: false, thrown: List.flatten([burst(hitAt(1.0), 0.0), burst(hitAt(2.0), 1.5), burst(hitAt(3.0), 1.8)]) }

let tick = (model: Model, dt: float, _tts: float): Model => { model with clock: model.clock + (if model.slow then 0.15 * dt else dt) }

// The newest kept: the oldest are over first.
let most = 1200.0
let input = (model: Model, key, isDown: bool): Model =>
  match key with
  | Key.S => { model with slow: isDown }
  | Key.Space =>
    if isDown then model
    else
      let all = model.thrown |> List.append(burst(hitAt(model.clock), model.clock)) in
      { model with thrown: List.drop(Math.max(0.0, List.length(all) - most), all) }
  | _ => model

// A soft round puff.
let across = 32.0
let puffLook = Texture.fromPixels({ width: across, height: across, format: Texture.Rgba8, colorSpace: Texture.Linear,
  pixels: Bytes.fromU8(List.range(across * across) |> List.concatMap((i) =>
    let (x, y) = (Math.mod(i, across) - 15.5, Math.floor(i / across) - 15.5) in
    let left = Math.clamp01(1.0 - Math.hypot(x, y) / 15.5) in
    let k = Math.round(255.0 * left * left) in [k, k, k, 255.0])) })

let block = (x: float, y: float, z: float, w: float, h: float, d: float, color) =>
  Scene.cube() |> Scene.scaleXYZ(w, h, d) |> Scene.translate(Vec3.make(x, y, z)) |> Scene.lit(color)
let set = Scene.group([
  Scene.plane() |> Scene.scale(30.0) |> Scene.lit(grey(0.32)),
  block(0.0, 1.6, wallZ, 4.2, 3.2, 0.2, Color.rgb(0.66, 0.6, 0.52)),
  block(3.6, 0.45, -0.4, 0.5, 0.9, 0.5, grey(0.25)),
  Scene.cylinder() |> Scene.scaleXYZ(0.4, 1.6, 0.4) |> Scene.translate(Vec3.make(-3.6, 0.8, 0.0)) |> Scene.lit(grey(0.2)) ])

let draw = (model: Model, _tts: float) =>
  let round = Math.mod(model.clock, cycle) in
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(0.0, 2.6, -8.0), Vec3.make(0.0, 1.5, 0.0)),
    Scene.group([
      set,
      Scene.cube() |> Scene.lit(Color.rgb(0.74, 0.68, 0.6)) |> Scene.particles(model.clock, chips, model.thrown),
      Scene.cube() |> Scene.emissive(grey(1.0)) |> Scene.particles(round, sparks, flung) |> Scene.castShadows(false),
      Scene.billboard() |> Scene.additiveTexture(grey(1.0), puffLook) |> Scene.particles(round, smoke, puffs) ]),
    [ Light.ambient(grey(0.25)), Light.directional(Vec3.make(0.5, -1.0, 0.7), Color.rgb(1.0, 0.97, 0.9), 0.9) |> Light.castShadows ])

expect List.length(burst(hitAt(1.0), 0.0)) == 60.0
expect (let m = input(input(init, Key.Space, true), Key.Space, false) in List.length(m.thrown) == 240.0)
expect input(init, Key.S, true).slow
