// Calibrate: the glove station's nudges. Passthrough shows the real hands;
// the sticks and buttons move the glove on the controller until it covers
// them. What they adjust is `Hand.wristOnGrip`, the right hand's (the left
// mirrors it), applied only where this station draws its glove (`rootAt`):
// everything else, the fitted grips included, keeps the constant. `paste` is
// the value as source, to put in `hand.fun`.

/// One step of a control, in the grip's frame as the hand uses it (+X right,
/// +Y up, -Z the way the hand points): `move` in `moveStep`s, or `turn`, an
/// axis scaled by how many `turnStep`s about it.
type Nudge = { move: Input.point3, turn: Input.point3 }

/// The adjusted wrist, and as source; the control held down and the steps
/// until it repeats; the steps the reset has been held; and whether every
/// control has been let go since arriving (a stick still walking doesn't
/// nudge).
type State = { wrist: Input.pose, paste: string, held: Option.t<Nudge>, wait: float, resetting: float, ready: bool }

// A push nudges once; held, again after a third of a second and then 15
// times a second (1.5 cm/s, 7.5°/s). Steps are the fixed 60 Hz ones.
let moveStep = 0.001
let turnStep = 0.5 * Math.pi / 180.0
let firstWait = 20.0
let nextWait = 4.0
// X and Y held together this long reset: a second.
let resetHold = 60.0
// A control takes at `pushAt` and lets go at `letGoAt`.
let pushAt = 0.6
let letGoAt = 0.3

/// The pose as an expression to paste into `Hand.wristOnGrip`.
let source = (p: Input.pose): string =>
  let (v, q) = (p.position, p.orientation) in
  let mm = (n: float) => Text.fixed(n, 4.0) in
  let unit5 = (n: float) => Text.fixed(n, 5.0) in
  $"Hold.at(Point.v3({mm(v.x)}, {mm(v.y)}, {mm(v.z)}), Quat.normalize({{ x: {unit5(q.x)}, y: {unit5(q.y)}, z: {unit5(q.z)}, w: {unit5(q.w)} }}))"

let adjusted = (s: State, wrist: Input.pose): State => { s with wrist: wrist, paste: source(wrist) }

let start: State = { wrist: Hand.wristOnGrip, paste: source(Hand.wristOnGrip), held: Option.None, wait: 0.0, resetting: 0.0, ready: false }

/// On arriving at a station: the adjustment kept, nothing held.
let arrived = (s: State): State => { s with held: Option.None, wait: 0.0, resetting: 0.0, ready: false }

let moves = (x: float, y: float, z: float): Nudge => { move: Point.v3(x, y, z), turn: Hold.zero }
let turns = (x: float, y: float, z: float): Nudge => { move: Hold.zero, turn: Point.v3(x, y, z) }

/// Every control, and how far it is pushed (0 to 1).
let controls = (l: Input.controller, r: Input.controller): List<(Nudge, float)> =>
  let down = (pressed: bool): float => if pressed then 1.0 else 0.0 in
  [
    (moves(1.0, 0.0, 0.0), l.thumbstick.x), (moves(-1.0, 0.0, 0.0), 0.0 - l.thumbstick.x),
    (moves(0.0, 0.0, -1.0), l.thumbstick.y), (moves(0.0, 0.0, 1.0), 0.0 - l.thumbstick.y),
    (moves(0.0, 1.0, 0.0), down(l.secondaryPressed)), (moves(0.0, -1.0, 0.0), down(l.primaryPressed)),
    // Stick up tips the fingers up; right swings them right.
    (turns(1.0, 0.0, 0.0), r.thumbstick.y), (turns(-1.0, 0.0, 0.0), 0.0 - r.thumbstick.y),
    (turns(0.0, -1.0, 0.0), r.thumbstick.x), (turns(0.0, 1.0, 0.0), 0.0 - r.thumbstick.x),
    // B rolls clockwise as the player sees it, A back.
    (turns(0.0, 0.0, -1.0), down(r.secondaryPressed)), (turns(0.0, 0.0, 1.0), down(r.primaryPressed)),
  ]

