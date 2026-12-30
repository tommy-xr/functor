//! `functor-lang-lsp` — a minimal Language Server for `.fun` source and `.funi`
//! interface files (docs/functor-lang.md Track D).
//!
//! Hand-rolled LSP over stdio: a blocking read loop with `Content-Length`
//! framing and `serde_json` dispatch — no async runtime, no LSP framework.
//! On `didOpen`/`didChange` the project loads with unsaved buffers. The first
//! load error or all type errors publish via `textDocument/publishDiagnostics`.
//!
//! Document sync is **full** (`textDocumentSync: 1`): every change carries
//! the whole buffer. The server keeps one piece of state — a uri→text map —
//! to answer `textDocument/hover` (quick info: `name : Type` from the
//! gradual checker, via `functor_lang::hover`), `textDocument/definition`
//! (go-to-definition via `functor_lang::goto`; Functor Lang is single-file, so the answer is
//! always a `Location` in the same document), `textDocument/inlayHint`
//! (inferred `: Type` ghost text on unannotated lambda params, and a `!` on calls
//! that read host state, via `functor_lang::inlay`), and `textDocument/codeLens` (each top-level def's inferred
//! signature above it, via `functor_lang::codelens`). Diagnostics cover parse,
//! lowering, and every `functor_lang::check` type diagnostic.
//!
//! On top of that it hosts the **paused-scene inspector** (see [`inspector`]):
//! it ingests a runtime trace document — pushed via the custom notification
//! `functor/inspector/trace`, or pulled by polling `GET /trace` after
//! `functor/inspector/attach {port}` — and overlays live binding values as
//! inlay hints plus a click-to-cycle execution-picker code lens (command
//! `functor.inspector.cycleExecution`), gated on a per-file source-hash match so
//! stale buffers never show values on the wrong lines. Any trace or selection
//! change triggers server-initiated `workspace/inlayHint/refresh` and
//! `workspace/codeLens/refresh` requests.

mod expects;
mod inspector;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;

use serde_json::{json, Value};

use inspector::TraceDoc;

/// JSON-RPC "method not found" (LSP inherits JSON-RPC 2.0 error codes).
const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC "invalid request" — requests after `shutdown`.
const INVALID_REQUEST: i64 = -32600;

/// A message arriving on the multiplexed channel: a framed message (from stdin
/// or an attach-poll thread), or the stdin reader hitting EOF. `Eof` ends the
/// loop even though attach-poll senders (which never close on their own) keep
/// the channel otherwise alive.
enum Incoming {
    Msg(Value),
    Eof,
}

fn main() {
    // Multiplex two message sources into one queue: stdin (the LSP client) and
    // background attach-poll threads (which inject `functor/inspector/trace`
    // notifications). A dedicated thread reads framed stdin messages so the main
    // loop can block on the shared channel.
    let (tx, rx) = std::sync::mpsc::channel::<Incoming>();
    let stdin_tx = tx.clone();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        while let Some(message) = read_message(&mut reader) {
            if stdin_tx.send(Incoming::Msg(message)).is_err() {
                return;
            }
        }
        let _ = stdin_tx.send(Incoming::Eof); // client vanished — stop the loop
    });
    // Debounced diagnostics: `didChange` signals this thread instead of
    // publishing inline; after a quiet window it injects a `$/functorFlush`
    // notification back onto the channel and the loop publishes the settled
    // buffer. Tunable via FUNCTOR_LSP_DIAGNOSTICS_DEBOUNCE_MS (default 1000ms;
    // 0 disables and publishes inline, per-keystroke).
    let debounce_ms = std::env::var("FUNCTOR_LSP_DIAGNOSTICS_DEBOUNCE_MS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1000);
    let debounce = if debounce_ms > 0 {
        let (change_tx, change_rx) = std::sync::mpsc::channel::<String>();
        let flush_tx = tx.clone();
        std::thread::spawn(move || {
            debounce_publisher(change_rx, flush_tx, std::time::Duration::from_millis(debounce_ms));
        });
        Some(change_tx)
    } else {
        None
    };

    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    let code = run(
        &mut || match rx.recv() {
            Ok(Incoming::Msg(message)) => Some(message),
            Ok(Incoming::Eof) | Err(_) => None,
        },
        &mut writer,
        tx,
        debounce,
    );
    std::process::exit(code);
}

