// The drive-in's checks (driveIn.fun; roadsideTests.fun's cover every site).

let blocked = (x: float, z: float): bool => RoadsideTests.blocked(DriveIn.kind, x, z)
// Cars in most bays, none touching a speaker post or another car's bay.
expect let n = List.length(DriveIn.cars) in n >= 20.0 && n < 36.0
expect DriveIn.cars |> List.all((p) => DriveIn.speakers |> List.all((e) => let (x, z) = e in
  Math.abs(x - p.x) > 1.2 || Math.abs(z - p.z) > 2.9))
// You can walk in between the marquee and the bar and through the gap in the
// last row, and along every lane between the rows.
expect List.range(40.0) |> List.all((k) => not blocked(0.0, -26.0 + 0.6 * k))
expect DriveIn.rows |> List.all((z) => List.range(40.0) |> List.all((k) => not blocked(k - 20.0, z - 3.4)))
