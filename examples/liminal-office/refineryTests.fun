// The refinery's checks (refinery.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Refinery.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Refinery.apron)
// In at the gate, past the hut, and up to the rack; the fence closes the rest.
expect clear(ground, 0.0, -20.0, 0.0, -8.0)
expect not clear(ground, 12.0, -20.0, 12.0, -10.0) && not clear(ground, -12.0, -20.0, -12.0, -12.0)
// Along the front to the stairs, up them, and the catwalk's whole length.
expect clear(ground, 0.0, -9.0, 23.0, -9.0) && clear(ground, 23.0, -9.0, 23.0, Refinery.walk.z)
expect Math.abs(Refinery.ramp.tilt) < 0.65
let onWalk = at(Refinery.walk.y)
expect clear(onWalk, Refinery.walk.x1, Refinery.walk.z, Refinery.rack.x0 + 0.5, Refinery.walk.z)
expect not clear(onWalk, 0.0, Refinery.walk.z, 0.0, Refinery.walk.z - 1.5) && not clear(onWalk, 0.0, Refinery.walk.z, 0.0, Refinery.walk.z + 1.5)
// Under the rack is a maze: a straight walk along it is stopped, but there are
// ways through to the columns, and behind them.
expect not clear(ground, -25.0, -3.4, 13.0, -3.4)
expect (List.range(80.0) |> List.filter((k) => let x = -25.0 + 0.5 * k in clear(ground, x, -8.5, x, 1.0)) |> List.length) >= 8.0
expect clear(ground, -16.8, 15.8, 16.0, 15.8)
// The flare is never out, never blinding, and never still.
expect List.range(200.0) |> List.all((k) => let f = Refinery.burning(0.13 * k) in f > 0.5 && f < 1.1)
expect Refinery.burning(1.0) != Refinery.burning(1.2)
