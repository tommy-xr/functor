type P = { x: float }
let make = (x: float): P => { x: x }
let add = (a: P, b: P): P => a
unit p = make
unit p (+) = add