/// Coalesce rapid `didChange`s into one diagnostics publish. Each edit (re)arms
/// a per-URI deadline; once a URI has been quiet for `delay`, inject a
/// `$/functorFlush` notification back onto the server channel so the loop
/// publishes the settled buffer's diagnostics. One thread serves every URI, and
/// idles on a long recv when nothing is pending.
fn debounce_publisher(rx: Receiver<String>, flush: Sender<Incoming>, delay: std::time::Duration) {
    let mut deadlines: HashMap<String, std::time::Instant> = HashMap::new();
    loop {
        let now = std::time::Instant::now();
        let due: Vec<String> = deadlines
            .iter()
            .filter(|(_, &deadline)| deadline <= now)
            .map(|(uri, _)| uri.clone())
            .collect();
        for uri in due {
            deadlines.remove(&uri);
            let message = json!({
                "jsonrpc": "2.0",
                "method": "$/functorFlush",
                "params": { "uri": uri },
            });
            if flush.send(Incoming::Msg(message)).is_err() {
                return; // the server loop is gone
            }
        }
        let timeout = deadlines
            .values()
            .min()
            .map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or(std::time::Duration::from_secs(3600));
        match rx.recv_timeout(timeout) {
            Ok(uri) => {
                deadlines.insert(uri, std::time::Instant::now() + delay);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The server loop: read framed messages until `exit` (or EOF), dispatching
/// requests (messages with an `id`) and notifications. Returns the process
/// exit code: per the LSP spec, `exit` after `shutdown` is 0, `exit` without
/// it is 1 (EOF — the client vanished — is a quiet 0).
#[cfg(test)]
fn serve(reader: &mut impl BufRead, writer: &mut impl Write) -> i32 {
    // The synchronous single-source loop used by the tests: stdin only. Attach
    // polling is a `main`-only concern (its trace notifications arrive on the
    // channel `main` drains), so the receiver is dropped here.
    let (trace_tx, _trace_rx) = std::sync::mpsc::channel::<Incoming>();
    run(&mut || read_message(reader), writer, trace_tx, None)
}

/// The server core: pull messages from `next` (stdin in tests; a stdin+attach
/// multiplexed channel in `main`) and dispatch them, writing replies and
/// server-initiated requests to `writer`. `trace_tx` is handed to attach-poll
/// threads so a fetched trace re-enters here as a `functor/inspector/trace`
/// notification.
fn run(
    next: &mut dyn FnMut() -> Option<Value>,
    writer: &mut impl Write,
    trace_tx: Sender<Incoming>,
    debounce: Option<Sender<String>>,
) -> i32 {
    let mut shutdown_seen = false;
    let mut documents: HashMap<String, String> = HashMap::new();
    // The last-good parsed project per URI, for completion. Completion fires on
    // code that does not parse (`let s = Scene.`), where `load_project` returns
    // `None`; keeping the previous good load lets us still answer. A failed
    // refresh retains the previous entry — that IS "last good".
    let mut projects: HashMap<String, functor_lang::project::Project> = HashMap::new();
    // Inspector overlay state: the latest trace (parsed + its raw params, for
    // change detection), the per-entry selected execution index (raw; reduced
    // mod count at display), a monotonic id for server→client requests, and
    // the live attach poller's cancel flag.
    let mut trace: Option<TraceDoc> = None;
    let mut last_trace_params: Option<Value> = None;
    let mut selected: HashMap<String, usize> = HashMap::new();
    let mut next_request_id: i64 = 1;
    let mut attach_stop: Option<Arc<AtomicBool>> = None;
    // Live expect-test status (see `expects`): a PER-URI monotonic
    // generation gates stale worker results — per-uri, not global, so a
    // result for one project is never dropped because an unrelated file was
    // edited meanwhile (which would leave its gutter stuck on `running`).
    // A 0 budget disables the feature entirely.
    let mut expect_generations: HashMap<String, u64> = HashMap::new();
    let expect_budget = std::env::var("FUNCTOR_LSP_EXPECT_BUDGET")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(expects::DEFAULT_BUDGET);
    while let Some(message) = next() {
        // A message with an `id` but no `method` is the client's response to one
        // of our server-initiated refresh requests: fire-and-forget, so tolerate
        // the reply arriving whenever and never try to "answer" it.
        if message.get("method").is_none() {
            continue;
        }
        let method = message["method"].as_str().unwrap_or("").to_string();
        let id = message.get("id").cloned();
        let params = &message["params"];
        // Post-shutdown, the only valid message is `exit`: requests get
        // InvalidRequest per the spec; notifications are dropped.
        if shutdown_seen && method != "exit" {
            if let Some(id) = id {
                let error = json!({
                    "code": INVALID_REQUEST,
                    "message": "server is shutting down",
                });
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "error": error }),
                );
            }
            continue;
        }
        match (method.as_str(), id) {
            // --- Requests (have an id; must be answered). ---
            ("initialize", Some(id)) => {
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1,
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "inlayHintProvider": true,
                        "foldingRangeProvider": true,
                        "codeLensProvider": { "resolveProvider": false },
                        "completionProvider": { "triggerCharacters": ["."] },
                        "executeCommandProvider": {
                            "commands": ["functor.inspector.cycleExecution"],
                        },
                    },
                    // Version surfaces in the extension's status bar tooltip.
                    // Release builds bake the release version via
                    // FUNCTOR_RELEASE_VERSION (like the CLI); dev builds fall
                    // back to the crate version.
                    "serverInfo": {
                        "name": "functor-lang-lsp",
                        "version": option_env!("FUNCTOR_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")),
                    },
                });
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            ("shutdown", Some(id)) => {
                shutdown_seen = true;
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                );
            }
            ("textDocument/hover", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // The type hover merged with the live value under the cursor
                // (trace v2's inline-vs-hover policy: previews render inline,
                // the FULL value lives here).
                let result = documents
                    .contains_key(uri)
                    .then(|| {
                        hover_with_live(
                            uri,
                            &documents,
                            trace.as_ref(),
                            &selected,
                            &params["position"],
                        )
                    })
                    .flatten()
                    .unwrap_or(Value::Null);
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            ("textDocument/definition", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                let result = documents
                    .contains_key(uri)
                    .then(|| definition(uri, &documents, &params["position"]))
                    .flatten()
                    .unwrap_or(Value::Null);
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            ("textDocument/inlayHint", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // Type hints (project-derived) merged with live-value hints
                // (trace-derived, hash-gated) — the two are independent so live
                // values still show even when the buffer fails to check.
                let mut hints = documents
                    .contains_key(uri)
                    .then(|| inlay_hints(uri, &documents, &params["range"]))
                    .flatten()
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
                hints.extend(live_inlay_hints(
                    uri,
                    &documents,
                    trace.as_ref(),
                    &selected,
                    &params["range"],
                ));
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Array(hints) }),
                );
            }
            ("textDocument/foldingRange", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // From the last-good load (like completion): no reparse on a
                // request the client re-issues after every edit, and a
                // momentarily broken buffer keeps its folds instead of
                // popping every block open.
                let result = projects
                    .get(uri)
                    .and_then(|project| folding_ranges(project, uri))
                    .unwrap_or_else(|| json!([]));
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            ("textDocument/codeLens", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // Signature lenses merged with the execution-picker lens.
                let mut lenses = documents
                    .contains_key(uri)
                    .then(|| code_lenses(uri, &documents))
                    .flatten()
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
                lenses.extend(picker_code_lenses(
                    uri,
                    &documents,
                    trace.as_ref(),
                    &selected,
                ));
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Array(lenses) }),
                );
            }
            ("workspace/executeCommand", Some(id)) => {
                if params["command"].as_str() == Some("functor.inspector.cycleExecution") {
                    cycle_execution(&params["arguments"], trace.as_ref(), &mut selected);
                    refresh_overlays(writer, &mut next_request_id);
                }
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                );
            }
            ("textDocument/completion", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // No reload here: didOpen/didChange already refreshed the cache
                // from this same `documents` state, so it is as fresh as the
                // live buffer allows — a parseable buffer refreshed it, a
                // broken one kept the last good load. Completion is the hot
                // keystroke path; don't reparse the project a second time.
                let result = projects
                    .get(uri)
                    .and_then(|project| completion(project, uri, &documents, &params["position"]))
                    .unwrap_or_else(|| json!([]));
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            (_, Some(id)) => {
                let error = json!({
                    "code": METHOD_NOT_FOUND,
                    "message": format!("method not found: {method}"),
                });
                write_message(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "error": error }),
                );
            }
            // --- Notifications (no id; never answered). ---
            ("exit", None) => return i32::from(!shutdown_seen),
            ("textDocument/didOpen", None) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                let text = params["textDocument"]["text"].as_str().unwrap_or("");
                // Insert BEFORE checking: the project loader stands each open
                // buffer in for its on-disk file, so this document must already
                // be in the map for its unsaved text to be the one checked.
                documents.insert(uri.to_string(), text.to_string());
                publish_diagnostics(writer, uri, text, &documents);
                if let Some(project) = load_project(uri, &documents) {
                    projects.insert(uri.to_string(), project);
                }
                // A just-opened matching document gets the current coverage.
                push_coverage(writer, trace.as_ref(), &documents);
                // Expect tests: show `running` now, evaluate right away (open
                // is already a settled buffer — no debounce to wait out).
                if expect_budget > 0 {
                    let generation = bump_generation(&mut expect_generations, uri);
                    push_expects_running(writer, projects.get(uri), generation);
                    spawn_expect_worker(uri, &documents, generation, expect_budget, &trace_tx);
                }
            }
            ("textDocument/didChange", None) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                // Full sync: the last content change is the whole new buffer.
                if let Some(text) = params["contentChanges"]
                    .as_array()
                    .and_then(|changes| changes.last())
                    .and_then(|change| change["text"].as_str())
                {
                    documents.insert(uri.to_string(), text.to_string());
                    // Diagnostics are debounced so typing doesn't flash squiggles:
                    // signal the debounce thread, which flushes via `$/functorFlush`
                    // once the buffer settles. With no debouncer (tests), publish now.
                    match &debounce {
                        Some(change_tx) => {
                            let _ = change_tx.send(uri.to_string());
                        }
                        None => publish_diagnostics(writer, uri, text, &documents),
                    }
                    if let Some(project) = load_project(uri, &documents) {
                        projects.insert(uri.to_string(), project);
                    }
                    // The edit changed the hash: the gate re-evaluates (and
                    // the client's gutter clears via the empty push).
                    push_coverage(writer, trace.as_ref(), &documents);
                    // Expect tests: flip the gutter to `running` immediately
                    // (the in-flight state); the evaluation itself waits for
                    // the debounce flush. Without a debouncer (tests),
                    // evaluate now — no flush will come.
                    if expect_budget > 0 {
                        let generation = bump_generation(&mut expect_generations, uri);
                        push_expects_running(writer, projects.get(uri), generation);
                        if debounce.is_none() {
                            spawn_expect_worker(uri, &documents, generation, expect_budget, &trace_tx);
                        }
                    }
                }
            }
            ("textDocument/didClose", None) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                documents.remove(uri);
                projects.remove(uri);
                // Clear stale squiggles for the closed file.
                write_diagnostics(writer, uri, vec![]);
                // Closing discards this buffer's override. Recheck siblings against disk.
                if !documents.is_empty() {
                    publish_project(writer, uri, &documents);
                }
                // And its expect gutter/problems (an authoritative empty list).
                if expect_budget > 0 {
                    let generation = bump_generation(&mut expect_generations, uri);
                    let params = expects::status_params(generation, &[], &[uri.to_string()]);
                    write_message(
                        writer,
                        &json!({ "jsonrpc": "2.0", "method": expects::STATUS, "params": params }),
                    );
                }
            }
            // A debounce-thread flush: `uri`'s buffer has settled — publish its
            // diagnostics from the latest stored document, and kick off the
            // expect-evaluation worker for the settled state.
            ("$/functorFlush", None) => {
                let uri = params["uri"].as_str().unwrap_or("");
                if let Some(text) = documents.get(uri).cloned() {
                    publish_diagnostics(writer, uri, &text, &documents);
                    if expect_budget > 0 {
                        let generation = *expect_generations.get(uri).unwrap_or(&0);
                        spawn_expect_worker(uri, &documents, generation, expect_budget, &trace_tx);
                    }
                }
            }
            // An expect worker finished: relay its statuses to the client —
            // unless another edit has already superseded that run.
            ("$/functorExpects", None) => {
                let for_uri = params["uri"].as_str().unwrap_or("");
                let current = *expect_generations.get(for_uri).unwrap_or(&0);
                if params["generation"].as_u64() == Some(current) {
                    write_message(
                        writer,
                        &json!({ "jsonrpc": "2.0", "method": expects::STATUS, "params": params }),
                    );
                }
            }
            // A pushed trace (extension relay, wasm postMessage, tests, or the
            // attach poller re-entering): replace the overlay and refresh.
            // Refresh is event-driven — a document identical to the last one
            // (e.g. an idle unpaused poll returning the same tiny `paused:false`
            // JSON) causes no rebuild and no refresh.
            ("functor/inspector/trace", None) => {
                if last_trace_params.as_ref() == Some(params) {
                    continue;
                }
                if let Some(doc) = TraceDoc::from_json(params) {
                    last_trace_params = Some(params.clone());
                    trace = Some(doc);
                    refresh_overlays(writer, &mut next_request_id);
                    push_coverage(writer, trace.as_ref(), &documents);
                }
            }
            // Native refresh: poll `GET /trace` on a background thread. Attach
            // persists until `{"port": null}` (or any non-number) detaches.
            ("functor/inspector/attach", None) => {
                if let Some(stop) = attach_stop.take() {
                    stop.store(true, Ordering::SeqCst);
                }
                if let Some(port) = params["port"].as_u64() {
                    let stop = Arc::new(AtomicBool::new(false));
                    attach_stop = Some(stop.clone());
                    let tx = trace_tx.clone();
                    std::thread::spawn(move || poll_attached(port as u16, tx, stop));
                }
            }
            // initialized, $/… and any other notification: deliberately ignored.
            (_, None) => {}
        }
    }
    0
}

/// Advance and return `uri`'s expect generation (see the per-uri map in
/// [`run`]).
fn bump_generation(generations: &mut HashMap<String, u64>, uri: &str) -> u64 {
    let entry = generations.entry(uri.to_string()).or_insert(0);
    *entry += 1;
    *entry
}

/// Push the project's expects as `running` — the immediate in-flight state on
/// every edit, ahead of the debounce and the worker. A project with no
/// expects still pushes (empty per-file lists), clearing a gutter whose last
/// expect was just deleted. On an UNPARSEABLE edit the projects map keeps
/// the last good load, so the running rows paint at the stale project's
/// lines — transiently honest (the worker reports nothing for a broken
/// buffer, and diagnostics carry the why) rather than flickering clear.
fn push_expects_running(
    writer: &mut impl Write,
    project: Option<&functor_lang::project::Project>,
    generation: u64,
) {
    let Some(project) = project else { return };
    let rows = expects::running_rows(project, |path| path_to_uri(path));
    let uris = expects::project_uris(project, |path| path_to_uri(path));
    let params = expects::status_params(generation, &rows, &uris);
    write_message(
        writer,
        &json!({ "jsonrpc": "2.0", "method": expects::STATUS, "params": params }),
    );
}

