// A scripted 8-second XR fixture, played when no headset is attached: it goes
// through the same `Body.fromXr` path a headset's samples take. Authored in the
// solver's world (forward +Z, so +X is the player's left) for a player with
// Xbot's own proportions, then converted to tracking space.

let loop = 8.0

let v3 = Point.v3
let pitch = (d: float) => Quat.axisAngle(v3(1.0, 0.0, 0.0), Angle.radians(Body.degrees(d)))
let roll = (d: float) => Quat.axisAngle(v3(0.0, 0.0, 1.0), Angle.radians(Body.degrees(d)))
let turn = (d: float) => Turn.yaw(Body.degrees(d))

type Hands = { left: Body.Pose, right: Body.Pose }

let pose = (p: Input.point3, q: Input.quaternion): Body.Pose => { position: p, rotation: q }

// Key poses: holding forward, arms crossed, reaching overhead.
let forward: Hands = {
  left: pose(v3(0.18, 1.12, 0.3), pitch(20.0)),
  right: pose(v3(0.0 - 0.18, 1.12, 0.3), pitch(20.0))
}
let crossed: Hands = {
  left: pose(v3(0.0 - 0.14, 1.22, 0.3), Quat.multiply(turn(0.0 - 50.0), pitch(10.0))),
  right: pose(v3(0.14, 1.16, 0.32), Quat.multiply(turn(50.0), pitch(10.0)))
}
let overhead: Hands = {
  left: pose(v3(0.24, 2.02, 0.12), pitch(0.0 - 90.0)),
  right: pose(v3(0.0 - 0.24, 2.02, 0.12), pitch(0.0 - 90.0))
}

let mixHands = (a: Hands, b: Hands, t: float): Hands =>
  { left: Body.mixPose(a.left, b.left, t), right: Body.mixPose(a.right, b.right, t) }

// The same, with the hands swung out to the sides on the way, so a reach
// overhead doesn't pass in front of the face.
let swingHands = (a: Hands, b: Hands, t: float): Hands =>
  let out = 0.35 * Math.sin(Math.pi * t) in
  let m = mixHands(a, b, t) in
  {
    left: { m.left with position: Point.add(m.left.position, v3(out, 0.0, 0.0)) },
    right: { m.right with position: Point.add(m.right.position, v3(0.0 - out, 0.0, 0.0)) }
  }

// Ease from `a` to `b` across [t0, t1].
let ease = (t: float, t0: float, t1: float): float => Math.smoothstep(t0, t1, t)

// The timeline: roll the right wrist, cross the arms, back, reach overhead,
// back; the left hand drops out of tracking near the end.
let hands = (t: float): Hands =>
  if t < 1.9 then
    let r = Math.sin(Math.pi * Math.clamp01((t - 0.3) / 1.4) * 2.0) * 70.0 in
    { forward with right: { forward.right with rotation: Quat.multiply(forward.right.rotation, roll(r)) } }
  else if t < 3.6 then mixHands(forward, crossed, ease(t, 1.9, 2.5))
  else if t < 4.6 then mixHands(crossed, forward, ease(t, 3.6, 4.2))
  else if t < 6.2 then swingHands(forward, overhead, ease(t, 4.6, 5.2))
  else swingHands(overhead, forward, ease(t, 6.2, 6.8))

let leftTracked = (t: float): bool => t < 6.9 || t > 7.6

// The head looks down at the hands, glancing 45° left (the hips lag), then
// up at the inspection panel.
let head = (t: float): Body.Pose =>
  let down = 58.0 * (1.0 - ease(t, 3.8, 4.4)) + 58.0 * ease(t, 7.6, 8.0) + 6.0 in
  let sway = if t < 1.9 then 45.0 * Math.sin(Math.pi * t / 1.9) else 8.0 * Math.sin(Math.pi * (t - 1.9) / 3.05) in
  Body.headFor(1.0, Quat.multiply(turn(sway), pitch(down)))

// Back to tracking space (the same half turn undoes itself).
let tracked = (p: Body.Pose): Input.pose => {
  position: { x: 0.0 - p.position.x, y: p.position.y, z: 0.0 - p.position.z },
  orientation: { x: 0.0 - p.rotation.x, y: p.rotation.y, z: 0.0 - p.rotation.z, w: p.rotation.w }
}

let controller = (active: bool, grip: Body.Pose, trigger: float, squeeze: float): Input.controller => {
  active: active,
  grip: if active then Option.Some(tracked(grip)) else Option.None,
  aim: Option.None,
  trigger: trigger,
  squeeze: squeeze,
  thumbstick: { x: 0.0, y: 0.0 },
  primaryPressed: false,
  secondaryPressed: false,
  thumbstickPressed: false,
  menuPressed: false
}

/// The fixture's XR sample at `tts`.
let xr = (tts: float): Input.xr =>
  let t = Math.mod(tts, loop) in
  let h = hands(t) in
  // Fists while the arms are crossed; the right index pulls during the roll.
  let fist = ease(t, 1.9, 2.4) * (1.0 - ease(t, 3.6, 4.0)) in
  let pull = if t < 1.9 then Math.clamp01(Math.sin(Math.pi * t / 1.9) * 1.5) else 0.0 in
  {
    body: Option.None,
    head: Option.Some(tracked(head(t))),
    left: controller(leftTracked(t), h.left, fist, fist),
    right: controller(true, h.right, Math.max(pull, fist), fist)
  }
