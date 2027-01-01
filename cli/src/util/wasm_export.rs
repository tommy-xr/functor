//! `build wasm`: write the project as a self-contained static web bundle in
//! `dist/web/` — exactly what the wasm dev server serves (the rendered
//! Functor Lang index page, the embedded runtime `pkg/`, and the project's
//! files), written to disk instead of served. The invariant: anything that
//! runs under `run wasm` runs exported with the same file set — except
//! hidden entries and the reserved output names, which the exporter errors
//! on (modules) or reports (everything else) rather than shipping a
//! silently broken bundle. The folder works on any static host: zip it for
//! itch.io (HTML5), push it to GitHub Pages, `python -m http.server` it.
//!
//! The whole project directory is copied (minus hidden entries and the
//! reserved output names below) rather than a statically discovered file
//! set: asset locators are runtime strings inside Asset values
//! (`Scene.model(Asset.model("shark.glb"))`, `Texture.file(…)`, or
//! computed), and a non-embedded `.gltf` references external `.bin`/texture
//! files from *inside* the glTF — no source scan can see either, and a
//! missing asset degrades to the invisible fallback, the worst failure mode
//! for a published game. Copy-everything is the only rule that keeps the
//! run-wasm ↔ export invariant. A best-effort lint (below) still catches the
//! common case of literal-referenced assets that were never fetched.

use std::collections::BTreeSet;
use std::io::Error;
use std::path::{Path, PathBuf};

use super::wasm_dev_server::{
    open_shared, project_file_urls, render_functor_lang_index, JS_FILE_1, PAGE_GLUE_JS, SCRUBBER_JS,
    TIMELINE_MODEL_JS, WASM_FILE,
};

/// Names at the project root the exporter owns in the bundle: its output dir
/// and the runtime files it writes (the index page, the `pkg/` wasm bundle,
/// and the shared page modules). Project files with these names are
/// skipped (and reported via [`WasmExport::shadowed`]) rather than merged —
/// merging a project `pkg/` with the runtime's would leave stray files
/// beside the wasm bundle.
const RESERVED_ROOT: &[&str] = &[
    "dist",
    "index.html",
    "page-glue.js",
    "pkg",
    "scrubber.js",
    "timeline-model.js",
];

#[derive(Debug)]
pub struct WasmExport {
    /// The bundle directory: `<project>/dist/web`.
    pub out_dir: PathBuf,
    /// Project files copied into the bundle (excludes the runtime files).
    pub file_count: usize,
    /// Total bytes of those project files.
    pub project_bytes: u64,
    /// Bytes of the embedded runtime files written alongside them.
    pub runtime_bytes: u64,
    /// String-literal asset references that will NOT be in the bundle
    /// (missing from the project dir, or absolute/`..`/hidden paths).
    pub missing_assets: Vec<String>,
    /// Root-level project entries skipped because their names are reserved.
    pub shadowed: Vec<String>,
    /// Symlinked directories (or broken links) skipped by the copy.
    pub skipped_symlinks: Vec<String>,
}