/// Evaluate `uri`'s project's expects on a WORKER thread and inject the
/// result back into the server loop as `$/functorExpects` (generation-tagged;
/// the loop drops stale runs). The worker reloads the project from the live
/// buffer snapshots — IR/values are `Rc`-based and cannot cross threads — and
/// its stack follows `run_expects_budgeted`'s contract: ~100 bytes per
/// budget step of possible value depth, floored at 256MB (reserved virtual
/// memory, committed lazily).
fn spawn_expect_worker(
    uri: &str,
    documents: &HashMap<String, String>,
    generation: u64,
    budget: u64,
    tx: &Sender<Incoming>,
) {
    let Some(path) = uri_to_path(uri) else { return };
    let entry = discover_entry(&path);
    let single = documents.get(uri).map(|text| (path, text.clone()));
    let overrides = buffer_overrides(documents);
    let tx = tx.clone();
    let stack = usize::try_from(budget.saturating_mul(200))
        .unwrap_or(usize::MAX)
        .max(256 << 20);
    let uri = uri.to_string();
    let spawned = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            // Unloadable buffer: report nothing (running states stand; the
            // diagnostics say why). Loadable: authoritative per-file lists —
            // a project with zero expects clears gutters via empty lists.
            let Some((rows, uris)) =
                expects::evaluate_rows(entry, single, overrides, budget, |p| path_to_uri(p))
            else {
                return;
            };
            let mut params = expects::status_params(generation, &rows, &uris);
            // The gate key: results are per-REQUESTING-uri (its generation).
            params["uri"] = json!(uri);
            let _ = tx.send(Incoming::Msg(json!({
                "jsonrpc": "2.0",
                "method": "$/functorExpects",
                "params": params,
            })));
        });
    if let Err(err) = spawned {
        // A denied 256MB stack reservation must not leave a silent forever-
        // `running` gutter — stderr is the LSP client's log channel.
        eprintln!("functor-lang-lsp: expect worker failed to spawn: {err}");
    }
}

/// Link before lowering in isolation: an `open` needs its sibling modules.
fn publish_diagnostics(
    writer: &mut impl Write,
    uri: &str,
    text: &str,
    documents: &HashMap<String, String>,
) {
    if !publish_project(writer, uri, documents) {
        write_diagnostics(writer, uri, standalone_diagnostics(uri_to_path(uri).as_deref(), text));
    }
}

fn standalone_diagnostics(path: Option<&Path>, text: &str) -> Vec<Value> {
    if let Some(path) = path {
        if let Ok(project) = functor_lang::project::load_single_file_with_bundled_modules(
            path, text, &functor_prelude::bundled_modules(),
        ) {
            return file_diagnostics(project.sources.file_by_path(path).unwrap(), &project.check());
        }
    }
    // Untitled buffers and standalone modules whose names collide with the file stem.
    let diagnostic = |code: functor_lang::Code, message: &str, span: functor_lang::Span| {
        diagnostic(span_to_range(text, span), code, message)
    };
    let parsed = if path.and_then(Path::extension).is_some_and(|e| e == "funi") {
        functor_lang::parse_interface(text)
    } else {
        functor_lang::parse(text)
    };
    match parsed {
        Err(err) => vec![diagnostic(err.code, &err.message, err.span)],
        Ok(program) => match functor_lang::lower(program) {
            Err(err) => vec![diagnostic(err.code, &err.message, err.span)],
            Ok(module) => functor_lang::check(&module)
                .into_iter()
                .map(|err| diagnostic(err.code, &err.message, err.span))
                .collect(),
        },
    }
}

fn diagnostic(range: Value, code: functor_lang::Code, message: &str) -> Value {
    json!({
        "range": range,
        "severity": 1, // Error
        "code": code.as_str(),
        "source": "functor-lang",
        "message": message,
    })
}

fn file_diagnostics(file: &functor_lang::project::SourceFile, errors: &[functor_lang::CheckError]) -> Vec<Value> {
    errors.iter().filter(|err| owns(file, err.span.start))
        .map(|err| diagnostic(local_range(file, err.span), err.code, &err.message))
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().is_ok_and(|p| Some(p) == b.canonicalize().ok())
}

fn buffer_overrides(documents: &HashMap<String, String>) -> HashMap<PathBuf, String> {
    documents.iter()
        .filter_map(|(uri, text)| Some((uri_to_path(uri)?, text.clone())))
        .collect()
}

fn linked_project(
    entry: &Path,
    documents: &HashMap<String, String>,
) -> Result<functor_lang::project::Project, functor_lang::project::ProjectError> {
    functor_lang::project::load_with_bundled_modules(
        entry, &buffer_overrides(documents), &functor_prelude::bundled_modules(),
    )
}

/// Refresh open siblings together so repairing one clears errors on the others.
/// A nearby manifest need not include this file (different directory, scratch file).
fn publish_project(
    writer: &mut impl Write,
    changed: &str,
    documents: &HashMap<String, String>,
) -> bool {
    let Some(entry) = uri_to_path(changed).and_then(|p| discover_entry(&p)) else { return false };
    let project = linked_project(&entry, documents);
    let errors = project.as_ref().map(|p| p.check()).unwrap_or_default();
    // No source map on failure. Use the loader's own membership rules.
    let mut files = std::collections::HashSet::new();
    if project.is_err() {
        for path in functor_lang::project::project_files(&entry).unwrap_or_else(|_| vec![entry.clone()]) {
            files.insert(path.canonicalize().unwrap_or(path));
        }
    }
    let mut published = false;
    for (uri, text) in documents {
        let Some(path) = uri_to_path(uri) else { continue };
        // A nested manifest can give a sibling its own, different entry.
        if uri != changed && !discover_entry(&path).is_some_and(|other| same_path(&entry, &other)) {
            continue;
        }
        let diagnostics = match &project {
            Ok(p) => p.sources.file_by_path(&path).map(|file| file_diagnostics(file, &errors)),
            Err(err) => files.contains(&path.canonicalize().unwrap_or_else(|_| path.clone()))
                .then(|| load_diagnostics(err, &path, text)),
        };
        // A deleted sibling may still be open with an old project error.
        let diagnostics = diagnostics.or_else(|| {
            (!path.exists() && path.parent().zip(entry.parent()).is_some_and(|(a, b)| same_path(a, b)))
                .then(|| standalone_diagnostics(Some(&path), text))
        });
        if let Some(diagnostics) = diagnostics {
            write_diagnostics(writer, uri, diagnostics);
            published |= uri == changed;
        }
    }
    published
}

fn load_diagnostics(err: &functor_lang::project::ProjectError, file: &Path, text: &str) -> Vec<Value> {
    // A sibling's span is meaningless here. Keep its path and location.
    if !same_path(&err.path, file) {
        let top = span_to_range("", functor_lang::Span::new(0, 0));
        let mut diagnostics = vec![diagnostic(top, err.code, &err.render())];
        // Linking stops at the first error. Keep local syntax errors visible too.
        let parsed = if file.extension().is_some_and(|e| e == "funi") {
            functor_lang::parse_interface(text)
        } else {
            functor_lang::parse(text)
        };
        if let Err(local) = parsed {
            diagnostics.push(diagnostic(span_to_range(text, local.span), local.code, &local.message));
        }
        return diagnostics;
    }
    // Loader columns count Unicode scalars, LSP counts UTF-16 units.
    let position = |line: usize, col: usize| {
        let row = text.split('\n').nth(line - 1).unwrap_or("");
        let character: usize = row.chars().take(col - 1).map(char::len_utf16).sum();
        json!({"line": line - 1, "character": character})
    };
    let range = json!({
        "start": position(err.line, err.col),
        "end": position(err.end_line, err.end_col),
    });
    vec![diagnostic(range, err.code, &err.message)]
}

/// Navigation still falls back to a single-file view when a sibling is broken.
fn load_project(uri: &str, documents: &HashMap<String, String>) -> Option<functor_lang::project::Project> {
    let path = uri_to_path(uri)?;
    if let Some(entry) = discover_entry(&path) {
        if let Ok(project) = linked_project(&entry, documents) {
            if project.sources.file_by_path(&path).is_some() {
                return Some(project);
            }
        }
    }
    functor_lang::project::load_single_file_with_bundled_modules(
        &path, documents.get(uri)?, &functor_prelude::bundled_modules(),
    ).ok()
}

/// Answer a hover request: load the project, find the innermost node at the
/// (UTF-16) position in the open file, and render `name : Type` as markdown.
/// Cross-file inference means the type can come from a sibling module.
fn hover(uri: &str, documents: &HashMap<String, String>, position: &Value) -> Option<Value> {
    let project = load_project(uri, documents)?;
    let file = project.sources.file_by_path(&uri_to_path(uri)?)?;
    let offset = file.base + position_to_offset(&file.src, position)?;
    let (_, types) = project.check_with_types();
    let (span, hover_text) = functor_lang::hover::hover_text(&project.module, &types, offset)?;
    let (_, range) = localize(&project, span)?;
    // The doc-comment block above whatever this reference DEFINES — the
    // `.funi` prose for a prelude external, the user's own comment for a
    // project def — rendered as a paragraph under the type line.
    let docs = functor_lang::goto::definition_span(&project.module, offset)
        .and_then(|def| functor_lang::docs::doc_comment(&project.sources, def));
    let value = match docs {
        Some(docs) => format!("```functor\n{hover_text}\n```\n\n{docs}"),
        None => format!("```functor\n{hover_text}\n```"),
    };
    Some(json!({
        "contents": { "kind": "markdown", "value": value },
        "range": range,
    }))
}

/// The type hover merged with the live value under the cursor. Either half
/// can be absent: a live value with no type hover still answers (values show
/// even when the buffer doesn't check — the live-hint precedent), and vice
/// versa. The live value renders FIRST (it's the immediate question when
/// paused), the type after.
fn hover_with_live(
    uri: &str,
    documents: &HashMap<String, String>,
    trace: Option<&TraceDoc>,
    selected: &HashMap<String, usize>,
    position: &Value,
) -> Option<Value> {
    let type_hover = hover(uri, documents, position);
    let live = live_hover_text(uri, documents, trace, selected, position);
    match (type_hover, live) {
        (Some(mut h), Some(live)) => {
            let existing = h["contents"]["value"].as_str().unwrap_or("").to_string();
            h["contents"]["value"] =
                json!(format!("```functor\n{live}\n```\n\n{existing}"));
            Some(h)
        }
        (h @ Some(_), None) => h,
        (None, Some(live)) => Some(json!({
            "contents": { "kind": "markdown", "value": format!("```functor\n{live}\n```") },
        })),
        (None, None) => None,
    }
}

