//! `expect` inline tests: parsing (contextual keyword), checking (must be
//! bool), evaluation (`run_expects` — pass / decomposed comparison failure /
//! runtime error, independence between expects), and the load-inertness
//! guarantee (`run` / `Session::load` never evaluate them).

use functor_lang::{ExpectOutcome, NoHost, Tracing};

fn lower(src: &str) -> functor_lang::ir::Module {
    let program = functor_lang::parse(src).expect("source should parse");
    functor_lang::lower(program).expect("source should lower")
}

fn reports(src: &str) -> Vec<functor_lang::ExpectReport> {
    functor_lang::run_expects(&lower(src), &mut NoHost)
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
}

// ---------------------------------------------------------------- parsing

#[test]
fn expect_parses_at_top_level() {
    let module = lower("let x = 2.0\nexpect x == 2.0\n");
    assert_eq!(module.expects.len(), 1);
    assert_eq!(module.defs.len(), 1);
}

#[test]
fn expect_stays_a_usable_name() {
    // Contextual keyword: binding and using `expect` as an ordinary name
    // still parses (the `open` rule).
    let module = lower("let expect = 2.0\nlet f = (expect) => expect + 1.0\n");
    assert_eq!(module.defs.len(), 2);
    assert!(module.expects.is_empty());
}

#[test]
fn expect_is_rejected_in_interface_files() {
    let err = functor_lang::parse_interface("expect 1.0 == 1.0\n")
        .expect_err("interface expect should be rejected");
    assert!(
        err.message.contains("`expect` tests belong"),
        "unexpected message: {}",
        err.message
    );
}

#[test]
fn expect_body_may_be_a_let_in_block() {
    let ok = reports("let double = (x) => x * 2.0\nexpect (\n  let y = double(3.0) in\n  y == 6.0\n)\n");
    assert!(matches!(ok[0].outcome, ExpectOutcome::Pass));
}

// --------------------------------------------------------------- checking

#[test]
fn non_bool_expect_is_a_check_error() {
    let module = lower("expect 1.0 + 1.0\n");
    let diags = functor_lang::check(&module);
    assert_eq!(diags.len(), 1);
    assert!(
        diags[0]
            .message
            .contains("an `expect` test: expected bool, got float"),
        "unexpected message: {}",
        diags[0].message
    );
}

#[test]
fn bool_expect_checks_clean() {
    let module = lower("let x = 1.0\nexpect x > 0.0\nexpect x == 1.0\n");
    assert!(functor_lang::check(&module).is_empty());
}

// ------------------------------------------------------------- evaluation

#[test]
fn passing_and_failing_expects_report_independently() {
    let out = reports("let x = 2.0\nexpect x == 2.0\nexpect x == 3.0\nexpect x > 1.0\n");
    assert_eq!(out.len(), 3);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
    assert!(matches!(out[1].outcome, ExpectOutcome::Fail(Some(_))));
    assert!(matches!(out[2].outcome, ExpectOutcome::Pass));
}

#[test]
fn failed_comparison_decomposes_both_sides() {
    let out = reports("let area = (w, h) => w * h\nexpect area(3.0, 4.0) == 12.5\n");
    let ExpectOutcome::Fail(Some(cmp)) = &out[0].outcome else {
        panic!("expected a decomposed failure, got {:?}", out[0].outcome);
    };
    assert_eq!(cmp.op, "==");
    assert_eq!(cmp.lhs, "12");
    assert_eq!(cmp.rhs, "12.5");
}

#[test]
fn failed_bare_bool_has_no_decomposition() {
    let out = reports("expect false\n");
    assert!(matches!(out[0].outcome, ExpectOutcome::Fail(None)));
}

#[test]
fn structural_equality_covers_composite_values() {
    let out = reports(
        "let double = (x) => x * 2.0\nexpect ([1.0, 2.0] |> List.map(double)) == [2.0, 4.0]\n",
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn erroring_expect_reports_and_the_rest_still_run() {
    // Comparing functions is a runtime error (the one structural-== error).
    let out = reports("let f = (x) => x\nexpect f == f\nexpect 1.0 == 1.0\n");
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
    assert!(matches!(out[1].outcome, ExpectOutcome::Pass));
}

#[test]
fn non_bool_expect_is_a_runtime_error_when_unchecked() {
    let out = reports("expect 1.0 + 1.0\n");
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected an error outcome, got {:?}", out[0].outcome);
    };
    assert!(
        err.message.contains("must evaluate to a bool"),
        "unexpected message: {}",
        err.message
    );
}

// -------------------------------------------------------------- multi-file

#[test]
fn sibling_module_expects_run_with_the_project() {
    let dir = std::env::temp_dir().join(format!(
        "functor-lang-expects-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    std::fs::write(
        dir.join("game.fun"),
        "let scale = 2.0\nexpect Utils.area(3.0, 4.0) * scale == 24.0\n",
    )
    .expect("write entry");
    std::fs::write(
        dir.join("utils.fun"),
        "let area = (w, h) => w * h\nexpect area(2.0, 2.0) == 4.0\n",
    )
    .expect("write sibling");
    let project = functor_lang::project::load(&dir.join("game.fun"))
        .unwrap_or_else(|err| panic!("project loads: {}", err.message));
    assert!(project.check().is_empty(), "project should check clean");
    let out = functor_lang::run_expects(&project.module, &mut NoHost)
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message));
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|r| matches!(r.outcome, ExpectOutcome::Pass)));
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------- step budget

fn budgeted(src: &str, budget: u64) -> Vec<functor_lang::ExpectReport> {
    functor_lang::run_expects_budgeted(&lower(src), &mut NoHost, Some(budget))
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
}

#[test]
fn runaway_expect_exceeds_the_budget() {
    let src = "let sum = (n) => List.range(n) |> List.fold((acc, x) => acc + x, 0.0)\n\
               expect sum(10000.0) == 0.0\n";
    let out = budgeted(src, 1_000);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected a budget error");
    };
    assert!(
        err.message.contains("step budget (1000 steps)"),
        "unexpected message: {}",
        err.message
    );
}

