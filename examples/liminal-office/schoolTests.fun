// The school's checks (school.fun; roadsideTests.fun's cover every site).

let clear = RoadsideTests.clearWalk
let ground = RoadsideTests.inTheWay(School.floor, School.solids)
// In at the door, down the hallway between the lockers, and up to the cross; no other way in.
expect clear(ground, 0.0, -27.0, 0.0, 14.0) && clear(ground, 0.0, 14.0, 0.0, School.mark.z)
expect RoadsideTests.onlyFront(RoadsideTests.inTheWay(School.floor, School.outer), 2.0)
// Into the classroom, along the back and up beside your desk; and into the infants' room, till it's too low.
expect clear(ground, 0.0, School.classDoor, -2.9, School.classDoor) && clear(ground, -2.9, School.classDoor, -6.5, 8.4) && clear(ground, -6.5, 8.4, -6.5, School.yourDesk.z)
// (Its ceiling slopes, so that's left out of the first.)
expect clear(ground |> List.filter((b) => b.tilt == 0.0), 0.0, School.smallDoor, 6.4, School.smallDoor)
expect School.high(0.0) > 2.2 && School.high(1.0) < 1.0
// The hopscotch goes from the kerb to the cross without a break, and nothing stands on it.
let firstRow = School.rowsOf |> List.map((e) => let (_, z) = e in z)
expect firstRow |> List.all((z) => z > -24.0 && z < School.mark.z - 0.6)
expect List.any((z) => School.mark.z - z < 1.2, firstRow) && (Rounds.pairs(firstRow) |> List.all((e) => let (a, b) = e in b - a < School.hop + 0.05))
expect School.squares |> List.all((e) => let (x, z) = e in clear(ground, x, z, x, z))
// Nor does the floor at the door cover any of it.
expect School.squares |> List.all((e) => let (x, z) = e in let line = School.lineOf(x, z - 0.25, x, z + 0.25) in
  line.z + line.d / 2.0 < School.front || line.y > School.floor)
// Every desk in the class faces away from the board, and one's yours.
expect List.length(School.places) == 16.0 && (School.places |> List.all((p) => p.yaw == 0.0 && p.z - p.out > School.class.z0))
expect List.length(School.places |> List.filter((p) => p.x == School.yourDesk.x && p.z == School.yourDesk.z)) == 1.0
// The infants' desks go down in size all the way, inside a room that does.
expect Rounds.pairs(School.tots |> List.filter((p) => p.z > School.smallDoor)) |> List.all((e) => let (a, b) = e in b.k < a.k && b.x > a.x)
expect School.tots |> List.all((p) =>
  let t = (p.x - School.infants.x0) / (School.infants.x1 - School.infants.x0) in
  Math.abs(p.z - School.smallDoor) + 0.35 * p.k < School.broad(t) && 0.8 * p.k < School.high(t))
// Fourteen of them, a place for a fifteenth, and it's where the cross is.
expect List.length(School.pupils) == 14.0
expect School.pupils |> List.all((p) => Math.hypot(p.x - School.mark.x, p.z - School.mark.z) > 0.55)
// One locker's open, one coat's your size.
expect List.length(School.mine) == 1.0 && List.length(School.pegs |> List.filter((e) => let (yours, _) = e in yours)) == 1.0
// The second hand comes up to the hour and no farther, a second at a time.
expect List.range(60.0) |> List.all((k) =>
  let (a, b) = (School.secondAt(k), School.secondAt(k + 1.0)) in a <= 2.0 * Math.pi + 0.001 && Math.abs(Math.abs(b - a) - Math.pi / 30.0) < 0.001)
// Each drawing's own picture, the nearest last, from left to right.
expect Rounds.pairs(School.drawings |> List.map((e) => let (_, x) = e in x)) |> List.all((e) => let (a, b) = e in b < a)
