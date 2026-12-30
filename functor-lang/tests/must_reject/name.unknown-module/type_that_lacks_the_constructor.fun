type Shape = | Circle
type Color = | Red

let r = (s: Color) =>
  match s with
  | Shape.Red => 1.0
