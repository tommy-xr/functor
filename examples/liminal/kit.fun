// What everything here is built of: boxes, plain, textured or glowing, each
// finish one instanced draw; and the footprints you can't walk through.

let v = Vec3.make
let c = Color.rgb
let grey = (k: float): Color.t => c(k, k * 0.98, k * 1.04)
let sides = [-1.0, 1.0]

// A box about its middle, turned `roll` radians about z.
type Box = { x: float, y: float, z: float, w: float, h: float, d: float, roll: float }
// One standing on `y`.
let box = (x: float, y: float, z: float, w: float, h: float, d: float): Box =>
  { x: x, y: y + h / 2.0, z: z, w: w, h: h, d: d, roll: 0.0 }
let instance = (b: Box): Instance.t =>
  Instance.at(v(b.x, b.y, b.z)) |> Instance.scaleXYZ(b.w, b.h, b.d) |> Instance.rotateZ(Angle.radians(b.roll))
let painted = (tint: Color.t, bs: List<Box>): Scene.t => Scene.cube() |> Scene.lit(tint) |> Scene.instanced(bs |> List.map(instance))
let glowing = (tint: Color.t, bs: List<Box>): Scene.t => Scene.cube() |> Scene.emissive(tint) |> Scene.instanced(bs |> List.map(instance))

// A texture, repeating every `tile` metres of the world. The images are near
// white: the tint gives the colour.
type Finish = { texture: Asset.Texture, tile: float }
let clad = (f: Finish, tint: Color.t, bs: List<Box>): Scene.t =>
  Scene.cube() |> Scene.litWorldTexture(f.texture, f.tile) |> Scene.instanced(bs |> List.map((b) => instance(b) |> Instance.tint(tint)))
let boards = { texture: Asset.texture("boards.png"), tile: 1.2 }
let grass = { texture: Asset.texture("grass.png"), tile: 3.0 }
let roofing = { texture: Asset.texture("roof.png"), tile: 2.0 }
let block = { texture: Asset.texture("block.png"), tile: 1.6 }
let concrete = { texture: Asset.texture("concrete.png"), tile: 4.0 }
let steel = { texture: Asset.texture("steel.png"), tile: 3.0 }
let paper = { texture: Asset.texture("paper.png"), tile: 1.25 }
let carpet = { texture: Asset.texture("carpet.png"), tile: 2.5 }
let tiles = { texture: Asset.texture("tile.png"), tile: 1.6 }

// The fourth shed's balls. Drawn a little small: one at rest would show through
// the ceiling of the room below.
let ball = 0.24
let balls = (at: List<Vec3.t>): Scene.t => Scene.sphere() |> Scene.lit(Color.rgb(0.95, 0.22, 0.06)) |> Scene.instanced(at |> List.map((p) => Instance.at(p) |> Instance.scale(0.98 * ball)))

// Every doorway: in the plane z = 0 of its own space, on the floor.
let door = { half: 0.45, h: 2.0 }
let thick = 0.08
// The wall about it, `half` either way and `h` high.
let front = (half: float, h: float): List<Box> =>
  [box(0.0, door.h, thick / 2.0, 2.0 * door.half, h - door.h, thick), ..sides |> List.map((s) => box(s * (half + door.half) / 2.0, 0.0, thick / 2.0, half - door.half, h, thick))]
// Four walls inside a floor `half` either way, from z = 0 to `depth`, `h`
// high, open at the doorway.
let walls = (half: float, depth: float, h: float): List<Box> => List.append(front(half, h),
  [box(0.0, 0.0, depth + thick / 2.0, 2.0 * (half + thick), h, thick), ..sides |> List.map((s) => box(s * (half + thick / 2.0), 0.0, depth / 2.0, thick, h, depth))])

// A footprint you can't walk into.
type Solid = { x0: float, x1: float, z0: float, z1: float }
let under = (b: Box): Solid => { x0: b.x - b.w / 2.0, x1: b.x + b.w / 2.0, z0: b.z - b.d / 2.0, z1: b.z + b.d / 2.0 }
let shifted = (x: float, z: float, s: Solid): Solid => { x0: s.x0 + x, x1: s.x1 + x, z0: s.z0 + z, z1: s.z1 + z }
// Those of `walls`, a metre thick.
let enclosing = (half: float, depth: float): List<Solid> => List.append(
  [{ x0: -half - 1.0, x1: half + 1.0, z0: depth, z1: depth + 1.0 }],
  sides |> List.concatMap((s) => [
    under(box(s * (half + 1.0 + door.half) / 2.0, 0.0, -0.5, half + 1.0 - door.half, 1.0, 1.0)),
    under(box(s * (half + 0.5), 0.0, depth / 2.0, 1.0, 1.0, depth))]))
