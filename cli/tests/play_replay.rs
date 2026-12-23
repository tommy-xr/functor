//! `functor test --play` through the real binary: a failure's replay command
//! fails while the bug is there, and passes once it is fixed.

use std::path::Path;
use std::process::Command;

const GAME: &str = r#"
let init = 0.0
let input = (m, key, isDown) => if isDown && key == Key.Space then m + 1.0 else m
let tick = (m, dt, tts) => m
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))
let invariant = (m) => m < 3.0
"#;

/// Whether it passed, and all it printed.
fn test_play(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_functor"))
        .current_dir(dir)
        .args(["-d", "game", "test", "--play"])
        .args(args)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].map(|b| String::from_utf8_lossy(&b).into_owned()).concat();
    (out.status.success(), text)
}

#[test]
fn a_failure_replays_until_it_is_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("game");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("functor.json"), r#"{"language":"functor-lang","entry":"game.fun"}"#).unwrap();
    std::fs::write(project.join("game.fun"), GAME).unwrap();

    let (passed, text) = test_play(dir.path(), &[]);
    assert!(!passed, "{text}");
    let (_, file) = text.split_once("-d 'game' test --play --replay '").expect(&text);
    let written = Path::new(file.split_once('\'').unwrap().0);
    // Kept beside the project, and named from where the command runs.
    std::fs::copy(written, dir.path().join("kept.json")).unwrap();
    std::fs::remove_dir_all(written.parent().unwrap()).unwrap();

    let (passed, text) = test_play(dir.path(), &["--replay", "kept.json"]);
    assert!(!passed && text.contains("`invariant` failed") && text.contains("still fails"), "{text}");
    assert_eq!(text.matches("tap Space").count(), 3, "{text}");

    std::fs::write(project.join("game.fun"), GAME.replace("m + 1.0", "Math.min(2.0, m + 1.0)")).unwrap();
    let (passed, text) = test_play(dir.path(), &["--replay", "kept.json"]);
    assert!(passed && text.contains("no longer fails"), "{text}");

    let (passed, text) = test_play(dir.path(), &["--replay", "gone.json"]);
    assert!(!passed && text.contains("gone.json"), "{text}");
}
