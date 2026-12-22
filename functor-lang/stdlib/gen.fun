//! Generators for property tests: `expect forall (x in Gen.float(0.0, 1.0)) => …`.
//!
//! A generator is a few EDGE cases, tried first, plus a seeded sampler for the
//! rest — so a range's bounds are always checked, however few samples run. A
//! plain `List` is also a `forall` source and ranges over every element; reach
//! for `Gen` when a domain is too large to enumerate. Runs are deterministic: a
//! red `forall` fails the same way every time, and its case is then shrunk to
//! the simplest one that still fails.

/// A generator of `'value`s: its edge cases, a seeded sampler, and `shrink`,
/// the values of this generator simpler than a given one, simplest first
/// (`(x) => []` for none). `forall` takes the first that still fails, and
/// repeats from it.
type t<'value> =
  | Sampled(
      edges: List<'value>,
      sample: (Random.Seed) => ('value, Random.Seed),
      shrink: ('value) => List<'value>)

/// Numbers from `target` up to but not including `x`, simplest first, for a
/// generator's `shrink`: `target`, then `x` cut to each of `scales` (steps
/// per unit, coarsest first: `[1.0, 10.0]` is whole numbers, then tenths),
/// then ever smaller moves toward `target`.
let towards = (target: float, scales: List<float>, x: float): List<float> =>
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

/// Any float between `a` and `b` (either order), bounds included. Edges: both
/// bounds, and `0.0` when it lies strictly between them. Shrinks toward `0.0`,
/// or the bound nearest it, and to at most three decimals where it can.
let float = (a: float, b: float): t<float> =>
  let lo = Math.min(a, b) in
  let hi = Math.max(a, b) in
  Sampled(
    if lo < 0.0 && hi > 0.0 then [lo, hi, 0.0] else [lo, hi],
    (seed) => Random.range(lo, hi, seed),
    (x) => towards(Math.max(lo, Math.min(hi, 0.0)), [1.0, 10.0, 100.0, 1000.0], x))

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