/// The live value under the cursor, from the trace (hash-gated, selected
/// executions) — mirrors `live_inlay_hints`' file/offset mapping.
fn live_hover_text(
    uri: &str,
    documents: &HashMap<String, String>,
    trace: Option<&TraceDoc>,
    selected: &HashMap<String, usize>,
    position: &Value,
) -> Option<String> {
    let trace = trace?;
    let path = uri_to_path(uri)?;
    let file_name = match_trace_file(trace, &path)?;
    let source = source_text(uri, documents, &path);
    let offset = position_to_offset(&source, position)?;
    let select = |entry: &str| selected.get(entry).copied().unwrap_or(0);
    inspector::live_hover(trace, &file_name, &source, offset, &select)
}

/// Answer a definition request: load the project, resolve the reference at
/// the position via `functor_lang::goto`, and return the definition site as a
/// `Location`. The target may live in a **sibling file** (cross-file goto),
/// so the location's URI is whichever file owns the resolved span.
fn definition(uri: &str, documents: &HashMap<String, String>, position: &Value) -> Option<Value> {
    let project = load_project(uri, documents)?;
    let file = project.sources.file_by_path(&uri_to_path(uri)?)?;
    let offset = file.base + position_to_offset(&file.src, position)?;
    let span = functor_lang::goto::definition_span(&project.module, offset)?;
    let (target_uri, range) = localize(&project, span)?;
    Some(json!({ "uri": target_uri, "range": range }))
}

/// Answer a code-lens request: load the project and return one lens per
/// top-level def **in the open file** with a known inferred signature
/// (`name : Type`), anchored on the line above the def. The command is inert
/// (empty `command`), so the lens is informational, not clickable.
fn code_lenses(uri: &str, documents: &HashMap<String, String>) -> Option<Value> {
    let project = load_project(uri, documents)?;
    let file = project.sources.file_by_path(&uri_to_path(uri)?)?;
    let (_, types) = project.check_with_types();
    let lenses: Vec<Value> = functor_lang::codelens::signatures(&project.module, &types)
        .into_iter()
        // A merged project holds every module's defs; keep only this file's.
        .filter(|lens| owns(file, lens.span.start))
        .map(|lens| {
            json!({
                "range": local_range(file, lens.span),
                "command": { "title": lens.title, "command": "" },
            })
        })
        .collect();
    Some(Value::Array(lenses))
}

/// The live-value inlay hints for `uri` as LSP hints. Independent of the
/// project load — it needs only the open-buffer (or on-disk) source text and
/// the hash-gated trace — so live values still show when the buffer fails to
/// check. Merged with the type hints by the caller.
fn live_inlay_hints(
    uri: &str,
    documents: &HashMap<String, String>,
    trace: Option<&TraceDoc>,
    selected: &HashMap<String, usize>,
    range: &Value,
) -> Vec<Value> {
    let Some(trace) = trace else {
        return Vec::new();
    };
    let Some(path) = uri_to_path(uri) else {
        return Vec::new();
    };
    let Some(file_name) = match_trace_file(trace, &path) else {
        return Vec::new();
    };
    let source = source_text(uri, documents, &path);
    let select = |entry: &str| selected.get(entry).copied().unwrap_or(0);
    // The client's range is local to the file; live-hint offsets are already
    // file-local trace byte offsets, so both compare directly (no `base`).
    let start = position_to_offset(&source, &range["start"]);
    let end = position_to_offset(&source, &range["end"]);
    let in_range = |offset: usize| match (start, end) {
        (Some(s), Some(e)) => s <= offset && offset < e,
        _ => true,
    };
    inspector::live_hints(trace, &file_name, &source, &select)
        .into_iter()
        .filter(|hint| in_range(hint.offset))
        .map(|hint| {
            json!({
                "position": lsp_position(&source, hint.offset),
                "label": hint.label,
                "paddingLeft": true,
                "paddingRight": false,
            })
        })
        .collect()
}

/// The execution-picker lenses for `uri`: one clickable lens per entry-point
/// def whose name the trace recorded, cycling executions via
/// `functor.inspector.cycleExecution`. The source-hash gate lives in the pure
/// half; on a mismatch (or no trace) this is empty.
fn picker_code_lenses(
    uri: &str,
    documents: &HashMap<String, String>,
    trace: Option<&TraceDoc>,
    selected: &HashMap<String, usize>,
) -> Vec<Value> {
    let Some(trace) = trace else {
        return Vec::new();
    };
    let Some(project) = load_project(uri, documents) else {
        return Vec::new();
    };
    let Some(path) = uri_to_path(uri) else {
        return Vec::new();
    };
    let Some(file) = project.sources.file_by_path(&path) else {
        return Vec::new();
    };
    let Some(file_name) = match_trace_file(trace, &path) else {
        return Vec::new();
    };
    // Every top-level def in this file (project-wide span); the pure half keeps
    // only those the trace has an invocation for.
    let entry_defs: Vec<(String, functor_lang::Span)> = project
        .module
        .defs
        .iter()
        .filter(|def| owns(file, def.span.start))
        .map(|def| (def.name.clone(), def.span))
        .collect();
    let select = |entry: &str| selected.get(entry).copied().unwrap_or(0);
    inspector::picker_lenses(trace, &file_name, &file.src, &entry_defs, &select)
        .into_iter()
        .map(|lens| {
            json!({
                "range": local_range(file, lens.span),
                "command": {
                    "title": lens.title,
                    "command": "functor.inspector.cycleExecution",
                    "arguments": [lens.file, lens.entry, lens.current_index],
                },
            })
        })
        .collect()
}

/// Advance the selected execution for a `cycleExecution` command by one (mod
/// the entry's execution count). Args are `[file, entry, currentIndex]`; the
/// clicked lens's `currentIndex` is authoritative.
fn cycle_execution(
    arguments: &Value,
    trace: Option<&TraceDoc>,
    selected: &mut HashMap<String, usize>,
) {
    let Some(args) = arguments.as_array() else {
        return;
    };
    let Some(entry) = args.get(1).and_then(|v| v.as_str()) else {
        return;
    };
    let current = args.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let count = trace
        .map(|t| inspector::execution_count(t, entry))
        .unwrap_or(0);
    if count > 0 {
        selected.insert(entry.to_string(), (current + 1) % count);
    }
}

/// Ask the client to re-pull inlay hints and code lenses — server-initiated
/// requests with ids from the server counter. Fire-and-forget: the client's
/// responses are tolerated whenever (and ignored on arrival).
fn refresh_overlays(writer: &mut impl Write, next_request_id: &mut i64) {
    for method in ["workspace/inlayHint/refresh", "workspace/codeLens/refresh"] {
        let id = *next_request_id;
        *next_request_id += 1;
        write_message(
            writer,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method }),
        );
    }
}

/// Push the recency-gutter coverage to the client — a custom NOTIFICATION
/// (`functor/inspector/coverage`, no id: fire-and-forget) with per-line
/// states for every OPEN document the trace covers. Hash-gated per file by
/// the pure half; a document that no longer matches gets an explicit empty
/// list so the client clears its gutter (never stale colors on wrong lines).
fn push_coverage(
    writer: &mut impl Write,
    trace: Option<&TraceDoc>,
    documents: &HashMap<String, String>,
) {
    // No trace yet → nothing to draw OR clear (the client starts empty), and
    // pushing would inject notifications into sessions that never touch the
    // inspector (the stdio e2e reads the stream in strict order).
    if trace.is_none() {
        return;
    }
    for (uri, text) in documents {
        let lines: Vec<Value> = trace
            .and_then(|t| {
                let path = uri_to_path(uri)?;
                let file_name = match_trace_file(t, &path)?;
                Some(
                    inspector::coverage_lines(t, &file_name, text)
                        .into_iter()
                        .map(|(line, state)| json!({ "line": line, "state": state }))
                        .collect(),
                )
            })
            .unwrap_or_default();
        write_message(
            writer,
            &json!({
                "jsonrpc": "2.0",
                "method": "functor/inspector/coverage",
                "params": { "uri": uri, "lines": lines },
            }),
        );
    }
}

/// The server's current text for a file: the open buffer wins over disk, so
/// unsaved edits participate in the source-hash gate.
fn source_text(uri: &str, documents: &HashMap<String, String>, path: &Path) -> String {
    documents
        .get(uri)
        .cloned()
        .unwrap_or_else(|| std::fs::read_to_string(path).unwrap_or_default())
}

/// The trace-relative file name (e.g. `game.fun`) whose path suffix matches
/// `path`. The wire contract keys sources/bindings by project-relative name;
/// the LSP holds absolute paths, so we match on a `/`-boundary suffix.
fn match_trace_file(trace: &TraceDoc, path: &Path) -> Option<String> {
    let path = path.to_string_lossy();
    trace
        .sources
        .iter()
        .find(|source| {
            let file = source.file.as_str();
            path == file || path.ends_with(&format!("/{file}"))
        })
        .map(|source| source.file.clone())
}

