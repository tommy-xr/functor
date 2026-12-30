type Px = | Px(value: float)
let addPx = (a: Px, b: Px): Px => a
unit px = Px
unit px (+) = addPx
let add = (a, b) => a + b
