// The freeway's checks (freeway.fun; roadsideTests.fun's cover every site).

// What stands in the way on a floor at `y`; and whether a player can walk
// straight between two places among it.
let at = (y: float): List<Parks.Turned> => RoadsideTests.inTheWay(y, Freeway.solids)
let clear = RoadsideTests.clearWalk
// Up the scaffold: a clear way in, slopes under the walker's 40 degrees, each
// flight from one floor to the next, and off the top onto the deck.
expect clear(at(Freeway.apron), -18.0, Freeway.tower.outer, Freeway.tower.x0 - 0.6, Freeway.tower.outer)
expect Freeway.ramps |> List.all((r) => Math.abs(r.tilt) < 0.65)
expect let ends = Freeway.flights |> List.map((f) => (Vec3.y(f.a), Vec3.y(f.b))) in
  (ends |> List.all((e) => let (a, b) = e in Math.abs(b - a - Freeway.rise) < 0.001))
    && Math.abs(Freeway.floorAt(0.0) - Freeway.apron) < 0.001
    && Math.abs(Freeway.floorAt(4.0) - Freeway.deck.top) < 0.001
// Each landing lets you turn from one lane to the other.
expect [1.0, 2.0, 3.0] |> List.all((k) =>
  let x = if Math.mod(k, 2.0) == 1.0 then Freeway.tower.x1 + Freeway.tower.deep / 2.0 else Freeway.tower.x0 - Freeway.tower.deep / 2.0 in
  clear(at(Freeway.floorAt(k)), x, Freeway.tower.outer, x, Freeway.tower.inner))
let onDeck = at(Freeway.deck.top)
let landing = (Freeway.gap.x0 + Freeway.gap.x1) / 2.0
expect clear(onDeck, landing, Freeway.tower.inner, landing, Freeway.deck.z)
// Along the road, round the car, and between the barrels to where it stops:
// nothing closes that end, and parapets close the rest.
expect clear(onDeck, Freeway.deck.x0 + 1.0, 7.5, 5.5, 7.5) && clear(onDeck, 5.5, 7.8, Freeway.deck.x1, 7.8)
expect not clear(onDeck, -20.0, 5.0, -20.0, -1.0) && not clear(onDeck, -20.0, 5.0, -20.0, 11.0) && not clear(onDeck, -26.0, 5.0, -31.0, 5.0)
// You can walk under it, end to end and from front to back.
let ground = at(Freeway.apron)
expect clear(ground, -29.0, 0.7, 29.0, 0.7) && clear(ground, 0.0, -7.0, 0.0, 12.0)

// You can walk on anywhere along the front: a gentle slope as wide as the
// plot, from under the lowest ground up to the slab's edge.
expect (
  let (s, slab) = (Freeway.slope, Freeway.slab) in
  let (rise, thick) = (s.d / 2.0 * Math.sin(Math.abs(s.tilt)), s.h / 2.0) in
  Math.abs(s.tilt) < 0.35 && s.w == Freeway.size.w && s.y - rise + thick < -0.3
    && Math.abs(s.y + rise + thick - Freeway.apron) < 0.02 && Math.abs(slab.z - slab.d / 2.0 - Freeway.front - Freeway.verge) < 0.001)
// The barrels' lamps and the car's each go on and off.
expect not Scene.equals(Freeway.blinking(0.1), Freeway.blinking(0.5)) && not Scene.equals(Freeway.blinking(0.5), Freeway.blinking(0.7))
