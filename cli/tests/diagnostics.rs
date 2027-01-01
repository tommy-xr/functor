//! `functor --json build` / `test` through the real binary: each kind of
//! error's code, and where it starts and ends.

use std::process::Command;

fn json_events(command: &str, config: &str, files: &[(&str, &str)]) -> Vec<serde_json::Value> {
    formatted_events("--json", command, config, files)
}

fn formatted_events(flag: &str, command: &str, config: &str, files: &[(&str, &str)]) -> Vec<serde_json::Value> {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("project");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("functor.json"), config).unwrap();
    for (name, src) in files {
        std::fs::write(dir.join(name), src).unwrap();
    }
    let run = Command::new(env!("CARGO_BIN_EXE_functor"))
        .current_dir(&dir)
        .arg(flag)
        .args(command.split(' '))
        .output()
        .unwrap();
    assert!(!run.status.success(), "{command} should fail");
    String::from_utf8(run.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect()
}

/// The `diagnostic` and `error` events of `functor --json <command>` on a
/// project of `files`, as `type code start end`.
/// `command` may hold several words.
fn events(command: &str, config: &str, files: &[(&str, &str)]) -> Vec<String> {
    json_events(command, config, files)
        .into_iter()
        .filter(|event| event["type"] == "diagnostic" || event["type"] == "error")
        .map(|event| {
            let kind = event["type"].as_str().unwrap();
            match (event["code"].as_str(), event["line"].as_u64()) {
                (Some(code), Some(line)) => format!(
                    "{kind} {code} {line}:{} {}:{}",
                    event["col"], event["end_line"], event["end_col"]
                ),
                (Some(code), None) => format!("{kind} {code}"),
                (None, _) => kind.to_string(),
            }
        })
        .collect()
}

const ONE: &str = r#"{"language": "functor-lang", "entry": "game.fun"}"#;
const GAME: &str = "let init = 0.0\nlet tick = (m, dt, tts) => m\nlet draw = (m, tts) => 0.0\n";

#[test]
fn test_reports_the_largest_completed_property_body() {
    let src = "let inc = (n) => n + 1.0\n\
        expect forall (x in [1.0]) => inc(inc(x)) > x\n\
        expect false\n";
    let events = json_events("test", ONE, &[("game.fun", src)]);
    assert!(events.iter().any(|event| event["type"] == "info" && event["message"].as_str()
        .is_some_and(|s| s.ends_with("game.fun:2: max observed steps per case: 2"))));
}

#[test]
fn build_reports_a_code_and_a_range() {
    let build = |src: &str| events("build", ONE, &[("game.fun", src)]);
    assert_eq!(build("let = 3\n"), ["diagnostic parse.unexpected-token 1:5 1:6", "error"]);
    assert_eq!(build("let a = nope\n"), ["diagnostic name.unknown 1:9 1:13", "error"]);
    // The end can be on a later line, and is exclusive.
    assert_eq!(
        build("let f = (b: bool) =>\n  match b with\n  | true => 1.0\n"),
        ["diagnostic check.non-exhaustive 2:3 3:16", "error"]
    );
    assert_eq!(
        build(&format!("{GAME}let m = Asset.model(\"gone.glb\")\n")),
        ["diagnostic asset.missing 4:21 4:31", "error"]
    );
    // A read in a hook is found after the types check.
    assert_eq!(
        build("let init = 0.0\nlet tick = (m, dt, tts) => if File.exists(Path.of(\"a\")) then m else m\nlet draw = (m, tts) => 0.0\n"),
        ["diagnostic read.wrong-phase 2:31 2:42", "error"]
    );
}

#[test]
fn a_whole_file_problem_is_an_empty_range_at_its_top() {
    let cycle = [("game.fun", "let a = Utils.b\n"), ("utils.fun", "let b = Game.a\n")];
    assert_eq!(events("build", ONE, &cycle), ["diagnostic load.cycle 1:1 1:1", "error"]);
    let dashed = ONE.replace("game.fun", "my-game.fun");
    let named = events("build", &dashed, &[("my-game.fun", GAME)]);
    assert_eq!(named, ["diagnostic load.module-name 1:1 1:1", "error"]);
}

