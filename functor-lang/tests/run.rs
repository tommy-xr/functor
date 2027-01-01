//! B3 verification (docs/functor-lang.md): run/trace goldens per example plus
//! interpreter-semantics and runtime-error assertions.

use functor_lang::value::Value;
use functor_lang::{RunOutcome, Tracing};
use std::fs;
use std::path::Path;

/// Parse + lower + run `src`, panicking with a rendered position on failure.
fn run_src(src: &str, tracing: Tracing) -> functor_lang::RunRecord {
    let program = functor_lang::parse(src).expect("source should parse");
    let module = functor_lang::lower(program).expect("source should lower");
    match functor_lang::run(&module, tracing) {
        Ok(record) => record,
        Err(failure) => {
            let (line, col) = functor_lang::line_col(src, failure.error.span.start);
            panic!("{line}:{col}: error: {}", failure.error.message);
        }
    }
}

/// Run `src` expecting a runtime failure.
fn run_failure(src: &str, tracing: Tracing) -> functor_lang::RunFailure {
    let program = functor_lang::parse(src).expect("source should parse");
    let module = functor_lang::lower(program).expect("source should lower");
    match functor_lang::run(&module, tracing) {
        Err(failure) => failure,
        Ok(_) => panic!("source should fail at runtime"),
    }
}

/// Run `src` expecting a runtime error; returns (message, line, col).
fn run_err(src: &str) -> (String, usize, usize) {
    let failure = run_failure(src, Tracing::Off);
    let (line, col) = functor_lang::line_col(src, failure.error.span.start);
    (failure.error.message, line, col)
}

/// `main`'s printed result for `src`.
fn main_result(src: &str) -> String {
    match run_src(src, Tracing::Off).outcome {
        RunOutcome::Main(value) => value.to_string(),
        RunOutcome::Bindings(_) => panic!("expected a main result"),
    }
}

// ------------------------------------------------------------- immutable Map

#[test]
fn map_core_operations_are_immutable_and_subject_last() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  let original = Map.empty() |> Map.insert("b", 2.0) |> Map.insert("a", 1.0) in
  let changed = original |> Map.insert("b", 20.0) |> Map.remove("a") in
  (Map.get("b", original), Map.member("a", original),
   Map.get("b", changed), Map.member("a", changed))
"#
        ),
        "(Option.Some(2), true, Option.Some(20), false)"
    );
}

#[test]
fn map_iteration_and_display_are_in_canonical_key_order() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([("z", 3.0), ("a", 1.0), ("m", 2.0)])
"#
        ),
        r#"Map.fromList([("a", 1), ("m", 2), ("z", 3)])"#
    );
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([("z", 3.0), ("a", 1.0), ("m", 2.0)]) |> Map.values
"#
        ),
        "[1, 2, 3]"
    );
    // String order is Unicode scalar-value lexicographic, never locale
    // collation: decomposed `e + acute` sorts by its leading `e`, before z,
    // while precomposed `é` sorts after z.
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([("é", 3.0), ("z", 2.0), ("é", 1.0)]) |> Map.values
"#
        ),
        "[1, 2, 3]"
    );
}

#[test]
fn map_from_list_is_last_write_wins_and_to_list_is_canonical() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([(2.0, "old"), (1.0, "one"), (2.0, "new")])
  |> Map.toList
"#
        ),
        r#"[(1, "one"), (2, "new")]"#
    );
}

#[test]
fn map_key_order_is_explicit_even_through_a_gradual_seam() {
    // `run` does not typecheck first, so this deliberately exercises the
    // runtime order used when an `unknown` host payload mixes supported key
    // kinds: bool < finite float < string.
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([("a", 3.0), (1.0, 2.0), (true, 1.0), (false, 0.0)])
  |> Map.toList
"#
        ),
        r#"[(false, 0), (true, 1), (1, 2), ("a", 3)]"#
    );
}

#[test]
fn map_normalizes_signed_zero_as_one_key() {
    assert_eq!(
        main_result(
            r#"
let main = () => Map.fromList([(0.0 - 0.0, "first"), (-0.0, "last")])
"#
        ),
        r#"Map.fromList([(0, "last")])"#
    );
}

#[test]
fn maps_compare_structurally_independent_of_insertion_order() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  Map.fromList([("b", [2.0]), ("a", [1.0])])
  == (Map.empty() |> Map.insert("a", [1.0]) |> Map.insert("b", [2.0]))
"#
        ),
        "true"
    );
}

#[test]
fn map_rejects_non_finite_and_non_scalar_keys() {
    for (src, needle) in [
        (
            "let main = () => Map.empty() |> Map.insert(0.0 / 0.0, 1.0)",
            "NaN/Infinity cannot be map keys",
        ),
        (
            "let main = () => Map.empty() |> Map.insert([1.0], 1.0)",
            "keys must be bools, finite floats, or strings",
        ),
    ] {
        let (message, _, _) = run_err(src);
        assert!(message.contains(needle), "unexpected message: {message}");
    }
}

#[test]
fn map_from_list_rejects_malformed_entries() {
    let (message, _, _) = run_err("let main = () => Map.fromList([[\"a\", 1.0]])");
    assert!(
        message.contains("expects (key, value) tuples; entry 0 is a list"),
        "unexpected message: {message}"
    );
}

#[test]
fn string_interpolation_renders_values_and_literal_braces() {
    assert_eq!(
        main_result(
            r#"
type Status = | Ready
let main = () =>
  let point = { x: 2.0, y: 3.0 } in
  $"name: {"Ada"}; score: {1.0 + 2.0}; active: {true}; point: {point}; status: {Ready}; {{ok}}"
"#
        ),
        r#""name: Ada; score: 3; active: true; point: { x: 2, y: 3 }; status: Ready; {ok}""#
    );
}

#[test]
fn string_interpolation_supports_nested_strings_and_structural_braces() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  let n = 4.0 in
  $"outer {$"inner {n}"} / {{ {({ value: n }).value} }}"
"#
        ),
        r#""outer inner 4 / { 4 }""#
    );
}

#[test]
fn string_interpolation_evaluates_holes_left_to_right() {
    assert_eq!(
        main_result(
            r#"
let main = () =>
  let mut n = 0.0 in
  $"{n := n + 1.0; n}{n := n + 1.0; n}"
"#
        ),
        r#""12""#
    );
}

/// The `functor-lang run` / `functor-lang trace` output for `examples/{name}.fun`, compared
/// against the committed `{name}.run` / `{name}.trace` golden.
/// Regenerate with `UPDATE_GOLDENS=1 cargo test -p functor-lang`.
fn check_golden(name: &str, extension: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let src = fs::read_to_string(dir.join(format!("{name}.fun"))).unwrap();
    let golden_path = dir.join(format!("{name}.{extension}"));
    let tracing = if extension == "trace" {
        Tracing::On
    } else {
        Tracing::Off
    };
    let record = run_src(&src, tracing);
    let actual = if extension == "trace" {
        functor_lang::render_trace(&record.trace)
    } else {
        match record.outcome {
            RunOutcome::Main(value) => format!("{value}\n"),
            RunOutcome::Bindings(bindings) => bindings
                .into_iter()
                .map(|(name, value)| format!("{name} = {value}\n"))
                .collect(),
        }
    };
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        fs::write(&golden_path, &actual).unwrap();
        return;
    }
    let expected = fs::read_to_string(&golden_path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — generate with UPDATE_GOLDENS=1 cargo test -p functor-lang",
            golden_path.display()
        )
    });
    assert_eq!(
        actual, expected,
        "output for {name}.fun diverged from {name}.{extension} — if intended, \
         regenerate with UPDATE_GOLDENS=1 cargo test -p functor-lang"
    );
}

#[test]
fn golden_run_pure_pipeline() {
    check_golden("pure_pipeline", "run");
}

#[test]
fn golden_run_records() {
    check_golden("records", "run");
}

#[test]
fn golden_run_functions() {
    check_golden("functions", "run");
}

#[test]
fn golden_run_shapes() {
    check_golden("shapes", "run");
}

#[test]
fn golden_run_tuples() {
    check_golden("tuples", "run");
}

#[test]
fn golden_run_lists() {
    check_golden("lists", "run");
}

#[test]
fn golden_run_strings() {
    check_golden("strings", "run");
}

#[test]
fn golden_run_inline_modules() {
    check_golden("inline_modules", "run");
}

#[test]
fn golden_run_contracts() {
    check_golden("contracts", "run");
}

// One trace golden pins the full enter/exit format; the other examples'
// traces exercise no additional formatting.
#[test]
fn golden_trace_pure_pipeline() {
    check_golden("pure_pipeline", "trace");
}

#[test]
fn closures_capture_their_environment() {
    // `adder(3)` captures `n = 3`; the returned closure sees it later.
    let result = main_result(
        "let adder = (n) => (x) => x + n\n\
         let main = () => adder(3.0)(4.0)",
    );
    assert_eq!(result, "7");
}

#[test]
fn globals_are_late_bound_in_function_bodies() {
    // `first` calls `second`, defined after it — resolved at call time.
    let result = main_result(
        "let first = (x) => second(x) * 2.0\n\
         let second = (x) => x + 1.0\n\
         let main = () => first(5.0)",
    );
    assert_eq!(result, "12");
}

#[test]
fn error_top_level_forward_value_reference() {
    // Top-level values evaluate eagerly in file order; demanding a later
    // global at the top level (not inside a lambda) fails.
    let (message, line, col) = run_err("let a = b + 1.0\nlet b = 2.0");
    assert_eq!(message, "global `b` used before its definition");
    assert_eq!((line, col), (1, 9));
}

// Currying: under-application yields a partial rather than a runtime arity
// error (the accepted quality regression of the currying migration).
#[test]
fn under_application_yields_a_partial() {
    assert_eq!(
        main_result(
            "let f = (a, b) => a + b\n\
             let main = () => f(1.0)"
        ),
        "<partial 1 more>"
    );
}

#[test]
fn error_calling_a_non_function() {
    let (message, line, col) = run_err("let x = 3.0\nlet main = () => x(1.0)");
    assert_eq!(message, "cannot call a number");
    assert_eq!((line, col), (2, 18));
}

#[test]
fn error_unknown_external_with_span() {
    // A typo'd member of a BUILTIN namespace is a plain user error — it
    // must not read like a host external that isn't available here (the
    // expect gutter's `unrunnable` classification rests on the distinction).
    let (message, line, col) = run_err("let main = () => List.frobnicate(1.0)");
    assert_eq!(message, "`List` has no builtin `frobnicate`");
    assert_eq!((line, col), (1, 18));
    // A namespace the builtin registry does NOT own stays an unknown
    // external (under a host it could be host-provided).
    let (message, _, _) = run_err("let main = () => Scene.cube()");
    assert_eq!(message, "unknown external `Scene.cube`");
}

#[test]
fn error_missing_record_field() {
    let (message, _, _) = run_err("let main = () => { x: 1.0 }.y");
    assert_eq!(message, "record has no field `y`");
}

#[test]
fn equality_is_structural_but_not_for_functions() {
    assert_eq!(
        main_result("let main = () => { x: 1.0, y: [2.0] } == { y: [2.0], x: 1.0 }"),
        "true"
    );
    assert_eq!(main_result("let main = () => 1.0 == \"1\""), "false");
    let (message, _, _) = run_err(
        "let f = (x) => x\n\
         let main = () => f == f",
    );
    assert_eq!(message, "functions cannot be compared with `==`");
}

#[test]
fn text_split_join_round_trip() {
    // split then join with the same separator is identity on the wire.
    assert_eq!(
        main_result("let main = () => Text.join(\",\", Text.split(\",\", \"a,b,c\"))"),
        "\"a,b,c\""
    );
    // splitting an empty string yields one empty field (like F#'s String.Split).
    assert_eq!(
        main_result("let main = () => Text.split(\"|\", \"\")"),
        "[\"\"]"
    );
    // multi-char separator (the reason sep is a String, not a char).
    assert_eq!(
        main_result("let main = () => Text.split(\"::\", \"a::b::c\")"),
        "[\"a\", \"b\", \"c\"]"
    );
}

#[test]
fn text_split_rejects_empty_separator() {
    let (message, _, _) = run_err("let main = () => Text.split(\"\", \"abc\")");
    assert_eq!(message, "Text.split needs a non-empty separator");
}

#[test]
fn text_parse_float_defaults_to_zero_on_garbage() {
    // Mirrors the F# ports' `trim().parse().unwrap_or(0)`.
    assert_eq!(main_result("let main = () => Text.parseFloat(\"  -12  \")"), "-12");
    assert_eq!(main_result("let main = () => Text.parseFloat(\"bogus\")"), "0");
    // "nan"/"inf" parse as f64 but are non-finite garbage — degrade to 0 too,
    // so a corrupt field never injects NaN/inf into the model.
    assert_eq!(main_result("let main = () => Text.parseFloat(\"nan\")"), "0");
    assert_eq!(main_result("let main = () => Text.parseFloat(\"inf\")"), "0");
    assert_eq!(main_result("let main = () => Text.parseFloat(\"-inf\")"), "0");
}

