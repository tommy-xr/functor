// functor -d examples/body-mirror run native   # four-second fixture
// functor -d examples/body-mirror run vr       # face forward, raise one hand
// Quest: install the updated APK, then before "run vr" use
// adb shell dumpsys package dev.functor.runner | grep BODY_TRACKING
// adb shell setprop debug.functor.body_input high
// Use 1 for default fidelity. FIDELITY shows what the runtime delivers.
// adb shell am force-stop dev.functor.runner
// Set 0 and restart to return to the baseline.
// Use a trusted development headset. Local apps can read samples and replay via the unauthenticated debug server.
// Use USB. Paired desktops require debug.functor.body_link=1 at startup.
// The XR IK baseline uses head and grips only. Its feet slide with the head.
let config = Config.create() |> Config.xr(Xr.create() |> Xr.floorLocked(true) |> Xr.bodyTracking(true) |> Xr.refreshRate(120.0))
let v = Vec3.make
let cyan = Color.rgb(0.14, 0.95, 1.0)
let gold = Color.rgb(1.0, 0.66, 0.21)
let bone = Color.rgb(0.63, 0.73, 0.87)

// Tracking faces -Z. Turn into the +Z world, then reflect about z = 1.2 m.
let mirror = (p: Input.point3) => v(-p.x, p.y, 2.4 + p.z)
let point = (p: Input.pose) => mirror(p.position)
let hand = (c: Input.controller) => if c.active then Option.map(point, c.grip) else Option.None

type Pose = { eye: Vec3.t, left: Option.t<Vec3.t>, right: Option.t<Vec3.t> }
let live = (xr: Input.xr) =>
  Option.map((h) => { eye: point(h), left: hand(xr.left), right: hand(xr.right) }, xr.head)

let tracked = (x, y, z): Input.pose => {
  position: { x: x, y: y, z: z }, orientation: { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }
}

let controller = (p): Input.controller => {
  active: true, grip: Option.Some(p), aim: Option.None, trigger: 0.0, squeeze: 0.0,
  thumbstick: { x: 0.0, y: 0.0 }, primaryPressed: false, secondaryPressed: false,
  thumbstickPressed: false, menuPressed: false
}

let demo = (t: float): Input.xr =>
  let phase = t * Math.pi / 2.0 in
  let lift = Math.sin(phase) in
  let y = 1.64 - 0.35 * Math.max(0.0, -Math.cos(phase)) in
  let x = 0.16 * lift in
  { body: Option.None, head: Option.Some(tracked(x, y, 0.0)),
    left: controller(tracked(x - 0.48, y - 0.2 + 0.52 * lift, -0.27)),
    right: controller(tracked(x + 0.48, y - 0.2 - 0.52 * lift, -0.27)) }

let dot = (p, size, color) => Scene.sphere() |> Scene.scale(size) |> Scene.emissive(color) |> Scene.translate(p)
let link = (a, b) =>
  let d = b |> Vec3.sub(a) in
  let n = Vec3.normalize(d) in
  Scene.cylinder() |> Scene.scaleXYZ(0.028, Vec3.length(d), 0.028)
    |> Scene.rotateX(Angle.radians(Math.acos(Math.clamp(-1.0, 1.0, Vec3.y(n)))))
    |> Scene.rotateY(Angle.radians(Math.atan2(Vec3.x(n), Vec3.z(n))))
    |> Scene.emissive(bone) |> Scene.translate(a |> Vec3.lerp(b, 0.5))

// Bend two equal segments toward the pole, straightening at full reach.
let bend = (a, b, pole, length) =>
  let axis = b |> Vec3.sub(a) |> Vec3.normalize() in
  let dir = pole |> Vec3.sub(axis |> Vec3.scale(Vec3.dot(axis, pole))) |> Vec3.normalize() in
  let half = 0.5 * Vec3.distance(a, b) in
  a |> Vec3.lerp(b, 0.5) |> Vec3.add(dir |> Vec3.scale(Math.sqrt(Math.max(0.0, length * length - half * half))))

let figure = (p: Pose) =>
  let x = Vec3.x(p.eye) in
  let y = Vec3.y(p.eye) in
  let z = Vec3.z(p.eye) in
  let chest = v(x, y - 0.23, z) in
  let pelvis = v(x, Math.max(0.22, y - 0.68), z + 0.06) in
  let side = (s, grip) =>
    let shoulder = chest |> Vec3.add(v(s * 0.2, 0.0, 0.0)) in
    let hip = pelvis |> Vec3.add(v(s * 0.115, 0.0, 0.0)) in
    let ankle = v(x + s * 0.17, 0.08, z) in
    let knee = bend(hip, ankle, v(s * 0.24, 0.0, -1.0), 0.46) in
    let toe = v(x + s * 0.23, 0.04, z - 0.19) in
    let arm = match grip with
      | Option.None => Scene.group([])
      | Option.Some(g) =>
        let elbow = bend(shoulder, g, v(s * 0.6, -1.0, 0.7), 0.33) in
        Scene.group([link(shoulder, elbow), link(elbow, g), dot(elbow, 0.045, gold), dot(g, 0.065, cyan)]) in
    Scene.group([link(chest, shoulder), dot(shoulder, 0.05, gold), arm,
      link(pelvis, hip), link(hip, knee), link(knee, ankle), link(ankle, toe),
      dot(hip, 0.05, gold), dot(knee, 0.055, gold), dot(ankle, 0.045, gold), dot(toe, 0.04, gold)]) in
  Scene.group([dot(p.eye, 0.105, cyan), link(p.eye, chest), link(chest, pelvis),
    dot(chest, 0.05, gold), dot(pelvis, 0.05, gold), side(1.0, p.left), side(-1.0, p.right)])

