// What's fixed to a building's walls: outlets, switches, conduit, panels, grilles,
// ducts; and, sparingly, what shouldn't be: boot prints that go up one, and gashes.
//
// A fitting is laid out on its wall: `u` along it, `y` up, facing north (+z),
// `on` then sets it on the real one. fittings.mjs makes the boot print.

let v = Vec3.make
let grey = Kit.grey
let box = Kit.box

// Boxes by finish, so a building's whole lot is one draw of each.
type Parts = { pale: List<Parks.Turned>, metal: List<Parks.Turned>, dark: List<Parks.Turned>, red: List<Parks.Turned>, round: List<Parks.Turned>, can: List<Parks.Turned> }
let none: Parts = { pale: [], metal: [], dark: [], red: [], round: [], can: [] }
let mapped = (f: (List<Parks.Turned>) => List<Parks.Turned>, p: Parts): Parts =>
  { pale: f(p.pale), metal: f(p.metal), dark: f(p.dark), red: f(p.red), round: f(p.round), can: f(p.can) }
let all = (ps: List<Parts>): Parts => {
  pale: ps |> List.concatMap((p) => p.pale), metal: ps |> List.concatMap((p) => p.metal), dark: ps |> List.concatMap((p) => p.dark),
  red: ps |> List.concatMap((p) => p.red), round: ps |> List.concatMap((p) => p.round), can: ps |> List.concatMap((p) => p.can) }
let scene = (p: Parts): Scene.t => Scene.group([
  Kit.painted(grey(0.62), p.pale), Kit.painted(grey(0.34), p.metal), Kit.painted(grey(0.025), p.dark), Kit.painted(Color.rgb(0.42, 0.04, 0.03), p.red),
  Rounds.drums(grey(0.40), p.round), Rounds.drums(Color.rgb(0.42, 0.04, 0.03), p.can)])

// A wall's face: where its `u` is 0, and which way it faces, from north.
type Wall = { x: float, z: float, yaw: float }
// One at x, or z, facing that way. Facing west its `u` is z, east -z; north x, south -x.
let facingWest = (x: float): Wall => { x: x, z: 0.0, yaw: 0.0 - Math.pi / 2.0 }
let facingEast = (x: float): Wall => { x: x, z: 0.0, yaw: Math.pi / 2.0 }
let facingNorth = (z: float): Wall => { x: 0.0, z: z, yaw: 0.0 }
let facingSouth = (z: float): Wall => { x: 0.0, z: z, yaw: Math.pi }
let on = (w: Wall, ps: List<Parts>): Parts => all(ps) |> mapped(List.map((b) => Rounds.set(w.yaw, 0.0, b) |> Kit.shift(w.x, 0.0, w.z)))

// Conduit through `points` (u, y), clipped to the wall, an elbow at each turn.
let conduit = (points: List<(float, float)>): Parts =>
  let ps = points |> List.map((e) => let (u, y) = e in v(u, y, 0.03)) in
  let clips = Rounds.pairs(ps) |> List.concatMap((e) => let (a, b) = e in
    let n = Math.max(1.0, Math.floor(Vec3.distance(a, b) / 2.4)) in
    List.range(n) |> List.map((k) => let p = Vec3.lerp(b, (k + 0.5) / n, a) in box(Vec3.x(p), Vec3.y(p) - 0.03, 0.02, 0.06, 0.06, 0.04))) in
  { none with metal: List.flatten([Rounds.run(0.026, ps), Rounds.turns(0.043, ps |> List.drop(1.0) |> List.take(List.length(ps) - 2.0)), clips]) }
// A plate's two sockets, `out` from the wall.
let sockets = (u: float, y: float, out: float): List<Parks.Turned> => [y + 0.012, y - 0.040] |> List.concatMap((sy) =>
  [box(u - 0.011, sy, out, 0.005, 0.020, 0.004), box(u + 0.011, sy, out, 0.005, 0.016, 0.004), box(u, sy - 0.013, out, 0.008, 0.008, 0.004)])
// An outlet flush in the wall; and in a steel box on it, fed from `top`.
let outlet = (u: float, y: float): Parts => { none with pale: [box(u, y - 0.06, 0.004, 0.074, 0.12, 0.008)], dark: sockets(u, y, 0.008) }
let boxed = (u: float, y: float, top: float): Parts => all([conduit([(u, y), (u, top)]),
  { none with metal: [box(u, y - 0.07, 0.03, 0.11, 0.14, 0.06)], pale: [box(u, y - 0.06, 0.06, 0.074, 0.12, 0.006)], dark: sockets(u, y, 0.063) }])
// A light switch, flush.
let switch = (u: float, y: float): Parts => { none with pale: [box(u, y - 0.06, 0.004, 0.074, 0.12, 0.008), box(u, y - 0.004, 0.014, 0.010, 0.022, 0.018)], dark: [box(u, y - 0.015, 0.007, 0.014, 0.030, 0.004)] }
// Two buttons and a stop, fed from `top`: what works a door.
let buttons = (u: float, y: float, top: float): Parts => all([conduit([(u, y), (u, top)]),
  { none with metal: [box(u, y - 0.13, 0.04, 0.12, 0.26, 0.08)], dark: [0.06, 0.0] |> List.map((k) => box(u, y + k, 0.085, 0.04, 0.04, 0.02)), red: [box(u, y - 0.09, 0.09, 0.055, 0.055, 0.03)] }])