#[test]
fn text_join_rejects_non_strings() {
    let (message, _, _) = run_err("let main = () => Text.join(\",\", [1.0])");
    assert_eq!(message, "Text.join expects strings, got a number");
}

#[test]
fn list_grid_tabulates_a_2d_grid() {
    // f(row, col) over a 2x3 grid, both 0-based (the procedural-heightmap form).
    assert_eq!(
        main_result("let main = () => List.grid((r, c) => r * 10.0 + c, 2.0, 3.0)"),
        "[[0, 1, 2], [10, 11, 12]]"
    );
    // A zero dimension yields an empty structure (no closure calls).
    assert_eq!(
        main_result("let main = () => List.grid((r, c) => r, 0.0, 3.0)"),
        "[]"
    );
}

#[test]
fn list_grid_rejects_non_integer_or_negative_dims() {
    for src in [
        "let main = () => List.grid((r, c) => r, 2.5, 3.0)",
        "let main = () => List.grid((r, c) => r, -1.0, 3.0)",
    ] {
        let (message, _, _) = run_err(src);
        assert!(
            message.contains("whole, non-negative counts"),
            "got: {message}"
        );
    }
}

#[test]
fn error_infinite_recursion_is_a_clean_error() {
    let (message, _, _) = run_err(
        "let spin = (n) => spin(n + 1.0)\n\
         let main = () => spin(0.0)",
    );
    // The improved cap error names the numeric cap and points at the
    // iterative builtins (List.fold), which don't consume evaluation depth.
    assert!(
        message.contains("256") && message.contains("List.fold"),
        "got: {message}"
    );
}

/// `src` loaded with the stdlib (`Result`, `Option`) and run: `main`'s
/// result, or the runtime error's message.
fn run_with_stdlib(src: &str) -> Result<String, String> {
    let project = functor_lang::project::load_single_source("main", src)
        .unwrap_or_else(|e| panic!("source should load: {}", e.message));
    match functor_lang::run(&project.module, Tracing::Off) {
        Ok(record) => match record.outcome {
            RunOutcome::Main(value) => Ok(value.to_string()),
            RunOutcome::Bindings(_) => panic!("expected a main result"),
        },
        Err(failure) => Err(failure.error.message),
    }
}

/// Unbounded recursion that re-enters through a builtin's callback (or a
/// curried call) stops at the depth cap, like plain recursion. Runs on the
/// default 2 MiB test stack: a path whose native frames outgrow the depth it
/// is charged overflows it and aborts the test binary.
#[test]
fn recursion_through_callbacks_is_a_clean_error() {
    let one = "let main = () => down(0.0)";
    let two = "let main = () => down(0.0, 0.0)";
    for (via, def, main) in [
        ("List.map", "let down = (n) => List.map((x) => down(x + 1.0), [n])", one),
        ("List.fold", "let down = (n) => List.fold((a, x) => a + down(x + 1.0), 0.0, [n])", one),
        ("List.filter", "let down = (n) => List.filter((x) => down(x + 1.0) == [], [n])", one),
        ("List.sortBy", "let down = (n) => List.sortBy((x) => down(x + 1.0), [n])", one),
        (
            "List.tryMapAccum",
            "let down = (n) => List.tryMapAccum((s, x) => Result.Ok((s, down(x + 1.0))), 0.0, [n])",
            one,
        ),
        ("Loop.until", "let down = (n) => Loop.until((s) => s > 0.0, (s) => down(n + 1.0), 0.0)", one),
        (
            "Map.fold",
            "let down = (n) => Map.fold((a, k, v) => a + down(v + 1.0), 0.0, Map.fromList([(0.0, n)]))",
            one,
        ),
        ("Map.groupBy", "let down = (n) => Map.size(Map.groupBy((x) => down(x + 1.0), [n]))", one),
        ("a partial", "let down = (k, n) => 1.0 + down(k)(n + 1.0)", two),
        ("over-application", "let down = (n) => (m) => 1.0 + down(n + 1.0, m)", two),
    ] {
        let message = run_with_stdlib(&format!("{def}\n{main}"))
            .expect_err(&format!("recursion through {via} should hit the cap"));
        assert!(message.contains("depth cap"), "{via}: {message}");
    }
}

/// Legitimate recursive data walked through callbacks fits the cap: a JSON
/// shaped decoder (five fields a level, children via `List.tryMapAccum`)
/// reads a tree ten levels deep.
#[test]
fn recursive_decoder_reads_a_deep_tree() {
    let src = r#"
type json = | JNumber(value: float) | JArray(items: List<json>) | JObject(fields: Map<string, json>)
type decoder<'a> = { read: (json) => Result.t<'a, string> }
let number: decoder<float> =
  { read: (j) => match j with | JNumber(n) => Result.Ok(n) | _ => Result.Error("number") }
