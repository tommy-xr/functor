// Gyro: wheels within wheels, their rims full of eyes, balanced on a needle of light.
open Neon
let ring = (r, half, deep) => washer(r, half) |> front(deep, 0.7)
let outer = ring(25.0, 2.6, 4.4)
let middle = ring(19.0, 1.5, 4.0)
let inner = ring(14.6, 1.2, 3.6)
let outerIn = hoop(22.0, 0.42)
let outerOut = hoop(28.0, 0.32)
let middleIn = hoop(17.2, 0.40)
let innerIn = hoop(13.1, 0.34)
let globe = Solid.sphere(9.6) |> part
let iris = hoopFine(5.4, 0.62)
let irisSmall = hoopFine(3.0, 0.62)
let irisFine = hoopFine(7.3, 0.22)
let pupil = orb(1.2)
let smile = strokeFine(0.75, [(-5.4, -1.2, 0.0), (-3.6, 1.7, 0.4), (0.0, 3.0, 0.8), (3.6, 1.7, 0.4), (5.4, -1.2, 0.0)])
let flat = strokeFine(0.75, [(-5.6, 1.6, 0.0), (0.0, 0.0, 0.9), (5.6, -2.4, 0.0)])

// Small eyes on the outer rim: a glass bead, a neon iris, a spark.
let bead = Solid.sphere(2.1) |> part |> glass
let beadIris = hoopFine(1.15, 0.26)
let spark = Solid.sphere(0.5) |> part |> Scene.emissive(Color.rgb(1.0, 1.0, 1.0))
let eyeOn = (c, p, open) => Scene.group([bead, Scene.group([beadIris |> glow(c, p * 0.8), spark]) |> at(0.0, 0.0, 1.9)]) |> Scene.scaleXYZ(1.0, open, 1.0)
let count = 10.0
let rimEyes = (c, p, t, sleepy) => List.range(count) |> List.map((i) =>
  let a = i * 360.0 / count + 18.0 in
  // Each blinks in turn round the ring.
  let blink = if Math.mod(t * 3.0 + i * 3.0, 24.0) < 0.6 then 0.12 else 1.0 in
  eyeOn(c, p, blink * sleepy) |> Scene.rotateZ(Angle.degrees(0.0 - a)) |> at(25.0, 0.0, 2.2) |> Scene.rotateZ(Angle.degrees(a)))

// Light blades, long and short, tucked behind the rim until it needs you.
let blades = tube((k) => List.range(24.0) |> List.map((i) =>
  let long = Math.mod(i, 2.0) == 0.0 in
  rod(0.34 * k, (31.5, 0.0, 0.0), 0.12 * k, (if long then 41.0 else 35.5, 0.0, 0.0)) |> Solid.rotateY(Angle.degrees(i * 15.0))) |> Solid.group)

let needle = Solid.cone(0.4, 4.6, 11.0) |> Solid.translate(Vec3.make(0.0, 0.0, 6.6)) |> part
let cap = Solid.cone(4.6, 1.8, 3.4) |> Solid.translate(Vec3.make(0.0, 0.0, 13.8)) |> part
let collar = hoop(5.0, 0.4)
let tip = orb(0.8)

type Pose = { a: float, b: float, c: float, lean: float, sag: float, sleepy: float }
let parts = (mood: Mood, t: float): Parts =>
  let s = Math.sin(t * 1.3) in
  let p: Pose = (match mood with
    | Curious => { a: 14.0 + 6.0 * s, b: 52.0 + 14.0 * s, c: -48.0 + 10.0 * s, lean: -6.0, sag: 0.0, sleepy: 1.0 }
    | Focused => { a: 0.0, b: 0.0, c: 0.0, lean: 0.0, sag: 0.0, sleepy: 0.55 }
    | Pleased => { a: 0.0, b: t * 70.0, c: 90.0 + t * 50.0, lean: 3.0 * s, sag: 0.0, sleepy: 1.0 }
    | Waiting => { a: 0.0, b: 0.0, c: 0.0, lean: 0.0, sag: 0.0, sleepy: 1.15 }
    | Stuck => { a: 38.0, b: 64.0, c: 70.0, lean: 15.0, sag: -3.0, sleepy: 0.35 }) in
  let w = power(mood, t) in
  // They shoot out, hold, and slide back, again and again.
  let out = if mood == Waiting then Math.clamp(0.0, 1.0, 0.6 + 0.9 * Math.sin(t * 2.6)) else 0.0 in
  let one = lamp(mood, cyan) in
  let two = lamp(mood, pink) in
  let face = (match mood with
    | Focused => Scene.group([irisSmall |> glow(one, w), irisFine |> glow(two, 0.6), pupil |> glow(white, 0.5) |> Scene.scale(0.6)])
    | Pleased => smile |> glow(one, w)
    | Stuck => flat |> glow(one, Math.max(w, 0.6))
    | _ => Scene.group([iris |> glow(one, w), irisFine |> glow(two, 0.6), pupil |> glow(white, 0.7)])) in
  { reach: 43.0, lean: p.lean,
    head: Scene.group([
      (if out > 0.0 then blades |> glow(amber, 1.6 * out) |> Scene.scale(0.66 + 0.34 * out) |> Scene.rotateZ(Angle.degrees(t * 9.0)) |> at(0.0, 0.0, -4.0) else none),
      Scene.group([outer |> chrome(violet), outerIn |> glow(one, w), outerOut |> glow(two, w * 0.7), Scene.group(rimEyes(one, w, t, p.sleepy)),
        Scene.group(rimEyes(two, w, t, p.sleepy)) |> Scene.rotateY(180deg)]) |> Scene.rotateY(Angle.degrees(p.a)),
      Scene.group([middle |> chrome(pink), middleIn |> glow(two, w)]) |> Scene.rotateY(Angle.degrees(p.b)),
      Scene.group([inner |> chrome(cyan), innerIn |> glow(lamp(mood, violet), w)]) |> Scene.rotateX(Angle.degrees(p.c)),
      Scene.group([globe |> glass, face |> at(0.0, 0.0, 8.6)]) |> at(0.0, p.sag, 0.0)]),
    base: Scene.group([needle |> chrome(violet), cap |> chrome(violet), collar |> glow(two, w) |> Scene.rotateX(90deg) |> at(0.0, 12.1, 0.0), tip |> glow(one, w) |> at(0.0, 0.9, 0.0)]) }
let agent = (mood, t) => assemble(parts(mood, t))
