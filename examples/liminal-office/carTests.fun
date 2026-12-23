// The parked cars' checks (cars.fun).

// Each merges to one draw's worth of plain colours, cheap enough to park
// forty of them on the headset.
let merged = Model.fromScene(Cars.fleet |> List.head |> Option.defaultValue(Scene.group([])))
expect let n = Model.inspect(merged).triangles in n > 0.0 && n < 1300.0
// A paint past the last repeats, and a car's solid stands on its ground.
expect Cars.solidOf({ x: 1.0, y: 0.5, z: 2.0, yaw: 0.0, paint: 7.0 }) == Parks.turned(1.0, 2.0, 0.5, 1.95, 1.84, 4.84, 0.0)
