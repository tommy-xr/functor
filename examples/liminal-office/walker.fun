// The player in a headset: their body goes where their head goes. The rig, on
// the floor where the view was last centred, is set so the head is over the
// body; when a wall stops the body, the world stops with it.

let v = Vec3.make
let still: Input.point2 = { x: 0.0, y: 0.0 }

let rigAt = (at: Vec3.t, yaw: float): Camera3D.t => Camera3D.firstPerson(at, Angle.radians(yaw), 0deg, 70deg)
// The head from the rig, in the world.
let headFrom = (yaw: float, pose: Input.pose): Vec3.t =>
  let p = Camera3D.mapTrackedPose(rigAt(v(0.0, 0.0, 0.0), yaw), pose).position in v(p.x, p.y, p.z)
// How far the head went between two samples, (x, z) in the world. A leap is a
// view centred again, or a headset waking up: nobody walked. (Centred again
// from nearer than this, it's taken for a step.)
let leap = 0.25
let stride = (yaw: float, was: Option.t<Input.pose>, now: Option.t<Input.pose>): Input.point2 =>
  was |> Option.bind((a) => now |> Option.map((b) => headFrom(yaw, b) |> Vec3.sub(headFrom(yaw, a))))
    |> Option.map((d) => if Math.hypot(Vec3.x(d), Vec3.z(d)) < leap then { x: Vec3.x(d), y: Vec3.z(d) } else still)
    |> Option.defaultValue(still)
// How high the eye is over the feet.
let eyeHeight = (head: Option.t<Input.pose>, standing: float): float => head |> Option.map((p) => p.position.y) |> Option.defaultValue(standing)
// Where the camera goes for the eye to be at `eye`.
let cameraFor = (eye: Vec3.t, yaw: float, head: Option.t<Input.pose>): Vec3.t =>
  head |> Option.map((p) => eye |> Vec3.sub(headFrom(yaw, p))) |> Option.defaultValue(eye)