/// Fetch and parse `GET http://<addr>/trace`. Hand-rolled HTTP/1.1 over TCP
/// (`Connection: close`, so read-to-EOF yields the whole body) to avoid an
/// HTTP-client dependency — the endpoint is always the localhost debug server,
/// whose tiny_http responses always carry a Content-Length body (never
/// chunked), so the bytes after the header block are the JSON. `None` on any
/// connection/read/parse failure.
fn fetch_trace(addr: &str) -> Option<Value> {
    let mut stream = std::net::TcpStream::connect(addr).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .ok()?;
    let request = format!("GET /trace HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let split = find_subslice(&response, b"\r\n\r\n")?;
    serde_json::from_slice(&response[split + 4..]).ok()
}

/// The index of the first occurrence of `needle` in `haystack`.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Poll `GET /trace` on `127.0.0.1:<port>`, re-injecting each *changed* trace
/// as a `functor/inspector/trace` notification on `tx`. Attach **persists
/// until explicit detach** (`stop`, or a dropped receiver): it fetches once on
/// attach, polls ~2Hz while the last response said `paused: true`, and idles
/// ~1Hz when unpaused (or unreachable) — never self-stopping, so a fresh pause
/// is discovered without any extension-side signal. Event-driven-ness governs
/// *refresh*, not discovery: a response identical to the last one is not
/// re-sent (and the trace handler dedupes again for the push path), so an idle
/// unpaused poll of the tiny `paused:false` JSON causes no downstream work.
fn poll_attached(port: u16, tx: Sender<Incoming>, stop: Arc<AtomicBool>) {
    let addr = format!("127.0.0.1:{port}");
    let mut paused = false;
    let mut last_sent: Option<Value> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        if let Some(doc) = fetch_trace(&addr) {
            paused = doc["paused"].as_bool().unwrap_or(false);
            if last_sent.as_ref() != Some(&doc) {
                let message = json!({
                    "jsonrpc": "2.0",
                    "method": "functor/inspector/trace",
                    "params": doc.clone(),
                });
                if tx.send(Incoming::Msg(message)).is_err() {
                    return;
                }
                last_sent = Some(doc);
            }
        }
        // ~2Hz paused, ~1Hz idle; wake promptly on detach.
        let ticks = if paused { 5 } else { 10 };
        for _ in 0..ticks {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Answer an inlay-hint request: load the project and return an inferred-type
/// hint (`: Type`) after each unannotated lambda parameter and a `!` after
/// each call that reads host state **in the open file**, clipped to the
/// requested range.
fn inlay_hints(uri: &str, documents: &HashMap<String, String>, range: &Value) -> Option<Value> {
    let project = load_project(uri, documents)?;
    let file = project.sources.file_by_path(&uri_to_path(uri)?)?;
    let (_, types) = project.check_with_types();
    // The client's range is local to the open file; lift it into the
    // project-wide span space. A missing/unparsable end means "no filter".
    let start = position_to_offset(&file.src, &range["start"]).map(|o| file.base + o);
    let end = position_to_offset(&file.src, &range["end"]).map(|o| file.base + o);
    let in_range = |offset: usize| match (start, end) {
        // LSP ranges are half-open — `end` is exclusive, except at the end of
        // the file, which no later range holds (`p |> File.bytes‸`).
        (Some(s), Some(e)) => {
            s <= offset && (offset < e || (offset == e && e == file.base + file.src.len()))
        }
        _ => true,
    };
    let shown = |offset: usize| owns(file, offset) && in_range(offset);
    let mut found = functor_lang::inlay::inlay_hints(&project.module, &types);
    found.retain(|h| shown(h.offset));
    found.extend(functor_lang::inlay::read_hints(&project.module, &types, shown));
    let hints: Vec<Value> = found
        .into_iter()
        .map(|h| {
            let mut hint = json!({
                "position": lsp_position(&file.src, h.offset - file.base),
                "label": h.label,
                "paddingLeft": false,
                "paddingRight": false,
            });
            match h.tooltip {
                Some(tooltip) => hint["tooltip"] = json!(tooltip),
                None => hint["kind"] = json!(1), // InlayHintKind.Type
            }
            hint
        })
        .collect();
    Some(Value::Array(hints))
}

/// Answer a folding-range request: one collapsible region per inline
/// `module Name { … }` block in the open file. (Indentation-based folding is
/// the client's own default and needs no server ranges; a `module` block is
/// the one construct whose extent only the parser knows.)
fn folding_ranges(
    project: &functor_lang::project::Project,
    uri: &str,
) -> Option<Value> {
    let file = project.sources.file_by_path(&uri_to_path(uri)?)?;
    let line_of = |offset: usize| lsp_position(&file.src, offset - file.base)["line"].clone();
    let ranges: Vec<Value> = project
        .inline_modules
        .iter()
        .filter(|module| owns(file, module.span.start))
        .filter_map(|module| {
            let (start, end) = (line_of(module.span.start), line_of(module.span.end - 1));
            // A one-line block has nothing to fold.
            (start != end).then(|| json!({
                "startLine": start,
                "endLine": end,
                "kind": "region",
            }))
        })
        .collect();
    Some(Value::Array(ranges))
}

/// Answer a completion request. Unlike hover/definition, the offset stays
/// **local** to the live buffer (no `file.base +`): `functor_lang::complete`
/// derives context textually from that buffer, while candidates come from the
/// (possibly stale) last-good `project`. `current_module` is the open file's
/// module (a sibling's own defs are referenced bare), falling back to the
/// project entry, and the cursor's inline `module` block (if any) is the
/// namespace nested inside it — found by SPAN, since one file holds several.
/// Like the candidates, the block comes from the cached project: a stale cache
/// can name the previous block, which the same low-confidence rule tolerates.
fn completion(
    project: &functor_lang::project::Project,
    uri: &str,
    documents: &HashMap<String, String>,
    position: &Value,
) -> Option<Value> {
    let text = documents.get(uri)?;
    let offset = position_to_offset(text, position)?;
    let file = uri_to_path(uri).and_then(|path| project.sources.file_by_path(&path));
    let current_module = file.map_or_else(|| project.entry.clone(), |file| file.module.clone());
    let inline = file
        .and_then(|file| {
            // A stale cache can put the live offset past this file's range —
            // never adopt another file's block.
            project
                .inline_module_at(file.base + offset)
                .filter(|module| module.file == file.module)
        })
        .map(|module| module.path.clone());
    let items = functor_lang::complete::complete(
        project,
        &current_module,
        inline.as_deref(),
        text,
        offset,
    );
    if items.is_empty() {
        return None;
    }
    let items: Vec<Value> = items
        .into_iter()
        .map(|item| {
            json!({
                "label": item.label,
                "kind": kind_code(item.kind),
                "detail": item.detail,
            })
        })
        .collect();
    Some(Value::Array(items))
}

/// The LSP `CompletionItemKind` code for a completion kind.
fn kind_code(kind: functor_lang::complete::CompletionKind) -> i64 {
    use functor_lang::complete::CompletionKind;
    match kind {
        CompletionKind::Function => 3,
        CompletionKind::Constructor => 4,
        CompletionKind::Field => 5,
        CompletionKind::Module => 9,
        CompletionKind::Value => 12,
        CompletionKind::Keyword => 14,
    }
}

/// Whether project-wide `offset` falls in `file` (its half-open base range).
fn owns(file: &functor_lang::project::SourceFile, offset: usize) -> bool {
    file.base <= offset && offset <= file.base + file.src.len()
}

/// A project-wide span → an LSP range local to the file it belongs to, plus
/// that file's URI. Spans never straddle files (each node is lowered from one
/// file), so both ends localize against the start file. Spans landing in the
/// injected `<prelude>/{module}.funi` sources map to the MATERIALIZED prelude
/// (see [`materialized_prelude_dir`]) so go-to-definition on `Scene.cube`
/// opens a real, readable interface file.
fn localize(project: &functor_lang::project::Project, span: functor_lang::Span) -> Option<(String, Value)> {
    let file = project.sources.file_at(span.start);
    let path = if file.path.to_str().is_some_and(|p| p.starts_with('<')) {
        // A synthetic source (`<prelude>/Scene.funi`, `<stdlib>/Option.fun`,
        // `<builtin>/Random.funi`) — materialize its text so the editor can
        // open it. Definition targets in Net/Random/Key/Option/Result land
        // here too.
        materialize_synthetic(file)?
    } else {
        file.path.clone()
    };
    Some((path_to_uri(&path), local_range(file, span)))
}

/// Embedded synthetic modules written out as real files, so the
/// editor can OPEN them (go-to-definition targets, browsable docs). Written
/// once per content hash — a new prelude version gets a fresh directory, and
/// an unchanged one reuses it — and marked read-only best-effort (they are
/// generated views of the interfaces baked into this binary; edits would be
/// silently ignored). `None` only if the temp dir is unwritable, in which
/// case prelude jumps degrade to "no definition" rather than a broken URI.
fn materialize_synthetic(file: &functor_lang::project::SourceFile) -> Option<std::path::PathBuf> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::OnceLock;
    // One cache directory per prelude version (the synthetic sources are
    // fixed by this binary, so the prelude hash keys them all); the per-file
    // content check below self-heals anything stale or truncated inside it.
    static DIR: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let dir = DIR
        .get_or_init(|| {
            let mut hasher = DefaultHasher::new();
            for module in &functor_prelude::bundled_modules() {
                module.name().hash(&mut hasher);
                module.source().hash(&mut hasher);
            }
            let dir =
                std::env::temp_dir().join(format!("functor-prelude-{:016x}", hasher.finish()));
            std::fs::create_dir_all(&dir).ok()?;
            Some(dir)
        })
        .clone()?;

    let path = dir.join(file.path.file_name()?);
    // Self-healing, ATOMIC write: rewrite when absent or when the on-disk
    // text differs (a truncated write must never be served forever) via a
    // temp file + rename, then mark read-only best-effort — these are
    // generated views of interfaces baked into this binary.
    if std::fs::read_to_string(&path).ok().as_deref() != Some(file.src.as_str()) {
        let tmp = dir.join(format!(
            ".{}.tmp-{}",
            file.path.file_name()?.to_string_lossy(),
            std::process::id()
        ));
        if std::fs::write(&tmp, &file.src).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
            }
            if std::fs::rename(&tmp, &path).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ =
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444));
                }
            } else {
                let _ = std::fs::remove_file(&tmp);
                return None;
            }
        } else {
            return None;
        }
    }
    Some(path)
}