/// The control down: the one held until it lets go, else the furthest
/// pushed. One at a time, so a stick pushed askew moves one axis.
let pressed = (held: Option.t<Nudge>, cs: List<(Nudge, float)>): Option.t<Nudge> =>
  let still = held |> Option.filter((n) => cs |> List.any((c) => let (by, push) = c in by == n && push > letGoAt)) in
  match still with
  | Option.Some(_) => still
  | Option.None => cs |> List.minBy((c) => let (_, push) = c in 0.0 - push) |> Option.bind((c) => let (by, push) = c in if push >= pushAt then Option.Some(by) else Option.None)

/// `wrist` nudged once. A turn is about the grip's axes, at the wrist: it
/// stays where it is.
let nudged = (wrist: Input.pose, n: Nudge): Input.pose =>
  Hold.at(Point.add(wrist.position, Point.scale(moveStep, n.move)),
    Quat.normalize(Quat.multiply(Quat.axisAngle(n.turn, Angle.radians(turnStep * Point.length(n.turn))), wrist.orientation)))

/// One fixed step of the controllers.
let step = (s: State, l: Input.controller, r: Input.controller): State =>
  if l.primaryPressed && l.secondaryPressed && (s.ready || s.resetting > 0.0) then
    // Both must be let go again (`arrived`), so neither nudges on its way up.
    let held = { arrived(s) with resetting: s.resetting + 1.0 } in
    if held.resetting == resetHold then adjusted(held, Hand.wristOnGrip) else held
  else
    let s = if s.resetting > 0.0 then { s with resetting: 0.0 } else s in
    let cs = controls(l, r) in
    match pressed(s.held, cs) with
    | Option.None => { s with held: Option.None, ready: s.ready || List.all((c) => let (_, push) = c in push <= letGoAt, cs) }
    | Option.Some(n) =>
      if not s.ready then s
      else if s.held != Option.Some(n) then { adjusted(s, nudged(s.wrist, n)) with held: Option.Some(n), wait: firstWait }
      else if s.wait > 1.0 then { s with wait: s.wait - 1.0 }
      else { adjusted(s, nudged(s.wrist, n)) with wait: nextWait }

/// The grip to draw a glove at so its wrist is `wrist` on the tracked `grip`:
/// the glove's own offset (`Hand.wristOnGrip`) undone, then `wrist`'s, the
/// left hand's mirrored.
let rootAt = (side: Hold.Side, grip: Input.pose, wrist: Input.pose): Input.pose =>
  let shift = Hold.compose(wrist, Hold.inverse(Hand.wristOnGrip)) in
  Hold.compose(grip, if side == Hold.Left then Hand.mirror(shift) else shift)

// Fingers resting on the grip button, as a share of a full wrap.
let resting = 0.75
/// A hand holding its controller: the index hooked on the trigger and pulled
/// in with it, the others wrapped round the handle, tighter with the squeeze.
let fingers = (trigger: float, squeeze: float): Hand.FingerPose =>
  let wrap = (to: Hand.Bend) => Hand.uniform(Hand.mix(resting * to.curl, to.curl, squeeze)) in
  { Hand.empty(trigger, squeeze) with index: (Hand.onTrigger(trigger)).index,
    middle: wrap(Hand.power.middle), ring: wrap(Hand.power.ring), little: wrap(Hand.power.little) }

// --- the panel ---

let help = "GLOVE CALIBRATION

Hold the controllers normally. Move the glove until
it covers your right hand; the left one mirrors it.

Left stick          left / right, forward / back
X / Y               down / up
Right stick         swing left / right, tip up / down
A / B               roll left / right
X + Y, held         reset (1 second)
Trigger, grip       curl the fingers
Menu                leave

let wristOnGrip: Input.pose ="

let textSize = 0.017
/// The controls and the value as it stands, reading from +Z, centred.
let panel = (paste: string): Scene.t =>
  let rows = (r: float, c: Color.t, s: string) =>
    Scene.textMono(s) |> Scene.scale(textSize) |> Scene.translate(Vec3.make(-0.35, 0.21 - r * 1.45 * textSize, 0.0)) |> Scene.emissive(c) in
  Scene.group([
    Scene.cube() |> Scene.scaleXYZ(0.76, 0.46, 0.01) |> Scene.translate(Vec3.make(0.0, 0.0, -0.01)) |> Scene.emissive(Color.rgb(0.03, 0.04, 0.06)),
    rows(0.0, Color.rgb(0.85, 0.9, 0.95), help),
    rows(14.0, Color.rgb(1.0, 0.75, 0.2), paste |> Text.replace("), Quat", "),\n  Quat") |> Text.replace("Hold.at", "  Hold.at") |> Text.replace(", z:", ",\n    z:")),
  ])