#[test]
fn loop_until_charges_every_step() {
    // Two calls per step: 10,000 steps cannot fit 1,000.
    let out = budgeted(
        "expect Loop.until((n) => n >= 10000.0, (n) => n + 1.0, 0.0) == 10000.0\n",
        1_000,
    );
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected a budget error");
    };
    assert!(err.message.contains("step budget"), "{}", err.message);
    let out = budgeted(
        "expect Loop.until((n) => n >= 100.0, (n) => n + 1.0, 0.0) == 100.0\n",
        1_000,
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass), "{:?}", out[0].outcome);
}

#[test]
fn list_range_allocation_is_charged() {
    // No per-element evals happen in List.range — the bulk charge must
    // trip the budget anyway.
    let out = budgeted("expect List.length(List.range(1000000.0)) > 0.0\n", 10_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
}

#[test]
fn budget_resets_per_expect() {
    // Each expect fits the budget alone; together they'd exceed it. All
    // must pass — the budget is per-expect, not per-run.
    let src = "let sum = (n) => List.range(n) |> List.fold((acc, x) => acc + x, 0.0)\n\
               expect sum(100.0) == 4950.0\n\
               expect sum(100.0) == 4950.0\n\
               expect sum(100.0) == 4950.0\n";
    let out = budgeted(src, 3_000);
    assert!(out.iter().all(|r| matches!(r.outcome, ExpectOutcome::Pass)));
}

#[test]
fn a_budget_error_never_stops_the_remaining_expects() {
    let src = "let sum = (n) => List.range(n) |> List.fold((acc, x) => acc + x, 0.0)\n\
               expect sum(10000.0) == 0.0\n\
               expect 1.0 == 1.0\n";
    let out = budgeted(src, 500);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
    assert!(matches!(out[1].outcome, ExpectOutcome::Pass));
}

#[test]
fn call_charging_trips_without_any_range_in_the_expect() {
    // The def load's small range fits the budget; the expect's nested folds
    // are pure closure CALLS (no bulk allocation) and must trip it — pinning
    // that calls, not just List.range, are charged.
    let src = "let xs = List.range(10.0)\n\
               expect (xs |> List.fold((a, x) => a + (xs |> List.fold((b, y) => b + y, 0.0)), 0.0)) == 450.0\n";
    let out = budgeted(src, 60);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
    // Sanity: the same program passes unbudgeted.
    let ok = reports(src);
    assert!(matches!(ok[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn append_doubling_cannot_amplify_past_the_budget() {
    // The review probe: each d(x) doubles the list for O(1) calls, so a
    // per-call-only budget would permit exponential work (26 nestings =
    // 134M elements, seconds of wall-clock). The output-size charge on
    // List.append must trip the budget instead — and fast.
    // 13 doublings of a 2-element list: cumulative append output charges
    // sum to ~32k, well past the 10k budget, while the CALL count stays a
    // trivial ~15 — only the output-size charge can trip this.
    let src = "let d = (x) => List.append(x, x)\n\
               expect (\n\
                 let a = d(d(d(d(List.range(2.0))))) in\n\
                 let b = d(d(d(d(a)))) in\n\
                 let c = d(d(d(d(d(b))))) in\n\
                 List.length(c) == 0.0\n\
               )\n";
    let out = budgeted(src, 10_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
}

#[test]
fn immutable_map_updates_charge_the_written_output() {
    // Four inserts into a one-leaf map write leaves of 1+2+3+4 entries. With
    // their logarithmic searches this must exceed a budget that a
    // per-builtin-call-only implementation would fit.
    let src = "expect Map.member(4.0,\n\
               Map.insert(4.0, 4.0,\n\
               Map.insert(3.0, 3.0,\n\
               Map.insert(2.0, 2.0,\n\
               Map.insert(1.0, 1.0, Map.empty())))))\n";
    let out = budgeted(src, 15);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));

    // A realistic budget still completes the same operation.
    let out = budgeted(src, 100);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn map_bulk_construction_and_iteration_charge_their_entries() {
    // The three top-level lists cost 19 container-construction steps and fit
    // the 20-step load budget. The expect then gets a fresh budget: a
    // per-call-only implementation would fit its three Map calls, but
    // fromList's input/sort and values/toList's materialized entries cannot.
    let src = "let pairs = [(8.0, 8.0), (7.0, 7.0), (6.0, 6.0), (5.0, 5.0), \
                           (4.0, 4.0), (3.0, 3.0), (2.0, 2.0), (1.0, 1.0)]\n\
               let expected = [(1.0, 1.0), (2.0, 2.0), (3.0, 3.0), (4.0, 4.0), \
                               (5.0, 5.0), (6.0, 6.0), (7.0, 7.0), (8.0, 8.0)]\n\
               let values = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]\n\
               expect (\n\
                 let map = Map.fromList(pairs) in\n\
                 (Map.values(map), Map.toList(map)) == (values, expected)\n\
               )\n";
    let out = budgeted(src, 20);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));

    let out = budgeted(src, 200);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn map_searches_charge_key_comparisons() {
    // Build without fromList so its sort preflight is not what this test
    // measures. Repeated binary searches would fit under call-only
    // accounting, but their key comparisons must exhaust the fresh expect
    // budget.
    let src = "let map = Map.empty()\n\
                 |> Map.insert(1.0, true) |> Map.insert(2.0, true)\n\
                 |> Map.insert(3.0, true) |> Map.insert(4.0, true)\n\
                 |> Map.insert(5.0, true) |> Map.insert(6.0, true)\n\
                 |> Map.insert(7.0, true) |> Map.insert(8.0, true)\n\
               expect List.all((_) => Map.member(8.0, map), List.range(32.0))\n";
    let out = budgeted(src, 100);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));

    let out = budgeted(src, 500);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn map_string_searches_charge_compared_bytes() {
    // The map is built during def loading without comparing keys. The
    // expect's lookup compares two strings whose common prefix is long:
    // charging merely one step per comparison would let this fit.
    let prefix = "a".repeat(4096);
    let src = format!(
        "let map = Map.insert(\"{prefix}x\", true, Map.empty())\n\
         expect Map.member(\"{prefix}y\", map) == false\n"
    );
    let out = budgeted(&src, 100);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected the long string-key comparison to exceed the budget");
    };
    assert!(err.message.contains("step budget"), "unexpected: {err:?}");

    let out = budgeted(&src, 10_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn map_from_list_preflights_string_comparison_bytes() {
    // Sorting and duplicate folding both compare keys. Preflight their
    // conservative byte-work bound before the first potentially long
    // comparison, then charge the actual work only once on success.
    let prefix = "a".repeat(4096);
    let src = format!(
        "expect Map.values(Map.fromList(\
         [(\"{prefix}y\", 2.0), (\"{prefix}x\", 1.0)])) == [1.0, 2.0]\n"
    );
    let out = budgeted(&src, 100);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected Map.fromList preflight to exceed the budget");
    };
    assert!(err.message.contains("step budget"), "unexpected: {err:?}");

    let out = budgeted(&src, 30_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

/// `Map.groupBy` refuses on the bound for its sort, not the work done: this
/// budget covers the real work (two 4 KB comparisons) but not the bound (five).
#[test]
fn map_group_by_preflights_its_sort() {
    let prefix = "a".repeat(4096);
    let src = format!("expect Map.size(Map.groupBy((k) => k, [\"{prefix}y\", \"{prefix}x\"])) == 2.0\n");
    let out = budgeted(&src, 15_000);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected the sort preflight to exceed the budget");
    };
    assert!(err.message.contains("step budget"), "unexpected: {err:?}");
    assert!(matches!(budgeted(&src, 30_000)[0].outcome, ExpectOutcome::Pass));
}

/// The smallest budget under which `expect` passes for `value`. Fuel is
/// deterministic, so this is the exact cost of building `value`. The
/// trailing pad outweighs every preflight ceiling here (the 6.8k sort's is
/// ~180k), so the binding bound is always the actual charge.
fn min_budget(defs: &str, value: &str) -> u64 {
    let src =
        format!("{defs}\nexpect (let m = {value} in let pad = List.range(250000.0) in true)\n");
    let passes = |budget| matches!(budgeted(&src, budget)[0].outcome, ExpectOutcome::Pass);
    let (mut lo, mut hi) = (0u64, 10_000_000u64);
    assert!(passes(hi), "{value} should fit the largest budget");
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if passes(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Fuel charged by applying `op` (a pipeline step) to `setup`'s value.
fn op_cost(defs: &str, setup: &str, op: &str) -> u64 {
    let cost = min_budget(defs, &format!("({setup}) |> {op}")) - min_budget(defs, setup);
    // Zero would mean a setup preflight, not the op, set both budgets.
    assert!(cost > 0, "{op} measured nothing");
    cost
}

const MAP_DEFS: &str = "let sorted = (n) => List.range(n) |> List.map((i) => (i, i))";

/// Per-call overhead of a Map builtin: replacing the value in a one-entry
/// map does 1 comparison and writes 1 entry.
fn map_call_overhead() -> u64 {
    op_cost(
        MAP_DEFS,
        "Map.insert(0.0, 0.0, Map.empty())",
        "Map.insert(0.0, 1.0)",
    ) - 2
}

#[test]
fn map_updates_charge_comparisons_plus_the_nodes_they_write() {
    let call = map_call_overhead();
    // A full 16-entry leaf takes a 17th key: 4 comparisons, then the
    // split writes both halves (17) and a new two-child root (2).
    let split = op_cost(
        MAP_DEFS,
        "Map.fromList(sorted(16.0))",
        "Map.insert(16.0, 0.0)",
    );
    assert_eq!(split, call + 4 + 17 + 2);
    // Leaves 9 + 8; removing 16 underfills the right leaf, which borrows
    // from the left: 4 comparisons; donor 8 + borrower 8 + root 2.
    let borrow = op_cost(MAP_DEFS, "Map.fromList(sorted(17.0))", "Map.remove(16.0)");
    assert_eq!(borrow, call + 4 + 8 + 8 + 2);
    // Leaves 8 + 8; removing 16 merges them: 4 comparisons; the merged
    // leaf (15) plus the one-child root (1) that then collapses.
    let merge = op_cost(
        MAP_DEFS,
        "Map.fromList(sorted(17.0)) |> Map.remove(0.0)",
        "Map.remove(16.0)",
    );
    assert_eq!(merge, call + 4 + 15 + 1);
}

#[test]
fn map_bulk_build_charges_entries_sort_and_internal_nodes() {
    let call = map_call_overhead();
    for n in [16usize, 17, 300] {
        // The sort's comparison count on this (already sorted) input, as
        // `Map.fromList` will run it; numeric keys cost 1 unit each.
        let mut sort = 0u64;
        let mut keys: Vec<f64> = (0..n).map(|i| i as f64).collect();
        keys.sort_by(|a, b| {
            sort += 1;
            a.partial_cmp(b).unwrap()
        });
        let dedup = n as u64 - 1;
        // Internal nodes written by the bulk build: none for one leaf, the
        // root's 2 children at 17, 19 leaves + a 2-child root at 300.
        let internal = match n {
            16 => 0,
            17 => 2,
            _ => 19 + 2,
        };
        let cost = op_cost(MAP_DEFS, &format!("sorted({n}.0)"), "Map.fromList");
        assert_eq!(cost, call + n as u64 + sort + dedup + internal, "n = {n}");
    }
}

#[test]
fn map_internal_separators_charge_compared_string_bytes() {
    let call = map_call_overhead();
    // 17 keys sharing a 1000-byte prefix: leaves "a".."i" + "j".."q".
    // Finding "q" compares against separator "j", then 3 leaf keys; each
    // comparison costs the shorter key's length + 1 = 1002.
    let prefix = "a".repeat(1000);
    let keys: Vec<String> = ('a'..='q')
        .map(|c| format!("(\"{prefix}{c}\", 0.0)"))
        .collect();
    let setup = format!("Map.fromList([{}])", keys.join(", "));
    let probe = format!("Map.member(\"{prefix}q\")");
    let member = op_cost("", &setup, &probe) - call;
    assert_eq!(member, 4 * 1002);
}

#[test]
fn large_map_updates_charge_the_path_not_the_map() {
    // The old flat-vector copy charged ~6800 per update; the tree charges
    // its root-to-leaf path (depth 4 here).
    let cost = op_cost(
        MAP_DEFS,
        "Map.fromList(sorted(6800.0))",
        "Map.insert(3.5, 0.0)",
    );
    assert!(cost < 100, "insert into 6.8k entries cost {cost}");
    let cost = op_cost(MAP_DEFS, "Map.fromList(sorted(6800.0))", "Map.remove(3.0)");
    assert!(cost < 100, "remove from 6.8k entries cost {cost}");
}

#[test]
fn maps_with_different_edit_histories_are_equal() {
    // Different insert/remove orders build different tree shapes; equality
    // and display compare entries in key order.
    let src = "let up = List.range(300.0) |> List.fold((m, k) => Map.insert(k, k, m), Map.empty())\n\
               let down = List.range(600.0) |> List.reverse\n\
                 |> List.fold((m, k) => Map.insert(k, k, m), Map.empty())\n\
                 |> (m) => List.range(300.0) |> List.fold((acc, k) => Map.remove(k + 300.0, acc), m)\n\
               expect up == down\n";
    let out = reports(src);
    assert!(
        matches!(out[0].outcome, ExpectOutcome::Pass),
        "{:?}",
        out[0].outcome
    );
}

#[test]
fn text_join_doubling_cannot_amplify_past_the_budget() {
    // The string flavor of the same amplifier: join("", [s, s]) doubles s.
    let src = "let d = (s) => Text.join(\"\", [s, s])\n\
               expect d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(d(\"ab\"\
)))))))))))))))))))))))))) == \"\"\n";
    let out = budgeted(src, 10_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
}

#[test]
fn string_interpolation_doubling_cannot_amplify_past_the_budget() {
    let src = r#"
let grow = (s, _) => $"{s}{s}"
expect List.fold(grow, "x", List.range(26.0)) == ""
"#;
    let out = budgeted(src, 10_000);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected interpolation growth to exceed the budget");
    };
    assert!(err.message.contains("step budget"), "unexpected: {err:?}");
}

#[test]
fn container_construction_is_charged() {
    // The depth-amplifier probe: a fold whose body is a NESTED LITERAL adds
    // ~5 levels of value depth per single call charge — under per-call-only
    // charging this passes a 4k budget (~2k call charges for 1000
    // iterations) while building 5000 levels deep. Container-construction
    // charges (~5k more) must trip it — the arithmetic behind the
    // run_expects_budgeted stack contract (value depth ≤ budget).
    let src = "let deep = List.range(1000.0) |> List.fold((acc, x) => [[[[[acc]]]]], [0.0])\n\
               expect List.length(deep) == 1.0\n";
    let failure = functor_lang::run_expects_budgeted(&lower(src), &mut NoHost, Some(4_000))
        .err()
        .expect("the def-load fold should exceed the budget");
    assert!(failure.error.message.contains("step budget"));
}

#[test]
fn structural_equality_is_charged_by_size() {
    // A single `==` on a large value is O(size) work no call charge sees:
    // comparing a 500-element list 50 times is ~25k comparison nodes on a
    // trivial call count, so only the equality charge can trip this.
    let src = "let xs = List.range(500.0)\n\
               let f = (x) => if xs == xs then 1.0 else 0.0\n\
               expect (List.range(50.0) |> List.map(f) |> List.length) == 0.0\n";
    let out = budgeted(src, 5_000);
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)));
}

#[test]
fn def_load_is_budgeted_too() {
    let src = "let table = List.range(100000.0)\nexpect 1.0 == 1.0\n";
    let failure = functor_lang::run_expects_budgeted(&lower(src), &mut NoHost, Some(1_000))
        .err()
        .expect("def load should exceed the budget");
    assert!(
        failure.error.message.contains("step budget"),
        "unexpected message: {}",
        failure.error.message
    );
}

#[test]
fn unbudgeted_run_expects_is_unbounded() {
    let src = "let sum = (n) => List.range(n) |> List.fold((acc, x) => acc + x, 0.0)\n\
               expect sum(10000.0) == 49995000.0\n";
    let out = reports(src);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

// ------------------------------------------------- deep values must not crash

#[test]
fn deep_values_are_safe_under_the_documented_stack_contract() {
    // A fold wrapping `[acc]` per step builds value DEPTH iteratively —
    // ~50k levels here, far past any recursion limit. The run_expects_budgeted
    // stack contract: a budgeted run can't build deeper than its budget, so
    // in-process embedders run it on a worker whose stack covers the budget
    // (~100 B/level). This test IS that embedding: budget 500k on a worker
    // with a 256MB stack — build, compare (iterative value_eq, both the
    // passing and the Display-rendered failing case), and the deep value's
    // DROP (recursive, hence the contract) must all complete. On the default
    // 2MB test-thread stack the drop alone aborted the process.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let src = "let nest = List.range(50000.0) |> List.fold((acc, x) => [acc], [0.0])\n\
                       expect nest == nest\n\
                       expect nest == [1.0]\n";
            let out = functor_lang::run_expects_budgeted(&lower(src), &mut NoHost, Some(500_000))
                .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message));
            assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
            let ExpectOutcome::Fail(Some(cmp)) = &out[1].outcome else {
                panic!("expected a decomposed failure");
            };
            // The rendering really is the ~50k-deep value, not a truncation.
            assert!(cmp.lhs.starts_with("[[[["));
            assert!(cmp.lhs.len() > 100_000);
        })
        .expect("spawn worker")
        .join()
        .expect("deep-value worker must complete without overflowing");
}

