open Shapes

let r = (s: Shape) =>
  match s with
  | Shape.Circle(r) => r
