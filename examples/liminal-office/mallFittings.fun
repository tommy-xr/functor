// What's on the mall's walls (fittings.fun). Not in the bake: shoppers.fun draws it a
// model to a cell, with its own things.

open MallLayout

let line = (cell: float, s: Layout.Side): float => MallInterior.runOf(cell, s).line
let raised = (level: float, p: Fittings.Parts): Fittings.Parts => p |> Fittings.mapped(List.map((b) => b |> Kit.shift(0.0, level * storey, 0.0)))

// The service corridor: conduit and two pipes down its north wall, sockets off it,
// a pair of breaker panels, a sprinkler main; at the far end, an extinguisher and an alarm.
let corridor = (level: float): Fittings.Parts =>
  let north = line(serviceOf(level), Layout.North) in
  let (west, east) = (line(serviceOf(level), Layout.West), line(serviceOf(level), Layout.East)) in
  Fittings.all([
    // Facing south, its `u` is -x.
    Fittings.on(Fittings.facingSouth(north), List.flatten([
      [Fittings.conduit([(0.0 - west, 2.2), (0.0 - east, 2.2)]), Fittings.panel(-30.0, 0.8, 2.2), Fittings.panel(-30.8, 0.8, 2.2), Fittings.grille(-44.0, 0.4, 0.9, 0.5), Fittings.extinguisher(-73.6), Fittings.alarm(-73.1)],
      [6.0, 18.0, 38.0, 52.0, 64.0] |> List.map((x) => Fittings.boxed(0.0 - x, 0.45, 2.2))])),
    { Fittings.none with round: [2.36, 2.54] |> List.map((y) => Kit.bar(0.10, v(west, y, north - 0.12), v(east, y, north - 0.12))),
      metal: List.range(25.0) |> List.map((k) => Kit.box(2.0 + 3.0 * k, 2.29, north - 0.09, 0.03, 0.32, 0.18)) },
    Fittings.sprinklers(lowCeiling, v(west, lowCeiling - 0.12, line(serviceOf(level), Layout.South) + 0.35), v(east, lowCeiling - 0.12, line(serviceOf(level), Layout.South) + 0.35)),
  ]) |> raised(level)

// The concourse: on the piers between shopfronts, sockets and what's for a fire; in the ceiling, its air.
let onPiers = (cell: float, s: Layout.Side, xs: List<float>): Fittings.Parts =>
  let (wall, way) = if s == Layout.South then (Fittings.facingNorth(line(cell, s)), 1.0) else (Fittings.facingSouth(line(cell, s)), -1.0) in
  Fittings.on(wall, xs |> List.map((x) => Fittings.outlet(way * x, 0.35)))
let vents = (at: List<(float, float)>): Fittings.Parts => Fittings.all(at |> List.map((e) => let (x, z) = e in Fittings.vent(x, ceiling, z, 0.55)))
let eating = Fittings.all([
  onPiers(westHall, Layout.South, [1.0, 8.05, 24.6]), onPiers(westHall, Layout.North, [1.0, 9.0, 24.6]),
  Fittings.on(Fittings.facingNorth(line(westHall, Layout.South)), [Fittings.extinguisher(25.2), Fittings.alarm(24.8)]),
  vents([(7.0, 16.2), (7.0, 25.8), (19.0, 16.2), (19.0, 25.8)]), Fittings.smoke(13.0, ceiling, 21.0)])
let waiting = Fittings.all([
  onPiers(eastHall, Layout.South, [57.4, 73.6]), onPiers(eastHall, Layout.North, [57.4, 74.6]),
  Fittings.on(Fittings.facingNorth(line(eastHall, Layout.South)), [Fittings.extinguisher(74.4), Fittings.alarm(74.0)]),
  vents([(63.0, 16.2), (63.0, 25.8), (69.0, 16.2), (69.0, 25.8)]), Fittings.smoke(66.0, ceiling, 21.0)])

let held: List<(float, Fittings.Parts)> = [(serviceOf(0.0), corridor(0.0)), (serviceOf(1.0), corridor(1.0)), (westHall, eating), (eastHall, waiting)]
// Boots, over the food court's ceiling: none come up the wall to it. They stop above the seat kept for you.
let prints = Fittings.climb(Fittings.facingEast(line(westHall, Layout.West)), -18.5, ceiling, 0.0, ceiling, 11.9)
