// The food store's checks (foodStore.fun; roadsideTests.fun's cover every site).

let ground: List<Parks.Turned> = RoadsideTests.inTheWay(FoodStore.apron, FoodStore.solids)
let clear = RoadsideTests.clearWalk
// Between the queue and the fridge's door.
let beside = 0.75
let end = FoodStore.fridge.z1 - 0.6
// In between the doors, up beside the queue and into the fridge; no other way in.
expect clear(ground, 0.0, -30.0, 0.0, -9.0) && clear(ground, 0.0, -9.0, beside, -2.0) && clear(ground, beside, -2.0, beside, end)
expect RoadsideTests.onlyFront(List.append(FoodStore.panes, FoodStore.outer), FoodStore.mid)
// Up the aisles either side and along the freezers, and round at the back.
let along = (x0: float, x1: float): bool => FoodStore.sides |> List.all((s) => clear(ground, s * x0, -3.6, s * x1, 24.4))
expect along(3.6, 6.0) && along(8.0, 11.2)
expect FoodStore.sides |> List.all((s) => clear(ground, 6.0 * s, 24.4, 11.2 * s, 24.4))
// Everything grows as you go in, by the same steps: shelves, and the queue between them.
let sizes = FoodStore.queue |> List.map((t) => t.s)
expect sizes |> List.zip(List.drop(1.0, sizes)) |> List.all((e: (float, float)) => let (a, b) = e in b >= a)
expect (sizes |> List.maximum |> Option.defaultValue(0.0)) > 2.5
// A gap to walk by it all the way, and none of it through the roof.
expect FoodStore.queue |> List.all((t) => t.x + 0.3 * t.s < beside - RoadsideTests.girth)
expect 2.15 * FoodStore.grow.most < FoodStore.hall.h - 0.5
