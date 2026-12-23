// The power plant's checks (powerPlant.fun; roadsideTests.fun's cover every site).

let deck = PowerPlant.deck
let bath = PowerPlant.bath
let below: List<Parks.Turned> = RoadsideTests.inTheWay(PowerPlant.apron, PowerPlant.solids)
let above: List<Parks.Turned> = RoadsideTests.inTheWay(deck, PowerPlant.solids)
let clear = RoadsideTests.clearWalk
let foot = PowerPlant.edge - 3.0
// In at the door to the foot of the stairs, no other way in, and up them.
expect clear(below, 0.0, -28.0, 0.0, foot - 0.5)
expect RoadsideTests.onlyFront(PowerPlant.outer, PowerPlant.mid)
expect Math.atan2(deck - PowerPlant.apron, PowerPlant.edge - foot) < 0.65 && clear(above, 0.0, foot + 1.0, 0.0, PowerPlant.edge + 1.0)
// Round the water on both sides to the sofa and the controls.
expect PowerPlant.sides |> List.all((s) => clear(above, 0.0, -3.4, 6.7 * s, -3.4) && clear(above, 6.7 * s, -3.4, 6.7 * s, 18.0) && clear(above, 6.7 * s, 18.0, 0.0, 18.0))
expect clear(above, -3.4, 18.0, -3.4, 23.0) && clear(above, -3.4, 21.8, -1.2, 21.8)
// The rails keep you out of it from every side.
expect not clear(above, 3.0, -2.0, 3.0, bath.z0) && not clear(above, 0.0, 17.0, 0.0, bath.z1) && (PowerPlant.sides |> List.all((s) => not clear(above, 7.0 * s, 8.0, bath.x * s, 8.0)))
// The fuel is under the water, and the ball stays between a rope and the side.
expect PowerPlant.cells |> List.all((e) => let (_, b) = e in b.y + b.h / 2.0 < bath.water - 0.5)
expect List.range(200.0) |> List.all((k) => let (x, z) = PowerPlant.ballAt(7.0 * k) in x > 1.87 + 0.3 && x < bath.x - 0.25 && z > bath.z0 + 0.25 && z < bath.z1 - 0.25)
