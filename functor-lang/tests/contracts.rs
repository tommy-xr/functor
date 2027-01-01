//! `requires` / `ensures` on top-level functions: where a clause ends, what
//! checks, what a broken one reports, and that hot reload and the editor
//! tooling see inside.

use functor_lang::complete::complete;
use functor_lang::coverage::runnable_offsets;
use functor_lang::goto::definition_span;
use functor_lang::hover::hover_text;
use functor_lang::ir::{ExprKind, Module};
use functor_lang::project::{load_single_source, load_sources_with_bundled_modules, BundledModule};
use functor_lang::reads::{infer, ReadClass};
use functor_lang::reuse::def_types;
use functor_lang::{check, rebind_value, ExpectOutcome, NoHost, RunOutcome, Session, Tracing, Value};
use std::path::PathBuf;

const WITHDRAW: &str = "type Account = { balance: float }
let withdraw = (acct: Account, amt: float): Account
  requires amt >= 0.0
  requires amt <= acct.balance // no overdraft
  ensures result.balance >= 0.0
  => { acct with balance: acct.balance - amt }
";

fn module(src: &str) -> Module {
    let program = functor_lang::parse(src).unwrap_or_else(|e| panic!("parse: {}", e.message));
    functor_lang::lower(program).unwrap_or_else(|e| panic!("lower: {}", e.message))
}

fn diagnostics(src: &str) -> Vec<String> {
    check(&module(src)).into_iter().map(|d| d.message).collect()
}

fn parse_err(src: &str) -> (String, String) {
    let err = functor_lang::parse(src).expect_err("should not parse");
    (err.message, src[err.span.start..err.span.end].to_string())
}

/// `main()` rendered, or the error's message and the source its span covers.
fn run(src: &str) -> Result<String, (String, String)> {
    let module = module(src);
    let diags: Vec<_> = check(&module).into_iter().map(|d| d.message).collect();
    assert!(diags.is_empty(), "should check: {diags:?}");
    match functor_lang::run(&module, Tracing::Off) {
        Ok(record) => match record.outcome {
            RunOutcome::Main(value) => Ok(value.to_string()),
            RunOutcome::Bindings(_) => panic!("no main"),
        },
        Err(failure) => {
            let span = failure.error.span;
            Err((failure.error.message, src[span.start..span.end].to_string()))
        }
    }
}

/// `main`'s value for `def` called as `call`.
fn call(def: &str, call: &str) -> Result<String, (String, String)> {
    run(&format!("{def}\nlet main = () => {call}"))
}

fn message(result: Result<String, (String, String)>) -> String {
    result.expect_err("a clause should break").0
}

// --- What a broken clause reports ---

#[test]
fn a_kept_contract_changes_nothing() {
    assert_eq!(call(WITHDRAW, "withdraw({ balance: 20.0 }, 5.0)").unwrap(), "{ balance: 15 }");
}

#[test]
fn a_broken_requires_names_the_clause_its_sides_and_the_arguments() {
    let (message, at) = call(WITHDRAW, "withdraw({ balance: 20.0 }, 50.0)").unwrap_err();
    assert_eq!(
        message,
        "contract of `withdraw` failed: `requires amt <= acct.balance` (50 <= 20) \
— called with acct = { balance: 20 }, amt = 50"
    );
    assert_eq!(at, "requires amt <= acct.balance");
}

#[test]
fn a_broken_ensures_adds_the_result() {
    let def = "let half = (x: float): float ensures result < x => x / 2.0";
    assert_eq!(call(def, "half(4.0)").unwrap(), "2");
    let (message, at) = call(def, "half(-4.0)").unwrap_err();
    assert_eq!(
        message,
        "contract of `half` failed: `ensures result < x` (-2 < -4) — called with x = -4 — returned -2"
    );
    assert_eq!(at, "ensures result < x");
}

#[test]
fn a_failed_requires_skips_the_body_and_the_ensures() {
    let def = "let f = (x: float): float ensures result > 9.0 requires x > 0.0 => (1.0 |> Nope.boom)";
    assert!(message(call(def, "f(0.0)")).contains("`requires x > 0.0`"));
}

