type A = | InA
type B = | InB
let f = (a: A) => match a with | InB => 1.0 | _ => 0.0
