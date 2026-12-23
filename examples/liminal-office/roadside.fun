// Where the roadside sites stand: round the park town (R), and on the island
// (island.mjs places those). J jumps before each in turn.

let town: List<Kit.Placed> = [
  { kind: GasStation.kind, at: { name: "gas-east", x: 80.0, y: Exterior.street, z: -12.0, yaw: 90.0 } },
  { kind: DriveIn.kind, at: { name: "drive-north", x: -12.0, y: Exterior.street, z: 92.0, yaw: 0.0 } },
]
let kindOf = (name: string): Kit.Kind => if name == "drive" then DriveIn.kind else GasStation.kind
// Lifted as island.fun lifts the terrain.
let island: List<Kit.Placed> = IslandLayout.sites |> List.map((s) =>
  { kind: kindOf(s.kind), at: { name: s.name, x: s.x, y: s.y + Island.lift, z: s.z, yaw: s.yaw } })
