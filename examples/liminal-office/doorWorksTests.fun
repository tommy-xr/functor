// The door works' checks (doorWorks.fun; roadsideTests.fun's cover every site).

let ground: List<Parks.Turned> = RoadsideTests.inTheWay(DoorWorks.apron, DoorWorks.solids)
let clear = RoadsideTests.clearWalk
// In under the shutter and up the aisle to the one door with a step; no other way in.
expect clear(ground, 0.0, -30.0, 0.0, 26.0)
expect RoadsideTests.shutOut(DoorWorks.outer, 0.0, DoorWorks.mid, 40.0, 5.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// Round behind the lines on both sides, and not across them.
expect [-1.0, 1.0] |> List.all((s) => clear(ground, 0.0, -14.0, 9.0 * s, -14.0) && clear(ground, 9.0 * s, -14.0, 9.0 * s, 25.4) && clear(ground, 9.0 * s, 25.4, 0.0, 25.4)
  && not clear(ground, 0.0, 0.0, 9.0 * s, 0.0) && not clear(ground, 0.0, 14.0, 9.0 * s, 14.0))

// Whether a door hung at `z` is out of sight in `booth`; and a row of `n` that
// sets out from `start`, going `way`: its ends must be, before and after a step.
let hidden = (z: float, booth): bool => z - DoorWorks.leaf.w / 2.0 > booth.z0 && z + DoorWorks.leaf.w / 2.0 < booth.z1
let ends = (start: float, n: float, way: float, first, last): bool =>
  let end = start - DoorWorks.pitch * (n - 1.0) in
  [0.0, way * DoorWorks.pitch] |> List.all((d) => hidden(start + d, first) && hidden(end + d, last))
let booths = DoorWorks.booths
expect ends(DoorWorks.starts.bare, 12.0, -1.0, booths.north, booths.paint)
expect ends(DoorWorks.starts.red, 12.0, -1.0, booths.paint, booths.south)
expect ends(DoorWorks.starts.white, 23.0, 1.0, booths.north, booths.south)
// Nobody within the rails is near enough to be brushed.
expect DoorWorks.inner - 0.1 > 2.75 + 0.35 && DoorWorks.outside + 0.1 < 7.35 - 0.35