let lazy = (make: () => decoder<'a>): decoder<'a> => { read: (j) => let d = make() in d.read(j) }
let map5 = (f, a: decoder<'a>, b: decoder<'b>, c: decoder<'c>, d: decoder<'d>, e: decoder<'e>) =>
  { read: (j) =>
      match a.read(j) with
      | Result.Error(err) => Result.Error(err)
      | Result.Ok(x) => match b.read(j) with
      | Result.Error(err) => Result.Error(err)
      | Result.Ok(y) => match c.read(j) with
      | Result.Error(err) => Result.Error(err)
      | Result.Ok(z) => match d.read(j) with
      | Result.Error(err) => Result.Error(err)
      | Result.Ok(w) => match e.read(j) with
      | Result.Error(err) => Result.Error(err)
      | Result.Ok(v) => Result.Ok(f(x, y, z, w, v)) }
let field = (name: string, d: decoder<'a>): decoder<'a> =>
  { read: (j) =>
      match j with
      | JObject(fields) =>
        (match Map.get(name, fields) with
         | Option.Some(inner) => d.read(inner)
         | Option.None => Result.Error("missing"))
        |> Result.mapError((e) => Text.join(".", [name, e]))
      | _ => Result.Error("object") }
let list = (d: decoder<'a>): decoder<List<'a>> =>
  { read: (j) =>
      match j with
      | JArray(items) =>
        items
          |> List.tryMapAccum((i, item) =>
            match d.read(item) with
            | Result.Ok(a) => Result.Ok((i + 1.0, a))
            | Result.Error(e) => Result.Error(e), 0.0)
          |> Result.map((done) => match done with | (count, values) => values)
      | _ => Result.Error("array") }
type tree = { a: float, b: float, c: float, d: float, kids: List<tree> }
let tree = map5((a, b, c, d, kids): tree => { a: a, b: b, c: c, d: d, kids: kids },
  field("a", number), field("b", number), field("c", number), field("d", number),
  field("kids", list(lazy(() => tree))))
let depth = (t: tree): float =>
  1.0 + (t.kids |> List.map(depth) |> List.fold((most, d) => Math.max(most, d), 0.0))
let node = (kids: List<json>): json =>
  JObject(Map.fromList([("a", JNumber(1.0)), ("b", JNumber(2.0)), ("c", JNumber(3.0)),
    ("d", JNumber(4.0)), ("kids", JArray(kids))]))
let main = () =>
  List.range(9.0) |> List.fold((inner, i) => node([inner]), node([]))
    |> tree.read |> Result.map(depth)
"#;
    assert_eq!(run_with_stdlib(src), Ok("Result.Ok(10)".to_string()));
}

// The parser builds left-assoc chains iteratively and eval walks the lhs
// spine iteratively, so flat straight-line arithmetic never hits the depth
// cap regardless of length.
#[test]
fn long_flat_expression_chains_evaluate() {
    let terms = vec!["1.0"; 500].join(" + ");
    assert_eq!(main_result(&format!("let main = {terms}")), "500");
}

#[test]
fn maximum_of_empty_list_is_none() {
    // `List.maximum` is PARTIAL like `nth`/`head`/`last`/`find`: absence is
    // `Option.None`, not a runtime error.
    assert_eq!(main_result("let main = () => List.maximum([])"), "Option.None");
    assert_eq!(
        main_result("let main = () => List.maximum([1.0, 3.0, 2.0])"),
        "Option.Some(3)"
    );
}

#[test]
fn division_follows_ieee() {
    assert_eq!(main_result("let main = () => 1.0 / 0.0"), "inf");
}

#[test]
fn builtins_evaluate() {
    assert_eq!(main_result("let main = () => Math.clamp01(1.5)"), "1");
    // List-first, so fold composes with |> like map/filter.
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.fold((acc, x) => acc + x, 0.0)"),
        "6"
    );
}

#[test]
fn list_length_isempty_reverse() {
    assert_eq!(main_result("let main = () => List.length([7.0, 8.0, 9.0])"), "3");
    assert_eq!(main_result("let main = () => List.length([])"), "0");
    assert_eq!(main_result("let main = () => List.isEmpty([])"), "true");
    assert_eq!(main_result("let main = () => List.isEmpty([1.0])"), "false");
    assert_eq!(
        main_result("let main = () => List.reverse([1.0, 2.0, 3.0])"),
        "[3, 2, 1]"
    );
    assert_eq!(main_result("let main = () => List.reverse([])"), "[]");
}

// ── the stdlib gap the game jam found (List / Math / Text) ───────────────
//
// Each group asserts the happy path, the EDGE case (empty list, out of
// range, no match), and — for every multi-argument addition — the
// thread-last PIPELINE form, which is the one games actually write.

/// The partial accessors, and the absence value they answer with. Displayed
/// as `Option.Some(x)` / `Option.None`, matchable, never a sentinel.
#[test]
fn list_partial_accessors_return_option() {
    // nth: in range, out of range, negative, and the pipeline form.
    assert_eq!(
        main_result("let main = () => List.nth(1.0, [10.0, 20.0, 30.0])"),
        "Option.Some(20)"
    );
    assert_eq!(
        main_result("let main = () => [10.0, 20.0, 30.0] |> List.nth(0.0)"),
        "Option.Some(10)"
    );
    assert_eq!(
        main_result("let main = () => List.nth(3.0, [10.0, 20.0, 30.0])"),
        "Option.None"
    );
    assert_eq!(
        main_result("let main = () => List.nth(-1.0, [10.0])"),
        "Option.None"
    );
    assert_eq!(main_result("let main = () => List.nth(0.0, [])"), "Option.None");
    // A fractional index is a CALLER BUG, not an absence — it errors rather
    // than quietly reading as "not found".
    // Fractional AND non-finite indices are rejected — the latter matters
    // because `inf as usize` saturates rather than erroring in Rust, so
    // without the guard it would silently read as an out-of-range None.
    for src in [
        "let main = () => List.nth(0.5, [1.0])",
        "let main = () => List.nth(1.0 / 0.0, [1.0])",
        "let main = () => List.nth(0.0 / 0.0, [1.0])",
    ] {
        let (message, _, _) = run_err(src);
        assert!(
            message.contains("whole, finite index"),
            "unexpected for {src}: {message}"
        );
    }

    // head / last, including on the empty list.
    assert_eq!(
        main_result("let main = () => List.head([10.0, 20.0])"),
        "Option.Some(10)"
    );
    assert_eq!(
        main_result("let main = () => List.last([10.0, 20.0])"),
        "Option.Some(20)"
    );
    assert_eq!(main_result("let main = () => List.head([])"), "Option.None");
    assert_eq!(main_result("let main = () => List.last([])"), "Option.None");

    // find: first match wins, no match is None, empty is None.
    assert_eq!(
        main_result("let main = () => [1.0, 5.0, 9.0] |> List.find((v) => v > 3.0)"),
        "Option.Some(5)"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.find((v) => v > 90.0)"),
        "Option.None"
    );
    assert_eq!(
        main_result("let main = () => [] |> List.find((v) => true)"),
        "Option.None"
    );
    let (message, _, _) = run_err("let main = () => List.find((v) => 1.0, [1.0])");
    assert!(message.contains("must return a bool"), "unexpected: {message}");
}

/// `List.minimum` mirrors `List.maximum`: PARTIAL accessors, Option-shaped —
/// the empty list is `Option.None` for both.
#[test]
fn list_minimum_returns_option() {
    assert_eq!(
        main_result("let main = () => List.minimum([3.0, 1.0, 2.0])"),
        "Option.Some(1)"
    );
    assert_eq!(
        main_result("let main = () => [3.0, 1.0, 2.0] |> List.minimum"),
        "Option.Some(1)"
    );
    assert_eq!(
        main_result("let main = () => List.minimum([-5.0, 0.0])"),
        "Option.Some(-5)"
    );
    assert_eq!(main_result("let main = () => List.minimum([])"), "Option.None");
    // Same element-type discipline as `List.maximum`.
    let (message, _, _) = run_err("let main = () => List.minimum([\"a\"])");
    assert!(message.contains("expects numbers"), "unexpected: {message}");
    // The two siblings agree on the empty list too — both are `Option.None`
    // (`maximum_of_empty_list_is_none` pins the rest of `List.maximum`).
    assert_eq!(main_result("let main = () => List.maximum([])"), "Option.None");
}

/// `indexedMap` — the builtin that retires the O(n²) hand-rolled indexing.
#[test]
fn list_indexed_map_passes_the_index_first() {
    assert_eq!(
        main_result("let main = () => List.indexedMap((i, v) => i * 100.0 + v, [7.0, 8.0])"),
        "[7, 108]"
    );
    // Subject-LAST.
    assert_eq!(
        main_result("let main = () => [7.0, 8.0] |> List.indexedMap((i, v) => i)"),
        "[0, 1]"
    );
    assert_eq!(
        main_result("let main = () => [] |> List.indexedMap((i, v) => i)"),
        "[]"
    );
    // It agrees with `List.map` when the index is ignored.
    assert_eq!(
        main_result(
            "let xs = [3.0, 4.0]
let main = () =>
  List.indexedMap((i, v) => v * 2.0, xs) == List.map((v) => v * 2.0, xs)"
        ),
        "true"
    );
}

/// `sortBy` is ascending, STABLE, and calls its key once per element.
#[test]
fn list_sort_by_is_ascending_and_stable() {
    assert_eq!(
        main_result("let main = () => [3.0, 1.0, 2.0] |> List.sortBy((v) => v)"),
        "[1, 2, 3]"
    );
    // Descending is the negated key.
    assert_eq!(
        main_result("let main = () => [3.0, 1.0, 2.0] |> List.sortBy((v) => 0.0 - v)"),
        "[3, 2, 1]"
    );
    assert_eq!(main_result("let main = () => [] |> List.sortBy((v) => v)"), "[]");
    assert_eq!(
        main_result("let main = () => [1.0] |> List.sortBy((v) => v)"),
        "[1]"
    );
    // STABILITY: every element shares one key, so a stable sort must return
    // the list untouched. (An unstable sort is free to permute it.)
    assert_eq!(
        main_result("let main = () => [3.0, 1.0, 2.0, 5.0, 4.0] |> List.sortBy((v) => 0.0)"),
        "[3, 1, 2, 5, 4]"
    );
    // Ties keep their input order relative to each other: sorting pairs by
    // the first slot leaves the second slots in their original sequence.
    assert_eq!(
        main_result(
            "let main = () =>
  [(1.0, \"a\"), (0.0, \"b\"), (1.0, \"c\"), (0.0, \"d\")]
    |> List.sortBy((p) => match p with | (k, _) => k)
    |> List.map((p) => match p with | (_, tag) => tag)
    |> Text.join(\"\")"
        ),
        "\"bdac\""
    );
    // The key is evaluated EXACTLY ONCE PER ELEMENT — not once per
    // comparison — so an interpreted key never costs O(n log n) calls. Each
    // key call is a traced `List.sortBy[i]` entry, so the trace counts them.
    // (8 elements: 8 key calls, where per-comparison evaluation would be
    // ~17 and rising with n.)
    let record = run_src(
        "let main = () => [4.0, 3.0, 8.0, 1.0, 7.0, 2.0, 6.0, 5.0] |> List.sortBy((v) => v)",
        Tracing::On,
    );
    let key_calls = functor_lang::eval::render_trace(&record.trace)
        .lines()
        .filter(|line| line.contains("List.sortBy["))
        .count();
    assert_eq!(key_calls, 8, "the key must run once per element, ran {key_calls}");
    // A NaN key does not corrupt the sort: NaN sorts LAST and every real
    // element keeps its correct position. This assertion is deliberately
    // written to be platform-independent — an earlier version expected
    // `[1, 2, 3]` from the first three elements, which held on aarch64
    // (`0.0 / 0.0` is `+NaN`) but not on x86 (`-NaN`), because the old
    // `total_cmp` comparator ordered by the NaN's SIGN BIT. The sort itself
    // is now sign-independent (see `eval::sort_key_cmp`); the sign-agnostic
    // unit tests live in `eval::sort_key_tests`.
    //
    // Both NaN spellings must land in the same place, whatever sign the host
    // CPU gives them. `-(0.0 / 0.0)` is the load-bearing one: unary minus
    // flips the sign BIT (subtraction does not), so on any given machine the
    // two spellings have OPPOSITE signs — which means this loop reproduces
    // the Linux CI failure locally on macOS too, instead of only on the
    // architecture that happens to expose it.
    for nan in ["0.0 / 0.0", "-(0.0 / 0.0)"] {
        assert_eq!(
            main_result(&format!(
                "let main = () => [3.0, {nan}, 1.0, 2.0] |> List.sortBy((v) => v) \
                 |> List.take(3.0)"
            )),
            "[1, 2, 3]",
            "the three real keys must sort ascending ahead of the NaN ({nan})"
        );
        // …and the NaN is genuinely at the end, not merely absent.
        assert_eq!(
            main_result(&format!(
                "let main = () => [3.0, {nan}, 1.0, 2.0] |> List.sortBy((v) => v) \
                 |> List.drop(3.0) |> List.all((v) => v != v)"
            )),
            "true",
            "the NaN key must sort last ({nan})"
        );
    }
    let (message, _, _) = run_err("let main = () => [1.0] |> List.sortBy((v) => \"s\")");
    assert!(message.contains("must return a number"), "unexpected: {message}");
}

/// `zip` pairs the PIPED list first and stops at the shorter one.
#[test]
fn list_zip_truncates_and_keeps_the_subject_first() {
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.zip([\"a\", \"b\"])"),
        "[(1, \"a\"), (2, \"b\")]"
    );
    // Truncates to the shorter side, from either direction.
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.zip([\"a\"])"),
        "[(1, \"a\")]"
    );
    assert_eq!(
        main_result("let main = () => [1.0] |> List.zip([\"a\", \"b\", \"c\"])"),
        "[(1, \"a\")]"
    );
    assert_eq!(main_result("let main = () => [] |> List.zip([\"a\"])"), "[]");
    assert_eq!(main_result("let main = () => [1.0] |> List.zip([])"), "[]");
}

/// `take` / `drop` saturate instead of erroring at the edges.
#[test]
fn list_take_and_drop_saturate() {
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.take(2.0)"),
        "[1, 2]"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.drop(2.0)"),
        "[3]"
    );
    // More than the list holds, and fewer than zero.
    assert_eq!(
        main_result("let main = () => [1.0] |> List.take(99.0)"),
        "[1]"
    );
    assert_eq!(main_result("let main = () => [1.0] |> List.drop(99.0)"), "[]");
    assert_eq!(main_result("let main = () => [1.0] |> List.take(-5.0)"), "[]");
    assert_eq!(
        main_result("let main = () => [1.0] |> List.drop(-5.0)"),
        "[1]"
    );
    assert_eq!(main_result("let main = () => [] |> List.take(3.0)"), "[]");
    // Non-finite counts must not panic or ask the allocator for a saturated
    // length: NaN folds to 0 (IEEE `maximumNumber`) and ±inf is bounded by
    // the list length.
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.take(0.0 / 0.0)"),
        "[]"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.drop(0.0 / 0.0)"),
        "[1, 2]"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.take(1.0 / 0.0)"),
        "[1, 2]"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.drop(1.0 / 0.0)"),
        "[]"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.take(0.0 - 1.0 / 0.0)"),
        "[]"
    );
    // take(n) ++ drop(n) reconstructs the list, for any n.
    assert_eq!(
        main_result(
            "let xs = [1.0, 2.0, 3.0, 4.0]
let split = (n: float): bool =>
  (xs |> List.take(n) |> List.append(xs |> List.drop(n))) == xs
let main = () => List.all(split, [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 9.0])"
        ),
        "true"
    );
}

/// `sum` is total — an empty list is 0, so there is no Option here.
#[test]
fn list_sum_is_total() {
    assert_eq!(main_result("let main = () => List.sum([1.0, 2.0, 3.5])"), "6.5");
    assert_eq!(main_result("let main = () => List.sum([])"), "0");
    assert_eq!(main_result("let main = () => [-1.0, 1.0] |> List.sum"), "0");
    let (message, _, _) = run_err("let main = () => List.sum([\"s\"])");
    assert!(message.contains("expects numbers"), "unexpected: {message}");
}

/// `concatMap` is map-then-flatten in one pass.
#[test]
fn list_concat_map_flattens_one_level() {
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.concatMap((v) => [v, v * 10.0])"),
        "[1, 10, 2, 20]"
    );
    // A callback returning `[]` drops the element (the filter shape).
    assert_eq!(
        main_result(
            "let main = () => [1.0, 2.0, 3.0] |> List.concatMap((v) => if v > 1.0 then [v] else [])"
        ),
        "[2, 3]"
    );
    assert_eq!(
        main_result("let main = () => [] |> List.concatMap((v) => [v])"),
        "[]"
    );
    // It equals map-then-flatten, which is the workaround it replaces.
    assert_eq!(
        main_result(
            "let xs = [1.0, 2.0]
let f = (v: float): List<float> => [v, v]
let main = () => List.concatMap(f, xs) == List.flatten(List.map(f, xs))"
        ),
        "true"
    );
    let (message, _, _) = run_err("let main = () => [1.0] |> List.concatMap((v) => v)");
    assert!(message.contains("must return a list"), "unexpected: {message}");
}

/// `Math.clamp` is the general clamp `Math.clamp01` only looked like, and it
/// threads last so the pipeline reads "clamp n into low..high".
#[test]
fn math_clamp_is_general_and_threads_last() {
    assert_eq!(
        main_result("let main = () => Math.clamp(0.0, 10.0, 42.0)"),
        "10"
    );
    assert_eq!(main_result("let main = () => 42.0 |> Math.clamp(0.0, 10.0)"), "10");
    assert_eq!(main_result("let main = () => -5.0 |> Math.clamp(0.0, 10.0)"), "0");
    assert_eq!(main_result("let main = () => 5.0 |> Math.clamp(0.0, 10.0)"), "5");
    // Bounds are inclusive, and a degenerate range pins the value.
    assert_eq!(main_result("let main = () => 3.0 |> Math.clamp(3.0, 3.0)"), "3");
    // `Math.clamp01(n)` is exactly `Math.clamp(0.0, 1.0, n)`.
    assert_eq!(
        main_result(
            "let agree = (n: float): bool => Math.clamp01(n) == Math.clamp(0.0, 1.0, n)
let main = () => List.all(agree, [-2.0, -0.5, 0.0, 0.25, 1.0, 7.0])"
        ),
        "true"
    );
    // An inverted range is a caller bug, not a silent swap.
    let (message, _, _) = run_err("let main = () => Math.clamp(10.0, 0.0, 5.0)");
    assert!(message.contains("low <= high"), "unexpected: {message}");
    // A NaN BOUND would make `f64::clamp` PANIC — the `low <= high` guard is
    // false for NaN either side, so it routes to the same teaching error
    // instead of aborting the interpreter. (This is the guard's real job.)
    for src in [
        "let main = () => Math.clamp(0.0 / 0.0, 1.0, 0.5)",
        "let main = () => Math.clamp(0.0, 0.0 / 0.0, 0.5)",
    ] {
        let (message, _, _) = run_err(src);
        assert!(message.contains("low <= high"), "unexpected for {src}: {message}");
    }
    // A NaN VALUE is not an error — it clamps to NaN, as IEEE says.
    assert_eq!(
        main_result("let main = () => let n = (0.0 / 0.0) |> Math.clamp(0.0, 1.0) in n != n"),
        "true"
    );
    // Infinite bounds are a legitimate one-sided clamp.
    assert_eq!(
        main_result("let main = () => 5.0 |> Math.clamp(0.0, 1.0 / 0.0)"),
        "5"
    );
}

/// `Math.lerp(target, t, from)` is the UNCLAMPED interpolation
/// `from + (target - from) * t`, in `Vec3.lerp`'s argument order.
#[test]
fn math_lerp_is_unclamped() {
    assert_eq!(main_result("let main = () => Math.lerp(10.0, 0.5, 0.0)"), "5");
    // Both endpoints are hit EXACTLY.
    assert_eq!(main_result("let main = () => Math.lerp(8.0, 0.0, 2.0)"), "2");
    assert_eq!(main_result("let main = () => Math.lerp(8.0, 1.0, 2.0)"), "8");
    // …including the pairs where `from + (target - from) * 1.0` rounds off
    // `target` (~9% of random pairs do). An ease that runs to completion must
    // ARRIVE, so `t == 1` answers `target` itself rather than the formula.
    assert_eq!(
        main_result(
            "let main = () =>\n\
             \x20 Math.lerp(0.0 - 420.7814273366474, 1.0, 716.936918097359)\n\
             \x20   == 0.0 - 420.7814273366474"
        ),
        "true"
    );
    // Unclamped: `t` outside [0, 1] extrapolates in both directions.
    assert_eq!(main_result("let main = () => Math.lerp(10.0, 2.0, 0.0)"), "20");
    assert_eq!(main_result("let main = () => Math.lerp(10.0, -1.0, 0.0)"), "-10");
    // A descending pair interpolates just as well.
    assert_eq!(main_result("let main = () => Math.lerp(0.0, 0.25, 10.0)"), "7.5");
    // THE SUBJECT IS THE START VALUE, exactly as `pos |> Vec3.lerp(target, t)`
    // threads the start vector — the scalar and vector forms pipe alike.
    assert_eq!(
        main_result("let main = () => 2.0 |> Math.lerp(8.0, 0.5)"),
        "5"
    );
    let (message, _, _) = run_err("let main = () => Math.lerp(0.0, 1.0)(\"from\")");
    assert!(message.contains("three numbers"), "unexpected: {message}");
}

/// `Math.smoothstep` is the standard clamped Hermite ramp, and any range that
/// is not finite and ascending is a teaching error rather than a silent NaN.
#[test]
fn math_smoothstep_is_clamped_and_rejects_degenerate_edges() {
    assert_eq!(
        main_result("let main = () => Math.smoothstep(0.0, 1.0, 0.5)"),
        "0.5"
    );
    // Clamped outside the edges — flat 0 below, flat 1 above.
    assert_eq!(main_result("let main = () => Math.smoothstep(0.0, 1.0, 0.0)"), "0");
    assert_eq!(main_result("let main = () => Math.smoothstep(0.0, 1.0, 1.0)"), "1");
    assert_eq!(main_result("let main = () => Math.smoothstep(0.0, 1.0, -5.0)"), "0");
    assert_eq!(main_result("let main = () => Math.smoothstep(0.0, 1.0, 9.0)"), "1");
    // Non-unit edges rescale: 2.5 is the midpoint of [2, 3].
    assert_eq!(
        main_result("let main = () => Math.smoothstep(2.0, 3.0, 2.5)"),
        "0.5"
    );
    // The ramp is the Hermite curve, not the linear one: at a quarter of the
    // way in it is 3t² - 2t³ = 0.15625, well below 0.25.
    assert_eq!(
        main_result("let main = () => Math.smoothstep(0.0, 1.0, 0.25)"),
        "0.15625"
    );
    // Symmetric about the midpoint.
    assert_eq!(
        main_result(
            "let mirrors = (x: float): bool =>\n\
             \x20 Math.abs(Math.smoothstep(0.0, 1.0, x)\n\
             \x20   + Math.smoothstep(0.0, 1.0, 1.0 - x) - 1.0) < 0.0000001\n\
             let main = () => List.all(mirrors, [0.0, 0.1, 0.3, 0.5, 0.9, 1.0])"
        ),
        "true"
    );
    assert_eq!(
        main_result("let main = () => 0.5 |> Math.smoothstep(0.0, 1.0)"),
        "0.5"
    );
    // A zero-width or inverted range would divide by zero (NaN / ±inf), so it
    // is a teaching error — the `Math.clamp` rule. NaN edges route there too,
    // as do INFINITE and merely overflow-wide ones: those pass `edge0 < edge1`
    // yet still make the ramp answer NaN, so the guard demands a FINITE width.
    for src in [
        "let main = () => Math.smoothstep(1.0, 1.0, 1.0)",
        "let main = () => Math.smoothstep(1.0, 0.0, 0.5)",
        "let main = () => Math.smoothstep(0.0 / 0.0, 1.0, 0.5)",
        "let main = () => Math.smoothstep(0.0, 0.0 / 0.0, 0.5)",
        "let main = () => Math.smoothstep(0.0 - 1.0 / 0.0, 1.0, 0.5)",
        "let main = () => Math.smoothstep(0.0, 1.0 / 0.0, 0.5)",
        "let main = () =>\n\
         \x20 Math.smoothstep(0.0 - Math.pow(10.0, 308.0), Math.pow(10.0, 308.0), 0.0)",
    ] {
        let (message, _, _) = run_err(src);
        assert!(
            message.contains("finite range with edge0 < edge1"),
            "unexpected for {src}: {message}"
        );
    }
}

/// `Loop.until`: steps until done (zero steps when already done), pipes
/// subject-last, and walks far past the recursion cap.
#[test]
fn loop_until_steps_until_done() {
    for (src, want) in [
        ("1.0 |> Loop.until((n) => n > 100.0, (n) => n * 2.0)", "128"),
        ("Loop.until((n) => true, (n) => n + 1.0, 5.0)", "5"),
        // A queue drained one item a step: 10,000 steps, no recursion.
        (
            "({ queue: List.range(10000.0), sum: 0.0 } |> Loop.until((s) => List.isEmpty(s.queue), \
             (s) => match s.queue with | [x, ..rest] => { queue: rest, sum: s.sum + x } | [] => s)).sum",
            "49995000",
        ),
    ] {
        assert_eq!(main_result(&format!("let main = () => {src}")), want, "{src}");
    }
}

/// A non-bool `done`, a non-function, and a loop that never finishes are
/// errors naming `Loop.until`.
#[test]
fn loop_until_errors() {
    for (src, want) in [
        ("Loop.until((n) => n, (n) => n, 1.0)", "Loop.until's done must return a bool, got a number"),
        ("Loop.until(1.0, (n) => n, 1.0)", "Loop.until(done, step, init) expects two functions"),
        ("Loop.until((n) => false, (n) => n, 1.0)", "Loop.until: not done after 1000000 steps"),
    ] {
        let (message, _, _) = run_err(&format!("let main = () => {src}"));
        assert!(message.contains(want), "for {src}: {message}");
    }
}

/// `Bits.*` truth tables over the 2-bit inputs 0..3, plus the u32 edges.
#[test]
fn bits_truth_tables_and_u32_edges() {
    let table = |op: &str| {
        main_result(&format!(
            "let main = () => List.range(4.0) |> List.concatMap((a) => \
             List.range(4.0) |> List.map((b) => Bits.{op}(a, b)))"
        ))
    };
    assert_eq!(table("and"), "[0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0, 1, 2, 3]");
    assert_eq!(table("or"), "[0, 1, 2, 3, 1, 1, 3, 3, 2, 3, 2, 3, 3, 3, 3, 3]");
    assert_eq!(table("xor"), "[0, 1, 2, 3, 1, 0, 3, 2, 2, 3, 0, 1, 3, 2, 1, 0]");
    let max = "4294967295.0";
    for (src, want) in [
        (format!("Bits.and({max}, 2863311530.0)"), "2863311530"),
        (format!("Bits.or(0.0, {max})"), "4294967295"),
        (format!("Bits.xor({max}, {max})"), "0"),
        ("Bits.complement(0.0)".to_string(), "4294967295"),
        (format!("Bits.complement({max})"), "0"),
        ("Bits.complement(1.0)".to_string(), "4294967294"),
        ("Bits.popcount(0.0)".to_string(), "0"),
        (format!("Bits.popcount({max})"), "32"),
        ("Bits.popcount(2147483648.0)".to_string(), "1"),
        // Shifts: subject-last, u32 overflow drops high bits, counts >= 32 clear.
        ("1.0 |> Bits.shl(4.0)".to_string(), "16"),
        ("Bits.shl(0.0, 7.0)".to_string(), "7"),
        ("Bits.shl(31.0, 1.0)".to_string(), "2147483648"),
        (format!("Bits.shl(1.0, {max})"), "4294967294"),
        ("Bits.shl(32.0, 1.0)".to_string(), "0"),
        (format!("Bits.shl(100.0, {max})"), "0"),
        (format!("Bits.shr(31.0, {max})"), "1"),
        (format!("Bits.shr(32.0, {max})"), "0"),
        ("256.0 |> Bits.shr(8.0)".to_string(), "1"),
        // testBit / extract.
        ("Bits.testBit(0.0, 1.0)".to_string(), "true"),
        ("Bits.testBit(1.0, 1.0)".to_string(), "false"),
        (format!("Bits.testBit(31.0, {max})"), "true"),
        ("Bits.testBit(31.0, 2147483647.0)".to_string(), "false"),
        // 0x7C00 = RGB555 red all-ones.
        ("Bits.extract(10.0, 5.0, 31744.0)".to_string(), "31"),
        ("Bits.extract(5.0, 5.0, 31744.0)".to_string(), "0"),
        (format!("Bits.extract(0.0, 32.0, {max})"), "4294967295"),
        (format!("Bits.extract(31.0, 1.0, {max})"), "1"),
        (format!("Bits.extract(32.0, 0.0, {max})"), "0"),
        ("Bits.extract(4.0, 0.0, 255.0)".to_string(), "0"),
    ] {
        assert_eq!(main_result(&format!("let main = () => {src}")), want, "{src}");
    }
}

/// Non-integer, negative, non-finite, and over-32-bit operands are teaching
/// errors naming the call and range, never truncated.
#[test]
fn bits_reject_out_of_range_operands() {
    for (src, want) in [
        ("Bits.and(1.5, 1.0)", "Bits.and(a, b): `a` must be a whole number in 0..=4294967295, got 1.5"),
        ("Bits.or(1.0, -1.0)", "Bits.or(a, b): `b` must be a whole number in 0..=4294967295, got -1"),
        ("Bits.xor(4294967296.0, 0.0)", "`a` must be a whole number in 0..=4294967295, got 4294967296"),
        ("Bits.complement(0.0 / 0.0)", "Bits.complement(value): `value` must be a whole number"),
        ("Bits.popcount(1.0 / 0.0)", "Bits.popcount(value): `value` must be a whole number"),
        ("Bits.shl(-1.0, 1.0)", "Bits.shl(count, value): `count` must be a whole number >= 0, got -1"),
        ("Bits.shr(0.5, 1.0)", "Bits.shr(count, value): `count` must be a whole number >= 0, got 0.5"),
        ("Bits.shr(1.0, 0.25)", "Bits.shr(count, value): `value` must be a whole number"),
        ("Bits.testBit(32.0, 1.0)", "Bits.testBit(bit, value): `bit` must be a whole number in 0..=31, got 32"),
        ("Bits.extract(33.0, 0.0, 1.0)", "`offset` must be a whole number in 0..=32, got 33"),
        ("Bits.extract(0.0, 1.5, 1.0)", "`width` must be a whole number in 0..=32, got 1.5"),
        ("Bits.extract(30.0, 4.0, 1.0)", "Bits.extract(offset, width, value): `offset + width` must be at most 32, got 30 + 4"),
        ("Bits.and(\"a\", 1.0)", "Bits.and(a, b) expects numbers"),
    ] {
        let (message, _, _) = run_err(&format!("let main = () => {src}"));
        assert!(message.contains(want), "for {src}: {message}");
    }
}

/// `Math.round` is HALF AWAY FROM ZERO, and symmetric about it.
#[test]
fn math_round_is_half_away_from_zero() {
    assert_eq!(
        main_result("let main = () => [0.5, 1.5, 2.5, 1.4, 1.6] |> List.map(Math.round)"),
        "[1, 2, 3, 1, 2]"
    );
    // The negatives mirror exactly — NOT banker's rounding, which would send
    // 0.5 and 2.5 to 0 and 2.
    assert_eq!(
        main_result("let main = () => [-0.5, -1.5, -2.5, -1.4, -1.6] |> List.map(Math.round)"),
        "[-1, -2, -3, -1, -2]"
    );
    assert_eq!(
        main_result(
            "let mirrors = (n: float): bool => Math.round(0.0 - n) == 0.0 - Math.round(n)
let main = () => List.all(mirrors, [0.5, 1.5, 2.5, 3.7, 0.0])"
        ),
        "true"
    );
}

/// `Math.sign` answers 0 at zero (unlike Rust's `signum`).
#[test]
fn math_sign_is_zero_at_zero() {
    assert_eq!(
        main_result("let main = () => [5.0, -5.0, 0.0] |> List.map(Math.sign)"),
        "[1, -1, 0]"
    );
    // NEGATIVE zero is the case this builtin exists for: Rust's `signum`
    // calls -0.0 negative (-1.0) and +0.0 positive (1.0). Both are 0 here.
    // (`0.0 - 0.0` is +0.0, so it does NOT exercise this — the literal does.)
    assert_eq!(main_result("let main = () => Math.sign(-0.0)"), "0");
    // NaN has no sign, so it propagates rather than collapsing to 0.
    assert_eq!(
        main_result("let main = () => let n = Math.sign(0.0 / 0.0) in n != n"),
        "true"
    );
}

/// The remaining single-argument math additions.
#[test]
fn math_transcendental_additions() {
    assert_eq!(main_result("let main = () => Math.ceil(1.2)"), "2");
    assert_eq!(main_result("let main = () => Math.ceil(-1.2)"), "-1");
    assert_eq!(main_result("let main = () => Math.exp(0.0)"), "1");
    assert_eq!(main_result("let main = () => Math.log(1.0)"), "0");
    // log is the NATURAL log — the inverse of exp.
    assert_eq!(
        main_result("let main = () => Math.abs(Math.log(Math.exp(2.0)) - 2.0) < 0.0000001"),
        "true"
    );
    // tan/asin/acos/atan agree with their identities.
    assert_eq!(
        main_result("let main = () => Math.abs(Math.tan(0.0)) < 0.0000001"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => Math.abs(Math.asin(0.0)) < 0.0000001"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => Math.abs(Math.acos(1.0)) < 0.0000001"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => Math.abs(Math.atan(0.0)) < 0.0000001"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => Math.abs(Math.acos(0.0) - Math.pi / 2.0) < 0.0000001"),
        "true"
    );
    // asin/acos are NaN outside [-1, 1] rather than clamping — the
    // documented trap, whose fix is an explicit clamp first.
    assert_eq!(
        main_result("let main = () => Math.acos(1.5) == Math.acos(1.5)"),
        "false"
    );
    assert_eq!(
        main_result("let main = () => 1.5 |> Math.clamp(-1.0, 1.0) |> Math.acos"),
        "0"
    );
}

/// `Text.length` / `Text.chars` count UNICODE SCALAR VALUES, and agree.
#[test]
fn text_length_and_chars_are_scalar_values() {
    assert_eq!(main_result("let main = () => Text.length(\"abc\")"), "3");
    assert_eq!(main_result("let main = () => Text.length(\"\")"), "0");
    assert_eq!(
        main_result("let main = () => Text.chars(\"abc\")"),
        "[\"a\", \"b\", \"c\"]"
    );
    assert_eq!(main_result("let main = () => Text.chars(\"\")"), "[]");

    // MULTIBYTE: these are 2- and 3-byte UTF-8 sequences, and each counts
    // as ONE — the count is not bytes.
    assert_eq!(main_result("let main = () => Text.length(\"héllo\")"), "5");
    assert_eq!(main_result("let main = () => Text.length(\"日本語\")"), "3");
    assert_eq!(
        main_result("let main = () => Text.chars(\"日本\")"),
        "[\"日\", \"本\"]"
    );

    // …but it is scalar values, NOT grapheme clusters: an "e" followed by a
    // combining acute (U+0301) is honestly reported as 2, not 1. Documented
    // behavior, pinned here so a change is deliberate.
    // (The escape is Rust's — the `.fun` source holds the literal combining
    // character, since Functor Lang has no `\u{…}` escape.)
    assert_eq!(
        main_result(&format!(
            "let main = () => Text.length(\"e\u{301}\")"
        )),
        "2"
    );

    // The two agree BY CONSTRUCTION, for every string.
    assert_eq!(
        main_result(
            "let agree = (s: string): bool => Text.length(s) == List.length(Text.chars(s))
let main = () => List.all(agree, [\"\", \"a\", \"héllo\", \"日本語\", \"  x  \"])"
        ),
        "true"
    );
    // Round-trip: chars then rejoin is the identity.
    assert_eq!(
        main_result("let main = () => \"héllo\" |> Text.chars |> Text.join(\"\")"),
        "\"héllo\""
    );
}

/// The remaining Text additions, all subject-last where multi-argument.
#[test]
fn text_case_contains_replace_trim() {
    assert_eq!(
        main_result("let main = () => \"aBc\" |> Text.toUpper"),
        "\"ABC\""
    );
    assert_eq!(
        main_result("let main = () => \"aBc\" |> Text.toLower"),
        "\"abc\""
    );
    // Case mapping is Unicode-aware, and MAY change the length ("ß" -> "SS").
    assert_eq!(
        main_result("let main = () => \"straße\" |> Text.toUpper"),
        "\"STRASSE\""
    );
    assert_eq!(
        main_result("let main = () => \"ÉCOLE\" |> Text.toLower"),
        "\"école\""
    );

    // contains — subject-LAST, so the pipeline asks "does s contain x?".
    assert_eq!(
        main_result("let main = () => \"hello\" |> Text.contains(\"ell\")"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => \"hello\" |> Text.contains(\"xyz\")"),
        "false"
    );
    // The needle order is not accidentally swapped: "hello" is NOT inside "ell".
    assert_eq!(
        main_result("let main = () => Text.contains(\"hello\", \"ell\")"),
        "false"
    );
    assert_eq!(
        main_result("let main = () => \"\" |> Text.contains(\"\")"),
        "true"
    );

    // replace — every occurrence, subject last.
    assert_eq!(
        main_result("let main = () => \"a-b-a\" |> Text.replace(\"a\", \"z\")"),
        "\"z-b-z\""
    );
    assert_eq!(
        main_result("let main = () => \"aaa\" |> Text.replace(\"aa\", \"b\")"),
        "\"ba\""
    );
    // Growing replacements terminate (no re-scan of what was written).
    assert_eq!(
        main_result("let main = () => \"a\" |> Text.replace(\"a\", \"aa\")"),
        "\"aa\""
    );
    assert_eq!(
        main_result("let main = () => \"abc\" |> Text.replace(\"z\", \"y\")"),
        "\"abc\""
    );
    let (message, _, _) = run_err("let main = () => \"a\" |> Text.replace(\"\", \"z\")");
    assert!(message.contains("non-empty"), "unexpected: {message}");

    // trim — both ends, whitespace only, interior untouched.
    assert_eq!(
        main_result("let main = () => \"  a b  \" |> Text.trim"),
        "\"a b\""
    );
    assert_eq!(main_result("let main = () => \"\\n\\tx \" |> Text.trim"), "\"x\"");
    assert_eq!(main_result("let main = () => \"\" |> Text.trim"), "\"\"");
    assert_eq!(main_result("let main = () => \"abc\" |> Text.trim"), "\"abc\"");
}

/// Like the existing list builtins, the additions LOOP in Rust — a game can
/// index or sort a thousand-element list without touching the eval-depth cap
/// that a hand-rolled recursion hits around n≈120.
#[test]
fn added_list_builtins_do_not_consume_eval_depth() {
    assert_eq!(
        main_result(
            "let main = () =>
  List.range(1000.0)
    |> List.sortBy((v) => 0.0 - v)
    |> List.take(3.0)"
        ),
        "[999, 998, 997]"
    );
    assert_eq!(
        main_result("let main = () => List.range(1000.0) |> List.sum"),
        "499500"
    );
    assert_eq!(
        main_result("let main = () => List.range(1000.0) |> List.nth(999.0)"),
        "Option.Some(999)"
    );
    assert_eq!(
        main_result("let main = () => List.range(1000.0) |> List.indexedMap((i, v) => i) |> List.last"),
        "Option.Some(999)"
    );
}

#[test]
fn list_append_threads_last() {
    // Subject-LAST: `xs |> List.append(ys)` yields xs followed by ys.
    assert_eq!(
        main_result("let main = () => [1.0, 2.0] |> List.append([3.0, 4.0])"),
        "[1, 2, 3, 4]"
    );
    assert_eq!(
        main_result("let main = () => List.append([3.0], [1.0, 2.0])"),
        "[1, 2, 3]"
    );
    assert_eq!(main_result("let main = () => List.append([], [])"), "[]");
}

#[test]
fn list_flatten_one_level() {
    assert_eq!(
        main_result("let main = () => List.flatten([[1.0, 2.0], [3.0], []])"),
        "[1, 2, 3]"
    );
    assert_eq!(main_result("let main = () => List.flatten([])"), "[]");
    let (message, _, _) = run_err("let main = () => List.flatten([1.0])");
    assert!(message.contains("list of lists"), "got: {message}");
}

#[test]
fn list_any_all_predicates() {
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.any((x) => x > 2.0)"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => [1.0, 2.0, 3.0] |> List.any((x) => x > 5.0)"),
        "false"
    );
    assert_eq!(
        main_result("let main = () => [2.0, 3.0] |> List.all((x) => x > 1.0)"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => [2.0, 3.0] |> List.all((x) => x > 2.0)"),
        "false"
    );
    // Vacuous truth / falsity on the empty list.
    assert_eq!(main_result("let main = () => List.all((x) => x > 0.0, [])"), "true");
    assert_eq!(main_result("let main = () => List.any((x) => x > 0.0, [])"), "false");
    let (message, _, _) = run_err("let main = () => List.any((x) => x, [1.0])");
    assert!(message.contains("must return a bool"), "got: {message}");
}

// The builtins loop in Rust, so folding/iterating a large list never trips
// the eval-depth cap that a hand-rolled recursion hits around n≈120.
#[test]
fn list_builtins_do_not_consume_eval_depth() {
    assert_eq!(
        main_result("let main = () => List.length(List.range(1000.0))"),
        "1000"
    );
    assert_eq!(
        main_result("let main = () => List.isEmpty(List.reverse(List.range(1000.0)))"),
        "false"
    );
    assert_eq!(
        main_result("let main = () => List.range(1000.0) |> List.any((x) => x > 900.0)"),
        "true"
    );
    assert_eq!(
        main_result("let main = () => List.range(1000.0) |> List.all((x) => x < 1000.0)"),
        "true"
    );
}

#[test]
fn math_builtins_evaluate() {
    assert_eq!(main_result("let main = () => Math.sqrt(9.0)"), "3");
    assert_eq!(main_result("let main = () => Math.abs(0.0 - 4.0)"), "4");
    assert_eq!(main_result("let main = () => Math.floor(3.7)"), "3");
    // atan2(y, x): straight up the +Y axis is a quarter turn (pi/2 ≈ 1.5708).
    assert_eq!(
        main_result("let main = () => Math.floor(Math.atan2(1.0, 0.0) * 1000.0)"),
        "1570"
    );
    assert_eq!(main_result("let main = () => Math.min(2.0, 5.0)"), "2");
    assert_eq!(main_result("let main = () => Math.max(2.0, 5.0)"), "5");
    assert_eq!(main_result("let main = () => Math.pow(2.0, 10.0)"), "1024");
    // Math.pi is a constant value (not a callable).
    assert_eq!(
        main_result("let main = () => Math.floor(Math.pi * 100.0)"),
        "314"
    );
}

// Euclidean mod: the result takes the sign of the DIVISOR, so negative inputs
// wrap positively — the wraparound games want.
#[test]
fn math_mod_is_euclidean() {
    assert_eq!(main_result("let main = () => Math.mod(9.0, 8.0)"), "1");
    assert_eq!(main_result("let main = () => Math.mod(0.0 - 1.0, 8.0)"), "7");
    assert_eq!(main_result("let main = () => Math.mod(0.0 - 3.0, 8.0)"), "5");
    // Always non-negative, even with a negative divisor.
    assert_eq!(main_result("let main = () => Math.mod(0.0 - 1.0, 0.0 - 8.0)"), "7");
}

// `Math.pi` is a value, so applying it as a function is a runtime error.
#[test]
fn error_calling_math_pi() {
    let (message, _, _) = run_err("let main = () => Math.pi(1.0)");
    assert_eq!(message, "cannot call a number");
}

// NaN follows f64::max (IEEE maximumNumber): ignored unless all-NaN.
#[test]
fn maximum_ignores_nan_unless_all_nan() {
    assert_eq!(
        main_result("let main = () => List.maximum([0.0 / 0.0, 1.0])"),
        "Option.Some(1)"
    );
    assert_eq!(
        main_result("let main = () => List.maximum([0.0 / 0.0])"),
        "Option.Some(NaN)"
    );
}

// Currying: a partially-applied callback is no longer a runtime arity error —
// each element maps to a partial. (The old "blames the callback" arity message
// is unreachable now that under-application is legal.)
#[test]
fn partial_callback_maps_to_partials() {
    assert_eq!(
        main_result(
            "let add = (a, b) => a + b\n\
             let main = () => [1.0] |> List.map(add)"
        ),
        "[<partial 1 more>]"
    );
}

#[test]
fn error_main_bound_to_a_builtin() {
    let (message, _, _) = run_err("let main = List.map");
    assert_eq!(message, "`main` must take no parameters to be runnable");
}

// A failing run keeps the trace recorded up to the error — the execution
// story is most valuable exactly then.
#[test]
fn failing_runs_keep_their_partial_trace() {
    let failure = run_failure(
        "let boom = (x) => x + \"s\"\n\
         let main = () => boom(1.0)",
        Tracing::On,
    );
    let rendered = functor_lang::render_trace(&failure.trace);
    assert!(rendered.contains("> main()"), "trace was: {rendered}");
    assert!(rendered.contains("> boom(1)"), "trace was: {rendered}");
}

#[test]
fn main_may_be_a_plain_value() {
    let record = run_src("let main = 41.0 + 1.0", Tracing::Off);
    match record.outcome {
        RunOutcome::Main(Value::Number(n)) => assert_eq!(n, 42.0),
        _ => panic!("expected main value"),
    }
}

#[test]
fn no_main_reports_all_bindings() {
    let record = run_src("let a = 1.0\nlet b = \"hi\"", Tracing::Off);
    match record.outcome {
        RunOutcome::Bindings(bindings) => {
            let rendered: Vec<String> =
                bindings.iter().map(|(n, v)| format!("{n} = {v}")).collect();
            assert_eq!(rendered, ["a = 1", "b = \"hi\""]);
        }
        _ => panic!("expected bindings"),
    }
}

// --- Record updates + local let/mut (see ~/notes mutability.md) ---

#[test]
fn record_update_replaces_fields() {
    assert_eq!(
        main_result("let main = () => { { x: 1.0, y: 2.0 } with x: 9.0 }"),
        "{ x: 9, y: 2 }"
    );
}

#[test]
fn error_update_of_missing_field() {
    let (message, _, _) = run_err("let main = () => { { x: 1.0 } with y: 2.0 }");
    assert_eq!(message, "record has no field `y` to update");
}

#[test]
fn error_update_on_non_record() {
    let (message, _, _) = run_err("let main = () => { 3.0 with x: 1.0 }");
    assert_eq!(message, "`with` update on a number, not a record");
}

#[test]
fn let_in_binds_and_shadows() {
    // The initializer sees the OUTER binding; the body sees the new one.
    assert_eq!(
        main_result("let x = 1.0\nlet main = () => let x = x + 1.0 in let x = x * 10.0 in x"),
        "20"
    );
}

#[test]
fn mut_accumulates_through_assignments() {
    assert_eq!(
        main_result(
            "let sum3 = (a, b, c) =>\n\
             \x20 let mut acc = a in\n\
             \x20 acc := acc + b;\n\
             \x20 acc := acc + c;\n\
             \x20 acc\n\
             let main = () => sum3(10.0, 20.0, 30.0)"
        ),
        "60"
    );
}

#[test]
fn mut_slots_are_fresh_per_activation() {
    // Each callback invocation gets its own slot for the same static binding.
    assert_eq!(
        main_result(
            "let bump = (x) => let mut a = x in a := a + 1.0; a\n\
             let main = () => [1.0, 5.0] |> List.map(bump)"
        ),
        "[2, 6]"
    );
}

#[test]
fn closures_may_capture_immutable_lets() {
    assert_eq!(
        main_result(
            "let f = (x) => let k = x * 2.0 in (y) => k + y\n\
             let main = () => f(2.0)(1.0)"
        ),
        "5"
    );
}

// [Codex review] an invalid update target rejects BEFORE evaluating the
// replacement — with host externals the RHS can have effects.
#[test]
fn update_validates_target_before_evaluating_value() {
    // The replacement is itself a would-be error (a fractional `List.nth`
    // index), so evaluating it at all would surface a DIFFERENT message.
    let failure = run_failure(
        "let main = () => { { x: 1.0 } with y: List.nth(0.5, []) }",
        Tracing::On,
    );
    assert_eq!(failure.error.message, "record has no field `y` to update");
    let rendered = functor_lang::render_trace(&failure.trace);
    assert!(
        !rendered.contains("List.nth"),
        "the replacement must not have run: {rendered}"
    );
}

// --- C2 review pins: Session semantics + new builtins ---

// [AGREED by both engines] loading a module must NOT execute a `main` def —
// a game file may define one for `functor-lang run` debugging.
#[test]
fn session_load_does_not_run_main() {
    let module = functor_lang::lower(
        functor_lang::parse(
            "let init = { n: 1.0 }\n\
             let main = () => 1.0 + \"boom\"",
        )
        .unwrap(),
    )
    .unwrap();
    let session = match functor_lang::Session::load(&module, &mut functor_lang::NoHost) {
        Ok(session) => session,
        Err(failure) => panic!("load must not run main: {}", failure.error.message),
    };
    match session.global("init") {
        Some(Value::Record(_)) => {}
        Some(other) => panic!("expected the init record, got {other}"),
        None => panic!("init missing"),
    }
}

#[test]
fn session_calls_top_level_functions() {
    let module = functor_lang::lower(functor_lang::parse("let tick = (n) => { v: n + 1.0 }").unwrap()).unwrap();
    let session = match functor_lang::Session::load(&module, &mut functor_lang::NoHost) {
        Ok(session) => session,
        Err(failure) => panic!("load failed: {}", failure.error.message),
    };
    let out = match session.call("tick", vec![Value::Number(1.0)], &mut functor_lang::NoHost) {
        Ok(out) => out,
        Err(err) => panic!("call failed: {}", err.message),
    };
    assert_eq!(out.to_string(), "{ v: 2 }");
    let missing = session.call("nope", vec![], &mut functor_lang::NoHost);
    assert!(missing.is_err());
}

// [review High] a non-finite or huge range count is a frame error, not a
// process-killing allocator panic.
#[test]
fn range_rejects_non_finite_and_huge_counts() {
    let (message, _, _) = run_err("let main = () => List.range(1.0 / 0.0)");
    assert_eq!(
        message,
        "List.range needs a finite count up to 1000000, got inf"
    );
    let (message, _, _) = run_err("let main = () => List.range(1000000000000.0)");
    assert!(message.starts_with("List.range needs a finite count"));
}

#[test]
fn new_builtins_evaluate() {
    assert_eq!(main_result("let main = () => List.range(2.7)"), "[0, 1]");
    assert_eq!(main_result("let main = () => List.range(-3.0)"), "[]");
    assert_eq!(main_result("let main = () => Math.sin(0.0)"), "0");
    assert_eq!(main_result("let main = () => Math.cos(0.0)"), "1");
}

/// `Random.step(seed) => (value, nextSeed)` — pure, deterministic, no effect.
/// The pure PRNG quality is unit-tested in `eval::random_tests`; here we just
/// confirm the builtin is wired end-to-end (parse → check → eval) and returns
/// a `(value, nextSeed)` tuple with the value in [0, 1).
#[test]
fn random_step_is_pure_and_deterministic() {
    let src = "let main = () =>\n  \
        let (a, s1) = Random.step(Random.seed(42.0)) in\n  \
        let (b, _) = Random.step(s1) in\n  \
        (a == a, a < 1.0, a == b)";
    // Same seed → same value (a==a), value in [0,1), a fresh draw differs.
    assert_eq!(main_result(src), "(true, true, false)");
}

/// `Random.range(lo, hi, seed)` rescales the same draw `Random.step` produces
/// into `[lo, hi)` and threads the same next-seed.
#[test]
fn random_range_rescales_step_draw() {
    // range(0,10,seed) == step(seed).value * 10 — the rescale relationship,
    // checked deterministically without hardcoding a float.
    let src = "let main = () =>\n  \
        let s = Random.seed(7.0) in\n  \
        let (u, _) = Random.step(s) in\n  \
        let (v, _) = Random.range(0.0, 10.0, s) in\n  \
        (v == u * 10.0, u < 1.0)";
    assert_eq!(main_result(src), "(true, true)");
}

/// Edge bounds: equal bounds return `lo`; a negative range stays finite and
/// within `(lo, hi]` orientation — no NaN/inf leaks from finite inputs.
#[test]
fn random_range_edge_bounds() {
    // lo == hi → exactly lo (lerp lo*(1-u)+lo*u == lo).
    assert_eq!(
        main_result(
            "let main = () => let (v, _) = Random.range(5.0, 5.0, Random.seed(1.0)) in v == 5.0"
        ),
        "true",
    );
    // Negative bounds stay inside [-2, -1) — v < hi is the tight guarantee;
    // the loose lower bound just confirms no inf/NaN leak.
    let neg = "let main = () =>\n  \
        let (v, _) = Random.range(-2.0, -1.0, Random.seed(3.0)) in\n  \
        (-2.5 < v, v < -1.0)";
    assert_eq!(main_result(neg), "(true, true)");
}

#[test]
fn random_step_rejects_non_number() {
    let (message, _, _) = run_err("let main = () => Random.step(\"x\")");
    assert!(message.starts_with("Random.step(seed) expects"));
}

/// `Random.seed` hashes the float's BITS, so fractional seeds — what the
/// `Effect.random` seeding idiom delivers, all in [0, 1) — give distinct
/// streams (the raw counter fold truncates them all to 0), and
/// `Random.fork(i, seed)` names decorrelated per-entity child streams.
#[test]
fn random_seed_and_fork_give_distinct_streams() {
    let src = "let main = () =>\n  \
        let (a, _) = Random.step(Random.seed(0.42)) in\n  \
        let (b, _) = Random.step(Random.seed(0.84)) in\n  \
        let (c, _) = Random.step(Random.seed(0.0)) in\n  \
        let s = Random.seed(5.0) in\n  \
        let (f0, _) = Random.step(Random.fork(0.0, s)) in\n  \
        let (f1, _) = Random.step(s |> Random.fork(1.0)) in\n  \
        (a == b, a == c, b == c, f0 == f1)";
    assert_eq!(main_result(src), "(false, false, false, false)");
}

/// `Text.fixed(n, decimals)` — the F# `sprintf "%.1f"` shape (HUD text):
/// fixed decimals, rounding, and 0 decimals as the integer (`%d`) shape.
#[test]
fn text_fixed_formats_fixed_decimals() {
    assert_eq!(
        main_result("let main = () => Text.fixed(-5.0, 1.0)"),
        "\"-5.0\""
    );
    assert_eq!(
        main_result("let main = () => Text.fixed(3.14159, 2.0)"),
        "\"3.14\""
    );
    assert_eq!(
        main_result("let main = () => Text.fixed(42.0, 0.0)"),
        "\"42\""
    );
    assert_eq!(
        main_result("let main = () => Text.fixed(0.0, 0.0)"),
        "\"0\""
    );
    // Decimals must be a whole number in a sane range — a fractional or
    // negative count is a teaching error, not a silent truncation.
    let (message, _, _) = run_err("let main = () => Text.fixed(1.0, 1.5)");
    assert_eq!(
        message,
        "Text.fixed needs a whole number of decimals between 0 and 12, got 1.5"
    );
    let (message, _, _) = run_err("let main = () => Text.fixed(1.0, -1.0)");
    assert_eq!(
        message,
        "Text.fixed needs a whole number of decimals between 0 and 12, got -1"
    );
    let (message, _, _) = run_err("let main = () => Text.fixed(\"x\", 1.0)");
    assert_eq!(message, "Text.fixed(n, decimals) expects two numbers");
}

// --- Variants + match (B5 part 1) ---

const SHAPE: &str = "type Shape = | Circle(r: float) | Rect(w: float, h: float) | Point\n";

/// First matching arm wins, top to bottom — a catch-all above a more
/// specific arm shadows it.
#[test]
fn first_matching_arm_wins() {
    assert_eq!(
        main_result("let main = () => match 1.0 with | x => \"first\" | 1.0 => \"second\""),
        "\"first\""
    );
    assert_eq!(
        main_result("let main = () => match 2.0 with | 1.0 => \"a\" | 2.0 => \"b\" | _ => \"c\""),
        "\"b\""
    );
}

#[test]
fn constructor_patterns_bind_positionally() {
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let main = () => match Rect(3.0, 4.0) with | Circle(r) => r | Rect(w, h) => w * h | Point => 0.0"
        )),
        "12"
    );
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let main = () => match Point with | Point => \"origin\" | _ => \"elsewhere\""
        )),
        "\"origin\""
    );
}

