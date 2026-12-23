// The telescope's checks (telescope.fun; roadsideTests.fun's cover every site).

let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Telescope.solids)
let clear = RoadsideTests.clearWalk
let ground = at(Telescope.apron)
// In at the gate and up to the pit, whose kerb stops you all the way round.
expect clear(ground, 0.0, -28.0, 0.0, -4.4) && not clear(ground, 10.0, -28.0, 10.0, -20.0)
expect Telescope.around(24.0) |> List.all((a) =>
  let to = (r: float) => (Telescope.dish.x + r * Math.sin(a), Telescope.dish.z + r * Math.cos(a)) in
  let (x0, z0) = to(6.2) in
  let (x1, z1) = to(2.0) in not clear(ground, x0, z0, x1, z1))
// To the stairs, up them, and out over the stand to its viewer.
expect clear(ground, 0.0, -11.5, 17.2, -11.5) && clear(ground, 17.2, -11.5, 17.2, Telescope.stand.z)
expect Math.abs(Telescope.steps.ramp.tilt) < 0.65
let up = at(Telescope.stand.y)
expect clear(up, Telescope.standEast, Telescope.stand.z, Telescope.standWest + 0.5, Telescope.stand.z)
expect not clear(up, Telescope.stand.x, Telescope.stand.z, Telescope.stand.x, 0.0) && not clear(up, Telescope.stand.x, Telescope.stand.z, 0.0, Telescope.stand.z)
// The dish hangs clear of the ground, its mount and the pit, and its feed is
// over the pit's middle.
expect Telescope.height > 7.0 && Telescope.dish.y - Telescope.dish.r * 0.13 > 12.0
expect Model.inspect(Telescope.dishModel).triangles < 12000.0
