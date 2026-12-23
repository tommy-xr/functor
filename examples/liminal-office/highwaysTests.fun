// The island's roads' checks (highways.fun; island.mjs guards the ground under them).

let roads = Highways.roads
let far = 1000000.0
let first = (r: Highways.Road): Vec3.t => r.points |> List.nth(0.0) |> Option.defaultValue(Vec3.make(far, far, far))
let last = (r: Highways.Road): Vec3.t => r.points |> List.nth(List.length(r.points) - 1.0) |> Option.defaultValue(Vec3.make(far, far, far))
let named = (name: string): List<Highways.Road> => roads |> List.filter((r) => r.name == name)
let flatly = (a: Vec3.t, b: Vec3.t): float => Math.hypot(Vec3.x(a) - Vec3.x(b), Vec3.z(a) - Vec3.z(b))
let lots = roads |> List.filter((r) => Text.contains("lot-", r.name))

// Every site and park has its own way, from its front; but for the pool, which no road comes near.
expect List.append(IslandLayout.parks |> List.map((p) => (p.name, p.x, p.z)), IslandLayout.sites |> List.map((s) => (s.name, s.x, s.z)))
  |> List.all((s) => let (name, x, z) = s in
    let at = Vec3.make(x, 0.0, z) in
    if name == "island-pool" then roads |> List.all((r) => r.points |> List.all((p) => flatly(p, at) > 80.0))
    else roads |> List.any((r) => $"island-{r.name}" == name && flatly(first(r), at) < 60.0))
// The loop leaves the town on one side and comes back to the other, over 4 km round.
let loop = named("loop")
expect List.length(loop) == 1.0
expect loop |> List.all((r) => Vec3.x(first(r)) > 30.0 && Vec3.x(last(r)) < -50.0 && Math.abs(Vec3.z(first(r)) - Vec3.z(last(r))) < 1.0)
expect (loop |> List.concatMap((r) => Rounds.pairs(r.points)) |> List.map((e) => let (a, b) = e in flatly(a, b)) |> List.sum) > 4000.0
// Every other one ends on a road: on it, not near it.
expect roads |> List.filter((r) => r.name != "loop" && not Text.contains("lot-", r.name)) |> List.all((r) =>
  roads |> List.any((o) => o.name != r.name && (o.points |> List.any((p) => Vec3.distance(p, last(r)) < 1.0))))
// None is broken, or too steep to walk.
expect roads |> List.all((r) => Rounds.pairs(r.points) |> List.all((e) =>
  let (a, b) = e in flatly(a, b) < 8.0 && Math.abs(Vec3.y(a) - Vec3.y(b)) <= 0.12 * flatly(a, b)))
// The empty close: six driveways from its kerb, and nothing at the end of any.
expect List.length(lots) == 6.0
expect named("court") |> List.any((c) => c.bulb > 8.0 && (lots |> List.all((l) => flatly(last(l), first(c)) < c.bulb && flatly(first(l), first(c)) > c.bulb + 8.0)))
expect lots |> List.all((l) => IslandLayout.sites |> List.all((s) => flatly(first(l), Vec3.make(s.x, 0.0, s.z)) > 100.0))
// Only the two-lane roads are marked: the loop, two streets and the close.
expect (roads |> List.filter(Highways.marked) |> List.length) == 4.0
// Nothing stands on the paving: no pylon's feet, tree or rock.
let onRoad = (x: float, z: float, room: float): bool => roads |> List.any((r) => r.points |> List.any((p) => flatly(p, Vec3.make(x, 0.0, z)) < r.half + room))
expect IslandLayout.pylons |> List.all((p) => not onRoad(p.x, p.z, 5.6))
expect (IslandLayout.trees |> List.all((t) => not onRoad(t.x, t.z, 3.0))) && (IslandLayout.rocks |> List.all((t) => not onRoad(t.x, t.z, 3.0)))
// The loop's line breaks on the side a road comes in, and the far side's runs on, unless one comes in there too.
let endOf = (m): Vec3.t => named(m.of) |> List.head |> Option.map(Highways.endOf) |> Option.defaultValue(Vec3.make(far, 0.0, far))
let edgeAt = (m, s: float): Vec3.t =>
  let spots = loop |> List.concatMap(Highways.spotsOf) in
  match spots |> List.filter((o) => Vec3.distance(o.at, endOf(m)) < 1.2) with
  | [o, .._] => o.at |> Vec3.add(o.left |> Vec3.scale(3.05 * s))
  | _ => Vec3.make(far, far, far)
let onLoop = Highways.mouths |> List.filter((m) => Vec3.distance(edgeAt(m, 0.0), endOf(m)) < 2.0)
expect List.length(onLoop) > 8.0
let broken = onLoop |> List.map((m) => [-1.0, 1.0] |> List.filter((s) => Highways.crosses("loop", edgeAt(m, 0.0), edgeAt(m, s))) |> List.length)
expect broken |> List.all((n) => n >= 1.0)
expect (broken |> List.filter((n) => n == 1.0) |> List.length) > List.length(onLoop) / 2.0
// By day or night only what's at hand is drawn.
expect Highways.stretches |> List.all((s) => (Highways.stretches |> List.filter((o) => Vec3.distance(o.middle, s.middle) < Highways.shownBy) |> List.length) < 28.0)
// The paving goes right up to the town at both ends, and nothing stands where a road opens out into another.
expect loop |> List.all((r) => [first(r), last(r)] |> List.all((p) => Highways.stretches |> List.any((s) => Vec3.distance(s.middle, Highways.lifted(p)) < Highways.stretch + 1.0)))
let inMouth = (x: float, z: float, room: float): bool => Highways.mouths |> List.any((m) => m.half > 2.0 && flatly(m.at, Vec3.make(x, 0.0, z)) < m.half + Highways.flare + room)
expect not (IslandLayout.pylons |> List.any((p) => inMouth(p.x, p.z, 5.6)))
expect not (List.append(IslandLayout.trees |> List.map((t) => (t.x, t.z)), IslandLayout.rocks |> List.map((t) => (t.x, t.z))) |> List.any((e) => let (x, z) = e in inMouth(x, z, 1.0)))
// Laid, eased and clear of its bumps, the middle's still no steeper than you can walk.
expect loop |> List.concatMap(Highways.spotsOf) |> Rounds.pairs |> List.all((e) => let (a, b) = e in
  Math.abs(Vec3.y(a.at) + Highways.overAt(a, 0.0) - Vec3.y(b.at) - Highways.overAt(b, 0.0)) <= 0.14 * flatly(a.at, b.at))
