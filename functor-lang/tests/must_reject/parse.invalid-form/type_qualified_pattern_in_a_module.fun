module Shapes {
  type Shape = | Circle(radius: float)
  let r = (s: Shape) =>
    match s with
    | Shape.Circle(r) => r
}
