//! Generators for property tests: `expect forall (x in Gen.float(0.0, 1.0)) => …`.
//!
//! A generator is a few EDGE cases, tried first, plus a seeded sampler for the
//! rest — so a range's bounds are always checked, however few samples run. A
//! plain `List` is also a `forall` source and ranges over every element; reach
//! for `Gen` when a domain is too large to enumerate. Runs are deterministic: a
//! red `forall` fails the same way every time.

/// A generator of `'value`s: its edge cases, then a seeded sampler.
type t<'value> =
  | Sampled(edges: List<'value>, sample: (Random.Seed) => ('value, Random.Seed))

/// Any float between `a` and `b` (either order), bounds included. Edges: both
/// bounds, and `0.0` when it lies strictly between them.
let float = (a: float, b: float): t<float> =>
  let lo = Math.min(a, b) in
  let hi = Math.max(a, b) in
  Sampled(
    if lo < 0.0 && hi > 0.0 then [lo, hi, 0.0] else [lo, hi],
    (seed) => Random.range(lo, hi, seed))

/// Any whole number between `a` and `b` (either order; bounds rounded
/// inward, so the range must contain one). Edges: both bounds, and `0.0`
/// when it lies strictly between them.
let int = (a: float, b: float): t<float> =>
  let low = Math.ceil(Math.min(a, b)) in
  let high = Math.floor(Math.max(a, b)) in
  Sampled(
    if low < 0.0 && high > 0.0 then [low, high, 0.0] else [low, high],
    (seed) =>
      let (v, next) = Random.range(low, high + 1.0, seed) in
      (Math.min(Math.floor(v), high), next))

/// `false` and `true` — both are edges, so every run tries each.
let bool : t<bool> =
  Sampled([false, true], (seed) =>
    let (v, next) = Random.step(seed) in
    (v < 0.5, next))
