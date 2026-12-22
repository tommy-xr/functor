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

let near = (a: float, b: float): bool => Math.abs(a - b) < 0.0001

expect near(heading(yaw(0.7)), 0.7)
expect near(heading(Quat.multiply(yaw(0.0 - 2.0), Quat.axisAngle(Point.v3(1.0, 0.0, 0.0), Angle.radians(1.4)))), 0.0 - 2.0)
expect near(heading(Quat.multiply(yaw(2.5), Quat.axisAngle(Point.v3(1.0, 0.0, 0.0), Angle.radians(0.0 - 1.5)))), 2.5)
expect near(wrap(3.0 * Math.pi / 2.0), 0.0 - Math.pi / 2.0)
