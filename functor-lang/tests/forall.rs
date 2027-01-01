//! `expect forall` property tests: parsing (contextual `forall`), checking
//! (List or Gen.t sources, binder types), and running (edges first, seeded
//! samples, List exhaustiveness, counterexamples, determinism).

use functor_lang::project::{load_sources_with_prelude, Project};
use functor_lang::{ExpectOutcome, ExpectReport, NoHost};
use std::path::PathBuf;

fn project(src: &str) -> Project {
    load_sources_with_prelude(vec![(PathBuf::from("game.fun"), src.to_string())], &[])
        .unwrap_or_else(|e| panic!("should load: {}", e.message))
}

fn reports(src: &str) -> Vec<ExpectReport> {
    let project = project(src);
    let diags = project.check();
    assert!(diags.is_empty(), "should check: {:?}", diags.iter().map(|d| &d.message).collect::<Vec<_>>());
    functor_lang::run_expects(&project.module, &mut NoHost)
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
}

fn check_errors(src: &str) -> Vec<String> {
    project(src).check().into_iter().map(|d| d.message).collect()
}

#[test]
fn a_holding_property_passes() {
    let out = reports(
        "let clamp = (x: float): float => Math.max(0.0, Math.min(10.0, x))\n\
         expect forall (x in Gen.float(-100.0, 100.0)) => clamp(x) >= 0.0 && clamp(x) <= 10.0\n",
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass), "{:?}", out[0].outcome);
    assert!(out[0].counterexample.is_none());
}

#[test]
fn edges_run_first() {
    // `hi` is an edge, so the bound itself is the counterexample — no
    // sampling luck needed.
    let out = reports("expect forall (x in Gen.float(0.0, 10.0)) => x < 10.0\n");
    let ExpectOutcome::Fail(Some(cmp)) = &out[0].outcome else {
        panic!("expected a decomposed failure, got {:?}", out[0].outcome);
    };
    assert_eq!((cmp.lhs.as_str(), cmp.rhs.as_str()), ("10", "10"));
    assert_eq!(out[0].counterexample.as_deref(), Some("x = 10"));
}

#[test]
fn samples_find_interior_failures_deterministically() {
    let src = "expect forall (x in Gen.float(0.0, 10.0)) => not(x > 4.0 && x < 4.5)\n";
    let first = reports(src);
    assert!(matches!(first[0].outcome, ExpectOutcome::Fail(None)));
    let case = first[0].counterexample.clone().expect("a counterexample");
    // Same seed, same case.
    assert_eq!(reports(src)[0].counterexample, Some(case));
}

#[test]
fn list_binders_are_exhaustive() {
    // The one failing element is found even though it is last.
    let out = reports("expect forall (s in [1.0, 2.0, 3.0, 4.0, 5.0]) => s < 5.0\n");
    assert_eq!(out[0].counterexample.as_deref(), Some("s = 5"));
    // Lists cross with gens, and names come back in binder order.
    let out = reports(
        "expect forall (n in Gen.int(-3.0, 3.0), s in [1.0, 2.0]) => n * s != -6.0\n",
    );
    assert_eq!(out[0].counterexample.as_deref(), Some("n = -3, s = 2"));
}

#[test]
fn an_empty_list_holds_vacuously() {
    let out = reports("let none : List<float> = []\nexpect forall (x in none) => x > 1.0\n");
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn int_and_bool_generators_stay_in_their_domain() {
    let out = reports(
        "expect forall (n in Gen.int(-2.5, 7.5)) => n == Math.floor(n) && n >= -2.0 && n <= 7.0\n\
         expect forall (b in Gen.bool) => b == true || b == false\n",
    );
    for report in &out {
        assert!(matches!(report.outcome, ExpectOutcome::Pass), "{:?} {:?}", report.outcome, report.counterexample);
    }
}

#[test]
fn a_plain_bool_failure_carries_the_case() {
    let out = reports("expect forall (x in [1.0, 0.0]) => List.nth(x, [9.0]) |> Option.isSome\n");
    // `List.nth(1.0, [9.0])` is None — a plain fail at the first case.
    assert!(matches!(out[0].outcome, ExpectOutcome::Fail(None)));
    assert_eq!(out[0].counterexample.as_deref(), Some("x = 1"));
}

#[test]
fn forall_stays_a_usable_name() {
    let out = reports("let forall = (x: float): bool => x > 0.0\nexpect forall(1.0)\n");
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass));
    assert!(out[0].counterexample.is_none());
}

