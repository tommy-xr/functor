// The door works' checks (doorWorks.fun; roadsideTests.fun's cover every site).

let ground: List<Parks.Turned> = RoadsideTests.inTheWay(DoorWorks.apron, DoorWorks.solids)
let clear = RoadsideTests.clearWalk
// In under the shutter and up the aisle to the one door with a step; no other way in.
expect clear(ground, 0.0, -30.0, 0.0, 26.0)
expect RoadsideTests.shutOut(DoorWorks.outer, 0.0, DoorWorks.mid, 40.0, 5.0, Rounds.around(48.0) |> List.filter((a) => Math.abs(a - Math.pi) > 0.2))
// Round behind the lines on both sides, and not across them.
expect [-1.0, 1.0] |> List.all((s) => clear(ground, 0.0, -14.0, 9.0 * s, -14.0) && clear(ground, 9.0 * s, -14.0, 9.0 * s, 25.4) && clear(ground, 9.0 * s, 25.4, 0.0, 25.4)
  && not clear(ground, 0.0, 0.0, 9.0 * s, 0.0) && not clear(ground, 0.0, 14.0, 9.0 * s, 14.0))

// A row steps back a pitch as it has gone one, so its doors change at its ends:
// where one appears and where one goes must both be out of sight in a booth.
let hidden = (z: float, booth): bool => z - DoorWorks.leaf.w / 2.0 > booth.z0 && z + DoorWorks.leaf.w / 2.0 < booth.z1
let last = (start: float, n: float): float => start - DoorWorks.pitch * (n - 1.0)
let starts = DoorWorks.starts
let lines = DoorWorks.lines
let booths = DoorWorks.booths
let pitch = DoorWorks.pitch
expect hidden(starts.bare, booths.north) && hidden(last(starts.bare, lines.bare) - pitch, booths.paint)
expect hidden(starts.red, booths.paint) && hidden(last(starts.red, lines.red) - pitch, booths.south)
expect hidden(starts.white + pitch, booths.north) && hidden(last(starts.white, lines.white), booths.south)
// Their hangers too; and all that moves is little enough for the headset.
expect DoorWorks.boothTop > DoorWorks.track + 0.16
expect 2.0 * ([DoorWorks.bareRow, DoorWorks.redRow, DoorWorks.whiteRow] |> List.map((m) => Model.inspect(m).triangles) |> List.sum) < 30000.0
// Nobody within the rails is near enough to be brushed.
expect DoorWorks.inner - 0.1 > DoorWorks.rails.inner + RoadsideTests.girth && DoorWorks.outside + 0.1 < DoorWorks.rails.outer - RoadsideTests.girth