#[test]
fn a_clause_that_is_no_comparison_has_no_sides() {
    let def = "let f = () ensures not result => true";
    assert_eq!(message(call(def, "f()")), "contract of `f` failed: `ensures not result` — returned true");
}

#[test]
fn printed_values_are_bounded() {
    let def = "let f = (xs: List<float>) requires List.length(xs) < 10.0 => xs";
    let text = message(call(def, "f(List.range(100000.0))"));
    assert!(text.len() < 400 && text.contains("…"), "{text}");
    let text = message(call("let f = (x: unknown) requires x => 1.0", "f(List.range(100000.0))"));
    assert!(text.len() < 400 && text.contains("…"), "{text}");
}

#[test]
fn an_error_inside_a_clause_is_its_own() {
    let def = "let f = (x: float) requires Nope.boom(x) => x";
    let (message, at) = call(def, "f(1.0)").unwrap_err();
    assert!(message.contains("Nope.boom"), "{message}");
    assert_eq!(at, "Nope.boom");
}

/// `check` can't see through `unknown`; the run still refuses a non-bool.
#[test]
fn a_clause_must_be_a_bool_when_it_runs() {
    let def = "let f = (x: unknown) requires x => 1.0";
    assert!(message(call(def, "f(3.0)")).starts_with("`requires` must evaluate to a bool, got 3"));
}

// --- Where a clause ends ---

#[test]
fn the_functions_arrow_ends_a_clause() {
    for (def, holds, breaks) in [
        ("requires (x > 0.0) => x", "f(1.0)", "f(0.0)"),
        ("requires true && (x > 0.0) => (x)", "f(1.0)", "f(0.0)"),
        ("requires ok(x) => x", "f(1.0)", "f(0.0)"),
        ("requires [x] |> List.all((y) => y > 0.0) => x", "f(1.0)", "f(0.0)"),
        ("requires if x > 5.0 then false else (x > 0.0) => x", "f(1.0)", "f(9.0)"),
        ("requires match x > 0.0 with | true => (true) | false => (false) => x", "f(1.0)", "f(0.0)"),
        ("requires let y = x - 1.0 in (y > 0.0) => x", "f(2.0)", "f(1.0)"),
        ("requires (let p = (y) => y > 0.0 in p(x)) => x", "f(1.0)", "f(0.0)"),
        ("requires { v: (y) => y > 0.0 }.v(x) => x", "f(1.0)", "f(0.0)"),
        ("requires $\"{[x] |> List.map((y) => y + 1.0)}\" == \"[2]\" => x", "f(1.0)", "f(0.0)"),
    ] {
        let def = format!("let ok = (x: float) => x > 0.0\nlet f = (x: float): float {def}");
        assert!(call(&def, holds).is_ok(), "{def}: {:?}", call(&def, holds));
        assert!(message(call(&def, breaks)).starts_with("contract of `f` failed"), "{def}");
    }
}

/// The body after a clause is an ordinary expression again.
#[test]
fn a_body_may_be_a_lambda() {
    let def = "let adder = (n: float) requires n > 0.0 => (x: float) => x + n";
    assert_eq!(call(def, "adder(1.0)(2.0)").unwrap(), "3");
}

#[test]
fn a_bare_lambda_in_a_clause_is_a_parse_error() {
    let (message, at) = parse_err("let f = (x) requires let p = (y) => y > x in p(x) => x");
    assert_eq!((message.as_str(), at.as_str()), ("expected `in`, found `=>`", "=>"));
}

#[test]
fn the_quoted_clause_is_one_line_without_comments() {
    let def = "let f = (x: float)\n  requires x > 0.0 // positive\n    &&   x < 9.0\n  => x";
    assert!(message(call(def, "f(9.0)")).contains("`requires x > 0.0 && x < 9.0`"));
}

// --- Where a clause may go ---

#[test]
fn a_clause_on_another_function_is_refused() {
    for src in [
        "let f = (x) => (y) requires y > 0.0 => x + y",
        "let f = (xs) => xs |> List.map((x: float): float ensures result > 0.0 => x)",
        "let f = (x) => let g = (y) requires y > 0.0 => y in g(x)",
        "let r = { f: (y) requires y > 0.0 => y }",
        "expect ((y) requires y > 0.0 => true)(1.0)",
    ] {
        let (message, at) = parse_err(src);
        assert!(message.contains("belongs on a top-level `let` function"), "{src}: {message}");
        assert!(at == "requires" || at == "ensures", "{at}");
    }
}