#[test]
fn binders_are_typed_by_their_source() {
    let errors = check_errors("expect forall (s in [\"a\"]) => s > 1.0\n");
    assert!(errors.iter().any(|m| m.contains("got string")), "{errors:?}");
    let errors = check_errors("expect forall (x in 5.0) => x > 0.0\n");
    assert!(errors.iter().any(|m| m.contains("a `forall` source")), "{errors:?}");
}

#[test]
fn duplicate_binders_are_rejected() {
    let program = functor_lang::parse("expect forall (x in [1.0], x in [2.0]) => true\n")
        .expect("parses");
    let err = functor_lang::lower(program).expect_err("duplicate binder");
    assert!(err.message.contains("duplicate `forall` binder `x`"), "{}", err.message);
}

#[test]
fn a_source_cannot_see_the_binders() {
    let program = functor_lang::parse("expect forall (x in [1.0], y in [x]) => true\n")
        .expect("parses");
    assert!(functor_lang::lower(program).is_err());
}

// ------------------------------------------------- review regressions

fn unchecked(src: &str) -> Vec<ExpectReport> {
    // The plain CLI and the editors run expects WITHOUT the checker.
    functor_lang::run_expects(&project(src).module, &mut NoHost)
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
}

#[test]
fn a_malformed_gen_is_an_error_not_a_panic() {
    let out = unchecked("expect forall (x in Gen.Sampled(3.0, (s) => (1.0, s), (x) => [])) => true\n");
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected an error, got {:?}", out[0].outcome);
    };
    assert!(err.message.contains("edges must be a List"), "{}", err.message);
}

#[test]
fn every_binder_sees_its_edges_when_the_product_is_too_big() {
    // 2^8 edge combinations exceed the case count; `h` must still be true
    // in some case.
    let out = reports(
        "expect forall (a in Gen.bool, b in Gen.bool, c in Gen.bool, d in Gen.bool, \
         e in Gen.bool, f in Gen.bool, g in Gen.bool, h in Gen.bool) => not(h)\n",
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Fail(_)), "{:?}", out[0].outcome);
}

fn budgeted(src: &str, budget: u64) -> ExpectReport {
    functor_lang::run_expects_budgeted(&project(src).module, &mut NoHost, Some(budget))
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message))
        .remove(0)
}

#[test]
fn cases_are_charged_against_the_budget() {
    // A free body still costs a step per case, so the editor's budget bounds it.
    let src = "let xs = List.range(100.0)\nexpect forall (a in xs, b in xs) => true\n";
    let out = budgeted(src, 1_000);
    let ExpectOutcome::Error(err) = &out.outcome else {
        panic!("expected a budget error, got {:?}", out.outcome);
    };
    assert!(err.message.contains("step budget"), "{}", err.message);
    assert!(out.counterexample.is_none(), "running out of budget isn't a counterexample");
}

#[test]
fn an_oversized_list_product_is_refused() {
    let src = "let xs = List.range(1000.0)\nexpect forall (a in xs, b in xs) => false\n";
    let ExpectOutcome::Error(err) = &reports(src)[0].outcome else {
        panic!("expected an error");
    };
    assert!(err.message.contains("combinations"), "{}", err.message);
}

#[test]
fn reversed_bounds_stay_in_range() {
    let out = reports(
        "expect forall (x in Gen.float(10.0, 2.0)) => x >= 2.0 && x <= 10.0\n\
         expect forall (n in Gen.int(7.5, -2.5)) => n >= -2.0 && n <= 7.0\n",
    );
    for report in &out {
        assert!(matches!(report.outcome, ExpectOutcome::Pass), "{:?} {:?}", report.outcome, report.counterexample);
    }
}