#[test]
fn an_entry_fault_puts_its_code_on_the_error_event() {
    let roles = r#"{"language": "functor-lang", "entries": {"client": "game.fun"}}"#;
    let build = |src: &str| events("build", roles, &[("game.fun", src)]);
    assert_eq!(build("let init = 0.0\n"), ["error entry.contract"]);
    assert_eq!(build(&GAME.replace("0.0\nlet tick", "Effect.none()\nlet tick")), ["error entry.contract"]);
}

/// These end the command instead of being listed, wherever they are found.
#[test]
fn a_fatal_program_fault_has_a_code_and_any_position_it_knows() {
    let build = |src: &str| events("build", ONE, &[("game.fun", &format!("{GAME}{src}"))]);
    assert_eq!(build("let config = 1.0\n"), ["error entry.contract"]);
    assert_eq!(build("let config = Launch.args()\n"), ["error read.wrong-phase 4:14 4:25"]);
    let broken = "let f = (x: float): Config.t requires x > 0.0 => Config.create()\nlet config = f(0.0)\n";
    assert_eq!(build(broken), ["error run.error 4:30 4:46"]);
    assert_eq!(events("build", ONE, &[]), ["error load.unreadable"]);
    let play = |src: &str| events("test --play", ONE, &[("game.fun", src)]);
    assert_eq!(play("let init = 0.0\n"), ["error entry.contract"]);
}

/// A replay skips the `expect`s, so it is the first to evaluate the program.
#[test]
fn a_replay_reports_a_load_fault_and_a_failed_game() {
    let play = |src: &str| {
        let replay = r#"{"version": 1, "game": 1, "step": 1, "failure": "", "acts": []}"#;
        events("test --play --replay replay.json", ONE, &[("game.fun", src), ("replay.json", replay)])
    };
    let broken = "let f = (x: float): float requires x > 0.0 => x\nlet init = f(0.0)\n";
    assert_eq!(play(&GAME.replace("let init = 0.0\n", broken)), ["error run.error 1:27 1:43"]);
    assert_eq!(play(&format!("{GAME}let invariant = (m) => false\n")), ["diagnostic play.failed", "error"]);
}

