//! `functor test --play` through the real binary: a failure's replay command
//! fails while the bug is there, and passes once it is fixed; its GIF is drawn
//! where there is a display.

use std::path::{Path, PathBuf};
use std::process::Command;

const GAME: &str = r#"
let init = 0.0
let input = (m, key, isDown) => if isDown && key == Key.Space then m + 1.0 else m
let tick = (m, dt, tts) => m
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
let invariant = (m) => m < 3.0
"#;

/// A directory with `source` as the project `game` in it, and the project's.
fn project(source: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("game");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("functor.json"), r#"{"language":"functor-lang","entry":"game.fun"}"#).unwrap();
    std::fs::write(project.join("game.fun"), source).unwrap();
    (dir, project)
}

/// Whether it passed, and all it printed.
fn test_play(dir: &Path, args: &[&str]) -> (bool, String) {
    let mut flags = vec!["--play"];
    flags.extend_from_slice(args);
    test(dir, &flags)
}

fn test(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_functor"))
        .current_dir(dir)
        .args(["-d", "game", "test"])
        .args(args)
        // Replay files land here (`TMP` on Windows).
        .env("TMPDIR", dir)
        .env("TMP", dir)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].map(|b| String::from_utf8_lossy(&b).into_owned()).concat();
    (out.status.success(), text)
}

#[test]
fn repeated_media_runs_keep_previous_images_separate() {
    let (dir, _) = project("expect true");
    let run = || {
        let (passed, text) = test(dir.path(), &["--media", "media"]);
        assert!(passed, "{text}");
        let line = text.lines().find_map(|line| line.split_once("Test media in ")).unwrap();
        PathBuf::from(line.1)
    };
    let first = run();
    // Stand in for the renderer on CI machines without a display.
    std::fs::write(first.join("expect-1.png"), b"previous").unwrap();
    let second = run();
    assert_ne!(first, second);
    assert_eq!(second.read_dir().unwrap().count(), 0);
    assert!(first.join("expect-1.png").exists());
}

#[test]
fn a_failure_replays_until_it_is_fixed() {
    let (dir, project) = project(GAME);

    let (passed, text) = test_play(dir.path(), &[]);
    assert!(!passed, "{text}");
    let (_, file) = text.split_once("-d 'game' test --play --replay '").expect(&text);
    let written = Path::new(file.split_once('\'').unwrap().0);
    // A machine with no display says so instead.
    let gif = Path::new(written).with_extension("gif");
    assert_eq!(gif.exists(), !text.contains("no GIF of it: drawing it needs a display"), "{text}");
    assert_eq!(gif.exists(), text.contains(gif.to_str().unwrap()), "{text}");
    // Kept beside the project, and named from where the command runs.
    std::fs::rename(written, dir.path().join("kept.json")).unwrap();

    let (passed, text) = test_play(dir.path(), &["--replay", "kept.json"]);
    assert!(!passed && text.contains("`invariant` failed") && text.contains("the replay fails"), "{text}");
    assert_eq!(text.matches("tap Space").count(), 3, "{text}");
    assert!(!text.contains("GIF") && !text.contains(".gif"), "a replay draws nothing: {text}");

    // The same game, but another step than the replay names, isn't drawn.
    let kept = std::fs::read_to_string(dir.path().join("kept.json")).unwrap();
    let mut other: serde_json::Value = serde_json::from_str(&kept).unwrap();
    other["step"] = (other["step"].as_u64().unwrap() + 1).into();
    std::fs::write(dir.path().join("other.json"), other.to_string()).unwrap();
    let (passed, text) = test_play(dir.path(), &["--replay", "other.json", "--gif", "late"]);
    assert!(!passed && text.contains("the game changed after it failed"), "{text}");

    // An edit that only puts the failure off, past the step it was found in.
    let later = GAME
        .replace("tts) => m\nlet draw", "tts) => if m >= 3.0 then m + 1.0 else m\nlet draw")
        .replace("m < 3.0", "m < 100.0");
    std::fs::write(project.join("game.fun"), later).unwrap();
    let (passed, text) = test_play(dir.path(), &["--replay", "kept.json"]);
    assert!(!passed && text.contains("(100 < 100)"), "{text}");
    // Neither it, nor the same failure drawn differently, is drawn as the replay's.
    for edited in [None, Some(GAME.replace("0.7), 1.0)", "0.7), 2.0)"))] {
        if let Some(edited) = edited {
            std::fs::write(project.join("game.fun"), edited).unwrap();
        }
        let (passed, text) = test_play(dir.path(), &["--replay", "kept.json", "--gif", "late"]);
        assert!(!passed && text.contains("the game changed after it failed"), "{text}");
    }

    // Another test's failure is not the replay's.
    let fixed = GAME.replace("m + 1.0", "Math.min(2.0, m + 1.0)") + "expect false\n";
    std::fs::write(project.join("game.fun"), fixed).unwrap();
    let (passed, text) = test_play(dir.path(), &["--replay", "kept.json"]);
    assert!(passed && text.contains("no longer fails"), "{text}");

    let (passed, text) = test_play(dir.path(), &["--replay", "gone.json"]);
    assert!(!passed && text.contains("gone.json"), "{text}");
}