// ------------------------------------------------- shrinking

fn case(src: &str) -> String {
    reports(src)[0].counterexample.clone().expect("a counterexample")
}

#[test]
fn a_failure_shrinks_to_a_simpler_case() {
    for (property, simplest) in [
        ("x in Gen.float(0.0, 1000.0)) => x <= 57.25", "x = 58"),
        ("x in Gen.float(0.0, 10.0)) => not(x > 4.0 && x < 4.5)", "x = 4.1"),
        ("x in Gen.float(-100.0, 100.0)) => x > -7.5", "x = -8"),
        ("n in Gen.int(-1000.0, 1000.0)) => n < 123.0", "n = 123"),
        // A range without 0 shrinks to the bound nearest it.
        ("x in Gen.float(2.5, 90.0)) => false", "x = 2.5"),
        ("n in Gen.int(-90.0, -3.0)) => false", "n = -3"),
        // Narrow ranges keep their own few decimals.
        ("x in Gen.float(0.0, 0.0005)) => x < 0.00013", "x = 0.0002"),
        ("x in Gen.float(2.0, 2.0)) => false", "x = 2"),
        // Fewer decimals win over nearer zero.
        ("x in Gen.float(0.0, 1.0)) => x < 0.2", "x = 1"),
        ("a in Gen.bool, n in Gen.int(0.0, 50.0)) => n < 20.0", "a = false, n = 20"),
        // `a` can only shrink once `b` has.
        ("a in Gen.int(0.0, 99.0), b in Gen.int(0.0, 99.0)) => b < 10.0 || a < b", "a = 10, b = 10"),
        // A list element stays; the generated value shrinks around it.
        ("scale in [0.5, 1.0], x in Gen.float(0.0, 40.0)) => x * scale <= 10.0", "scale = 0.5, x = 21"),
    ] {
        assert_eq!(case(&format!("expect forall ({property}\n")), simplest, "{property}");
    }
}

#[test]
fn the_report_is_the_shrunk_case() {
    let out = reports("expect forall (x in Gen.float(0.0, 1000.0)) => x * 2.0 <= 100.0\n");
    let ExpectOutcome::Fail(Some(cmp)) = &out[0].outcome else {
        panic!("expected a comparison, got {:?}", out[0].outcome);
    };
    assert_eq!((cmp.lhs.as_str(), out[0].counterexample.as_deref()), ("102", Some("x = 51")));
}

#[test]
fn shrinking_stays_on_the_same_failure() {
    // 0 also goes red, but by an error: another bug.
    let out = unchecked(
        "expect forall (n in Gen.int(-1.0, 90.0)) => (if n == 0.0 then n > \"a\" else n < 5.0)\n",
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Fail(_)), "{:?}", out[0].outcome);
    assert_eq!(out[0].counterexample.as_deref(), Some("n = 5"));
    // An error shrinks to where the same error starts.
    let out = unchecked(
        "expect forall (n in Gen.int(-1.0, 90.0)) => (if n >= 5.0 then n > \"a\" else n != 0.0)\n",
    );
    assert!(matches!(out[0].outcome, ExpectOutcome::Error(_)), "{:?}", out[0].outcome);
    assert_eq!(out[0].counterexample.as_deref(), Some("n = 5"));
}

#[test]
fn a_generator_can_name_its_own_simpler_values() {
    let gen = |shrink: &str| {
        format!(
            "let pair = Gen.Sampled([(8.0, 9.0)], (s) => ((8.0, 9.0), s), {shrink})\n\
             expect forall (p in pair) => (let (a, b) = p in a > b)\n"
        )
    };
    assert_eq!(case(&gen("(p) => []")), "p = (8, 9)");
    assert_eq!(case(&gen("(p) => if p == (1.0, 2.0) then [] else [(2.0, 1.0), (1.0, 2.0)]")), "p = (1, 2)");
    // A broken one doesn't hide the failure.
    assert_eq!(
        unchecked(&gen("(p) => 3.0"))[0].counterexample.as_deref(),
        Some("p = (8, 9) (shrinking stopped: a Gen's shrink must return a List)")
    );
    // One that never settles still ends.
    assert_eq!(case(&gen("(p) => [p]")), "p = (8, 9)");
}

