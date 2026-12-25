// Where the roadside sites stand: round the park town (R), and on the island
// (island.mjs places those). J jumps before each in turn.

// By the names island.mjs gives them.
let kinds: List<(string, Kit.Kind)> = [("station", GasStation.kind), ("drive", DriveIn.kind), ("motel", Motel.kind), ("freeway", Freeway.kind), ("refinery", Refinery.kind), ("telescope", Telescope.kind), ("needle", Needle.kind), ("pyramid", Pyramid.kind), ("memorial", Memorial.kind), ("substation", Substation.kind), ("houses", HouseTower.kind), ("homes", ShowHomes.kind), ("doors", DoorWorks.kind), ("data", DataCenter.kind), ("plant", PowerPlant.kind), ("food", FoodStore.kind), ("play", PlayPlace.kind), ("airport", Airport.kind), ("pool", Poolrooms.kind), ("hospital", Hospital.kind), ("school", School.kind), ("hotel", Hotel.kind), ("pier", Lighthouse.kind), ("cargo", Warehouse.kind)]
let townSites = [
  { name: "gas-east", kind: "station", x: 80.0, y: Exterior.street, z: -12.0, yaw: 90.0 },
  { name: "drive-north", kind: "drive", x: -12.0, y: Exterior.street, z: 92.0, yaw: 0.0 },
  { name: "motel-north", kind: "motel", x: 60.0, y: Exterior.street, z: 86.0, yaw: 0.0 },
  { name: "freeway-south", kind: "freeway", x: 75.0, y: Exterior.street, z: -72.0, yaw: 180.0 },
  { name: "refinery-north", kind: "refinery", x: -90.0, y: Exterior.street, z: 96.0, yaw: 0.0 },
  { name: "telescope-south", kind: "telescope", x: -100.0, y: Exterior.street, z: -112.0, yaw: 180.0 },
  { name: "needle-south", kind: "needle", x: -30.0, y: Exterior.street, z: -150.0, yaw: 180.0 },
  { name: "pyramid-east", kind: "pyramid", x: 150.0, y: Exterior.street, z: 70.0, yaw: 90.0 },
  { name: "memorial-east", kind: "memorial", x: 140.0, y: Exterior.street, z: 0.0, yaw: 90.0 },
  { name: "substation-south", kind: "substation", x: 20.0, y: Exterior.street, z: -140.0, yaw: 180.0 },
  { name: "houses-west", kind: "houses", x: -165.0, y: Exterior.street, z: 30.0, yaw: -90.0 },
  { name: "homes-south", kind: "homes", x: 140.0, y: Exterior.street, z: -118.0, yaw: 180.0 },
  { name: "doors-north", kind: "doors", x: 46.0, y: Exterior.street, z: 150.0, yaw: 0.0 },
  { name: "data-north", kind: "data", x: 110.0, y: Exterior.street, z: 150.0, yaw: 0.0 },
  { name: "plant-north", kind: "plant", x: -18.0, y: Exterior.street, z: 158.0, yaw: 0.0 },
  { name: "food-north", kind: "food", x: -80.0, y: Exterior.street, z: 155.6, yaw: 0.0 },
  { name: "play-north", kind: "play", x: -150.0, y: Exterior.street, z: 152.0, yaw: 0.0 },
  { name: "airport-west", kind: "airport", x: -176.0, y: Exterior.street, z: -100.0, yaw: 180.0 },
  { name: "pool-east", kind: "pool", x: 168.0, y: Exterior.street, z: 158.0, yaw: 0.0 },
  { name: "hospital-south", kind: "hospital", x: -136.0, y: Exterior.street, z: -182.0, yaw: 180.0 },
  { name: "school-south", kind: "school", x: -190.0, y: Exterior.street, z: -182.0, yaw: 180.0 },
  { name: "hotel-west", kind: "hotel", x: -194.0, y: Exterior.street, z: -28.0, yaw: 0.0 },
  { name: "pier-south", kind: "pier", x: 20.0, y: Exterior.street, z: -194.0, yaw: 90.0 },
  { name: "cargo-west", kind: "cargo", x: -186.0, y: Exterior.street, z: 88.0, yaw: 0.0 },
]
// `rows` with their kinds, raised by `lift`; one of no known kind is left out.
let placedOf = (kinds: List<(string, Kit.Kind)>, lift: float, rows): List<Kit.Placed> => rows |> List.concatMap((s) =>
  kinds |> List.filter((e) => let (name, _) = e in name == s.kind) |> List.map((e) =>
    let (_, kind) = e in { kind: kind, at: { name: s.name, x: s.x, y: s.y + lift, z: s.z, yaw: s.yaw } }))
let town = placedOf(kinds, 0.0, townSites)
// Lifted as island.fun lifts the terrain.
let island = placedOf(kinds, Island.lift, IslandLayout.sites)
// The small buildings (outbuildings.fun), only there.
let scattered = placedOf(Outbuildings.kinds, Island.lift, IslandLayout.outbuildings)
// The two staircases (staircases.fun), out in the wild.
let staircases = placedOf(Staircases.kinds, Island.lift, IslandLayout.staircases)
// The spring and the cave; and the boulders, too many for `J` (geology.fun).
let formations = placedOf(Geology.kinds, Island.lift, IslandLayout.formations)
let boulders = placedOf(Geology.piles, Island.lift, IslandLayout.boulders)
// The church (church.fun).
let churches = placedOf(Church.kinds, Island.lift, IslandLayout.churches)
// The shed that goes on (longShed.fun).
let longShed: Kit.Placed = { kind: LongShed.kind, at: { IslandLayout.longShed with y: IslandLayout.longShed.y + Island.lift } }
let onIsland = List.flatten([island, scattered, staircases, formations, churches, [longShed]])
let lone = List.flatten([[longShed], churches, boulders, formations, staircases, scattered])
// Those to draw, light and bump into from (x, z): the sites, and of the rest those within `seen`.
let seen = 300.0
let nearTo = (x: float, z: float): List<Kit.Placed> => List.append(lone |> List.filter((s) => Math.hypot(s.at.x - x, s.at.z - z) < seen), island)