#[test]
fn a_clause_after_the_arrow_or_on_a_value_says_where_it_goes() {
    for src in [
        "let f = (x) => x\n  requires x > 0.0",
        "let f = (x) => (x + 1.0)\n  requires x > 0.0",
        "let v = (1.0)\n  ensures v > 0.0",
        "let v = 1.0\n  ensures v > 0.0",
        "module M { let f = (x) => x ensures result > 0.0 }",
    ] {
        let (message, _) = parse_err(src);
        assert!(message.contains("between a top-level function's signature and its `=>`"), "{src}: {message}");
    }
}

#[test]
fn a_clause_may_use_a_generic_function_declared_later() {
    let src = "let f = (x: float, s: string) requires ok(x) requires ok(s) => x
let ok = (v) => [v] == [v]";
    assert_eq!(diagnostics(src), Vec::<String>::new());
}

#[test]
fn the_words_stay_ordinary_names() {
    let src = "type R = { requires: float, ensures: float }
let requires = 1.0
let ensures = (result) => result + requires
let result = ensures(1.0)
let f = (requires: float, ensures: float) requires requires > ensures => requires
let main = () =>
  let r = { requires: result, ensures: 3.0 } in
  match f(9.0, 1.0) with | requires => requires + r.requires + r.ensures";
    assert_eq!(run(src).unwrap(), "14");
}

#[test]
fn a_contract_works_inside_an_inline_module() {
    let src = "module Bank {
  let floor = 0.0
  let take = (a: float): float ensures result >= floor => a - 1.0
}";
    assert!(message(call(src, "Bank.take(0.0)")).starts_with("contract of `Bank.take` failed"));
}

// --- Names and types ---

#[test]
fn only_ensures_sees_result() {
    let lower_err = |src: &str| {
        functor_lang::lower(functor_lang::parse(src).unwrap()).expect_err("should not lower")
    };
    for src in [
        "let f = (x) requires result > 0.0 => x",
        "let f = (x) ensures result > 0.0 => result",
    ] {
        assert_eq!(lower_err(src).message, "unknown name `result`", "{src}");
    }
    // The returned value wins over a global of the same name.
    let src = "let result = 5.0\nlet f = (x: float) ensures result == x requires result == 5.0 => x";
    assert_eq!(call(src, "f(1.0)").unwrap(), "1");
}

#[test]
fn a_parameter_named_result_clashes_only_with_ensures() {
    let src = "let f = (result: float) requires result > 0.0 => result";
    assert_eq!(call(src, "f(1.0)").unwrap(), "1");
    let src = "let f = (result: float) ensures result > 0.0 => result";
    let err = functor_lang::lower(functor_lang::parse(src).unwrap()).expect_err("clash");
    assert!(err.message.contains("a parameter can't have that name"), "{}", err.message);
    assert_eq!(&src[err.span.start..err.span.end], "result: float");
}

#[test]
fn clauses_check_as_bool_with_result_typed_as_the_body() {
    assert_eq!(
        diagnostics("let f = (x: float) requires x => x"),
        ["`requires`: expected bool, got float"]
    );
    let account = "type Account = { balance: float }\n";
    for signature in [
        // Declared, inferred, and from a binding annotation.
        "let f = (b: float): Account ensures result.nope > 0.0 => { balance: b }",
        "let f = (a: Account) ensures result.nope > 0.0 => a",
        "let f: (float) => Account = (b) ensures result.nope > 0.0 => { balance: b }",
    ] {
        assert_eq!(diagnostics(&format!("{account}{signature}")), ["`Account` has no field `nope`"]);
    }
    // Errors in the body still show, and a clause constrains no caller.
    assert_eq!(
        diagnostics("let f = (x: float): string requires x > 0.0 => x"),
        ["return value: expected string, got float"]
    );
}

#[test]
fn result_is_whatever_the_function_returned() {
    let def = "let f = (m: float) ensures (let (next, _) = result in next > m) => (m, \"effect\")";
    let text = message(call(def, "f(1.0)"));
    assert!(text.ends_with("returned (1, \"effect\")"), "{text}");
}

// --- Calls ---

