//! Orientations as plain-data unit quaternions (`Input.quaternion`).
//!
//! A quaternion is an ordinary `{ x, y, z, w }` record, so an orientation
//! kept in the model reads as numbers in `/state`, survives hot reload, and
//! rewinds with time travel. Functions take and return unit quaternions;
//! `normalize` repairs the drift that composing many turns accumulates.
//!
//! Conventions are the engine's: Y-up and right-handed, with an object's
//! forward along local `+Z` and its up along local `+Y` — what
//! `Scene.atPose` and `Camera3D.fromPose` take. A positive turn is
//! counterclockwise seen from the axis's tip (the right-hand rule):
//! `axisAngle(+Y, 90deg)` turns `+Z` to `+X` (yaw, matching
//! `Camera3D.firstPerson`), and `axisAngle(+X, 90deg)` tips `+Z` DOWN to `-Y`,
//! so firstPerson's positive (upward) pitch is a negative turn about `+X`.
//!
//! `multiply(a, b)` applies `b` first, then `a`. Put a turn on the RIGHT to
//! turn about the body's own axes and on the LEFT to turn about the world's:
//!
//! ```functor
//! // Turn a craft about its OWN axes by this step's yaw, pitch and roll;
//! // its mesh, thrust and chase camera all share the one orientation.
//! // Positive pitch tips the nose DOWN; negate it for firstPerson-style input.
//! let steer = (q: Input.quaternion, yaw: Angle.t, pitch: Angle.t, roll: Angle.t) =>
//!   let turn =
//!     Quat.multiply(Quat.axisAngle({ x: 0.0, y: 1.0, z: 0.0 }, yaw),
//!       Quat.multiply(Quat.axisAngle({ x: 1.0, y: 0.0, z: 0.0 }, pitch),
//!         Quat.axisAngle({ x: 0.0, y: 0.0, z: 1.0 }, roll))) in
//!   Quat.normalize(Quat.multiply(q, turn))
//! let thrust = Quat.rotate(model.orientation, { x: 0.0, y: 0.0, z: 1.0 })
//! let ship = Scene.model(Assets.ship) |> Scene.atPose(Quat.toMappedPose(model.position, model.orientation))
//! let chase = Camera3D.fromPose(Quat.toMappedPose(eye, model.orientation), Angle.degrees(70.0))
//! ```
//!
//! A tracked `Input.pose` faces `-Z`, not `+Z`: map it with
//! `Camera3D.mapTrackedPose` rather than `toMappedPose`.

/// The rotation that leaves everything where it is.
let identity: Input.quaternion = { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }

/// `q` scaled back to unit length; a zero quaternion becomes `identity`.
///
/// Composing many turns drifts off unit length by rounding, so normalize a
/// stored orientation after updating it each step.
let normalize = (q: Input.quaternion): Input.quaternion =>
  let n = Math.sqrt(q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w) in
  if n == 0.0 then identity else { x: q.x / n, y: q.y / n, z: q.z / n, w: q.w / n }

/// The turn by `angle` about `axis`, counterclockwise seen from the axis's
/// tip. The axis need not be unit length; a zero axis is `identity`.
///
/// `Quat.axisAngle({ x: 0.0, y: 1.0, z: 0.0 }, 90deg)` turns `+Z` to `+X`.
let axisAngle = (axis: Input.point3, angle: Angle.t): Input.quaternion =>
  let n = Math.sqrt(axis.x * axis.x + axis.y * axis.y + axis.z * axis.z) in
  let half = Angle.toRadians(angle) / 2.0 in
  if n == 0.0 then identity
  else
    let s = Math.sin(half) / n in
    { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: Math.cos(half) }

/// The composition that applies `b` first, then `a` (the Hamilton product).
///
/// `Quat.multiply(q, turn)` turns about the body's own axes (`turn` first, in
/// the body's frame); `Quat.multiply(turn, q)` — which is also
/// `q |> Quat.multiply(turn)` — turns about the WORLD's axes.
let multiply = (a: Input.quaternion, b: Input.quaternion): Input.quaternion => {
  x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
  y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
  z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
  w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z
}

/// The inverse of a unit quaternion: the same turn undone.
let conjugate = (q: Input.quaternion): Input.quaternion => { x: -q.x, y: -q.y, z: -q.z, w: q.w }

