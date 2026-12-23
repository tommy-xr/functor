// The refinery's checks (refinery.fun; roadsideTests.fun's cover every site).

let v = Vec3.make
let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Refinery.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Refinery.apron)
// In at the gate, past the hut, and up to the rack; the fence closes the rest of the front.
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
// Every pipe goes somewhere: into the ground, a column, the ball, the rack or
// another pipe.
let into = (p: Vec3.t): bool =>
  let from = (x: float, z: float) => Math.hypot(Vec3.x(p) - x, Vec3.z(p) - z) in
  Vec3.y(p) < 0.01 || (Refinery.columns |> List.any((k) => from(k.x, k.z) < k.r && Vec3.y(p) < k.h)) || from(Refinery.ball.x, Refinery.ball.z) < 1.0
    || (Vec3.z(p) > Refinery.rack.south && Vec3.z(p) < Refinery.rack.north && (Refinery.floors |> List.any((y) => Vec3.y(p) > y - 0.01 && Vec3.y(p) < y + 0.4)))
expect List.append(Refinery.low, Refinery.crossing) |> List.all((p) => [List.head(p.points), List.last(p.points)] |> List.all((e) => e |> Option.map(into) |> Option.defaultValue(false)))
// Each flange is on its pipe.
expect Refinery.flanges |> List.all((f) => Refinery.lying |> List.any((p) => Rounds.run(p.w, p.points) |> List.any((b) =>
  Math.abs(b.tilt) < 0.1 && Math.abs(b.z - f.z) < 0.01 && Math.abs(b.y - f.y) < 0.01 && Math.abs(b.x - f.x) < b.d / 2.0)))
// The flare the night map holds is the live one's average; and it lights the
// site from as far off as it reaches. (Lamps lit only for someone inside aren't.)
let average = (f: (Kit.Lamp) => float): float => (List.range(1000.0) |> List.concatMap((k) => Refinery.live(0.37 * k)) |> List.map(f) |> List.sum) / 1000.0
expect Math.abs(average((l) => l.x) - Refinery.fire.x) < 0.1 && Math.abs(average((l) => l.intensity) - 0.8 * Refinery.fire.intensity) < 0.1
expect Roadside.island |> List.filter((s) => List.length(s.kind.live(0.0, v(0.0, 0.0, -500.0))) > 0.0) |> List.all((s) =>
  let range = s.kind.live(0.0, v(0.0, 0.0, -500.0)) |> List.map((l) => l.range) |> List.fold(Math.max, 0.0) in
  let near = (far: float) => List.length(Kit.liveNear(1.0, 0.0, [s], Site.toWorld(s.at, v(2.0, 1.6, 0.0 - s.kind.size.d / 2.0 - far * range)))) in near(0.9) == 1.0 && near(1.1) == 0.0)
// The flare is never out, never blinding, and never still.
expect List.range(200.0) |> List.all((k) => let f = Refinery.burning(0.13 * k) in f > 0.5 && f < 1.1)
expect Refinery.burning(1.0) != Refinery.burning(1.2)
