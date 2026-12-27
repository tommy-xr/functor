// `requires` / `ensures`: a function's contract, before its `=>`.
type Account = { balance: float }

let withdraw = (acct: Account, amt: float): Account
  requires amt >= 0.0
  requires amt <= acct.balance
  ensures result.balance >= 0.0
  => { acct with balance: acct.balance - amt }

module Lists {
  // A lambda in a clause sits in brackets, so this `=>` is the body's.
  let mean = (xs: List<float>): float
    requires List.length(xs) > 0.0 && (xs |> List.all((x) => x >= 0.0))
    ensures (result >= 0.0)
    => List.fold((a, b) => a + b, 0.0, xs) / List.length(xs)
}

// The words are ordinary names everywhere else.
let requires = (ensures) => ensures
let result = requires(2.0)

let main = () => (withdraw({ balance: 20.0 }, 5.0), Lists.mean([1.0, 2.0]), result)
