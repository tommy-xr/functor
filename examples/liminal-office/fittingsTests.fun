// The fittings' checks (fittings.fun).

let v = Vec3.make
let near = (a: float, b: float): bool => Math.abs(a - b) < 0.001
let every = (p: Fittings.Parts): List<Parks.Turned> => List.flatten([p.pale, p.metal, p.dark, p.red, p.round, p.can])
// Each kind is on its wall: none of it behind the face, and all of it near.
let kinds: List<Fittings.Parts> = [Fittings.outlet(0.0, 0.4), Fittings.boxed(0.0, 0.4, 3.0), Fittings.switch(0.0, 1.2), Fittings.buttons(0.0, 1.3, 3.0), Fittings.panel(0.0, 0.9, 3.0), Fittings.grille(0.0, 2.0, 0.9, 0.4),
  Fittings.extinguisher(0.0), Fittings.alarm(0.0), Fittings.thermostat(0.0), Fittings.soap(0.0), Fittings.bedhead(0.0, 1.4), Fittings.downpipe(0.0, 3.0)]
expect kinds |> List.all((p) => every(p) |> List.all((b) => (b.tilt != 0.0 || b.yaw != 0.0 || b.z - b.d / 2.0 > -0.001) && b.z > 0.0 && b.z < 0.25 && b.y > 0.0 && b.y < 3.05))
// Set on a wall that faces east at x = 5, what's along it runs south, and it stands out east.
expect every(Fittings.on({ x: 5.0, z: 1.0, yaw: Math.pi / 2.0 }, [Fittings.outlet(2.0, 0.4)])) |> List.all((b) => b.x > 5.0 && b.x < 5.02 && Math.abs(b.z + 1.0) < 0.05)
// Conduit has an elbow at each turn but its ends.
let bent = Fittings.conduit([(0.0, 1.0), (0.0, 2.0), (1.0, 2.0)])
expect (bent.metal |> List.any((b) => near(b.x, 0.0) && near(b.y, 2.0) && near(b.w, 0.044))) && not (bent.metal |> List.any((b) => near(b.y, 1.0) && near(b.w, 0.044)))
// A main's straps are on it, whichever way it runs.
expect Fittings.sprinklers(3.0, v(0.0, 2.8, 5.0), v(9.0, 2.8, 5.0)).metal |> List.all((b) => near(b.z, 5.0) && b.x > 0.0 && b.x < 9.0)
// Prints come to the wall, up it, and over: as many as there are paces.
let paces = (long: float): float => Math.floor(long / Fittings.pace)
expect List.length(Fittings.climb({ x: 0.0, z: 0.0, yaw: 0.0 }, 0.0, 0.0, 2.0, 3.0, 4.0)) == paces(2.0) + paces(3.0) + paces(4.0)
// In the hotel they're further along each time, and on the last floor nearly at the stairs.
let over = (k: float): float => Hotel.corridor.x0 + 0.1 + Hotel.printsTo(k)
expect (Rounds.pairs(Hotel.fourths) |> List.all((e) => let (a, b) = e in over(b) > over(a) + 3.0)) && over(4.0) > 6.0 && over(4.0) < Hotel.well.x0

// What's flat on a building's walls is on a wall: something solid is right behind
// each plate and grille. (A plate's shape, at any size, is 74 by 120; 0.012 thick a grille's back.)
let from = (at: float, middle: float, long: float): float => Math.max(0.0, Math.abs(at - middle) - long / 2.0)
let backed = (solids: List<Parks.Turned>, m: float, b: Parks.Turned): bool => solids |> List.any((s) => s.yaw == 0.0 && s.tilt == 0.0 && from(b.x, s.x, s.w) < m && from(b.y, s.y, s.h) < m && from(b.z, s.z, s.d) < m)
let plates = (p: Fittings.Parts): List<Parks.Turned> => p.pale |> List.filter((b) => near(b.h / b.w, 0.12 / 0.074))
let grilles = (p: Fittings.Parts): List<Parks.Turned> => p.dark |> List.filter((b) => near(b.d, 0.012) && b.h > 0.25)
let fitted: List<(Fittings.Parts, List<Parks.Turned>)> = [(Warehouse.fittings, Warehouse.solids), (Hospital.fittings, Hospital.solids), (School.fittings, School.solids), (Hotel.fittings, List.append(Hotel.solids, Hotel.linings)),
  (Airport.fittings, List.append(Airport.solids, Airport.lining)), (Poolrooms.fittings, List.append(Poolrooms.solids, Poolrooms.liner)), (Motel.fittings, Motel.solids),
  (FoodStore.fittings, List.append(FoodStore.solids, FoodStore.lining)), (PlayPlace.fittings, PlayPlace.solids), (DoorWorks.fittings, DoorWorks.solids), (PowerPlant.fittings, List.append(PowerPlant.solids, PowerPlant.lining)), (DataCenter.fittings, List.append(DataCenter.solids, DataCenter.lining))]
expect fitted |> List.all((e) => let (p, solids) = e in List.length(plates(p)) > 3.0 && (plates(p) |> List.all((b) => backed(solids, 0.07, b))) && (grilles(p) |> List.all((b) => backed(solids, 0.02, b))))
// And none is in a door: the hotel's, and down the hospital's hallway, or in its window.
expect plates(Hotel.fourth) |> List.all((b) => Hotel.doors |> List.all((e) => let (s, x) = e in s * b.z < 0.0 || Math.abs(b.x - x) > 0.62))
let along = Hospital.fittings.pale |> List.filter((b) => Math.abs(Math.abs(b.x) - Hospital.hallway.x) < 0.12 && b.y < 2.2 && b.z > Hospital.hallway.z0)
expect List.length(along) > 6.0 && (along |> List.all((b) => List.append([(1.0, Hospital.nurseryDoor), (-1.0, Hospital.wardDoor)], Hospital.shut) |> List.all((e) => let (s, z) = e in s * b.x < 0.0 || Math.abs(b.z - z) > 0.62)))
// The theatre's stand clear of its tiles, whose face is 3 cm in from the wall.
expect plates(Hospital.fittings) |> List.filter((b) => b.z > Hospital.theatre.z0 && b.z < Hospital.theatre.z1) |> List.all((b) => Math.abs(b.x) < Hospital.theatre.x - 0.03)
// In the mall, plates are on its walls and off its shopfronts and doors.
let mallPlates = MallFittings.held |> List.concatMap((e) => let (cell, p) = e in plates(p) |> List.map((b) => (cell, b)))
let clearOf = (cell: float, b: Parks.Turned): bool =>
  let r = MallInterior.inner(cell) in
  let side = if Math.abs(b.z - r.z0) < 0.07 then Option.Some(Layout.South) else if Math.abs(b.z - r.z1) < 0.07 then Option.Some(Layout.North) else Option.None in
  match side with
  | Option.None => false
  | Option.Some(s) => (MallInterior.fronts |> List.all((f) => f.cell != cell || f.side != s || Math.abs(f.at - b.x) > MallInterior.frontWidth / 2.0 + 0.05)) && (MallInterior.doorsOn(cell, s) |> List.all((d) => Math.abs(d.at - b.x) > d.width / 2.0 + 0.05))
expect List.length(mallPlates) == 20.0 && (mallPlates |> List.all((e) => let (cell, b) = e in clearOf(cell, b)))
// The food court's prints end over the empty seat at the kept table.
expect Math.abs(MallFittings.line(MallLayout.westHall, Layout.West) + Fittings.pace * (List.length(MallFittings.prints) - 0.5) - Shoppers.kept.x - 0.72) < 0.22