/// Export the project as a static web bundle. `dist/web` is wiped first so a
/// file deleted from the project can't linger in the bundle.
pub fn export_functor_lang_wasm(
    working_directory: &str,
    entry: &str,
    mouse_capture: bool,
    cursor: &str,
    prefix: &str,
    module: &str,
    external: &[String],
) -> Result<WasmExport, Error> {
    let root = Path::new(working_directory);

    // Every module baked into the index's file list must be fetchable from
    // the bundle — a listed-but-uncopied module 404s at load time, a broken
    // bundle. Validate BEFORE the destructive wipe below, and fail loud.
    let files = project_file_urls(working_directory, entry)?;
    let unbundleable: Vec<&str> = files.urls
        .iter()
        .filter(|f| !files.shared.contains_key(*f) && !in_bundle(root, f))
        .map(|f| f.as_str())
        .collect();
    if !unbundleable.is_empty() {
        return Err(Error::other(format!(
            "module(s) that can't ship in the bundle (hidden path segment, or a reserved \
name {RESERVED_ROOT:?} at the project root): {} — rename or move them",
            unbundleable.join(", ")
        )));
    }

    let out = root.join("dist").join("web");
    // Refuse to wipe through a symlink: `remove_dir_all` follows an
    // intermediate `dist` symlink and would delete the link TARGET's
    // contents — potentially outside the project.
    for link in [root.join("dist"), out.clone()] {
        let is_symlink = link
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink());
        if is_symlink {
            return Err(Error::other(format!(
                "{} is a symlink — refusing to wipe and export through it",
                link.display()
            )));
        }
    }
    if out.exists() {
        let destination = out.canonicalize()?;
        if files.source_dirs.iter().any(|source| source.starts_with(&destination)) {
            return Err(Error::other("refusing to erase shared sources inside dist/web"));
        }
        std::fs::remove_dir_all(&out)?;
    }

    let shadowed: Vec<String> = RESERVED_ROOT
        .iter()
        .filter(|name| root.join(name).exists() && **name != "dist")
        .map(|name| name.to_string())
        .collect();

    let mut stats = CopyStats::default();
    let skip: Vec<PathBuf> = external
        .iter()
        .filter_map(|dir| std::fs::canonicalize(root.join(dir)).ok())
        .collect();
    // Copy local shared modules only through open_shared, at their reserved URLs.
    let shared = files.shared.values().cloned().collect();
    copy_project(&root.canonicalize()?, &out, true, &skip, &shared, &mut stats)?;

    if !files.shared.is_empty() {
        std::fs::create_dir(out.join("__functor_shared"))?;
    }
    for (url, source) in &files.shared {
        let mut module = open_shared(source)?;
        stats.bytes += std::io::copy(&mut module, &mut std::fs::File::create(out.join(url))?)?;
        stats.files += 1;
    }

    // The runtime files go in last so nothing in the project can shadow them.
    std::fs::write(
        out.join("index.html"),
        render_functor_lang_index(entry, &files.urls, mouse_capture, cursor, prefix, module, true),
    )?;
    std::fs::write(out.join("scrubber.js"), SCRUBBER_JS)?;
    std::fs::write(out.join("page-glue.js"), PAGE_GLUE_JS)?;
    std::fs::write(out.join("timeline-model.js"), TIMELINE_MODEL_JS)?;
    let pkg = out.join("pkg");
    std::fs::create_dir_all(&pkg)?;
    std::fs::write(pkg.join("functor_runtime_web.js"), JS_FILE_1)?;
    std::fs::write(pkg.join("functor_runtime_web_bg.wasm"), WASM_FILE)?;

    Ok(WasmExport {
        missing_assets: missing_asset_references(&out, &files.urls),
        out_dir: out,
        file_count: stats.files,
        project_bytes: stats.bytes,
        runtime_bytes: (JS_FILE_1.len()
            + WASM_FILE.len()
            + SCRUBBER_JS.len()
            + PAGE_GLUE_JS.len()
            + TIMELINE_MODEL_JS.len()) as u64,
        shadowed,
        skipped_symlinks: stats.skipped_symlinks,
    })
}

#[derive(Default)]
struct CopyStats {
    files: usize,
    bytes: u64,
    skipped_symlinks: Vec<String>,
}

/// Recursive project copy: skips hidden entries everywhere (`.git`,
/// `.DS_Store`) and the reserved names at the root only. Symlinked FILES
/// copy through (`fs::copy` reads the target — a linked shared asset is a
/// real workflow), but symlinked DIRECTORIES are skipped and reported:
/// following one can recurse forever (a link to an ancestor) or vacuum an
/// external tree into the bundle. `skip`: canonical `external` folders, never
/// bundled, not even through a symlinked file.
fn copy_project(
    src: &Path,
    dst: &Path,
    is_root: bool,
    skip: &[PathBuf],
    shared: &std::collections::HashSet<PathBuf>,
    stats: &mut CopyStats,
) -> Result<(), Error> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        if is_root && RESERVED_ROOT.contains(&name_str.as_ref()) {
            continue;
        }
        let from = entry.path();
        if shared.contains(&from) {
            continue;
        }
        let skipped = || {
            std::fs::canonicalize(&from)
                .is_ok_and(|target| shared.contains(&target) || skip.iter().any(|dir| target.starts_with(dir)))
        };
        let to = dst.join(&name);
        // no-follow, so symlinks are decided here and never recursed into
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            match std::fs::metadata(&from) {
                Ok(_) if skipped() => {}
                Ok(m) if m.is_file() => {
                    stats.bytes += std::fs::copy(&from, &to)?;
                    stats.files += 1;
                }
                // A symlinked dir or a broken link: skip + report.
                _ => stats.skipped_symlinks.push(from.display().to_string()),
            }
        } else if file_type.is_dir() {
            if !skipped() {
                copy_project(&from, &to, false, skip, shared, stats)?;
            }
        } else {
            stats.bytes += std::fs::copy(&from, &to)?;
            stats.files += 1;
        }
    }
    Ok(())
}

