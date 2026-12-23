// The power line's checks (pylons.fun).

let lines = List.append(Pylons.island, Pylons.town)
let every = (f: (Pylons.Line) => bool): bool => lines |> List.all(f)
// One to each place with a monolith, and the island's crosses it.
expect List.length(Pylons.town) == 1.0 && List.length(Pylons.island) == 1.0
expect Pylons.island |> List.all((l) => List.length(l.pylons) >= 6.0)
// The wires are one unbroken run from the far end into the stone: each span
// starts where the one before it ends.
expect every((l) => List.zip(List.drop(1.0, l.spans), l.spans) |> List.all((e) =>
  let (inner, outer) = e in
  List.zip(outer.wires, inner.wires) |> List.all((w) => let (a, b) = w in Vec3.distance(a.from, b.to) < 0.001)))
expect every((l) => List.take(1.0, l.spans) |> List.all((s) => s.wires |> List.all((w) =>
  Math.hypot(Vec3.x(w.to) - Vec3.x(l.stone), Vec3.z(w.to) - Vec3.z(l.stone)) < Parks.monolithSize.w / 2.0
    && Vec3.y(w.to) - Vec3.y(l.stone) < Parks.monolithSize.h)))
// The island's hang clear of the sites they cross: over the tallest (the
// freeway's lamps, 15.2 m up) at any point near one.
let over = (s: Kit.Placed, p: Vec3.t): bool => Kit.away(s, Vec3.x(p), Vec3.z(p)) > 0.0 || Vec3.y(p) > s.at.y + 15.5
expect Pylons.island |> List.all((l) => l.spans |> List.all((s) => s.wires |> List.all((w) =>
  List.range(21.0) |> List.all((k) => Roadside.island |> List.all((site) => over(site, Pylons.along(w, k / 20.0)))))))
// And no pylon stands in a site.
let clearOf = (sites: List<Kit.Placed>, ls: List<Pylons.Line>): bool => ls |> List.all((l) => l.pylons |> List.all((p) =>
  sites |> List.all((s) => Kit.away(s, p.x, p.z) > Pylons.feet)))
expect clearOf(Roadside.town, Pylons.town) && clearOf(Roadside.island, Pylons.island)
// The light runs towards the stone.
expect every((l) => List.take(1.0, l.spans) |> List.all((s) => s.wires |> List.all((w) =>
  let distance = (t: float) => let b = Pylons.pulseAt(w, t) in Math.hypot(b.x - Vec3.x(l.stone), b.z - Vec3.z(l.stone)) in
  distance(0.4) < distance(0.2))))
// Slid from one moment to the next, each light stays on its wire: the pair
// goes the same way, near enough.
expect every((l) => l.spans |> List.all((s) => List.range(Pylons.beats - 1.0) |> List.all((n) =>
  let (now, next) = (n / Pylons.beats, (n + 1.0) / Pylons.beats) in
  List.zip(List.drop(1.0, s.wires), Pylons.pulsesAt(s.wires, now) |> List.concatMap((p) => [p.step, p.step])) |> List.indexedMap((i, e) =>
    let (step, w) = e in
    let t = Math.mod(now + 0.37 * Math.floor(i / 2.0), 1.0) in
    Vec3.distance(Pylons.along(w, t) |> Vec3.add(step), Pylons.along(w, t + 1.0 / Pylons.beats)) < 0.08) |> List.all((ok) => ok))))
// The town's ground lies under every pylon of its line, and past its end.
expect Pylons.town |> List.all((l) => l.pylons |> List.all((p) => p.x - 70.0 > Block.centre - 1.5 * Block.groundSize && Math.abs(p.z) < Block.groundSize / 2.0))
// The glow by the island's stone is the one its night map holds.
expect Pylons.island |> List.all((l) => let (a, b) = (Pylons.lampOf(l), IslandLayout.stoneLamp) in
  Math.hypot(a.x - b.x, a.z - b.z) + Math.abs(a.y - b.y) < 0.01 && a.intensity == b.intensity && a.range == b.range)
// Several pylons show at once, so one is small.
expect Model.inspect(Pylons.pylon).triangles < 4000.0
