// The parked cars' checks (cars.fun).

// Each merges to one draw's worth of plain colours, cheap enough to park
// forty of them on the headset.
let merged = Model.fromScene(Cars.fleet |> List.head |> Option.defaultValue(Scene.group([])))
expect let n = Model.inspect(merged).triangles in n > 0.0 && n < 1200.0
// A paint past the last repeats; the next is another. A car's solid stands on
// its ground.
let painted = (paint: float) => Cars.sceneOf({ x: 0.0, y: 0.0, z: 0.0, yaw: 0.0, paint: paint })
expect Scene.equals(painted(7.0), painted(1.0)) && not Scene.equals(painted(7.0), painted(2.0))
expect Cars.solidOf({ x: 1.0, y: 0.5, z: 2.0, yaw: 0.0, paint: 7.0 }) == Parks.turned(1.0, 2.0, 0.5, 1.95, 1.84, 4.84, 0.0)
