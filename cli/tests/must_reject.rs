//! Games `functor build` must reject, each at `must_reject/<code>/<name>.fun`:
//! the engine's own rules, in the shape a game breaks them. The language's are
//! in `functor-lang/tests/must_reject`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Every error code in the failed build's events; none if it succeeds.
fn codes(game: &Path) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    // A named role: `build` checks the hooks of those.
    let config = r#"{"language": "functor-lang", "entries": {"client": "game.fun"}}"#;
    std::fs::write(dir.path().join("functor.json"), config).unwrap();
    std::fs::copy(game, dir.path().join("game.fun")).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_functor"))
        .current_dir(dir.path())
        .args(["--json", "build"])
        .output()
        .unwrap();
    if run.status.code() != Some(1) {
        return Vec::new();
    }
    String::from_utf8(run.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| event["severity"] != "warning")
        .filter_map(|event| event["code"].as_str().map(String::from))
        .collect()
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths
}

#[test]
fn every_game_is_rejected_with_its_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/must_reject");
    let mut wrong = Vec::new();
    for dir in entries(&root) {
        let code = dir.file_name().unwrap().to_str().unwrap();
        for game in entries(&dir) {
            let found = codes(&game);
            if found.is_empty() || found.iter().any(|found| found != code) {
                wrong.push(format!("{}: got {found:?}", game.strip_prefix(&root).unwrap().display()));
            }
        }
    }
    assert!(wrong.is_empty(), "not rejected with only their directory's code:\n{}", wrong.join("\n"));
}