// ---------------------------------------------------- inert in the game loop

#[test]
fn run_never_evaluates_expects() {
    // The expect would error at runtime (no arm matches 1); `run` must not
    // notice — expects are test-tooling-only.
    let src = "type Shape = | Circle(radius: float)\n\
               let area = (s: Shape) => match s with | Circle(r) => r\n\
               expect area(1.0) == 1.0\n\
               let main = () => 42.0\n";
    let record = functor_lang::run(&lower(src), Tracing::Off)
        .unwrap_or_else(|failure| panic!("run should ignore expects: {}", failure.error.message));
    match record.outcome {
        functor_lang::RunOutcome::Main(value) => assert_eq!(value.to_string(), "42"),
        functor_lang::RunOutcome::Bindings(_) => panic!("expected a main outcome"),
    }
}

#[test]
fn session_load_never_evaluates_expects() {
    let src = "let x = 1.0\nexpect x == 2.0\n";
    let session = functor_lang::Session::load(&lower(src), &mut NoHost)
        .unwrap_or_else(|failure| panic!("load should ignore expects: {}", failure.error.message));
    assert!(session.global("x").is_some());
}

#[test]
fn session_load_only_evaluates_the_kept_defs() {
    // Only `a` and `c` are evaluated; `b` (a host call `NoHost` lacks) is not.
    let src = "let a = 1.0\nlet b = List.head([])\nlet c = a + 1.0\n";
    let keep = |name: &str| name != "b";
    let session = functor_lang::Session::load_only(&lower(src), &keep, &mut NoHost)
        .unwrap_or_else(|failure| panic!("load_only: {}", failure.error.message));
    assert_eq!(
        session.global("c").map(|v| v.to_string()),
        Some("2".to_string())
    );
    assert!(session.global("b").is_none());
}