/// A leading `-` folds into a number-literal pattern. [Claude L — B5 review]
#[test]
fn negative_number_literal_pattern() {
    assert_eq!(
        main_result("let main = () => match 0.0 - 1.0 with | -1.0 => \"neg\" | _ => \"other\""),
        "\"neg\""
    );
    assert_eq!(
        main_result("let main = () => match 1.0 with | -1.0 => \"neg\" | _ => \"other\""),
        "\"other\""
    );
}

/// No arm matching is a spanned runtime error naming the value.
#[test]
fn error_no_pattern_matched() {
    let (message, line, col) = run_err(&format!(
        "{SHAPE}let main = () => match Circle(2.0) with | Point => 0.0"
    ));
    assert_eq!(message, "no pattern matched Circle(2)");
    assert_eq!((line, col), (2, 18));
}

/// Variants display as `Ctor(args…)` / bare `Ctor`, and equality is
/// structural: same constructor, equal args.
#[test]
fn variant_display_and_structural_equality() {
    assert_eq!(
        main_result(&format!("{SHAPE}let main = () => [Circle(2.0), Point]")),
        "[Circle(2), Point]"
    );
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let main = () => Circle(2.0) == Circle(1.0 + 1.0)"
        )),
        "true"
    );
    assert_eq!(
        main_result(&format!("{SHAPE}let main = () => Circle(2.0) == Point")),
        "false"
    );
    // Different kinds are simply unequal, like everywhere else.
    assert_eq!(
        main_result(&format!("{SHAPE}let main = () => Circle(2.0) == 2.0")),
        "false"
    );
}