#[test]
fn running_out_of_budget_keeps_the_simplest_case_so_far() {
    let src = "expect forall (n in Gen.int(0.0, 1000000.0)) => n < 777.0\n";
    let full = budgeted(src, 1_000_000);
    assert_eq!(full.counterexample.as_deref(), Some("n = 777"));
    let cut = budgeted(src, 150);
    assert!(matches!(cut.outcome, ExpectOutcome::Fail(_)), "{:?}", cut.outcome);
    assert!(cut.counterexample.is_some_and(|case| case != "n = 777"));
}

#[test]
fn a_simpler_case_that_exhausts_the_budget_is_not_the_failure() {
    let src = "expect forall (n in Gen.int(0.0, 100000000.0)) => List.length(List.range(n)) >= 0.0\n";
    let out = budgeted(src, 1_000_000);
    let ExpectOutcome::Error(err) = &out.outcome else {
        panic!("expected List.range's error, got {:?}", out.outcome);
    };
    assert!(err.message.contains("finite count"), "{}", err.message);
}

// ------------------------------------------------- lists

#[test]
fn list_generators_stay_in_their_domain() {
    let out = reports(
        "let digits = Gen.list(6.0, Gen.int(1.0, 9.0))\n\
         expect forall (xs in digits) => List.length(xs) <= 6.0 && List.all((x) => x >= 1.0 && x <= 9.0, xs)\n\
         expect forall (xs in Gen.list(0.0, Gen.bool)) => List.isEmpty(xs)\n\
         expect forall (xs in Gen.list(2.5, Gen.bool)) => List.length(xs) <= 2.0\n\
         expect forall (xs in digits) => List.length(xs) != 4.0\n",
    );
    for report in &out[..3] {
        assert!(matches!(report.outcome, ExpectOutcome::Pass), "{:?} {:?}", report.outcome, report.counterexample);
    }
    assert_eq!(out[3].counterexample.as_deref(), Some("xs = [1, 1, 1, 1]"), "samples vary in length");
}

#[test]
fn a_failing_list_shrinks_to_fewer_and_simpler_values() {
    let has = "let has = (x, xs) => List.any((y) => y == x, xs)\n\
               let dedup = (xs) => List.fold((out, x) => if has(x, out) then out else List.append(out, [x]), [], xs)\n";
    for (property, simplest) in [
        // Only one bad value matters.
        ("xs in Gen.list(8.0, Gen.int(-100.0, 100.0))) => List.all((x) => x < 37.0, xs)", "xs = [37]"),
        // A sort that drops duplicates: both must move together.
        ("xs in Gen.list(8.0, Gen.int(-100.0, 100.0))) => List.length(dedup(xs)) == List.length(xs)", "xs = [0, 0]"),
        // Random floats never repeat; the repeated edge does.
        ("xs in Gen.list(8.0, Gen.float(-100.0, 100.0))) => List.length(dedup(xs)) == List.length(xs)", "xs = [0, 0]"),
        ("xs in Gen.list(12.0, Gen.bool)) => List.length(List.filter((b) => b, xs)) < 3.0", "xs = [true, true, true]"),
        // Out of order, somewhere in a longer list.
        ("xs in Gen.list(10.0, Gen.int(0.0, 50.0))) => List.sortBy((x) => x, xs) == xs", "xs = [1, 0]"),
        // Which values go matters: the middle, not the ends.
        ("xs in Gen.list(20.0, Gen.int(0.0, 100.0))) => List.length(xs) < 3.0 || Option.defaultValue(0.0, List.head(xs)) <= Option.defaultValue(0.0, List.last(xs))", "xs = [1, 0, 0]"),
        // Lists of lists.
        ("xss in Gen.list(4.0, Gen.list(4.0, Gen.int(0.0, 9.0)))) => List.length(List.flatten(xss)) < 3.0", "xss = [[0, 0, 0]]"),
    ] {
        assert_eq!(case(&format!("{has}expect forall ({property}\n")), simplest, "{property}");
    }
}

