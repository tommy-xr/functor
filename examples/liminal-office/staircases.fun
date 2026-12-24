// Two staircases out in the wild, by themselves, that go nowhere. One is out
// of somebody's hall, in among the firs: its lamp is on, and at the top a pair
// of slippers faces the drop. The other is a town's, concrete, four flights up
// off an open field to a doormat, a doorbell and a porch light.
//
// Built as the roadside sites are (kit.fun), fronts to the south, but for a
// pad: they stand straight on the ground, which may fall `reach` behind the
// foot. island.mjs places them (`staircases`).

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let noise = Furniture.noise
let sides = [-1.0, 1.0]
let reach = 2.8
// A flight's walk, from under its foot to its last nosing: `rise` and `going` a step.
let walk = (wide: float, rise: float, going: float, steps: float, y: float, z: float): Parks.Turned =>
  Kit.ramp(v(0.0, y - 0.6 * rise, z - 1.6 * going), v(0.0, y + steps * rise, z + (steps - 1.0) * going), wide)

// ---- Out of a hall -----------------------------------------------------------------------------

let hallSize: Kit.Plot = { w: 3.0, d: 7.0 }
let hall = { steps: 15.0, rise: 0.185, going: 0.27, half: 0.5, foot: -2.4, land: 1.1 }
let hallTop = hall.steps * hall.rise
// Where the last riser is, and the landing's far edge.
let hallHead = hall.foot + (hall.steps - 1.0) * hall.going
let hallEnd = hallHead + hall.land
let hallZ = (k: float): float => hall.foot + k * hall.going
let hallSteps = List.range(hall.steps - 1.0)
let cream = c(0.60, 0.56, 0.47)
let oak = c(0.17, 0.085, 0.04)
let brass = c(0.62, 0.44, 0.16)
// How high the nosings' line is at `z`.
let hallLine = (z: float): float => Math.min(hallTop, (z - hall.foot) / hall.going * hall.rise + hall.rise)
let hallWalk = walk(2.0 * hall.half, hall.rise, hall.going, hall.steps, 0.0, hall.foot)
let railUp = 0.88
let hallRails = sides |> List.concatMap((s) => let x = s * (hall.half - 0.03) in
  [Kit.railing(v(x, hall.rise, hall.foot), v(x, hallTop, hallHead)), Kit.railing(v(x, hallTop, hallHead), v(x, hallTop, hallEnd))])
// Under the steps, each a box back to the landing, and the landing.
let hallBody = List.append([box(0.0, 0.0 - reach, (hall.foot + hallEnd) / 2.0, 0.92, reach, hallEnd - hall.foot), box(0.0, 0.0, (hallHead + hallEnd) / 2.0, 0.92, hallTop - 0.035, hall.land)],
  hallSteps |> List.map((k) => box(0.0, k * hall.rise, (hallZ(k) + hallHead) / 2.0, 0.92, hall.rise, hallHead - hallZ(k))))
// A panel's moulding on side `s`, `z0` to `z1`, up to `y1`.
let moulding = (s: float, z0: float, z1: float, y0: float, y1: float): List<Parks.Turned> =>
  let x = s * 0.467 in
  List.append([y0, y1] |> List.map((y) => box(x, y - 0.015, (z0 + z1) / 2.0, 0.022, 0.03, z1 - z0)), [z0, z1] |> List.map((z) => box(x, y0, z, 0.022, y1 - y0, 0.03)))