/// `expect` reports for `src` loaded as a project (bundled `Option` etc.).
fn project_reports(src: &str) -> Vec<functor_lang::ExpectReport> {
    let project = functor_lang::project::load_single_source("game", src)
        .unwrap_or_else(|e| panic!("project should load: {}", e.message));
    functor_lang::run_expects(&project.module, &mut NoHost)
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
}

#[test]
fn map_update_keys_size_and_fold() {
    let src = r#"
let m = Map.fromList([("b", 2.0), ("a", 1.0), ("c", 3.0)])
let bump = (o: Option.t<float>) => Option.Some(Option.defaultValue(0.0, o) + 10.0)
let drop = (o: Option.t<float>) => Option.None
// update: modify, insert when absent, remove, and removing an absent key
expect Map.update("a", bump, m) == Map.fromList([("a", 11.0), ("b", 2.0), ("c", 3.0)])
expect (Map.update("z", bump, m) |> Map.get("z")) == Option.Some(10.0)
expect Map.update("b", drop, m) == Map.fromList([("a", 1.0), ("c", 3.0)])
expect Map.update("z", drop, m) == m
expect (m |> Map.update("a", bump)) != m
// keys and size, in canonical order
expect Map.keys(m) == ["a", "b", "c"]
expect Map.size(m) == 3.0
expect Map.size(Map.empty()) == 0.0
expect Map.keys(Map.empty()) == []
// fold visits (key, value) in key order
expect Map.fold((acc, k, v) => Text.concat(acc, k), "", m) == "abc"
expect Map.fold((acc, _, v) => acc + v, 0.0, m) == 6.0
// across a multi-level tree
let big = List.range(300.0) |> List.map((i) => (i, i)) |> Map.fromList
expect Map.fold((acc, k, _) => if k == acc then acc + 1.0 else -1.0, 0.0, big) == 300.0
expect Map.size(List.range(300.0) |> List.fold((acc, k) => Map.update(k, drop, acc), big)) == 0.0
"#;
    let out = project_reports(src);
    assert_eq!(out.len(), 13);
    for (i, report) in out.iter().enumerate() {
        assert!(
            matches!(report.outcome, ExpectOutcome::Pass),
            "expect {i}: {:?}",
            report.outcome
        );
    }
}

