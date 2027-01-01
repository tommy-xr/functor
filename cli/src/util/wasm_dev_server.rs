use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use warp::{http::Response, Filter};

pub struct WasmDevServer;

// pub(crate): the static `build wasm` exporter (util::wasm_export) writes
// these same embedded files to disk instead of serving them.
const INDEX_FUNCTOR_LANG_HTML: &str =
    include_str!("../../../runtime/functor-runtime-web/index-functor-lang.html");
pub(crate) const WASM_FILE: &[u8] =
    include_bytes!("../../../runtime/functor-runtime-web/pkg/functor_runtime_web_bg.wasm");
pub(crate) const JS_FILE_1: &[u8] =
    include_bytes!("../../../runtime/functor-runtime-web/pkg/functor_runtime_web.js");
// The shared time-travel scrubber component, imported by the served index page
// (and by the site's player.html). Served at /scrubber.js next to pkg/.
pub(crate) const SCRUBBER_JS: &[u8] =
    include_bytes!("../../../runtime/functor-runtime-web/scrubber.js");
// The input, webview and host-seam glue the index page shares with the site's
// player.html. Served at /page-glue.js.
pub(crate) const PAGE_GLUE_JS: &[u8] =
    include_bytes!("../../../runtime/functor-runtime-web/page-glue.js");
pub(crate) const TIMELINE_MODEL_JS: &[u8] =
    include_bytes!("../../../runtime/functor-runtime-web/timeline-model.js");

/// The standard inline-script defense: JSON escaping is not HTML escaping, so a
/// `</script>` inside a substituted literal would terminate the page's script
/// block. `<\/` is `/` in a JS string, harmless to the HTML parser.
fn script_safe(json: String) -> String {
    json.replace("</", "<\\/")
}

/// Substitute the project's Functor Lang entry, file list, mouse-capture opt-out,
/// and pointer policy
/// into the Functor Lang index page:
///
/// - `"__FUNCTOR_LANG_ENTRY__"` becomes a JSON string literal → `window.__functorLangGamePath`,
///   the program root.
/// - `"__FUNCTOR_LANG_PROJECT_FILES__"` becomes a JSON array literal (entry first, then
///   siblings) → `window.__functorLangProjectFiles`, so multi-file games (`file =
///   module`) load EVERY module, not just the entry (docs/functor-lang.md Track C5).
/// - `"__FUNCTOR_MOUSE_CAPTURE__"` becomes the manifest's captured-game-input
///   boolean.
/// - `"__FUNCTOR_LANG_ENTRY_PREFIX__"` becomes a JSON string literal →
///   `window.__functorLangEntryPrefix`, the role's binding prefix (same-file
///   entries; empty = the classic unprefixed contract).
/// - `"__FUNCTOR_LANG_ENTRY_MODULE__"` becomes a JSON string literal →
///   `window.__functorLangEntryModule`, the role's inline entry module
///   (same-file entries; empty = no module role). The config refuses a role
///   declaring both, so at most one of the two is ever non-empty.
///
/// All substitutions are valid JS for any path (quotes/backslashes included).
pub(crate) fn render_functor_lang_index(
    entry: &str,
    files: &[String],
    mouse_capture: bool,
    cursor: &str,
    prefix: &str,
    module: &str,
    release: bool,
) -> String {
    let entry_literal =
        script_safe(serde_json::to_string(entry).expect("a string always serializes"));
    let files_literal =
        script_safe(serde_json::to_string(files).expect("a string slice always serializes"));
    let mouse_capture_literal =
        serde_json::to_string(&mouse_capture).expect("a boolean always serializes");
    let cursor_literal =
        script_safe(serde_json::to_string(cursor).expect("a string always serializes"));
    let prefix_literal =
        script_safe(serde_json::to_string(prefix).expect("a string always serializes"));
    let module_literal =
        script_safe(serde_json::to_string(module).expect("a string always serializes"));
    INDEX_FUNCTOR_LANG_HTML
        .replace("\"__FUNCTOR_RELEASE__\"", if release { "true" } else { "false" })
        .replace("\"__FUNCTOR_LANG_ENTRY__\"", &entry_literal)
        .replace("\"__FUNCTOR_LANG_PROJECT_FILES__\"", &files_literal)
        .replace("\"__FUNCTOR_MOUSE_CAPTURE__\"", &mouse_capture_literal)
        .replace("\"__FUNCTOR_CURSOR_POLICY__\"", &cursor_literal)
        .replace("\"__FUNCTOR_LANG_ENTRY_PREFIX__\"", &prefix_literal)
        .replace("\"__FUNCTOR_LANG_ENTRY_MODULE__\"", &module_literal)
}

