// Headings: turns about +Y in radians, over the bundled `Quat`.

let yaw = (radians: float): Input.quaternion => Quat.axisAngle(Point.v3(0.0, 1.0, 0.0), Angle.radians(radians))

// The heading (radians about +Y, 0 = facing +Z) of a frame whose forward is
// +Z. Exact for any pitch without roll, so looking straight down still has
// one: `forward.xz * up.y - up.xz * forward.y` is the unpitched forward.
let heading = (q: Input.quaternion): float =>
  let f = Quat.rotate(q, Point.v3(0.0, 0.0, 1.0)) in
  let u = Quat.rotate(q, Point.v3(0.0, 1.0, 0.0)) in
  Math.atan2(f.x * u.y - u.x * f.y, f.z * u.y - u.z * f.y)

// An angle wrapped to (-pi, pi].
let wrap = (a: float): float => Math.mod(a + Math.pi, 2.0 * Math.pi) - Math.pi

/// The rotation vector of `q`: its axis scaled by its angle in radians, the
/// shorter way round.
let log = (q: Input.quaternion): Input.point3 =>
  let s = if q.w < 0.0 then 0.0 - 1.0 else 1.0 in
  let v = Point.v3(s * q.x, s * q.y, s * q.z) in
  let n = Point.length(v) in
  if n < 0.000001 then Point.scale(2.0, v) else Point.scale(2.0 * Math.atan2(n, s * q.w) / n, v)

let near = (a: float, b: float): bool => Math.abs(a - b) < 0.0001

expect near(heading(yaw(0.7)), 0.7)
expect near(heading(Quat.multiply(yaw(0.0 - 2.0), Quat.axisAngle(Point.v3(1.0, 0.0, 0.0), Angle.radians(1.4)))), 0.0 - 2.0)
expect near(heading(Quat.multiply(yaw(2.5), Quat.axisAngle(Point.v3(1.0, 0.0, 0.0), Angle.radians(0.0 - 1.5)))), 2.5)
expect near(wrap(3.0 * Math.pi / 2.0), 0.0 - Math.pi / 2.0)
expect near(heading(Quat.slerp(yaw(1.4), 0.25, yaw(0.2))), 0.5)
// The shorter way: from just short of a half turn to just past it.
expect near(Math.abs(heading(Quat.slerp(yaw(0.0 - 3.0), 0.5, yaw(3.0)))), Math.pi)
// A turn's rotation vector is its axis times its angle, either sign of q.
expect (let r = log(Quat.axisAngle(Point.v3(0.0, 0.6, 0.8), Angle.radians(0.0 - 2.0))) in near(r.y, 0.0 - 1.2) && near(r.z, 0.0 - 1.6))
expect (let q = Quat.axisAngle(Point.v3(1.0, 0.0, 0.0), Angle.radians(0.5)) in near(log({ x: 0.0 - q.x, y: 0.0 - q.y, z: 0.0 - q.z, w: 0.0 - q.w }).x, 0.5))
