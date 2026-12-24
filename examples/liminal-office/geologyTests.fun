// The spring's, the cave's and the boulders' checks (geology.fun; island.mjs guards the ground under them).

let v = Vec3.make
let clear = RoadsideTests.clearWalk
let at = RoadsideTests.inTheWay
let spring = at(0.0, Geology.spring.solids)
let cave = at(0.0, Geology.cave.solids)
let every = List.append(Roadside.formations, Roadside.boulders)

// Off everything else, the roads too; only the spring and the cave are J's.
expect (Roadside.formations |> List.map((s) => s.at.name)) == ["island-spring", "island-cave"]
expect List.length(Roadside.boulders) >= 20.0 && (Geology.piles |> List.all((e) => let (kind, _) = e in IslandLayout.boulders |> List.any((b) => b.kind == kind)))
expect every |> List.all((s) => List.flatten([Roadside.staircases, Roadside.scattered, Roadside.island]) |> List.all((o) => Kit.away(o, s.at.x, s.at.z) > 15.0))
expect every |> List.all((s) => every |> List.all((o) => o.at.name == s.at.name || Kit.away(o, s.at.x, s.at.z) > 15.0))
expect every |> List.all((s) => Highways.roads |> List.all((r) => r.points |> List.all((p) => Math.hypot(Vec3.x(p) - s.at.x, Vec3.z(p) - s.at.z) > r.half + 5.0)))
// Solid within their plots, lit from there, and small enough for the headset.
let kinds = List.append(Geology.kinds, Geology.piles)
expect kinds |> List.all((e) => let (_, k) = e in k.solids |> List.map(RoadsideTests.upright) |> List.all((b) => let r = ParkTests.boundsOf(b) in
  b.w > 0.0 && b.h > 0.0 && b.d > 0.0 && Math.max(0.0 - r.x0, r.x1) <= k.size.w / 2.0 && Math.max(0.0 - r.z0, r.z1) <= k.size.d / 2.0))
expect kinds |> List.all((e) => let (_, k) = e in List.length(k.lights) <= 4.0 && (k.lights |> List.all((l) => Math.abs(l.x) < k.size.w / 2.0 && Math.abs(l.z) < k.size.d / 2.0)))
expect Geology.kinds |> List.all((e) => let (_, k) = e in Model.inspect(k.still).triangles < 40000.0 && (let (x, z, _, _) = k.view in not RoadsideTests.blocked(k, x, z)))
expect Geology.piles |> List.all((e) => let (_, k) = e in Model.inspect(k.still).triangles < 2500.0)

// You can come up to the spring from the south, right to the lip, and round it; not into the water.
expect clear(spring, 1.5, -15.5, 0.0, -9.0)
let bank = at(0.33, Geology.spring.solids)
let round = Rounds.pairs(List.range(33.0) |> List.map((k) => let b = k * Math.pi / 16.0 in Rounds.out(Geology.lip(b) + 1.3, 0.0, b)))
expect round |> List.all((e) => let (p, q) = e in clear(bank, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect round |> List.all((e) => let (p, _) = e in not clear(at(0.46, Geology.spring.solids), Vec3.x(p), Vec3.z(p), 0.0, 0.0))
// From the lowest ground its plot may have (island.mjs's `drop`), a slope to walk up, then steps you can take.
expect Geology.skirt.low < -0.85
expect Rounds.pairs([0.05, ..Geology.treads |> List.map((e) => let (_, y) = e in y)]) |> List.all((e: (float, float)) => let (a, b) = e in b > a && b - a <= 0.2)
expect Geology.spring.solids |> List.all((b) => Math.abs(b.tilt) < 0.6)
// What stops you is where the rock is: no more than half a metre in from its faces.
let faces = Geology.humps |> List.filter((e) => let (z, _, _) = e in z > -9.0 && z < 10.5) |> List.concatMap((e) => let (z, half, _) = e in [-1.0, 1.0] |> List.map((s) => (Geology.leanAt(z) + s * (half - 0.5), z)))
expect faces |> List.all((e) => let (x, z) = e in not clear(cave, x, z, x, z))
// The ripples, a slide and a corner out, stay buried in the bank, and it stands over them.
expect Geology.tiles |> List.all((e) => let (x, z) = e in Math.hypot(x, z) + 1.21 * Geology.ripple < Geology.shore(Math.atan2(0.0 - z, x)) + Geology.pool.bank)
expect List.range(44.0) |> List.all((j) => let edge = Geology.shoreAt(2.0, 0.33) |> List.nth(j) |> Option.defaultValue(v(0.0, 0.0, 0.0)) in
  Vec3.length(edge |> Vec3.sub(v(0.0, 0.33, 0.0))) > Geology.shore(2.0 * Math.pi * j / 44.0) + Geology.pool.bank && Vec3.y(edge) > Geology.pool.water + 0.02)
// The spires stand clear of its banks, no two in each other.
expect Geology.spires |> List.all((s) => Geology.spires |> List.all((o) => o.seed == s.seed || Math.hypot(o.x - s.x, o.z - s.z) > 0.9 * (s.r + o.r)))

// You can walk the cave from the mailbox to the mat, and not through its sides or the door.
let line = [v(0.0, 0.0, -11.8), ..List.range(23.0) |> List.map((k) => let z = Geology.along(k / 24.0) in v(Geology.midAt(z), 0.0, z))]
expect Rounds.pairs(line) |> List.all((e) => let (p, q) = e in clear(cave, Vec3.x(p), Vec3.z(p), Vec3.x(q), Vec3.z(q)))
expect line |> List.drop(4.0) |> List.all((p) => [-1.0, 1.0] |> List.all((s) => not clear(cave, Vec3.x(p), Vec3.z(p), Vec3.x(p) + 3.0 * s, Vec3.z(p))))
expect not clear(cave, 0.0, Geology.doorZ - 1.0, 0.0, Geology.doorZ)
// You can't see the door from the way in, till the bend.
expect not clear(cave, 0.0, Geology.mouth, 0.0, Geology.doorZ - 0.6)
// Its lights are in the open, not in the rock; nothing hangs where your head goes.
expect Geology.cave.lights |> List.all((l) => Math.abs(l.x - Geology.midAt(l.z)) < 1.0)
expect Geology.spikes |> List.all((s) => s.y - s.h > 1.75 || Math.abs(s.x - Geology.midAt(s.z)) > 0.75)

// The one that's somebody's height; and between the two halves of the split one there's room to stand.
let kindOf = (name: string): List<Parks.Turned> => Geology.piles |> List.concatMap((e) => let (n, k) = e in if n == name then k.solids else [])
let top = kindOf("someone") |> List.fold((h, b) => Math.max(h, b.y + b.h / 2.0), 0.0)
expect top > 1.6 && top < 1.85
expect clear(at(0.0, kindOf("split")), 0.0, 2.9, 0.0, -1.0)
// And behind the big ones, cover.
expect ["jumble", "split", "perched", "stack"] |> List.all((name) => kindOf(name) |> List.any((b) => b.w > 1.2 && b.y + b.h / 2.0 > 1.0))
// Every stone on the ground is in it, wherever island.mjs may have put it (`drop`).
expect Geology.piles |> List.all((e) => let (_, k) = e in k.solids |> List.all((b) => b.y > 0.6 || b.y - b.h / 2.0 < -0.3))