// Give shared files simple URLs regardless of the entry's directory or its
// escaping. Only these modules are public, never their containing directory.
pub(crate) struct WebSources {
    pub urls: Vec<String>,
    pub source_dirs: Vec<PathBuf>,
    pub shared: HashMap<String, PathBuf>,
}

pub(crate) fn project_file_urls(working_directory: &str, entry: &str) -> io::Result<WebSources> {
    let root = Path::new(working_directory);
    let entry_path = root.join(entry);
    let mut urls = Vec::new();
    let mut shared = HashMap::new();
    let scan = functor_lang::project::scan_project_dir(&entry_path, Some(root))?;
    for path in scan.paths {
        if path.parent() == entry_path.parent() {
            urls.push(path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/"));
        } else {
            let url = format!("__functor_shared/{}", path.file_name().unwrap().to_string_lossy());
            if shared.insert(url.clone(), path).is_some() {
                return Err(io::Error::other(format!("duplicate source URL: {url}")));
            }
            urls.push(url);
        }
    }
    if !shared.is_empty() && root.join("__functor_shared").exists() {
        return Err(io::Error::other("__functor_shared is reserved for shared modules"));
    }
    // A sibling link can give the same module a second name. Reject it here
    // instead of listing an alias the server and exporter omit.
    if !shared.is_empty() {
        let targets: std::collections::HashSet<_> = shared.values().collect();
        for url in urls.iter().filter(|url| !shared.contains_key(*url)) {
            if targets.contains(&root.join(url).canonicalize()?) {
                return Err(io::Error::other(format!("{url} aliases a shared module")));
            }
        }
    }
    Ok(WebSources { urls, shared, source_dirs: scan.source_dirs })
}

// Shared paths are canonical at discovery. Open each component without
// following links so a replacement cannot redirect the server or exporter.
pub(super) fn open_shared(path: &Path) -> io::Result<std::fs::File> {
    #[cfg(target_os = "macos")]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true)
            .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK).open(path)?
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let file = {
        use rustix::fs::{open, openat, Mode, OFlags};
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        // Traversal needs search permission only, even under a private home.
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
        let dir = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
        let dir = flags | OFlags::DIRECTORY;
        let mut fd = open("/", dir, Mode::empty())?;
        for component in path.parent().unwrap().strip_prefix("/").map_err(io::Error::other)? {
            fd = openat(&fd, component, dir, Mode::empty())?;
        }
        std::fs::File::from(openat(&fd, path.file_name().unwrap(), flags, Mode::empty())?)
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        // Pin parent directories against rename until the file is open.
        let mut parents = Vec::new();
        let mut options = std::fs::OpenOptions::new();
        options.read(true).share_mode(3).custom_flags(0x02200000); // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        let ancestors: Vec<_> = path.ancestors().skip(1).collect();
        for parent in ancestors.into_iter().rev() {
            if parent.parent().is_none() { continue; }
            let dir = options.open(parent)?;
            if dir.metadata()?.file_attributes() & 0x400 != 0 { // FILE_ATTRIBUTE_REPARSE_POINT
                return Err(io::Error::other("invalid shared directory"));
            }
            parents.push(dir);
        }
        let module = options.open(path)?;
        if module.metadata()?.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("invalid shared module"));
        }
        module
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid shared module"));
    }
    Ok(file)
}

pub(super) fn project_route(
    root: PathBuf,
    files: HashMap<String, PathBuf>,
) -> impl Filter<Extract = (impl warp::Reply,), Error = warp::Rejection> + Clone {
    // Filter duplicate asset URLs for shared modules. Other project assets,
    // including explicitly linked files, retain the usual dev server behavior.
    let paths: std::collections::HashSet<_> = files.values().cloned().collect();
    let paths = std::sync::Arc::new(paths);
    let assets = warp::fs::dir(root).and_then(move |file: warp::filters::fs::File| {
        let paths = paths.clone();
        async move {
            if !paths.is_empty() {
                let target = tokio::fs::canonicalize(file.path()).await.map_err(|_| warp::reject::not_found())?;
                if paths.contains(file.path()) || paths.contains(&target) {
                    return Err(warp::reject::not_found());
                }
            }
            Ok(file)
        }
    });
    let files = std::sync::Arc::new(files);
    warp::get().and(warp::path::full()).and_then(move |p: warp::path::FullPath| {
        let file = files.get(p.as_str().trim_start_matches('/')).cloned();
        async move {
            let path = file.ok_or_else(warp::reject::not_found)?;
            tokio::task::spawn_blocking(move || {
                std::io::read_to_string(open_shared(&path)?)
            }).await.map_err(|_| warp::reject::not_found())?.map_err(|_| warp::reject::not_found())
        }
    }).or(assets)
}