#[test]
fn clauses_are_checked_once_when_the_call_is_saturated() {
    let def = "let add = (a: float, b: float): float requires a > 0.0 => a + b";
    // Not yet called…
    assert_eq!(call(def, "let half = add(-1.0) in 7.0").unwrap(), "7");
    // …then checked, however the last argument arrives.
    for saturated in ["add(-1.0)(2.0)", "2.0 |> add(-1.0)", "List.map(add(-1.0), [2.0])"] {
        assert!(message(call(def, saturated)).contains("a = -1, b = 2"), "{saturated}");
    }
    let module = module(&format!("{def}\nlet main = () => add(1.0)(2.0)"));
    let session = Session::load(&module, &mut NoHost).map_err(|f| f.error.message).unwrap();
    let (_, seen) = session.call_recorded("main", vec![], &mut NoHost).unwrap();
    let clause = seen.bindings.iter().filter(|b| b.name == "a").map(|b| b.count).max();
    assert_eq!(clause, Some(1));
}

/// Each contracted call costs one more eval level (and no unbounded stack:
/// this runs on a default test thread).
#[test]
fn recursion_meets_the_depth_cap_cleanly() {
    let text = message(call("let spin = (n: float): float ensures result > n => spin(n + 1.0)", "spin(0.0)"));
    assert!(text.contains("256"), "{text}");
    let deepest = |clause: &str| {
        let def = format!("let down = (n: float): float {clause} => if n <= 0.0 then 0.0 else down(n - 1.0)");
        (1..200).take_while(|n| call(&def, &format!("down({n}.0)")).is_ok()).last()
    };
    assert_eq!((deepest(""), deepest("requires n >= 0.0 ensures result == 0.0")), (Some(126), Some(83)));
}

#[test]
fn tuple_parameters_are_one_argument_and_scope_over_contracts() {
    let def = "let f = ((a, _): (float, bool), (x, y)) requires a > 0.0 ensures result >= x => a + x + y";
    assert_eq!(call(def, "f((2.0, true))((3.0, 4.0))").unwrap(), "9");
    assert!(message(call(def, "f((0.0, false), (3.0, 4.0))")).contains("requires a > 0.0"));
    let fold = "let main = () => [2.0, 3.0] |> List.fold(((sum, n), x) => (sum + x, n + 1.0), (0.0, 0.0))";
    assert_eq!(run(fold).unwrap(), "(5, 2)");
    assert_eq!(run("let main = () => (((x, _)) => () => x)((3.0, true))()").unwrap(), "3");
    assert!(!diagnostics("let f = ((a, b)) => a\nlet x = f(2.0)").is_empty());
}

#[test]
fn tuple_parameter_names_have_one_scope() {
    for src in [
        "let f = ((x, x)) => x",
        "let f = ((x, _), x) => x",
        "let f = (x, (x, _)) => x",
        "let f = ((x, _), (x, _)) => x",
        "let f = ((result, _)) ensures result > 0.0 => result",
    ] {
        let err = functor_lang::lower(functor_lang::parse(src).unwrap()).unwrap_err();
        assert!(err.message.contains("duplicate") || err.message.contains("result"), "{src}");
    }
    assert!(functor_lang::parse("let f = ((true, _)) => 1.0").is_err());
    let too_many = format!("let f = ({}) => 1.0", "(_, _),".repeat(1000));
    assert!(functor_lang::parse(&too_many).is_err());
}

#[test]
fn tuple_parameter_binders_are_visible_to_the_editor() {
    let src = "let f = ((amount, _): (float, bool), rate: float, (limit, _)) => amount + rate";
    let project = load_single_source("Game", src).unwrap_or_else(|e| panic!("{}", e.render()));
    let (_, types) = functor_lang::check_with_types(&project.module);
    let at = src.rfind("amount").unwrap();
    let binder = definition_span(&project.module, at).unwrap();
    assert_eq!(binder.start, src.find("amount").unwrap());
    assert_eq!(hover_text(&project.module, &types, binder.start).unwrap().1, "amount : float");
    let items = complete(&project, "Game", None, src, at);
    assert!(items.iter().any(|i| i.label == "amount"));
    assert!(!items.iter().any(|i| i.label.starts_with('(')));
    let annotation = src.rfind("float").unwrap();
    let items = complete(&project, "Game", None, src, annotation);
    assert!(!items.iter().any(|i| matches!(i.label.as_str(), "amount" | "rate" | "limit")));
}