/// A function argument inside a variant hits the same function-comparison
/// error as everywhere else. (Constructors check arity at runtime, not
/// field types — the checker owns those.)
#[test]
fn error_variant_equality_over_functions() {
    let (message, _, _) = run_err(&format!(
        "{SHAPE}let main = () => Circle((x) => x) == Circle((x) => x)"
    ));
    assert_eq!(message, "functions cannot be compared with `==`");
}

/// An unapplied constructor is a function value with no equality.
#[test]
fn error_comparing_unapplied_ctors() {
    let (message, _, _) = run_err(&format!("{SHAPE}let main = () => Circle == Circle"));
    assert_eq!(message, "functions cannot be compared with `==`");
}

// --- `>=` / `<=` / `!=` ---

#[test]
fn ordering_operators_evaluate() {
    for (src, expected) in [
        ("1.0 <= 2.0", "true"),
        ("2.0 <= 2.0", "true"),
        ("3.0 <= 2.0", "false"),
        ("3.0 >= 2.0", "true"),
        ("2.0 >= 2.0", "true"),
        ("1.0 >= 2.0", "false"),
    ] {
        assert_eq!(
            main_result(&format!("let main = () => {src}")),
            expected,
            "{src}"
        );
    }
}

/// `<=` must agree with the pre-operator workaround (`not (a > b)`) on every
/// ordering of two finite numbers — the gymnastics it replaces.
#[test]
fn ordering_operators_match_the_not_workaround() {
    for (a, b) in [("1.0", "2.0"), ("2.0", "2.0"), ("3.0", "2.0")] {
        assert_eq!(
            main_result(&format!("let main = () => {a} <= {b}")),
            main_result(&format!("let main = () => not ({a} > {b})")),
            "{a} <= {b}"
        );
        assert_eq!(
            main_result(&format!("let main = () => {a} >= {b}")),
            main_result(&format!("let main = () => not ({a} < {b})")),
            "{a} >= {b}"
        );
    }
}