let panels = List.range(5.0) |> List.map((k) => let z = hall.foot + 0.95 + 0.56 * k in (z, z + 0.46))
// The cupboard's door is in the east side, a crack of light round it.
let cupboard = { z0: hallHead + 0.14, z1: hallHead + 0.86, y: 1.86 }
let slipper = (x: float, turn: float, parts: List<Parks.Turned>): List<Parks.Turned> => parts |> List.map((b) => Rounds.set(turn, 0.0, b) |> Kit.shift(x, hallTop + 0.012, hallEnd - 0.20))
let slippers = [(-0.09, -0.10), (0.085, 0.06)]
let onSlippers = (parts: List<Parks.Turned>): List<Parks.Turned> => slippers |> List.concatMap((e) => let (x, turn) = e in slipper(x, turn, parts))
let globe = v(0.0 - hall.half + 0.03, hall.rise + 1.44, hall.foot)
let hallStill = Scene.group([
  Kit.clad(Finishes.stucco, cream, hallBody),
  // Panelled sides, the string along the steps, and the balusters, two to a tread.
  Kit.painted(cream, List.flatten([
    sides |> List.concatMap((s) => panels |> List.concatMap((p) => let (z0, z1) = p in let y = hallLine(z0) - 0.42 in if y < 0.3 then [] else moulding(s, z0, z1, 0.16, y))),
    moulding(-1.0, cupboard.z0, cupboard.z1, 0.16, cupboard.y), moulding(-1.0, cupboard.z0, cupboard.z1, cupboard.y + 0.16, hallTop - 0.2),
    moulding(1.0, cupboard.z0, cupboard.z1, cupboard.y + 0.16, hallTop - 0.2),
    sides |> List.map((s) => box(s * 0.468, 0.0 - reach, (hall.foot + hallEnd) / 2.0, 0.02, reach + 0.10, hallEnd - hall.foot)),
    sides |> List.map((s) => Parks.beam(v(s * 0.472, hall.rise - 0.23, hall.foot + 0.12), v(s * 0.472, hallTop - 0.23, hallHead + 0.12), 0.026, 0.15)),
    sides |> List.concatMap((s) => hallSteps |> List.concatMap((k) => [0.05, 0.185] |> List.concatMap((dz) =>
      let (z, y) = (hallZ(k) + dz, (k + 1.0) * hall.rise) in
      let up = hallLine(z) + railUp - y in
      [box(s * 0.47, y, z, 0.034, 0.16, 0.034), box(s * 0.47, y + 0.16, z, 0.021, up - 0.34, 0.021), box(s * 0.47, y + up - 0.18, z, 0.034, 0.18, 0.034)]))),
    sides |> List.concatMap((s) => List.range(6.0) |> List.map((k) => box(s * 0.47, hallTop, hallHead + 0.18 + 0.145 * k, 0.024, railUp, 0.024))),
    // The cupboard's door: a leaf in a frame.
    [box(0.474, 0.06, (cupboard.z0 + cupboard.z1) / 2.0, 0.02, cupboard.y - 0.10, cupboard.z1 - cupboard.z0 - 0.06)],
    [cupboard.z0 - 0.02, cupboard.z1 + 0.02] |> List.map((z) => box(0.476, 0.0, z, 0.034, cupboard.y + 0.05, 0.07)), [box(0.476, cupboard.y + 0.0, (cupboard.z0 + cupboard.z1) / 2.0, 0.034, 0.07, cupboard.z1 - cupboard.z0 + 0.11)]])),
  Kit.glowing(c(1.0, 0.74, 0.36), [box(0.466, 0.035, (cupboard.z0 + cupboard.z1) / 2.0, 0.012, cupboard.y - 0.045, cupboard.z1 - cupboard.z0 - 0.03)]),
  // Oak: treads, the landing's boards, torn off where the house was, and the rails and posts.
  Kit.clad(Finishes.stucco, oak, List.flatten([
    hallSteps |> List.map((k) => box(0.0, (k + 1.0) * hall.rise - 0.035, hallZ(k) + hall.going / 2.0 - 0.014, 1.02, 0.035, hall.going + 0.028)),
    List.range(8.0) |> List.map((k) => let torn = 0.04 + 0.34 * noise(17.0 + 5.0 * k) in box(-0.448 + 0.128 * k, hallTop - 0.035, (hallHead - 0.028 + hallEnd + torn) / 2.0, 0.124, 0.035, hall.land + torn + 0.028)),
    [-0.36, 0.0, 0.36] |> List.map((x) => let torn = 0.10 + 0.30 * noise(3.0 + 9.0 * x) in box(x, hallTop - 0.22, hallEnd + torn / 2.0, 0.05, 0.18, torn)),
    sides |> List.concatMap((s) => [
      Parks.beam(v(s * 0.47, hall.rise + railUp, hall.foot), v(s * 0.47, hallTop + railUp, hallHead), 0.062, 0.05), box(s * 0.47, hallTop + railUp - 0.025, (hallHead + hallEnd) / 2.0, 0.062, 0.05, hall.land),
      box(s * 0.47, 0.0, hall.foot, 0.095, hall.rise + 1.08, 0.095), box(s * 0.47, hallTop - 0.3, hallHead, 0.095, 1.38, 0.095), box(s * 0.47, hallTop - 0.3, hallEnd - 0.05, 0.095, 1.38, 0.095)])])),
  Rounds.balls(oak, List.append([box(0.47, hall.rise + 1.07, hall.foot, 0.13, 0.13, 0.13)], sides |> List.concatMap((s) => [hallHead, hallEnd - 0.05] |> List.map((z) => box(s * 0.47, hallTop + 1.07, z, 0.13, 0.13, 0.13))))),
  // The runner, its borders, and a rod to each step.
  Kit.skinned(Asset.texture("hot-carpet.png"), 0.6, c(0.86, 0.80, 0.78), List.flatten([
    hallSteps |> List.concatMap((k) => [box(0.0, (k + 1.0) * hall.rise, hallZ(k) + hall.going / 2.0 - 0.016, 0.60, 0.010, hall.going + 0.036), box(0.0, k * hall.rise + 0.01, hallZ(k) - 0.004, 0.60, hall.rise - 0.04, 0.012)]),
    [box(0.0, hallTop, (hallHead + hallEnd) / 2.0 - 0.03, 0.60, 0.010, hall.land), box(0.0, hallTop - hall.rise + 0.01, hallHead - 0.004, 0.60, hall.rise - 0.04, 0.012)]])),
  Kit.painted(brass, List.append([box(Vec3.x(globe), hall.rise + 1.07, hall.foot, 0.10, 0.05, 0.10), box(Vec3.x(globe), hall.rise + 1.12, hall.foot, 0.03, 0.18, 0.03), box(Vec3.x(globe), hall.rise + 1.29, hall.foot, 0.11, 0.03, 0.11)],
    List.append([box(0.49, 0.92, cupboard.z0 + 0.10, 0.05, 0.05, 0.05)], List.range(hall.steps - 1.0) |> List.map((k) => box(0.0, (k + 1.0) * hall.rise + 0.008, hallZ(k + 1.0) - 0.018, 0.70, 0.016, 0.016))))),
  Rounds.ball |> Scene.emissive(c(1.0, 0.84, 0.56)) |> Scene.instanced([Parks.instanceOf(box(Vec3.x(globe), Vec3.y(globe) - 0.13, Vec3.z(globe), 0.25, 0.26, 0.25))]),
  // The slippers: a sole, a toe, and what lines them.
  Kit.painted(c(0.20, 0.13, 0.08), onSlippers([box(0.0, 0.0, 0.0, 0.092, 0.018, 0.25)])),
  Rounds.balls(c(0.34, 0.07, 0.08), onSlippers([box(0.0, -0.028, 0.055, 0.104, 0.112, 0.18)])),
  Kit.painted(c(0.60, 0.52, 0.40), onSlippers([box(0.0, 0.018, -0.055, 0.074, 0.008, 0.12)])),
])
let fromHall: Kit.Kind = { size: hallSize, still: Model.fromScene(hallStill), marks: Scene.group([]), moving: (_) => Scene.group([]),
  solids: List.flatten([[hallWalk, box(0.0, hallTop - 0.2, (hallHead + hallEnd) / 2.0, 1.0, 0.2, hall.land)], hallBody |> List.filter((b) => b.y + b.h / 2.0 < hallTop - 0.1), hallRails |> List.map((r) => r.solid)]),
  lights: [
    { x: Vec3.x(globe), y: Vec3.y(globe), z: Vec3.z(globe) - 0.25, r: 1.0, g: 0.76, b: 0.44, intensity: 1.5, range: 8.0 },
    { x: 0.95, y: 0.5, z: (cupboard.z0 + cupboard.z1) / 2.0, r: 1.0, g: 0.70, b: 0.36, intensity: 0.5, range: 3.0 },
  ], live: Kit.steady, view: (3.2, -6.0, -0.60, 0.04) }

