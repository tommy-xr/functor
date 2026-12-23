// Each test binary uses the one it needs.
#![allow(dead_code)]

use std::path::PathBuf;

/// The `functor` CLI built in the same `target/<profile>` as this test, or
/// `None` before it is built. How deep under it cargo puts test binaries
/// differs between versions: `deps/`, or `build/<pkg>/<hash>/out/`.
fn built() -> Option<PathBuf> {
    let exe = std::env::current_exe().expect("locate test binary");
    let profile = exe
        .ancestors()
        .find(|dir| dir.ends_with("deps") || dir.ends_with("build"))?
        .parent()?;
    let bin = profile.join(format!("functor{}", std::env::consts::EXE_SUFFIX));
    bin.is_file().then_some(bin)
}

/// The CLI, which must be built first.
pub fn functor_bin() -> PathBuf {
    built().expect("build the CLI first (`cargo build --bin functor`)")
}

/// The CLI; `None` (the test skips) before it is built.
pub fn functor_bin_or_skip() -> Option<PathBuf> {
    built().or_else(|| {
        eprintln!("SKIPPED: build the CLI first (`cargo build --bin functor`)");
        None
    })
}