// Once XR starts, loss of focus must never substitute the demo.
type Model = | Demo | Headset(xr: Option.t<Input.xr>)
let init = Demo
let sample = (m, xr) => match xr with
  | Option.None => if m == Demo then Demo else Headset(Option.None)
  | Option.Some(_) => Headset(xr)
let sampledInput = (m, s: Input.snapshot) => sample(m, s.xr)
let tick = (m, dt, tts) => m
let legend = (text, y, color) => Scene.textMono(text) |> Scene.scale(0.055) |> Scene.rotateY(180deg)
  |> Scene.emissive(color) |> Scene.translate(v(1.55, y, 2.5))

let fallback = (pose, label) =>
  let body = match pose with | Option.Some(p) => figure(p) | Option.None => Scene.group([]) in
  Scene.group([body, legend(label, 1.6, cyan), legend("ESTIMATED JOINTS", 1.49, gold)])

let pink = Color.rgb(1.0, 0.38, 0.65)
let marker = (leg, j: Input.bodyJoint) =>
  match j.position with
  | Option.None => []
  | Option.Some(p) => [dot(mirror(p), 0.05, if leg then gold else if j.positionTracked then cyan else pink)]

// Pair before checking validity so a missing elbow leaves a gap.
let segment = (a: Input.bodyJoint, b: Input.bodyJoint) =>
  match a.position with
  | Option.None => []
  | Option.Some(p) => match b.position with
    | Option.None => []
    | Option.Some(q) => if p == q then [] else [link(mirror(p), mirror(q))]

let bones = (chain) => chain |> List.zip(chain |> List.drop(1.0))
  |> List.concatMap((pair) => let (a, b) = pair in segment(a, b))

let skeleton = (body: Input.body) =>
  let j = body.joints in
  let spine = [j.head, j.neck, j.chest, j.spineMiddle, j.hips] in
  let arms = [[j.chest, j.leftUpperArm, j.leftElbow, j.leftWrist, j.leftPalm],
              [j.chest, j.rightUpperArm, j.rightElbow, j.rightWrist, j.rightPalm]] in
  let legs = [[j.hips, j.leftHip, j.leftKnee, j.leftAnkle, j.leftFootBall],
              [j.hips, j.rightHip, j.rightKnee, j.rightAnkle, j.rightFootBall]] in
  let limb = (leg, chain) => chain |> List.drop(1.0) |> List.concatMap((joint) => marker(leg, joint)) in
  let points = List.flatten([spine |> List.concatMap((joint) => marker(false, joint)),
    arms |> List.concatMap((chain) => limb(false, chain)),
    legs |> List.concatMap((chain) => limb(true, chain))]) in
  if List.isEmpty(points) then Option.None else
    Option.Some(Scene.group([Scene.group(points),
      Scene.group(List.flatten([[spine], arms, legs]) |> List.concatMap(bones)),
      legend("TRACKED", 1.6, cyan), legend("VALID ONLY", 1.49, pink), legend("INFERRED LEGS", 1.38, gold),
      legend($"CONF {Text.fixed(body.confidence, 2.0)}", 1.21, bone),
      legend($"FIDELITY {body.fidelity}", 1.1, bone)]))

let draw = (m, tts) =>
  let (camera, body) = match m with
    | Demo => (Camera3D.lookAt(v(0.0, 1.25, -0.83), v(0.0, 1.04, 2.4)), fallback(live(demo(tts)), "DEMO   HEAD + GRIPS"))
    | Headset(xr) =>
      let pose = match Option.bind(skeleton, Option.bind((x) => x.body, xr)) with
        | Option.Some(scene) => scene
        | Option.None => fallback(Option.bind(live, xr), "XR IK  HEAD + GRIPS") in
      (Camera3D.firstPerson(v(0.0, 0.0, 0.0), 0rad, 0rad, 90deg), pose) in
  Frame.create(camera, Scene.group([body,
    Scene.plane() |> Scene.scale(12.0) |> Scene.emissive(Color.rgb(0.075, 0.11, 0.17))]))
    |> Frame.withClearColor(Color.rgb(0.035, 0.05, 0.095))

let joint = (x): Input.bodyJoint => { position: Option.Some(tracked(x, 1.0, 0.0).position),
  orientation: Option.None, positionTracked: false, orientationTracked: false }
let missing = { joint(0.0) with position: Option.None }
expect List.length(bones([joint(0.0), joint(0.2), joint(0.4)])) == 2.0
expect List.isEmpty(bones([joint(0.0), missing, joint(0.4)]))
expect List.isEmpty(segment(joint(0.0), joint(0.0)))
expect List.length(marker(true, joint(0.0))) == 1.0
expect List.isEmpty(marker(false, missing))

let fixture = demo(1.0)
expect Vec3.distance(point(tracked(-0.3, 1.4, -0.5)), v(0.3, 1.4, 1.9)) < 0.0001
expect hand({ fixture.left with active: false }) |> Option.isNone()
expect hand({ fixture.right with grip: Option.None }) |> Option.isNone()
expect live({ fixture with head: Option.None }) |> Option.isNone()
expect sample(sample(Demo, Option.Some(fixture)), Option.None) == Headset(Option.None)
expect Vec3.z(bend(v(0.0, 0.6, 0.0), v(0.0, 0.0, 0.0), v(0.0, 0.0, -1.0), 0.46)) < -0.3