// --- Tests and tools ---

#[test]
fn forall_finds_and_shrinks_a_broken_clause() {
    let src = format!(
        "{WITHDRAW}expect forall (amt in Gen.float(0.0, 40.0)) => withdraw({{ balance: 20.0 }}, amt).balance >= 0.0"
    );
    let project = load_single_source("game", &src).unwrap_or_else(|e| panic!("{}", e.render()));
    assert!(project.check().is_empty());
    let reports = functor_lang::run_expects(&project.module, &mut NoHost)
        .unwrap_or_else(|f| panic!("{}", f.error.message));
    let ExpectOutcome::Error(error) = &reports[0].outcome else {
        panic!("{:?}", reports[0].outcome);
    };
    assert!(error.message.contains("`requires amt <= acct.balance` (21 <= 20)"), "{}", error.message);
    assert_eq!(reports[0].counterexample.as_deref(), Some("amt = 21"));
}

#[test]
fn reads_in_a_clause_are_the_functions() {
    let file = BundledModule::interface("File", "impure[file]\nlet exists : (string) => bool\n");
    let src = "let open = (p: string): string requires File.exists(p) => p";
    let project = load_sources_with_bundled_modules(vec![(PathBuf::from("game.fun"), src.into())], &[file])
        .unwrap_or_else(|e| panic!("{}", e.render()));
    let (errors, types) = project.check_with_types();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(infer(&project.module, &types).classes("open"), [ReadClass::File]);
}

#[test]
fn editor_tooling_sees_inside_clauses() {
    let src = "let low = 0.0
let f = (amt: float, xs): float
  requires amt >= low
  ensures result > 1.5 && (xs |> List.all((x) => x > result))
  => amt + List.length(xs)";
    let module = module(src);
    let (_, types) = functor_lang::check_with_types(&module);
    let at = |needle: &str| src.find(needle).unwrap();
    let hover = |offset| hover_text(&module, &types, offset).map(|(_, text)| text);
    let goto = |offset| definition_span(&module, offset).map(|s| &src[s.start..s.end]);

    assert_eq!(hover(at("amt >=")).as_deref(), Some("amt : float"));
    assert_eq!(hover(at("low\n")).as_deref(), Some("low : float"));
    assert_eq!(hover(at("result >")).as_deref(), Some("result : float"));
    assert_eq!(goto(at("amt >=")), Some("amt: float"));
    assert_eq!(goto(at("low\n")), Some("let low = "));
    assert_eq!(goto(at("x > result")), Some("x"));
    // `result` is defined by the body.
    assert_eq!(goto(at("result >")), Some("amt + List.length(xs)"));
    assert!(runnable_offsets(&module).contains(&at("amt >=")));
    let hints = functor_lang::inlay::inlay_hints(&module, &types);
    assert!(hints.iter().any(|h| h.offset == at("x) => x > result") + 1), "the clause's lambda");

    let project = load_sources_with_bundled_modules(vec![(PathBuf::from("game.fun"), src.into())], &[])
        .unwrap_or_else(|e| panic!("{}", e.render()));
    let offers = |offset| -> Vec<String> {
        complete(&project, "Game", None, src, offset).into_iter().map(|i| i.label).collect()
    };
    assert!(offers(at("amt >=") + 1).contains(&"amt".to_string()));
    assert!(offers(at("result >") + 3).contains(&"result".to_string()));
    assert!(!offers(at("requires amt") + 9).contains(&"result".to_string()));
    assert!(!offers(at("amt + ")).contains(&"result".to_string()));
}

// --- Hot reload ---

/// Whether a reload from `before` to `after` keeps `value`'s old result.
fn reuses(before: &str, after: &str) -> bool {
    let load = |src: &str, previous: Option<&Session>| {
        let project = load_single_source("game", src).unwrap_or_else(|e| panic!("{}", e.render()));
        let (errors, types) = project.check_with_types();
        assert!(errors.is_empty(), "{errors:?}");
        let types = def_types(&project.module, &types);
        Session::load_reusing(&project.module, &mut NoHost, previous, types)
            .unwrap_or_else(|f| panic!("{}", f.error.message))
    };
    let (first, _) = load(before, None);
    let (_, stats) = load(after, Some(&first));
    let at = after.find("let value").unwrap();
    stats.values.iter().find(|(span, _)| span.start == at).expect("a value").1
}