#[test]
fn a_long_list_shrinks_within_an_editors_budget() {
    let src = "expect forall (xs in Gen.list(50.0, Gen.int(0.0, 1000.0))) => List.all((x) => x < 990.0, xs)\n";
    let out = budgeted(src, 1_000_000);
    assert_eq!(out.counterexample.as_deref(), Some("xs = [990]"));
}

#[test]
fn a_long_list_drops_every_value_that_does_not_matter() {
    let case = case("expect forall (xs in Gen.list(40.0, Gen.int(0.0, 1000.0))) => List.length(List.filter((x) => x > 500.0, xs)) < 4.0\n");
    assert_eq!(case.matches(',').count(), 3, "four values: {case}");
}

#[test]
fn a_list_shrinks_shortest_first_in_order() {
    let src = "let shrink = (match Gen.list(9.0, Gen.int(0.0, 9.0)) with | Gen.Sampled(_, _, shrink) => shrink)\n\
               expect shrink([1.0, 2.0, 3.0]) == []\n";
    let ExpectOutcome::Fail(Some(cmp)) = &reports(src)[0].outcome else { panic!("a comparison") };
    assert_eq!(
        cmp.lhs,
        "[[], [2, 3], [1, 3], [1, 2], [0, 0, 0], [1, 1, 1], [1, 2, 2], [0, 2, 3], [1, 0, 3], [1, 1, 3], [1, 2, 0], [1, 2, 1], [1, 2, 2]]"
    );
}

#[test]
fn a_list_of_functions_still_drops_values() {
    let out = reports(
        "let fns = Gen.Sampled([(x: float) => x], (s) => ((x: float) => x, s), (f) => [])\n\
         expect forall (fs in Gen.list(8.0, fns)) => List.length(fs) < 2.0\n",
    );
    assert_eq!(out[0].counterexample.as_deref(), Some("fs = [<fn(x)>, <fn(x)>]"));
}

#[test]
fn long_lists_pass_within_an_editors_budget() {
    let out = budgeted(
        "expect forall (xs in Gen.list(1000.0, Gen.int(0.0, 9.0))) => List.length(xs) <= 1000.0\n",
        1_000_000,
    );
    assert!(matches!(out.outcome, ExpectOutcome::Pass), "{:?}", out.outcome);
}

// ------------------------------------------------- case counts

#[test]
fn a_case_count_bounds_the_cases_and_the_shrinking() {
    // This one counts up from the first seed, so its values number the cases.
    let counts_up = |count: &str, property: &str| {
        unchecked(&format!(
            "let up = Gen.Sampled([], (s) => (s, s + 1.0), (x) => [])\nexpect forall {count}(n in up) => {property}\n"
        ))
        .remove(0)
    };
    let first = counts_up("", "false").counterexample.unwrap();
    let first: f64 = first.trim_start_matches("n = ").parse().unwrap();
    for (count, last) in [("", 99.0), ("7 ", 6.0), ("250 ", 249.0)] {
        let hits = |n: f64| !matches!(counts_up(count, &format!("n != {:?}", first + n)).outcome, ExpectOutcome::Pass);
        assert!(hits(last) && !hits(last + 1.0), "{count:?}");
    }
    // Every edge runs, however few cases are asked for.
    assert_eq!(case("expect forall 1 (x in Gen.float(-10.0, 10.0)) => x < 5.0\n"), "x = 5");
    assert_eq!(case("expect forall 1 (x in Gen.float(-10.0, 10.0)) => x != 0.0\n"), "x = 0");
    // More cases find what the default misses.
    let rare = |count: &str| reports(&format!("expect forall {count}(n in Gen.int(1.0, 5000.0)) => n != 777.0\n")).remove(0);
    assert!(matches!(rare("").outcome, ExpectOutcome::Pass));
    assert_eq!(rare("50000 ").counterexample.as_deref(), Some("n = 777"));
    // One case shrinks twice at most: to 0 passes, then 50 fails.
    assert_eq!(case("expect forall 1 (n in Gen.int(-100.0, 0.0)) => n > -10.0\n"), "n = -50");
}

