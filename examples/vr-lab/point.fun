// Plain-data vectors (`Input.point3`), so the body state stays inspectable
// and replayable beside its `Quat` orientations.

let v3 = (x: float, y: float, z: float): Input.point3 => { x: x, y: y, z: z }
let add = (a: Input.point3, b: Input.point3): Input.point3 => v3(a.x + b.x, a.y + b.y, a.z + b.z)
let sub = (a: Input.point3, b: Input.point3): Input.point3 => v3(a.x - b.x, a.y - b.y, a.z - b.z)
let scale = (k: float, a: Input.point3): Input.point3 => v3(a.x * k, a.y * k, a.z * k)
let lerp = (a: Input.point3, b: Input.point3, t: float): Input.point3 => add(a, scale(t, sub(b, a)))
let dot = (a: Input.point3, b: Input.point3): float => a.x * b.x + a.y * b.y + a.z * b.z
let length = (a: Input.point3): float => Math.sqrt(dot(a, a))
let toVec3 = (a: Input.point3) => Vec3.make(a.x, a.y, a.z)

let cross = (a: Input.point3, b: Input.point3): Input.point3 =>
  v3(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