/// Best-effort missing-asset lint: every string literal in the project's
/// `.fun`/`.funi` sources that looks like an asset path should resolve to a
/// file the bundle carries (wasm fetches asset paths as URLs relative to the
/// page, i.e. relative to the project dir). Absolute or `..` paths work
/// natively but can never be in the bundle, so they're flagged even when the
/// file exists. Computed paths (`"fish" ++ ".glb"`) are invisible to this
/// scan — hence warn-only, never a gate — but it catches the common case:
/// gitignored models that were never fetched, producing a bundle that
/// silently renders fallbacks.
fn missing_asset_references(root: &Path, files: &[String]) -> Vec<String> {
    let mut missing = BTreeSet::new();
    for path in files {
        let Ok(src) = std::fs::read_to_string(root.join(path)) else {
            continue;
        };
        // A lex failure just skips the file: the build's typecheck gate
        // already ran, so this only happens for sources it also rejected.
        let Ok(tokens) = functor_lang::lexer::lex(&src, 0) else {
            continue;
        };
        for token in tokens {
            if let functor_lang::lexer::TokenKind::Str(s) = token.kind {
                if is_asset_path(&s) && !in_bundle(root, &s) {
                    missing.insert(s);
                }
            }
        }
    }
    missing.into_iter().collect()
}

fn is_asset_path(s: &str) -> bool {
    // A URL ("https://cdn/x.png") is fetched remotely, not from the bundle.
    !s.contains("://") && functor_runtime_common::asset::is_project_asset_file(Path::new(s))
}