#[test]
fn a_misdeclared_entry_is_an_entry_fault() {
    let build = |entries: &str| {
        let config = format!(r#"{{"language": "functor-lang", {entries}}}"#);
        events("build", &config, &[("game.fun", GAME)])
    };
    assert_eq!(build(r#""entry": "game.fun", "entries": {}"#), ["error entry.contract"]);
    assert_eq!(build(r#""entries": {}"#), ["error entry.contract"]);
    assert_eq!(build(r#""entries": []"#), ["error entry.contract"]);
    let both = r#""entries": {"client": {"file": "game.fun", "module": "A", "prefix": "a"}}"#;
    assert_eq!(build(both), ["error entry.contract"]);
}

/// A web bundle can't hold an entry outside its project.
#[cfg(feature = "web")]
#[test]
fn a_web_entry_outside_the_project_is_an_entry_fault() {
    let config = ONE.replace("game.fun", "../game.fun");
    assert_eq!(events("build wasm", &config, &[("../game.fun", GAME)]), ["error entry.contract"]);
}

/// The fields consumers read before there were codes.
#[test]
fn the_other_fields_stay() {
    let event = json_events("build", ONE, &[("game.fun", "let a = 1.0 + \"x\"\n")])
        .into_iter()
        .find(|e| e["type"] == "diagnostic")
        .unwrap();
    assert_eq!(event["severity"], "error");
    assert!(event["file"].as_str().unwrap().ends_with("game.fun"));
    assert_eq!((&event["line"], &event["col"]), (&1.into(), &15.into()));
    assert_eq!(event["message"], "`+` needs float operands, got string");
    assert_eq!(event["source_line"], "let a = 1.0 + \"x\"");
}

#[test]
fn test_tells_a_false_expect_from_a_broken_one() {
    let test = |src: &str| events("test", ONE, &[("game.fun", src)]);
    assert_eq!(test("expect 1.0 == 2.0\n"), ["diagnostic expect.failed 1:1 1:18", "error"]);
    assert_eq!(
        test("let f = (x: float): bool requires x > 0.0 => true\nexpect f(0.0)\n"),
        ["diagnostic expect.error 2:1 2:14", "error"]
    );
}

#[test]
fn an_errored_expect_points_to_the_failing_contract_clause() {
    // `2 > 0` holds, so only the second clause can be the one that failed.
    let half = "let half = (x: float): float\n  requires x > 0.0\n  requires x < 2.0 => x / 2.0\n";
    let game = "expect Utils.half(2.0) == 1.0\nexpect 1.0 == 2.0\n";
    let events: Vec<_> = json_events("test", ONE, &[("utils.fun", half), ("game.fun", game)])
        .into_iter()
        .filter(|event| event["type"] == "diagnostic")
        .collect();
    let [errored, failed] = &events[..] else { panic!("{events:?}") };
    let [cause] = &errored["related"].as_array().unwrap()[..] else { panic!("{errored}") };
    assert!(cause["file"].as_str().unwrap().ends_with("utils.fun"));
    assert_eq!((&cause["line"], &cause["col"]), (&3.into(), &3.into()));
    assert_eq!((&cause["end_line"], &cause["end_col"]), (&3.into(), &19.into()));
    assert!(cause["message"].as_str().unwrap().contains("`requires x < 2.0`"), "{cause}");
    assert!(failed.get("related").is_none(), "{failed}");
}

#[test]
fn check_reports_the_same_static_diagnostics_as_test_and_build() {
    for src in [
        "let = 3\n",
        "let a = nope\n",
        "let a = 1.0 + \"x\"\n",
        "let tick = (m, dt, tts) => if File.exists(Path.of(\"a\")) then m else m\n",
    ] {
        let run = |command| events(command, ONE, &[("game.fun", src)]);
        let expected = run("build");
        assert!(expected[0].starts_with("diagnostic "), "{expected:?}");
        assert_eq!(run("check"), expected);
        assert_eq!(run("test"), expected);
    }
}

#[test]
fn check_skips_game_execution_and_asset_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("functor.json", ONE);
    write("game.fun", r#"
let settings = (x: float) requires x > 0.0 => Config.create()
let config = settings(0.0)
let model = Asset.model("missing.glb")
expect false
"#);
    write("sound.wav", "");
    let run = Command::new(env!("CARGO_BIN_EXE_functor"))
        .current_dir(dir.path())
        .args(["--json", "check"])
        .output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert!(!dir.path().join("assets.fun").exists());
    assert!(String::from_utf8(run.stdout).unwrap().contains("functor_lang_loaded"));
}

#[test]
fn a_contract_error_locates_the_false_conjunct() {
    let src = "let f = (x: float) requires x > 0.0 && x < 2.0 => x\nexpect f(2.0) == 2.0\n";
    let events = json_events("test", ONE, &[("game.fun", src)]);
    let event = events.iter().find(|e| e["code"] == "expect.error").unwrap();
    let cause = &event["related"][0];
    assert_eq!(cause["line"], 1);
    assert_eq!(cause["end_line"], 1);
    assert_eq!(cause["col"], 40);
    assert_eq!(cause["end_col"], 47);
    assert!(cause["message"].as_str().unwrap().contains("(2 < 2)"), "{cause}");
}

#[test]
fn diagnostic_format_groups_the_primary_location() {
    for command in ["check", "test", "build"] {
        let events = formatted_events("--diagnostic-format=json", command, ONE, &[("game.fun", "let a = nope\n")]);
        let diagnostic = events.iter().find(|e| e["code"] == "name.unknown").unwrap();
        for field in ["file", "line", "col", "end_line", "end_col"] {
            assert_eq!(diagnostic["primary"][field], diagnostic[field], "{diagnostic}");
        }
        assert_eq!(diagnostic["primary"]["col"], 9);
    }
    let src = "let f = (x: float) requires x > 0.0 && x < 2.0 => x\nexpect f(2.0) == 2.0\n";
    let events = formatted_events("--diagnostic-format=json", "test", ONE, &[("game.fun", src)]);
    let e = events.iter().find(|e| e["code"] == "expect.error").unwrap();
    assert_eq!(e["primary"]["line"], 2);
    assert_eq!(e["related"][0]["col"], 40);
    assert_eq!(e["related"][0]["end_col"], 47);
    assert!(json_events("test", ONE, &[("game.fun", src)]).iter().all(|e| e.get("primary").is_none()));
}
