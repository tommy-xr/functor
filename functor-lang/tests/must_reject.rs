//! Programs the language must reject, each at `must_reject/<code>/<name>.fun`
//! (or `<name>/game.fun`, with siblings): a rule that stops firing, or fires
//! with another code, fails here.

use std::path::{Path, PathBuf};

use functor_lang::{project, Code};

/// Every code `file`'s project reports, as `functor-lang check` would.
fn codes(file: &Path) -> Vec<Code> {
    let entry = file.join("game.fun");
    let loaded = if file.is_dir() {
        project::load(&entry)
    } else {
        project::load_single_file(Path::new("game.fun"), &std::fs::read_to_string(file).unwrap(), &[])
    };
    match loaded {
        Ok(project) => project.check().into_iter().map(|error| error.code).collect(),
        Err(error) => vec![error.code],
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths
}

#[test]
fn every_fixture_is_rejected_with_its_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/must_reject");
    let mut wrong = Vec::new();
    let mut pinned = Vec::new();
    for dir in entries(&root) {
        let code = dir.file_name().unwrap().to_str().unwrap().to_string();
        for file in entries(&dir) {
            let found = codes(&file);
            if found.is_empty() || found.iter().any(|found| found.as_str() != code) {
                wrong.push(format!("{}: got {found:?}", file.strip_prefix(&root).unwrap().display()));
            }
            pinned.push(code.clone());
        }
    }
    assert!(wrong.is_empty(), "not rejected with only their directory's code:\n{}", wrong.join("\n"));

    // A new language code needs a program that earns it. Not these two: git
    // can't hold an unreadable file, and the entry here is always `game.fun`
    // (`cli/tests/diagnostics.rs` has a badly named one).
    let missing: Vec<&str> = Code::ALL
        .iter()
        .map(|code| code.as_str())
        .filter(|code| ["parse.", "load.", "name.", "check."].iter().any(|area| code.starts_with(area)))
        .filter(|code| !["load.unreadable", "load.module-name"].contains(code))
        .filter(|code| !pinned.iter().any(|pinned| pinned == code))
        .collect();
    assert!(missing.is_empty(), "no fixture for {missing:?}");
}
