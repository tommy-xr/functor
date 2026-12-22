//! The bundled `Quat` module's `expect`s (`tests/quat/quat_test.fun`), run
//! under the engine host: handedness, composition order, blends, and the
//! pose bridge.

use functor_runtime_common::functor_lang_test::run_project_expects;

#[test]
fn quat_conventions_hold() {
    let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/quat/quat_test.fun");
    let run = run_project_expects(&entry).unwrap_or_else(|e| panic!("{}:{}: {}", e.line, e.col, e.message));
    let failures: Vec<_> = run.cases.iter().filter(|c| c.failure.is_some()).collect();
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(run.total() >= 19, "expected every expect to run, got {}", run.total());
}