/// `!=` is the exact negation of `==` — same structural walk, so the pair is
/// tested together on every value shape (and `not (a == b)`, the workaround,
/// agrees).
#[test]
fn inequality_is_the_exact_negation_of_equality() {
    for src in [
        "1.0",
        "\"a\"",
        "true",
        "[1.0, 2.0]",
        "(1.0, \"a\")",
        "{ x: 1.0 }",
    ] {
        for other in [
            "1.0",
            "\"a\"",
            "true",
            "[1.0, 2.0]",
            "(1.0, \"a\")",
            "{ x: 1.0 }",
            "2.0",
        ] {
            let eq = main_result(&format!("let main = () => {src} == {other}"));
            let ne = main_result(&format!("let main = () => {src} != {other}"));
            let workaround = main_result(&format!("let main = () => not ({src} == {other})"));
            assert_ne!(eq, ne, "{src} vs {other}");
            assert_eq!(ne, workaround, "{src} vs {other}");
        }
    }
}

/// NaN is representable (`0.0 / 0.0` — division is IEEE), and every operator
/// treats it exactly as IEEE does: `==` false, `!=` true, all four orderings
/// false. Tested as a pair so the `==`/`!=` symmetry is pinned.
#[test]
fn nan_comparisons_follow_ieee() {
    const NAN: &str = "let nan = 0.0 / 0.0\n";
    for (src, expected) in [
        ("nan == nan", "false"),
        ("nan != nan", "true"),
        ("nan < nan", "false"),
        ("nan > nan", "false"),
        ("nan <= nan", "false"),
        ("nan >= nan", "false"),
        ("nan <= 1.0", "false"),
        ("nan >= 1.0", "false"),
    ] {
        assert_eq!(
            main_result(&format!("{NAN}let main = () => {src}")),
            expected,
            "{src}"
        );
    }
}

