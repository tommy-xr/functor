// The hospital's checks (hospital.fun; roadsideTests.fun's cover every site).

let clear = RoadsideTests.clearWalk
let ground = RoadsideTests.inTheWay(Hospital.floor, Hospital.solids)
let hallway = Hospital.hallway
// In past the ambulance, between the seats and all down the hallway; no other way in.
expect clear(ground, 0.0, -27.0, 0.0, -3.0) && clear(ground, 0.0, -3.0, 0.0, hallway.z1 + 2.0)
expect RoadsideTests.onlyFront(RoadsideTests.inTheWay(Hospital.floor, Hospital.outer), 2.0)
// Each line's room can be got to from it, and along the way into it.
expect clear(ground, 0.0, Hospital.wardDoor, -3.0, Hospital.wardDoor) && clear(ground, 0.0, Hospital.nurseryDoor, 3.0, Hospital.nurseryDoor)
// Round the operating table on one side, and under the gallery as far as the bricks.
expect clear(ground, 0.0, 16.6, -1.6, 17.8) && clear(ground, -1.6, 17.8, -1.6, 22.4) && clear(ground, -1.6, 22.4, 0.0, 23.4) && clear(ground, 0.0, 23.4, 0.0, 27.2) && not clear(ground, 0.0, 27.2, 0.0, 28.5)
// Somewhere for everyone the board has called, and then some.
expect List.length(Hospital.seats) == 48.0
// Every visitor looks at the bed's pillow, and none is in another's lap.
expect List.length(Hospital.visitors) == 12.0
expect Hospital.visitors |> List.all((p) =>
  let (x, z) = (Hospital.bed.x - p.x, Hospital.bed.z + 0.45 - p.z) in
  Math.sin(p.yaw) * x + Math.cos(p.yaw) * z > 0.999 * Math.hypot(x, z))
expect Hospital.visitors |> List.all((p) => List.length(Hospital.visitors |> List.filter((o) => Math.hypot(o.x - p.x, o.z - p.z) < 0.5)) == 1.0)
expect Hospital.visitors |> List.all((p) => p.x > Hospital.ward.x0 + 0.25 && p.x < Hospital.ward.x1 - 0.25 && p.z > Hospital.ward.z0 + 0.25 && p.z < Hospital.ward.z1 - 0.25)
// One cot's yours, and it's long enough.
expect (Hospital.cots |> List.filter((e) => e.yours) |> List.map((e) => e.long > 1.9)) == [true]
// The trace stays on its screen, and beats once a second.
expect List.range(40.0) |> List.all((k) => Hospital.traceAt(0.17 * k) |> List.all((b) =>
  Math.abs(b.x - Hospital.monitor.x) + b.w / 2.0 <= Hospital.monitor.w / 2.0 && Math.abs(b.y - Hospital.monitor.y) + b.h / 2.0 <= Hospital.monitor.h / 2.0))
expect Math.abs(Hospital.beatAt(0.1) - Hospital.beatAt(7.1)) < 0.001
// The bumpers stop at every door.
expect Hospital.sides |> List.all((s) => Hospital.bumpers(s) |> List.all((e) => let (a, b) = e in
  let mid = if s > 0.0 then Hospital.nurseryDoor else Hospital.wardDoor in b < mid - 0.5 || a > mid + 0.5))
// Every face in the gallery is turned to the table.
expect Hospital.watching |> List.all((m) =>
  let (x, z) = (Hospital.table.x - m.x, Hospital.table.z - m.z) in Math.sin(m.yaw) * x + Math.cos(m.yaw) * z > 0.999 * Math.hypot(x, z))
// The stretcher's between the ambulance and the wall, in neither.
expect Hospital.stretcher.z + 1.01 < Hospital.front - 0.3 && Hospital.stretcher.z - 1.0 > Hospital.van.z + 2.5