/// A project-wide span → an LSP range in `file`'s local coordinates.
fn local_range(file: &functor_lang::project::SourceFile, span: functor_lang::Span) -> Value {
    let start = span.start.saturating_sub(file.base);
    let end = span.end.saturating_sub(file.base).min(file.src.len());
    json!({
        "start": lsp_position(&file.src, start),
        "end": lsp_position(&file.src, end),
    })
}

/// The project entry for `path`: walk up for a `functor.json` and join its
/// `entry` (or, with named `entries`, the CLI's default role's file: `client`,
/// else the sole entry). `None` when there's no `functor.json` above `path` —
/// the caller then treats the file as a standalone single-file program. Reads
/// at most one `functor.json` per ancestor — cheap, and the tree is shallow.
fn discover_entry(path: &Path) -> Option<PathBuf> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if let Ok(text) = std::fs::read_to_string(d.join("functor.json")) {
            if let Ok(config) = serde_json::from_str::<Value>(&text) {
                if let Some(entry) = config["entry"].as_str().or_else(|| default_role_file(&config["entries"])) {
                    return Some(d.join(entry));
                }
            }
        }
        dir = d.parent();
    }
    None
}

/// The file of `entries`' default role: `client`, else the only role. A role
/// is a file name or `{ "file": … }`.
fn default_role_file(entries: &Value) -> Option<&str> {
    let roles = entries.as_object()?;
    let role = roles.get("client").or_else(|| if roles.len() == 1 { roles.values().next() } else { None })?;
    role.as_str().or_else(|| role["file"].as_str())
}

#[cfg(test)]
mod default_role_file_tests {
    use super::*;

    #[test]
    fn picks_client_then_the_sole_role() {
        let file = |v: Value| default_role_file(&v).map(str::to_owned);
        assert_eq!(file(json!({ "client": "game.fun", "gallery": "gallery.fun" })), Some("game.fun".into()));
        assert_eq!(file(json!({ "client": { "file": "game.fun", "module": "Client" } })), Some("game.fun".into()));
        assert_eq!(file(json!({ "server": "server.fun" })), Some("server.fun".into()));
        assert_eq!(file(json!({ "a": "a.fun", "b": "b.fun" })), None);
        assert_eq!(file(Value::Null), None);
    }
}

/// A `file:` URI → filesystem path (percent-decoded). `None` for other
/// schemes (untitled buffers, `git:` diffs) — the server simply won't answer
/// those, which is correct.
fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    Some(PathBuf::from(percent_decode(rest)))
}

/// A filesystem path → `file:` URI. Every byte that isn't an unreserved URI
/// character (or a `/` path separator) is percent-encoded — including
/// non-ASCII bytes, which must be escaped per-byte rather than widened to a
/// `char` (that would double-encode). Round-trips with [`uri_to_path`] /
/// [`percent_decode`].
fn path_to_uri(path: &Path) -> String {
    let mut encoded = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// Decode `%XX` escapes in a URI path. Non-escape bytes pass through. Works
/// on bytes (never slicing a `&str`), so a `%` before a multi-byte character
/// or at the string's end can't panic — the LSP must survive odd URIs, like
/// `read_message` survives garbage frames.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16);
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 3 <= bytes.len() {
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Invert [`lsp_position`]: an LSP `{line, character}` (UTF-16 code units)
/// to a byte offset. Clamps past-end-of-line characters to the line end.
fn position_to_offset(text: &str, position: &Value) -> Option<usize> {
    let line = position["line"].as_u64()? as usize;
    let character = position["character"].as_u64()? as usize;
    let line_start = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line - 1)?.0 + 1
    };
    let line_text = &text[line_start..];
    let line_text = &line_text[..line_text.find('\n').unwrap_or(line_text.len())];
    let mut units = 0;
    for (byte, ch) in line_text.char_indices() {
        if units >= character {
            return Some(line_start + byte);
        }
        units += ch.len_utf16();
    }
    Some(line_start + line_text.len())
}

fn write_diagnostics(writer: &mut impl Write, uri: &str, diagnostics: Vec<Value>) {
    write_message(
        writer,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": { "uri": uri, "diagnostics": diagnostics },
        }),
    );
}

/// Convert a byte-offset [`functor_lang::Span`] to an LSP range. The span is
/// half-open, matching LSP's exclusive `end`. LSP positions count characters
/// in **UTF-16 code units** (the default encoding; this server doesn't
/// negotiate another), not chars — an astral-plane character earlier on the
/// line counts as two.
fn span_to_range(text: &str, span: functor_lang::Span) -> Value {
    json!({
        "start": lsp_position(text, span.start),
        "end": lsp_position(text, span.end),
    })
}

fn lsp_position(text: &str, offset: usize) -> Value {
    let prefix = &text[..offset.min(text.len())];
    let line = prefix.matches('\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let character = prefix[line_start..].encode_utf16().count();
    json!({ "line": line, "character": character })
}

/// Read one `Content-Length`-framed message. Returns `None` only when the
/// stream is done (EOF, short read, missing `Content-Length`); a frame whose
/// body is valid length but invalid JSON is skipped — the stream is still
/// framed-in-sync, so one garbage message must not kill diagnostics for the
/// whole session.
fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut content_length: Option<usize> = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).ok()? == 0 {
                return None; // EOF
            }
            let line = line.trim_end();
            if line.is_empty() {
                break; // blank line ends the header block
            }
            // Header names are case-insensitive (RFC 9110, and clients vary).
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().ok();
                }
            }
            // Other headers (Content-Type) are ignored.
        }
        let mut body = vec![0; content_length?];
        reader.read_exact(&mut body).ok()?;
        match serde_json::from_slice(&body) {
            Ok(message) => return Some(message),
            Err(_) => continue, // skip the garbage frame, keep serving
        }
    }
}