#[test]
fn an_edited_clause_or_what_it_names_reevaluates_its_users() {
    let program = |low: &str, clause: &str| {
        format!("let low = {low}\nlet f = (x: float): float {clause} => x\nlet value = f(5.0)")
    };
    let before = program("1.0", "requires x > low");
    assert!(reuses(&before, &before));
    // Layout, a comment and other text are not code.
    assert!(reuses(&before, &program("1.0", "requires x   > low // why\n")));
    for after in [
        program("2.0", "requires x > low"),
        program("1.0", "requires x >= low"),
        program("1.0", "ensures x > low"),
        program("1.0", "requires x > low requires x > low"),
        program("1.0", ""),
    ] {
        assert!(!reuses(&before, &after), "{after}");
    }
}

#[test]
fn a_stored_function_adopts_its_edited_contract() {
    let program = |clause: &str, body: &str| {
        module(&format!(
            "let apply = (f, n) => f(n)
let bump = (x: float): float {clause} => x + 1.0
let make = (k) {clause_k} => (x) => {body}
let main = () => (bump, make(3.0))",
            clause_k = if clause.is_empty() { "" } else { "requires k > 0.0 ensures (let r = result in true)" },
        ))
    };
    let (old, new) = (program("", "x * k"), program("ensures result > 100.0", "x * k + 1.0"));
    let stored = match functor_lang::run(&old, Tracing::Off).map_err(|f| f.error.message).unwrap().outcome {
        RunOutcome::Main(value) => value,
        _ => panic!("no main"),
    };
    let (rebound, report) = rebind_value(&stored, &old, &new);
    assert_eq!((report.rebound, report.warnings.len()), (2, 0), "{:?}", report.warnings);
    let Value::Tuple(items) = &rebound else { panic!("{rebound}") };
    let session = Session::load(&new, &mut NoHost).map_err(|f| f.error.message).unwrap();
    let apply = |f: &Value| {
        let args = vec![f.clone(), Value::Number(2.0)];
        session.call("apply", args, &mut NoHost).map(|v| v.to_string()).map_err(|e| e.message)
    };
    assert!(apply(&items[0]).unwrap_err().starts_with("contract of `bump` failed: `ensures result > 100.0`"));
    // A lambda inside keeps its identity when its function gains a contract.
    assert_eq!(apply(&items[1]).unwrap(), "7");
}

/// An `invariant` with a contract still names the part of it that is false.
#[test]
fn a_failed_condition_looks_past_a_contract() {
    let src = "let holds = (m: float) requires m < 99.0 => m > 0.0 && m > 5.0";
    let session = Session::load(&module(src), &mut NoHost).map_err(|f| f.error.message).unwrap();
    let failed = session.failed_condition("holds", vec![Value::Number(3.0)], &mut NoHost).expect("false");
    assert_eq!(&src[failed.span.start..failed.span.end], "m > 5.0");
}

/// A function without clauses lowers to the IR it always did.
#[test]
fn no_clauses_leave_no_trace() {
    let module = module("let f = (x) => x");
    let ExprKind::Lambda { body, .. } = &module.defs[0].value.kind else { panic!() };
    assert!(matches!(body.kind, ExprKind::Local { .. }));
}

#[test]
fn a_contract_points_to_the_first_false_conjunct() {
    let def = "let f = (x: float) requires x > 0.0 && (x < 5.0 && x < 4.0) => x";
    let (msg, at) = call(def, "f(5.0)").unwrap_err();
    assert_eq!(at, "x < 5.0");
    assert!(msg.contains("(5 < 5)"), "{msg}");
    assert_eq!(call(def, "f(0.0)").unwrap_err().1, "x > 0.0");
    assert_eq!(call(def, "f(3.0)").unwrap(), "3");

    let def = "let f = (x: float) ensures true && result > 0.0 && result < 4.0 => x";
    let (msg, at) = call(def, "f(6.0)").unwrap_err();
    assert_eq!(at, "result < 4.0");
    assert!(msg.contains("(6 < 4)") && msg.ends_with("returned 6"), "{msg}");
}