// --- checks ---

let idle: Input.controller = {
  active: true, grip: Option.None, aim: Option.None, trigger: 0.0, squeeze: 0.0, thumbstick: { x: 0.0, y: 0.0 },
  primaryPressed: false, secondaryPressed: false, thumbstickPressed: false, menuPressed: false }
let stick = (x: float, y: float): Input.controller => { idle with thumbstick: { x: x, y: y } }
let ready = step(start, idle, idle)
let after = (n: float, l: Input.controller, r: Input.controller): State => List.range(n) |> List.fold((s, _) => step(s, l, r), ready)
let movedBy = (s: State): Input.point3 => Point.sub(s.wrist.position, Hand.wristOnGrip.position)
/// The turn since the start, as a rotation vector in the grip's frame.
let turnedBy = (s: State): Input.point3 => Turn.log(Quat.multiply(s.wrist.orientation, Quat.conjugate(Hand.wristOnGrip.orientation)))
let same3 = (a: Input.point3, b: Input.point3): bool => Point.length(Point.sub(a, b)) < 0.0000001

// Each control moves or turns its own axis by one step, and nothing else.
expect (
  let a = { idle with primaryPressed: true } in
  let b = { idle with secondaryPressed: true } in
  let mm = moveStep in
  let t = turnStep in
  [
    (stick(1.0, 0.0), idle, Point.v3(mm, 0.0, 0.0), Hold.zero), (stick(-1.0, 0.0), idle, Point.v3(-mm, 0.0, 0.0), Hold.zero),
    (stick(0.0, 1.0), idle, Point.v3(0.0, 0.0, -mm), Hold.zero), (stick(0.0, -1.0), idle, Point.v3(0.0, 0.0, mm), Hold.zero),
    (b, idle, Point.v3(0.0, mm, 0.0), Hold.zero), (a, idle, Point.v3(0.0, -mm, 0.0), Hold.zero),
    (idle, stick(0.0, 1.0), Hold.zero, Point.v3(t, 0.0, 0.0)), (idle, stick(0.0, -1.0), Hold.zero, Point.v3(-t, 0.0, 0.0)),
    (idle, stick(1.0, 0.0), Hold.zero, Point.v3(0.0, -t, 0.0)), (idle, stick(-1.0, 0.0), Hold.zero, Point.v3(0.0, t, 0.0)),
    (idle, b, Hold.zero, Point.v3(0.0, 0.0, -t)), (idle, a, Hold.zero, Point.v3(0.0, 0.0, t)),
  ] |> List.all((c) => let (l, r, move, turn) = c in let s = after(1.0, l, r) in same3(movedBy(s), move) && same3(turnedBy(s), turn))
)
// The directions as named: tipped up, a hand's -Z rises; swung right, it goes
// to +X; rolled clockwise, its +Y leans to +X.
expect (
  let turned = (l, r, v) => Quat.rotate(Quat.multiply((after(1.0, l, r)).wrist.orientation, Quat.conjugate(Hand.wristOnGrip.orientation)), v) in
  turned(idle, stick(0.0, 1.0), Point.v3(0.0, 0.0, -1.0)).y > 0.0 && turned(idle, stick(1.0, 0.0), Point.v3(0.0, 0.0, -1.0)).x > 0.0
    && turned(idle, { idle with secondaryPressed: true }, Point.v3(0.0, 1.0, 0.0)).x > 0.0
)
// Held, it repeats: at 1, 21, 25, 29 steps. Askew, only the further axis moves.
expect ([20.0, 21.0, 24.0, 25.0, 29.0] |> List.map((n) => Math.round((movedBy(after(n, stick(0.9, 0.7), idle))).x / moveStep))) == [1.0, 2.0, 2.0, 3.0, 4.0]
expect (movedBy(after(30.0, stick(0.9, 0.7), idle))).z == 0.0
// The dominant axis changing hands mid-push doesn't switch what it moves;
// under the threshold nothing does.
expect same3(movedBy(step(after(1.0, stick(0.9, 0.7), idle), stick(0.7, 0.9), idle)), Point.v3(moveStep, 0.0, 0.0))
expect after(5.0, stick(0.5, 0.0), idle).wrist == Hand.wristOnGrip
// A stick already pushed on arriving waits to be let go, not just eased off.
expect (
  let eased = [1.0, 0.5, 1.0] |> List.fold((s, x) => step(s, stick(x, 0.0), idle), arrived(ready)) in
  eased.wrist == Hand.wristOnGrip
)
expect (let s = step(arrived(ready), stick(1.0, 0.0), idle) in s.wrist == Hand.wristOnGrip && step(step(s, idle, idle), stick(1.0, 0.0), idle).wrist != Hand.wristOnGrip)
// X and Y held a second reset it, value and source; less doesn't, nor held
// since arriving, and the second of them let go moves nothing.
expect (
  let hold = (n: float, l: Input.controller, s: State) => List.range(n) |> List.fold((s, _) => step(s, l, idle), s) in
  let x = { idle with primaryPressed: true } in
  let xy = { x with secondaryPressed: true } in
  let s = step(after(40.0, stick(1.0, 0.0), idle), idle, idle) in
  hold(resetHold - 1.0, xy, s).wrist == s.wrist && hold(30.0, x, hold(30.0, xy, s)).wrist == s.wrist
    && hold(resetHold, xy, s).wrist == Hand.wristOnGrip && hold(resetHold, xy, s).paste == start.paste
    && hold(2.0 * resetHold, xy, arrived(s)).wrist == s.wrist
)