#[test]
fn a_bad_case_count_is_refused() {
    for count in ["0", "2.5", "1000001"] {
        let err = functor_lang::parse(&format!("expect forall {count} (x in Gen.bool) => x\n")).expect_err(count);
        assert!(err.message.contains("whole number"), "{}", err.message);
    }
    let errors = check_errors("expect forall 5 (x in [1.0, 2.0]) => x > 0.0\n");
    assert!(errors.iter().any(|m| m.contains("takes no case count")), "{errors:?}");
    assert!(check_errors("expect forall 5 (s in [1.0], x in Gen.float(0.0, 1.0)) => x * s >= 0.0\n").is_empty());
}

#[test]
fn primitive_types_derive_seeded_generators() {
    assert_eq!(case("expect forall 1 (n: float) => n != -1.0"), "n = -1");
    assert_eq!(case("expect forall (b: bool) => not(b)"), "b = true");
    assert_eq!(case("expect forall (s: string) => Text.length(s) > 0.0"), "s = \"\"");
    let property = "expect forall 30 (s: string, n in [1.0]) => Text.length(s) <= n || Text.length(s) == 12.0";
    let sample = case(property);
    assert_eq!(sample, case(property));
    assert!(sample.contains("n = 1"), "{sample}");
    assert!(!check_errors("expect forall (b: bool) => b + 1.0 == 2.0").is_empty());
}

#[test]
fn unsupported_generators_point_to_an_explicit_source() {
    for ty in ["unknown", "bool<float>", "int"] {
        let src = format!("expect forall (n: {ty}) => true");
        let err = load_sources_with_prelude(vec![(PathBuf::from("game.fun"), src)], &[]).err().unwrap();
        assert!(err.message.contains("x in source"), "{}", err.message);
    }
}

#[test]
fn debug_view_keeps_only_the_final_failure() {
    let project = project(
        "expect forall (n in Gen.int(0.0, 1000.0)) => Debug.view(n) < 123.0\n\
         expect forall (n in [1.0, 2.0]) => Debug.view(n) > 0.0\n\
         expect forall (n in [1.0, 2.0]) => if n == 1.0 then Debug.view(true) else false\n\
         expect Debug.view(4.0) == 5.0\n\
         expect false\n",
    );
    assert!(project.check().is_empty());
    let out = functor_lang::eval::run_expects_with_views(&project.module, &mut NoHost)
        .unwrap_or_else(|failure| panic!("{}", failure.error.message));
    assert_eq!(out[0].0.counterexample.as_deref(), Some("n = 123"));
    assert_eq!(out[0].1.as_ref().unwrap().to_string(), "123");
    assert!(out[1].1.is_none());
    assert!(out[2].1.is_none());
    assert_eq!(out[3].1.as_ref().unwrap().to_string(), "4");
    assert!(out[4].1.is_none());
}