#[test]
fn a_contract_keeps_disjunctions_intact_and_skips_later_operands() {
    let def = "let bad = () requires false => true
let f = (x: float) requires (x < 0.0 || x > 2.0) && bad() => x";
    let (msg, at) = call(def, "f(1.0)").unwrap_err();
    assert!(at.contains("x < 0.0 || x > 2.0") && !at.contains("bad"), "{at}");
    assert!(msg.contains("contract of `f`"), "{msg}");
    assert!(message(call(def, "f(3.0)")).contains("contract of `bad`"));
}

#[test]
fn release_erasure_removes_clauses_inside_tuple_parameters() {
    for (param, arg) in [("x", "1.0"), ("(x, _)", "(1.0, true)")] {
        for clause in ["requires x < 0.0", "ensures result < 0.0"] {
            let src = format!("let f = ({param}) {clause} => x + 1.0\nlet main = () => f({arg})");
            assert!(run(&src).is_err());
            let mut release = module(&src);
            assert!(check(&release).is_empty());
            release.erase_contracts();
            let record = functor_lang::run(&release, Tracing::Off).unwrap_or_else(|f| panic!("{}", f.error.message));
            assert!(matches!(record.outcome, RunOutcome::Main(Value::Number(2.0))));
        }
    }
}

#[test]
fn within_counts_the_saturated_body_only() {
    let def = "let id = (x) => x\nlet sum = (x: float, y: float) requires id(x) > 0.0 within 2 steps ensures id(result) > 0.0 => id(id(x + y))";
    assert_eq!(call(def, "sum(1.0)(2.0)").unwrap(), "3");
    let tight = def.replace("within 2", "within 1");
    let (msg, span) = call(&tight, "sum(1.0, 2.0)").unwrap_err();
    assert_eq!(span, "within 1 steps");
    assert!(msg.contains("observed 2 steps"), "{msg}");
    assert!(message(call(&tight, "sum(0.0, 2.0)")).contains("requires"));
    assert_eq!(call("let id = (x) within 0 steps => x", "id(3.0)").unwrap(), "3");
}

#[test]
fn within_counts_nested_calls_and_survives_property_testing() {
    let def = "let id = (x) within 0 steps => x\nlet f = (x) within 0 steps => id(x)";
    let src = format!("{def}\nexpect forall (x in [3.0]) => f(x) == x\n");
    let m = module(&src);
    let reports = functor_lang::run_expects(&m, &mut NoHost).unwrap_or_else(|_| panic!("load"));
    let ExpectOutcome::Error(error) = &reports[0].outcome else { panic!("expected a bound failure") };
    assert!(error.message.contains("contract of `f` failed"), "{}", error.message);
    assert_eq!(reports[0].counterexample.as_deref(), Some("x = 3"));
}

#[test]
fn within_rejects_ambiguous_or_non_literal_limits() {
    for bound in [
        "within 2.5 steps", "within 1.00000000000000001 steps", "within 9007199254740992 steps",
        "within -1 steps", "within x steps", "within 2", "within 2 steps within 3 steps",
    ] {
        parse_err(&format!("let id = (x) {bound} => x"));
    }
    assert_eq!(call("let within = (steps) => steps", "within(4.0)").unwrap(), "4");
}

#[test]
fn within_is_erased_and_respects_the_outer_budget() {
    let src = "let f = (n) within 2 steps => List.range(n)\nexpect f(1000.0) == []";
    let mut m = module(src);
    let out = functor_lang::run_expects_budgeted(&m, &mut NoHost, Some(100))
        .unwrap_or_else(|f| panic!("{}", f.error.message));
    assert!(matches!(&out[0].outcome, ExpectOutcome::Error(e) if e.message.contains("step budget")));
    let eval = |m: &Module| functor_lang::run_expects(m, &mut NoHost)
        .unwrap_or_else(|f| panic!("{}", f.error.message)).remove(0).outcome;
    assert!(matches!(eval(&m), ExpectOutcome::Error(e) if e.message.contains("within 2 steps")));
    m.erase_contracts();
    assert!(matches!(eval(&m), ExpectOutcome::Fail(_)));
}