#[test]
fn map_update_rejects_a_non_option_result() {
    let src = "expect Map.size(Map.update(1.0, (o) => 5.0, Map.empty())) == 1.0\n";
    let out = project_reports(src);
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected a runtime error, got {:?}", out[0].outcome);
    };
    assert!(
        err.message.contains("Option.Some(value) or Option.None"),
        "{}",
        err.message
    );
}

#[test]
fn map_fold_and_update_charge_their_calls() {
    // Fold charges per entry (each callback call), uniformly.
    let fold = |n: usize| {
        let setup = format!("Map.fromList(sorted({n}.0))");
        op_cost(MAP_DEFS, &setup, "Map.fold((acc, k, v) => acc, 0.0)")
    };
    let per_entry = fold(17) - fold(16);
    assert!(per_entry >= 1);
    assert_eq!(fold(300) - fold(16), 284 * per_entry);
    // Update charges exactly what insert (a write) or member (no write)
    // would, plus its one callback call, at any map size.
    let mut extras = Vec::new();
    for n in [16, 6800] {
        let setup = format!("Map.fromList(sorted({n}.0))");
        let cost = |op: &str| op_cost(MAP_DEFS, &setup, op);
        extras.push(cost("Map.update(3.0, (o) => o)") - cost("Map.insert(3.0, 3.0)"));
        extras.push(cost("Map.update(3.5, (o) => o)") - cost("Map.member(3.5)"));
    }
    assert!(extras.iter().all(|e| *e == 1), "{extras:?}");
}

