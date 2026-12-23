// Where a site stands: parks.fun's and gasStation.fun's placements. Each `p`
// is a record with its `name`, its middle at (x, y, z), and `yaw`, degrees
// about y (as `Scene.rotateY`); `size` is its plot, { w, d }.

// A local point of `p` in the world, and back.
let toWorld = (p, at: Vec3.t): Vec3.t =>
  let (x, z) = Block.turn(p.yaw, Vec3.x(at), Vec3.z(at)) in Vec3.make(x + p.x, Vec3.y(at) + p.y, z + p.z)
let toLocal = (p, at: Vec3.t): Vec3.t =>
  let (x, z) = Block.turn(0.0 - p.yaw, Vec3.x(at) - p.x, Vec3.z(at) - p.z) in Vec3.make(x, Vec3.y(at) - p.y, z)
let placed = (p, s: Scene.t): Scene.t =>
  s |> Scene.rotateY(Angle.degrees(p.yaw)) |> Scene.translate(Vec3.make(p.x, p.y, p.z))
// How far (x, z) is from `p`'s plot (0 on it).
let away = (p, size, x: float, z: float): float =>
  let at = toLocal(p, Vec3.make(x, 0.0, z)) in
  Block.fromFootprint(Layout.rect(0.0 - size.w / 2.0, 0.0 - size.d / 2.0, size.w / 2.0, size.d / 2.0), at)
// A view from (x, z) in `p`'s space, as the world's (x, z, yaw, pitch).
let viewIn = (p, x: float, z: float, yaw: float, pitch: float): (float, float, float, float) =>
  let w = toWorld(p, Vec3.make(x, 0.0, z)) in (Vec3.x(w), Vec3.z(w), yaw + p.yaw * Math.pi / 180.0, pitch)

// Each solid box (parks.fun's `Turned`), a fixed body under the site's tags.
let bodiesOf = (p, solid): List<Physics.body> =>
  solid |> List.indexedMap((k, t) =>
    Physics.fixed(Physics.tag($"{p.name}/{k}"), Physics.box(t.w, t.h, t.d))
      |> Physics.rotateX(Angle.radians(t.tilt)) |> Physics.rotateY(Angle.radians(t.yaw))
      |> Physics.rotateY(Angle.degrees(p.yaw)) |> Physics.at(toWorld(p, Vec3.make(t.x, t.y, t.z))))
// Sites within this of the player are solid.
let solidReach = 20.0