#[test]
fn sweeps_use_tested_inputs_and_end_on_the_accepted_view() {
    let project = project(
        "expect forall (n in Gen.int(0.0, 1000.0)) => Debug.view(n) < 123.0\n\
         expect forall (n in [3.0, 1.0, 3.0, 2.0]) => Debug.view(n) != 2.0\n\
         expect forall (n in [1.0, 2.0]) => Debug.view(n) > 0.0\n\
         expect forall (n in [1.0, 2.0], b in [true]) => Debug.view(n) < 2.0\n\
         expect false\n\
         expect forall (n in [1.0, 3.0, 2.0]) => if n == 1.0 then Debug.view(true) else Debug.view(n) != 2.0\n",
    );
    let out = functor_lang::eval::run_expects_with_sweeps(&project.module, &mut NoHost, |v| matches!(v, functor_lang::Value::Number(_)))
        .unwrap_or_else(|failure| panic!("{}", failure.error.message));
    let values = |i: usize| out[i].1.iter().map(|v| v.to_string().parse::<i32>().unwrap()).collect::<Vec<_>>();
    let sweep = values(0);
    assert!((2..=17).contains(&sweep.len()));
    assert!(sweep.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(sweep.last(), Some(&123));
    assert_eq!(values(1), [1, 2]);
    assert!(values(2).is_empty());
    assert_eq!(values(3), [2]);
    assert!(values(4).is_empty());
    assert_eq!(values(5), [3, 2]);
}

#[test]
fn observed_steps_are_per_body_and_reset_for_each_property() {
    let source = "let inc = (n) => n + 1.0\n\
        expect forall (n in [0.0, 1.0, 2.0]) => (if n == 1.0 then inc(inc(n)) else inc(n)) > n\n\
        expect forall (n in [1.0]) => true\n\
        expect true\n";
    let out = reports(source);
    // The middle case pays for structural equality and two calls.
    assert_eq!(out[0].max_case_steps, Some(3));
    assert_eq!(out[1].max_case_steps, Some(0));
    assert_eq!(out[2].max_case_steps, None);
}

#[test]
fn observed_steps_keep_failures_and_exclude_incomplete_cases() {
    let src = "let neg = (n) => 0.0 - n\nexpect forall (n in [1.0]) => neg(n) > n\n";
    assert_eq!(reports(src)[0].max_case_steps, Some(1));
    assert_eq!(budgeted(src, 200).max_case_steps, Some(1));
    let heavy = "expect forall (n in [10000.0]) => List.length(List.range(n)) > 0.0\n";
    let stopped = budgeted(heavy, 200);
    assert!(matches!(stopped.outcome, ExpectOutcome::Error(_)));
    assert_eq!(stopped.max_case_steps, None);
    assert_eq!(reports("let xs: List<float> = []\nexpect forall (x in xs) => true\n")[0].max_case_steps, None);
}

#[test]
fn derived_lists_and_options_compose_and_shrink() {
    assert_eq!(case("expect forall (xs: List<float>) => not(List.isEmpty(xs))"), "xs = []");
    let opt = "expect forall (x: Option.t<bool>) => Option.isNone(x)";
    assert_eq!(case(opt), case("expect forall (x in [Option.Some(false)]) => false"));
    let shrink = "expect forall (x: Option.t<float>) => Option.defaultValue(0.0, x) < 10.0";
    assert_eq!(case(shrink), "x = Option.Some(10)");
    let nested = "expect forall (xs: List<Option.t<bool>>) => not(List.any(Option.isSome, xs))";
    assert_eq!(case(nested), case("expect forall (xs in [[Option.Some(false)]]) => false"));
    assert!(matches!(reports("expect forall (xs: List<string>) => List.length(xs) <= 8.0")[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn derived_records_use_the_declared_shape_and_shrink_fields() {
    let src = "type Other = { n: bool, ok: float }
               expect forall (p: Pair<float>) => p.n < 10.0
               type Pair<'a> = { n: 'a, ok: bool }";
    assert_eq!(case(src), "p = { n: 10, ok: false }");
    let src = "module Shapes { type Box = { size: float } }
               expect forall (xs: List<Shapes.Box>) => List.all((b) => b.size <= 100.0, xs)";
    assert!(matches!(reports(src)[0].outcome, ExpectOutcome::Pass));
}

#[test]
fn recursive_records_require_an_explicit_generator() {
    let src = "type Loop<'a> = { next: Loop<Loop<'a>> }
               expect forall (x: Loop<float>) => true";
    let err = load_sources_with_prelude(vec![(PathBuf::from("game.fun"), src.into())], &[]).err().unwrap();
    assert!(err.message.contains("x in source"), "{}", err.message);
}

#[test]
fn derived_variants_cover_constructors_and_shrink_payloads() {
    let property = |budget: &str, body: &str| case(&format!(
        "type Move<'a> = | Idle | Go(n: 'a, fast: bool) | Stop
         expect forall {budget} (m: Move<float>) => {body}"
    ));
    assert_eq!(property("1", "false"), "m = Idle");
    assert_eq!(property("1", "m != Stop"), "m = Stop");
    assert_eq!(property("", "match m with | Go(n, _) => n < 10.0 | _ => true"), "m = Go(10, false)");
    let module = "module Shapes { type Color = | Blue | Red }
                  expect forall (c: Shapes.Color) => c != Shapes.Red";
    assert_eq!(case(module), "c = Shapes.Red");
}

#[test]
fn variants_without_a_base_case_require_an_explicit_generator() {
    let src = "type Tree = | Fork(a: Tree, b: Tree)
               expect forall (x: Tree) => true";
    let err = load_sources_with_prelude(vec![(PathBuf::from("game.fun"), src.into())], &[]).err().unwrap();
    assert!(err.message.contains("x in source"), "{}", err.message);
}

#[test]
fn overlapping_choices_cannot_shrink_away_from_the_first_edge() {
    let src = "let mixed = Gen.oneOf(Gen.constant(10.0), [Gen.int(0.0, 10.0)])
               expect match mixed with | Gen.Sampled(_, _, shrink) => List.isEmpty(shrink(10.0))
               expect match mixed with | Gen.Sampled(_, _, shrink) => List.head(shrink(8.0)) == Option.Some(10.0)";
    for result in reports(src) {
        assert!(matches!(result.outcome, ExpectOutcome::Pass), "{:?}", result.outcome);
    }
}

#[test]
fn recursive_trees_visit_each_level_and_stop_at_ten() {
    let tree = "type Tree = | Fork(a: Tree, b: Tree) | Leaf
        let depth = (t: Tree): float => match t with
          | Leaf => 1.0
          | Fork(a, b) => 1.0 + Math.max(depth(a), depth(b))";
    let mut src = format!("{tree}\nexpect forall (t: Tree) => depth(t) <= 10.0\n");
    for level in 1..=10 {
        src.push_str(&format!("expect forall 1 (t: Tree) => depth(t) != {level}.0\n"));
    }
    let out = reports(&src);
    assert!(matches!(out[0].outcome, ExpectOutcome::Pass), "{:?}", out[0].outcome);
    for (level, result) in out[1..].iter().enumerate() {
        assert!(matches!(result.outcome, ExpectOutcome::Fail(_)), "missed level {}: {:?}", level + 1, result.outcome);
    }
    assert_eq!(out[3].counterexample.as_deref(), Some("t = Fork(Fork(Leaf, Leaf), Leaf)"));
}

#[test]
fn recursive_shrinking_does_not_grow_a_short_chain() {
    let src = "type Chain<'a> = | End | Link(head: 'a, tail: Chain<'a>)
               expect forall (xs: Chain<float>) => xs == End";
    assert_eq!(case(src), "xs = Link(0, End)");
}

#[test]
fn nested_recursive_generators_share_payload_sources() {
    let src = "type Chain<'a> = | End | Link(head: 'a, tail: Chain<'a>)
               expect forall 1 (x: Chain<Chain<Chain<Chain<float>>>>) => true";
    let report = budgeted(src, 100_000);
    assert!(matches!(report.outcome, ExpectOutcome::Pass), "{:?}", report.outcome);
}

#[test]
fn recursive_children_count_against_the_whole_derivation_budget() {
    let fields = (0..32).map(|n| format!("t{n}: Tree")).collect::<Vec<_>>().join(", ");
    let src = format!("type Tree = | Leaf | A({fields}) | B({fields})\nexpect forall (t: Tree) => true");
    let err = load_sources_with_prelude(vec![(PathBuf::from("game.fun"), src)], &[]).err().expect("over budget");
    assert!(err.message.contains("x in source"), "{}", err.message);
}
