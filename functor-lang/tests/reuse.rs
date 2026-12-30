//! Reload reuse (`Session::load_reusing`): a reload keeps a top-level value
//! whose code, dependencies, type and host inputs are unchanged, and
//! evaluates everything else. `T.slow` counts its calls, so a reused value is
//! one that didn't call it again.

use functor_lang::project::{load_sources_with_bundled_modules, BundledModule};
use functor_lang::reuse::{def_types, HostInput, ReuseStats};
use functor_lang::{Host, HostData, HostReturn, RunError, Session, Span, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

#[path = "reuse/differential.rs"]
mod differential;

const T: &str = "type handle = host
let slow : (float) => float
impure[file]
let read : (string) => string
impure[physics]
let live : () => float
let handle : () => handle
";

/// `T.slow(x)` = `x * 2` (counted), `T.read(path)` reads `files` (an input),
/// `T.live()` reads live host state, `T.handle()` is an opaque value.
#[derive(Default)]
struct TestHost {
    files: HashMap<String, String>,
    slow_calls: usize,
    live_calls: usize,
    /// What `T.live` returns; its call count when `None`.
    live: Option<f64>,
    reads: Vec<HostInput>,
    volatile: bool,
    /// Inputs a load checked again.
    checked: Vec<String>,
}

struct Opaque;

impl HostData for Opaque {
    fn type_name(&self) -> &'static str {
        "Opaque"
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn identity(text: Option<&String>) -> u64 {
    text.map_or(0, |text| text.len() as u64 * 1000 + text.bytes().map(u64::from).sum::<u64>())
}

impl Host for TestHost {
    fn provides(&self, path: &str) -> bool {
        matches!(path, "T.slow" | "T.read" | "T.live" | "T.handle")
    }

    fn call(&mut self, path: &str, args: Vec<Value>, _span: Span) -> Result<HostReturn, RunError> {
        let value = match (path, args.as_slice()) {
            ("T.slow", [Value::Number(x)]) => {
                self.slow_calls += 1;
                Value::Number(x * 2.0)
            }
            ("T.read", [Value::String(path)]) => {
                let text = self.files.get(path.as_ref());
                self.reads.push(HostInput {
                    key: path.to_string(),
                    identity: identity(text),
                });
                Value::String(text.cloned().unwrap_or_default().into())
            }
            ("T.live", []) => {
                self.live_calls += 1;
                self.volatile = true;
                Value::Number(self.live.unwrap_or(self.live_calls as f64))
            }
            ("T.handle", []) => Value::HostData(Rc::new(Opaque)),
            _ => panic!("unexpected call {path}"),
        };
        Ok(HostReturn::Value(value))
    }

    fn begin_inputs(&mut self) {
        self.reads.clear();
        self.volatile = false;
    }

    fn end_inputs(&mut self) -> Option<Vec<HostInput>> {
        (!self.volatile).then(|| std::mem::take(&mut self.reads))
    }

    fn inputs_current(&mut self, inputs: &[HostInput]) -> bool {
        self.checked.extend(inputs.iter().map(|input| input.key.clone()));
        inputs
            .iter()
            .all(|input| identity(self.files.get(&input.key)) == input.identity)
    }
}

/// Load `files` (entry first) reusing `previous`; `retype` edits the checked
/// types first (a stand-in for a type-only change).
fn load_with(
    files: &[(&str, &str)],
    host: &mut TestHost,
    previous: Option<&Session>,
    retype: impl FnOnce(&mut HashMap<String, String>),
) -> (Session, ReuseStats) {
    let sources = files
        .iter()
        .map(|(path, src)| (PathBuf::from(path), src.to_string()))
        .collect();
    let project = load_sources_with_bundled_modules(sources, &[BundledModule::interface("T", T)])
        .unwrap_or_else(|e| panic!("{}", e.render()));
    let (errors, types) = project.check_with_types();
    assert!(errors.is_empty(), "{:?}", errors);
    let mut types = def_types(&project.module, &types);
    retype(&mut types);
    let (session, stats) = Session::load_reusing(&project.module, host, previous, types)
        .unwrap_or_else(|f| panic!("{}", f.error.message));
    (session, own(stats, &project))
}

/// `stats` over the project's own files — bundled stdlib paths are `<…>` —
/// as the producer counts them.
fn own(mut stats: ReuseStats, project: &functor_lang::project::Project) -> ReuseStats {
    stats
        .values
        .retain(|(span, _)| !project.sources.file_at(span.start).path.to_string_lossy().starts_with('<'));
    stats
}

fn load(files: &[(&str, &str)], host: &mut TestHost, previous: Option<&Session>) -> (Session, ReuseStats) {
    load_with(files, host, previous, |_| {})
}

/// `(reused, values)` over every project module.
fn all(stats: &ReuseStats) -> (usize, usize) {
    stats.count(|_| true)
}

fn num(session: &Session, name: &str) -> f64 {
    match session.global(name) {
        Some(Value::Number(n)) => n,
        other => panic!("{name}: expected a number, got {:?}", other.map(|v| v.to_string())),
    }
}

const LEVEL: &str = "let data = Build.make(21.0)\n";
const BUILD: &str = "let make = (x) => T.slow(x) + 1.0\n";

fn game(speed: f64) -> String {
    format!("let speed = {speed:?}\nlet level = Level.data\nlet move = (dt) => speed * dt\n")
}

#[test]
fn editing_a_constant_reuses_an_expensive_value() {
    let mut host = TestHost::default();
    let (first, cold) = load(
        &[("game.fun", &game(1.0)), ("level.fun", LEVEL), ("build.fun", BUILD)],
        &mut host,
        None,
    );
    assert_eq!(host.slow_calls, 1);
    assert_eq!(all(&cold), (0, 3));
    let (second, stats) = load(
        &[("game.fun", &game(2.0)), ("level.fun", LEVEL), ("build.fun", BUILD)],
        &mut host,
        Some(&first),
    );
    assert_eq!(host.slow_calls, 1, "the expensive value was evaluated again");
    assert_eq!(num(&second, "level"), 43.0);
    assert_eq!(num(&second, "speed"), 2.0);
    // `Level.data` and `level`; `speed` changed; functions never count.
    assert_eq!(all(&stats), (2, 3));
    // A third load reuses from a session that itself reused.
    let (_, again) = load(
        &[("game.fun", &game(3.0)), ("level.fun", LEVEL), ("build.fun", BUILD)],
        &mut host,
        Some(&second),
    );
    assert_eq!(host.slow_calls, 1);
    assert_eq!(all(&again).0, 2);
}

#[test]
fn editing_the_value_or_a_function_it_calls_evaluates_it() {
    let mut host = TestHost::default();
    let game = game(1.0);
    let (first, _) = load(
        &[("game.fun", &game), ("level.fun", LEVEL), ("build.fun", BUILD)],
        &mut host,
        None,
    );
    let level = "let data = Build.make(10.0)\n";
    let (second, _) = load(
        &[("game.fun", &game), ("level.fun", level), ("build.fun", BUILD)],
        &mut host,
        Some(&first),
    );
    assert_eq!(host.slow_calls, 2);
    assert_eq!(num(&second, "level"), 21.0, "a dependent picks up the new value");
    let build = "let make = (x) => T.slow(x) + 2.0\n";
    let (third, _) = load(
        &[("game.fun", &game), ("level.fun", level), ("build.fun", build)],
        &mut host,
        Some(&second),
    );
    assert_eq!(host.slow_calls, 3, "editing a called function in another module");
    assert_eq!(num(&third, "level"), 22.0);
}

#[test]
fn a_moved_definition_that_keeps_its_code_is_reused() {
    // Spans and ids shift (a comment and a def above), the code doesn't.
    let mut host = TestHost::default();
    let level = "let data = T.slow(1.0)\n";
    let (first, _) = load(&[("game.fun", "let level = Level.data\n"), ("level.fun", level)], &mut host, None);
    let moved = "// the level\nlet unrelated = (a, b) => a + b\n\nlet data = T.slow(1.0)\n";
    let (_, stats) = load(&[("game.fun", "let level = Level.data\n"), ("level.fun", moved)], &mut host, Some(&first));
    assert_eq!(host.slow_calls, 1);
    assert_eq!(all(&stats).0, 2);
}

#[test]
fn a_changed_input_file_evaluates_its_readers_only() {
    let level = "let a = T.slow(Text.length(T.read(\"a.txt\")))\nlet b = T.slow(Text.length(T.read(\"b.txt\")))\n";
    let files = [("game.fun", "let sum = () => Level.a + Level.b\n"), ("level.fun", level)];
    let mut host = TestHost::default();
    host.files.insert("a.txt".into(), "aaa".into());
    host.files.insert("b.txt".into(), "bb".into());
    let (first, _) = load(&files, &mut host, None);
    assert_eq!(host.slow_calls, 2);
    host.files.insert("a.txt".into(), "aaaaa".into());
    host.files.insert("unrelated.txt".into(), "z".into());
    let (second, _) = load(&files, &mut host, Some(&first));
    assert_eq!(host.slow_calls, 3, "only `a` re-reads");
    assert_eq!(num(&second, "Level.a"), 10.0);
    assert_eq!(num(&second, "Level.b"), 4.0);
    // A file that appears counts as a change too.
    let reader = [("game.fun", "let text = () => Level.c\n"), ("level.fun", "let c = T.read(\"c.txt\")\n")];
    let (third, _) = load(&reader, &mut host, Some(&second));
    host.files.insert("c.txt".into(), "new".into());
    let (fourth, _) = load(&reader, &mut host, Some(&third));
    assert!(matches!(fourth.global("Level.c"), Some(Value::String(s)) if &*s == "new"));
}

#[test]
fn values_reading_live_state_are_never_reused() {
    let files = [("game.fun", "let pose = T.live()\nlet derived = pose + 1.0\n")];
    let mut host = TestHost::default();
    let (first, _) = load(&files, &mut host, None);
    let (second, stats) = load(&files, &mut host, Some(&first));
    assert_eq!(host.live_calls, 2);
    assert_eq!(num(&second, "derived"), 3.0, "a dependent of a live read re-evaluates");
    assert_eq!(all(&stats).0, 0);
}

#[test]
fn opaque_host_values_are_never_reused() {
    let files = [("game.fun", "let h = T.handle()\nlet n = T.slow(1.0)\n")];
    let mut host = TestHost::default();
    let (first, _) = load(&files, &mut host, None);
    let (_, stats) = load(&files, &mut host, Some(&first));
    assert_eq!(all(&stats), (1, 2), "only `n`");
}

#[test]
fn a_changed_type_evaluates_the_value() {
    let files = [("game.fun", "let n = T.slow(1.0)\nlet m = n + 1.0\n")];
    let mut host = TestHost::default();
    let (first, _) = load(&files, &mut host, None);
    let (_, stats) = load_with(&files, &mut host, Some(&first), |types| {
        types.insert("n".into(), "string".into());
    });
    assert_eq!(host.slow_calls, 2);
    assert_eq!(all(&stats).0, 0, "`m` depends on `n`");
    // Without a known type there's no reuse either.
    let (third, _) = load(&files, &mut host, None);
    let (_, stats) = load_with(&files, &mut host, Some(&third), |types| {
        types.remove("n");
    });
    assert_eq!(all(&stats).0, 0);
}

#[test]
fn a_dependency_moved_below_its_user_evaluates_it() {
    // Eager evaluation can only demand defs above, so the reload must fail
    // the same way a cold load does rather than keep the old value.
    let mut host = TestHost::default();
    let files = [("game.fun", "let n = T.slow(1.0)\nlet m = n + 1.0\n")];
    let (first, _) = load(&files, &mut host, None);
    let project = load_sources_with_bundled_modules(
        vec![(PathBuf::from("game.fun"), "let m = n + 1.0\nlet n = T.slow(1.0)\n".into())],
        &[BundledModule::interface("T", T)],
    )
    .ok()
    .unwrap();
    let (_, types) = project.check_with_types();
    let types = def_types(&project.module, &types);
    let reloaded = Session::load_reusing(&project.module, &mut host, Some(&first), types);
    assert!(reloaded.is_err(), "used before its definition");
}

#[test]
fn a_session_from_plain_load_reuses_nothing() {
    let files = [("game.fun", "let n = T.slow(1.0)\n")];
    let project = load_sources_with_bundled_modules(
        vec![(PathBuf::from("game.fun"), files[0].1.into())],
        &[BundledModule::interface("T", T)],
    )
    .ok()
    .unwrap();
    let mut host = TestHost::default();
    let plain = Session::load(&project.module, &mut host).ok().unwrap();
    let (_, stats) = load(&files, &mut host, Some(&plain));
    assert_eq!(all(&stats).0, 0);
    assert_eq!(host.slow_calls, 2);
}

#[test]
fn a_host_that_records_nothing_reuses_only_values_that_never_called_it() {
    // `NoInputs` keeps the trait defaults: a host call makes the value
    // non-reusable, pure code still reuses.
    struct NoInputs(TestHost);
    impl Host for NoInputs {
        fn provides(&self, path: &str) -> bool {
            self.0.provides(path)
        }
        fn call(&mut self, path: &str, args: Vec<Value>, span: Span) -> Result<HostReturn, RunError> {
            self.0.call(path, args, span)
        }
    }
    let src = "let n = T.slow(1.0)\nlet table = List.map((i) => i * i, List.range(10.0))\n";
    let project = load_sources_with_bundled_modules(
        vec![(PathBuf::from("game.fun"), src.into())],
        &[BundledModule::interface("T", T)],
    )
    .ok()
    .unwrap();
    let (_, types) = project.check_with_types();
    let types = def_types(&project.module, &types);
    let mut host = NoInputs(TestHost::default());
    let (first, _) = Session::load_reusing(&project.module, &mut host, None, types.clone()).ok().unwrap();
    let (_, stats) = Session::load_reusing(&project.module, &mut host, Some(&first), types).ok().unwrap();
    assert_eq!(all(&own(stats, &project)), (1, 2));
    assert_eq!(host.0.slow_calls, 2);
}

#[test]
fn swapping_unit_constructors_evaluates_operator_uses() {
    // `==` dispatches on the brand `aa`'s constructor builds, so swapping the
    // constructors changes `result` with its own code untouched.
    let src = |aa: &str, bb: &str| {
        format!(
            "type a = | A(value: float)\ntype b = | B(value: float)\nunit aa = {aa}\nunit bb = {bb}\n\
unit aa (==) = (x, y) => true\nunit bb (==) = (x, y) => false\nlet result = A(1.0) == A(2.0)\n"
        )
    };
    let (before, after) = (src("A", "B"), src("B", "A"));
    let mut host = TestHost::default();
    let (first, _) = load(&[("game.fun", &before)], &mut host, None);
    assert!(matches!(first.global("result"), Some(Value::Bool(true))));
    let (cold, _) = load(&[("game.fun", &after)], &mut host, None);
    let (reloaded, stats) = load(&[("game.fun", &after)], &mut host, Some(&first));
    assert_eq!(all(&stats).0, 0);
    assert_eq!(
        reloaded.global("result").map(|v| v.to_string()),
        cold.global("result").map(|v| v.to_string())
    );
}

/// A game that reads `Level`; `LevelTests` checks it, and nothing reads that.
fn tested(scale: &str) -> String {
    format!("let init = Level.width * {scale}\nlet tick = (m, dt, tts) => m + 1.0\n")
}

#[test]
fn values_the_entry_cannot_reach_are_not_evaluated() {
    let mut host = TestHost::default();
    let level = "let width = 4.0\nlet spare = T.live()\n";
    let tests = "let fixture = T.live() + Level.width\nlet doubled = () => fixture * 2.0\nexpect fixture > 0.0\n";
    let game = tested("1.0");
    let (session, stats) = load(&[("game.fun", &game), ("level.fun", level), ("levelTests.fun", tests)], &mut host, None);
    assert_eq!(num(&session, "init"), 4.0);
    assert_eq!(host.live_calls, 0);
    assert_eq!(all(&stats), (0, 2), "init and Level.width");
    assert!(session.global("Level.spare").is_none());
    assert!(session.global("LevelTests.fixture").is_none());
    assert!(session.global("LevelTests.doubled").is_some(), "functions stay");

    // An edit that starts reading one evaluates it.
    let game = tested("Level.spare");
    let (session, _) = load(&[("game.fun", &game), ("level.fun", level), ("levelTests.fun", tests)], &mut host, Some(&session));
    assert_eq!(host.live_calls, 1);
    assert_eq!(num(&session, "Level.spare"), 1.0);

    // And adopting that load elsewhere leaves the same ones out.
    let sources = [("game.fun", &*game), ("level.fun", level), ("levelTests.fun", tests)];
    let sources = sources.iter().map(|(path, src)| (PathBuf::from(path), src.to_string())).collect();
    let project = load_sources_with_bundled_modules(sources, &[BundledModule::interface("T", T)]).ok().unwrap();
    let records = session.records().unwrap().clone();
    let adopted = Session::load_adopting(&project.module, &mut host, HashMap::new(), records).ok().unwrap();
    assert_eq!(host.live_calls, 2, "Level.spare alone");
    assert!(adopted.global("LevelTests.fixture").is_none());
}

#[test]
fn a_value_behind_a_function_the_entry_calls_is_evaluated() {
    let mut host = TestHost::default();
    let level = "let table = T.live()\nlet at = (k) => table + k\n";
    let game = "let init = 0.0\nlet tick = (m, dt, tts) => Level.at(m)\n";
    let (session, _) = load(&[("game.fun", game), ("level.fun", level)], &mut host, None);
    assert_eq!(num(&session, "Level.table"), 1.0);
}

#[test]
fn a_reload_keeps_evaluating_what_the_program_reached() {
    let mut host = TestHost::default();
    let ai = "let speed = T.live()\nlet chase = (x) => x + speed\nlet flee = (x) => 0.0 - x\n";
    let game = |act: &str| format!("let init = Ai.{act}\nlet tick = (m, dt, tts) => m\n");
    let (first, _) = load(&[("game.fun", &game("chase")), ("ai.fun", ai)], &mut host, None);

    // The model may still hold `Ai.chase`, which reads `Ai.speed`.
    let edited = game("flee");
    let (second, _) = load(&[("game.fun", &edited), ("ai.fun", ai)], &mut host, Some(&first));
    assert!(second.global("Ai.speed").is_some());

    // Even after an edit that deletes both, and one that brings back `speed`.
    let (gone, _) = load(&[("game.fun", &edited), ("ai.fun", "let flee = (x) => 0.0 - x\n")], &mut host, Some(&second));
    assert!(gone.global("Ai.speed").is_none());
    let back = "let speed = T.live()\nlet flee = (x) => 0.0 - x\n";
    let (back, _) = load(&[("game.fun", &edited), ("ai.fun", back)], &mut host, Some(&gone));
    assert!(back.global("Ai.speed").is_some());

    // A program that never named `chase` skips it.
    let (fresh, _) = load(&[("game.fun", &edited), ("ai.fun", ai)], &mut host, None);
    assert!(fresh.global("Ai.speed").is_none());
}

#[test]
fn a_siblings_config_is_evaluated_though_nothing_names_it() {
    let mut host = TestHost::default();
    let adapter = "let rate = 80.0\nlet config = rate\nlet spare = 1.0\n";
    let (session, _) = load(&[("game.fun", "let init = 0.0\n"), ("adapter.fun", adapter)], &mut host, None);
    assert_eq!(num(&session, "Adapter.config"), 80.0);
    assert!(session.global("Adapter.spare").is_none());

    // Another role's entry (it has its own `init`) supplies nothing here.
    let server = "let init = 0.0\nlet config = T.live()\n";
    let (session, _) = load(&[("game.fun", "let init = 0.0\n"), ("server.fun", server)], &mut host, None);
    assert!(session.global("Server.config").is_none());
    assert_eq!(host.live_calls, 0);
}

#[test]
fn a_file_only_a_rejected_load_read_is_not_checked_again() {
    let mut host = TestHost::default();
    let data = "let level = T.read(\"level\")\nlet spare = T.read(\"spare\")\n";
    let reads = |name: &str| format!("let init = Data.{name}\n");
    let (running, _) = load(&[("game.fun", &reads("level")), ("data.fun", data)], &mut host, None);
    // A loader's last load, never installed: it read `spare`.
    let (rejected, _) = load(&[("game.fun", &reads("spare")), ("data.fun", data)], &mut host, None);

    let sources = [("game.fun", reads("level")), ("data.fun", data.to_string())];
    let sources = sources.into_iter().map(|(path, src)| (PathBuf::from(path), src)).collect();
    let project = load_sources_with_bundled_modules(sources, &[BundledModule::interface("T", T)]).ok().unwrap();
    let types = def_types(&project.module, &project.check_with_types().1);
    let reached = running.records().unwrap().reached();
    host.checked.clear();
    let (session, _) =
        Session::load_watched(&project.module, &mut host, Some(&rejected), reached, types, None, &mut ()).ok().unwrap();
    assert!(session.global("Data.spare").is_none());
    assert!(host.checked.is_empty(), "{:?}", host.checked);
}
