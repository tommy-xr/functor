// A kitchen chair, facing south.

let box = Kit.box
let wood = Color.rgb(0.30, 0.17, 0.08)
let chair: Scene.t = Kit.painted(wood, List.flatten([
  [box(0.0, 0.44, 0.0, 0.42, 0.04, 0.42), box(0.0, 0.84, 0.19, 0.42, 0.10, 0.025), box(0.0, 0.66, 0.19, 0.42, 0.06, 0.025)],
  Kit.sides |> List.concatMap((s) => [box(0.19 * s, 0.0, -0.19, 0.04, 0.44, 0.04), box(0.19 * s, 0.0, 0.19, 0.04, 0.96, 0.04), box(0.19 * s, 0.20, 0.0, 0.025, 0.025, 0.38)])]))