/// The vector `v` turned by `q`.
let rotate = (q: Input.quaternion, v: Input.point3): Input.point3 =>
  // v' = v + 2w(q × v) + 2 q × (q × v)
  let tx = 2.0 * (q.y * v.z - q.z * v.y) in
  let ty = 2.0 * (q.z * v.x - q.x * v.z) in
  let tz = 2.0 * (q.x * v.y - q.y * v.x) in
  {
    x: v.x + q.w * tx + (q.y * tz - q.z * ty),
    y: v.y + q.w * ty + (q.z * tx - q.x * tz),
    z: v.z + q.w * tz + (q.x * ty - q.y * tx)
  }

/// The angle in radians, 0 to pi, of the shorter turn from `a` to `b`.
let angle = (a: Input.quaternion, b: Input.quaternion): float =>
  let d = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w in
  2.0 * Math.acos(Math.min(1.0, Math.abs(d)))

/// The normalized linear blend from `from` toward `target`, the shorter way
/// round — cheap and plenty for nearby orientations. Its rate is not
/// constant over a wide turn; use `slerp` for that.
///
/// The pipe subject is the start, like `Math.lerp`:
/// `from |> Quat.nlerp(target, t)`.
let nlerp = (target: Input.quaternion, t: float, from: Input.quaternion): Input.quaternion =>
  let s = if from.x * target.x + from.y * target.y + from.z * target.z + from.w * target.w < 0.0 then -1.0 else 1.0 in
  normalize({
    x: from.x + (s * target.x - from.x) * t,
    y: from.y + (s * target.y - from.y) * t,
    z: from.z + (s * target.z - from.z) * t,
    w: from.w + (s * target.w - from.w) * t
  })

/// The constant-rate blend from `from` toward `target`, the shorter way
/// round: `t` of 0.5 is exactly halfway through the turn.
///
/// The pipe subject is the start, like `Math.lerp`:
/// `from |> Quat.slerp(target, t)`.
let slerp = (target: Input.quaternion, t: float, from: Input.quaternion): Input.quaternion =>
  let d = from.x * target.x + from.y * target.y + from.z * target.z + from.w * target.w in
  let half = angle(from, target) / 2.0 in
  if half < 0.0001 then nlerp(target, t, from)
  else
    let wa = Math.sin((1.0 - t) * half) / Math.sin(half) in
    let wb = (if d < 0.0 then -1.0 else 1.0) * Math.sin(t * half) / Math.sin(half) in
    {
      x: wa * from.x + wb * target.x,
      y: wa * from.y + wb * target.y,
      z: wa * from.z + wb * target.z,
      w: wa * from.w + wb * target.w
    }

/// The rotation carrying `+X`, `+Y`, `+Z` onto the orthonormal, right-handed
/// `x`, `y`, `z` — the inverse of reading an orientation's axes with
/// `rotate`.
let fromBasis = (x: Input.point3, y: Input.point3, z: Input.point3): Input.quaternion =>
  let trace = x.x + y.y + z.z in
  if trace > 0.0 then
    let s = 2.0 * Math.sqrt(trace + 1.0) in
    { x: (y.z - z.y) / s, y: (z.x - x.z) / s, z: (x.y - y.x) / s, w: 0.25 * s }
  else if x.x > y.y && x.x > z.z then
    let s = 2.0 * Math.sqrt(1.0 + x.x - y.y - z.z) in
    { x: 0.25 * s, y: (y.x + x.y) / s, z: (z.x + x.z) / s, w: (y.z - z.y) / s }
  else if y.y > z.z then
    let s = 2.0 * Math.sqrt(1.0 + y.y - x.x - z.z) in
    { x: (y.x + x.y) / s, y: 0.25 * s, z: (z.y + y.z) / s, w: (z.x - x.z) / s }
  else
    let s = 2.0 * Math.sqrt(1.0 + z.z - x.x - y.y) in
    { x: (z.x + x.z) / s, y: (z.y + y.z) / s, z: 0.25 * s, w: (x.y - y.x) / s }

/// The pose at `position` facing where `q` turns `+Z`, with `q`'s `+Y` as
/// up — what `Scene.atPose` and `Camera3D.fromPose` take.
///
/// `Scene.cube() |> Scene.atPose(Quat.toMappedPose(position, q))`
let toMappedPose = (position: Input.point3, q: Input.quaternion): Camera3D.mappedPose =>
  { position: position, forward: rotate(q, { x: 0.0, y: 0.0, z: 1.0 }), up: rotate(q, { x: 0.0, y: 1.0, z: 0.0 }) }