// A breaker panel, its door shut, conduit in a row up out of it to `top`.
let panel = (u: float, y: float, top: float): Parts => all([
  { none with metal: [box(u, y, 0.07, 0.56, 1.0, 0.14), box(u, y + 0.03, 0.144, 0.48, 0.94, 0.012)],
    dark: [box(u + 0.20, y + 0.46, 0.155, 0.03, 0.10, 0.02), box(u - 0.10, y + 0.30, 0.151, 0.16, 0.006, 0.004)], pale: [box(u - 0.10, y + 0.74, 0.151, 0.16, 0.09, 0.004)] },
  ..[-0.18, -0.06, 0.06, 0.18] |> List.map((k) => conduit([(u + k, y + 1.0), (u + k, top)]))])
// A grille `w` × `h`, its slats dark between.
let grille = (u: float, y: float, w: float, h: float): Parts =>
  let n = Math.floor(h / 0.09) in
  { none with dark: [box(u, y, 0.006, w, h, 0.012)], metal: List.flatten([[0.0 - 0.03, h] |> List.map((k) => box(u, y + k, 0.015, w + 0.06, 0.03, 0.03)), [-0.5, 0.5] |> List.map((s) => box(u + s * (w + 0.03), y, 0.015, 0.03, h, 0.03)),
    List.range(n) |> List.map((k) => box(u, y + (k + 0.4) * h / n, 0.014, w, 0.034, 0.016))]) }
// An extinguisher on its hook, and the plate over it.
let extinguisher = (u: float): Parts => { none with
  can: [Kit.bar(0.16, v(u, 0.92, 0.11), v(u, 1.36, 0.11))], metal: [Kit.bar(0.05, v(u, 1.36, 0.11), v(u, 1.44, 0.11)), box(u, 1.2, 0.02, 0.05, 0.12, 0.04)],
  dark: [Kit.bar(0.022, v(u + 0.03, 1.42, 0.12), v(u + 0.10, 1.22, 0.14)), Kit.bar(0.022, v(u + 0.10, 1.22, 0.14), v(u + 0.09, 1.0, 0.13)), box(u, 1.44, 0.13, 0.03, 0.03, 0.12)],
  pale: [box(u, 1.12, 0.192, 0.09, 0.12, 0.004), box(u, 1.88, 0.012, 0.05, 0.16, 0.004)], red: [box(u, 1.84, 0.006, 0.20, 0.24, 0.010)] }
// A break-glass alarm.
let alarm = (u: float): Parts => { none with red: [box(u, 1.30, 0.025, 0.11, 0.11, 0.05)], pale: [box(u, 1.325, 0.052, 0.06, 0.06, 0.004)] }
// A pipe down the wall from `top`, on brackets.
let downpipe = (u: float, top: float): Parts => { none with round: [Kit.bar(0.11, v(u, 0.10, 0.09), v(u, top, 0.09))],
  metal: [0.35, 0.65, 0.95] |> List.map((k) => box(u, k * top - 0.02, 0.05, 0.15, 0.04, 0.10)) }

// Round duct `w` across, level from `a` to `b`: a band at each joint, straps up to
// `top`, and a grille underneath between.
let duct = (w: float, top: float, a: Vec3.t, b: Vec3.t): Parts =>
  let n = Math.ceil(Vec3.distance(a, b) / 3.0) in
  let at = (t: float): Vec3.t => Vec3.lerp(b, t, a) in
  { none with round: [Kit.bar(w, a, b), ..List.range(n + 1.0) |> List.map((k) => let t = Math.clamp(0.004, 0.996, k / n) in Kit.bar(w * 1.07, at(t - 0.0025), at(t + 0.0025)))],
    metal: List.range(n) |> List.map((k) => let p = at((k + 0.25) / n) in box(Vec3.x(p), Vec3.y(p), Vec3.z(p), 0.03, top - Vec3.y(p), 0.03)),
    dark: List.range(n) |> List.map((k) => let p = at((k + 0.5) / n) in box(Vec3.x(p), Vec3.y(p) - w / 2.0 - 0.03, Vec3.z(p), 0.34, 0.06, 0.34)) }
// A sprinkler main, level from `a` to `b`, a head every three metres, hung from `top`.
let sprinklers = (top: float, a: Vec3.t, b: Vec3.t): Parts =>
  let long = Vec3.distance(a, b) in
  let n = Math.floor(long / 3.0) in
  { none with can: [Kit.bar(0.09, a, b)], metal: List.range(n) |> List.concatMap((k) => let p = Vec3.lerp(b, (k + 0.5) / n, a) in let strap = Vec3.lerp(b, (k + 0.5) / n + 0.3 / long, a) in
    [box(Vec3.x(p), Vec3.y(p) - 0.20, Vec3.z(p), 0.025, 0.18, 0.025), box(Vec3.x(p), Vec3.y(p) - 0.21, Vec3.z(p), 0.07, 0.01, 0.07), box(Vec3.x(strap), Vec3.y(strap), Vec3.z(strap), 0.03, top - Vec3.y(strap), 0.03)]) }

