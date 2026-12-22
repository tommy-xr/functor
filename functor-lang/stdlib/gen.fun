//! Generators for property tests: `expect forall (x in Gen.float(0.0, 1.0)) => …`.
//!
//! A generator is a few EDGE cases, tried first, plus a seeded sampler for the
//! rest — so a range's bounds are always checked, however few samples run. A
//! plain `List` is also a `forall` source and ranges over every element; reach
//! for `Gen` when a domain is too large to enumerate. Runs are deterministic: a
//! red `forall` fails the same way every time, and its case is then shrunk to
//! a simpler one that still fails.

/// A generator of `'value`s: its edge cases, a seeded sampler, and `shrink`,
/// values of this generator simpler than a given one, best first (`(x) => []`
/// for none). `forall` takes the first that still fails, and repeats from it.
type t<'value> =
  | Sampled(
      edges: List<'value>,
      sample: (Random.Seed) => ('value, Random.Seed),
      shrink: ('value) => List<'value>)

/// Numbers from `target` up to but not including `x`, for a generator's
/// `shrink`: `target`, then `x` cut to each of `scales` (steps per unit,
/// coarsest first: `[1.0, 10.0]` is whole numbers, then tenths), then ever
/// smaller moves toward `target`. So fewer decimals win over nearer.
let towards = (target: float, scales: List<float>, x: float): List<float> =>
  if x == target then [] else
  let cut = (scale: float, v: float): float =>
    if Math.round(v * scale) / scale == v then v
    else if x > target then Math.floor(v * scale) / scale
    else Math.ceil(v * scale) / scale in
  let finest = List.last(scales) |> Option.defaultValue(1.0) in
  let scale = scales |> List.find((s) => cut(s, x) == x) |> Option.defaultValue(finest) in
  let gap = x - target in
  // Halvings until one is under a step; the last then cuts to one step away.
  let halvings = Math.ceil(Math.log(Math.abs(gap) * scale + 1.0) / Math.log(2.0)) + 1.0 in
  let moves =
    List.range(Math.min(halvings, 64.0))
    |> List.map((n) => cut(scale, x - gap / Math.pow(2.0, n + 1.0))) in
  List.flatten([[target], List.map((s) => cut(s, x), scales), moves])
  |> List.filter((v) => if x > target then v >= target && v < x else v <= target && v > x)
  |> List.fold((seen, v) => if List.any((s) => s == v, seen) then seen else List.cons(v, seen), [])
  |> List.reverse

/// Any float between `a` and `b` (either order), bounds included. Edges: both
/// bounds, and `0.0` when it lies strictly between them. Shrinks toward `0.0`,
/// or the bound nearest it, and to few decimals.
let float = (a: float, b: float): t<float> =>
  let lo = Math.min(a, b) in
  let hi = Math.max(a, b) in
  // Thousandths, or as fine a share of a range narrower than 1.
  let zeros = if hi - lo > 1e-12 then Math.max(0.0, 0.0 - Math.floor(Math.log10(hi - lo))) else 12.0 in
  let scales = List.map((n) => Math.pow(10.0, zeros + n), List.range(4.0)) in
  Sampled(
    if lo < 0.0 && hi > 0.0 then [lo, hi, 0.0] else [lo, hi],
    (seed) => Random.range(lo, hi, seed),
    (x) => towards(Math.clamp(lo, hi, 0.0), scales, x))

/// Any whole number between `a` and `b` (either order; bounds rounded
/// inward, so the range must contain one). Edges: both bounds, and `0.0`
/// when it lies strictly between them. Shrinks toward `0.0`, or the bound
/// nearest it.
let int = (a: float, b: float): t<float> =>
  let low = Math.ceil(Math.min(a, b)) in
  let high = Math.floor(Math.max(a, b)) in
  Sampled(
    if low < 0.0 && high > 0.0 then [low, high, 0.0] else [low, high],
    (seed) =>
      let (v, next) = Random.range(low, high + 1.0, seed) in
      (Math.min(Math.floor(v), high), next),
    (n) => towards(Math.max(low, Math.min(high, 0.0)), [1.0], n))

/// `false` and `true` — both are edges, so every run tries each. Shrinks to
/// `false`.
let bool : t<bool> =
  Sampled(
    [false, true],
    (seed) =>
      let (v, next) = Random.step(seed) in
      (v < 0.5, next),
    (b) => if b then [false] else [])

/// Lists of up to `maxLength` values drawn from `item`. Edges: the empty
/// list, each of `item`'s edges alone, and its first edge `maxLength` times.
/// Shrinks to fewer values, then to simpler ones; equal values also shrink
/// together, so a list that must repeat one still can.
let list = (maxLength: float, item: t<'value>): t<List<'value>> =>
  let most = Math.max(0.0, Math.floor(maxLength)) in
  match item with
  | Sampled(itemEdges, itemSample, itemShrink) =>
    let full =
      List.concatMap((edge) => [List.map((_) => edge, List.range(most))], List.take(1.0, itemEdges)) in
    let edges =
      List.flatten([[[]], List.map((edge) => [edge], itemEdges), full])
      |> List.filter((items) => List.length(items) <= most) in
    let sample = (seed) =>
      let (length, next) = Random.range(0.0, most + 1.0, seed) in
      List.fold(
        (state, _) =>
          let (items, seed) = state in
          let (value, next) = itemSample(seed) in
          (List.cons(value, items), next),
        ([], next),
        List.range(Math.min(Math.floor(length), most))) in
    let shrink = (items) =>
      let length = List.length(items) in
      // Without each run of all, then half, a quarter, ... down to one value.
      let fewer =
        List.range(Math.ceil(Math.log(length + 1.0) / Math.log(2.0)))
        |> List.map((n) => Math.floor(length / Math.pow(2.0, n)))
        |> List.filter((size) => size >= 1.0)
        |> List.concatMap((size) =>
          List.range(Math.ceil(length / size))
          |> List.map((n) => List.append(List.take(n * size, items), List.drop((n + 1.0) * size, items)))) in
      let simpler =
        List.indexedMap((at, value) => (at, value), items)
        |> List.concatMap((entry) =>
          let (at, value) = entry in
          let repeats = List.length(List.filter((other) => other == value, items)) > 1.0 in
          itemShrink(value)
          |> List.concatMap((less) =>
            let alone = List.set(at, less, items) in
            if repeats
            then [List.map((other) => if other == value then less else other, items), alone]
            else [alone])) in
      List.append(fewer, simpler) in
    Sampled(edges, sample, shrink)