impl WasmDevServer {
    /// Serve a Functor Lang project (docs/functor-lang.md Track C5): same embedded runtime
    /// bundle + filesystem routes, but the index page is the Functor Lang one — there
    /// is no game wasm module; the runtime fetches the entry file, which the
    /// filesystem route serves straight from the project directory.
    pub async fn start_functor_lang(
        working_directory: &str,
        entry: &str,
        mouse_capture: bool,
        cursor: &str,
        prefix: &str,
        module: &str,
    ) -> Result<(), io::Error> {
        let files = project_file_urls(working_directory, entry)?;
        Self::serve(
            working_directory,
            render_functor_lang_index(entry, &files.urls, mouse_capture, cursor, prefix, module, false)
                .into_bytes(),
            files.shared,
        )
        .await
    }

    async fn serve(working_directory: &str, index_html: Vec<u8>, shared: HashMap<String, PathBuf>) -> Result<(), io::Error> {
        let wd = Path::new(working_directory).canonicalize()?;

        // Define routes for each file
        let route_index = warp::path::end()
            .map(move || {
                Response::builder()
                    .header("Content-Type", "text/html")
                    .body(index_html.clone())
            })
            .boxed();

        let route_js1 = warp::path!("pkg" / "functor_runtime_web.js")
            .map(|| {
                Response::builder()
                    .header("Content-Type", "application/javascript")
                    .body(JS_FILE_1.to_vec())
            })
            .boxed();
        let route_wasm = warp::path!("pkg" / "functor_runtime_web_bg.wasm")
            .map(|| {
                Response::builder()
                    .header("Content-Type", "application/wasm")
                    .body(WASM_FILE.to_vec())
            })
            .boxed();
        let route_scrubber = warp::path!("scrubber.js")
            .map(|| {
                Response::builder()
                    .header("Content-Type", "application/javascript")
                    .body(SCRUBBER_JS.to_vec())
            })
            .boxed();
        let route_page_glue = warp::path!("page-glue.js")
            .map(|| {
                Response::builder()
                    .header("Content-Type", "application/javascript")
                    .body(PAGE_GLUE_JS.to_vec())
            })
            .boxed();
        let route_timeline_model = warp::path!("timeline-model.js")
            .map(|| {
                Response::builder()
                    .header("Content-Type", "application/javascript")
                    .body(TIMELINE_MODEL_JS.to_vec())
            })
            .boxed();

        // Route to serve files from the specified working directory
        let route_filesystem = project_route(wd, shared);

        // Combine all routes. `no-store` on everything: this is a dev server,
        // and the index page + `.fun` source are re-generated per run — without
        // it, switching samples (each serving its source at the same
        // `/game.fun` URL) can show a stale game from the browser cache.
        let static_routes = route_index
            .or(route_js1)
            .or(route_wasm)
            .or(route_scrubber)
            .or(route_page_glue)
            .or(route_timeline_model);
        let routes = static_routes
            .or(route_filesystem)
            .with(warp::reply::with::header("cache-control", "no-store"));

        // Bind first, then announce — so `ServerListening` never claims a port
        // that isn't actually accepting connections, and a bind failure (port
        // in use) surfaces as an error event instead of a panic.
        let (addr, server) = warp::serve(routes)
            .try_bind_ephemeral(([127, 0, 0, 1], 8080))
            .map_err(|e| {
                io::Error::other(format!("cannot bind dev server to 127.0.0.1:8080: {e}"))
            })?;
        crate::output::emit(crate::output::Event::ServerListening {
            url: format!("http://{addr}"),
        });
        server.await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{render_functor_lang_index, PAGE_GLUE_JS, SCRUBBER_JS};

    #[test]
    fn substitutes_the_entry_as_a_js_string() {
        let html = render_functor_lang_index(
            "game.fun",
            &["game.fun".to_string()],
            true,
            "captured",
            "",
            "",
            false,
        );
        assert!(html.contains("window.__functorLangGamePath = \"game.fun\""));
        assert!(html.contains("window.__functorRelease = false;"));
        assert!(html.contains("const gameMouseCapture = true"));
        assert!(html.contains("from \"./page-glue.js\""));
        assert!(html.contains(">🖱 mouse</button>"));
        assert!(html.contains("window.__functorCursorPolicy = \"captured\""));
        assert!(!html.contains("__FUNCTOR_LANG_ENTRY__"));
        assert!(!html.contains("__FUNCTOR_MOUSE_CAPTURE__"));
        assert!(!html.contains("__FUNCTOR_CURSOR_POLICY__"));
    }

    #[test]
    fn substitutes_the_project_file_list_as_a_js_array() {
        let html = render_functor_lang_index(
            "game.fun",
            &["game.fun".to_string(), "pieces.fun".to_string()],
            false,
            "visible",
            "",
            "",
            false,
        );
        assert!(html.contains("(["));
        assert!(html.contains("\"game.fun\",\"pieces.fun\""));
        assert!(html.contains("window.__functorCursorPolicy = \"visible\""));
        assert!(!html.contains("__FUNCTOR_LANG_PROJECT_FILES__"));
    }

    #[test]
    fn visible_pointer_keeps_non_primary_webview_input_game_owned() {
        let glue = std::str::from_utf8(PAGE_GLUE_JS).expect("page glue source is UTF-8");
        for expected in [
            r#"window.addEventListener("mousemove""#,
            "if (!visiblePointer || debugCameraOwnsInput()) return;",
            "const rect = canvas.getBoundingClientRect();",
            "Math.floor(e.clientX - rect.left)",
            "Math.floor(e.clientY - rect.top)",
            r#"window.addEventListener("mousedown""#,
            "debugCameraOwnsInput() ||",
            "(code !== 2 && code !== 3)",
            "if (visiblePointer && code !== 1) return;",
            r#"window.addEventListener("wheel""#,
            "if (!visiblePointer || pageScrolls || debugCameraOwnsInput() || onErrorPanel(e)) return;",
            "{ capture: true, passive: false }",
            r#"window.addEventListener("contextmenu""#,
        ] {
            assert!(
                glue.contains(expected),
                "the web page glue omitted `{expected}`"
            );
        }
        assert!(
            !glue.contains("functor_lang_mouse_move(e.offsetX, e.offsetY)"),
            "visible movement must not be delivered by both window and canvas"
        );
    }

    #[test]
    fn scrubber_only_captures_primary_pointer_drags() {
        let scrubber = std::str::from_utf8(SCRUBBER_JS).expect("scrubber source is UTF-8");
        assert_eq!(
            scrubber.matches("if (event.button !== 0) return;").count(),
            4,
            "playhead, preview, past handle, and rail must preserve non-primary compatibility mouse events"
        );
    }

    #[test]
    fn escapes_entries_that_would_break_the_script() {
        let html = render_functor_lang_index(
            "we\"ird\\name.fun",
            &["we\"ird\\name.fun".to_string()],
            true,
            "captured",
            "",
            "",
            false,
        );
        assert!(html.contains("we\\\"ird\\\\name.fun"));
    }

    #[test]
    fn escapes_a_script_terminator_in_the_entry() {
        let html = render_functor_lang_index(
            "bad</script>.fun",
            &["bad</script>.fun".to_string()],
            true,
            "captured",
            "",
            "",
            false,
        );
        assert!(html.contains("bad<\\/script>.fun"));
    }

    /// The role's binding prefix reaches the page: the web producer reads
    /// `window.__functorLangEntryPrefix` to resolve `serverInit`/`serverTick`/….
    #[test]
    fn substitutes_the_entry_prefix() {
        let html = render_functor_lang_index(
            "game.fun",
            &["game.fun".to_string()],
            true,
            "captured",
            "server",
            "",
            false,
        );
        assert!(html.contains("window.__functorLangEntryPrefix = \"server\""));
        assert!(!html.contains("__FUNCTOR_LANG_ENTRY_PREFIX__"));
    }

    /// The role's inline entry MODULE reaches the page: the web producer reads
    /// `window.__functorLangEntryModule` to resolve `Server.init`/`Server.tick`/….
    #[test]
    fn substitutes_the_entry_module() {
        let html = render_functor_lang_index(
            "game.fun",
            &["game.fun".to_string()],
            true,
            "captured",
            "",
            "Server",
            false,
        );
        assert!(html.contains("window.__functorLangEntryModule = \"Server\""));
        assert!(!html.contains("__FUNCTOR_LANG_ENTRY_MODULE__"));
        // The two forms are mutually exclusive: a module role's page carries
        // no prefix.
        assert!(html.contains("window.__functorLangEntryPrefix = \"\""));
    }

    #[test]
    fn substitutes_the_mouse_capture_boolean() {
        let html =
            render_functor_lang_index("game.fun", &["game.fun".to_string()], false, "captured", "", "", false);
        assert!(html.contains("const gameMouseCapture = false"));
        assert!(!html.contains("__FUNCTOR_MOUSE_CAPTURE__"));
    }
}