// ---- Off a street -------------------------------------------------------------------------------

let climbSize: Kit.Plot = { w: 4.0, d: 32.0 }
let climb = { flights: 4.0, steps: 18.0, rise: 0.175, going: 0.30, wide: 2.4, foot: -13.6, land: 1.5, last: 2.6 }
let storey = climb.steps * climb.rise
let run = (climb.steps - 1.0) * climb.going
let climbTop = climb.flights * storey
// Each flight's foot; and each landing, the last one longer.
let footOf = (k: float): float => climb.foot + k * (run + climb.land)
let headOf = (k: float): float => footOf(k) + run
let longOf = (k: float): float => if k == climb.flights - 1.0 then climb.last else climb.land
let climbEnd = headOf(climb.flights - 1.0) + climb.last
let everyFlight = List.range(climb.flights)
let climbWalks = everyFlight |> List.map((k) => walk(climb.wide, climb.rise, climb.going, climb.steps, k * storey, footOf(k)))
let landings = everyFlight |> List.map((k) => box(0.0, (k + 1.0) * storey - 0.24, headOf(k) + longOf(k) / 2.0, climb.wide, 0.24, longOf(k)))
// What holds each up: a wall across, under the middle of it.
let piers = everyFlight |> List.map((k) => box(0.0, 0.0 - reach, headOf(k) + 0.7, 1.5, reach + (k + 1.0) * storey - 0.24, 0.34))
let climbRails = sides |> List.concatMap((s) => let x = s * (climb.wide / 2.0 - 0.07) in everyFlight |> List.concatMap((k) =>
  [Kit.railing(v(x, k * storey + climb.rise, footOf(k)), v(x, (k + 1.0) * storey, headOf(k))), Kit.railing(v(x, (k + 1.0) * storey, headOf(k)), v(x, (k + 1.0) * storey, headOf(k) + longOf(k)))]))