fn write_message(writer: &mut impl Write, message: &Value) {
    let body = message.to_string();
    // A write failure means the client is gone; exiting quietly beats a panic.
    let _ = write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len());
    let _ = writer.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_to_range_is_zero_based_with_end_position() {
        // "let = 3": the parse error spans the `=` at bytes 4..5.
        let text = "let = 3";
        let range = span_to_range(text, functor_lang::Span::new(4, 5));
        assert_eq!(
            range,
            json!({
                "start": { "line": 0, "character": 4 },
                "end": { "line": 0, "character": 5 },
            })
        );
    }

    #[test]
    fn span_to_range_crosses_lines() {
        let text = "let a = 1\nlet b = 2\n";
        // Span of `b = 2` on line 2 (bytes 14..19).
        let range = span_to_range(text, functor_lang::Span::new(14, 19));
        assert_eq!(
            range,
            json!({
                "start": { "line": 1, "character": 4 },
                "end": { "line": 1, "character": 9 },
            })
        );
    }

    #[test]
    fn read_message_parses_a_framed_body() {
        let framed = b"Content-Length: 16\r\n\r\n{\"method\":\"foo\"}";
        let message = read_message(&mut &framed[..]).unwrap();
        assert_eq!(message["method"], "foo");
    }

    #[test]
    fn read_message_returns_none_on_eof() {
        assert!(read_message(&mut &b""[..]).is_none());
    }

    #[test]
    fn standalone_module_can_share_the_file_stem() {
        let errors = standalone_diagnostics(Some(Path::new("widget.fun")), "module Widget { let x = 1.0 }");
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn interface_diagnostics_use_interface_parser() {
        let mut output = Vec::new();
        publish_diagnostics(
            &mut output,
            "file:///project/widget.funi",
            "type Handle\nlet size : (Handle) => float",
            &HashMap::new(),
        );
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains(r#""diagnostics":[]"#), "{output}");
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    // A garbage frame must not kill the session — the next valid frame is
    // served. [review High]
    #[test]
    fn garbage_frame_is_skipped() {
        let framed =
            b"Content-Length: 5\r\n\r\n{oopsContent-Length: 16\r\n\r\n{\"method\":\"foo\"}";
        let message = read_message(&mut &framed[..]).unwrap();
        assert_eq!(message["method"], "foo");
    }

    // LSP characters are UTF-16 code units: the emoji is 2 units, so an
    // error after it lands 2 further than the char count. [review Medium]
    #[test]
    fn positions_count_utf16_code_units() {
        let text = "let s = \"\u{1F642}\" @";
        let at = text.find('@').unwrap();
        let pos = lsp_position(text, at);
        assert_eq!(pos["character"], 13); // 12 chars, but the emoji counts twice
    }

    // [xreview High] percent_decode must not panic on a `%` before a
    // multi-byte char or at the string's end — the old str-slice did.
    #[test]
    fn percent_decode_survives_malformed_escapes() {
        assert_eq!(percent_decode("caf%C3%A9"), "café"); // valid escape
        assert_eq!(percent_decode("%bé"), "%bé"); // % before a multi-byte char
        assert_eq!(percent_decode("trailing%"), "trailing%"); // % at end
        assert_eq!(percent_decode("bad%zz"), "bad%zz"); // non-hex digits
    }

    // [xreview Medium] path_to_uri must round-trip a non-ASCII path (each
    // byte escaped, not widened to a char), so cross-file goto URIs resolve.
    #[test]
    fn path_to_uri_round_trips_non_ascii() {
        let path = std::path::Path::new("/Users/café/game.fun");
        let uri = path_to_uri(path);
        assert!(!uri.contains('é'), "non-ascii must be percent-escaped: {uri}");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
    }

    // exit without shutdown is code 1; after shutdown, 0. [review Low]
    #[test]
    fn exit_code_reflects_shutdown() {
        let exit_only = b"Content-Length: 17\r\n\r\n{\"method\":\"exit\"}";
        let mut out = Vec::new();
        assert_eq!(serve(&mut &exit_only[..], &mut out), 1);

        let shutdown_then_exit = b"Content-Length: 36\r\n\r\n{\"id\":1,\"method\":\"shutdown\"}\
Content-Length: 17\r\n\r\n{\"method\":\"exit\"}";
        let mut out = Vec::new();
        assert_eq!(serve(&mut &shutdown_then_exit[..], &mut out), 0);
    }
}

#[cfg(test)]
mod codex_review_tests {
    use super::*;

    // Header names are case-insensitive. [review Low, probe-verified]
    #[test]
    fn lowercase_content_length_is_accepted() {
        let framed = b"content-length: 16\r\n\r\n{\"method\":\"foo\"}";
        let message = read_message(&mut &framed[..]).unwrap();
        assert_eq!(message["method"], "foo");
    }

    // After shutdown, only exit is honored: notifications are dropped
    // (no diagnostics published) and requests get InvalidRequest.
    #[test]
    fn post_shutdown_traffic_is_refused() {
        let open = r#"{"method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///x.fun","text":"let = 3"}}}"#;
        let req = r#"{"id":2,"method":"initialize","params":{}}"#;
        let shutdown = r#"{"id":1,"method":"shutdown"}"#;
        let mut input = Vec::new();
        for body in [shutdown, open, req] {
            input.extend_from_slice(
                format!("Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes(),
            );
        }
        let mut out = Vec::new();
        assert_eq!(serve(&mut &input[..], &mut out), 0); // EOF after refusals
        let out = String::from_utf8(out).unwrap();
        assert!(!out.contains("publishDiagnostics"), "out: {out}");
        assert!(out.contains("-32600"), "out: {out}");
    }
}

#[cfg(test)]
mod inspector_server_tests {
    use super::*;
    use std::collections::VecDeque;
    use std::net::TcpListener;
    use std::time::Duration;

    // The entry-point fixture: a `let` binder inside `update` whose recorded
    // value the inspector renders inline.
    const FIXTURE: &str = "let update = (model, msg) =>\n  let velocity = model in\n  velocity\n";
    const URI: &str = "file:///tmp/functor_lsp_inspector_test_xyz/game.fun";

    // Drive `run` to completion over a fixed message queue, returning every
    // message the server wrote (responses, notifications, and its own
    // server→client requests), in order.
    fn drive(messages: Vec<Value>) -> Vec<Value> {
        let mut queue: VecDeque<Value> = messages.into();
        let mut out: Vec<u8> = Vec::new();
        let (trace_tx, _rx) = std::sync::mpsc::channel::<Incoming>();
        run(&mut || queue.pop_front(), &mut out, trace_tx, None);
        let mut reader: &[u8] = &out;
        let mut parsed = Vec::new();
        while let Some(message) = read_message(&mut reader) {
            parsed.push(message);
        }
        parsed
    }

    // The `velocity` let-binder as a REGION span (start of the inner `let`
    // through the value expr's start) — the PR1 convention.
    fn velocity_region() -> (usize, usize, usize) {
        let region_start = FIXTURE.match_indices("let").nth(1).unwrap().0;
        let name_pos = region_start + FIXTURE[region_start..].find("velocity").unwrap();
        let value_pos = name_pos + FIXTURE[name_pos..].find("model").unwrap();
        (region_start, value_pos, name_pos + "velocity".len())
    }

    // A 5-execution `update` trace whose hash matches `text`; execution 0 binds
    // `velocity`, the rest carry only distinct provenance for the picker.
    fn trace_message(text: &str) -> Value {
        let (start, end, _) = velocity_region();
        let mut invocations = vec![json!({
            "entry": "update", "index": 0, "count": 5, "provenance": "subscription: Tick",
            "ghost": false, "result": "0",
            "bindings": [{
                "name": "velocity", "file": "game.fun",
                "start": start, "end": end,
                "value": "{ x = 0.0, y = -9.8 }", "count": 1
            }]
        })];
        for (i, prov) in ["effect result: Pong", "input: Space down", "mouseMove", "collision: ground"]
            .iter()
            .enumerate()
        {
            invocations.push(json!({
                "entry": "update", "index": i + 1, "count": 5, "provenance": prov,
                "ghost": false, "result": "0", "bindings": []
            }));
        }
        json!({
            "jsonrpc": "2.0", "method": "functor/inspector/trace",
            "params": {
                "paused": true,
                "sources": [ { "file": "game.fun", "hash": inspector::sha256_hex(text.as_bytes()) } ],
                "invocations": invocations,
            }
        })
    }

    fn open(uri: &str, text: &str) -> Value {
        json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri, "languageId": "functor-lang", "version": 1, "text": text } }
        })
    }

    fn change(uri: &str, version: i64, text: &str) -> Value {
        json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [ { "text": text } ]
            }
        })
    }

    #[test]
    fn project_diagnostics_follow_open_buffers() {
        let dir = std::env::temp_dir().join(format!("lsp-diagnostics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("functor.json"), r#"{"entry":"game.fun"}"#).unwrap();
        let game = path_to_uri(&dir.join("game.fun"));
        let utils = path_to_uri(&dir.join("utils.fun"));
        std::fs::write(dir.join("game.fun"), "let a = 0.0").unwrap();
        std::fs::write(dir.join("utils.fun"), "let b = 1.0").unwrap();
        let messages = drive(vec![
            open(&game, "open Utils\nlet a = b"),
            open(&utils, "let b = \"😀\" let ="),
            change(&utils, 2, "let b = Game.a"),
            change(&utils, 3, "let b = 2.0"),
            change(&game, 2, "let ="),
            change(&utils, 4, "let ="),
            change(&game, 3, "open Utils\nlet a = b"),
            json!({"method": "textDocument/didClose", "params": {"textDocument": {"uri": utils}}}),
        ]);
        fn history<'a>(messages: &'a [Value], uri: &str) -> Vec<&'a Value> {
            messages.iter()
                .filter(|m| m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == uri)
                .map(|m| &m["params"]["diagnostics"])
                .collect()
        }
        let entry = history(&messages, &game);
        let sibling = history(&messages, &utils);
        assert_eq!(entry[0], &json!([]));
        assert_eq!(entry[1][0]["code"], "parse.unexpected-token");
        assert_eq!(entry[1][0]["range"], span_to_range("", functor_lang::Span::new(0, 0)));
        assert!(entry[1][0]["message"].as_str().unwrap().contains("utils.fun:1:17"));
        assert_eq!(sibling[0][0]["range"], json!({
            "start": {"line": 0, "character": 17}, "end": {"line": 0, "character": 18}
        }));
        assert_eq!(entry[2][0]["code"], "load.cycle");
        assert_eq!(sibling[1][0]["code"], "load.cycle");
        assert_eq!(entry[3], &json!([]));
        assert_eq!(sibling[2], &json!([]));
        // Even with a broken entry, the sibling retains its own syntax error.
        assert_eq!(sibling[4][1]["range"]["start"]["character"], 4);
        assert_eq!(entry[6][0]["code"], "parse.unexpected-token");
        assert_eq!(entry[7], &json!([])); // close restored the valid on-disk sibling
        assert_eq!(sibling[6], &json!([]));
        // A sibling type change invalidates the untouched entry, then clears it.
        let messages = drive(vec![
            open(&game, "open Utils\nlet a: float = b"),
            open(&utils, "let b = true"),
            change(&utils, 2, "let b = 2.0"),
        ]);
        let errors = history(&messages, &game);
        assert_eq!(errors[1][0]["code"], "check.type-mismatch");
        assert_eq!(errors[2], &json!([]));

        std::fs::remove_file(dir.join("utils.fun")).unwrap();
        // Even through a directory alias, the deleted buffer must get a fresh result.
        #[cfg(unix)]
        let utils = {
            std::os::unix::fs::symlink(&dir, dir.join("alias")).unwrap();
            path_to_uri(&dir.join("alias/utils.fun"))
        };
        let docs = HashMap::from([(game.clone(), "let a = 1.0".into()), (utils.clone(), "let b = 1.0".into())]);
        let mut output = Vec::new();
        publish_project(&mut output, &game, &docs);
        let mut input = output.as_slice();
        let mut updates = std::iter::from_fn(|| read_message(&mut input));
        assert!(updates.any(|m| m["params"]["uri"] == utils && m["params"]["diagnostics"] == json!([])));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn outer_refresh_leaves_nested_project_alone() {
        let dir = std::env::temp_dir().join(format!("lsp-nested-{}", std::process::id()));
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("other")).unwrap();
        std::fs::write(dir.join("functor.json"), r#"{"entry":"src/game.fun"}"#).unwrap();
        std::fs::write(src.join("functor.json"), r#"{"entry":"other/main.fun"}"#).unwrap();
        std::fs::write(src.join("other/main.fun"), "let x = 1.0").unwrap();
        std::fs::write(src.join("game.fun"), "let a = 1.0").unwrap();
        let nested = path_to_uri(&src.join("game.fun"));
        let outer = path_to_uri(&dir.join("scratch.fun"));
        let messages = drive(vec![open(&nested, "let a = 1.0"), open(&outer, "let b = 1.0")]);
        let updates = messages.iter().filter(|m| m["method"] == "textDocument/publishDiagnostics")
            .map(|m| m["params"]["uri"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(updates, [nested.as_str(), outer.as_str()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn inlay_req(id: i64, uri: &str) -> Value {
        json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/inlayHint",
            "params": {
                "textDocument": { "uri": uri },
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 100, "character": 0 } }
            }
        })
    }

    fn codelens_req(id: i64, uri: &str) -> Value {
        json!({
            "jsonrpc": "2.0", "id": id, "method": "textDocument/codeLens",
            "params": { "textDocument": { "uri": uri } }
        })
    }

    fn response(messages: &[Value], id: i64) -> Value {
        messages
            .iter()
            .find(|m| m["id"] == json!(id) && m.get("result").is_some())
            .unwrap_or_else(|| panic!("no response for id {id} in {messages:#?}"))
            .clone()
    }

    // Does a code-lens result carry a picker lens with this execution string?
    fn has_picker(result: &Value, needle: &str) -> bool {
        result.as_array().is_some_and(|lenses| {
            lenses.iter().any(|lens| {
                lens["command"]["command"] == json!("functor.inspector.cycleExecution")
                    && lens["command"]["title"].as_str().is_some_and(|t| t.contains(needle))
            })
        })
    }

    fn has_live_value(result: &Value) -> bool {
        result.as_array().is_some_and(|hints| {
            hints
                .iter()
                .any(|h| h["label"].as_str().is_some_and(|l| l.starts_with("= ")))
        })
    }

    #[test]
    fn initialize_advertises_the_cycle_command() {
        let out = drive(vec![json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} }
        })]);
        assert_eq!(
            response(&out, 1)["result"]["capabilities"]["executeCommandProvider"]["commands"],
            json!(["functor.inspector.cycleExecution"])
        );
    }

    #[test]
    fn initialize_reports_a_server_version() {
        let out = drive(vec![json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} }
        })]);
        let info = &response(&out, 1)["result"]["serverInfo"];
        assert_eq!(info["name"], json!("functor-lang-lsp"));
        // Dev builds report the crate version (release builds bake
        // FUNCTOR_RELEASE_VERSION instead).
        assert_eq!(info["version"], json!(env!("CARGO_PKG_VERSION")));
    }

    /// Each `!` hint as `line:character tooltip`.
    fn read_marks(result: &Value) -> Vec<String> {
        let hints = result.as_array().expect("hints");
        hints
            .iter()
            .filter(|h| h["label"] == json!("!"))
            .map(|h| {
                let at = &h["position"];
                format!("{}:{} {}", at["line"], at["character"], h["tooltip"].as_str().unwrap())
            })
            .collect()
    }

    #[test]
    fn host_reads_are_marked_through_edits_and_broken_code() {
        let dir = std::env::temp_dir().join(format!("functor-lsp-reads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("functor.json"), r#"{"language":"functor-lang","entry":"game.fun"}"#)
            .unwrap();
        std::fs::write(
            dir.join("world.fun"),
            "let load = () => File.bytes(Path.of(\"level.bin\"))\n",
        )
        .unwrap();
        let game = "let level = World.load()\n\
                    let ground = () => Physics.position(\"é\").y\n\
                    let tick = (m, dt, tts) => m + ground()\n\
                    let ui = (m) => Ui.button(\"go\", m)\n\
                    let fx = (m) => (m, Effect.play(Asset.sound(\"a.wav\")))\n\
                    let last = (p) => p |> File.exists";
        std::fs::write(dir.join("game.fun"), game).unwrap();
        let uri = format!("file://{}", dir.join("game.fun").display());

        let out = drive(vec![
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            open(&uri, game),
            inlay_req(2, &uri),
            change(&uri, 2, &format!("let (\n{game}")),
            inlay_req(3, &uri),
            change(&uri, 3, &format!("\n{game}")),
            inlay_req(4, &uri),
        ]);
        std::fs::remove_dir_all(&dir).unwrap();

        let expect = |first: usize| {
            [
                (0, "22 reads file (project files): World.load → File.bytes"),
                (1, "35 reads physics (the live physics world): Physics.position"),
                (2, "37 reads physics (the live physics world): ground → Physics.position"),
                (3, "25 reads ui (UI handler slots): Ui.button"),
                // With no line after it.
                (5, "34 reads file (project files): File.exists"),
            ]
            .map(|(line, rest)| format!("{}:{rest}", line + first))
        };
        assert_eq!(read_marks(&response(&out, 2)["result"]), expect(0));
        // Code that doesn't parse has no hints; they return, moved, once it does.
        assert_eq!(response(&out, 3)["result"], json!([]));
        assert_eq!(read_marks(&response(&out, 4)["result"]), expect(1));
    }

    #[test]
    fn trace_yields_live_hints_and_a_picker_that_cycles_and_gates_on_edit() {
        let mutated = format!("{FIXTURE}\n"); // hash-breaking edit
        let out = drive(vec![
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            open(URI, FIXTURE),
            trace_message(FIXTURE),
            inlay_req(2, URI),
            codelens_req(3, URI),
            // Cycle update's execution 0 → 1.
            json!({
                "jsonrpc": "2.0", "id": 4, "method": "workspace/executeCommand",
                "params": { "command": "functor.inspector.cycleExecution", "arguments": ["game.fun", "update", 0] }
            }),
            codelens_req(5, URI),
            change(URI, 2, &mutated),
            inlay_req(6, URI),
            codelens_req(7, URI),
        ]);

        // Live value hint appears at the binder name, hash-gated open.
        let inlay2 = response(&out, 2)["result"].clone();
        assert!(has_live_value(&inlay2), "expected a live value hint: {inlay2}");
        let (_, _, name_end) = velocity_region();
        let hit = inlay2
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["label"] == json!("= { x = 0.0, y = -9.8 }"))
            .expect("velocity hint");
        assert_eq!(hit["position"], lsp_position(FIXTURE, name_end));

        // Picker lens starts at execution 1/5 with execution 0's provenance.
        assert!(
            has_picker(&response(&out, 3)["result"], "update — execution 1/5 ▸ [subscription: Tick]"),
            "codeLens id 3: {:?}", response(&out, 3)["result"]
        );

        // After the cycle, the lens advances to 2/5 with execution 1's provenance.
        assert!(
            has_picker(&response(&out, 5)["result"], "update — execution 2/5 ▸ [effect result: Pong]"),
            "codeLens id 5: {:?}", response(&out, 5)["result"]
        );

        // A trace change AND the executeCommand each pushed a codeLens refresh.
        let refreshes = out
            .iter()
            .filter(|m| m["method"] == json!("workspace/codeLens/refresh"))
            .count();
        assert!(refreshes >= 2, "expected >=2 codeLens refreshes, got {refreshes}");
        assert!(
            out.iter().any(|m| m["method"] == json!("workspace/inlayHint/refresh")),
            "expected an inlayHint refresh"
        );

        // The hash-breaking edit closes the gate: no live hints, no picker.
        assert!(!has_live_value(&response(&out, 6)["result"]), "live hints must vanish on edit");
        assert!(
            !has_picker(&response(&out, 7)["result"], "execution"),
            "picker must vanish on edit"
        );
    }

    #[test]
    fn client_response_to_a_refresh_is_tolerated() {
        // A message with an `id` but no `method` is the client's reply to our
        // refresh request; it must be ignored, not answered with an error.
        let out = drive(vec![
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            json!({ "jsonrpc": "2.0", "id": 42, "result": null }),
        ]);
        assert!(
            !out.iter().any(|m| m["id"] == json!(42)),
            "a client response must not be answered: {out:#?}"
        );
    }

    // A minimal one-shot HTTP server that replies with `body` and closes.
    fn stub_server(body: String) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut scratch = [0u8; 1024];
            let _ = sock.read(&mut scratch);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(response.as_bytes()).unwrap();
        });
        (addr, handle)
    }

    #[test]
    fn fetch_trace_reads_and_parses_a_stub_server() {
        let (addr, handle) = stub_server(
            r#"{"paused":true,"sources":[],"invocations":[]}"#.to_string(),
        );
        let trace = fetch_trace(&addr).expect("fetch");
        assert_eq!(trace["paused"], json!(true));
        handle.join().unwrap();
    }

    #[test]
    fn poll_attached_idles_slowly_while_unpaused_and_discovers_the_next_pause() {
        // A server that answers unpaused, unpaused (identical — must be
        // deduplicated, not re-delivered), then paused; then it goes away
        // (the poller must survive that too — attach persists until detach).
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for paused in ["false", "false", "true"] {
                let (mut sock, _) = listener.accept().unwrap();
                let mut scratch = [0u8; 512];
                let _ = sock.read(&mut scratch);
                let body = format!(r#"{{"paused":{paused},"sources":[],"invocations":[]}}"#);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(response.as_bytes()).unwrap();
            }
        });

        let (tx, rx) = std::sync::mpsc::channel::<Incoming>();
        let stop = Arc::new(AtomicBool::new(false));
        let poller_stop = stop.clone();
        let poller = std::thread::spawn(move || poll_attached(port, tx, poller_stop));
        let recv_msg = |rx: &std::sync::mpsc::Receiver<Incoming>, secs: u64| match rx
            .recv_timeout(Duration::from_secs(secs))
        {
            Ok(Incoming::Msg(v)) => Some(v),
            _ => None,
        };

        // Fetch-once-on-attach delivers the unpaused doc.
        let started = std::time::Instant::now();
        let first = recv_msg(&rx, 3).expect("first trace");
        assert_eq!(first["method"], json!("functor/inspector/trace"));
        assert_eq!(first["params"]["paused"], json!(false));
        // The identical second response is deduplicated; the NEXT delivery is
        // the discovered pause — after two ~1s idle waits, never self-stopped.
        let second = recv_msg(&rx, 6).expect("the discovered pause");
        assert_eq!(second["params"]["paused"], json!(true));
        assert!(
            started.elapsed() >= Duration::from_millis(1500),
            "unpaused polling must idle ~1Hz, got {:?}",
            started.elapsed()
        );

        // Only explicit detach ends the poller (the server is already gone).
        stop.store(true, Ordering::SeqCst);
        poller.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn unchanged_trace_emits_no_refresh() {
        // Event-driven refresh: a repeated identical trace document (the idle
        // unpaused poll case) must cause no refresh; a changed one must.
        let unpaused = json!({
            "jsonrpc": "2.0", "method": "functor/inspector/trace",
            "params": { "paused": false, "sources": [], "invocations": [] }
        });
        let out = drive(vec![
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            unpaused.clone(),
            unpaused.clone(), // identical — no refresh, no work
            trace_message(FIXTURE), // changed — refresh again
        ]);
        let count = |method: &str| {
            out.iter()
                .filter(|m| m["method"] == json!(method))
                .count()
        };
        assert_eq!(
            count("workspace/inlayHint/refresh"),
            2,
            "one refresh per CHANGED trace: {out:#?}"
        );
        assert_eq!(count("workspace/codeLens/refresh"), 2);
    }
}