/// `failed_condition` names the first false `&&` operand, with its sides.
#[test]
fn failed_condition_finds_the_false_operand() {
    let src = "let small = (m) => m.a < 5.0\n\
               let simple = (m) => m.a > 0.0 && m.a < 5.0 && m.b == 1.0\n\
               let bound = (m) => (let twice = m.a * 2.0 in small(m) && twice > 100.0)\n\
               let either = (m) => m.a > 100.0 || m.b == 9.0\n";
    let session = functor_lang::Session::load(&lower(src), &mut NoHost).ok().unwrap();
    let ask = |name: &str, model: &str| {
        let model = functor_lang::Session::load(&lower(&format!("let m = {model}\n")), &mut NoHost)
            .ok()
            .unwrap()
            .global("m")
            .unwrap();
        session.failed_condition(name, vec![model], &mut NoHost).map(|failed| {
            let sides = failed.sides.map(|(lhs, op, rhs)| format!("{lhs} {op} {rhs}"));
            (src[failed.span.start..failed.span.end].to_string(), sides)
        })
    };
    let found = |text: &str, sides: Option<&str>| Some((text.to_string(), sides.map(String::from)));
    assert_eq!(ask("simple", "{ a: 7.0, b: 1.0 }"), found("m.a < 5.0", Some("7 < 5")));
    assert_eq!(ask("simple", "{ a: 1.0, b: 2.0 }"), found("m.b == 1.0", Some("2 == 1")));
    assert_eq!(ask("simple", "{ a: 1.0, b: 1.0 }"), None);
    assert_eq!(ask("bound", "{ a: 7.0, b: 1.0 }"), found("small(m)", None));
    assert_eq!(ask("bound", "{ a: 1.0, b: 1.0 }"), found("twice > 100.0", Some("2 > 100")));
    assert_eq!(ask("either", "{ a: 1.0, b: 1.0 }"), found("m.a > 100.0 || m.b == 9.0", None));
    assert_eq!(ask("simple", "{ b: 1.0 }"), None, "an error names no condition");
}

/// Every expect in `src` passes (loaded as a project, so `Option` exists).
fn assert_all_pass(src: &str, count: usize) {
    let out = project_reports(src);
    assert_eq!(out.len(), count);
    for (i, report) in out.iter().enumerate() {
        assert!(
            matches!(report.outcome, ExpectOutcome::Pass),
            "expect {i}: {:?}",
            report.outcome
        );
    }
}

/// The message of the runtime error the single expect in `src` raises.
fn expect_error(src: &str) -> String {
    let out = project_reports(src);
    match &out[0].outcome {
        ExpectOutcome::Error(err) => err.message.clone(),
        other => panic!("expected a runtime error for {src}, got {other:?}"),
    }
}

#[test]
fn list_min_by_partition_cons_and_set() {
    let src = r#"
let xs = [3.0, 1.0, 2.0, 1.0]
let pts = [{ id: "a", d: 2.0 }, { id: "b", d: 1.0 }, { id: "c", d: 1.0 }]
let nan = 0.0 / 0.0
// minBy: empty is None, ties go to the first, NaN keys lose to numbers
expect List.minBy((p) => p.d, []) == Option.None
expect (pts |> List.minBy((p) => p.d) |> Option.map((p) => p.id)) == Option.Some("b")
expect (xs |> List.minBy((x) => 0.0 - x)) == Option.Some(3.0)
expect ([1.0, 2.0] |> List.minBy((x) => if x == 1.0 then nan else x)) == Option.Some(2.0)
expect ([1.0, 2.0] |> List.minBy((x) => nan)) == Option.Some(1.0)
// ... so it is exactly sortBy |> head
expect (pts |> List.minBy((p) => p.d)) == (pts |> List.sortBy((p) => p.d) |> List.head)
// partition: (accepted, rejected), both in order
expect (xs |> List.partition((x) => x < 2.0)) == ([1.0, 1.0], [3.0, 2.0])
expect List.partition((x) => x > 0.0, []) == ([], [])
expect (xs |> List.partition((x) => true)) == (xs, [])
// cons prepends
expect (xs |> List.cons(9.0)) == [9.0, 3.0, 1.0, 2.0, 1.0]
expect List.cons("a", []) == ["a"]
// set replaces in place; out of range (either side) is unchanged
expect (xs |> List.set(1.0, 7.0)) == [3.0, 7.0, 2.0, 1.0]
expect (xs |> List.set(0.0, 7.0) |> List.set(3.0, 8.0)) == [7.0, 1.0, 2.0, 8.0]
expect (xs |> List.set(4.0, 7.0)) == xs
expect (xs |> List.set(-1.0, 7.0)) == xs
expect List.set(0.0, 1.0, []) == []
// the input list is not mutated
expect (let ys = List.set(0.0, 5.0, xs) in xs) == [3.0, 1.0, 2.0, 1.0]
"#;
    assert_all_pass(src, 17);
}

