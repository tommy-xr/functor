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
    let out = unchecked("expect forall (x in Gen.Sampled(3.0, (s) => (1.0, s))) => true\n");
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

#[test]
fn cases_are_charged_against_the_budget() {
    // A free body still costs a step per case, so the editor's budget bounds it.
    let src = "let xs = List.range(100.0)\nexpect forall (a in xs, b in xs) => true\n";
    let out = functor_lang::run_expects_budgeted(&project(src).module, &mut NoHost, Some(1_000))
        .unwrap_or_else(|failure| panic!("defs should load: {}", failure.error.message));
    let ExpectOutcome::Error(err) = &out[0].outcome else {
        panic!("expected a budget error, got {:?}", out[0].outcome);
    };
    assert!(err.message.contains("step budget"), "{}", err.message);
    assert!(out[0].counterexample.is_none(), "running out of budget isn't a counterexample");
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
