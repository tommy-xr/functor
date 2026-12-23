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
let middle = Vec3.make(Telescope.dish.x, 0.0, Telescope.dish.z)
// The viewer is trained on the pit's middle, and is in the way where it stands.
expect (Telescope.along(Vec3.distance(Telescope.viewer, middle)) |> Vec3.distance(middle)) < 0.01
expect not clear(up, Vec3.x(Telescope.viewer) + 0.9, Vec3.z(Telescope.viewer), Vec3.x(Telescope.viewer), Vec3.z(Telescope.viewer))
// The dish hangs clear of the ground and the pit, its face tipped to the gate,
// its feed over the pit's middle and its rim inside the legs.
// A point `z` along and `y` up in the dish, as it hangs: how high, and how far along.
let hung = (z: float, y: float): (float, float) => let (s, k) = (Math.sin(Telescope.lean), Math.cos(Telescope.lean)) in
  (Telescope.dish.y + y * k - z * s, Telescope.dish.z + Telescope.leans + y * s + z * k)
expect
  let (frontY, _) = hung(0.0 - Telescope.dish.r, 0.0) in
  let (backY, _) = hung(Telescope.dish.r, 0.0) in frontY > backY + 3.0 && backY > 12.0
expect let (y, z) = hung(0.0, Telescope.feed) in Math.abs(z - Telescope.dish.z) < 0.01 && Math.abs(y - Telescope.height) < 0.01 && y > 7.0
expect Telescope.legs |> List.all((e) => let (_, head) = e in Math.abs(Vec3.x(head)) > Telescope.dish.r + 1.5)
expect Model.inspect(Telescope.dishModel).triangles < 12000.0