// A thermostat; a soap dispenser, its drip tray under it.
let thermostat = (u: float): Parts => { none with pale: [box(u, 1.44, 0.014, 0.12, 0.085, 0.028)], dark: [box(u, 1.475, 0.029, 0.07, 0.03, 0.003)] }
let soap = (u: float): Parts => { none with pale: [box(u, 1.12, 0.055, 0.12, 0.26, 0.11)], dark: [box(u, 1.17, 0.111, 0.04, 0.10, 0.003), box(u, 1.10, 0.06, 0.05, 0.02, 0.05)], metal: [box(u, 0.98, 0.06, 0.13, 0.012, 0.12)] }
// The rail at a bed's head: sockets and gas taps.
let bedhead = (u: float, y: float): Parts => { none with pale: [box(u, y, 0.035, 1.7, 0.17, 0.07)],
  dark: [-0.6, -0.45, 0.45, 0.6] |> List.concatMap((k) => sockets(u + k, y + 0.085, 0.071)),
  metal: [-0.2, 0.0, 0.2] |> List.map((k) => box(u + k, y + 0.05, 0.09, 0.06, 0.06, 0.05)), red: [box(u + 0.32, y + 0.06, 0.074, 0.05, 0.05, 0.012)] }
// In a ceiling at (x, y, z): a vent, and a smoke alarm.
let vent = (x: float, y: float, z: float, w: float): Parts => { none with dark: [box(x, y - 0.008, z, w, 0.008, w)],
  pale: List.append([-0.5, 0.5] |> List.concatMap((s) => [box(x + s * w, y - 0.018, z, 0.035, 0.018, w + 0.035), box(x, y - 0.018, z + s * w, w, 0.018, 0.035)]), [-0.3, -0.1, 0.1, 0.3] |> List.map((k) => box(x, y - 0.016, z + k * w, w, 0.012, 0.05))) }
let smoke = (x: float, y: float, z: float): Parts => { none with round: [Kit.bar(0.12, v(x, y - 0.035, z), v(x, y, z))], red: [box(x + 0.03, y - 0.038, z, 0.01, 0.004, 0.01)] }

// ---- What's wrong ---------------------------------------------------------------------

// Boot prints that come `off` metres to a wall over the floor at `y`, up it at `u`,
// and `over` metres on across the ceiling at `top`.
let pace = 0.44
let climb = (w: Wall, u: float, y: float, off: float, top: float, over: float): List<Instance.t> =>
  let paces = (long: float) => List.range(Math.floor(long / pace)) |> List.map((k) => (k, pace * (k + 0.5))) in
  let step = (k: float, py: float, pz: float, tip: Angle.t): Instance.t =>
    let side = if Math.mod(k, 2.0) == 0.0 then 1.0 else -1.0 in
    let p = Rounds.set(w.yaw, 0.0, box(u + 0.11 * side, py, pz, 0.0, 0.0, 0.0)) |> Kit.shift(w.x, 0.0, w.z) in
    Instance.at(v(p.x, p.y, p.z)) |> Instance.scaleXYZ(0.13 * side, 0.31, 1.0) |> Instance.rotateX(tip) |> Instance.rotateY(Angle.radians(w.yaw)) in
  List.flatten([
    paces(off) |> List.map((e) => let (k, d) = e in step(k, y + 0.012, off - d, -90deg)),
    paces(top - y) |> List.map((e) => let (k, d) = e in step(k, y + d, 0.012, 0deg)),
    paces(over) |> List.map((e) => let (k, d) = e in step(k, top - 0.012, d, 90deg))])
let prints = (is: List<Instance.t>): Scene.t => Kit.stains(Asset.texture("fit-boot.png"), is)
// Four gashes `long` through a sheet of steel, falling to the right: each a slit
// that narrows, and the edge it turned out.
let gashes = (u: float, y: float, long: float): Parts =>
  let line = (k: float, t: float): Vec3.t => v(u + long * (t * (1.0 - 0.08 * k) + 0.05 * k - 0.5), y - 0.21 * k - long * (0.34 * t + 0.10 * t * t), 0.0) in
  let cuts = List.range(4.0) |> List.concatMap((k) => List.range(4.0) |> List.map((i) => (line(k, i / 4.0), line(k, (i + 1.0) / 4.0), 0.036 - 0.007 * i))) in
  { none with dark: cuts |> List.map((e) => let (a, b, h) = e in Parks.beam(a, b, 0.008, h)),
    metal: cuts |> List.map((e) => let (a, b, h) = e in let up = v(0.0, h / 2.0 + 0.004, 0.004) in Parks.beam(a |> Vec3.add(up), b |> Vec3.add(up), 0.016, 0.010)) }