/// The operand rules are inherited unchanged: ordering needs numbers, and
/// `!=` rejects functions exactly where `==` does — naming the operator the
/// source wrote.
#[test]
fn error_new_comparisons_reject_bad_operands() {
    let (message, _, _) = run_err("let main = () => \"a\" <= \"b\"");
    assert_eq!(
        message,
        "comparison needs numbers, got a string and a string"
    );
    let (message, _, _) = run_err(&format!("{SHAPE}let main = () => Circle != Circle"));
    assert_eq!(message, "functions cannot be compared with `!=`");
}

// Constructors apply FULLY: over- AND under-application are the same arity
// error at the call site, worded alike (your functions and builtins still
// curry).
#[test]
fn ctor_application_demands_full_arity_at_runtime() {
    let (message, line, col) = run_err(&format!("{SHAPE}let main = () => Circle(1.0, 2.0)"));
    assert_eq!(
        message,
        "`Circle` takes 1 argument(s), got 2 — constructors apply fully"
    );
    assert_eq!((line, col), (2, 18));
    let (message, _, _) = run_err(&format!("{SHAPE}let main = () => Rect(1.0)"));
    assert_eq!(
        message,
        "`Rect` takes 2 argument(s), got 1 — constructors apply fully; \
         wrap it in a lambda to stage arguments (e.g. `(x) => Rect(…, x)`)"
    );
    // Zero args on a parameterful ctor is under-application, not a nullary use.
    let (message, _, _) = run_err(&format!("{SHAPE}let main = () => Circle()"));
    assert!(message.starts_with("`Circle` takes 1 argument(s), got 0"), "{message}");
    // A gradual seam the checker cannot see through still errors at the call…
    let (message, _, _) = run_err(&format!(
        "{SHAPE}let stage = (f: unknown) => f(1.0)\n\
         let main = () => stage(Rect)"
    ));
    assert!(message.starts_with("`Rect` takes 2 argument(s), got 1"), "{message}");
    // …including from inside a builtin, which names the builtin it came from —
    // and drops the staging hint, since a lambda cannot fix `List.map`'s call.
    let (message, _, _) = run_err(&format!(
        "{SHAPE}let main = () => [1.0] |> List.map(Rect)"
    ));
    assert_eq!(
        message,
        "the constructor `Rect` passed to List.map takes 2 argument(s), got 1 \
         — constructors apply fully"
    );
    // A constructor VALUE never curries either, so an ALIAS that the checker
    // typed as an ordinary curried function still errors here. This is a
    // place a clean `check` fails at run time — see `ctor_alias_is_a_check_seam`
    // in tests/check.rs, which pins the other half.
    let (message, _, _) = run_err(&format!(
        "{SHAPE}let make = Rect\n\
         let main = () => make(1.0)"
    ));
    assert!(message.starts_with("`Rect` takes 2 argument(s), got 1"), "{message}");
    // Staging arguments on purpose — the hint's lambda — works.
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let mkTall = (h) => Rect(2.0, h)\n\
             let main = () => mkTall(5.0)"
        )),
        "Rect(2, 5)"
    );
}

/// A parameterful constructor is first-class: it pipes through the builtins
/// like any function.
#[test]
fn ctor_as_a_function_argument() {
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let main = () => [1.0, 2.0] |> List.map(Circle)"
        )),
        "[Circle(1), Circle(2)]"
    );
}

/// A nullary constructor used bare IS the value — calling it is calling a
/// variant, not a function.
#[test]
fn error_calling_a_nullary_ctor() {
    let (message, _, _) = run_err(&format!("{SHAPE}let main = () => Point()"));
    assert_eq!(message, "cannot call a variant");
}

/// bool-literal matches are the language's first conditional.
#[test]
fn bool_match_is_a_conditional() {
    assert_eq!(
        main_result("let main = () => match 4.0 > 3.0 with | true => \"yes\" | false => \"no\""),
        "\"yes\""
    );
}

/// Lambdas may capture pattern variables (plain immutable bindings).
#[test]
fn closures_capture_pattern_vars() {
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let f = (s) => match s with | Circle(r) => (x) => r + x | _ => (x) => x\n\
             let main = () => f(Circle(2.0))(3.0)"
        )),
        "5"
    );
}

// --- Tuples ---

#[test]
fn nested_ctor_matches_fall_through_without_leaking_names() {
    let src = "type Inner = | Present(value: float) | Missing
type Outer = | Wrapped(item: Inner)
let f = (v) => match v with
  | (Wrapped(Present(x)), Wrapped(Present(0.0))) => x
  | (_, Wrapped(Present(x))) => x
  | _ => -1.0
let main = () => [f((Wrapped(Present(2.0)), Wrapped(Present(0.0)))),
                  f((Wrapped(Present(2.0)), Wrapped(Present(3.0)))),
                  f((Wrapped(Missing), Wrapped(Missing)))]";
    assert_eq!(main_result(src), "[2, 3, -1]");
}

/// Arity mismatch is a non-match (like ctors), not an error — and equality
/// is structural with arity difference simply unequal.
#[test]
fn tuple_match_and_equality_semantics() {
    assert_eq!(
        main_result(
            "let main = () => match (1.0, 2.0) with | (a, b, c) => a | (a, b) => a + b | _ => 0.0"
        ),
        "3"
    );
    assert_eq!(
        main_result("let main = () => (1.0, 2.0) == (1.0, 2.0, 3.0)"),
        "false"
    );
    assert_eq!(
        main_result("let main = () => ((1.0, \"x\"), true) == ((1.0, \"x\"), true)"),
        "true"
    );
}

/// `(e)` stays grouping; a trailing comma is allowed in real tuples.
#[test]
fn parens_are_grouping_not_one_tuples() {
    assert_eq!(main_result("let main = () => (1.0 + 2.0) * 2.0"), "6");
    assert_eq!(main_result("let main = () => (1.0, 2.0,)"), "(1, 2)");
}

/// The destructuring let is exactly a single-arm match: a wrong-arity value
/// is a spanned "no pattern matched" runtime error.
#[test]
fn destructuring_let_arity_mismatch_fails_loud() {
    let (message, _, _) =
        run_err("let f = (t) => let (a, b) = t in a + b\nlet main = () => f((1.0, 2.0, 3.0))");
    assert_eq!(message, "no pattern matched (1, 2, 3)");
}

/// Generic ADTs at runtime: the checker's parameters are erased — one Box
/// works at every type (the runtime was already untyped; this pins that
/// generics stayed checker-only).
#[test]
fn generic_adts_run_type_erased() {
    assert_eq!(
        main_result(
            "type Box<'v> = | Full(value: 'v) | Empty\n\
             let orElse = (b, d) => match b with | Full(v) => v | Empty => d\n\
             let main = () => (orElse(Full(1.0), 0.0), orElse(Full(\"s\"), \"\"), orElse(Empty, 9.0))"
        ),
        "(1, \"s\", 9)"
    );
}

// --- List patterns + cons ---

/// Cons builds a list by prepending; list patterns destructure by length,
/// and `[h, ..t]` binds the remainder.
#[test]
fn list_cons_and_patterns() {
    assert_eq!(
        main_result("let main = () => [0.0, ..[1.0, 2.0]]"),
        "[0, 1, 2]"
    );
    assert_eq!(
        main_result(
            "let head = (xs) => match xs with | [] => 0.0 | [h, ..t] => h\n\
             let main = () => (head([9.0, 8.0]), head([]))"
        ),
        "(9, 0)"
    );
    // Exact-length match: [a, b] matches only a 2-list.
    assert_eq!(
        main_result(
            "let f = (xs) => match xs with | [a, b] => a + b | _ => 0.0\n\
             let main = () => (f([3.0, 4.0]), f([3.0]), f([3.0, 4.0, 5.0]))"
        ),
        "(7, 0, 0)"
    );
    // The tail binds a list; `[..all]` matches anything.
    assert_eq!(
        main_result(
            "let rest = (xs) => match xs with | [_, ..t] => t | [] => []\n\
             let main = () => rest([1.0, 2.0, 3.0])"
        ),
        "[2, 3]"
    );
}

/// `..` spreads a list; a non-list tail is a spanned runtime error.
#[test]
fn cons_tail_must_be_a_list() {
    let (message, _, _) = run_err("let main = () => [1.0, ..2.0]");
    assert_eq!(message, "`..` spreads a list, but the tail is a number");
}