/// Shows whichever page answered last, even one the player has left.
const PAGES: &str = r#"
type Msg = | Got(page: float, r: Net.HttpResponse)
let init = { page: 1.0, shown: 1.0, waiting: 0.0 }
let input = (m, key, isDown) =>
  if isDown && key == Key.Right then
    let page = m.page + 1.0 in
    ({ m with page: page, waiting: m.waiting + 1.0 }, Effect.httpGet($"https://example.invalid/{page}", (r) => Got(page, r)))
  else m
let update = (m, msg) => match msg with
  | Got(page, r) => { m with shown: page, waiting: m.waiting - 1.0 }
let tick = (m, dt, tts) => m
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), m.shown))
let invariant = (m) => m.waiting > 0.0 || m.shown == m.page
"#;

fn fixed_pages() -> String {
    PAGES.replace("Got(page, r) =>", "Got(page, r) => if page != m.page then { m with waiting: m.waiting - 1.0 } else")
}

#[test]
fn a_late_answer_replays_until_it_is_fixed() {
    let (dir, project) = project(PAGES);

    let (passed, text) = test_play(dir.path(), &[]);
    let faults = |text: &str| {
        let (_, faults) = text.split_once("  faults:\n").expect(text);
        faults.lines().take(2).map(str::to_string).collect::<Vec<_>>()
    };
    let found = faults(&text);
    assert!(!passed && found[0].starts_with("    the 1st HTTP request (GET https://example.invalid/2): fails, 3 steps late"), "{text}");
    assert_eq!(found[1], "    every other HTTP request: fails");
    let (_, file) = text.split_once("--replay '").expect(&text);
    let written = file.split_once('\'').unwrap().0;
    // Drawn from the same faults, in another process.
    assert_eq!(Path::new(written).with_extension("gif").exists(), !text.contains("no GIF of it"), "{text}");
    assert!(!text.contains("the game changed after it failed"), "{text}");

    let (passed, text) = test_play(dir.path(), &["--replay", written]);
    assert!(!passed && faults(&text) == found, "{text}");

    std::fs::write(project.join("game.fun"), fixed_pages()).unwrap();
    let (passed, text) = test_play(dir.path(), &["--replay", written]);
    assert!(passed && text.contains("no longer fails"), "{text}");
}

#[test]
fn a_request_that_just_fails_is_named_as_a_cause() {
    let source = PAGES.replace("shown: page, waiting: m.waiting - 1.0", "shown: (match r with | Net.Failure(e) => 0.0 | _ => m.page), waiting: 0.0");
    let (dir, _project) = project(&source);
    let (passed, text) = test_play(dir.path(), &[]);
    assert!(!passed && text.contains("  faults:\n    every HTTP request: fails\n"), "{text}");
}

