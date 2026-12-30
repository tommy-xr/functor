type Shape = | Circle(r: float) | Point
let f = (s: Shape) => match s with | Circle(r) => r
