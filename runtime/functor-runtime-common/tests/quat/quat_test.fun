// The bundled `Quat` module's conventions, pinned. Run by `tests/quat.rs`
// (or `functor -d <a copy with a functor.json> test`).

let v3 = (x: float, y: float, z: float): Input.point3 => { x: x, y: y, z: z }
let px = v3(1.0, 0.0, 0.0)
let py = v3(0.0, 1.0, 0.0)
let pz = v3(0.0, 0.0, 1.0)
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.000001
let at = (p: Input.point3, x: float, y: float, z: float): bool => near(p.x, x) && near(p.y, y) && near(p.z, z)
let yaw = (a: Angle.t) => Quat.axisAngle(py, a)

// Handedness: a positive yaw turns +Z toward +X (firstPerson's yaw), a
// positive turn about +X tips +Z DOWN, and one about +Z turns +X toward +Y.
expect at(Quat.rotate(yaw(90deg), pz), 1.0, 0.0, 0.0)
expect at(Quat.rotate(Quat.axisAngle(px, 90deg), pz), 0.0, -1.0, 0.0)
expect at(Quat.rotate(Quat.axisAngle(pz, 90deg), px), 0.0, 1.0, 0.0)
expect at(Quat.rotate(Quat.identity, v3(1.0, 2.0, 3.0)), 1.0, 2.0, 3.0)

// Order: `multiply(a, b)` applies b, then a. Pitching +Z down then yawing
// leaves it pointing down; yawing it to +X then pitching about +X leaves it
// at +X.
expect at(Quat.rotate(Quat.multiply(yaw(90deg), Quat.axisAngle(px, 90deg)), pz), 0.0, -1.0, 0.0)
expect at(Quat.rotate(Quat.multiply(Quat.axisAngle(px, 90deg), yaw(90deg)), pz), 1.0, 0.0, 0.0)
// A turn on the RIGHT is about the body's own axes: after a quarter yaw the
// body's +X is the world's -Z, so a local roll about +Z (the nose, now world
// +X) keeps the nose where it is.
expect at(Quat.rotate(Quat.multiply(yaw(90deg), Quat.axisAngle(pz, 1.0rad)), pz), 1.0, 0.0, 0.0)

// The axis is normalized, and a zero axis is the identity.
expect Quat.angle(Quat.axisAngle(v3(0.0, 5.0, 0.0), 0.5rad), yaw(0.5rad)) < 0.0001
expect Quat.axisAngle(v3(0.0, 0.0, 0.0), 1.0rad) == Quat.identity

// A turn and its conjugate cancel.
expect (let q = Quat.axisAngle(v3(0.0, 0.6, 0.8), 2.0rad) in Quat.angle(Quat.multiply(Quat.conjugate(q), q), Quat.identity) < 0.0001)
expect (let q = Quat.normalize({ x: 0.0, y: 2.0, z: 0.0, w: 2.0 }) in near(q.y * q.y + q.w * q.w, 1.0))
expect Quat.normalize({ x: 0.0, y: 0.0, z: 0.0, w: 0.0 }) == Quat.identity

expect Math.abs(Quat.angle(yaw(0.3rad), yaw(1.5rad)) - 1.2) < 0.0001
// Blends run from the piped start toward the target; slerp's rate is constant.
expect Quat.angle(yaw(0.2rad) |> Quat.slerp(yaw(1.4rad), 0.25), yaw(0.5rad)) < 0.0001
expect Quat.angle(Quat.identity |> Quat.nlerp(yaw(1.0rad), 0.5), yaw(0.5rad)) < 0.0001
expect (let q = Quat.identity |> Quat.nlerp(yaw(1.0rad), 0.25) in Quat.angle(q, Quat.identity) < Quat.angle(q, yaw(1.0rad)))
expect Quat.angle(Quat.axisAngle(v3(0.0, 0.0000000001, 0.0), 90deg), yaw(90deg)) < 0.0001
// The shorter way: from just short of a half turn to just past it.
expect Quat.angle(yaw(3.0rad) |> Quat.slerp(yaw(-3.0rad), 0.5), yaw(3.14159265rad)) < 0.0001
expect Quat.angle(yaw(3.0rad) |> Quat.nlerp(yaw(-3.0rad), 0.5), yaw(3.14159265rad)) < 0.0001

// A rotation rebuilt from where it sends the axes is itself, in every branch.
expect (
  [yaw(0.4rad), yaw(3.0rad), Quat.axisAngle(px, 2.9rad), Quat.axisAngle(pz, 3.0rad), Quat.multiply(yaw(2.0rad), Quat.axisAngle(px, 1.0rad))]
    |> List.all((q) => Quat.angle(q, Quat.fromBasis(Quat.rotate(q, px), Quat.rotate(q, py), Quat.rotate(q, pz))) < 0.0001)
)

// The pose faces where q sends +Z, with q's +Y as up.
expect (
  let p = Quat.toMappedPose(v3(1.0, 2.0, 3.0), Quat.multiply(yaw(90deg), Quat.axisAngle(pz, 90deg))) in
  at(p.position, 1.0, 2.0, 3.0) && at(p.forward, 1.0, 0.0, 0.0) && at(p.up, 0.0, 0.0, 1.0)
)
