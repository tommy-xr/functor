// The mall's shoppers' checks (shoppers.fun).

open Layout
open MallLayout

let apart = (a: Mannequins.Placed, b: Mannequins.Placed): float => Vec3.distance(Vec3.make(a.x, a.y, a.z), Vec3.make(b.x, b.y, b.z))
// No two stand in each other.
expect Shoppers.everyone |> List.indexedMap((i, a) => Shoppers.everyone |> List.drop(i + 1.0) |> List.all((b) => apart(a, b) > 0.45)) |> List.all((ok) => ok)
// Each stands in the mall, clear of its cell's walls.
let inside = (r: Rect, m: float, x: float, z: float): bool => x > r.x0 + m && x < r.x1 - m && z > r.z0 + m && z < r.z1 - m
expect Shoppers.everyone |> List.all((p) => cells |> List.any((r) => r.kind != Lot && inside(r.rect, 0.25, p.x, p.z) && p.y >= r.level * storey - 0.01))
// The riders are all on the barred lane, a tread under each, and leave the other open.
let steps = Mall.steps
expect Shoppers.riders |> List.all((p) =>
  let (z0, z1) = List.nth(1.0, steps.lanes) |> Option.defaultValue((0.0, 0.0)) in
  p.z > z0 + 0.2 && p.z < z1 - 0.2 && Math.abs(p.y - MallInterior.nosingY(steps, p.x)) < steps.rise)
// One to every table but yours.
expect List.length(Shoppers.diners) == List.length(tables) - 1.0
expect Shoppers.diners |> List.all((p) => apart(p, { p with x: Shoppers.kept.x, y: 0.0, z: Shoppers.kept.z }) > 1.0)
// You can still walk in, to the fountain, the open escalator lane and the
// food court; round both galleries; round the crowd to the dark door; and into every shop.
let at = (y: float) => RoadsideTests.inTheWay(y, Shoppers.solids)
let clear = (level: float, x0: float, z0: float, x1: float, z1: float): bool => RoadsideTests.clearWalk(at(level * storey), x0, z0, x1, z1)
expect clear(0.0, 41.0, 0.0, 41.0, 13.0) && clear(0.0, 41.0, 13.0, 42.5, 16.4) && clear(0.0, 28.0, 12.5, 28.0, 30.0) && clear(0.0, 28.0, 12.5, 18.0, 12.5)
expect clear(1.0, 28.0, 12.5, 54.0, 12.5) && clear(1.0, 28.0, 29.5, 54.0, 29.5) && clear(1.0, 28.0, 12.5, 28.0, 29.5)
expect clear(0.0, 56.0, 12.5, 70.0, 12.5) && clear(0.0, 70.0, 12.5, 75.0, 17.4)
expect bays |> List.all((b) => clear(b.level, b.at, 30.0, b.at, 38.0))
// Each poster hangs clear of the shopfronts either side, and off their doors.
expect Shoppers.posters |> List.all((e) =>
  let (x, _, _, yaw, _) = e in
  let cell = Shoppers.cellOf(e) in
  let side = if yaw == Shoppers.north then South else North in
  cell != entrance && (MallInterior.fronts |> List.all((f) => f.cell != cell || f.side != side || Math.abs(f.at - x) > MallInterior.frontWidth / 2.0 + 0.6)))
// What it all weighs: under 160,000 triangles, under 28,000 in any cell.
let weights = Shoppers.models |> List.map((e) => let (_, m) = e in Model.inspect(m).triangles)
expect List.sum(weights) < 160000.0 && (weights |> List.all((n) => n < 28000.0))
// From the concourse no corridor's lamp is offered, so none takes a slot; behind the shops they are.
expect [(41.0, 21.0), (41.0, 30.0), (33.0, 38.0)] |> List.all((e) => let (x, z) = e in List.length(Shoppers.lampsFrom(Vec3.make(x, 1.65, z))) == List.length(Shoppers.lamps |> List.filter((e) => let (on, _) = e in on == 0.0)))
expect List.any((l: Kit.Lamp) => l.z > MallLayout.serviceZ0, Shoppers.lampsFrom(Vec3.make(20.0, 1.65, 46.8)))