/// Will the path `s` be present in the exported bundle at the URL the
/// runtime fetches? Mirrors the copy rules: relative, inside the project,
/// no hidden segments, not under a reserved root name.
fn in_bundle(root: &Path, s: &str) -> bool {
    let path = Path::new(s);
    if path.is_absolute() {
        return false;
    }
    let mut segments = s.split(['/', '\\']);
    if segments
        .next()
        .is_some_and(|first| RESERVED_ROOT.contains(&first))
    {
        return false;
    }
    // A `.`-prefixed segment is excluded by the copy's hidden-file rule,
    // and `..` (also caught here) escapes the project.
    if s.split(['/', '\\'])
        .any(|seg| seg != "." && seg.starts_with('.'))
    {
        return false;
    }
    root.join(path).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

    /// A unique temp project dir, removed on drop (same pattern as the
    /// `init` command's tests).
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let suffix = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "functor-export-{name}-{}-{suffix}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn shared_sources_in_the_output_survive_a_refused_export() {
        let dir = TestDir::new("shared-output");
        dir.write("game.fun", "let init = 0");
        dir.write("functor.json", r#"{"sources":["dist/web/shared"]}"#);
        dir.write("dist/web/shared/notes.txt", "keep");
        let wd = dir.path().to_str().unwrap();
        let err = export_functor_lang_wasm(wd, "game.fun", false, "visible", "", "", &[]).unwrap_err();
        assert!(err.to_string().contains("refusing to erase"));
        assert!(dir.path().join("dist/web/shared/notes.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn source_link_in_output_survives_a_refused_export() {
        let dir = TestDir::new("shared-link");
        dir.write("game.fun", "let init = 0");
        dir.write("functor.json", r#"{"sources":["dist/web/shared"]}"#);
        dir.write("dist/web/notes.txt", "keep");
        dir.write("common/data.fun", "let answer = 42");
        let link = dir.path().join("dist/web/shared");
        std::os::unix::fs::symlink("../../common", &link).unwrap();
        let wd = dir.path().to_str().unwrap();
        let err = export_functor_lang_wasm(wd, "game.fun", false, "visible", "", "", &[]).unwrap_err();
        assert!(err.to_string().contains("directory symlink"));
        assert!(link.join("data.fun").exists());
    }

    #[cfg(unix)]
    #[test]
    fn shared_sibling_alias_fails_before_rendering_the_index() {
        let dir = TestDir::new("shared-alias");
        dir.write("functor.json", r#"{"sources":["shared"]}"#);
        dir.write("game.fun", "let init = Common.answer");
        dir.write("shared/common.fun", "let answer = 42");
        std::os::unix::fs::symlink("shared/common.fun", dir.path().join("alias.fun")).unwrap();
        let result = project_file_urls(dir.path().to_str().unwrap(), "game.fun");
        assert!(result.err().unwrap().to_string().contains("alias.fun aliases a shared module"));
    }

    #[tokio::test]
    async fn local_shared_modules_have_one_route() {
        let dir = TestDir::new("local-shared");
        dir.write("functor.json", r#"{"sources":["my shared"]}"#);
        dir.write("game.fun", "let init = Common.answer");
        dir.write("my shared/common.fun", "let answer = 42");
        let files = project_file_urls(dir.path().to_str().unwrap(), "game.fun").unwrap();
        let route = crate::util::wasm_dev_server::project_route(dir.path().canonicalize().unwrap(), files.shared);
        assert_eq!(warp::test::request().path("/my%20shared/common.fun").reply(&route).await.status(), 404);
        assert_eq!(warp::test::request().path("/__functor_shared/common.fun").reply(&route).await.status(), 200);
        assert_eq!(warp::test::request().path("/MY%20SHARED/Common.fun").reply(&route).await.status(), 404);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("my shared", dir.path().join("alias")).unwrap();
            assert_eq!(warp::test::request().path("/alias/common.fun").reply(&route).await.status(), 404);
            std::os::unix::fs::symlink("my shared/common.fun", dir.path().join("alias.txt")).unwrap();
            assert_eq!(warp::test::request().path("/alias.txt").reply(&route).await.status(), 404);
        }
        let wd = dir.path().to_str().unwrap();
        let export = export_functor_lang_wasm(wd, "game.fun", false, "visible", "", "", &[]).unwrap();
        assert!(!export.out_dir.join("my shared/common.fun").exists());
        assert_eq!(fs::read_to_string(export.out_dir.join("__functor_shared/common.fun")).unwrap(), "let answer = 42");
    }

    #[tokio::test]
    async fn shared_modules_ship_without_other_files() {
        let dir = TestDir::new("shared");
        dir.write("game/functor.json", r#"{"entry":"my game/game.fun","sources":["../shared #25%"]}"#);
        dir.write("game/my game/game.fun", "let init = Common.answer");
        dir.write("shared #25%/common.fun", "let answer = 42");
        dir.write("shared #25%/private.txt", "skip");
        let root = dir.path().join("game");
        let wd = root.to_str().unwrap();
        let files = project_file_urls(wd, "my game/game.fun").unwrap();
        assert_eq!(files.urls, ["my game/game.fun", "__functor_shared/common.fun"]);
        let route = crate::util::wasm_dev_server::project_route(root.canonicalize().unwrap(), files.shared);
        let response = warp::test::request().path("/__functor_shared/common.fun").reply(&route).await;
        assert_eq!(response.body(), "let answer = 42");
        assert_eq!(warp::test::request().path("/__functor_shared/private.txt").reply(&route).await.status(), 404);
        let export = export_functor_lang_wasm(wd, "my game/game.fun", false, "visible", "", "", &[]).unwrap();
        assert_eq!(fs::read_to_string(export.out_dir.join("__functor_shared/common.fun")).unwrap(), "let answer = 42");
        assert!(!export.out_dir.join("__functor_shared/private.txt").exists());
        #[cfg(unix)]
        {
            let module = dir.path().join("shared #25%/common.fun");
            fs::rename(&module, module.with_extension("old")).unwrap();
            std::os::unix::fs::symlink("private.txt", &module).unwrap();
            assert_eq!(warp::test::request().path("/__functor_shared/common.fun").reply(&route).await.status(), 404);
            let parent = module.parent().unwrap();
            fs::rename(parent, dir.path().join("moved")).unwrap();
            dir.write("other/common.fun", "let answer = 0");
            std::os::unix::fs::symlink("other", parent).unwrap();
            assert_eq!(warp::test::request().path("/__functor_shared/common.fun").reply(&route).await.status(), 404);
        }
    }

    #[test]
    fn exports_the_dev_server_file_set() {
        let dir = TestDir::new("fileset");
        dir.write("game.fun", "let init = 0");
        dir.write("pieces.fun", "let helper = 1");
        dir.write("model.glb", "glb-bytes");
        dir.write("tex/wall.png", "png-bytes");
        dir.write(".DS_Store", "junk");
        dir.write("dist/web/stale.txt", "from a previous export");
        dir.write("ss2/mesh/a.bin", "external: never bundled");
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            dir.path().join("ss2/mesh/a.bin"),
            dir.path().join("alias.bin"),
        )
        .unwrap();

        let wd = dir.path().to_string_lossy().to_string();
        let export = export_functor_lang_wasm(
            &wd,
            "game.fun",
            false,
            "visible",
            "",
            "",
            &["ss2/".to_string()],
        )
        .unwrap();

        let out = &export.out_dir;
        assert!(!out.join("ss2").exists(), "external folders aren't bundled");
        assert!(!out.join("alias.bin").exists(), "nor through a symlink");
        let index = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(index.contains("window.__functorRelease = true;"));
        assert!(index.contains("window.__functorLangGamePath = \"game.fun\""));
        assert!(index.contains("window.__functorCursorPolicy = \"visible\""));
        assert!(
            index.contains("\"pieces.fun\""),
            "sibling module in the file list"
        );
        assert!(!fs::read(out.join("pkg/functor_runtime_web_bg.wasm"))
            .unwrap()
            .is_empty());
        assert!(!fs::read(out.join("pkg/functor_runtime_web.js"))
            .unwrap()
            .is_empty());
        assert!(
            fs::read_to_string(out.join("scrubber.js"))
                .unwrap()
                .contains("mountScrubber"),
            "the shared scrubber component ships with the bundle"
        );
        assert!(
            fs::read_to_string(out.join("page-glue.js"))
                .unwrap()
                .contains("setupInput"),
            "the shared page glue ships with the bundle"
        );
        assert!(
            fs::read_to_string(out.join("timeline-model.js"))
                .unwrap()
                .contains("deriveTimelineView"),
            "the scrubber's functional core ships with the bundle"
        );
        assert!(out.join("game.fun").is_file());
        assert!(out.join("pieces.fun").is_file());
        assert!(out.join("model.glb").is_file());
        assert!(out.join("tex/wall.png").is_file());
        assert!(!out.join(".DS_Store").exists(), "hidden files are excluded");
        assert!(
            !out.join("stale.txt").exists(),
            "stale output is wiped, not carried over"
        );
        assert!(
            !out.join("dist").exists(),
            "the output dir is never copied into itself"
        );
        // game.fun + pieces.fun + model.glb + tex/wall.png
        assert_eq!(export.file_count, 4);
        assert!(export.shadowed.is_empty());
    }

    /// A role's binding prefix rides the exported bundle's page, not just the
    /// dev server's.
    #[test]
    fn exports_the_entry_prefix() {
        let dir = TestDir::new("prefix");
        dir.write("game.fun", "let init = 0");

        let wd = dir.path().to_string_lossy().to_string();
        let export =
            export_functor_lang_wasm(&wd, "game.fun", false, "visible", "server", "", &[]).unwrap();

        let index = fs::read_to_string(export.out_dir.join("index.html")).unwrap();
        assert!(index.contains("window.__functorLangEntryPrefix = \"server\""));
    }

    /// …and so does a role's inline entry MODULE — `build wasm` bakes it into
    /// the exported page's boot config, so the bundle plays the right role.
    #[test]
    fn exports_the_entry_module() {
        let dir = TestDir::new("module");
        dir.write("game.fun", "let init = 0");

        let wd = dir.path().to_string_lossy().to_string();
        let export =
            export_functor_lang_wasm(&wd, "game.fun", false, "visible", "", "Server", &[]).unwrap();

        let index = fs::read_to_string(export.out_dir.join("index.html")).unwrap();
        assert!(index.contains("window.__functorLangEntryModule = \"Server\""));
        assert!(index.contains("window.__functorLangEntryPrefix = \"\""));
    }

    #[test]
    fn reserved_root_names_are_skipped_and_reported() {
        let dir = TestDir::new("reserved");
        dir.write("game.fun", "let init = 0");
        dir.write("index.html", "<html>the project's own page</html>");
        dir.write("pkg/junk.js", "not the runtime");

        let wd = dir.path().to_string_lossy().to_string();
        let export =
            export_functor_lang_wasm(&wd, "game.fun", true, "captured", "", "", &[]).unwrap();

        let out = &export.out_dir;
        let index = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(
            index.contains("__functorLangGamePath"),
            "the bundle's index wins"
        );
        assert!(
            !out.join("pkg/junk.js").exists(),
            "no merge into the runtime pkg/"
        );
        assert_eq!(export.shadowed, vec!["index.html", "pkg"]);
    }

    #[test]
    fn lint_flags_missing_literal_assets_only() {
        let dir = TestDir::new("lint");
        dir.write("present.wav", "riff");
        dir.write("pkg/tex.png", "exists but reserved — the copy skips it");
        dir.write(
            "game.fun",
            r#"// a comment mentioning ghost.glb is not a reference
let init = 0
let a = "missing.glb"
let b = "present.wav"
let c = "../outside.png"
let d = "/abs/path.jpg"
let e = "notes.txt"
let f = "https://cdn.example/remote.png"
let g = "pkg/tex.png"
"#,
        );

        let missing = missing_asset_references(dir.path(), &["game.fun".to_owned()]);
        assert_eq!(
            missing,
            vec![
                "../outside.png",
                "/abs/path.jpg",
                "missing.glb",
                "pkg/tex.png"
            ],
            "missing + unbundleable flagged; present / non-asset / comments / URLs not"
        );
    }

    #[test]
    fn hidden_sibling_modules_are_skipped_not_bundled() {
        let dir = TestDir::new("hidden-module");
        dir.write("game.fun", "let init = 0");
        // A dot-prefixed sibling (an editor temp file like `.#game.fun`) is
        // filtered by project loading (functor_lang::project skips non-loadable
        // stems), so it's neither listed in the index nor copied. The export
        // succeeds with only the entry — the hidden file never reaches it.
        dir.write(".hidden.fun", "let ghost = 1");

        let wd = dir.path().to_string_lossy().to_string();
        let export =
            export_functor_lang_wasm(&wd, "game.fun", true, "captured", "", "", &[]).unwrap();
        assert_eq!(export.file_count, 1, "only game.fun ships");
        assert!(
            !export.out_dir.join(".hidden.fun").exists(),
            "hidden sibling not bundled"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_output_is_refused() {
        let dir = TestDir::new("symlink-out");
        dir.write("game.fun", "let init = 0");
        dir.write("elsewhere/precious.txt", "do not delete");
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), dir.path().join("dist")).unwrap();

        let wd = dir.path().to_string_lossy().to_string();
        let err =
            export_functor_lang_wasm(&wd, "game.fun", true, "captured", "", "", &[]).unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(
            dir.path().join("elsewhere/precious.txt").is_file(),
            "the link target was not wiped"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_copy_but_symlinked_dirs_are_skipped() {
        let dir = TestDir::new("symlink-copy");
        dir.write("game.fun", "let init = 0");
        dir.write("shared/model.glb", "glb-bytes");
        std::os::unix::fs::symlink(
            dir.path().join("shared/model.glb"),
            dir.path().join("linked.glb"),
        )
        .unwrap();
        // A directory symlink to an ancestor — following it would recurse.
        std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();

        let wd = dir.path().to_string_lossy().to_string();
        let export =
            export_functor_lang_wasm(&wd, "game.fun", true, "captured", "", "", &[]).unwrap();
        assert_eq!(
            fs::read(export.out_dir.join("linked.glb")).unwrap(),
            b"glb-bytes",
            "a symlinked file copies through"
        );
        assert!(!export.out_dir.join("loop").exists());
        assert_eq!(export.skipped_symlinks.len(), 1);
        assert!(export.skipped_symlinks[0].ends_with("loop"));
    }
}
