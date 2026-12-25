// The headset walk's checks (walker.fun).

let near = (a: float, b: float): bool => Math.abs(a - b) < 0.001
let pose = (x: float, y: float, z: float): Input.pose => { position: { x: x, y: y, z: z }, orientation: { x: 0.0, y: 0.0, z: 0.0, w: 1.0 } }
let at = (x: float, z: float): Option.t<Input.pose> => Option.Some(pose(x, 1.7, z))

// A step ahead (-z in the room) is a step the way the player faces; one to the right, to their right.
expect let s = Walker.stride(0.0, at(0.0, 0.0), at(0.0, -0.1)) in near(s.x, 0.0) && near(s.y, 0.1)
expect let s = Walker.stride(0.0, at(0.0, 0.0), at(0.1, 0.0)) in near(s.x, -0.1) && near(s.y, 0.0)
expect let s = Walker.stride(Math.pi / 2.0, at(1.0, -2.0), at(1.0, -2.1)) in near(s.x, 0.1) && near(s.y, 0.0)
// The head's first pose, one lost, and a view centred again are no steps.
expect [(Option.None, at(2.0, 2.0)), (at(2.0, 2.0), Option.None), (at(2.0, 2.0), at(0.0, 0.0)), (at(0.3, 0.0), at(0.0, 0.0))] |> List.all((e) =>
  let (was, now) = e in Walker.stride(0.4, was, now) == Walker.still)
// The camera is on the floor, where the head comes out at the eye, whichever way the player is turned.
expect [0.0, 1.0, 4.0] |> List.all((yaw) =>
  let eye = Vec3.make(3.0, 21.7, -8.0) in
  let camera = Walker.cameraFor(eye, yaw, at(1.2, -0.7)) in
  let h = Camera3D.mapTrackedPose(Walker.rigAt(camera, yaw), pose(1.2, 1.7, -0.7)).position in
  near(h.x, 3.0) && near(h.y, 21.7) && near(h.z, -8.0) && near(Vec3.y(camera), 20.0))
expect let c = Walker.cameraFor(Vec3.make(3.0, 1.65, -8.0), 1.0, Option.None) in near(Vec3.x(c), 3.0) && near(Vec3.y(c), 1.65)
expect near(Walker.eyeHeight(at(0.0, 0.0), 1.65), 1.7) && near(Walker.eyeHeight(Option.None, 1.65), 1.65)