let eachStep = everyFlight |> List.concatMap((k) => List.range(climb.steps - 1.0) |> List.map((j) => (k * storey + (j + 1.0) * climb.rise, footOf(k) + j * climb.going, j)))
// Paving before it, sloped down to the ground.
let pad = [box(0.0, 0.0 - reach, climb.foot - 0.4, climb.wide + 0.5, reach + 0.02, 1.0), Kit.ramp(v(0.0, -0.42, climb.foot - 2.3), v(0.0, 0.02, climb.foot - 0.88), climb.wide + 0.5)]
// At the top: the porch light on its post, and the bell on its own.
let porch = { x: 1.0, z: climbEnd - 0.12, y: climbTop + 2.25 }
let bell = { x: -0.72, z: climbEnd - 0.10 }
let milk = [(0.62, 0.42), (0.74, 0.36)]
let climbStill = Scene.group([
  Kit.clad(Finishes.stucco, grey(0.46), List.flatten([pad, landings,
    eachStep |> List.map((e) => let (y, z, _) = e in box(0.0, y - climb.rise - 0.03, z + climb.going / 2.0, climb.wide, climb.rise + 0.03, climb.going + 0.004)),
    // The slab under them.
    everyFlight |> List.map((k) => Parks.beam(v(0.0, k * storey - 0.10, footOf(k) + 0.02), v(0.0, (k + 1.0) * storey - climb.rise - 0.10, headOf(k) + 0.02), climb.wide - 0.02, 0.20))])),
  Kit.concrete(grey(0.40), piers),
  Kit.painted(c(0.40, 0.31, 0.07), eachStep |> List.map((e) => let (y, z, _) = e in box(0.0, y - 0.03, z + 0.024, climb.wide - 0.3, 0.032, 0.055))),
  Kit.steel(grey(0.46), climbRails |> List.concatMap((r) => r.bars)),
  // Lamps in the risers, all the way up.
  Kit.glowing(c(1.0, 0.86, 0.60), eachStep |> List.concatMap((e) => let (y, z, j) = e in if Math.mod(j, 4.0) != 2.0 then [] else sides |> List.map((s) => box(s * 0.92, y - 0.115, z - 0.003, 0.15, 0.045, 0.012)))),
  Kit.painted(grey(0.05), List.flatten([
    [box(porch.x, climbTop, porch.z, 0.08, porch.y - climbTop + 0.44, 0.08), box(porch.x - 0.17, porch.y + 0.38, porch.z, 0.42, 0.04, 0.04), box(porch.x - 0.34, porch.y + 0.30, porch.z, 0.32, 0.05, 0.32), box(porch.x - 0.34, porch.y - 0.05, porch.z, 0.26, 0.03, 0.26)],
    sides |> List.concatMap((sx) => sides |> List.map((sz) => box(porch.x - 0.34 + 0.115 * sx, porch.y - 0.04, porch.z + 0.115 * sz, 0.016, 0.35, 0.016))),
    [box(bell.x, climbTop, bell.z, 0.06, 1.12, 0.06), box(bell.x, climbTop + 1.02, bell.z - 0.035, 0.09, 0.16, 0.02)]])),
  Kit.glowing(c(1.0, 0.80, 0.48), [box(porch.x - 0.34, porch.y - 0.02, porch.z, 0.18, 0.31, 0.18)]),
  Kit.glowing(c(1.0, 0.52, 0.18), [box(bell.x, climbTop + 1.075, bell.z - 0.05, 0.03, 0.03, 0.02)]),
  // The mat, worn in the middle, and the milk.
  Kit.clad(Finishes.turf, c(0.30, 0.17, 0.07), [box(0.0, climbTop, climbEnd - 0.40, 0.84, 0.022, 0.50)]),
  Kit.clad(Finishes.turf, c(0.40, 0.27, 0.13), [box(0.0, climbTop + 0.022, climbEnd - 0.40, 0.42, 0.003, 0.26)]),
  Kit.painted(c(0.05, 0.03, 0.02), [-0.23, 0.23] |> List.map((dz) => box(0.0, climbTop + 0.018, climbEnd - 0.40 + dz, 0.84, 0.007, 0.03))),
  Scene.group(milk |> List.map((e) => let (x, dz) = e in Rounds.turned(10.0, [(0.036, 0.0), (0.038, 0.13), (0.018, 0.19), (0.020, 0.225)]) |> Scene.lit(c(0.74, 0.73, 0.68)) |> Scene.translate(v(x, climbTop, climbEnd - dz)))),
])
let offStreet: Kit.Kind = { size: climbSize, still: Model.fromScene(climbStill),
  marks: Kit.stains(Asset.texture("motel-grime.png"), everyFlight |> List.map((k) => Kit.hung(0.0, (k + 1.0) * storey - 0.24, headOf(k) + 0.52, 1.5, 1.5 + 0.4 * k))),
  moving: (_) => Scene.group([]),
  solids: List.flatten([pad, climbWalks, landings, piers, climbRails |> List.map((r) => r.solid), [box(porch.x, climbTop, porch.z, 0.1, 2.4, 0.1), box(bell.x, climbTop, bell.z, 0.1, 1.2, 0.1)]]),
  lights: [
    { x: porch.x - 0.34, y: porch.y, z: porch.z - 0.4, r: 1.0, g: 0.78, b: 0.48, intensity: 1.8, range: 12.0 },
    { x: 0.0, y: 1.3, z: climb.foot, r: 1.0, g: 0.82, b: 0.56, intensity: 0.7, range: 7.0 },
  ], live: Kit.steady, view: (-9.0, -22.0, 0.42, 0.20) }

// By the names island.mjs gives them.
let kinds: List<(string, Kit.Kind)> = [("hall", fromHall), ("climb", offStreet)]
