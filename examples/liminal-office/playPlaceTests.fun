// The burger place's checks (playPlace.fun; roadsideTests.fun's cover every site).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let ground: List<Parks.Turned> = RoadsideTests.inTheWay(PlayPlace.floor, PlayPlace.solids)
let above: List<Parks.Turned> = RoadsideTests.inTheWay(PlayPlace.roof, PlayPlace.solids)
// In at the door, up to the counter, through to the playroom, and round to the big tube's mouth.
expect clear(ground, 7.0, -24.0, 7.0, 5.4) && clear(ground, 7.0, 0.6, -2.6, 0.6) && clear(ground, -2.6, 0.6, -2.8, -2.2) && clear(ground, -2.8, -2.2, -16.0, -2.4)
// No other way in: the glass is all solid.
expect clear(ground, -12.0, -20.0, -12.0, 0.0) == false && clear(ground, -26.0, 0.0, -18.0, 0.0) == false && clear(ground, 0.0, -20.0, 0.0, 0.0) == false && clear(ground, 24.0, 0.0, 14.0, 0.0) == false
// The big tube: gentle enough to walk, its sides clear of you all the way, and room over your head.
let legs = Rounds.pairs(PlayPlace.way)
expect legs |> List.all((e) => let (a, b) = e in Vec3.y(b) >= Vec3.y(a) && Vec3.y(b) - Vec3.y(a) < 0.65 * Vec3.distance(a, b))
expect PlayPlace.sunk + Math.sqrt(PlayPlace.bigR * PlayPlace.bigR - RoadsideTests.girth * RoadsideTests.girth) > 2.0
expect RoadsideTests.girth < PlayPlace.cheekAt - PlayPlace.cheekW / 2.0
// Nothing level or upright stands in the tube, or over the slide, at your height on the way.
let standing = PlayPlace.solids |> List.filter((b) => b.tilt == 0.0)
let clearUp = (a: Vec3.t, b: Vec3.t): bool => Rounds.pairs(PlayPlace.spaced(0.4, [a, b])) |> List.all((e) =>
  let (p, q) = e in clear(RoadsideTests.inTheWay(Math.max(Vec3.y(p), Vec3.y(q)), standing), Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect legs |> List.all((e) => let (a, b) = e in clearUp(a, b))
expect clearUp(PlayPlace.slide.foot, PlayPlace.slide.top)
// It comes out on the roof, by the party, with your chair free; and the slide starts there.
let last = PlayPlace.way |> List.last |> Option.defaultValue(v(0.0, 0.0, 0.0))
expect Vec3.x(last) > PlayPlace.split && Math.abs(Vec3.y(last) - PlayPlace.roof) < 0.01
expect clear(above, Vec3.x(last), Vec3.z(last), 2.0, 9.0) && clear(above, 2.0, 9.0, PlayPlace.yours.x - 0.7, PlayPlace.yours.z) && clear(above, 2.0, 9.0, -3.2, 4.0)
// The slide is walkable, and lets you out into the pit, over its edge and no further.
let drop = Vec3.y(PlayPlace.slide.top) - Vec3.y(PlayPlace.slide.foot)
expect drop / (Vec3.x(PlayPlace.slide.top) - Vec3.x(PlayPlace.slide.foot)) < 0.65
expect Vec3.x(PlayPlace.slide.foot) > PlayPlace.pit.x0 && Vec3.x(PlayPlace.slide.foot) < PlayPlace.pit.x1
// And the pit lets you out.
expect clear(ground, PlayPlace.pit.gap, 3.0, PlayPlace.pit.gap, -1.8)
// Seven of them, all looking at the one chair.
expect List.length(PlayPlace.guests) == 7.0
expect PlayPlace.guests |> List.all((g) =>
  let (x, z, yaw) = g in
  let a = yaw + PlayPlace.lookOf(g) in
  let far = Vec3.distance(v(x, 0.0, z), v(PlayPlace.yours.x, 0.0, PlayPlace.yours.z)) in
  Vec3.distance(v(x + far * Math.sin(a), 0.0, z + far * Math.cos(a)), v(PlayPlace.yours.x, 0.0, PlayPlace.yours.z)) < 0.01)