#[test]
fn plain_test_replays_committed_inputs_and_http_faults_in_order() {
    let (dir, project) = project(PAGES);
    let replays = project.join("replays");
    std::fs::create_dir(&replays).unwrap();
    let plain = || test(dir.path(), &[]);
    let late = replays.join("late.json");
    std::fs::write(&late, r#"{
        "version": 2, "game": 1, "step": 5, "failure": "old message",
        "acts": [
            {"at": 1, "hold": 1, "input": {"key": "Right"}},
            {"at": 3, "hold": 1, "input": {"key": "Right"}}
        ],
        "faults": [{"request": 1, "late": 3, "answer": "failure"}]
    }"#).unwrap();
    std::fs::write(replays.join("README.md"), "ignored").unwrap();
    std::fs::write(replays.join("early.json"),
        r#"{"version":1,"game":2,"step":1,"failure":"old","acts":[]}"#).unwrap();

    let (passed, text) = plain();
    assert!(!passed && text.contains("3 steps late") && text.contains("invariant"), "{text}");
    assert!(text.find("early.json").unwrap() < text.find("late.json").unwrap(), "{text}");
    assert!(!text.contains("GIF"), "{text}");

    std::fs::write(project.join("game.fun"), fixed_pages()).unwrap();
    let (passed, text) = plain();
    assert!(passed && text.contains("late.json"), "{text}");

    std::fs::write(&late, "broken").unwrap();
    let (passed, text) = plain();
    assert!(!passed && text.contains("late.json") && text.contains("not a play-test replay"), "{text}");
    let (passed, text) = test_play(dir.path(), &["--replay", "game/replays/early.json"]);
    assert!(passed && !text.contains("late.json"), "{text}");
}

#[cfg(unix)]
#[test]
fn plain_test_follows_a_replay_link_and_reports_a_broken_one() {
    let (dir, project) = project(GAME);
    let replays = project.join("replays");
    std::os::unix::fs::symlink("fixtures", &replays).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(!passed && text.contains("replays"), "{text}");
    std::fs::create_dir(project.join("fixtures")).unwrap();
    std::os::unix::fs::symlink("../kept.json", replays.join("linked.json")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(!passed && text.contains("linked.json"), "{text}");
    std::fs::write(project.join("kept.json"),
        r#"{"version":1,"game":1,"step":1,"failure":"old","acts":[]}"#).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed && text.contains("linked.json"), "{text}");
}

fn assert_fault_replays(dir: &Path, games: &str, name: &str, fault: &str) {
    let (passed, text) = test_play(dir, &["--games", games]);
    assert!(!passed && text.contains(fault), "{text}");
    let (_, file) = text.split_once("--replay '").expect(&text);
    let replays = dir.join("game/replays");
    std::fs::create_dir(&replays).unwrap();
    std::fs::copy(file.split_once('\'').unwrap().0, replays.join(name)).unwrap();
    let (passed, text) = test(dir, &[]);
    assert!(!passed && text.contains(name) && text.contains(fault), "{text}");
}

#[test]
fn play_and_committed_replays_use_shared_modules() {
    let (dir, project) = project(&GAME.replace("let init = 0.0", "let init = Common.initial"));
    std::fs::write(project.join("functor.json"),
        r#"{"language":"functor-lang","entry":"game.fun","sources":["../shared"]}"#).unwrap();
    let shared = dir.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    let module = shared.join("common.fun");
    std::fs::write(&module, "let initial = 3.0").unwrap();

    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
    let (passed, text) = test_play(dir.path(), &["--games", "1"]);
    assert!(!passed && text.contains("invariant") && text.contains("step 0"), "{text}");

    let replays = project.join("replays");
    std::fs::create_dir(&replays).unwrap();
    std::fs::write(replays.join("start.json"),
        r#"{"version":1,"game":1,"step":0,"failure":"initial state","acts":[]}"#).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(!passed && text.contains("start.json") && text.contains("step 0"), "{text}");
    std::fs::write(module, "let initial = 0.0").unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed && text.contains("start.json"), "{text}");
}

#[test]
fn a_missing_save_replays_from_the_project() {
    let source = r#"
type Msg = | Loaded(slot: Option.t<float>)
let init = 0.0
let tick = (m, dt, tts) =>
  if m == 0.0 && dt > 0.0 then
    (1.0, Effect.batch([Persistence.save("score", 7.0), Persistence.load("score", Loaded)]))
  else m
let update = (m, msg) => match msg with | Loaded(slot) => Option.defaultValue(-1.0, slot)
let invariant = (m) => m >= 0.0
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
"#;
    let (dir, project) = project(source);
    assert_fault_replays(dir.path(), "2", "score.json", "Persistence.load #1");
    // An edit can fail before the load the replay names.
    std::fs::write(project.join("game.fun"), source.replace("m >= 0.0", "m > 0.0")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(!passed && text.contains("invariant") && !text.contains("Persistence.load #1"), "{text}");
    std::fs::write(project.join("game.fun"), source.replace("-1.0", "1.0")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
}

#[test]
fn a_late_preload_replays_from_the_project() {
    let source = r#"
type Msg = | Background | Ready
let init = 0.0
let tick = (m, dt, tts) =>
  if dt == 0.0 || m < 0.0 then m
  else if m == 0.0 then (1.0, Effect.batch([
    Effect.preload(Asset.model("sky.glb")),
    Effect.preloadThen(Asset.model("land.glb"), Background),
    Effect.preloadThen(Asset.model("ship.glb"), Ready)]))
  else m + 1.0
let update = (m, msg) => match msg with | Background => m | Ready => -1.0
let invariant = (m) => m < 4.0
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
"#;
    let (dir, project) = project(source);
    assert_fault_replays(dir.path(), "5", "ship.json", "Effect.preloadThen #2 callback delayed by 3 steps");
    std::fs::write(project.join("game.fun"), source.replace("m < 4.0", "m < 5.0")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
}

#[test]
fn a_failed_file_job_replays_from_the_project() {
    let source = r#"
type Msg = | Loaded(r: Result.t<Bytes.t, File.error>)
let init = 0.0
let tick = (m, dt, tts) =>
  if dt > 0.0 && m == 0.0 then (1.0, File.load(Path.of("level.bin"), Loaded)) else m
let update = (m, msg) =>
  match msg with
  | Loaded(result) =>
    (match result with
     | Result.Ok(_) => 2.0
     | Result.Error(e) => (match e with | File.Failed(_) => -1.0 | _ => -2.0))
let invariant = (m) => m >= 0.0
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
"#;
    let (dir, project) = project(source);
    std::fs::write(project.join("level.bin"), b"level").unwrap();
    assert_fault_replays(dir.path(), "6", "level.json", "worker job #1");
    std::fs::write(project.join("game.fun"), source.replace("-1.0", "2.0")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
}

#[test]
fn a_failed_listener_replays_without_opening_a_socket() {
    let source = r#"
type Msg = | Event(ev: Net.NetEvent)
let init = false
let tick = (m, dt, tts) => m
let subscriptions = (m) => Sub.listen("127.0.0.1:9001", Event)
let update = (m, msg) =>
  match msg with
  | Event(ev) => (match ev with | Net.Error(id, _) => id == 0.0 | _ => false)
let invariant = (m) => not m
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
"#;
    let (dir, project) = project(source);
    assert_fault_replays(dir.path(), "2", "listen.json", "connection attempt #1");
    std::fs::write(project.join("game.fun"), source.replace("id == 0.0", "false")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
}

#[test]
fn a_mid_game_disconnect_replays_from_the_project() {
    let source = r#"
type Msg = | Event(ev: Net.NetEvent)
let init = 0.0
let tick = (m, dt, tts) => m
let subscriptions = (m) => Sub.listen("127.0.0.1:9001", Event)
let update = (m, msg) =>
  match msg with
  | Event(ev) =>
    (match ev with
     | Net.Connected(id) => id
     | Net.Disconnected(id) => if m == id && id > 0.0 then -1.0 else m
     | _ => m)
let invariant = (m) => m >= 0.0
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
"#;
    let (dir, project) = project(source);
    assert_fault_replays(dir.path(), "5", "drop.json", "connection #1 disconnects after 1 step");
    std::fs::write(project.join("game.fun"), source.replace("-1.0", "0.0")).unwrap();
    let (passed, text) = test(dir.path(), &[]);
    assert!(passed, "{text}");
}