#[test]
fn map_map_text_repeat_pad_left_and_math() {
    let src = r#"
let m = Map.fromList([("b", 2.0), ("a", 1.0)])
// Map.map: fn(key, value), keys kept, value type may change
expect (m |> Map.map((k, v) => v * 10.0)) == Map.fromList([("a", 10.0), ("b", 20.0)])
expect (m |> Map.map((k, v) => Text.concat(k, Text.fromFloat(v))) |> Map.values) == ["a1", "b2"]
expect Map.size(Map.map((k, v) => v, Map.empty())) == 0.0
let big = List.range(300.0) |> List.map((i) => (i, i)) |> Map.fromList
expect (big |> Map.map((k, v) => v + 1.0)) == (List.range(300.0) |> List.map((i) => (i, i + 1.0)) |> Map.fromList)
// Text.repeat: count <= 0 is "", fractions truncate
expect ("ab" |> Text.repeat(3.0)) == "ababab"
expect Text.repeat(0.0, "x") == ""
expect Text.repeat(-2.0, "x") == ""
expect Text.repeat(2.9, "x") == "xx"
expect Text.repeat(5.0, "") == ""
// Text.padLeft: cycles a multi-char fill, never truncates, counts scalars
expect ("7" |> Text.padLeft(3.0, "0")) == "007"
expect ("abc" |> Text.padLeft(6.0, "xy")) == "xyxabc"
expect ("abcdef" |> Text.padLeft(3.0, " ")) == "abcdef"
expect ("abc" |> Text.padLeft(3.0, " ")) == "abc"
expect ("abc" |> Text.padLeft(-1.0, " ")) == "abc"
expect ("é" |> Text.padLeft(3.0, "·")) == "··é"
expect ("" |> Text.padLeft(2.5, "-")) == "--"
// Math.hypot / Math.log10
expect Math.hypot(3.0, 4.0) == 5.0
expect Math.hypot(-3.0, 4.0) == 5.0
expect Math.hypot(1.0 / 0.0, 0.0 / 0.0) == 1.0 / 0.0
expect Math.log10(1000.0) == 3.0
expect Math.log10(1.0) == 0.0
expect Math.log10(0.001) == -3.0
expect Math.log10(0.0) == -1.0 / 0.0
expect (let n = Math.log10(-1.0) in n != n)
"#;
    assert_all_pass(src, 24);
}

#[test]
fn map_group_by_and_get_or() {
    let src = r#"
let hits = [{ id: "b", n: 1.0 }, { id: "a", n: 2.0 }, { id: "b", n: 3.0 }, { id: "b", n: 3.0 }]
let ns = (hs) => hs |> List.map((h) => h.n)
let groups = hits |> Map.groupBy((h) => h.id)
// Keys in canonical order; each group in list order, repeats kept.
expect Map.keys(groups) == ["a", "b"]
expect (groups |> Map.map((_, hs) => ns(hs))) == Map.fromList([("a", [2.0]), ("b", [1.0, 3.0, 3.0])])
// The same elements in another order group differently, but key alike.
expect (hits |> List.reverse |> Map.groupBy((h) => h.id) |> Map.map((_, hs) => ns(hs)) |> Map.toList)
  == [("a", [2.0]), ("b", [3.0, 3.0, 1.0])]
expect ([3.0, 1.0, 2.0, 4.0] |> Map.groupBy((n) => n < 3.0) |> Map.toList) == [(false, [3.0, 4.0]), (true, [1.0, 2.0])]
expect Map.groupBy((x) => x, []) == Map.empty()
// -0 and 0 are one key.
expect ([-0.0, 0.0] |> Map.groupBy((x) => x) |> Map.size) == 1.0
// A multi-level tree: 300 groups of 3, each in order.
let many = List.range(900.0) |> Map.groupBy((i) => Math.mod(i, 300.0))
expect Map.size(many) == 300.0
expect (many |> Map.toList |> List.all((p) => let (k, g) = p in g == [k, k + 300.0, k + 600.0]))
// It is the fold it replaces.
let byFold = (key, xs) =>
  xs |> List.fold((m, x) => m |> Map.update(key(x), (o) => Option.Some(List.append([x], o |> Option.defaultValue([])))), Map.empty())
expect many == byFold((i) => Math.mod(i, 300.0), List.range(900.0))
// getOr: the binding, or the fallback; a stored None is still a binding.
expect (Map.fromList([("a", 1.0)]) |> Map.getOr("a", 9.0)) == 1.0
expect (Map.fromList([("a", 1.0)]) |> Map.getOr("b", 9.0)) == 9.0
expect (Map.empty() |> Map.getOr("b", [])) == []
expect (Map.fromList([(1.0, Option.None)]) |> Map.getOr(1.0, Option.Some(2.0))) == Option.None
"#;
    assert_all_pass(src, 13);
}

#[test]
fn map_group_by_and_get_or_reject_bad_keys() {
    let nan = "let nan = 0.0 / 0.0\n";
    for (expr, needle) in [
        ("Map.groupBy((x) => x, [1.0, nan]) == Map.empty()", "Map.groupBy keys must be finite; got NaN"),
        ("Map.groupBy((x) => x, [1.0, nan]) == Map.empty()", "at element 1"),
        ("Map.size(Map.groupBy((p) => (let (k, _) = p in k), [([1.0], 1.0)])) == 1.0", "got a list at element 0"),
        // An under-applied callback answers a function, not a key.
        ("(let f: unknown = (a, b) => a in Map.size(Map.groupBy(f, [1.0]))) == 1.0", "Map.groupBy keys must be"),
        ("Map.getOr(nan, 0.0, Map.empty()) == 0.0", "Map.getOr keys must be finite; got NaN"),
        ("(let k: unknown = [1.0] in Map.getOr(k, 0.0, Map.empty())) == 0.0", "Map.getOr keys must be bools"),
    ] {
        let message = expect_error(&format!("{nan}expect {expr}"));
        assert!(message.contains(needle), "for {expr}: {message}");
    }
}

