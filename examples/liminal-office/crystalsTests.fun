// The crystal biome's checks (crystals.fun; tests.fun's cover the biomes' maps).

let trees = IslandLayout.trees
let kinds = [Crystals.Car, Crystals.Waste, Crystals.Dead, Crystals.Stand]
let within = (a: float, b: float): bool => Math.abs(a - b) < 0.001
// It's the last of the biomes.
expect (Island.biomes |> List.length) == Island.crystal + 1.0
// Every fir's place grows something, of all four kinds; cars and drums are the size they are.
expect kinds |> List.all((g) => List.length(trees |> Crystals.ofGrowth(g)) > 0.0)
expect (kinds |> List.map((g) => List.length(trees |> Crystals.ofGrowth(g))) |> List.sum) == List.length(trees)
expect trees |> List.all((t) => (Crystals.growthOf(t) != Crystals.Car && Crystals.growthOf(t) != Crystals.Waste) || Crystals.scaleOf(t) == 1.0)
// A crystal's six sides, six facets and root: 22 triangles, each corner on the skin and its point the length asked.
let one = Crystals.shaft(5.0, Vec3.make(0.0, 0.0, 0.0), Vec3.make(0.0, 1.0, 0.0), 3.0, 0.4)
expect (one |> List.map((f) => List.length(f) - 2.0) |> List.sum) == 22.0
expect one |> List.flatten |> List.all((e) => e.across >= 0.0 && e.across <= 1.0 && e.up >= 0.0 && e.up <= 1.0)
expect within(one |> List.flatten |> List.map((e) => Vec3.y(e.at)) |> List.maximum |> Option.defaultValue(0.0), 3.0)
// You can't walk into a stand: the roots of all ten shafts are in its box, but for some of the thickness of the outermost.
let whole: Island.Tree = { id: 2.0, x: 0.0, y: 0.0, z: 0.0, yaw: 0.0, size: 1.0, variant: 0.0 }
expect Crystals.growthOf(whole) == Crystals.Stand
let roots = Crystals.cluster(3.0, 9.0, 1.7, 4.8, 0.46) |> List.flatten |> List.filter((e) => e.up == 0.05)
expect List.length(roots) >= 60.0
expect roots |> List.all((e) => Crystals.solidOf(whole) |> List.any((b) => Math.abs(Vec3.x(e.at)) < b.w / 2.0 + 0.5 && Math.abs(Vec3.z(e.at)) < b.d / 2.0 + 0.5))
// From the middle of the grove by the town: something solid for every prop at hand, and two lights at each car and dump.
let grove = Island.regroup(Island.noProps, true, -170.0, 40.0, 200.0)
expect List.length(grove.solid.trees) > 0.0
expect List.length(Crystals.bodies(grove.solid)) >= List.length(grove.solid.trees) + List.length(grove.solid.rocks)
expect List.length(Crystals.lightsOf(1.0, grove)) == 2.0 * List.length(List.append(grove.near |> Crystals.ofGrowth(Crystals.Car), grove.near |> Crystals.ofGrowth(Crystals.Waste)))
// The sparks reach half a tile past you every way, wherever you are.
expect [-300.0, -8.0, 0.0, 7.9, 512.5] |> List.all((at) => let low = 16.0 * Crystals.firstTile(at, 16.0) in low <= at - 8.0 && low + 32.0 >= at + 8.0)
// J's stop there stands on the ground its nearest props do, and looks out from beside a grove: a car, a dump and a dead tree, all within 60 m.
let seen = Island.regroup(Island.noProps, true, -157.0, 54.6, 60.0)
expect kinds |> List.all((g) => List.length(List.append(seen.far, seen.near) |> Crystals.ofGrowth(g)) > 0.0)
expect (let (y, _) = Crystals.groveView in seen.near |> List.all((t) => Math.abs(y - (t.y + Island.lift)) < 0.5))
// The shafts that lean out low beside the car are solid too, to their tips.
let left = { whole with id: 0.0 }
expect [(1.7, -2.05), (1.45, 0.7), (-1.45, 0.4)] |> List.all((e) => let (x, z) = e in
  Crystals.solidOf(left) |> List.any((b) => Math.abs(x - b.x) <= b.w / 2.0 && Math.abs(z - b.z) <= b.d / 2.0))
