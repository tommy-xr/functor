// BENCH: spatial buckets -- groups 500 objects by grid cell (Map.groupBy),
// then counts each one's neighbours from the 3x3 cells around it (4.5k
// Map.getOr, a third of them misses). The pattern in `Map.groupBy`'s docs.
//
// Convention: `main` is the timed unit of work. Also:
// `functor-lang run map_group_by.fun`.
let radius = 2.0
let cellSize = 2.5
let cellOf = (v: float): float => Math.floor(v / cellSize)
let cellKey = (cx: float, cz: float): float => cx * 65536.0 + cz
let byCell = (things) => things |> Map.groupBy((t) => cellKey(cellOf(t.x), cellOf(t.z)))

let around = [-1.0, 0.0, 1.0]
let near = (x: float, z: float, cells) =>
  around
    |> List.concatMap((dx) => around |> List.concatMap((dz) =>
      cells |> Map.getOr(cellKey(cellOf(x) + dx, cellOf(z) + dz), [])))
    |> List.filter((t) => Math.hypot(t.x - x, t.z - z) <= radius)

// Scattered over a 40 x 40 field.
let spread = (i: float, step: float, prime: float): float => Math.mod(i * step, prime) / prime * 40.0 - 20.0
let things =
  List.range(500.0) |> List.map((i) => { x: spread(i, 7919.0, 997.0), z: spread(i, 104729.0, 991.0) })

let main = () =>
  let cells = byCell(things) in
  things |> List.fold((n, t) => n + List.length(near(t.x, t.z, cells)), 0.0)