/// The spatial-bucket example in `Map.groupBy`'s docs runs, and finds exactly
/// what testing every object finds: across cell edges, below zero, and at
/// exactly the radius.
#[test]
fn documented_spatial_buckets_match_brute_force() {
    let docs = include_str!("../stdlib/map.funi");
    let example: String = docs
        .lines()
        .skip_while(|line| *line != "/// ```functor")
        .skip(1)
        .take_while(|line| *line != "/// ```")
        .map(|line| format!("{}\n", line.trim_start_matches("///")))
        .collect();
    assert!(example.contains("let near ="), "example not found: {example}");
    let src = format!(
        "{example}\n\
         let things = List.range(441.0) |> List.map((i) =>\n\
         \x20 {{ id: i, x: Math.mod(i, 21.0) / 2.0 - 5.0, z: Math.floor(i / 21.0) / 2.0 - 5.0 }})\n\
         let ids = (ts) => ts |> List.map((t) => t.id) |> List.sortBy((i) => i)\n\
         let cells = byCell(things)\n\
         let brute = (x, z) => things |> List.filter((t) => Math.hypot(t.x - x, t.z - z) <= radius)\n\
         expect things |> List.all((t) => ids(near(t.x, t.z, cells)) == ids(brute(t.x, t.z)))\n\
         expect things |> List.any((t) => t.x < 0.0 && List.length(near(t.x, t.z, cells)) == 49.0)\n\
         expect near(500.0, 500.0, cells) == []\n\
         // Just below zero, where rounding makes the distance exactly the radius.\n\
         expect List.length(near(-1.0e-16, 0.0, byCell([{{ id: 0.0, x: radius, z: 0.0 }}]))) == 1.0\n"
    );
    assert_all_pass(&src, 4);
}

#[test]
fn math_hypot_does_not_overflow_in_the_middle() {
    // 1e200 has no literal form; build it. A result past f64::MAX is still inf.
    let src = "let big = Math.pow(10.0, 200.0)\n\
               expect Math.abs(Math.hypot(big, big) / big - Math.sqrt(2.0)) < 0.0000001\n\
               expect Math.sqrt(big * big + big * big) == 1.0 / 0.0\n\
               let huge = Math.pow(10.0, 308.0) * 1.5\n\
               expect Math.hypot(huge, huge) == 1.0 / 0.0\n";
    assert_all_pass(src, 3);
}

#[test]
fn new_list_and_text_builtins_reject_caller_bugs() {
    for (src, needle) in [
        ("expect List.minBy((x) => \"k\", [1.0]) == Option.None", "List.minBy key must return a number"),
        ("expect List.partition((x) => 1.0, [1.0]) == ([], [])", "List.partition predicate must return a bool"),
        ("expect List.set(0.5, 1.0, [1.0]) == [1.0]", "List.set needs a whole, finite index"),
        ("expect List.set(1.0 / 0.0, 1.0, [1.0]) == [1.0]", "List.set needs a whole, finite index"),
        ("expect Text.repeat(0.0 / 0.0, \"x\") == \"\"", "Text.repeat needs a finite count up to 1000000"),
        ("expect Text.repeat(2000000.0, \"x\") == \"\"", "Text.repeat needs a finite count up to 1000000"),
        // No fuel here (as in a game tick): the result cap is what refuses.
        (
            "expect Text.repeat(1000000.0, Text.repeat(1000.0, \"x\")) == \"\"",
            "Text.repeat result would be 1000000000 bytes, over the 4000000-byte limit",
        ),
        ("expect Text.padLeft(3.0, \"\", \"a\") == \"a\"", "Text.padLeft needs a non-empty fill string"),
        ("expect Text.padLeft(1.0 / 0.0, \" \", \"a\") == \"a\"", "Text.padLeft needs a finite width up to 1000000"),
    ] {
        let message = expect_error(src);
        assert!(message.contains(needle), "for {src}: {message}");
    }
}

#[test]
fn new_growth_builtins_charge_their_output() {
    let defs = "let xs = (n) => List.range(n)";
    // Text.repeat / padLeft pay per output byte / padding scalar.
    let repeat = |n: u64| op_cost(defs, "\"ab\"", &format!("Text.repeat({n}.0)"));
    assert_eq!(repeat(1000) - repeat(10), 2 * 990);
    let pad = |n: u64, fill: &str| {
        op_cost(defs, "\"ab\"", &format!("Text.padLeft({n}.0, \"{fill}\")"))
    };
    assert_eq!(pad(1000, "-") - pad(10, "-"), 990);
    // A multi-byte fill pays its bytes: "·é" is 4 bytes per 2 scalars.
    assert_eq!(pad(1002, "·é") - pad(10, "·é"), 2 * 992);
    assert_eq!(pad(1003, "·é") - pad(1002, "·é"), 2);
    // Map.map pays per entry even when its callback is under-applied (a
    // partial costs nothing to make).
    let mapped = |n: u64, f: &str| {
        op_cost(defs, &format!("Map.fromList(xs({n}.0) |> List.map((i) => (i, i)))"), &format!("Map.map({f})"))
    };
    assert!(mapped(300, "(a, b, c) => a") - mapped(16, "(a, b, c) => a") >= 284);
    // Map.groupBy pays per element for its clone, its key call, and the two
    // key comparisons that sort and gather it (by the byte for strings).
    let grouped = |n: u64, f: &str| op_cost(defs, &format!("xs({n}.0)"), &format!("Map.groupBy({f})"));
    assert_eq!(grouped(1000, "(x) => 0.0") - grouped(10, "(x) => 0.0"), 4 * 990);
    let long = "x".repeat(100);
    let (short, long) = (grouped(100, "(x) => \"x\""), grouped(100, &format!("(x) => \"{long}\"")));
    assert_eq!(long - short, 2 * 99 * 99);
    // Map.getOr costs what Map.member does: the search alone.
    let table = "Map.fromList(xs(300.0) |> List.map((i) => (i, i)))";
    assert_eq!(op_cost(defs, table, "Map.getOr(3.5, 0.0)"), op_cost(defs, table, "Map.member(3.5)"));
    // cons and an in-range set copy the list: cost grows by one per element.
    let cons = |n: u64| op_cost(defs, &format!("xs({n}.0)"), "List.cons(0.0)");
    assert_eq!(cons(1000) - cons(10), 990);
    let set = |n: u64| op_cost(defs, &format!("xs({n}.0)"), "List.set(0.0, 1.0)");
    assert_eq!(set(1000) - set(10), 990);
}
