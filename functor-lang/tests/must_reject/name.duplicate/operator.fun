type Px = | Px(v: float)
let add = (a: Px, b: Px): Px => a
unit px = Px
unit pt = Px
unit px (+) = add
unit pt (+) = add