let sampleWrist = Hold.at(Point.v3(0.0355, -0.0123, 0.0701), Quat.multiply(Turn.yaw(0.3), Quat.axisAngle(Point.v3(0.2, 0.0, -1.0), Angle.radians(1.5))))
// Unadjusted, the glove is drawn at its grip, either hand.
expect [Hold.Left, Hold.Right] |> List.all((side) => Hold.near(rootAt(side, Hand.somewhere, Hand.wristOnGrip), Hand.somewhere))
// Adjusted, the right wrist is on the grip at the new value, and the left
// hand is the right's mirror, every joint.
expect Hold.near(Hand.jointOf(Hand.pose(Hold.Right, rootAt(Hold.Right, Hand.somewhere, sampleWrist), Hand.fist), Hand.wrist), Hold.compose(Hand.somewhere, sampleWrist))
expect (
  let on = (side: Hold.Side, grip: Input.pose) => (Hand.pose(side, rootAt(side, grip, sampleWrist), Hand.power)).poses in
  List.zip(on(Hold.Left, Hand.mirror(Hand.somewhere)), on(Hold.Right, Hand.somewhere)) |> List.all((lr) => let (r, l) = lr in Hold.near(l, Hand.mirror(r)))
)

// The trigger bends the index alone, further in; the grip the other three.
expect (
  let (rest, pulled, squeezed) = (fingers(0.0, 0.0), fingers(1.0, 0.0), fingers(0.0, 1.0)) in
  pulled.index.curl > rest.index.curl && { pulled with index: rest.index } == rest
    && squeezed.middle.curl > rest.middle.curl && squeezed.ring.curl > rest.ring.curl && squeezed.little.curl > rest.little.curl
    && { squeezed with middle: rest.middle, ring: rest.ring, little: rest.little } == rest
)

// The source text, evaluated, is the pose it was written from.
expect source(sampleWrist) == "Hold.at(Point.v3(0.0355, -0.0123, 0.0701), Quat.normalize({ x: 0.03229, y: 0.10934, z: -0.68087, w: 0.72347 }))"
expect Hold.near(Hold.at(Point.v3(0.0355, -0.0123, 0.0701), Quat.normalize({ x: 0.03229, y: 0.10934, z: -0.68087, w: 0.72347 })), sampleWrist)