/// `Debug.log(value, label)` is an Elm-style trace: it emits `label: <value>`
/// through the process-wide sink AND returns the value UNCHANGED (so it is
/// transparent to the program result and can't affect the model/sim).
#[test]
fn debug_log_returns_the_value_unchanged_and_emits_through_the_sink() {
    use std::sync::{Arc, Mutex};

    // A capturing sink stands in for the real (host) region-aware one.
    let captured: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_buf = Arc::clone(&captured);
    functor_lang::set_trace_sink(Box::new(move |m| sink_buf.lock().unwrap().push(m)));

    // Label-first and pipe-friendly: the subject (last arg) is logged and passed
    // on, so the arithmetic result is exactly what it would be without the trace.
    assert_eq!(
        main_result("let main = () => Debug.log(\"answer\", 41.0) + 1.0"),
        "42"
    );
    // Works through a pipeline too (`x |> Debug.log(label)` == the value).
    assert_eq!(
        main_result("let main = () => 3.0 |> Debug.log(\"piped\") |> Math.clamp01"),
        "1"
    );
    // Any value type renders with the interpreter's own display (records here).
    assert_eq!(
        main_result(
            "let main = () =>\n\
             let r = Debug.log(\"pt\", { x: 1.0, y: 2.0 }) in r.x"
        ),
        "1"
    );

    let lines = captured.lock().unwrap();
    assert_eq!(
        *lines,
        vec![
            "answer: 41".to_string(),
            "piped: 3".to_string(),
            "pt: { x: 1, y: 2 }".to_string(),
        ]
    );
}

// --- Currying / partial application (migration step 1) --------------------
// The interpreter curries call sites: under-application yields a partial,
// exact application dispatches as before, and over-application saturates then
// applies the remainder to the result. Piping is thread-LAST (the pipe APPENDS
// its subject as the final argument — migration step 3).

/// A partial captured in a `let ... in` binding, then saturated.
#[test]
fn partial_then_saturate() {
    assert_eq!(
        main_result(
            "let add = (a, b) => a + b\n\
             let main = () => let inc = add(1.0) in inc(10.0)"
        ),
        "11"
    );
    // Same, but the partial lives in a top-level binding across defs.
    assert_eq!(
        main_result(
            "let add = (a, b) => a + b\n\
             let inc = add(1.0)\n\
             let main = () => inc(41.0)"
        ),
        "42"
    );
}

/// Over-application: saturate with the callee's arity, then apply the leftover
/// args to the resulting function.
#[test]
fn over_application_applies_remainder_to_result() {
    assert_eq!(
        main_result(
            "let adder = (a) => (b) => a + b\n\
             let main = () => adder(3.0, 4.0)"
        ),
        "7"
    );
}

/// A BARE constructor reference stays a first-class function value — that is
/// what the full-arity rule leaves untouched: only call syntax with the wrong
/// count is refused. Unqualified, stdlib-qualified, and module-qualified.
#[test]
fn bare_constructors_are_first_class() {
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let main = () => [1.0, 2.0] |> List.map(Circle)"
        )),
        "[Circle(1), Circle(2)]"
    );
    assert_eq!(
        main_result(
            "module Wrapper { type Wrap = | Wrap(v: float) }\n\
             let main = () => List.map(Wrapper.Wrap, [1.0])"
        ),
        "[Wrapper.Wrap(1)]"
    );
    // A ctor bound to a plain global, then applied fully.
    assert_eq!(
        main_result(&format!(
            "{SHAPE}let make = Circle\n\
             let main = () => make(3.0)"
        )),
        "Circle(3)"
    );
}

/// A partial passed as a value flows through a builtin like any function —
/// each element saturates it.
#[test]
fn partial_passed_as_a_value() {
    assert_eq!(
        main_result(
            "let add = (a, b) => a + b\n\
             let main = () => [1.0, 2.0, 3.0] |> List.map(add(10.0))"
        ),
        "[11, 12, 13]"
    );
}

/// Thread-LAST: `xs |> List.map(f)` lowers to the subject-LAST call
/// `List.map(f, xs)` (the piped subject is APPENDED as the final argument), so
/// a piped form and the equivalent direct call agree.
#[test]
fn thread_last_pipe_appends() {
    assert_eq!(
        main_result(
            "let double = (x) => x * 2.0\n\
             let main = () => [1.0, 2.0, 3.0] |> List.map(double)"
        ),
        "[2, 4, 6]"
    );
    // The un-piped subject-LAST form is identical.
    assert_eq!(
        main_result(
            "let double = (x) => x * 2.0\n\
             let main = () => List.map(double, [1.0, 2.0, 3.0])"
        ),
        "[2, 4, 6]"
    );
}

// --- Boolean operators `&&` / `||` / `not` ---

#[test]
fn bool_operators_evaluate() {
    assert_eq!(main_result("let main = () => true && false"), "false");
    assert_eq!(main_result("let main = () => true && true"), "true");
    assert_eq!(main_result("let main = () => false || true"), "true");
    assert_eq!(main_result("let main = () => false || false"), "false");
    assert_eq!(main_result("let main = () => not true"), "false");
    assert_eq!(main_result("let main = () => not false"), "true");
}

#[test]
fn bool_operator_precedence() {
    // `&&` binds tighter than `||`: `false || true && false` is
    // `false || (true && false)` == false.
    assert_eq!(
        main_result("let main = () => false || true && false"),
        "false"
    );
    // Both are looser than comparison: `3.0 > 2.0 && 2.0 > 1.0` is
    // `(3.0 > 2.0) && (2.0 > 1.0)` == true.
    assert_eq!(
        main_result("let main = () => 3.0 > 2.0 && 2.0 > 1.0"),
        "true"
    );
    // `not` is looser than comparison: `not 1.0 == 2.0` is `not (1.0 == 2.0)`.
    assert_eq!(main_result("let main = () => not 1.0 == 2.0"), "true");
}

#[test]
fn logical_and_short_circuits() {
    // `boom(0.0)` would fail at runtime (no matching arm); `false && _`
    // must not evaluate it.
    assert_eq!(
        main_result(
            "let boom = (x) => match x with | 99.0 => true\n\
             let main = () => false && boom(0.0)"
        ),
        "false"
    );
}

#[test]
fn logical_or_short_circuits() {
    assert_eq!(
        main_result(
            "let boom = (x) => match x with | 99.0 => true\n\
             let main = () => true || boom(0.0)"
        ),
        "true"
    );
}

#[test]
fn logical_and_evaluates_rhs_when_needed() {
    // The complement: `true && _` DOES evaluate the right side, so the
    // failing call surfaces.
    let (message, _, _) = run_err(
        "let boom = (x) => match x with | 99.0 => true\n\
         let main = () => true && boom(0.0)",
    );
    assert_eq!(message, "no pattern matched 0");
}

#[test]
fn long_logical_chain_does_not_overflow() {
    // Left-assoc `&&`/`||` chains parse iteratively (no depth guard), so eval
    // must walk their spine iteratively too — a flat 2000-term chain must not
    // consume host stack per term. `true && … && true && false` == false.
    let chain = std::iter::repeat("true")
        .take(2000)
        .collect::<Vec<_>>()
        .join(" && ");
    assert_eq!(
        main_result(&format!("let main = () => {chain} && false")),
        "false"
    );
    let ors = std::iter::repeat("false")
        .take(2000)
        .collect::<Vec<_>>()
        .join(" || ");
    assert_eq!(
        main_result(&format!("let main = () => {ors} || true")),
        "true"
    );
}

#[test]
fn bool_operator_on_non_bool_errors() {
    // A non-bool operand is a runtime error (the checker also rejects it,
    // but `run` does not typecheck).
    let (message, _, _) = run_err("let main = () => not 3.0");
    assert_eq!(message, "boolean operator needs a bool, got a number");
}

// --- `if … then … else …` conditional expression ---

#[test]
fn if_else_evaluates_taken_branch() {
    assert_eq!(main_result("let main = () => if true then 1.0 else 2.0"), "1");
    assert_eq!(main_result("let main = () => if false then 1.0 else 2.0"), "2");
}

#[test]
fn else_if_chain_selects_the_first_true_arm() {
    let src = "let classify = (n) =>\n\
               \x20 if n > 10.0 then \"big\"\n\
               \x20 else if n > 5.0 then \"medium\"\n\
               \x20 else if n > 0.0 then \"small\"\n\
               \x20 else \"nonpositive\"\n\
               let main = () => classify(7.0)";
    assert_eq!(main_result(src), "\"medium\"");
}

#[test]
fn if_evaluates_only_the_taken_branch() {
    // `boom(0.0)` would fail at runtime (no matching arm); a taken `then`
    // branch must never evaluate the `else`.
    assert_eq!(
        main_result(
            "let boom = (x) => match x with | 99.0 => true\n\
             let main = () => if true then 42.0 else boom(0.0)"
        ),
        "42"
    );
}

#[test]
fn if_evaluates_the_else_when_condition_is_false() {
    // The complement: a false condition DOES evaluate the else branch, so the
    // failing call surfaces.
    let (message, _, _) = run_err(
        "let boom = (x) => match x with | 99.0 => true\n\
         let main = () => if false then 42.0 else boom(0.0)",
    );
    assert_eq!(message, "no pattern matched 0");
}

#[test]
fn if_condition_absorbs_boolean_operators() {
    // `if a && b then …` — the condition is the whole compound predicate.
    assert_eq!(
        main_result("let main = () => if true && false then \"y\" else \"n\""),
        "\"n\""
    );
    assert_eq!(
        main_result("let main = () => if 3.0 > 2.0 || false then \"y\" else \"n\""),
        "\"y\""
    );
}

#[test]
fn long_else_if_chain_does_not_overflow() {
    // `else if` chains nest down the else branch; the parser builds them
    // iteratively (no depth guard) and eval/lower/types walk that spine
    // iteratively too — a 600-link chain must not consume host stack per link.
    let mut src = String::from("let classify = (n) =>\n");
    for i in 0..600 {
        src.push_str(&format!("  if n == {}.0 then {}.0\n  else ", i, i * 2));
    }
    src.push_str("0.0\nlet main = () => classify(597.0)");
    assert_eq!(main_result(&src), "1194");
}

#[test]
fn if_condition_on_non_bool_errors() {
    // A non-bool condition is a runtime error (the checker also rejects it,
    // but `run` does not typecheck).
    let (message, _, _) = run_err(
        "let f = (n) => if n then 1.0 else 2.0\n\
         let main = () => f(3.0)",
    );
    assert_eq!(message, "`if` condition needs a bool, got a number");
}

// --- Literals inside tuple / constructor patterns ---

#[test]
fn tuple_literal_patterns_match_by_value() {
    // The input-mapping shape: match on (key, isDown).
    let src = "let classify = (key, down) =>\n\
               \x20 match (key, down) with\n\
               \x20 | (\"Enter\", true) => \"start\"\n\
               \x20 | (\"Escape\", true) => \"quit\"\n\
               \x20 | (_, false) => \"release\"\n\
               \x20 | (_, _) => \"other\"\n\
               let main = () => [classify(\"Enter\", true), classify(\"W\", false), classify(\"W\", true)]";
    assert_eq!(main_result(src), "[\"start\", \"release\", \"other\"]");
}

#[test]
fn ctor_literal_patterns_match_by_value() {
    let src = "type Shape = | Circle(r: float) | Rect(w: float, h: float)\n\
               let describe = (s: Shape) =>\n\
               \x20 match s with\n\
               \x20 | Circle(0.0) => \"point\"\n\
               \x20 | Circle(r) => \"circle\"\n\
               \x20 | Rect(w, h) => \"rect\"\n\
               let main = () => [describe(Circle(0.0)), describe(Circle(2.0)), describe(Rect(1.0, 2.0))]";
    assert_eq!(main_result(src), "[\"point\", \"circle\", \"rect\"]");
}

#[test]
fn negative_number_sub_pattern() {
    let src = "let sign = (p) =>\n\
               \x20 match p with\n\
               \x20 | (-1.0, y) => \"neg\"\n\
               \x20 | (_, _) => \"other\"\n\
               let main = () => [sign((-1.0, 5.0)), sign((2.0, 5.0))]";
    assert_eq!(main_result(src), "[\"neg\", \"other\"]");
}

#[test]
fn text_compact_formats_large_scores_and_promotes_at_rounding_boundaries() {
    for (input, expected) in [
        ("0.0", "0"), ("42.25", "42.25"), ("999.0", "999"),
        ("1000.0", "1K"), ("1234.0", "1.23K"), ("12000.0", "12K"),
        ("999400.0", "999K"), ("999999.0", "1M"), ("1e6", "1M"),
        ("-1.23e9", "-1.23B"), ("1e12", "1T"), ("1e15", "1e15"),
        ("1.234e100", "1.23e100"), ("1.7976931348623157e308", "1.8e308"),
        ("1.0 / 0.0", "inf"), ("0.0 / 0.0", "NaN"),
    ] {
        let src = format!("let main = () => Text.compact({input})");
        assert_eq!(main_result(&src), format!("{expected:?}"), "{input}");
    }
}
