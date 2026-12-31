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
/// Shrinks to fewer values, then simpler ones: all in step, so equal values
/// stay equal, then one by one (up to 64 values).
let list = (maxLength: float, item: t<'value>): t<List<'value>> =>
  let most = Math.max(0.0, Math.floor(maxLength)) in
  match item with
  | Sampled(itemEdges, itemSample, itemShrink) =>
    let single = if most >= 1.0 then List.map((edge) => [edge], itemEdges) else [] in
    let full =
      if most < 2.0 then []
      else List.take(1.0, itemEdges) |> List.map((edge) => List.map((_) => edge, List.range(most))) in
    let sample = (seed) =>
      let (length, next) = Random.range(0.0, most + 1.0, seed) in
      let drawn =
        List.range(Math.min(Math.floor(length), most))
        |> List.tryMapAccum((seed, _) =>
          let (value, next) = itemSample(seed) in
          Result.Ok((next, value)), next) in
      match drawn with
      | Result.Ok(state) => (let (next, items) = state in (items, next))
      | Result.Error(_) => ([], next) in
    let shrink = (items) =>
      let length = List.length(items) in
      // Without each run of all, a half, a quarter, ... down to one value; a
      // long list stops at a 32nd, leaving cases for its values.
      let fewer =
        List.range(Math.min(6.0, Math.ceil(Math.log(length + 1.0) / Math.log(2.0))))
        |> List.map((n) => Math.floor(length / Math.pow(2.0, n)))
        |> List.filter((size) => size >= 1.0)
        |> List.concatMap((size) =>
          List.range(Math.ceil(length / size))
          |> List.map((n) =>
            List.take(n * size, items) |> List.append(List.drop((n + 1.0) * size, items)))) in
      let simpler = List.map(itemShrink, items) in
      let choices = List.map(List.length, simpler) |> List.maximum |> Option.defaultValue(0.0) in
      let inStep =
        List.range(choices)
        |> List.map((n) =>
          List.zip(simpler, items)
          |> List.map((pair) =>
            let (value, less) = pair in
            List.nth(n, less) |> Option.defaultValue(value))) in
      // One value is in step already; and each candidate copies the list, so
      // not for a long one.
      let alone =
        if length < 2.0 || length > 64.0 then []
        else
          List.indexedMap((at, less) => List.map((value) => List.set(at, value, items), less), simpler)
          |> List.flatten in
      List.flatten([fewer, inStep, alone]) in
    Sampled(List.flatten([[[]], single, full]), sample, shrink)

/// Default for `x: float`. Try zero, both signs of one and the bounds before sampling.
let number = (): t<float> =>
  match float(-100.0, 100.0) with
  | Sampled(_, sample, shrink) => Sampled([0.0, -1.0, 1.0, -100.0, 100.0], sample, shrink)

/// Default for `x: string`. Up to 12 characters, shrinking by removing characters.
let string = (): t<string> =>
  let alphabet = Text.chars("abXYZ09 !é界") in
  let char = Sampled(["a", " ", "é"],
    (seed) =>
      let (index, next) = Random.range(0.0, List.length(alphabet), seed) in
      (List.nth(Math.floor(index), alphabet) |> Option.defaultValue("a"), next),
    (_) => []) in
  match list(12.0, char) with
  | Sampled(edges, sample, shrink) =>
    let join = (chars) => Text.join("", chars) in
    Sampled(List.map(join, edges),
      (seed) => let (chars, next) = sample(seed) in (join(chars), next),
      (s) => List.map(join, shrink(Text.chars(s))))

/// Try absence, then each present edge. Shrink to absence before shrinking the payload.
let option = (item: t<'value>): t<Option.t<'value>> =>
  match item with
  | Sampled(edges, sample, shrink) =>
    let choices = (items) => List.cons(Option.None, List.map(Option.Some, items)) in
    Sampled(choices(edges),
      (seed) =>
        let (coin, next) = Random.step(seed) in
        if coin < 0.5 then (Option.None, next)
        else let (value, rest) = sample(next) in (Option.Some(value), rest),
      (value) => match value with
        | Option.None => []
        | Option.Some(x) => choices(shrink(x)))

/// Draw two values in sequence. Vary each edge against the other side's first edge.
let pair = (a: t<'a>, b: t<'b>): t<('a, 'b)> =>
  match a with
  | Sampled(xs, drawA, shrinkA) =>
    match b with
    | Sampled(ys, drawB, shrinkB) =>
      let left = List.concatMap((y) => List.map((x) => (x, y), xs), List.take(1.0, ys)) in
      let right = List.concatMap((x) => List.map((y) => (x, y), List.drop(1.0, ys)), List.take(1.0, xs)) in
      let edges = left |> List.append(right) in
      Sampled(edges,
        (seed) =>
          let (x, next) = drawA(seed) in
          let (y, last) = drawB(next) in
          ((x, y), last),
        (value) =>
          let (x, y) = value in
          List.append(List.map((v) => (v, y), shrinkA(x)), List.map((v) => (x, v), shrinkB(y))))

/// Always return one value. Useful for a constructor without fields.
let constant = (value: 'a): t<'a> => Sampled([value], (seed) => (value, seed), (_) => [])

/// Convert one constructor's payload. Unpacking a different constructor returns None.
let branch = (source: t<'a>, pack: ('a) => 'b, unpack: ('b) => Option.t<'a>): t<'b> =>
  match source with
  | Sampled(edges, draw, shrink) =>
    Sampled(List.map(pack, edges),
      (seed) => let (value, next) = draw(seed) in (pack(value), next),
      (value) => Option.toList(unpack(value)) |> List.concatMap(shrink) |> List.map(pack))

/// Convert generated values through a reversible mapping, preserving shrinking.
let convert = (source: t<'a>, pack: ('a) => 'b, unpack: ('b) => 'a): t<'b> =>
  branch(source, pack, (value) => Option.Some(unpack(value)))

/// Draw uniformly from disjoint alternatives. Each shrinker must ignore
/// values of the other alternatives.
let alternatives = (first: t<'a>, others: List<t<'a>>): t<'a> =>
  let sources = List.cons(first, others) in
  let edges = List.concatMap((g) => match g with | Sampled(xs, _, _) => xs, sources) in
  Sampled(edges,
    (seed) =>
      let (i, next) = Random.range(0.0, List.length(sources), seed) in
      match List.nth(Math.floor(i), sources) |> Option.defaultValue(first) with
      | Sampled(_, draw, _) => draw(next),
    (value) => List.concatMap((g) => match g with | Sampled(_, _, shrink) => shrink(value), sources))

/// Draw from disjoint alternatives and shrink toward the first edge before
/// simplifying the payload. The first edge itself is terminal.
let oneOf = (first: t<'a>, others: List<t<'a>>): t<'a> =>
  match alternatives(first, others) with
  | Sampled(edges, draw, shrink) =>
    Sampled(edges, draw, (value) =>
      let simple = List.take(1.0, edges) in
      if List.any((x) => x == value, simple) then [] else simple |> List.append(shrink(value)))

/// Direct recursive variants, from base values at level 1 through level 10.
/// Grow one deterministic path per level. Sample siblings independently, biasing
/// wide constructors toward leaves so the expected tree stays small.
let recursive = (width: float, base: t<'a>, grow: (t<'a>, t<'a>) => t<'a>): t<'a> =>
  match base with
  | Sampled(roots, leaf, _) =>
    let step = (state, level) =>
      let (previous, frontier) = state in
      match previous with
      | Sampled(edges, draw, shrink) =>
        let sibling = (seed) =>
          let (coin, next) = Random.step(seed) in
          if coin * (width - 1.0) <= 1.0 then draw(next) else leaf(next) in
        let branch = grow(Sampled(frontier, draw, shrink), Sampled(List.take(1.0, roots), sibling, shrink)) in
        match branch with
        | Sampled(added, _, _) =>
          match oneOf(base, [branch]) with
          | Sampled(_, sample, reduce) =>
            // Exercise all payload edges once. Later levels extend one path
            // so nested recursive payloads add edges instead of multiplying them.
            let next = List.take(1.0, added) in
            let more = if level == 0.0 then added else next in
            (Sampled(edges |> List.append(more), sample, reduce), next) in
    let (generator, _) = List.fold(step, (base, List.take(1.0, roots)), List.range(9.0)) in
    generator