#[test]
fn total_reports_the_body_error_and_preserves_its_location() {
    let def = "let f = (n) requires n >= -1.0 total within 3 steps => Text.fixed(1.0, n)";
    assert_eq!(call(def, "f(0.0)").unwrap(), "\"1\"");
    let (error, at) = call(def, "f(-1.0)").unwrap_err();
    assert!(error.contains("contract of `f` failed: `total`") && error.contains("Text.fixed"), "{error}");
    assert!(at.contains("Text.fixed"), "{at}");
    let error = message(call(def, "f(-2.0)"));
    assert!(error.contains("requires") && !error.contains("total"));
    assert_eq!(call("let total = (x) => x", "total(3.0)").unwrap(), "3");
    parse_err("let f = (n) total total => n");
}

#[test]
fn total_preserves_editor_fuel_and_erases_only_the_check() {
    let src = "let f = (n) total => List.range(n)\nexpect f(1000.0) == []";
    let out = functor_lang::run_expects_budgeted(&module(src), &mut NoHost, Some(100))
        .unwrap_or_else(|f| panic!("{}", f.error.message));
    assert!(matches!(&out[0].outcome, ExpectOutcome::Error(e)
        if e.message.contains("step budget") && !e.message.contains("total")));

    let mut m = module("let f = (n) total => Text.fixed(1.0, n)\nexpect forall (n in [0.0, -1.0]) => f(n) == \"1\"");
    let report = |m: &Module| functor_lang::run_expects(m, &mut NoHost)
        .unwrap_or_else(|f| panic!("{}", f.error.message)).remove(0);
    let before = report(&m);
    assert_eq!(before.counterexample.as_deref(), Some("n = -1"));
    assert!(matches!(before.outcome, ExpectOutcome::Error(e) if e.message.contains("`total`")));
    m.erase_contracts();
    assert!(matches!(report(&m).outcome, ExpectOutcome::Error(e)
        if e.message.contains("Text.fixed") && !e.message.contains("total")));
}

#[test]
fn total_recursion_reports_one_failure_at_the_depth_cap() {
    let text = message(call("let spin = (n: float): float total => spin(n + 1.0)", "spin(0.0)"));
    assert!(text.contains("depth cap"), "{text}");
    assert_eq!(text.matches("`total`").count(), 1);
}

#[test]
fn total_keeps_an_inner_failure_and_cancellation_distinct() {
    let def = "let inner = (n) total => Text.fixed(1.0, n)\nlet outer = (n) total => inner(n)";
    let text = message(call(def, "outer(-1.0)"));
    assert!(text.contains("contract of `inner` failed: `total`"), "{text}");
    assert_eq!(text.matches("`total`").count(), 1);

    let m = module("let spin = (n) total => List.fold((acc, x) => acc + x, 0.0, List.range(n))");
    let session = Session::load(&m, &mut NoHost).unwrap_or_else(|f| panic!("{}", f.error.message));
    let stop = std::sync::atomic::AtomicBool::new(true);
    let error = session.call_cancellable("spin", vec![Value::Number(10000.0)], &mut NoHost, &stop)
        .err().expect("cancelled");
    assert_eq!(error.message, functor_lang::eval::CANCELLED);
}

#[test]
fn a_host_message_cannot_suppress_total() {
    struct Broken(&'static str);
    impl functor_lang::Host for Broken {
        fn provides(&self, path: &str) -> bool { path == "T.fail" }
        fn call(&mut self, _: &str, _: Vec<Value>, span: functor_lang::Span)
            -> Result<functor_lang::HostReturn, functor_lang::RunError>
        {
            Err(functor_lang::RunError { span, message: self.0.into() })
        }
    }
    let m = module("let main = () total => T.fail(1.0)");
    let stop = std::sync::atomic::AtomicBool::new(false);
    for msg in ["contract of `host` expired", functor_lang::eval::CANCELLED] {
        let mut host = Broken(msg);
        let session = Session::load(&m, &mut host).unwrap_or_else(|f| panic!("{}", f.error.message));
        let err = session.call_cancellable("main", vec![], &mut host, &stop).err().unwrap();
        assert!(err.message.contains("contract of `main` failed: `total`"), "{}", err.message);
    }
}
