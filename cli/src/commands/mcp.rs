//! `functor mcp` — an MCP (Model Context Protocol) server over the debug
//! runtime (`docs/debug-runtime.md`).
//!
//! The debug runtime already lets an external driver observe and control a
//! running game over localhost HTTP. This wraps that surface in the standard
//! interface coding agents already speak, so "run this game, pause it, press a
//! key, look at the model" needs no bespoke script.
//!
//! Everything here is CLI-only: the server is an HTTP client of the runtimes,
//! never a part of them. It manages N concurrent sessions — each a base URL,
//! plus a child process when the session was launched (rather than attached)
//! by this server.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use base64::Engine as _;
use functor_docgen::{ApiItem, ApiReference};
use functor_runtime_common::net::ConnCommand;
use functor_runtime_common::{
    debug_protocol::{launch_url, percent_encode, DEBUG_PROTOCOL_SERVICE, LAUNCH_ID_ENV, LAUNCH_PATH_PREFIX},
    Key,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::service::RequestContext;
use rmcp::transport::stdio;
use rmcp::{tool, tool_handler, tool_router, ErrorData, RoleServer, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
};
use tokio::process::{Child, Command};

use functor_runtime_common::failure_gif;

use super::mcp_net::NetCoordinator;

/// Tools an HTTP client loads up front (see `router`): look, run, poke,
/// learn the language and API, the app's views, and a review's two tools
/// (each only where it exists). About 2k tokens a turn, against a whole turn
/// (some 35k) for each tool search. The desktop app's opening instructions
/// name these as loaded (`app/functor-app/src/agent.rs`).
const ALWAYS_LOADED: [&str; 12] = [
    "app_context",
    "get_state",
    "step",
    "resume",
    "send_input",
    "capture_frame",
    "language_guide",
    "api_reference",
    "show_view",
    "present",
    "task_change",
    "report",
];

/// What a review (`--review`: a separate agent preparing an app's decision
/// page) keeps besides its own tools: the language and the API. No game
/// tools: launching one can rewrite the project's generated `assets.fun`,
/// and the app compares the two versions itself (D38).
const REVIEW_TOOLS: [&str; 2] = ["language_guide", "api_reference"];

/// How often the background routing pump drains and delivers a live group's
/// traffic. Between `step_all` rounds a group still runs on wall-clock time,
/// and its packets must move without a tool call to push them — this is the
/// coordinator standing in for the kernel. It is a HOST-side poll of two tiny
/// localhost endpoints, not per-frame runtime work.
const PUMP_INTERVAL: Duration = Duration::from_millis(8);

/// Largest delivery body the pump will post, comfortably under the debug
/// server's own 64 KB command limit. A backlog larger than this is split across
/// rounds rather than posted whole (which would 413 forever).
const MAX_DELIVERY_BYTES: usize = 32 * 1024;

/// Rows `wire_log` returns when the caller names no limit, and the ceiling it
/// will return at all.
const WIRE_LOG_DEFAULT_ROWS: usize = 100;
const WIRE_LOG_MAX_ROWS: usize = 2_000;

/// Total `payload_text` bytes one `wire_log` answer will carry. The row cap
/// bounds the count; this bounds the SIZE, which the rows themselves do not.
const MAX_WIRE_PAYLOAD_BYTES: usize = 256 * 1024;

/// How long `launch_game` waits for a spawned runtime to answer discovery.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `step` tolerates a queued batch making NO progress before giving
/// up. A large batch legitimately takes far longer than this to drain in total.
const STEP_STALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Wall-clock deadline for one acquired step or submitted-code operation.
/// Progress does not extend this deadline, so a cancelled request cannot
/// monopolize the per-runtime gate indefinitely.
const OPERATION_TOTAL_TIMEOUT: Duration = Duration::from_secs(120);
/// Maximum time spent confirming termination of the direct Node child after
/// code completes, throws, times out, or is cancelled.
const NODE_CHILD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the Node preflight waits for `node` to start (a cold
/// version-manager shim can take seconds).
const NODE_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum time spent confirming termination of a runtime process owned by
/// this MCP server. Failure preserves the exact-URL quarantine tombstone.
const RUNTIME_CHILD_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// Aggregate safety-cleanup budget after submitted code fails. This includes
/// queued-step cancellation, one current-input snapshot, and every required
/// input-level transition. Expiry quarantines the exact runtime URL.
const CODE_CLEANUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Per-request timeout for the (loopback or adb-forwarded) debug server.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `--attach` waits for a runtime at startup before keeping its
/// session unchecked: well inside a host's wait for the listening line.
const ATTACH_WAIT: Duration = Duration::from_secs(5);
/// Lowest debug-protocol version whose contract these tools actually keep
/// (`pending_steps` on `/state`, `frames` on `/time advance`, structured
/// `model`, and `/time cancel`).
const REQUIRED_PROTOCOL_VERSION: u64 = 8;
/// Bytes of a launched child's stdout/stderr kept for failure reporting.
const LOG_TAIL_BYTES: usize = 8 * 1024;
/// Maximum body retained from any ordinary debug-runtime text response.
const MAX_RUNTIME_TEXT_BYTES: usize = 8 * 1024 * 1024;
/// Maximum raw bytes retained for one `POST /capture` response.
const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum submitted JavaScript function source.
const MAX_NODE_CODE_BYTES: usize = 64 * 1024;
/// Maximum one-line message accepted from or sent to the Node child. This is
/// above an 8 MiB capture after base64 encoding.
const MAX_NODE_PROTOCOL_LINE_BYTES: usize = 16 * 1024 * 1024;
/// The SDK's default fixed step, as `game.step()` and `stepUntil` use.
const DEFAULT_STEP_DTS: f64 = 1.0 / 60.0;
/// Maximum SDK calls accepted from one submitted program. This is deliberately
/// above `stepUntil`'s worst-case 20,001 base calls (initial state plus one
/// step/state pair for each of 10,000 frames).
const MAX_NODE_CALLS: usize = 25_000;
/// Maximum aggregate console text retained from one submitted program.
const MAX_NODE_LOG_BYTES: usize = 64 * 1024;
/// Maximum serialized JSON text returned by one submitted-code run.
const MAX_CODE_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum decoded bytes in one asset sent through the JSON child protocol.
/// The standalone SDK can use the runtime's larger binary HTTP limit.
const MAX_CODE_ASSET_BYTES: usize = 8 * 1024 * 1024;
/// Maximum raw PNG bytes retained across all captures in one code run.
const MAX_CODE_CAPTURE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum base64 text placed in MCP image content across one code run.
const MAX_CODE_ENCODED_CAPTURE_BYTES: usize = 24 * 1024 * 1024;
/// The JavaScript host is embedded in the Rust binary and evaluated by the
/// user's Node executable. It is an RPC adapter, not a security sandbox.
const NODE_RUNNER_SOURCE: &str = include_str!("mcp_node_runner.mjs");
/// Maximum frame batch accepted by the lower-level `step` tool.
const MAX_STEP_FRAMES: u32 = 10_000;
/// How many API-reference items one `api_reference` call returns.
const MAX_API_RESULTS: usize = 20;
/// The Functor Lang language guide, embedded verbatim from the `functor-lang`
/// skill — the repository's declared source of truth for the language
/// (`CLAUDE.md` requires it to be updated whenever the language changes). It is
/// embedded rather than paraphrased so this tool cannot drift from it: there is
/// exactly one copy, and `language_guide` serves sections of it mechanically.
pub(super) const LANGUAGE_GUIDE: &str = include_str!("../../../.claude/skills/functor-lang/SKILL.md");
/// The section whose bullets front the table of contents — the "do NOT guess
/// from F#/OCaml" list, which is what an agent needs before it writes a line.
/// Matched as a slug PREFIX, so rewording the heading's tail cannot lose it.
const QUICK_FACTS_SLUG: &str = "quick-facts";

/// Serve MCP over stdio until the client disconnects, or over loopback HTTP
/// (`http` = port) until signalled or stdin closes. `attach` URLs become
/// attached sessions first, exactly as `connect_game` would make them.
/// `no_unsafe_code` drops `run_game_code_unsafe` from the tools; `app_url`
/// adds the view tools, forwarding to that app; `review` (a brief's file)
/// makes the tools a review's instead (`REVIEW_TOOLS` and its own two).
pub async fn execute(
    http: Option<u16>,
    attach: &[String],
    no_unsafe_code: bool,
    app_url: Option<&str>,
    review: Option<PathBuf>,
) -> io::Result<()> {
    // Read the secrets before anything else so a misconfigured start fails fast.
    let token = http.map(|_| super::mcp_http::token_from_env()).transpose()?;
    let app = app_url
        .map(super::mcp_app::app_link)
        .transpose()
        .map_err(io::Error::other)?;
    let server = FunctorMcp {
        http_mode: http.is_some(),
        no_unsafe_code,
        app,
        review,
        ..FunctorMcp::new()
    };
    // In the background: a slow or missing Node must not hold up the handshake
    // or any other tool. `node_runtime` waits for it or reports the failure.
    if server.router().has_route("node_runtime") {
        let server = server.clone();
        tokio::spawn(async move { server.resolved_node().await.map(|_| ()) });
    }
    for raw in attach {
        let url = raw.trim_end_matches('/');
        // Not answering now (a stopped game, a headset that is away, a slow
        // one): its session is kept and checked on first use. An answer as
        // anything else is wrong.
        let error = match tokio::time::timeout(ATTACH_WAIT, server.attach(url, std::future::pending())).await {
            Ok(Ok(_)) => continue,
            Ok(Err(error)) if !server.unavailable(url).await => {
                return Err(io::Error::other(format!("--attach {raw}: {error}")));
            }
            Ok(Err(error)) => error,
            Err(_) => format!("no answer within {}s", ATTACH_WAIT.as_secs()),
        };
        server.attach_unverified(url).map_err(io::Error::other)?;
        eprintln!("--attach {raw}: not answering now ({error}); its session waits for it");
    }
    let sessions = server.sessions.clone();
    if let (Some(port), Some(token)) = (http, token) {
        let quit = super::mcp_http::serve(server, port, token).await;
        Registry::shutdown(&sessions);
        return quit;
    }
    let service = server
        .serve(stdio())
        .await
        .map_err(|error| io::Error::other(format!("failed to start the MCP server: {error}")))?;
    // Owned children are killed on drop (`kill_on_drop`), but a client that
    // signals the server instead of closing stdin would never reach that drop —
    // and every orphan is a whole desktop runtime holding a GL context. So
    // shutdown is reached from either side.
    let running = service.waiting();
    tokio::pin!(running);
    let quit = tokio::select! {
        result = &mut running => result.map(|_| ()),
        _ = shutdown_signal() => Ok(()),
    };
    Registry::shutdown(&sessions);
    quit.map_err(|error| io::Error::other(format!("the MCP server task failed: {error}")))
}

/// Resolve when the host asks this process to stop (SIGTERM or Ctrl-C).
pub(super) async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// One game the server can talk to.
struct Session {
    url: String,
    /// Captured at insertion so a later owner cannot redirect an in-flight operation.
    endpoint: String,
    /// Serializes state-changing operations for this session. It is cloned out
    /// of the registry before awaiting, so the synchronous registry mutex is
    /// never held across runtime I/O.
    operation_gate: Arc<tokio::sync::Mutex<()>>,
    /// Exact-URL safety marker shared by aliases. A failed abort cleanup makes
    /// the runtime state ambiguous, so no alias may mutate it again. Killing an
    /// owned runtime clears it; attached runtimes require a runtime + MCP restart.
    quarantined: Arc<AtomicBool>,
    /// Per-session lifecycle marker. Exact-URL aliases share the operation
    /// gate but remain independently stoppable registry entries.
    closing: Arc<AtomicBool>,
    /// Stable even while stop temporarily takes `child` out to await it.
    owned: bool,
    /// `Some` only when this server spawned the runtime. An attached session
    /// (`connect_game`) is never killed — the runtime belongs to someone else.
    child: Option<Child>,
    /// The temporary project directory written for an inline `launch_game`,
    /// held so it lives exactly as long as the session that runs from it.
    /// Never read — its `Drop` is the whole point.
    #[allow(dead_code)]
    scratch: Option<ScratchDir>,
    /// The `functor.json` this session BOOTED with, verbatim — the launch
    /// directory's, or the inline file set's. `GET /project` reports modules,
    /// not project metadata, so this is the only place a launched session's
    /// manifest survives, and `save_project` writes it rather than
    /// reconstructing one (a multi-entry project reconstructed as
    /// `{"entry": "game.fun"}` builds green and fails at run). `None` for an
    /// ATTACHED session: the manifest of a runtime someone else started is not
    /// knowable over the wire.
    manifest: Option<String>,
    /// Attached at startup while it did not answer: discovered on first use.
    unverified: bool,
}

/// One role of a session GROUP: a runtime launched on the embedder transport,
/// whose network is this process.
#[derive(Clone, Debug)]
struct GroupMember {
    /// Registry session id (`s3`).
    session: String,
    /// The routing identity in the wire log — the role name, disambiguated
    /// when a role is launched more than once (`server`, `client1`, `client2`).
    label: String,
    /// The functor.json entry this member runs.
    role: String,
    url: String,
}

/// A set of runtimes wired to each other by this process.
///
/// One `tokio::sync::Mutex` per group covers BOTH the coordinator and the
/// pump's HTTP round-trips, so a background pump and a `step_all` round can
/// never interleave halfway through routing a batch.
struct Group {
    members: Vec<GroupMember>,
    net: NetCoordinator,
    /// Members whose last pump round failed, so the report is printed once per
    /// outage instead of 125 times a second.
    unreachable: BTreeSet<String>,
}

impl Group {
    /// Report a member the pump could not reach — once, until it recovers.
    fn note_unreachable(&mut self, label: &str, what: String) {
        if self.unreachable.insert(label.to_string()) {
            eprintln!("[coordinator] {label} unreachable — {what}");
        }
    }

    fn note_reachable(&mut self, label: &str) {
        if self.unreachable.remove(label) {
            eprintln!("[coordinator] {label} is reachable again");
        }
    }
}

/// Whether a `/net/deliver` batch is safe to keep and retry.
enum DeliveryOutcome {
    Applied,
    /// The runtime provably did not fold it — requeue.
    NotApplied(String),
    /// It may or may not have folded — report, and do NOT retry.
    Ambiguous(String),
}

/// What `spawn_runtime` hands back to the two launch tools.
struct SpawnedRuntime {
    session: String,
    url: String,
    port: u16,
    discovery: Value,
}

/// The await-safe part of a registry session.
#[derive(Clone)]
struct SessionTarget {
    url: String,
    operation_gate: Arc<tokio::sync::Mutex<()>>,
    quarantined: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
}

struct PendingConnect {
    operation_gate: Arc<tokio::sync::Mutex<()>>,
    quarantined: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    reservations: usize,
}

struct ConnectReservation {
    endpoint: String,
    registry: Weak<Mutex<Registry>>,
    url: String,
    operation_gate: Arc<tokio::sync::Mutex<()>>,
    quarantined: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    active: bool,
}

#[derive(Default)]
struct CodeOutputBudget {
    retained_text_bytes: usize,
    capture_bytes: usize,
}

#[derive(Default)]
struct CodeInputRestore {
    baseline_keys: BTreeSet<String>,
    baseline_mouse_buttons: BTreeSet<String>,
    // Active touch contacts at baseline, id → position, so a contact the code
    // ended can be re-begun where it was.
    baseline_touches: BTreeMap<u32, (f64, f64)>,
    touched_keys: BTreeSet<String>,
    touched_mouse_buttons: BTreeSet<String>,
    touched_contacts: BTreeSet<u32>,
}

impl CodeInputRestore {
    fn from_state(state: &Value) -> Self {
        let baseline_keys = state
            .pointer("/input/held_keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|value| {
                serde_json::from_value::<Key>(value.clone())
                    .ok()
                    .or_else(|| value.as_str().and_then(Key::from_name))
            })
            .filter(|key| *key != Key::Unknown)
            .map(Key::name)
            .collect();
        let baseline_mouse_buttons = ["left", "right", "middle"]
            .into_iter()
            .filter(|button| {
                state
                    .pointer(&format!("/input/mouse/buttons/{button}"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            })
            .map(str::to_string)
            .collect();
        let baseline_touches = state
            .pointer("/input/touch/touches")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|point| {
                Some((
                    u32::try_from(point.get("id")?.as_u64()?).ok()?,
                    (point.get("x")?.as_f64()?, point.get("y")?.as_f64()?),
                ))
            })
            .collect();
        Self {
            baseline_keys,
            baseline_mouse_buttons,
            baseline_touches,
            ..Self::default()
        }
    }

    fn touch_key(&mut self, key: &str) {
        if let Some(key) = Key::from_name(key) {
            self.touched_keys.insert(key.name());
        }
    }

    fn touch_mouse_button(&mut self, button: &str) {
        self.touched_mouse_buttons
            .insert(button.to_ascii_lowercase());
    }

    fn touch_contact(&mut self, id: u32) {
        self.touched_contacts.insert(id);
    }

    fn is_empty(&self) -> bool {
        self.touched_keys.is_empty()
            && self.touched_mouse_buttons.is_empty()
            && self.touched_contacts.is_empty()
    }
}

impl CodeOutputBudget {
    fn retain_json(&mut self, value: &Value) -> Result<(), String> {
        self.retain_text(json_encoded_len(value)?)
    }

    fn retain_text(&mut self, bytes: usize) -> Result<(), String> {
        self.retained_text_bytes = checked_output_total(
            self.retained_text_bytes,
            bytes,
            MAX_CODE_TEXT_BYTES,
            "submitted-code aggregate text output",
        )?;
        Ok(())
    }

    fn retain_capture(&mut self, bytes: usize) -> Result<(), String> {
        self.capture_bytes = checked_output_total(
            self.capture_bytes,
            bytes,
            MAX_CODE_CAPTURE_BYTES,
            "submitted-code aggregate raw capture output",
        )?;
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum NodeMessage {
    Ready {
        node_version: String,
        node_path: String,
    },
    Call {
        id: u64,
        method: String,
        #[serde(default)]
        args: Vec<Value>,
        /// Set on a polling helper's own calls: they fold into that span's
        /// one trace entry instead of being recorded individually.
        #[serde(default)]
        span: Option<u64>,
    },
    /// A polling helper (`stepUntil`) started; its trace entry takes this
    /// slot so it reads in call order.
    SpanBegin {
        id: u64,
        method: String,
        #[serde(default)]
        args: Value,
    },
    SpanEnd {
        id: u64,
        reason: SpanReason,
        error: Option<String>,
    },
    Log {
        level: String,
        text: String,
    },
    Complete {
        ok: bool,
        #[serde(default)]
        value: Value,
        error: Option<NodeCodeError>,
    },
    Fatal {
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SpanReason {
    Satisfied,
    Exhausted,
    PredicateThrew,
    Error,
}

/// One open polling span: aggregates of the helper's own step/state calls.
struct PollSpan {
    trace_index: usize,
    method: String,
    args: Value,
    /// Budget already charged for `args` at `SpanBegin`.
    args_bytes: usize,
    started: Instant,
    first_seq: Option<usize>,
    last_seq: Option<usize>,
    calls: usize,
    steps: u64,
    simulated_s: f64,
    terminal_state: Value,
    /// The first failed underlying call, surfaced in the entry's `error`.
    call_error: Option<String>,
}

impl PollSpan {
    fn new(trace_index: usize, method: String, args: Value, args_bytes: usize) -> Self {
        Self {
            trace_index,
            method,
            args,
            args_bytes,
            started: Instant::now(),
            first_seq: None,
            last_seq: None,
            calls: 0,
            steps: 0,
            simulated_s: 0.0,
            terminal_state: Value::Null,
            call_error: None,
        }
    }

    /// Count a call before it runs, so an interrupted call is still counted.
    fn note_call(&mut self, seq: usize) {
        self.first_seq.get_or_insert(seq);
        self.last_seq = Some(seq);
        self.calls += 1;
    }

    fn record(&mut self, seq: usize, method: &str, args: &[Value], result: Result<&Value, &str>) {
        match result {
            Ok(trace_result) => match method {
                "step" => {
                    self.steps += 1;
                    self.simulated_s += args
                        .first()
                        .and_then(Value::as_f64)
                        .unwrap_or(DEFAULT_STEP_DTS);
                }
                "state" => self.terminal_state = trace_result.clone(),
                _ => {}
            },
            Err(error) => {
                if self.call_error.is_none() {
                    self.call_error = Some(format!("{method} (seq {seq}) failed: {error}"));
                }
            }
        }
    }

    fn entry(self, reason: SpanReason, error: Option<String>) -> Value {
        let ok = reason == SpanReason::Satisfied;
        let mut entry = serde_json::json!({
            "seq": self.first_seq,
            "method": self.method,
            "args": self.args,
            "ok": ok,
            "elapsed_ms": self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            "polling": {
                "reason": reason,
                "steps": self.steps,
                "simulated_s": self.simulated_s,
                "calls": self.calls,
                "last_seq": self.last_seq,
            },
            "result": self.terminal_state,
        });
        if !ok {
            let error = self
                .call_error
                .or(error)
                .unwrap_or_else(|| "stepUntil did not finish".into());
            entry["error"] = Value::String(truncate_chars(error, 16 * 1024));
        }
        entry
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct NodeCodeError {
    name: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack: Option<String>,
}

struct NodeCodeOutput {
    node_version: String,
    return_value: Value,
    code_error: Option<NodeCodeError>,
    failure: Option<String>,
    trace: Vec<Value>,
    open_spans: BTreeMap<u64, PollSpan>,
    logs: Vec<Value>,
    captures: Vec<CodeCapture>,
    calls_executed: usize,
    final_state: Option<Value>,
    final_state_summary: Option<Value>,
    output_budget: CodeOutputBudget,
}

impl NodeCodeOutput {
    /// Close any span the run left open (child crash, timeout, un-awaited
    /// `stepUntil`) as an `error` entry, so its slot never stays empty.
    fn close_open_spans(&mut self, cause: Option<&str>) {
        for (_, span) in std::mem::take(&mut self.open_spans) {
            let index = span.trace_index;
            let error = format!(
                "the run ended before {} finished{}",
                span.method,
                cause.map(|cause| format!(": {cause}")).unwrap_or_default()
            );
            let args_bytes = span.args_bytes;
            let entry = span.entry(SpanReason::Error, Some(error));
            // Best effort: the run already failed or ended, and the final
            // summary is serialized under the same bound regardless.
            let _ = json_encoded_len(&entry).and_then(|bytes| {
                self.output_budget
                    .retain_text(bytes.saturating_sub(args_bytes))
            });
            self.trace[index] = entry;
        }
    }
}

struct SdkCallOutput {
    value: Value,
    trace_result: Value,
}

enum AdvanceRequestError {
    /// A 4xx response, or a request never sent, proves the runtime queued no
    /// clock work, so cancelling here could delete somebody else's queue.
    Rejected(String),
    /// Transport, response-body, and 5xx failures cannot prove whether the
    /// runtime accepted the command. They require queued-step cleanup.
    Ambiguous(String),
}

/// A project directory this server created and owns. Dropping it (when the
/// session is stopped, or when the whole server shuts down) removes the
/// directory — an inline-launched game's source has no durable home unless
/// `save_project` gives it one.
struct ScratchDir(std::path::PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Create a fresh directory this server owns, under the system temp dir.
fn scratch_dir() -> Result<ScratchDir, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut last = String::new();
    // `create_dir` rather than `create_dir_all`: an existing directory of this
    // name is someone else's (a killed earlier server with the same pid), not
    // ours to fill and later delete — so take the next name instead.
    for _ in 0..16 {
        let suffix = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("functor-mcp-{}-{suffix}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                // The game's source is the client's, and on a shared /tmp the
                // default would be world-readable.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
                }
                return Ok(ScratchDir(path));
            }
            Err(error) => last = error.to_string(),
        }
    }
    Err(format!("could not create a scratch project dir: {last}"))
}

#[derive(Default)]
struct Registry {
    next_id: u32,
    sessions: BTreeMap<String, Session>,
    /// Exact-URL safety tombstones. A quarantined marker deliberately outlives
    /// attached session ids, so detach/reconnect cannot bless ambiguous state
    /// in the same MCP process.
    url_quarantines: BTreeMap<String, Arc<AtomicBool>>,
    /// Transient exact-URL lifecycles created before connect discovery. Each
    /// entry is removed when its RAII reservations complete or are cancelled.
    pending_connects: BTreeMap<String, PendingConnect>,
    /// Coordinated groups by id (`g1`), and the reverse index a `step_all`
    /// uses to find the group a session belongs to.
    groups: BTreeMap<String, Arc<tokio::sync::Mutex<Group>>>,
    session_groups: BTreeMap<String, String>,
    next_group: u32,
    /// Attached sessions forgotten on purpose, by id, with why: a call
    /// naming one says so rather than listing the others.
    gone: BTreeMap<String, String>,
    /// URLs whose attached sessions were forgotten for a project switch: the
    /// runtime there may be another project's now, so no connect reaches it.
    revoked: BTreeSet<String>,
}

fn launch_scoped(url: &str) -> bool {
    // MCP generates UUIDs on loopback. A gateway may mount a game at /launch/counter.
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.host_str().is_some_and(|host| {
            host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        })
            && u.path().strip_prefix(LAUNCH_PATH_PREFIX)
                .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok())
    })
}

impl Registry {
    fn insert(
        &mut self,
        url: String,
        child: Option<(Child, String)>,
        scratch: Option<ScratchDir>,
        manifest: Option<String>,
    ) -> String {
        // A launched child is a process this server just created, so it starts
        // a fresh exact-URL lifecycle even if an old attached runtime used the
        // same port. Attached insertions must retain any tombstone.
        let existing = child
            .is_none()
            .then(|| {
                self.pending_connects
                    .get(&url)
                    .map(|pending| (pending.operation_gate.clone(), pending.quarantined.clone()))
                    .or_else(|| {
                        self.sessions
                            .values()
                            .find(|session| session.url == url)
                            .map(|session| {
                                (session.operation_gate.clone(), session.quarantined.clone())
                            })
                    })
            })
            .flatten();
        let (operation_gate, quarantined) = existing.unwrap_or_else(|| {
            (
                Arc::new(tokio::sync::Mutex::new(())),
                if child.is_some() {
                    Arc::new(AtomicBool::new(false))
                } else {
                    self.url_quarantines
                        .get(&url)
                        .cloned()
                        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
                },
            )
        });
        self.insert_with_gate(url, child, scratch, manifest, operation_gate, quarantined)
    }

    /// Refuse a launched child's URL while a session has it. A URL is a
    /// session's identity (its gate, stop and group routing go by it), and the
    /// OS can hand a crashed game's port to the next launch.
    fn refuse_taken(&self, url: &str) -> Result<(), String> {
        match self.sessions.iter().find(|(_, session)| session.url == url) {
            Some((id, _)) => Err(format!(
                "the runtime was given {url}, still the address of session {id:?}: stop {id:?} \
if it is still listed, then launch again"
            )),
            // It would attach on the operation gate it made for the old owner.
            None if self.pending_connects.contains_key(url) => Err(format!(
                "the runtime was given {url}, which a connect_game is still waiting on: launch again"
            )),
            None => Ok(()),
        }
    }

    /// Exact-address aliases share the owner's launch.
    fn endpoint(&self, url: &str) -> String {
        self.sessions.values().find(|s| s.url == url)
            .map_or_else(|| url.to_owned(), |s| s.endpoint.clone())
    }

    /// Refuse a request to a launched runtime that exited: its port is free,
    /// so whatever answers there now is not that session's game.
    fn refuse_exited(&mut self, url: &str) -> Result<(), String> {
        for (id, session) in self.sessions.iter_mut().filter(|(_, s)| s.url == url || s.endpoint == url) {
            if let Some(Ok(Some(status))) = session.child.as_mut().map(Child::try_wait) {
                return Err(format!("session {id:?}'s runtime at {url} exited ({status}): \
stop {id:?} to free that address"));
            }
        }
        Ok(())
    }

    fn insert_with_gate(
        &mut self,
        url: String,
        child: Option<(Child, String)>,
        scratch: Option<ScratchDir>,
        manifest: Option<String>,
        operation_gate: Arc<tokio::sync::Mutex<()>>,
        quarantined: Arc<AtomicBool>,
    ) -> String {
        self.next_id += 1;
        let id = format!("s{}", self.next_id);
        let owned = child.is_some();
        let (child, endpoint) = match child {
            Some((child, launch)) => (Some(child), launch_url(&url, &launch)),
            None => (None, self.endpoint(&url)),
        };
        self.url_quarantines
            .insert(url.clone(), quarantined.clone());
        self.sessions.insert(
            id.clone(),
            Session {
                url,
                endpoint,
                operation_gate,
                quarantined,
                closing: Arc::new(AtomicBool::new(false)),
                owned,
                child,
                scratch,
                manifest,
                unverified: false,
            },
        );
        id
    }

    fn reserve_connect(
        &mut self,
        url: &str,
    ) -> (
        Arc<tokio::sync::Mutex<()>>,
        Arc<AtomicBool>,
        Arc<AtomicBool>,
    ) {
        if let Some(pending) = self.pending_connects.get_mut(url) {
            pending.reservations += 1;
            return (
                pending.operation_gate.clone(),
                pending.quarantined.clone(),
                pending.closing.clone(),
            );
        }
        let existing = self
            .sessions
            .values()
            .find(|session| session.url == url)
            .map(|session| (session.operation_gate.clone(), session.quarantined.clone()));
        let (operation_gate, quarantined) = existing.unwrap_or_else(|| {
            (
                Arc::new(tokio::sync::Mutex::new(())),
                self.url_quarantines
                    .get(url)
                    .cloned()
                    .unwrap_or_else(|| Arc::new(AtomicBool::new(false))),
            )
        });
        self.url_quarantines
            .insert(url.to_string(), quarantined.clone());
        let owned_stop_in_progress = self.sessions.values().any(|session| {
            session.url == url && session.owned && session.closing.load(Ordering::Acquire)
        });
        let closing = Arc::new(AtomicBool::new(owned_stop_in_progress));
        self.pending_connects.insert(
            url.to_string(),
            PendingConnect {
                operation_gate: operation_gate.clone(),
                quarantined: quarantined.clone(),
                closing: closing.clone(),
                reservations: 1,
            },
        );
        (operation_gate, quarantined, closing)
    }

    fn release_connect(&mut self, url: &str, lifecycle: &Arc<AtomicBool>) {
        let remove = match self.pending_connects.get_mut(url) {
            Some(pending) if Arc::ptr_eq(&pending.closing, lifecycle) => {
                pending.reservations = pending.reservations.saturating_sub(1);
                pending.reservations == 0
            }
            _ => false,
        };
        if remove {
            self.pending_connects.remove(url);
        }
    }

    /// The session's base URL, or an error naming the sessions that do exist —
    /// a stale id is the most common agent mistake, so it must be self-correcting.
    fn url(&self, id: &str) -> Result<String, String> {
        self.target(id).map(|target| target.url)
    }

    /// Resolve a diagnostic read without treating an exact-URL quarantine as
    /// a mutation. Reads are how a caller inspects the ambiguous state before
    /// deciding which owned session to stop or attached runtime to restart.
    fn read_url(&self, id: &str) -> Result<String, String> {
        match self.sessions.get(id) {
            Some(session) if session.closing.load(Ordering::Acquire) => {
                Err(format!("session {id:?} is stopping; no new operation can start"))
            }
            Some(session) => Ok(session.endpoint.clone()),
            None if self.gone.contains_key(id) => Err(format!("session {id:?}: {}", self.gone[id])),
            None if self.sessions.is_empty() => Err(format!(
                "unknown session {id:?}: no sessions yet — start one with launch_game or connect_game"
            )),
            None => Err(format!(
                "unknown session {id:?}: known sessions are {}",
                self.ids().join(", ")
            )),
        }
    }

    /// Clone the runtime address and async operation gate while holding the
    /// registry briefly. Callers may then drop the registry guard and await.
    fn target(&self, id: &str) -> Result<SessionTarget, String> {
        match self.sessions.get(id) {
            Some(session) if session.quarantined.load(Ordering::Acquire) => {
                Err(format!(
                    "session {id:?} is quarantined because abort cleanup could not be confirmed; \
stop an owned session, or restart both an attached runtime and this MCP server, before mutating {}",
                    session.url
                ))
            }
            Some(session) if session.closing.load(Ordering::Acquire) => {
                Err(format!("session {id:?} is stopping; no new operation can start"))
            }
            Some(session) => Ok(SessionTarget {
                url: session.endpoint.clone(),
                operation_gate: session.operation_gate.clone(),
                quarantined: session.quarantined.clone(),
                closing: session.closing.clone(),
            }),
            None if self.gone.contains_key(id) => Err(format!("session {id:?}: {}", self.gone[id])),
            None if self.sessions.is_empty() => Err(format!(
                "unknown session {id:?}: no sessions yet — start one with launch_game or connect_game"
            )),
            None => Err(format!(
                "unknown session {id:?}: known sessions are {}",
                self.ids().join(", ")
            )),
        }
    }

    fn ids(&self) -> Vec<String> {
        self.sessions.keys().cloned().collect()
    }

    /// The `functor.json` this session booted with, if this server launched it.
    fn manifest(&self, id: &str) -> Option<String> {
        self.sessions.get(id).and_then(|s| s.manifest.clone())
    }

    fn remove(&mut self, id: &str) -> Result<Session, String> {
        self.sessions
            .remove(id)
            .ok_or_else(|| self.url(id).expect_err("id is absent"))
    }

    /// Mark the appropriate lifecycle closing while holding the registry
    /// mutex. Owned stop closes the whole exact-URL group and pending connects;
    /// attached stop closes only the requested id.
    fn begin_stop(&mut self, id: &str) -> Result<(SessionTarget, bool), String> {
        let Some(session) = self.sessions.get(id) else {
            return Err(self.url(id).expect_err("id is absent"));
        };
        if session.closing.load(Ordering::Acquire) {
            return Err(format!("session {id:?} is already stopping"));
        }
        let url = session.url.clone();
        let operation_gate = session.operation_gate.clone();
        let closing = session.closing.clone();
        let owned = session.owned;
        if owned {
            for alias in self.sessions.values().filter(|alias| alias.url == url) {
                alias.closing.store(true, Ordering::Release);
            }
            if let Some(pending) = self.pending_connects.get(&url) {
                pending.closing.store(true, Ordering::Release);
            }
        } else {
            closing.store(true, Ordering::Release);
        }
        Ok((
            SessionTarget {
                url,
                operation_gate,
                quarantined: session.quarantined.clone(),
                closing,
            },
            owned,
        ))
    }

    fn take_child(&mut self, id: &str) -> Result<Option<Child>, String> {
        self.sessions
            .get_mut(id)
            .map(|session| session.child.take())
            .ok_or_else(|| self.url(id).expect_err("id is absent"))
    }

    fn remove_url(&mut self, url: &str) -> Vec<Session> {
        let ids: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, session)| session.url == url)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| self.remove(&id).ok())
            .collect()
    }

    /// Clear a tombstone only after this server has killed the runtime it
    /// owned. Detaching an attached id is intentionally insufficient.
    fn clear_owned_url_tombstone(&mut self, url: &str) {
        self.url_quarantines.remove(url);
    }

    /// Forget every attached session, `why` named to a later call, and
    /// revoke their URLs and those being connected; the ids and the URLs.
    /// Launched sessions (and their URLs) stay.
    fn forget_attached(&mut self, why: &str) -> (Vec<String>, BTreeSet<String>) {
        let ids: Vec<String> = (self.sessions.iter())
            .filter(|(_, s)| !s.owned)
            .map(|(id, _)| id.clone())
            .collect();
        let mut urls: BTreeSet<String> = self.pending_connects.keys().cloned().collect();
        for id in &ids {
            if let Ok(session) = self.remove(id) {
                // An operation already past its gate stops at its next check.
                session.closing.store(true, Ordering::Release);
                urls.insert(session.url);
            }
            self.gone.insert(id.clone(), why.to_string());
        }
        urls.retain(|url| !self.sessions.values().any(|s| s.owned && &s.url == url));
        for url in &urls {
            // A connect in flight there attaches nothing.
            if let Some(pending) = self.pending_connects.remove(url) {
                pending.closing.store(true, Ordering::Release);
            }
        }
        self.revoked.extend(urls.iter().cloned());
        (ids, urls)
    }

    /// A scoped URL as a second registry key would bypass the owner's operation gate.
    fn check_attach_url(&self, url: &str) -> Result<(), String> {
        if launch_scoped(url) {
            return Err("attach to the runtime address without /launch/<id>".into());
        }
        match self.revoked.contains(url) {
            true => Err(format!(
                "{url} was this run's game before it switched the app's project, and may be \
another project's now: this run does not reach it"
            )),
            false => Ok(()),
        }
    }

    /// Kill every owned child. Attached sessions are only forgotten.
    fn shutdown(registry: &Arc<Mutex<Registry>>) {
        let mut guard = registry.lock().expect("mcp registry poisoned");
        for (_, mut session) in std::mem::take(&mut guard.sessions) {
            if let Some(child) = session.child.as_mut() {
                let _ = child.start_kill();
            }
        }
    }
}

impl ConnectReservation {
    fn target(&self) -> SessionTarget {
        SessionTarget {
            url: self.url.clone(),
            operation_gate: self.operation_gate.clone(),
            quarantined: self.quarantined.clone(),
            closing: self.closing.clone(),
        }
    }

    fn finish(mut self) -> Result<String, String> {
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| "the MCP session registry shut down during connect".to_string())?;
        let mut guard = registry.lock().expect("mcp registry poisoned");
        guard.check_attach_url(&self.url)?;
        let same_lifecycle = guard
            .pending_connects
            .get(&self.url)
            .is_some_and(|pending| {
                Arc::ptr_eq(&pending.operation_gate, &self.operation_gate)
                    && Arc::ptr_eq(&pending.quarantined, &self.quarantined)
                    && Arc::ptr_eq(&pending.closing, &self.closing)
            });
        let result = if self.quarantined.load(Ordering::Acquire) {
            Err(format!(
                "runtime at {} is quarantined because abort cleanup could not be confirmed; \
stop it if owned, or restart both the attached runtime and this MCP server",
                self.url
            ))
        } else if self.closing.load(Ordering::Acquire) {
            Err(format!(
                "runtime at {} is stopping; connect did not create a session",
                self.url
            ))
        } else if !same_lifecycle {
            Err(format!(
                "the connection lifecycle for {} changed before insertion",
                self.url
            ))
        } else {
            Ok(guard.insert_with_gate(
                self.url.clone(),
                None,
                None,
                // Attached: the runtime's manifest is not on this wire.
                None,
                self.operation_gate.clone(),
                self.quarantined.clone(),
            ))
        };
        guard.release_connect(&self.url, &self.closing);
        self.active = false;
        result
    }
}

impl Drop for ConnectReservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Some(registry) = self.registry.upgrade() {
            registry
                .lock()
                .expect("mcp registry poisoned")
                .release_connect(&self.url, &self.closing);
        }
    }
}

#[derive(Clone)]
pub struct FunctorMcp {
    pub(super) http: reqwest::Client,
    direct: reqwest::Client,
    sessions: Arc<Mutex<Registry>>,
    /// The prelude API reference, generated on first use. The `.funi` sources
    /// are embedded in this binary, so it cannot change while we run.
    docs: Arc<OnceLock<Result<ApiReference, String>>>,
    /// The JSON object an embedding app last `PUT /app-context` (HTTP mode).
    app_context: Arc<Mutex<Option<Value>>>,
    /// Served over HTTP, where an app can set the context: lists `app_context`.
    http_mode: bool,
    /// The Node executable `run_game_code_unsafe` launches, probed at startup.
    node: Arc<Mutex<NodeProbe>>,
    /// `--no-unsafe-code`: `run_game_code_unsafe` and `node_runtime` are
    /// neither listed nor callable.
    no_unsafe_code: bool,
    /// `--app-url`: the view tools exist and forward there.
    pub(super) app: Option<super::mcp_app::AppLink>,
    /// `--review`: the brief `task_change` returns; the tools are a review's.
    pub(super) review: Option<PathBuf>,
}

/// What `capture_failure` writes and returns.
struct RecordedFailure {
    frame: u64,
    message: Value,
    gif: Vec<u8>,
    png: Vec<u8>,
    /// The first redrawn frame the game was failing in, whose picture may be
    /// stale, and its error.
    step_error: Option<String>,
}

pub(super) fn ok_text(text: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

/// A tool-level error: the request was valid, the operation failed in a way the
/// caller should read (a 400 from `/input`, a load error from `/reload-source`).
pub(super) fn tool_error(text: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::error(vec![ContentBlock::text(text)]))
}

fn code_tool_error(text: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    tool_error(truncate_code_error(text.into()))
}

/// Collapse an early `Err(String)` into a tool error, or run the body.
macro_rules! resolve {
    ($expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(message) => return tool_error(message),
        }
    };
}

#[derive(Deserialize, JsonSchema)]
pub struct LaunchArgs {
    /// Project directory (the one holding `functor.json`), absolute or relative
    /// to the MCP server's working directory. Give this OR `files`.
    pub dir: Option<String>,
    /// `[path, source]` pairs — the whole project inline, entry `.fun` first.
    /// The server writes them to a scratch directory it owns and removes when
    /// the session stops, so a client with no filesystem can run a game it
    /// just wrote. A `functor.json` pair is honored; without one the server
    /// synthesizes a single-entry manifest. Give this OR `dir`.
    pub files: Option<Vec<(String, String)>>,
    /// Named entry, for a project whose functor.json declares `entries` — the
    /// ROLE this session runs (`"server"`, `"client"`). Defaults to `client`,
    /// or the sole entry. Launch one session per role to simulate a
    /// multiplayer game.
    pub entry: Option<String>,
    /// `"hidden"` (default) renders into an invisible window — `capture_frame`
    /// works. `"headless"` creates no GL context at all — no display or GPU
    /// needed, but `capture_frame` then fails.
    pub mode: Option<String>,
    /// Include the runtime's full endpoint index in the response (default
    /// false). The response always carries `protocol_version`, which is the
    /// part a caller acts on; the index is the same ~2 KB on every launch, and
    /// `GET /` on the session's url serves it at any time.
    pub discovery: Option<bool>,
    /// Start with the clock paused on frame 0 (default false): `init` and its
    /// zero-time bootstrap step run, and nothing advances until `step` or
    /// `resume`, so repeated launches show the same first model.
    pub paused: Option<bool>,
    /// Pin the paused clock to this game time (seconds) before launch
    /// returns, so the first `step` runs from it. Implies `paused` (a running
    /// clock would tick before the pin); `paused: false` with it is an error.
    /// `init`'s bootstrap step, and any draw before the pin, run at 0.
    pub tts: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ConnectArgs {
    /// Base URL of a running debug server, e.g. `http://127.0.0.1:8123`.
    pub url: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct SessionArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct SceneArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
    /// Answer with counts and a bounded list of nodes instead of the whole
    /// scene.
    #[serde(default)]
    pub summary: bool,
    #[serde(flatten)]
    pub options: SceneSummaryOptions,
}

/// What a scene summary lists; giving one asks for a summary.
#[derive(Default, Deserialize, JsonSchema)]
pub struct SceneSummaryOptions {
    /// Only nodes of these kinds: `cube`, `model`, `text`, `group`, … (an
    /// unknown one's error lists them). Default: every kind that draws.
    #[serde(alias = "kind")]
    pub kinds: Option<Vec<String>>,
    /// At most this many nodes, 1 to 1000 (default 100).
    pub limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct PhysicsArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
    #[serde(flatten)]
    pub options: PhysicsOptions,
}

#[derive(Default, Deserialize, JsonSchema)]
pub struct PhysicsOptions {
    /// Only the bodies with these tags, and contacts that involve one.
    #[serde(alias = "tag")]
    pub tags: Option<Vec<String>>,
    /// At most this many bodies, and contacts, 1 to 1000 (default 100).
    pub limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct UiArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
    #[serde(flatten)]
    pub options: UiOptions,
}

#[derive(Default, Deserialize, JsonSchema)]
pub struct UiOptions {
    /// Only controls of these kinds: `button`, `slider`, `text_input`.
    #[serde(alias = "kind")]
    pub kinds: Option<Vec<String>>,
    /// At most this many controls, 1 to 1000 (default 100).
    pub limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct TraceArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
    /// Answer with a bounded list of the calls instead of the whole trace.
    #[serde(default)]
    pub summary: bool,
    #[serde(flatten)]
    pub options: TraceSummaryOptions,
}

/// What a trace summary lists; giving one asks for a summary.
#[derive(Default, Deserialize, JsonSchema)]
pub struct TraceSummaryOptions {
    /// Only calls of these entry points, such as `tick` or `update`.
    #[serde(alias = "entry")]
    pub entries: Option<Vec<String>>,
    /// Also give each call's `result` (as structure) or `bindings` (the values
    /// its names had).
    pub fields: Option<Vec<String>>,
    /// At most this many calls, and bindings in each, 1 to 1000 (default 100).
    pub limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CaptureArgs {
    /// Session id from `launch_game` / `connect_game` (see `list_sessions`).
    pub session: String,
    /// Wait for a picture of this game frame or later, numbered as
    /// `get_state`'s `frame` (what `step` returned). Fails after 8 seconds
    /// without it: calls on a session run one at a time, so step first.
    /// Default: the next rendered frame.
    pub frame: Option<u64>,
    /// A name for the picture, returned beside it. Kept to letters, digits,
    /// `.`, `_` and `-` (anything else becomes `-`), at most 64 of them.
    pub label: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct InputArgs {
    pub session: String,
    /// The `POST /input` body verbatim, tagged by `type`.
    pub command: Value,
}

#[derive(Deserialize, JsonSchema)]
pub struct PauseArgs {
    pub session: String,
    /// Time-to-show to pin at. Defaults to the session's current `tts`, so the
    /// game freezes exactly where it is.
    pub tts: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct StepArgs {
    pub session: String,
    /// Delta time for each step, in seconds (default 0.016).
    pub dts: Option<f64>,
    /// How many steps to queue (default 1, maximum 10,000).
    pub frames: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct StepAllArgs {
    /// The sessions to step, in the order they must step — producer first,
    /// then the authority, then any observer. The order is the caller's
    /// declaration and this tool preserves it exactly.
    pub sessions: Vec<String>,
    /// Delta time for each step, in seconds (default 0.016). Every session
    /// steps by the same amount, which is what keeps them in lockstep.
    pub dts: Option<f64>,
    /// How many steps each session runs per round (default 1, maximum 10,000).
    pub frames: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct LaunchGroupArgs {
    /// Project directory (the one holding `functor.json`), absolute or
    /// relative to the MCP server's working directory. A group launches from a
    /// directory only: its roles come from that manifest's `entries`.
    pub dir: String,
    /// The roles to launch, IN ORDER — the launch order and the order to pass
    /// to `step_all`, so put the authority where the protocol needs it.
    /// Repeats are allowed and are how a group gets two clients:
    /// `["server", "client", "client"]`. Omit it for one session per declared
    /// entry, with a role named `server` first.
    pub roles: Option<Vec<String>>,
    /// `"headless"` (default here — a group is usually driven, not watched)
    /// creates no GL context at all; `"hidden"` renders into an invisible
    /// window so `capture_frame` returns pixels.
    pub mode: Option<String>,
    /// Start every role paused on frame 0 (default false), as `launch_game`'s
    /// `paused`.
    pub paused: Option<bool>,
    /// Pin every role's paused clock to this game time before launch returns,
    /// as `launch_game`'s `tts`. Implies `paused`.
    pub tts: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WireLogArgs {
    /// Group id from `launch_session_group`. Omit it when only one group is
    /// running.
    pub group: Option<String>,
    /// Return only rows with a HIGHER `seq` than this — read the last row's
    /// `seq` before a `step_all` round and pass it after to get exactly that
    /// round's traffic.
    pub since: Option<u64>,
    /// Newest-first row cap (default 100, maximum 2000). Rows are returned
    /// oldest-first within that window.
    pub limit: Option<usize>,
    /// One session label (`"server"`, `"client2"`), or an unordered pair
    /// (`"client1:server"`) — only traffic touching it, or between them.
    pub link: Option<String>,
    /// With a single-label `link`: `"sent"` (rows FROM it) or `"received"`
    /// (rows TO it). Without one it is an error, since there is no reference
    /// point for a direction.
    pub direction: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct FramesArgs {
    pub session: String,
    /// How many of the newest frames to return (default: the whole ring, 600).
    pub last: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ProfileArgs {
    pub session: String,
    /// How many frames to record, 1 to 600 (default 120).
    pub frames: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CaptureFailureArgs {
    pub session: String,
    /// Directory to write into, created if missing. Defaults to one under the
    /// system temp directory.
    pub dir: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct RewindArgs {
    pub session: String,
    /// The recorded frame to restore, as `/state` reports `frame`.
    pub frame: u64,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReloadSourceArgs {
    pub session: String,
    /// The complete new `.fun` source for the entry module.
    pub source: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReloadProjectArgs {
    pub session: String,
    /// `[path, source]` pairs covering every sibling module, entry first.
    pub files: Vec<(String, String)>,
}

#[derive(Deserialize, JsonSchema)]
pub struct InitGameArgs {
    /// Directory to scaffold, absolute or relative to the MCP server's
    /// working directory. It is created if it does not exist.
    pub dir: String,
    /// A template name from `functor init --list` (default `"3d"`, a small lit
    /// scene); an unknown name's error lists them all. For `"multiplayer"`,
    /// run the authority with `launch_game`'s `entry: "server"`.
    pub template: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveProjectArgs {
    pub session: String,
    /// Directory to write the project into, absolute or relative to the MCP
    /// server's working directory. Created if it does not exist.
    pub dir: String,
    /// Replace a project already in `dir` (default false, which refuses):
    /// its `.fun`/`.funi` modules are overwritten, and any this session does
    /// NOT have is deleted, so the directory ends up being exactly the
    /// running program. Its `functor.json` is kept.
    pub overwrite: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ApiReferenceArgs {
    /// What to look for, matched case-insensitively against item names,
    /// qualified paths (`Scene.cube`), signatures and doc text. Omit it (with
    /// `module` set) to list a whole module.
    pub query: Option<String>,
    /// Narrow to one prelude module, e.g. `"Scene"` or `"Effect"`.
    pub module: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct LanguageGuideArgs {
    /// A section name from the guide's own table of contents, e.g.
    /// `"syntax-subset"` or `"the-game-contract"` (a unique fragment of one is
    /// enough). Omit it to get the table of contents plus the quick facts.
    pub section: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct RunGameCodeUnsafeArgs {
    /// Session id from `launch_game` / `connect_game`.
    pub session: String,
    /// A JavaScript function invoked as `await program(game)`, for example:
    /// `async (game) => { await game.pause(); await game.step(); return await game.state(); }`.
    /// This is arbitrary local Node.js code and is RCE-equivalent by design.
    pub code: String,
    /// Execution wall-clock limit in milliseconds (default and maximum
    /// 120,000). It covers setup, code, and the final state snapshot. Direct
    /// child shutdown (2 seconds) and safety cleanup (30 seconds) are separately
    /// bounded and may extend the response. Processes deliberately started by
    /// trusted submitted code are outside this lifecycle boundary.
    pub timeout_ms: Option<u64>,
    /// Include the complete final `/state` response (default true). Set false
    /// when submitted code already selects its proof into `return_value`: the
    /// parent still takes the final snapshot for cleanup/integrity, but returns
    /// only `final_state_summary` with runtime/input facts and model byte size.
    pub include_final_state: Option<bool>,
}

#[tool_router]
impl FunctorMcp {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .build()
                .expect("failed to build the MCP HTTP client"),
            // Only the loopback listener may answer for a launched child.
            direct: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .build()
                .expect("failed to build the launch HTTP client"),
            sessions: Arc::new(Mutex::new(Registry::default())),
            docs: Arc::new(OnceLock::new()),
            node: Arc::default(),
            app_context: Arc::new(Mutex::new(None)),
            http_mode: false,
            no_unsafe_code: false,
            app: None,
            review: None,
        }
    }

    /// The embedding app's current context: the JSON object the app hosting
    /// this server last supplied, saying what its user is looking at — e.g.
    /// `view` (which panel), `file` (the open file) and `session` (the game
    /// session in view). Read it to resolve "this file" or "this game". It may
    /// be absent: `context` is null when no app has supplied one. Its keys
    /// are the app's, not a fixed schema. Served over HTTP only.
    #[tool]
    async fn app_context(&self) -> Result<CallToolResult, ErrorData> {
        let context = self.app_context.lock().expect("app context poisoned").clone();
        let body = match context {
            Some(context) => serde_json::json!({ "context": context }),
            None => serde_json::json!({
                "context": null,
                "note": "none set: no embedding app has supplied a context",
            }),
        };
        ok_text(body.to_string())
    }

    /// Search the engine API reference: the `.funi` prelude embedded in this
    /// binary — the same reference `functor docs` renders. `query` matches
    /// case-insensitively against item names, qualified paths (`Scene.cube`),
    /// signatures and doc text, best matches first; `module` narrows to one
    /// prelude module, and lists all of its items when `query` is omitted. This
    /// tool needs no session — it answers before any game is launched.
    #[tool]
    async fn api_reference(
        &self,
        Parameters(args): Parameters<ApiReferenceArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let reference = resolve!(self.api_docs());
        let query = args.query.as_deref().unwrap_or("");
        let hits = resolve!(search_api(reference, query, args.module.as_deref()));
        if hits.is_empty() {
            return tool_error(format!(
                "no API items match {query:?}{}. {}",
                match args.module.as_deref() {
                    Some(module) => format!(" in module {module:?}"),
                    None => String::new(),
                },
                modules_hint(reference)
            ));
        }
        // A whole-module listing is bounded by the module itself, so browsing
        // is never truncated — only an open search is.
        let limit = (!query.trim().is_empty()).then_some(MAX_API_RESULTS);
        ok_text(render_api_hits(&hits, limit))
    }

    /// Read the Functor Lang LANGUAGE guide: syntax, semantics, the modules
    /// model, the `init`/`tick`/`draw` game contract, and hot-reload rules —
    /// the `functor-lang` skill, embedded verbatim, which is this repository's
    /// source of truth for the language. Functor Lang is NOT F# or OCaml: it
    /// has `:=` assignment, thread-LAST pipelines (`x |> f(a)` is `f(a, x)`),
    /// `if/then/else` only as an expression, no loops and no `<>` — guessing
    /// from F#/OCaml habits produces parse errors, so read this first. Called
    /// with no arguments it returns the table of contents plus those quick
    /// facts; `section` returns one section's full text. This is the language;
    /// `api_reference` is the prelude API (`Scene.cube`'s signature). Neither
    /// needs a session.
    #[tool]
    async fn language_guide(
        &self,
        Parameters(args): Parameters<LanguageGuideArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let (intro, sections) = guide_sections(LANGUAGE_GUIDE);
        match args
            .section
            .as_deref()
            .map(str::trim)
            .filter(|section| !section.is_empty())
        {
            Some(wanted) => {
                let index = resolve!(find_guide_section(&sections, wanted));
                ok_text(render_guide_section(&sections, index))
            }
            None => ok_text(render_guide_contents(intro, &sections)),
        }
    }

    /// Start a game as a child process with its debug server on a free port,
    /// and return its session id. The project comes from `dir` (a directory
    /// holding `functor.json`) OR from `files` — the whole project inline, so
    /// a client with no filesystem can run a game it just wrote. Defaults to
    /// `hidden` mode (an invisible GL window, so `capture_frame` returns
    /// pixels); `headless` needs no display or GPU at all but has no pixels,
    /// so `capture_frame` fails there.
    #[tool]
    async fn launch_game(
        &self,
        Parameters(args): Parameters<LaunchArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let mode = args.mode.as_deref().unwrap_or("hidden");
        let mode_flag = match mode {
            "hidden" => "--hidden",
            "headless" => "--headless",
            other => {
                return tool_error(format!(
                    "unknown mode {other:?}: expected \"hidden\" (pixels, capture_frame works) \
or \"headless\" (no GL, no capture)"
                ))
            }
        };
        let clock = resolve!(launch_clock(args.paused, args.tts));
        // Exactly one source of game source: a project already on disk, or the
        // whole project inline. The inline form is written to a scratch
        // directory this server owns and then launched like any other, so the
        // runtime's own load path, file-watch hot reload, and `reload_source`
        // all keep working afterwards.
        let (dir, scratch) = match (&args.dir, &args.files) {
            (Some(dir), None) => (std::path::PathBuf::from(dir), None),
            (None, Some(files)) => {
                let files = resolve!(scratch_project_files(files));
                let scratch = resolve!(scratch_dir());
                resolve!(write_project_files(&scratch.0, &files));
                (scratch.0.clone(), Some(scratch))
            }
            (Some(_), Some(_)) => {
                return tool_error(
                    "give dir OR files, not both: dir launches a project already on disk, \
files writes the inline project to a scratch directory this server owns",
                )
            }
            (None, None) => {
                return tool_error(
                    "give dir (a project directory holding functor.json) or files \
([path, source] pairs, the entry .fun first) to launch a project that is not on disk",
                )
            }
        };
        // Remember the manifest this session boots with, BEFORE the game runs:
        // `GET /project` reports modules, not project metadata, so this is the
        // only copy `save_project` can write back. Both arms above leave a
        // `functor.json` in `dir` (the inline path synthesizes one), and an
        // unreadable manifest is not this tool's error to raise — the launch
        // below fails on it with the runtime's own message.
        let manifest = std::fs::read_to_string(dir.join("functor.json")).ok();
        let spawned = resolve!(
            self.spawn_runtime(&dir, args.entry.as_deref(), mode_flag, clock, scratch, manifest, false)
                .await
        );
        let (id, url, port, discovery) = (
            spawned.session,
            spawned.url,
            spawned.port,
            spawned.discovery,
        );
        let mut response = serde_json::json!({
            "session": id,
            "url": url,
            "port": port,
            "mode": mode,
            "paused": clock.paused,
            "owned": true,
            "dir": absolute(&dir),
            "protocol_version": discovery.get("protocol_version").cloned().unwrap_or(Value::Null),
        });
        // The endpoint index is ~2 KB of text that says the same thing on every
        // launch, and a client launching three roles paid for it three times.
        // The version is the part a caller acts on; the index stays one
        // argument away (and `connect_game`, where the runtime is a stranger,
        // still returns it unconditionally).
        if args.discovery.unwrap_or(false) {
            response["discovery"] = discovery;
        }
        ok_text(response.to_string())
    }

    /// Launch a whole MULTIPLAYER session at once, with THIS PROCESS as the
    /// network. Every role starts on the embedder transport, so no socket is
    /// ever opened: each runtime's `Sub.listen` / `Sub.connect` / `Effect.send`
    /// traffic is drained by this server, routed by authority (a client url's
    /// `host:port` matching a server's bind), and delivered back — and every
    /// routed packet is readable as data through `wire_log`.
    ///
    /// Roles come from the project's `functor.json` `entries`. `roles` is the
    /// launch order AND the order to hand `step_all`; repeats give a group two
    /// clients. Returns the group id and one session per role, labelled the way
    /// the wire log names them.
    ///
    /// Routing runs on this server's own loop: continuously in the background
    /// (~8 ms) while the group runs live, and — the part that matters for
    /// evaluation — at every session boundary INSIDE a `step_all` round, with
    /// the background pump held off for the whole round. So a packet a client
    /// sends in round N reaches the authority before the authority steps.
    ///
    /// Delivery in v1 is IMMEDIATE and in order (a perfect, reliable link):
    /// the router never drops or reorders, and a failed delivery is re-queued
    /// at the front and retried. Latency, jitter, and step-time scheduling
    /// arrive with barrier stepping.
    #[tool]
    async fn launch_session_group(
        &self,
        Parameters(args): Parameters<LaunchGroupArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let mode = args.mode.as_deref().unwrap_or("headless");
        let mode_flag = match mode {
            "hidden" => "--hidden",
            "headless" => "--headless",
            other => {
                return tool_error(format!(
                    "unknown mode {other:?}: expected \"headless\" (default; no GL) or \
\"hidden\" (an invisible window, so capture_frame works)"
                ))
            }
        };
        let clock = resolve!(launch_clock(args.paused, args.tts));
        let dir = std::path::PathBuf::from(&args.dir);
        let manifest_text = resolve!(std::fs::read_to_string(dir.join("functor.json")).map_err(
            |error| format!("cannot read {}/functor.json: {error}", absolute(&dir))
        ));
        let declared = resolve!(declared_entries(&manifest_text));
        let roles = resolve!(group_roles(args.roles.as_deref(), &declared));
        let labels = group_labels(&roles);

        let group_id = {
            let mut registry = self.sessions.lock().expect("mcp registry poisoned");
            registry.next_group += 1;
            format!("g{}", registry.next_group)
        };

        let mut members: Vec<GroupMember> = Vec::with_capacity(roles.len());
        for (role, label) in roles.iter().zip(&labels) {
            match self
                .spawn_runtime(
                    &dir,
                    Some(role),
                    mode_flag,
                    clock,
                    None,
                    Some(manifest_text.clone()),
                    true,
                )
                .await
            {
                Ok(spawned) => members.push(GroupMember {
                    session: spawned.session,
                    label: label.clone(),
                    role: role.clone(),
                    url: spawned.url,
                }),
                Err(message) => {
                    // A half-launched group is a half-wired network: tear the
                    // launched roles down rather than leave the caller to guess
                    // which ones exist.
                    let orphaned = self.abandon_group_members(&members).await;
                    let mut error =
                        format!("launch_session_group stopped at role {role:?}: {message}");
                    if !orphaned.is_empty() {
                        error.push_str(&format!(
                            "\n\nWARNING: could not confirm termination of {} — those runtimes \
may still be running, and this server no longer tracks them.",
                            orphaned.join(", ")
                        ));
                    }
                    return tool_error(error);
                }
            }
        }

        let mut net = NetCoordinator::new();
        for member in &members {
            net.add_session(&member.label);
        }
        let group = Arc::new(tokio::sync::Mutex::new(Group {
            members: members.clone(),
            net,
            unreachable: BTreeSet::new(),
        }));
        {
            let mut registry = self.sessions.lock().expect("mcp registry poisoned");
            for member in &members {
                registry
                    .session_groups
                    .insert(member.session.clone(), group_id.clone());
            }
            registry.groups.insert(group_id.clone(), group.clone());
        }
        self.spawn_pump(group_id.clone(), group);

        ok_text(
            serde_json::json!({
                "group": group_id,
                "dir": absolute(&dir),
                "mode": mode,
                "paused": clock.paused,
                "transport": "embedder (this process is the network; no sockets)",
                "sessions": members
                    .iter()
                    .map(|member| serde_json::json!({
                        "session": member.session,
                        "label": member.label,
                        "role": member.role,
                        "url": member.url,
                    }))
                    .collect::<Vec<_>>(),
                "step_order": members.iter().map(|m| m.session.clone()).collect::<Vec<_>>(),
            })
            .to_string(),
        )
    }

    /// The WIRE, as data: every packet this process routed for a group, in
    /// order. One row per delivery — `{seq, frame, at_ms, from, to, conn, kind,
    /// size, payload_text}`.
    ///
    /// `payload_text` is the message exactly as the receiving runtime sees it,
    /// undecoded on purpose: the framing belongs to the game (`Effect.sendMsg`
    /// writes JSON), so YOU decode it — a coordinator that parsed payloads
    /// would be inventing a protocol it does not own.
    ///
    /// `frame` is `null` in v1: delivery is immediate and unscheduled, so there
    /// is no step to name it with. `seq` is the stable cursor — read the last
    /// row's `seq`, run a `step_all` round, then pass it as `since` to get
    /// exactly that round's traffic.
    #[tool]
    async fn wire_log(
        &self,
        Parameters(args): Parameters<WireLogArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let (group_id, group) = resolve!(self.group_by_id(args.group.as_deref()));
        let limit = args.limit.unwrap_or(WIRE_LOG_DEFAULT_ROWS);
        if limit == 0 || limit > WIRE_LOG_MAX_ROWS {
            return tool_error(format!(
                "limit must be between 1 and {WIRE_LOG_MAX_ROWS} (got {limit})"
            ));
        }
        let guard = group.lock().await;
        let known: Vec<String> = guard.net.labels().to_vec();
        let filter = resolve!(WireFilter::parse(
            args.link.as_deref(),
            args.direction.as_deref(),
            &known
        ));
        let matched: Vec<&crate::commands::mcp_net::Packet> = guard
            .net
            .packets()
            .filter(|packet| args.since.is_none_or(|since| packet.seq > since))
            .filter(|packet| filter.matches(packet))
            .collect();
        let total = matched.len();
        // A row cap alone is not an output bound — a game chooses how big a
        // message is, and 2000 rows of a chatty protocol is megabytes straight
        // into a model's context. So payloads also share a byte budget, spent
        // NEWEST-first (a reader asking for a window wants its tail); an
        // elided row keeps every other field and says so.
        let mut payload_budget = MAX_WIRE_PAYLOAD_BYTES;
        let mut elided = 0usize;
        let mut rows: Vec<Value> = matched
            .into_iter()
            .skip(total.saturating_sub(limit))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|packet| {
                let payload = match &packet.payload_text {
                    Some(text) if text.len() <= payload_budget => {
                        payload_budget -= text.len();
                        Value::String(text.clone())
                    }
                    Some(_) => {
                        elided += 1;
                        Value::Null
                    }
                    None => Value::Null,
                };
                serde_json::json!({
                    "seq": packet.seq,
                    // Always null in v1 — delivery is immediate and
                    // unscheduled, so there is no step to name it with.
                    "frame": packet.frame,
                    "at_ms": (packet.at_ms * 1000.0).round() / 1000.0,
                    "from": packet.from,
                    "to": packet.to,
                    "conn": packet.conn,
                    "kind": packet.kind,
                    "size": packet.size,
                    "payload_text": payload,
                    "payload_elided": packet.payload_text.is_some() && payload.is_null(),
                })
            })
            .collect();
        rows.reverse();
        ok_text(
            serde_json::json!({
                "group": group_id,
                "sessions": known,
                "routed": guard.net.routed(),
                "oldest_seq": guard.net.oldest_seq(),
                "matched": total,
                "returned": rows.len(),
                // How many returned rows dropped their payload to stay inside
                // the byte budget — narrow the window or the `link` to see them.
                "payloads_elided": elided,
                "connections": guard.net.connection_counts(),
                "rows": rows,
            })
            .to_string(),
        )
    }

    /// Attach to a debug server this process does NOT own — a runtime someone
    /// else started, or an adb-forwarded Quest on `http://127.0.0.1:8123`.
    /// `stop_game` on such a session only forgets it; the runtime keeps running.
    #[tool]
    async fn connect_game(
        &self,
        Parameters(args): Parameters<ConnectArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let url = args.url.trim_end_matches('/').to_string();
        let (id, discovery) = resolve!(self.attach(&url, context.ct.cancelled()).await);
        ok_text(
            serde_json::json!({
                "session": id,
                "url": url,
                "owned": false,
                "discovery": discovery,
            })
            .to_string(),
        )
    }

    /// List the known sessions: id, url, whether this server owns the process,
    /// whether it currently answers `GET /state`, and whether an ambiguous
    /// abort cleanup quarantined its exact URL from further mutations. The
    /// result also lists quarantined URL tombstones with no remaining id.
    #[tool]
    async fn list_sessions(&self) -> Result<CallToolResult, ErrorData> {
        let (known, quarantined_urls): (Vec<(String, String, bool, bool)>, Vec<String>) = {
            let guard = self.sessions.lock().expect("mcp registry poisoned");
            let known = guard
                .sessions
                .iter()
                .map(|(id, session)| {
                    (
                        id.clone(),
                        session.url.clone(),
                        session.owned,
                        session.quarantined.load(Ordering::Acquire),
                    )
                })
                .collect();
            let quarantined_urls = guard
                .url_quarantines
                .iter()
                .filter(|(_, quarantined)| quarantined.load(Ordering::Acquire))
                .map(|(url, _)| url.clone())
                .collect();
            (known, quarantined_urls)
        };
        let mut sessions = Vec::with_capacity(known.len());
        for (id, url, owned, quarantined) in known {
            // Stopped or exited since the snapshot, its port may be another game's.
            let current = {
                let mut registry = self.sessions.lock().expect("mcp registry poisoned");
                registry.read_url(&id).and_then(|endpoint| {
                    registry.refuse_exited(&endpoint)?;
                    Ok(endpoint)
                })
            };
            let alive = if let Ok(endpoint) = current {
                self.runtime_http(&endpoint)
                    .get(format!("{endpoint}/state"))
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                    .map(|response| response.status().is_success())
                    .unwrap_or(false)
            } else {
                false
            };
            sessions.push(serde_json::json!({
                "session": id, "url": url, "owned": owned, "alive": alive,
                "quarantined": quarantined,
            }));
        }
        ok_text(
            serde_json::json!({
                "sessions": sessions,
                "quarantined_urls": quarantined_urls,
            })
            .to_string(),
        )
    }

    /// Stop a session. An attached id is detached independently. Stopping a
    /// launched owner closes/removes all exact-URL aliases and pending
    /// connects, and keeps closing tombstones visible until its child exits.
    #[tool]
    async fn stop_game(
        &self,
        Parameters(args): Parameters<SessionArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        if context.ct.is_cancelled() {
            return tool_error(format!(
                "request for session {:?} was cancelled before stop began",
                args.session
            ));
        }
        let (target, owned) = resolve!(self
            .sessions
            .lock()
            .expect("mcp registry poisoned")
            .begin_stop(&args.session));
        resolve!(self.finish_stop(&args.session, target, owned).await);
        ok_text(format!(
            "stopped session {} ({})",
            args.session,
            if owned {
                "killed the launched runtime"
            } else {
                "detached; the runtime is still running"
            }
        ))
    }

    /// Explicit stops and partial group launches share alias and tombstone cleanup.
    async fn finish_stop(&self, session_id: &str, target: SessionTarget, owned: bool) -> Result<(), String> {
        // De-route BEFORE taking the session gate, for two reasons. It removes
        // a lock-order inversion: `step_all` takes a group lock and THEN the
        // per-session gates, so a stop holding a gate while waiting for the
        // group lock could hang both for the life of the process (neither
        // tokio mutex has a timeout). And it runs on every exit from here,
        // including the unconfirmed-termination error return below — otherwise
        // a group could outlive its last member and its pump would poll a dead
        // runtime forever. `begin_stop` has already marked the session closing,
        // so nothing new can start on it either way.
        self.forget_group_member(session_id).await;
        // Stop is a lifecycle boundary: after `closing` is visible it must
        // drain the current operation and finish cleanup even if its own MCP
        // request is subsequently cancelled.
        let _operation = target.operation_gate.clone().lock_owned().await;
        let mut child = self
            .sessions
            .lock()
            .expect("mcp registry poisoned")
            .take_child(session_id)?;
        let child_shutdown = match child.as_mut() {
            Some(child) => {
                terminate_child(child, "owned runtime child", RUNTIME_CHILD_SHUTDOWN_TIMEOUT).await
            }
            None if owned => {
                Err("owned runtime child was absent, so termination could not be confirmed".into())
            }
            None => Ok(()),
        };
        drop(child);
        if child_shutdown.is_err() {
            // Killing the owned process was not proven. Preserve the URL
            // tombstone after removing its unusable closing session records.
            target.quarantined.store(true, Ordering::Release);
        }
        if owned {
            // The owner and every exact-URL alias remain closing tombstones
            // until child cleanup finishes. Only now can the group disappear.
            let removed = {
                let mut registry = self.sessions.lock().expect("mcp registry poisoned");
                let removed = registry.remove_url(&target.url);
                if child_shutdown.is_ok() {
                    // Confirmed termination proves no ambiguous state survives
                    // at this lifecycle; a later process may safely reuse the URL.
                    registry.clear_owned_url_tombstone(&target.url);
                }
                removed
            };
            drop(removed);
        } else {
            let session = self
                .sessions
                .lock()
                .expect("mcp registry poisoned")
                .remove(session_id)?;
            drop(session);
        }
        if let Err(error) = child_shutdown {
            return Err(format!(
                "stopped session {} but could not confirm owned runtime termination: {error}. \
The closing session records were removed, but the exact URL {} remains quarantined. Restart this \
MCP server before reconnecting or reusing that runtime URL.",
                session_id, target.url
            ));
        }
        Ok(())
    }

    /// Runtime state JSON: `frame`, `tts`, `pending_steps`, viewports, the
    /// sampled `input`, and the game model — `model` is the structured,
    /// parseable JSON view (the thing to read); `model_debug` is the
    /// human-facing `Debug` text. `invariant` (`{frame, recorded, message,
    /// gif?}`) is the latest settled `invariant` failure and the frame it was
    /// observed in; it paused the clock unless the clock was already pinned.
    /// `gif` is the path of a GIF of the steps up to it, once written.
    #[tool]
    async fn get_state(
        &self,
        Parameters(args): Parameters<SessionArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_get(&args.session, "/state").await
    }

    /// Per-frame stage timings (µs: update, tick, physics and its
    /// reconcile/step, draw, sim, sim_wait, assets, render, present, frame) and
    /// counters (steps, GPU uploads, culls, physics bodies created/removed and
    /// world size), newest last, plus p50/p99/max per stage. `GET /frames`.
    #[tool]
    async fn get_frames(
        &self,
        Parameters(args): Parameters<FramesArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let path = match args.last {
            Some(last) => format!("/frames?last={last}"),
            None => "/frames".to_string(),
        };
        self.proxy_get(&args.session, &path).await
    }

    /// Frames over the spike threshold (1.5 display periods), each with the
    /// stage that dominated and up to 4 frames either side. `GET /spikes`.
    #[tool]
    async fn get_spikes(
        &self,
        Parameters(args): Parameters<SessionArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_get(&args.session, "/spikes").await
    }

    /// Time per `.fun` function over the next frames: `{frames, functions:
    /// [{name, kind, at, calls, self_us, total_us}]}`, means per frame, the most
    /// time in the function alone first. The game must be running, not paused.
    /// Which stage is slow is `get_frames`; which function is this.
    /// `POST /profile`.
    #[tool]
    async fn profile_functions(
        &self,
        Parameters(args): Parameters<ProfileArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let frames = args.frames.unwrap_or(functor_runtime_common::function_profile::DEFAULT_FRAMES);
        let url = resolve!(self.read_url(&args.session).await);
        let body = serde_json::json!({ "frames": frames }).to_string();
        ok_text(resolve!(self.post(&url, "/profile", body).await))
    }

    /// The current frame as data: the camera, the scene graph, and the lights
    /// the game's `draw` produced. Works headlessly (it never renders). A whole
    /// scene can be megabytes: `summary` answers `{counts, nodes: {total,
    /// truncated, items: [{path, kind, name?, position, instances?}]}, …}`.
    #[tool]
    async fn get_scene(
        &self,
        Parameters(args): Parameters<SceneArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        match args.options.path(args.summary) {
            Some(path) => self.proxy_get(&args.session, &path).await,
            None => self.proxy_get(&args.session, "/scene").await,
        }
    }

    /// The physics world by the game's own tags: `{bodies: {total, truncated,
    /// items: [{tag, kind, sensor, position, rotation, velocity, sleeping,
    /// grounded?}]}, contacts: {…, items: [{a, b, sensor}]}, unsupported}`,
    /// where `contacts` are the pairs touching now of which at least one is
    /// `dynamic`: a `character` has `grounded` instead. Works headlessly.
    #[tool]
    async fn get_physics(
        &self,
        Parameters(args): Parameters<PhysicsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_get(&args.session, &args.options.path()).await
    }

    /// The controls the game shows, in its `ui` and its `webview`: `{controls:
    /// {total, truncated, items: [{event, slot, kind, label?, enabled, text?,
    /// slider?}]}}`. Works headlessly. To use one, pass its `event` as `type`,
    /// and its `slot`, to `send_input`.
    #[tool]
    async fn get_ui(
        &self,
        Parameters(args): Parameters<UiArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_get(&args.session, &args.options.path()).await
    }

    /// The paused inspector trace: the last real frame's entry-point
    /// invocations with the value at every binder and variable read. Pause the
    /// session first — while it is playing this reports `{"paused": false}`.
    /// `summary` answers `{paused, frame, tts, invocations: {total, truncated,
    /// items: [{entry, index, count, provenance, result_preview}]}}`.
    #[tool]
    async fn get_trace(
        &self,
        Parameters(args): Parameters<TraceArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        match args.options.path(args.summary) {
            Some(path) => self.proxy_get(&args.session, &path).await,
            None => self.proxy_get(&args.session, "/trace").await,
        }
    }

    /// Render the next frame and return it as a PNG image. Requires a GL
    /// context: a session launched in `headless` mode has no pixels and this
    /// fails — relaunch it in `hidden` mode. Raw capture responses are capped
    /// at 8 MiB. The text beside the image is `{frame, label?}`: the game
    /// frame it shows, as `get_state` numbers `frame`.
    #[tool]
    async fn capture_frame(
        &self,
        Parameters(args): Parameters<CaptureArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let label = resolve!(args.label.as_deref().map(capture_label).transpose());
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        let picture = resolve!(self.capture_png(&target.url, args.frame).await);
        let mut content = vec![
            ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(&picture.png),
                "image/png",
            ),
            ContentBlock::text(picture_metadata(picture.frame, label.as_deref()).to_string()),
        ];
        if let Some(error) = picture.step_error {
            content.push(ContentBlock::text(format!(
                "The game is failing, so this picture may be stale: {error}"
            )));
        }
        Ok(CallToolResult::success(content))
    }

    /// Show how the game's `invariant` failed. A desktop game writes its own
    /// GIF: use `/state.invariant.gif` when it is there, and this for a
    /// runtime without one or to include `ui` and `webview` overlays. Writes a
    /// looping GIF of the last 120 recorded steps (two seconds at 60 Hz) up to
    /// the failure, held and outlined in red, and a full-size PNG of the
    /// failing frame.
    /// Returns `{gif, png, frame, message}` with absolute paths, and the PNG;
    /// also `step_error` if the game was failing in a frame shown, whose
    /// picture may then be stale.
    /// Only recorded frames are redrawn (with the current code); nothing is
    /// simulated or branched. The session is left paused on the frame it
    /// showed before, without any input sent since that frame. Needs pixels:
    /// `hidden` mode, not `headless`.
    #[tool]
    async fn capture_failure(
        &self,
        Parameters(args): Parameters<CaptureFailureArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        let failure = resolve!(self.record_failure(&target).await);
        let dir = args
            .dir
            .map(PathBuf::from)
            .unwrap_or_else(|| failure_gif::default_dir(&args.session));
        let name = format!("invariant-{}", failure.frame);
        let gif = resolve!(failure_gif::save(&dir, &name, &failure.gif, &failure.png));
        let png = absolute(&gif.with_extension("png"));
        let gif = absolute(&gif);
        let mut result = serde_json::json!({
            "gif": gif,
            "png": png,
            "frame": failure.frame,
            "message": failure.message,
        });
        if let Some(error) = failure.step_error {
            result["step_error"] = error.into();
        }
        Ok(CallToolResult::success(vec![
            ContentBlock::text(result.to_string()),
            ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(&failure.png),
                "image/png",
            ),
        ]))
    }

    /// Inject one input event. `command` is the `POST /input` body verbatim,
    /// tagged by `type`: `{"type":"key","key":"w","down":true}`,
    /// `{"type":"mouse_move","x":10,"y":20}`, `{"type":"mouse_wheel","delta":1}`,
    /// `{"type":"mouse_button","button":"left","down":true}`,
    /// `{"type":"ui_event","slot":0,"kind":"Clicked"}` (also
    /// `{"SliderChanged":0.5}` / `{"TextChanged":"hi"}`),
    /// `{"type":"xr", "head":…, "left":…, "right":…}`, `{"type":"xr_clear"}`,
    /// `{"type":"gamepad", "left_stick":[0,1], "south":true}`,
    /// `{"type":"gamepad_clear"}`,
    /// `{"type":"touch", "phase":"begin", "id":0, "x":10, "y":20}` (phases
    /// `begin`/`move`/`end`/`cancel`).
    /// The list mirrors `POST /input` and is not exhaustive; an unrecognized
    /// shape comes back as the runtime's own 400, which names the problem.
    /// Keys, held buttons, XR and gamepad samples, and begun touch contacts
    /// are LEVEL state: they stay in force across steps until released, which
    /// is how a paused session is scripted.
    #[tool]
    async fn send_input(
        &self,
        Parameters(args): Parameters<InputArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_mutating_post(&args.session, "/input", args.command.to_string(), &context)
            .await
    }

    /// Which Node.js `run_game_code_unsafe` will run submitted code with:
    /// `{command, path, version}`, or an error saying what is wrong with it
    /// and how to fix it (missing, older than 20, not starting). `command` is
    /// `FUNCTOR_NODE`, else `node` from PATH; `path` is the executable it
    /// resolved to when first checked. Needs no session, so check it before
    /// launching a game.
    #[tool]
    async fn node_runtime(&self) -> Result<CallToolResult, ErrorData> {
        let node = resolve!(self.resolved_node().await);
        ok_text(serde_json::to_string(&node).expect("strings serialize"))
    }

    /// Run one Playwright-style JavaScript function in a Node child process,
    /// invoked as `await program(game)`. The injected `game` object mirrors the
    /// TypeScript SDK method surface, within this runner's documented bounds:
    /// state/scene/trace/capture, pause/step/stepFrames/resume, input helpers,
    /// reload/rewind, `waitForState`, and deterministic `stepUntil`. Calls
    /// route back through this MCP parent, so the existing exact-URL operation
    /// gate, runtime checks, cancellation, output caps, and cleanup remain
    /// authoritative. The result includes the JSON return value plus a bounded
    /// observability trace of SDK RPC received from trusted code; captures are
    /// returned as MCP image blocks.
    ///
    /// UNSAFE means exactly what it says: submitted code is arbitrary local
    /// Node.js and is RCE-equivalent. The child-process boundary contains a
    /// Node crash and lets the parent kill that direct child on timeout; it is
    /// NOT a security sandbox or a process-tree sandbox. Use only with code you
    /// trust as much as the MCP client itself. Node.js 20+ must be installed
    /// (`FUNCTOR_NODE` may name a non-default executable); `node_runtime`
    /// reports which one will run.
    #[tool]
    async fn run_game_code_unsafe(
        &self,
        Parameters(args): Parameters<RunGameCodeUnsafeArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        if args.code.len() > MAX_NODE_CODE_BYTES {
            return code_tool_error(output_limit_error(
                "submitted Node.js source",
                args.code.len(),
                MAX_NODE_CODE_BYTES,
            ));
        }
        if args.code.trim().is_empty() {
            return code_tool_error(
                "code must be a JavaScript function, for example: async (game) => { return await game.state(); }",
            );
        }
        let timeout_ms = args
            .timeout_ms
            .unwrap_or(OPERATION_TOTAL_TIMEOUT.as_millis() as u64);
        let timeout = match timeout_ms {
            1..=120_000 => Duration::from_millis(timeout_ms),
            other => {
                return code_tool_error(format!(
                    "timeout_ms must be between 1 and 120000, got {other}"
                ))
            }
        };
        let target = match self.target(&args.session).await {
            Ok(target) => target,
            Err(message) => return code_tool_error(message),
        };
        // Before the gate, so a slow Node doesn't hold up the session's others.
        let started = Instant::now();
        let node = await_code_phase(
            &target,
            &context,
            started + timeout,
            timeout,
            "the Node check",
            self.resolved_node(),
        );
        let node = match node.await {
            Ok(node) => node,
            Err(message) => return code_tool_error(message),
        };
        let spent = started.elapsed();
        let _operation = match self.acquire_operation(&target, &context).await {
            Ok(operation) => operation,
            Err(message) => return code_tool_error(message),
        };

        match self
            .execute_node_code(
                &target,
                &node.command,
                &args.code,
                timeout,
                spent,
                args.include_final_state.unwrap_or(true),
                &context,
            )
            .await
        {
            Ok(output) => match node_code_call_result(output) {
                Ok(result) => Ok(result),
                Err(message) => code_tool_error(message),
            },
            Err(message) => code_tool_error(message),
        }
    }

    /// Pause: pin the clock to a constant time, so nothing advances until
    /// `step` or `resume`. Window keyboard/mouse input is ignored while pinned,
    /// but injected `send_input` still applies — this is how a driver gets
    /// deterministic control. Defaults to pinning at the current `tts`.
    #[tool]
    async fn pause(
        &self,
        Parameters(args): Parameters<PauseArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        ok_text(resolve!(self.pin(&target.url, args.tts).await))
    }

    /// Run exactly `frames` simulation steps of `dts` seconds each, WAIT for
    /// them to land (polling until `pending_steps` is 0), then return the fresh
    /// `/state`. Step one frame at a time when the game must see input or I/O
    /// between steps — a batch runs up to 8 ticks per rendered frame, so it has
    /// proportionally fewer input/network/render points. `frames` must be
    /// between 1 and 10,000 and the acquired operation has a 120-second
    /// wall-clock deadline. Timeout/stop abort cancels any unlanded queue before
    /// releasing the session gate.
    #[tool]
    async fn step(
        &self,
        Parameters(args): Parameters<StepArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (dts, frames) = resolve!(step_args("step", args.dts, args.frames));
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        let operation_deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;
        let state = resolve!(self.advance(&target, dts, frames, operation_deadline).await);
        ok_text(state.to_string())
    }

    /// Step several sessions ONE ROUND, strictly sequentially, in the order
    /// given — the multiplayer lockstep primitive. Each session's steps fully
    /// land (`pending_steps` back to 0) before the next session starts; a
    /// session's already-received network events are drained (`pending_net`
    /// back to 0) before IT steps; and the result carries every session's
    /// post-step state summary, in the order given.
    ///
    /// The order is the contract: **step producer → authority → observer**.
    /// A client's input has to reach the authority before the authority steps,
    /// and the authority's broadcast has to exist before an observer steps, or
    /// each round lands work an arbitrary number of rounds late. Stepping the
    /// same group CONCURRENTLY is not reproducible: whether a packet arrives
    /// before or after its receiver's step is then a race, so two identical
    /// runs disagree. Pause every session first — this steps the clock, it
    /// does not pin it.
    ///
    /// What it does NOT promise: a packet still ON THE WIRE is invisible to
    /// every process, so this orders the stepping and drains what has already
    /// arrived — it is not a transport barrier. A game whose correctness
    /// depends on delivery within one round needs its own convergence check
    /// (poll `get_state` for the game-level fact) between rounds.
    ///
    /// Sessions are resolved and checked for duplicates — by runtime URL, so
    /// two ids aliasing one game are refused — before anything steps, so a
    /// typo cannot leave the group half-advanced. A failure partway through
    /// still means the earlier sessions advanced: like the SDK's `stepAll`,
    /// there is no rollback, so treat it as terminal for the run. The whole
    /// call shares ONE 120-second wall-clock deadline.
    #[tool]
    async fn step_all(
        &self,
        Parameters(args): Parameters<StepAllArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (dts, frames) = resolve!(step_args("step_all", args.dts, args.frames));
        if args.sessions.is_empty() {
            return tool_error(
                "step_all needs at least one session id, in the order they must step \
(producer → authority → observer)",
            );
        }
        // Resolve everything up front: a group half-stepped because the third
        // id was a typo is a desynced simulation with no way back. Duplicates
        // are rejected by URL rather than by id, because two ids can alias one
        // runtime — and stepping that game twice is exactly what this prevents.
        let mut targets: Vec<(String, SessionTarget)> = Vec::with_capacity(args.sessions.len());
        for session in &args.sessions {
            let target = resolve!(self.target(session).await);
            if let Some((other, _)) = targets.iter().find(|(_, seen)| seen.url == target.url) {
                return tool_error(format!(
                    "step_all lists {other:?} and {session:?}, which are the same runtime ({}) — \
a session that must step twice per round is two rounds, not one list",
                    target.url
                ));
            }
            targets.push((session.clone(), target));
        }

        // Coordinated groups among the listed sessions: their locks are held
        // for the WHOLE round, which suspends the background routing pump.
        // Routing then happens only where this loop puts it — at each session
        // boundary — so a packet lands before its receiver's step rather than
        // wherever an 8 ms timer fired. Locked in group-id order, and no other
        // path ever holds two, so this cannot deadlock.
        let mut coordinated: BTreeMap<String, Arc<tokio::sync::Mutex<Group>>> = BTreeMap::new();
        for (session, _) in &targets {
            if let Some((id, group)) = self.group_of(session) {
                coordinated.insert(id, group);
            }
        }
        // ONE deadline for the call, not one per session: N sessions must not
        // multiply how long a single tool call can block. Started BEFORE the
        // group locks, since waiting for a concurrent round to finish is time
        // this call spends like any other.
        let operation_deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;
        let mut groups: Vec<tokio::sync::OwnedMutexGuard<Group>> = Vec::new();
        for group in coordinated.into_values() {
            groups.push(group.lock_owned().await);
        }
        let mut stepped: Vec<Value> = Vec::with_capacity(targets.len());
        for (session, target) in targets {
            let desync = |message: String| {
                if stepped.is_empty() {
                    format!("step_all stopped at session {session:?}: {message}")
                } else {
                    format!(
                        "step_all stopped at session {session:?}: {message}\n\nSessions before it \
in the list have already advanced; the group is no longer in lockstep."
                    )
                }
            };
            // One gate at a time, in order: holding all of them would deadlock
            // against any other caller holding one of ours.
            let _operation = match self.acquire_operation(&target, &context).await {
                Ok(operation) => operation,
                Err(message) => return tool_error(desync(message)),
            };
            // Route first: whatever the previous session in this round emitted
            // becomes this one's inbound BEFORE it steps. `POST /net/deliver`
            // folds each event through `update` before answering, so by the
            // time this returns the model has already absorbed the round's
            // traffic.
            for group in groups.iter_mut() {
                self.pump_locked(group).await;
            }
            // Drain what this session has ALREADY received before it steps, so
            // the round folds it in rather than carrying it to the next one.
            if let Err(message) = self.settle_net(&target, operation_deadline).await {
                return tool_error(desync(message));
            }
            let state = match self.advance(&target, dts, frames, operation_deadline).await {
                Ok(state) => state,
                Err(message) => return tool_error(desync(message)),
            };
            let mut summary = summarize_state(&state);
            summary["session"] = Value::String(session);
            stepped.push(summary);
        }
        // One final round so the LAST session's emissions are routed before the
        // call returns: a `wire_log` taken straight afterwards then shows the
        // whole round rather than all-but-the-tail.
        for group in groups.iter_mut() {
            self.pump_locked(group).await;
        }
        ok_text(
            serde_json::json!({ "dts": dts, "frames": frames, "sessions": stepped }).to_string(),
        )
    }

    /// Un-pin the clock: the game follows wall-clock time again, and window
    /// input reaches it once more.
    #[tool]
    async fn resume(
        &self,
        Parameters(args): Parameters<SessionArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_mutating_post(
            &args.session,
            "/time",
            serde_json::json!({ "type": "resume" }).to_string(),
            &context,
        )
        .await
    }

    /// Restore the model and physics world to a recorded rendered frame, and
    /// return the resulting `/state`. Rewind requires a pinned clock, so this
    /// pins at the current time first. Frames outside the recorded window are
    /// an error.
    #[tool]
    async fn rewind(
        &self,
        Parameters(args): Parameters<RewindArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        let tts = resolve!(tts_of(&resolve!(self.state(&target.url).await)));
        // The clock must be pinned before a rewind or the next wall-clock frame
        // would immediately overwrite the restored model. `/state` does not
        // report whether it already is, so this re-pins at the CURRENT time —
        // a no-op for an already-paused session.
        resolve!(
            self.post(
                &target.url,
                "/time",
                pinning(serde_json::json!({ "type": "set", "tts": tts })),
            )
            .await
        );
        resolve!(
            self.post(
                &target.url,
                "/rewind",
                serde_json::json!({ "frame": args.frame }).to_string(),
            )
            .await
        );
        ok_text(resolve!(self.state(&target.url).await).to_string())
    }

    /// Start the game over from its `init`, keeping the code: for a model a
    /// reload left in a shape its code no longer reads. Physics, effects and
    /// history start fresh; a paused clock stays paused.
    #[tool]
    async fn reset(
        &self,
        Parameters(args): Parameters<SessionArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_mutating_post(&args.session, "/reset", String::new(), &context)
            .await
    }

    /// Hot-reload the entry module from new source, preserving the live model.
    /// A source error is returned verbatim (the runtime keeps running the old
    /// program). Use `reload_project` when sibling modules changed too.
    #[tool]
    async fn reload_source(
        &self,
        Parameters(args): Parameters<ReloadSourceArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        self.proxy_mutating_post(&args.session, "/reload-source", args.source, &context)
            .await
    }

    /// Scaffold a new project on disk — the same files `functor init` writes.
    /// `template` is a name `functor init --list` prints: starters such as
    /// `"3d"` (default), `"blank"`, `"2d"`, `"fps"`, `"vr"` and
    /// `"multiplayer"` (launch its authority with `launch_game`'s
    /// `entry: "server"`), or a complete example game. An unknown name's error
    /// lists them all. Existing files are never overwritten. The directory it
    /// returns is ready to pass straight to `launch_game`'s `dir`.
    #[tool]
    async fn init_game(
        &self,
        Parameters(args): Parameters<InitGameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let name = args
            .template
            .as_deref()
            .unwrap_or(crate::commands::init::DEFAULT);
        let Some(template) = crate::commands::init::find(name) else {
            return tool_error(format!(
                "unknown template {name:?}: expected one of {}",
                crate::commands::init::names().join(", ")
            ));
        };
        let dir = std::path::PathBuf::from(&args.dir);
        // The scaffolder's own refusal to overwrite is the contract here: a
        // half-written project is worse than a failed call.
        resolve!(crate::commands::init::execute(&dir, template)
            .map_err(|error| format!("could not initialize a project: {error}")));
        ok_text(
            serde_json::json!({
                "dir": absolute(&dir),
                "template": name,
                "files": template.file_names(),
            })
            .to_string(),
        )
    }

    /// Write a session's CURRENT project source to a directory — how a game
    /// authored over the wire gets a durable home. The sources come from the
    /// RUNTIME (`GET /project`), so they are what it is actually running,
    /// including every `reload_source`/`reload_project` edit that never
    /// touched a file. The `functor.json` the session BOOTED with is written
    /// alongside them, so a multi-entry (multiplayer) project keeps its roles;
    /// a directory's own manifest is never rewritten, and an ATTACHED session,
    /// whose manifest is not knowable over the wire, gets a synthesized
    /// single-entry one. A directory that already holds a project is REFUSED
    /// unless `overwrite` is true.
    #[tool]
    async fn save_project(
        &self,
        Parameters(args): Parameters<SaveProjectArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = resolve!(self.target(&args.session).await);
        let _operation = resolve!(self.acquire_operation(&target, &context).await);
        let body = match self.get(&target.url, "/project").await {
            Ok(body) => body,
            // A 404 is specifically "this runtime predates the route"; a 501
            // is a producer that has no sources at all, which rebuilding
            // would not change.
            Err(message) if message.contains("→ 404") => {
                return tool_error(format!(
                    "{message}\n\nsave_project asks the runtime for its sources (an edited \
session's source may exist nowhere else), and GET /project needs debug protocol v5 — \
rebuild that runtime from this version of Functor."
                ))
            }
            Err(message) => return tool_error(message),
        };
        let files: Vec<(String, String)> = resolve!(serde_json::from_str(&body)
            .map_err(|error| format!("GET /project did not return [path, source] pairs: {error}")));
        let manifest = self
            .sessions
            .lock()
            .expect("mcp registry poisoned")
            .manifest(&args.session);
        let dir = std::path::PathBuf::from(&args.dir);
        let written = resolve!(save_project_to(
            &dir,
            &files,
            manifest.as_deref(),
            args.overwrite.unwrap_or(false)
        ));
        ok_text(
            serde_json::json!({
                "dir": absolute(&dir),
                "files": written,
            })
            .to_string(),
        )
    }

    /// Hot-reload every sibling module at once from `[path, source]` pairs,
    /// entry first, preserving the live model. A load error is returned
    /// verbatim and the old program keeps running.
    #[tool]
    async fn reload_project(
        &self,
        Parameters(args): Parameters<ReloadProjectArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let files: Vec<Vec<String>> = args
            .files
            .into_iter()
            .map(|(path, source)| vec![path, source])
            .collect();
        self.proxy_mutating_post(
            &args.session,
            "/reload-project",
            serde_json::to_string(&files).expect("string pairs serialize"),
            &context,
        )
        .await
    }
}

impl FunctorMcp {
    /// This server's tools, which `list_tools` and `call_tool` both go
    /// through: a removed one is unlisted and a call to it is refused.
    fn router(&self) -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        if self.no_unsafe_code {
            router.remove_route("run_game_code_unsafe");
            router.remove_route("node_runtime");
        }
        if !self.http_mode {
            router.remove_route("app_context");
        }
        if self.review.is_some() {
            router
                .map
                .retain(|name, _| REVIEW_TOOLS.contains(&name.as_ref()));
            router.merge(Self::review_tool_router());
        } else if self.app.is_some() {
            router.merge(Self::app_tool_router());
        }
        // Over HTTP the client is an embedding app's agent: the tools nearly
        // every run calls are marked to load up front, as Claude Code
        // otherwise defers each behind a tool-search turn. Others ignore it.
        if self.http_mode {
            for name in ALWAYS_LOADED {
                if let Some(route) = router.map.get_mut(name) {
                    let mut meta = rmcp::model::Meta::new();
                    meta.0.insert("anthropic/alwaysLoad".into(), true.into());
                    route.attr.meta = Some(meta);
                }
            }
        }
        router
    }

    /// The Node executable for submitted code. Callers share one probe and a
    /// usable answer is kept; a call after a failure probes again. Its own
    /// task: a caller that gives up must not cancel it for the others.
    async fn resolved_node(&self) -> Result<NodeRuntime, String> {
        let probe = {
            let mut latest = self.node.lock().expect("mcp node probe poisoned");
            if matches!(latest.get(), Some(Err(_))) {
                *latest = NodeProbe::default();
            }
            latest.clone()
        };
        tokio::spawn(async move {
            let run = || probe_node(node_executable(), NODE_PROBE_TIMEOUT);
            probe.get_or_init(run).await.clone()
        })
        .await
        .map_err(|error| format!("the Node check failed: {error}"))?
    }

    /// The prelude API reference, generated once per process.
    fn api_docs(&self) -> Result<&ApiReference, String> {
        self.docs
            .get_or_init(|| {
                functor_docgen::generate().map_err(|error| {
                    format!("could not generate the embedded API reference: {error}")
                })
            })
            .as_ref()
            .map_err(String::clone)
    }

    fn reserve_connect(&self, url: &str) -> ConnectReservation {
        let mut registry = self.sessions.lock().expect("mcp registry poisoned");
        let (operation_gate, quarantined, closing) = registry.reserve_connect(url);
        ConnectReservation {
            endpoint: registry.endpoint(url),
            registry: Arc::downgrade(&self.sessions),
            url: url.to_string(),
            operation_gate,
            quarantined,
            closing,
            active: true,
        }
    }

    /// Register `url` (normalized) as an attached session: `connect_game`'s
    /// body, also run for `--attach` at startup. Returns the id and discovery.
    async fn attach(
        &self,
        url: &str,
        cancelled: impl Future<Output = ()>,
    ) -> Result<(String, Value), String> {
        (self.sessions.lock().expect("mcp registry poisoned")).check_attach_url(url)?;
        let reservation = self.reserve_connect(url);
        let target = reservation.target();
        let _operation = acquire_target_operation(&target, cancelled).await?;
        let discovery = self.discover(&reservation.endpoint).await?;
        // Discovery may have overlapped an owned stop marking this transient
        // lifecycle closing. Recheck atomically with insertion.
        let id = reservation.finish()?;
        Ok((id, discovery))
    }

    /// Forget every attached session (see [`Registry::forget_attached`]);
    /// the URLs revoked.
    pub(super) async fn forget_attached(&self, why: &str) -> BTreeSet<String> {
        let (ids, urls) =
            (self.sessions.lock().expect("mcp registry poisoned")).forget_attached(why);
        for id in ids {
            self.forget_group_member(&id).await;
        }
        urls
    }

    /// Lets `urls` be connected to again: the switch they were revoked for
    /// was refused.
    pub(super) fn unrevoke(&self, urls: &BTreeSet<String>) {
        let mut registry = self.sessions.lock().expect("mcp registry poisoned");
        registry.revoked.retain(|url| !urls.contains(url));
    }

    /// Store the embedding app's context object for the `app_context` tool.
    pub(super) fn set_app_context(&self, context: Value) {
        *self.app_context.lock().expect("app context poisoned") = Some(context);
    }

    /// Whether `url` is not answering at all now (refused, timed out, or a
    /// device tunnel's 502–504), as opposed to answering as something else.
    async fn unavailable(&self, url: &str) -> bool {
        let probe = self.http.get(format!("{url}/")).timeout(Duration::from_secs(2));
        match probe.send().await {
            Ok(response) => (502..=504).contains(&response.status().as_u16()),
            Err(error) => error.is_connect() || error.is_timeout(),
        }
    }

    /// Registers `url` as an attached session without discovery, which
    /// [`Self::target`] runs on its first use.
    fn attach_unverified(&self, url: &str) -> Result<String, String> {
        let id = self.reserve_connect(url).finish()?;
        let mut registry = self.sessions.lock().expect("mcp registry poisoned");
        if let Some(session) = registry.sessions.get_mut(&id) {
            session.unverified = true;
        }
        Ok(id)
    }

    async fn read_url(&self, session: &str) -> Result<String, String> {
        let url = self
            .sessions
            .lock()
            .expect("mcp registry poisoned")
            .read_url(session)?;
        self.verify(session, &url).await?;
        Ok(url)
    }

    async fn target(&self, session: &str) -> Result<SessionTarget, String> {
        let target = self
            .sessions
            .lock()
            .expect("mcp registry poisoned")
            .target(session)?;
        self.verify(session, &target.url).await?;
        Ok(target)
    }

    /// Discovers a session attached unverified, once it answers; each call
    /// until then fails with why (a headset that is away says so).
    async fn verify(&self, session: &str, url: &str) -> Result<(), String> {
        let unverified = |registry: &Registry| {
            registry
                .sessions
                .get(session)
                .is_some_and(|s| s.unverified && s.endpoint == url)
        };
        if !unverified(&self.sessions.lock().expect("mcp registry poisoned")) {
            return Ok(());
        }
        self.discover(url)
            .await
            .map_err(|error| format!("session {session:?} could not be attached yet: {error}"))?;
        let mut registry = self.sessions.lock().expect("mcp registry poisoned");
        if let Some(s) = registry.sessions.get_mut(session).filter(|s| s.endpoint == url) {
            s.unverified = false;
        }
        Ok(())
    }

    /// Spawn one runtime child, wait for it to answer discovery, and register
    /// it. The shared body of `launch_game` and `launch_session_group` — the
    /// only difference between them is `embedder_net`, which decides whether
    /// the child opens real sockets or hands its traffic to this process.
    async fn spawn_runtime(
        &self,
        dir: &Path,
        entry: Option<&str>,
        mode_flag: &str,
        clock: LaunchClock,
        scratch: Option<ScratchDir>,
        manifest: Option<String>,
        embedder_net: bool,
    ) -> Result<SpawnedRuntime, String> {
        let exe = std::env::current_exe()
            .map_err(|error| format!("cannot locate the functor executable: {error}"))?;

        let launch_id = uuid::Uuid::new_v4().to_string();
        let mut command = Command::new(exe);
        command.env(LAUNCH_ID_ENV, &launch_id);
        // The HTTP bearer token is this server's secret, not its children's.
        command.env_remove(super::mcp_http::TOKEN_ENV);
        command.env_remove(super::mcp_app::APP_TOKEN_ENV);
        command
            .args(runtime_args(dir, entry, mode_flag, clock.paused, embedder_net))
            // stdout is this server's JSON-RPC channel — a child must never
            // inherit it, or its logs would corrupt the protocol stream.
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .map_err(|error| format!("failed to spawn the runtime: {error}"))?;
        let log = Arc::new(Mutex::new(Vec::new()));
        let (listening_tx, listening) = tokio::sync::oneshot::channel();
        let mut drains = Vec::new();
        if let Some(stream) = child.stdout.take() {
            drains.push(drain_into(stream, log.clone(), None));
        }
        if let Some(stream) = child.stderr.take() {
            drains.push(drain_into(stream, log.clone(), Some(listening_tx)));
        }

        let ready = async {
            let (address, discovery) = self.await_runtime(listening, &mut child, &launch_id).await?;
            let url = format!("http://{address}");
            // Pinned while still paused, before anyone else can reach the
            // session: the runtime services requests only after a frame's
            // step, so the bootstrap has run at 0 and the next step runs from
            // `tts`, however soon this lands.
            if let Some(tts) = clock.tts {
                let endpoint = launch_url(&url, &launch_id);
                while_running(&mut child, self.pin(&endpoint, Some(tts)))
                    .await
                    .map_err(|error| format!("could not pin the launch clock to tts {tts}: {error}"))?;
            }
            Ok::<_, String>((address.port(), url, discovery))
        };
        let (port, url, discovery) = match ready.await {
            Ok(ready) => ready,
            Err(message) => {
                let _ = child.start_kill();
                // The output that explains a failed launch — a bind error, a
                // typecheck diagnostic — is written just before the child exits,
                // so let the drain tasks reach EOF before reading the tail.
                let _ = tokio::time::timeout(Duration::from_millis(500), async {
                    for drain in drains {
                        let _ = drain.await;
                    }
                })
                .await;
                return Err(format!("{message}\n\nruntime output:\n{}", tail(&log)));
            }
        };

        let session = {
            let mut registry = self.sessions.lock().expect("mcp registry poisoned");
            registry.refuse_taken(&url)?;
            registry.insert(url.clone(), Some((child, launch_id)), scratch, manifest)
        };
        Ok(SpawnedRuntime {
            session,
            url,
            port,
            discovery,
        })
    }

    /// Return the roles whose termination could not be confirmed.
    async fn abandon_group_members(&self, members: &[GroupMember]) -> Vec<String> {
        let mut orphaned = Vec::new();
        for member in members {
            let stop = self.sessions.lock().expect("mcp registry poisoned").begin_stop(&member.session);
            // A missing or closing role already has a stop of its own.
            if let Ok((target, owned)) = stop {
                if self.finish_stop(&member.session, target, owned).await.is_err() {
                    orphaned.push(member.url.clone());
                }
            }
        }
        orphaned
    }

    /// Remove a session from its group's routing table, dropping the group
    /// (and so ending its pump) once it is empty.
    async fn forget_group_member(&self, session: &str) {
        let Some((group_id, group)) = self.group_of(session) else {
            return;
        };
        {
            let mut guard = group.lock().await;
            // Not `else { return }`: the registry cleanup below must run even
            // when the member is already gone, or `session_groups` keeps a
            // stale row and the group can never empty (so its pump never ends).
            if let Some(index) = guard
                .members
                .iter()
                .position(|member| member.session == session)
            {
                let label = guard.members.remove(index).label;
                guard.net.remove_session(&label);
            }
        }
        let mut registry = self.sessions.lock().expect("mcp registry poisoned");
        registry.session_groups.remove(session);
        let empty = registry
            .groups
            .get(&group_id)
            .is_some_and(|_| !registry.session_groups.values().any(|id| *id == group_id));
        if empty {
            registry.groups.remove(&group_id);
        }
    }

    /// The group a session belongs to, if any.
    fn group_of(&self, session: &str) -> Option<(String, Arc<tokio::sync::Mutex<Group>>)> {
        let registry = self.sessions.lock().expect("mcp registry poisoned");
        let id = registry.session_groups.get(session)?.clone();
        let group = registry.groups.get(&id)?.clone();
        Some((id, group))
    }

    fn group_by_id(&self, id: Option<&str>) -> Result<(String, Arc<tokio::sync::Mutex<Group>>), String> {
        let registry = self.sessions.lock().expect("mcp registry poisoned");
        match id {
            Some(id) => registry
                .groups
                .get(id)
                .cloned()
                .map(|group| (id.to_string(), group))
                .ok_or_else(|| {
                    if registry.groups.is_empty() {
                        format!(
                            "unknown group {id:?}: no groups yet — start one with \
launch_session_group"
                        )
                    } else {
                        format!(
                            "unknown group {id:?}: known groups are {}",
                            registry.groups.keys().cloned().collect::<Vec<_>>().join(", ")
                        )
                    }
                }),
            None if registry.groups.len() == 1 => {
                let (id, group) = registry.groups.iter().next().expect("one group");
                Ok((id.clone(), group.clone()))
            }
            None if registry.groups.is_empty() => Err(
                "no session group is running — launch_session_group starts one (its roles are \
wired to each other by this process, with no sockets)"
                    .to_string(),
            ),
            None => Err(format!(
                "several groups are running ({}) — name one with `group`",
                registry.groups.keys().cloned().collect::<Vec<_>>().join(", ")
            )),
        }
    }

    /// ONE routing round: take every member's queued `ConnCommand`s, route
    /// them, and hand each member what it is owed.
    ///
    /// The pump deliberately does NOT take a session's operation gate. It is
    /// the TRANSPORT — the thing a kernel does behind every other operation —
    /// so gating it would both deadlock against a `step_all` holding a gate and
    /// misrepresent what it models. `/net/outbound` and `/net/deliver` are the
    /// only endpoints it touches, and neither races the clock.
    ///
    /// A member that cannot be reached (it stopped, it is mid-reload) is
    /// skipped for the round rather than failing the group, and an undelivered
    /// batch is re-queued in order for the next one.
    async fn pump_group(&self, group: &Arc<tokio::sync::Mutex<Group>>) {
        let mut guard = group.lock().await;
        self.pump_locked(&mut guard).await;
    }

    /// [`Self::pump_group`] against a group lock the caller already holds — how
    /// `step_all` pumps at each session boundary while KEEPING the background
    /// pump out for the whole round. Holding the lock is what makes a round's
    /// deliveries fall on the boundaries the caller declared instead of
    /// wherever an 8 ms timer happened to fire.
    async fn pump_locked(&self, guard: &mut Group) {
        // A role stopped while the rest of its group launched is still a
        // member, but its port may be another game's by now.
        let members: Vec<GroupMember> = {
            let registry = self.sessions.lock().expect("mcp registry poisoned");
            (guard.members.iter())
                .filter_map(|member| Some(GroupMember {
                    url: registry.read_url(&member.session).ok()?,
                    ..member.clone()
                }))
                .collect()
        };
        for member in &members {
            let json = match self.get(&member.url, "/net/outbound").await {
                Ok(json) => json,
                // A member that cannot be drained is skipped for the round, but
                // never SILENTLY: the failure includes a 409 from a runtime
                // that is not on the embedder transport, which is the exact
                // misconfiguration `EMBEDDER_TRANSPORT_REQUIRED` exists to make
                // loud. Reported once per member until it succeeds again, so a
                // dead child does not print 125 lines a second.
                Err(error) => {
                    guard.note_unreachable(&member.label, format!("drain failed: {error}"));
                    continue;
                }
            };
            guard.note_reachable(&member.label);
            if json == "[]" {
                continue;
            }
            match serde_json::from_str::<Vec<ConnCommand>>(&json) {
                Ok(commands) => {
                    for command in commands {
                        guard.net.perform(&member.label, command);
                    }
                }
                // A runtime whose outbound JSON does not parse is a protocol
                // break, not a game bug — say so on stderr, which is this
                // server's log channel (stdout is JSON-RPC).
                Err(error) => eprintln!(
                    "[coordinator] {} sent unparseable outbound commands: {error}",
                    member.label
                ),
            }
        }
        guard.net.retry_pending();
        for (label, shed) in guard.net.take_drops() {
            eprintln!(
                "[coordinator] {label}'s queue overflowed — dropped {shed} undelivered event(s); \
that session is not consuming its traffic"
            );
        }
        for member in &members {
            let mut events = guard.net.take_outbox(&member.label);
            while !events.is_empty() {
                // CHUNKED, because `/net/deliver` caps its body: posting a
                // whole backlog as one request would 413, be re-queued whole,
                // and 413 again every round — a session's inbound dead for the
                // rest of the run, silently. Splitting means a backlog drains
                // over several rounds instead.
                let rest = events.split_off(deliverable_prefix(&events));
                let body = serde_json::to_string(&events).expect("delivered events serialize");
                match self.post_delivery(&member.url, body).await {
                    DeliveryOutcome::Applied => events = rest,
                    DeliveryOutcome::NotApplied(error) => {
                        // In order: the un-posted tail first, then this batch in
                        // front of it. A reliable channel must not reorder.
                        guard.net.requeue(&member.label, rest);
                        guard.net.requeue(&member.label, events);
                        guard.note_unreachable(&member.label, format!("delivery failed: {error}"));
                        break;
                    }
                    // Ambiguous: the runtime may already have folded it, so
                    // this batch is NOT retried (see `post_delivery`). The tail
                    // goes back, and the loss is loud.
                    DeliveryOutcome::Ambiguous(error) => {
                        guard.net.requeue(&member.label, rest);
                        guard.note_unreachable(
                            &member.label,
                            format!(
                                "delivery outcome unknown, so {} event(s) were NOT retried \
(retrying could double-fold them): {error}",
                                events.len()
                            ),
                        );
                        break;
                    }
                }
            }
        }
    }

    /// The background half of the cadence: while a group's sessions run live
    /// (between tool calls, on wall-clock time), its packets still have to
    /// move. One task per group, ending when the group does.
    fn spawn_pump(&self, group_id: String, group: Arc<tokio::sync::Mutex<Group>>) {
        let server = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(PUMP_INTERVAL).await;
                let alive = server
                    .sessions
                    .lock()
                    .expect("mcp registry poisoned")
                    .groups
                    .contains_key(&group_id);
                if !alive {
                    return;
                }
                server.pump_group(&group).await;
            }
        });
    }

    async fn acquire_operation(
        &self,
        target: &SessionTarget,
        context: &RequestContext<RoleServer>,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, String> {
        acquire_target_operation(target, context.ct.cancelled()).await
    }

    async fn proxy_get(&self, session: &str, path: &str) -> Result<CallToolResult, ErrorData> {
        let url = resolve!(self.read_url(session).await);
        ok_text(resolve!(self.get(&url, path).await))
    }

    async fn get_json(&self, url: &str, path: &str) -> Result<Value, String> {
        let body = self.get(url, path).await?;
        serde_json::from_str(&body).map_err(|error| format!("GET {path} returned invalid JSON: {error}"))
    }

    async fn proxy_mutating_post(
        &self,
        session: &str,
        path: &str,
        body: String,
        context: &RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = resolve!(self.target(session).await);
        let _operation = resolve!(self.acquire_operation(&target, context).await);
        ok_text(resolve!(self.post(&target.url, path, body).await))
    }

    /// [`Registry::refuse_exited`], checked before every request to a runtime.
    fn refuse_exited(&self, url: &str) -> Result<(), String> {
        (self.sessions.lock().expect("mcp registry poisoned")).refuse_exited(url)
    }

    fn runtime_http(&self, url: &str) -> &reqwest::Client {
        if launch_scoped(url) { &self.direct } else { &self.http }
    }

    async fn get(&self, url: &str, path: &str) -> Result<String, String> {
        self.refuse_exited(url)?;
        let response = self
            .runtime_http(url)
            .get(format!("{url}{path}"))
            .send()
            .await
            .map_err(|error| format!("GET {path} on {url} failed: {error}"))?;
        read_body(path, response).await
    }

    async fn post(&self, url: &str, path: &str, body: String) -> Result<String, String> {
        self.refuse_exited(url)?;
        let response = self
            .runtime_http(url)
            .post(format!("{url}{path}"))
            .body(body)
            .send()
            .await
            .map_err(|error| format!("POST {path} on {url} failed: {error}"))?;
        read_body(path, response).await
    }

    /// `POST /net/deliver`, classified by whether the batch can be SAFELY
    /// retried.
    ///
    /// `/net/deliver` applies its events before answering, so a blind retry on
    /// any failure would re-fold a batch the runtime may already have absorbed
    /// — duplicating messages on a channel `Sub.connect` promises is reliable
    /// and ordered, which is worse for a game than losing them. So only a
    /// failure that provably did NOT apply is re-queued: a refused connection
    /// (nothing was sent) or a status the runtime chose (it rejected the body).
    /// An ambiguous failure — a timeout, a truncated response — is reported and
    /// dropped rather than risked twice. A transactional batch id belongs with
    /// the barrier-stepping protocol, not with a v1 that talks to a child
    /// process over loopback.
    async fn post_delivery(&self, url: &str, body: String) -> DeliveryOutcome {
        if let Err(error) = self.refuse_exited(url) {
            return DeliveryOutcome::NotApplied(error);
        }
        let response = match self
            .runtime_http(url)
            .post(format!("{url}/net/deliver"))
            .body(body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) if error.is_connect() => {
                return DeliveryOutcome::NotApplied(format!("connection refused: {error}"))
            }
            Err(error) => return DeliveryOutcome::Ambiguous(format!("request failed: {error}")),
        };
        let rejected = response.status().is_client_error() || response.status().is_server_error();
        match read_body("/net/deliver", response).await {
            Ok(_) => DeliveryOutcome::Applied,
            // The runtime answered, and its answer was a refusal: nothing was
            // folded, so the batch is safe to keep.
            Err(message) if rejected => DeliveryOutcome::NotApplied(message),
            Err(message) => DeliveryOutcome::Ambiguous(message),
        }
    }

    async fn post_binary(&self, url: &str, path: &str, body: Vec<u8>) -> Result<String, String> {
        self.refuse_exited(url)?;
        let response = self
            .runtime_http(url)
            .post(format!("{url}{path}"))
            .header("content-type", "application/octet-stream")
            .body(body)
            .send()
            .await
            .map_err(|error| format!("POST {path} on {url} failed: {error}"))?;
        read_body(path, response).await
    }

    async fn post_advance(&self, url: &str, body: String) -> Result<String, AdvanceRequestError> {
        self.refuse_exited(url).map_err(AdvanceRequestError::Rejected)?;
        let response = self
            .runtime_http(url)
            .post(format!("{url}/time"))
            .body(body)
            .send()
            .await
            .map_err(|error| {
                AdvanceRequestError::Ambiguous(format!("POST /time on {url} failed: {error}"))
            })?;
        let status = response.status();
        let (status, body) = read_bounded_response(
            response,
            MAX_RUNTIME_TEXT_BYTES,
            "generic runtime text response",
            "/time response",
        )
        .await
        .map_err(|error| {
            if status.is_client_error() {
                AdvanceRequestError::Rejected(format!(
                    "POST /time → {status}; reading the rejection failed: {error}"
                ))
            } else {
                AdvanceRequestError::Ambiguous(error)
            }
        })?;
        let body = String::from_utf8(body).map_err(|error| {
            let message = format!("reading the /time response failed: body is not UTF-8: {error}");
            if status.is_client_error() {
                AdvanceRequestError::Rejected(format!("POST /time → {status}: {message}"))
            } else {
                AdvanceRequestError::Ambiguous(message)
            }
        })?;
        if status.is_success() {
            Ok(body)
        } else {
            let message = format!("/time → {status}: {body}");
            if status.is_client_error() {
                Err(AdvanceRequestError::Rejected(message))
            } else {
                Err(AdvanceRequestError::Ambiguous(message))
            }
        }
    }

    async fn state(&self, url: &str) -> Result<Value, String> {
        let body = self.get(url, "/state").await?;
        serde_json::from_str(&body)
            .map_err(|error| format!("GET /state returned invalid JSON: {error}"))
    }

    async fn pin(&self, url: &str, requested_tts: Option<f64>) -> Result<String, String> {
        let tts = match requested_tts {
            Some(tts) => tts,
            None => tts_of(&self.state(url).await?)?,
        };
        self.post(
            url,
            "/time",
            pinning(serde_json::json!({ "type": "set", "tts": tts })),
        )
        .await
    }

    async fn advance(
        &self,
        target: &SessionTarget,
        dts: f64,
        frames: u32,
        operation_deadline: Instant,
    ) -> Result<Value, String> {
        if let Err(error) = ensure_operation_active(target, operation_deadline) {
            // No advance request was issued, so cancelling here could discard
            // work queued by an external client.
            return Err(error);
        }
        let body = serde_json::json!({
            "type": "advance",
            "dts": dts,
            "frames": frames,
        });
        match self.post_advance(&target.url, pinning(body)).await {
            Ok(_) => {}
            // A 4xx response proves the runtime rejected the command before
            // queuing it. Cancelling could discard direct-client work.
            Err(AdvanceRequestError::Rejected(error)) => return Err(error),
            // A request timeout, malformed success response, or 5xx can still
            // mean the runtime accepted the queue.
            Err(AdvanceRequestError::Ambiguous(error)) => {
                return Err(self.abort_advance(target, error).await)
            }
        }
        // The stall deadline detects a queue that stops moving. The separate
        // operation deadline is absolute: progress never extends it, and an
        // owned stop marks the target closing so polling exits at this safe
        // boundary before stop waits on the same gate.
        let mut deadline = Instant::now() + STEP_STALL_TIMEOUT;
        let mut remaining = u64::MAX;
        loop {
            if let Err(error) = ensure_operation_active(target, operation_deadline) {
                return Err(self.abort_advance(target, error).await);
            }
            let state = match self.state(&target.url).await {
                Ok(state) => state,
                Err(error) => return Err(self.abort_advance(target, error).await),
            };
            let pending = state["pending_steps"].as_u64().unwrap_or(0);
            if pending == 0 {
                return Ok(state);
            }
            if pending < remaining {
                remaining = pending;
                deadline = Instant::now() + STEP_STALL_TIMEOUT;
            } else if Instant::now() >= deadline {
                let error = format!(
                    "the queued steps stopped draining ({pending} still pending, no progress for \
{}s) — the game loop may be stuck or the runtime paused from elsewhere",
                    STEP_STALL_TIMEOUT.as_secs()
                );
                return Err(self.abort_advance(target, error).await);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Wait until the session has delivered every inbound network event it has
    /// already received (`pending_net` back to 0), so the next step folds them
    /// in rather than carrying them into the following round.
    ///
    /// This is a DRAIN, not a transport barrier: a packet still on the wire is
    /// invisible to every process, so quiescence here means "nothing already
    /// received is unprocessed", not "nothing is coming". A pre-v10 runtime
    /// reports no `pending_net` at all, which reads as 0 and makes this a
    /// no-op — the honest degrade, since such a runtime cannot answer.
    async fn settle_net(
        &self,
        target: &SessionTarget,
        operation_deadline: Instant,
    ) -> Result<(), String> {
        let deadline = Instant::now() + STEP_STALL_TIMEOUT;
        loop {
            ensure_operation_active(target, operation_deadline)?;
            let state = self.state(&target.url).await?;
            if state["pending_net"].as_u64().unwrap_or(0) == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "inbound network events stopped draining ({} still queued after {}s) — the \
game loop may be stuck",
                    state["pending_net"],
                    STEP_STALL_TIMEOUT.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn abort_advance(&self, target: &SessionTarget, cause: String) -> String {
        match self
            .post(
                &target.url,
                "/time",
                pinning(serde_json::json!({ "type": "cancel" })),
            )
            .await
        {
            Ok(_) => format!("{cause}; queued steps were cancelled before releasing the gate"),
            Err(cleanup) => {
                target.quarantined.store(true, Ordering::Release);
                format!(
                    "{cause}; failed to confirm queued-step cancellation: {cleanup}. The exact \
runtime URL is quarantined, so no alias can mutate it. Stop an owned session; for an attached \
runtime, restart both the runtime and this MCP server before reconnecting."
                )
            }
        }
    }

    /// Redraw the recorded frames up to the latest `invariant` failure, then
    /// show the frame shown before.
    async fn record_failure(&self, target: &SessionTarget) -> Result<RecordedFailure, String> {
        let url = &target.url;
        let mut state = self.state(url).await?;
        // Before pinning: a refusal leaves the game running.
        let (mut failing, mut oldest) = failure_to_redraw(&state)?;
        if state["clock"]["paused"] != true {
            // A running clock would record past the frame to return to.
            self.pin(url, None).await?;
            state = self.state(url).await?;
            (failing, oldest) = failure_to_redraw(&state)?;
        }
        let deadline = Instant::now() + OPERATION_TOTAL_TIMEOUT;
        let seek = |frame: u64| {
            self.post(url, "/seek", serde_json::json!({ "frame": frame }).to_string())
        };
        let capture = async {
            let mut images = Vec::new();
            let mut png = Vec::new();
            let mut first_error = None;
            for frame in failure_gif::frames_shown(failing, oldest) {
                ensure_operation_active(target, deadline)?;
                seek(frame).await?;
                let picture = self.capture_png(url, None).await?;
                png = picture.png;
                first_error = first_error.or(picture.step_error.map(|error| format!("frame {frame}: {error}")));
                let full = png.clone();
                images.push(blocking(move || failure_gif::shrink_png(&full)).await?);
            }
            Ok::<_, String>((images, png, first_error))
        };
        let captured = capture.await;
        // Return even when a capture failed.
        let returned = match state["frame"].as_u64() {
            Some(shown) => seek(shown).await.map(|_| ()),
            None => Ok(()),
        };
        let (images, png, step_error) = match (captured, returned) {
            (Ok(captured), Ok(())) => captured,
            (Err(error), Ok(())) => return Err(error),
            (Ok(_), Err(stuck)) => return Err(format!("could not return to the shown frame: {stuck}")),
            (Err(error), Err(stuck)) => {
                return Err(format!("{error}; and could not return to the shown frame: {stuck}"))
            }
        };
        let gif = blocking(move || failure_gif::encode(images, None)).await?;
        Ok(RecordedFailure {
            frame: failing,
            message: state["invariant"]["message"].clone(),
            gif,
            png,
            step_error,
        })
    }

    /// The next frame's picture, or that of game frame `wanted` or later.
    async fn capture_png(&self, url: &str, wanted: Option<u64>) -> Result<Picture, String> {
        self.refuse_exited(url)?;
        let query = wanted.map_or_else(String::new, |frame| format!("?frame={frame}"));
        let response = self
            .runtime_http(url)
            .post(format!("{url}/capture{query}"))
            .send()
            .await
            .map_err(|error| format!("POST /capture on {url} failed: {error}"))?;
        let header = |name| response.headers().get(name)?.to_str().ok().map(str::to_string);
        let step_error = header(functor_runtime_common::debug_protocol::STEP_ERROR_HEADER);
        let frame = header(functor_runtime_common::debug_protocol::FRAME_HEADER)
            .and_then(|frame| frame.parse().ok());
        let (status, body) = read_bounded_response(
            response,
            MAX_CAPTURE_BYTES,
            "individual capture response",
            "the captured PNG",
        )
        .await?;
        // 503 is "no pixels right now", and the runtime says WHICH reason —
        // headless, a dozing XR session, a capture timeout. Pass its own words
        // through and only append the hint, so an attached Quest is not told to
        // relaunch a process this server does not own.
        if status.as_u16() == 503 {
            return Err(format!(
                "POST /capture -> 503: {}\n\nA session launched with mode \"headless\" has no GL \
context at all — relaunch it with mode \"hidden\" to capture frames.",
                String::from_utf8_lossy(&body)
            ));
        }
        if !status.is_success() {
            return Err(format!(
                "POST /capture → {status}: {}",
                String::from_utf8_lossy(&body)
            ));
        }
        if wanted.is_some() && frame < wanted {
            return Err(
                "this runtime did not wait for that frame (it needs debug protocol v70): \
capture without `frame`"
                    .to_string(),
            );
        }
        Ok(Picture { png: body, frame, step_error })
    }

    /// `spent` of `timeout` has gone on checking Node.
    #[allow(clippy::too_many_arguments)]
    async fn execute_node_code(
        &self,
        target: &SessionTarget,
        node: &str,
        code: &str,
        timeout: Duration,
        spent: Duration,
        include_final_state: bool,
        context: &RequestContext<RoleServer>,
    ) -> Result<NodeCodeOutput, String> {
        let timeout = timeout.min(OPERATION_TOTAL_TIMEOUT);
        let operation_deadline = Instant::now() + timeout.saturating_sub(spent);
        let mut child = spawn_node_child(node)?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Node child did not expose stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Node child did not expose stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "Node child did not expose stderr".to_string())?;
        let stderr_tail = Arc::new(Mutex::new(Vec::new()));
        let _stderr_task = drain_into(stderr, stderr_tail.clone(), None);
        let mut stdout = BufReader::new(stdout);

        let baseline_state = match await_code_phase(
            target,
            context,
            operation_deadline,
            timeout,
            "the initial input snapshot",
            self.state(&target.url),
        )
        .await
        {
            Ok(state) => state,
            Err(error) => {
                let reap_error = terminate_node_child(&mut child).await.err();
                if reap_error.is_some() {
                    target.quarantined.store(true, Ordering::Release);
                }
                return Err(append_optional_error(
                    format!("submitted code could not snapshot input before starting: {error}"),
                    reap_error,
                ));
            }
        };
        let mut input_restore = CodeInputRestore::from_state(&baseline_state);
        let mut issued_advance = false;
        let mut output = NodeCodeOutput {
            node_version: String::new(),
            return_value: Value::Null,
            code_error: None,
            failure: None,
            trace: Vec::new(),
            open_spans: Default::default(),
            logs: Vec::new(),
            captures: Vec::new(),
            calls_executed: 0,
            final_state: None,
            final_state_summary: None,
            output_budget: CodeOutputBudget::default(),
        };

        let result = await_code_phase(
            target,
            context,
            operation_deadline,
            timeout,
            "Node execution",
            self.drive_node_protocol(
                target,
                code,
                operation_deadline,
                &mut stdin,
                &mut stdout,
                &mut input_restore,
                &mut issued_advance,
                &mut output,
            ),
        )
        .await;
        output.close_open_spans(result.as_ref().err().map(String::as_str));

        // The submitted function has reported completion (or the driver
        // stopped waiting). Nothing useful remains in this one-shot child, so
        // terminate it unconditionally instead of trusting submitted code not
        // to replace `process.exit`.
        let child_shutdown_started = Instant::now();
        let child_shutdown = terminate_node_child(&mut child).await;
        let final_state_deadline = operation_deadline
            .checked_add(child_shutdown_started.elapsed())
            .unwrap_or(operation_deadline);
        drop(child);

        let mut failure = result.err().or_else(|| {
            output.code_error.as_ref().map(|error| {
                format!(
                    "submitted Node.js code threw {}: {}",
                    error.name, error.message
                )
            })
        });
        if let Err(error) = child_shutdown {
            // An unconfirmed arbitrary-code process must never race a later
            // mutating operation after this gate is released.
            target.quarantined.store(true, Ordering::Release);
            failure = Some(append_optional_error(
                failure.unwrap_or_else(|| {
                    "submitted Node.js child termination could not be confirmed".into()
                }),
                Some(format!(
                    "{error}. The exact runtime URL is quarantined because submitted code may \
still be alive; stop an owned session, or restart both an attached runtime and this MCP server."
                )),
            ));
        }
        let mut cleanup_done = false;
        if let Some(mut cause) = failure {
            let stderr = tail(&stderr_tail);
            if !stderr.trim().is_empty() {
                cause.push_str("\nNode stderr tail:\n");
                cause.push_str(&stderr);
            }
            cause = self
                .cleanup_submitted_code(target, cause, &input_restore, issued_advance)
                .await;
            output.failure = Some(cause);
            cleanup_done = true;
        }

        match await_code_phase(
            target,
            context,
            final_state_deadline,
            timeout,
            "the final state snapshot",
            self.state(&target.url),
        )
        .await
        {
            Ok(state) => {
                if let Err(error) = retain_final_snapshot(&mut output, state, include_final_state) {
                    let cause = format!(
                        "submitted code completed but its final state exceeded the output budget: \
{error}"
                    );
                    append_code_failure(
                        &mut output,
                        if cleanup_done {
                            cause
                        } else {
                            cleanup_done = true;
                            self.cleanup_submitted_code(
                                target,
                                cause,
                                &input_restore,
                                issued_advance,
                            )
                            .await
                        },
                    );
                }
            }
            Err(error) => {
                let cause = format!("final state snapshot failed: {error}");
                append_code_failure(
                    &mut output,
                    if cleanup_done {
                        cause
                    } else {
                        cleanup_done = true;
                        self.cleanup_submitted_code(
                            target,
                            format!("submitted code completed but its {cause}"),
                            &input_restore,
                            issued_advance,
                        )
                        .await
                    },
                );
            }
        }

        if let Err(error) = node_code_summary(&output) {
            let cause =
                format!("submitted code result could not be encoded within its bounds: {error}");
            let cause = if cleanup_done {
                append_optional_error(
                    output.failure.take().unwrap_or_else(|| cause.clone()),
                    Some(cause),
                )
            } else {
                self.cleanup_submitted_code(target, cause, &input_restore, issued_advance)
                    .await
            };
            return Err(cause);
        }
        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    async fn drive_node_protocol<R, W>(
        &self,
        target: &SessionTarget,
        code: &str,
        operation_deadline: Instant,
        stdin: &mut W,
        stdout: &mut R,
        input_restore: &mut CodeInputRestore,
        issued_advance: &mut bool,
        output: &mut NodeCodeOutput,
    ) -> Result<(), String>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        match read_node_message(stdout).await? {
            Some(NodeMessage::Ready { node_version, .. }) => {
                output.node_version = node_version;
            }
            Some(NodeMessage::Fatal { error }) => return Err(error),
            Some(other) => {
                return Err(format!(
                    "Node child sent {:?} before its ready message",
                    node_message_kind(&other)
                ))
            }
            None => {
                return Err(
                    "Node child exited before becoming ready. Is Node.js 20+ installed?".into(),
                )
            }
        }
        write_node_message(stdin, &serde_json::json!({ "type": "run", "code": code })).await?;

        let mut call_ids = BTreeSet::new();
        let mut span_ids = BTreeSet::new();
        let mut retained_log_bytes = 0usize;
        loop {
            let message = read_node_message(stdout).await?.ok_or_else(|| {
                "Node child closed stdout before reporting completion".to_string()
            })?;
            match message {
                NodeMessage::Ready { .. } => {
                    return Err("Node child sent a duplicate ready message".into())
                }
                NodeMessage::Fatal { error } => return Err(error),
                NodeMessage::Log { level, text } => {
                    retained_log_bytes = checked_output_total(
                        retained_log_bytes,
                        text.len(),
                        MAX_NODE_LOG_BYTES,
                        "submitted-code console output",
                    )?;
                    let log = serde_json::json!({ "level": level, "text": text });
                    output.output_budget.retain_json(&log)?;
                    output.logs.push(log);
                }
                NodeMessage::Complete { ok, value, error } => {
                    if ok {
                        output.output_budget.retain_json(&value)?;
                        output.return_value = value;
                    } else {
                        let error = error.unwrap_or(NodeCodeError {
                            name: "Error".into(),
                            message: "Node child reported failure without an error".into(),
                            stack: None,
                        });
                        output.output_budget.retain_json(
                            &serde_json::to_value(&error).map_err(|e| e.to_string())?,
                        )?;
                        output.code_error = Some(error);
                    }
                    return Ok(());
                }
                NodeMessage::SpanBegin { id, method, args } => {
                    if id == 0 || !span_ids.insert(id) {
                        return Err(format!("Node child reused invalid span id {id}"));
                    }
                    // Charge the retained args now, so open spans stay bounded.
                    let args_bytes = json_encoded_len(&args)?;
                    output.output_budget.retain_text(args_bytes)?;
                    output.open_spans.insert(
                        id,
                        PollSpan::new(output.trace.len(), method, args, args_bytes),
                    );
                    // Placeholder; `SpanEnd` (or `close_open_spans`) fills it.
                    output.trace.push(Value::Null);
                }
                NodeMessage::SpanEnd { id, reason, error } => {
                    let span = output
                        .open_spans
                        .remove(&id)
                        .ok_or_else(|| format!("Node child ended unknown span {id}"))?;
                    let (index, args_bytes) = (span.trace_index, span.args_bytes);
                    let entry = span.entry(reason, error);
                    let bytes = json_encoded_len(&entry)?;
                    // Fill the slot before checking the budget: an over-budget
                    // run fails visibly rather than leaving a null entry.
                    output.trace[index] = entry;
                    output
                        .output_budget
                        .retain_text(bytes.saturating_sub(args_bytes))?;
                }
                NodeMessage::Call {
                    id,
                    method,
                    args,
                    span,
                } => {
                    if id == 0 || !call_ids.insert(id) {
                        return Err(format!("Node child reused invalid call id {id}"));
                    }
                    if let Some(span) = span {
                        if !output.open_spans.contains_key(&span) {
                            return Err(format!("Node child call {id} names unknown span {span}"));
                        }
                        // Only the helper's own polling folds; anything else
                        // must stay individually visible.
                        if method != "state" && method != "step" {
                            return Err(format!(
                                "Node child call {id} folds {method:?} into span {span}; only \
state/step polling may"
                            ));
                        }
                    }
                    output.calls_executed += 1;
                    if output.calls_executed > MAX_NODE_CALLS {
                        return Err(format!(
                            "submitted code exceeded the {MAX_NODE_CALLS} SDK-call limit"
                        ));
                    }
                    ensure_operation_active(target, operation_deadline)?;
                    let sequence = output.calls_executed;
                    if let Some(span) = span.and_then(|span| output.open_spans.get_mut(&span)) {
                        span.note_call(sequence);
                    }
                    let started = Instant::now();
                    let result = self
                        .execute_sdk_call(
                            target,
                            &method,
                            &args,
                            operation_deadline,
                            input_restore,
                            issued_advance,
                            &mut output.captures,
                            &mut output.output_budget,
                        )
                        .await
                        .map_err(|error| truncate_chars(error, 16 * 1024));
                    let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
                    let outcome = result
                        .as_ref()
                        .map(|call| &call.trace_result)
                        .map_err(String::as_str);
                    if let Some(span) = span {
                        // The helper's own polling folds into its span entry.
                        if let Some(span) = output.open_spans.get_mut(&span) {
                            span.record(sequence, &method, &args, outcome);
                        }
                    } else {
                        let mut trace = serde_json::json!({
                            "seq": sequence,
                            "method": method,
                            "args": summarize_sdk_args(&method, &args),
                            "ok": outcome.is_ok(),
                            "elapsed_ms": elapsed_ms,
                        });
                        match outcome {
                            Ok(trace_result) => trace["result"] = trace_result.clone(),
                            Err(error) => trace["error"] = error.into(),
                        }
                        output.output_budget.retain_json(&trace)?;
                        output.trace.push(trace);
                    }
                    let reply = match result {
                        Ok(call) => serde_json::json!({
                            "type": "result",
                            "id": id,
                            "ok": true,
                            "value": call.value,
                        }),
                        Err(error) => serde_json::json!({
                            "type": "result",
                            "id": id,
                            "ok": false,
                            "error": {
                                "name": "FunctorSdkError",
                                "message": error,
                            },
                        }),
                    };
                    write_node_message(stdin, &reply).await?;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_sdk_call(
        &self,
        target: &SessionTarget,
        method: &str,
        args: &[Value],
        operation_deadline: Instant,
        input_restore: &mut CodeInputRestore,
        issued_advance: &mut bool,
        captures: &mut Vec<CodeCapture>,
        output_budget: &mut CodeOutputBudget,
    ) -> Result<SdkCallOutput, String> {
        let url = &target.url;
        let text = |value: String| SdkCallOutput {
            trace_result: summarize_value(&Value::String(value.clone())),
            value: Value::String(value),
        };
        let nothing = || SdkCallOutput {
            value: Value::Null,
            trace_result: Value::Null,
        };
        match method {
            "state" => {
                require_arity(method, args, 0)?;
                let value = self.state(url).await?;
                Ok(SdkCallOutput {
                    trace_result: summarize_state(&value),
                    value,
                })
            }
            "scene" | "trace" => {
                require_arity(method, args, 0)?;
                let path = if method == "scene" {
                    "/scene"
                } else {
                    "/trace"
                };
                let value = self.get_json(url, path).await?;
                Ok(SdkCallOutput {
                    trace_result: summarize_value(&value),
                    value,
                })
            }
            "sceneSummary" | "traceSummary" | "ui" | "physics" => {
                require_arity_range(method, args, 0, 1)?;
                let options = args.first();
                let path = if method == "sceneSummary" {
                    sdk_options::<SceneSummaryOptions>(method, &["kinds", "limit"], options)?.path(true)
                } else if method == "physics" {
                    Some(sdk_options::<PhysicsOptions>(method, &["tags", "limit"], options)?.path())
                } else if method == "ui" {
                    Some(sdk_options::<UiOptions>(method, &["kinds", "limit"], options)?.path())
                } else {
                    sdk_options::<TraceSummaryOptions>(method, &["entries", "fields", "limit"], options)?.path(true)
                };
                let value = self.get_json(url, &path.unwrap_or_default()).await?;
                Ok(SdkCallOutput {
                    trace_result: summarize_value(&value),
                    value,
                })
            }
            "capture" => {
                require_arity_range(method, args, 0, 1)?;
                let (frame, label) = capture_options(args.first())?;
                let picture = self.capture_png(url, frame).await?;
                output_budget.retain_capture(picture.png.len())?;
                let encoded = base64::engine::general_purpose::STANDARD.encode(&picture.png);
                captures.push(CodeCapture { png: picture.png, frame: picture.frame, label });
                let mut metadata = captures[captures.len() - 1].metadata(captures.len());
                if let Some(error) = picture.step_error {
                    metadata["step_error"] = error.into();
                }
                Ok(SdkCallOutput {
                    value: serde_json::json!({ "$functor_buffer_base64": encoded }),
                    trace_result: metadata,
                })
            }
            "pause" => {
                require_arity_range(method, args, 0, 1)?;
                let tts = args
                    .first()
                    .map(|_| finite_f64_arg(method, args, 0))
                    .transpose()?;
                self.pin(url, tts).await?;
                Ok(nothing())
            }
            "resume" => {
                require_arity(method, args, 0)?;
                self.post(
                    url,
                    "/time",
                    serde_json::json!({ "type": "resume" }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "step" => {
                require_arity_range(method, args, 0, 1)?;
                let dts = args
                    .first()
                    .map(|_| positive_f64_arg(method, args, 0))
                    .transpose()?
                    .unwrap_or(DEFAULT_STEP_DTS);
                *issued_advance = true;
                let result = self.advance(target, dts, 1, operation_deadline).await;
                // `advance` performs its own cleanup on a returned error. If
                // this future is cancelled mid-await, this assignment never
                // runs and the outer submitted-code cleanup still cancels the
                // possibly accepted queue.
                *issued_advance = false;
                result?;
                Ok(nothing())
            }
            "stepFrames" => {
                require_arity_range(method, args, 1, 2)?;
                let frames = u32_arg(method, args, 0)?;
                if frames > MAX_STEP_FRAMES {
                    return Err(format!(
                        "{method} frames must be between 0 and {MAX_STEP_FRAMES}, got {frames}"
                    ));
                }
                let dts = args
                    .get(1)
                    .map(|_| positive_f64_arg(method, args, 1))
                    .transpose()?
                    .unwrap_or(DEFAULT_STEP_DTS);
                if frames > 0 {
                    *issued_advance = true;
                    let result = self.advance(target, dts, frames, operation_deadline).await;
                    // See `step`: only a dropped in-flight call leaves this set.
                    *issued_advance = false;
                    result?;
                }
                Ok(nothing())
            }
            "input" => {
                require_arity(method, args, 1)?;
                track_input_command(&args[0], input_restore)?;
                self.post(url, "/input", args[0].to_string()).await?;
                Ok(nothing())
            }
            "key" | "keyDown" | "keyUp" => {
                let expected = if method == "key" { 2 } else { 1 };
                require_arity(method, args, expected)?;
                let key = string_arg(method, args, 0)?;
                validate_key(&key)?;
                let down = match method {
                    "key" => bool_arg(method, args, 1)?,
                    "keyDown" => true,
                    "keyUp" => false,
                    _ => unreachable!(),
                };
                input_restore.touch_key(&key);
                self.post(
                    url,
                    "/input",
                    serde_json::json!({ "type": "key", "key": key, "down": down }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "mouseMove" => {
                require_arity(method, args, 2)?;
                let x = i32_arg(method, args, 0)?;
                let y = i32_arg(method, args, 1)?;
                self.post(
                    url,
                    "/input",
                    serde_json::json!({ "type": "mouse_move", "x": x, "y": y }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "mouseWheel" => {
                require_arity(method, args, 1)?;
                let delta = i32_arg(method, args, 0)?;
                self.post(
                    url,
                    "/input",
                    serde_json::json!({ "type": "mouse_wheel", "delta": delta }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "mouseButton" | "mouseDown" | "mouseUp" => {
                let expected = if method == "mouseButton" { 2 } else { 1 };
                require_arity(method, args, expected)?;
                let button = mouse_button_arg(method, args, 0)?;
                let down = match method {
                    "mouseButton" => bool_arg(method, args, 1)?,
                    "mouseDown" => true,
                    "mouseUp" => false,
                    _ => unreachable!(),
                };
                input_restore.touch_mouse_button(&button);
                self.post(
                    url,
                    "/input",
                    serde_json::json!({
                        "type": "mouse_button",
                        "button": button,
                        "down": down,
                    })
                    .to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "xr" => {
                require_arity(method, args, 1)?;
                let sample = args[0]
                    .as_object()
                    .ok_or_else(|| "xr sample must be an object".to_string())?;
                let mut command = sample.clone();
                command.insert("type".into(), Value::String("xr".into()));
                self.post(url, "/input", Value::Object(command).to_string())
                    .await?;
                Ok(nothing())
            }
            "xrClear" => {
                require_arity(method, args, 0)?;
                self.post(
                    url,
                    "/input",
                    serde_json::json!({ "type": "xr_clear" }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "gamepad" => {
                require_arity(method, args, 1)?;
                let sample = args[0]
                    .as_object()
                    .ok_or_else(|| "gamepad sample must be an object".to_string())?;
                let mut command = sample.clone();
                command.insert("type".into(), Value::String("gamepad".into()));
                self.post(url, "/input", Value::Object(command).to_string())
                    .await?;
                Ok(nothing())
            }
            "gamepadClear" => {
                require_arity(method, args, 0)?;
                self.post(
                    url,
                    "/input",
                    serde_json::json!({ "type": "gamepad_clear" }).to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "touch" => {
                require_arity(method, args, 4)?;
                let phase = string_arg(method, args, 0)?;
                validate_touch_phase(&phase)?;
                let id = u32_arg(method, args, 1)?;
                input_restore.touch_contact(id);
                self.post(
                    url,
                    "/input",
                    serde_json::json!({
                        "type": "touch",
                        "phase": phase,
                        "id": id,
                        "x": finite_f64_arg(method, args, 2)?,
                        "y": finite_f64_arg(method, args, 3)?,
                    })
                    .to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "uiClick" => {
                require_arity(method, args, 1)?;
                let slot = u32_arg(method, args, 0)?;
                self.post(
                    url,
                    "/input",
                    serde_json::json!({
                        "type": "ui_event",
                        "slot": slot,
                        "kind": "Clicked",
                    })
                    .to_string(),
                )
                .await?;
                Ok(nothing())
            }
            "rewind" => {
                require_arity(method, args, 1)?;
                let frame = u64_arg(method, args, 0)?;
                Ok(text(
                    self.post(
                        url,
                        "/rewind",
                        serde_json::json!({ "frame": frame }).to_string(),
                    )
                    .await?,
                ))
            }
            "reloadSource" => {
                require_arity(method, args, 1)?;
                Ok(text(
                    self.post(url, "/reload-source", string_arg(method, args, 0)?)
                        .await?,
                ))
            }
            "reloadProject" | "loadProject" => {
                require_arity(method, args, 1)?;
                let path = if method == "reloadProject" {
                    "/reload-project"
                } else {
                    "/load-project"
                };
                Ok(text(self.post(url, path, args[0].to_string()).await?))
            }
            "reloadAsset" => {
                require_arity(method, args, 2)?;
                let path = string_arg(method, args, 0)?;
                let path_bytes = path.as_bytes();
                let path_len = u32::try_from(path_bytes.len())
                    .map_err(|_| "asset path is too long".to_string())?;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(string_arg(method, args, 1)?)
                    .map_err(|error| format!("reloadAsset bytes are not valid base64: {error}"))?;
                if bytes.len() > MAX_CODE_ASSET_BYTES {
                    return Err(output_limit_error(
                        "submitted-code asset",
                        bytes.len(),
                        MAX_CODE_ASSET_BYTES,
                    ));
                }
                let mut body = Vec::with_capacity(4 + path_bytes.len() + bytes.len());
                body.extend_from_slice(&path_len.to_be_bytes());
                body.extend_from_slice(path_bytes);
                body.extend_from_slice(&bytes);
                Ok(text(self.post_binary(url, "/reload-asset", body).await?))
            }
            "syncAssets" => {
                require_arity(method, args, 1)?;
                Ok(text(
                    self.post(url, "/sync-assets", args[0].to_string()).await?,
                ))
            }
            other => Err(format!(
                "unknown game SDK method {other:?}; use the injected Functor SDK surface"
            )),
        }
    }

    async fn code_failure(
        &self,
        target: &SessionTarget,
        cause: String,
        input_restore: &CodeInputRestore,
    ) -> String {
        if input_restore.is_empty() {
            return cause;
        }
        let current = match self.state(&target.url).await {
            Ok(state) => CodeInputRestore::from_state(&state),
            Err(error) => {
                target.quarantined.store(true, Ordering::Release);
                return format!(
                    "{cause}; failed to snapshot current input before restoration: {error}. The \
exact runtime URL is quarantined, so no alias can mutate it. Stop an owned session; for an attached \
runtime, restart both the runtime and this MCP server before reconnecting."
                );
            }
        };
        let mut failures = Vec::new();
        for key in &input_restore.touched_keys {
            let baseline_down = input_restore.baseline_keys.contains(key);
            if current.baseline_keys.contains(key) == baseline_down {
                continue;
            }
            if let Err(error) = self
                .post(
                    &target.url,
                    "/input",
                    serde_json::json!({
                        "type": "key",
                        "key": key,
                        "down": baseline_down,
                    })
                    .to_string(),
                )
                .await
            {
                failures.push(format!("key {key:?}: {error}"));
            }
        }
        for button in &input_restore.touched_mouse_buttons {
            let baseline_down = input_restore.baseline_mouse_buttons.contains(button);
            if current.baseline_mouse_buttons.contains(button) == baseline_down {
                continue;
            }
            if let Err(error) = self
                .post(
                    &target.url,
                    "/input",
                    serde_json::json!({
                        "type": "mouse_button",
                        "button": button,
                        "down": baseline_down,
                    })
                    .to_string(),
                )
                .await
            {
                failures.push(format!("mouse button {button:?}: {error}"));
            }
        }
        for id in &input_restore.touched_contacts {
            let baseline = input_restore.baseline_touches.get(id);
            let currently_active = current.baseline_touches.contains_key(id);
            let command = match (baseline, currently_active) {
                // A contact the code begun and left held: cancel it (the game
                // sees a release, exactly as if the platform stole it).
                (None, true) => serde_json::json!({
                    "type": "touch", "phase": "cancel", "id": id, "x": 0.0, "y": 0.0,
                }),
                // A baseline contact the code ended: re-begin it where it was.
                (Some((x, y)), false) => serde_json::json!({
                    "type": "touch", "phase": "begin", "id": id, "x": x, "y": y,
                }),
                _ => continue,
            };
            if let Err(error) = self
                .post(&target.url, "/input", command.to_string())
                .await
            {
                failures.push(format!("touch contact {id}: {error}"));
            }
        }
        if failures.is_empty() {
            format!("{cause}; code-touched key, mouse-button, and touch levels were restored")
        } else {
            target.quarantined.store(true, Ordering::Release);
            format!(
                "{cause}; failed to confirm code-touched input restoration ({}). The exact runtime URL \
is quarantined, so no alias can mutate it. Stop an owned session; for an attached runtime, restart \
both the runtime and this MCP server before reconnecting.",
                failures.join("; ")
            )
        }
    }

    async fn cleanup_submitted_code(
        &self,
        target: &SessionTarget,
        cause: String,
        input_restore: &CodeInputRestore,
        issued_advance: bool,
    ) -> String {
        self.cleanup_submitted_code_with_timeout(
            target,
            cause,
            input_restore,
            issued_advance,
            CODE_CLEANUP_TIMEOUT,
        )
        .await
    }

    async fn cleanup_submitted_code_with_timeout(
        &self,
        target: &SessionTarget,
        cause: String,
        input_restore: &CodeInputRestore,
        issued_advance: bool,
        cleanup_timeout: Duration,
    ) -> String {
        let timeout_cause = cause.clone();
        let cleanup = async {
            let mut cause = cause;
            if issued_advance {
                cause = self.abort_advance(target, cause).await;
            }
            self.code_failure(target, cause, input_restore).await
        };
        match tokio::time::timeout(cleanup_timeout, cleanup).await {
            Ok(cause) => cause,
            Err(_) => {
                target.quarantined.store(true, Ordering::Release);
                format!(
                    "{timeout_cause}; submitted-code safety cleanup exceeded its {}ms aggregate \
deadline. Queued clock work or touched input may be ambiguous. The exact runtime URL is \
quarantined, so no alias can mutate it. Stop an owned session; for an attached runtime, restart \
both the runtime and this MCP server before reconnecting.",
                    cleanup_timeout.as_millis()
                )
            }
        }
    }

    async fn discover(&self, url: &str) -> Result<Value, String> {
        let body = self.get(url, "/").await?;
        Self::parse_discovery(url, &body)
    }

    fn parse_discovery(url: &str, body: &str) -> Result<Value, String> {
        let discovery: Value = serde_json::from_str(body)
            .map_err(|error| format!("{url}/ did not return JSON: {error}"))?;
        if discovery["service"] != DEBUG_PROTOCOL_SERVICE {
            return Err(format!(
                "{url} is not a Functor debug runtime (its / reports {})",
                discovery["service"]
            ));
        }
        // Below v8 the guarantees these tools advertise silently stop holding:
        // a pre-v3 runtime ignores a batched `frames` and reports no
        // `pending_steps` (so `step` would claim a 10-frame batch landed after
        // running one), and a pre-v4 one sends Debug text under `model`
        // instead of structured JSON. A pre-v8 runtime cannot cancel an
        // accepted step queue on an abort. Refuse rather than mislead — this
        // matters for a device APK, which versions independently of the CLI.
        let version = discovery["protocol_version"].as_u64().unwrap_or(0);
        if version < REQUIRED_PROTOCOL_VERSION {
            return Err(format!(
                "{url} speaks debug protocol v{version}, but these tools need \
v{REQUIRED_PROTOCOL_VERSION} (structured model state plus safe queued-step cleanup). \
Rebuild that runtime from this version of Functor."
            ));
        }
        Ok(discovery)
    }

    /// Poll a freshly spawned runtime until its discovery endpoint answers,
    /// failing fast if the child exits first.
    async fn await_runtime(
        &self,
        mut listening: tokio::sync::oneshot::Receiver<SocketAddr>,
        child: &mut Child,
        launch_id: &str,
    ) -> Result<(SocketAddr, Value), String> {
        let deadline = Instant::now() + LAUNCH_TIMEOUT;
        // Only the address the child reports is polled: a guessed one could be
        // answered by some other process.
        let mut address = None;
        loop {
            if address.is_none() {
                address = listening.try_recv().ok();
            }
            let serving = match address {
                Some(address) => format!("http://{address}"),
                None => "a debug server".to_string(),
            };
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("the runtime exited before serving {serving} ({status})"));
            }
            if let Some(address) = address {
                (self.sessions.lock().expect("mcp registry poisoned")).refuse_taken(&serving)?;
                // Retry while the listener starts. An HTTP response must identify this child.
                let probe = async {
                    let Ok(response) = self.direct.get(format!("{serving}/")).send().await else {
                        return Ok(None);
                    };
                    let body = read_body("/", response).await?;
                    Self::parse_discovery(&serving, &body).map(Some)
                };
                match while_running(child, probe).await {
                    Ok(Some(discovery)) if discovery["launch_id"].as_str() == Some(launch_id) => {
                        return Ok((address, discovery));
                    }
                    Ok(Some(_)) => return Err(format!("{address} answered for a different runtime launch")),
                    Ok(None) => {}
                    Err(error) if matches!(child.try_wait(), Ok(Some(_))) => {
                        return Err(format!("the runtime exited before serving {serving}: {error}"));
                    }
                    Err(error) => return Err(error),
                }
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the runtime did not serve {serving} within {}s",
                    LAUNCH_TIMEOUT.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// The roles a project's `functor.json` declares, sorted — `manifest_entries`'
/// pairs with their files dropped. `entries` is a map, so its declaration order
/// is not part of what the manifest means; a group's launch order comes from
/// [`group_roles`] instead.
fn declared_entries(manifest: &str) -> Result<Vec<String>, String> {
    // A single-`entry` manifest parses as ONE NAMELESS role, which is exactly
    // the case to refuse: a "group" of a single-entry project is one game. So
    // is a manifest `manifest_entries` cannot reason about at all.
    let roles: Vec<String> = manifest_entries(manifest)
        .unwrap_or_default()
        .into_iter()
        .map(|(role, _)| role)
        .filter(|role| !role.is_empty())
        .collect();
    if roles.is_empty() {
        return Err(
            "this project declares no `entries`, so it has no roles to group — a multiplayer \
project's functor.json looks like {\"entries\": {\"client\": …, \"server\": …}}"
                .to_string(),
        );
    }
    Ok(roles)
}

/// The roles to launch, in order. Explicit `roles` wins verbatim (repeats are
/// how a group gets two clients); the default is one session per declared
/// entry, with `server` first because a client's `Connect` has nothing to
/// resolve until its authority exists.
fn group_roles(requested: Option<&[String]>, declared: &[String]) -> Result<Vec<String>, String> {
    if let Some(roles) = requested {
        if roles.is_empty() {
            return Err(format!(
                "roles must name at least one entry; this project declares {}",
                declared.join(", ")
            ));
        }
        if let Some(unknown) = roles.iter().find(|role| !declared.contains(role)) {
            return Err(format!(
                "unknown role {unknown:?}: this project declares {}",
                declared.join(", ")
            ));
        }
        return Ok(roles.to_vec());
    }
    let mut roles: Vec<String> = declared.to_vec();
    if let Some(index) = roles.iter().position(|role| role == "server") {
        let server = roles.remove(index);
        roles.insert(0, server);
    }
    Ok(roles)
}

/// Wire-log labels for a role list: the plain role name when it appears once,
/// and `client1` / `client2` when it repeats.
fn group_labels(roles: &[String]) -> Vec<String> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for role in roles {
        *seen.entry(role.as_str()).or_insert(0) += 1;
    }
    let mut used: BTreeMap<&str, usize> = BTreeMap::new();
    roles
        .iter()
        .map(|role| {
            if seen[role.as_str()] == 1 {
                role.clone()
            } else {
                let index = used.entry(role.as_str()).or_insert(0);
                *index += 1;
                format!("{role}{index}")
            }
        })
        .collect()
}

/// `wire_log`'s `link` + `direction`, resolved against the group's labels so a
/// typo is an error rather than an empty result a caller would read as "no
/// traffic".
#[derive(Debug)]
enum WireFilter {
    All,
    /// Rows between these two labels, in either direction.
    Pair(String, String),
    /// Rows touching one label, optionally narrowed to one direction.
    One {
        label: String,
        sent: Option<bool>,
    },
}

impl WireFilter {
    fn parse(link: Option<&str>, direction: Option<&str>, known: &[String]) -> Result<Self, String> {
        let sent = match direction {
            None => None,
            Some("sent") => Some(true),
            Some("received") => Some(false),
            Some(other) => {
                return Err(format!(
                    "unknown direction {other:?}: expected \"sent\" or \"received\""
                ))
            }
        };
        let check = |label: &str| -> Result<String, String> {
            if known.iter().any(|k| k == label) {
                Ok(label.to_string())
            } else {
                Err(format!(
                    "unknown session label {label:?}: this group has {}",
                    known.join(", ")
                ))
            }
        };
        match link {
            None if sent.is_some() => Err(
                "direction needs a single-label `link` to be relative to — \"sent\" from what?"
                    .to_string(),
            ),
            None => Ok(WireFilter::All),
            Some(link) => match link.split_once(':') {
                Some((a, b)) if sent.is_some() => {
                    let _ = (check(a.trim())?, check(b.trim())?);
                    Err(format!(
                        "direction does not apply to the pair {link:?} — it already names both \
ends; pass a single label instead"
                    ))
                }
                Some((a, b)) => Ok(WireFilter::Pair(check(a.trim())?, check(b.trim())?)),
                None => Ok(WireFilter::One {
                    label: check(link.trim())?,
                    sent,
                }),
            },
        }
    }

    fn matches(&self, packet: &crate::commands::mcp_net::Packet) -> bool {
        match self {
            WireFilter::All => true,
            WireFilter::Pair(a, b) => {
                (packet.from == *a && packet.to == *b) || (packet.from == *b && packet.to == *a)
            }
            WireFilter::One { label, sent } => match sent {
                Some(true) => packet.from == *label,
                Some(false) => packet.to == *label,
                None => packet.from == *label || packet.to == *label,
            },
        }
    }
}

/// How many leading events fit in one `/net/deliver` body. At least one always
/// does: a single event over the budget is posted alone and lets the runtime's
/// own 413 be the (loud) answer, rather than being silently stuck forever.
fn deliverable_prefix(events: &[functor_runtime_common::net::DeliveredEvent]) -> usize {
    let mut bytes = 2; // the enclosing `[]`
    for (index, event) in events.iter().enumerate() {
        bytes += serde_json::to_string(event).map_or(0, |json| json.len() + 1);
        if bytes > MAX_DELIVERY_BYTES {
            return index.max(1);
        }
    }
    events.len()
}

fn node_executable() -> String {
    std::env::var("FUNCTOR_NODE").unwrap_or_else(|_| "node".into())
}

/// One probe of the Node executable: in flight, or its answer.
type NodeProbe = Arc<tokio::sync::OnceCell<Result<NodeRuntime, String>>>;

/// The Node.js that runs submitted code, as `node_runtime` reports it.
#[derive(Clone, Debug, Serialize)]
struct NodeRuntime {
    /// What is launched: `FUNCTOR_NODE`, else `node`. Kept as given, not
    /// swapped for `path`: it may be a wrapper script or an upgraded symlink.
    command: String,
    /// The executable that turned out to be (`process.execPath`).
    path: String,
    /// `process.version`, e.g. `v22.20.0`.
    version: String,
}

/// Start the code runner in `program`, only for the path and version it reports
/// (or the version it refuses).
async fn probe_node(program: String, timeout: Duration) -> Result<NodeRuntime, String> {
    let mut child = spawn_node_child(&program)?;
    let stderr_tail = Arc::default();
    let mut stderr = drain_into(child.stderr.take().expect("piped"), Arc::clone(&stderr_tail), None);
    let mut stdout = BufReader::new(child.stdout.take().expect("piped"));
    let answer = tokio::time::timeout(timeout, read_node_message(&mut stdout)).await;
    if matches!(answer, Ok(Ok(None) | Err(_))) {
        // Its last words.
        let _ = tokio::time::timeout(Duration::from_millis(500), &mut stderr).await;
    }
    stderr.abort();
    let why = match answer {
        Ok(Ok(Some(NodeMessage::Ready { node_version, node_path }))) => {
            return Ok(NodeRuntime { command: program, path: node_path, version: node_version })
        }
        Ok(Ok(Some(NodeMessage::Fatal { error }))) => {
            return Err(format!("Node.js executable {program:?} cannot be used: {error}"))
        }
        Err(_) => format!("did not start within {timeout:?}."),
        Ok(answer) => {
            format!("did not start as Node.js 20 or newer. {}", answer.err().unwrap_or_default())
        }
    };
    let stderr = tail(&stderr_tail);
    Err(format!("Node.js executable {program:?} {why}\n{NODE_FIX}\n{}", stderr.trim()).trim_end().into())
}

const NODE_FIX: &str = "Install Node.js 20 or newer, or set FUNCTOR_NODE to its executable and \
restart `functor mcp`.";

fn node_launch_error(program: impl AsRef<Path>, error: &io::Error) -> String {
    let program = program.as_ref();
    if error.kind() == io::ErrorKind::NotFound {
        format!(
            "run_game_code_unsafe requires Node.js 20 or newer, but {program:?} was not found. \
{NODE_FIX}"
        )
    } else {
        format!(
            "could not start Node.js executable {program:?} for run_game_code_unsafe: {error}. \
{NODE_FIX}"
        )
    }
}

fn spawn_node_child(program: impl AsRef<Path>) -> Result<Child, String> {
    let program = program.as_ref();
    Command::new(program)
        .env_remove(super::mcp_http::TOKEN_ENV)
        .env_remove(super::mcp_app::APP_TOKEN_ENV)
        .arg("--input-type=module")
        .arg("--eval")
        .arg(NODE_RUNNER_SOURCE)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| node_launch_error(program, &error))
}

async fn terminate_node_child(child: &mut Child) -> Result<(), String> {
    terminate_child(child, "Node child", NODE_CHILD_SHUTDOWN_TIMEOUT).await
}

async fn terminate_child(child: &mut Child, label: &str, timeout: Duration) -> Result<(), String> {
    let kill_error = child.start_kill().err();
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(append_optional_error(
            format!("waiting for the {label} failed: {error}"),
            kill_error.map(|error| format!("requesting termination also failed: {error}")),
        )),
        Err(_) => {
            let message = format!(
                "{label} did not exit within {}ms after termination; kill-on-drop remains armed",
                timeout.as_millis()
            );
            Err(append_optional_error(
                message,
                kill_error.map(|error| format!("requesting termination failed: {error}")),
            ))
        }
    }
}

async fn await_code_phase<T>(
    target: &SessionTarget,
    context: &RequestContext<RoleServer>,
    operation_deadline: Instant,
    timeout: Duration,
    phase: &str,
    future: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::pin!(future);
    let closing = wait_until_target_inactive(target);
    tokio::pin!(closing);
    let deadline = tokio::time::sleep_until(tokio::time::Instant::from_std(operation_deadline));
    tokio::pin!(deadline);
    tokio::select! {
        result = &mut future => result,
        _ = context.ct.cancelled() => Err(format!(
            "submitted-code MCP request was cancelled during {phase}"
        )),
        reason = &mut closing => Err(format!("{reason} during {phase}")),
        _ = &mut deadline => Err(format!(
            "submitted code exceeded its {}ms wall-clock timeout during {phase}",
            timeout.as_millis()
        )),
    }
}

async fn wait_until_target_inactive(target: &SessionTarget) -> String {
    loop {
        if target.quarantined.load(Ordering::Acquire) {
            return format!(
                "submitted-code operation against {} became quarantined",
                target.url
            );
        }
        if target.closing.load(Ordering::Acquire) {
            return format!(
                "submitted-code operation against {} was interrupted because the session is stopping",
                target.url
            );
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn append_optional_error(mut cause: String, error: Option<String>) -> String {
    if let Some(error) = error {
        cause.push_str("; ");
        cause.push_str(&error);
    }
    cause
}

fn append_code_failure(output: &mut NodeCodeOutput, cause: String) {
    match &mut output.failure {
        Some(failure) => {
            failure.push_str("; ");
            failure.push_str(&cause);
        }
        None => output.failure = Some(cause),
    }
}

async fn read_node_message<R>(reader: &mut R) -> Result<Option<NodeMessage>, String>
where
    R: AsyncBufRead + Unpin,
{
    let line = match read_bounded_line(
        reader,
        MAX_NODE_PROTOCOL_LINE_BYTES,
        "Node child protocol line",
    )
    .await?
    {
        Some(line) => line,
        None => return Ok(None),
    };
    serde_json::from_slice(&line)
        .map(Some)
        .map_err(|error| format!("Node child sent invalid protocol JSON: {error}"))
}

async fn read_bounded_line<R>(
    reader: &mut R,
    limit: usize,
    cap_name: &str,
) -> Result<Option<Vec<u8>>, String>
where
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|error| format!("reading {cap_name} failed: {error}"))?;
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(format!("{cap_name} ended without a newline"))
            };
        }
        match available.iter().position(|byte| *byte == b'\n') {
            Some(index) => {
                extend_bounded(&mut line, &available[..index], limit, cap_name)?;
                reader.consume(index + 1);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(line));
            }
            None => {
                let consumed = available.len();
                extend_bounded(&mut line, available, limit, cap_name)?;
                reader.consume(consumed);
            }
        }
    }
}

async fn write_node_message<W>(writer: &mut W, value: &Value) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    let line = serialize_json_bounded(value, MAX_NODE_PROTOCOL_LINE_BYTES, "Node parent message")?;
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|error| format!("writing to Node child failed: {error}"))?;
    writer
        .write_all(b"\n")
        .await
        .map_err(|error| format!("writing to Node child failed: {error}"))?;
    writer
        .flush()
        .await
        .map_err(|error| format!("flushing Node child stdin failed: {error}"))
}

fn node_message_kind(message: &NodeMessage) -> &'static str {
    match message {
        NodeMessage::Ready { .. } => "ready",
        NodeMessage::Call { .. } => "call",
        NodeMessage::SpanBegin { .. } => "span_begin",
        NodeMessage::SpanEnd { .. } => "span_end",
        NodeMessage::Log { .. } => "log",
        NodeMessage::Complete { .. } => "complete",
        NodeMessage::Fatal { .. } => "fatal",
    }
}

fn require_arity(method: &str, args: &[Value], expected: usize) -> Result<(), String> {
    require_arity_range(method, args, expected, expected)
}

fn require_arity_range(
    method: &str,
    args: &[Value],
    minimum: usize,
    maximum: usize,
) -> Result<(), String> {
    if (minimum..=maximum).contains(&args.len()) {
        Ok(())
    } else if minimum == maximum {
        Err(format!(
            "{method} expects {minimum} argument(s), got {}",
            args.len()
        ))
    } else {
        Err(format!(
            "{method} expects between {minimum} and {maximum} arguments, got {}",
            args.len()
        ))
    }
}

fn string_arg(method: &str, args: &[Value], index: usize) -> Result<String, String> {
    args.get(index)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{method} argument {} must be a string", index + 1))
}

fn bool_arg(method: &str, args: &[Value], index: usize) -> Result<bool, String> {
    args.get(index)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{method} argument {} must be a boolean", index + 1))
}

fn finite_f64_arg(method: &str, args: &[Value], index: usize) -> Result<f64, String> {
    args.get(index)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{method} argument {} must be a finite number", index + 1))
}

fn positive_f64_arg(method: &str, args: &[Value], index: usize) -> Result<f64, String> {
    let value = finite_f64_arg(method, args, index)?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(format!(
            "{method} argument {} must be positive, got {value}",
            index + 1
        ))
    }
}

fn u64_arg(method: &str, args: &[Value], index: usize) -> Result<u64, String> {
    args.get(index).and_then(Value::as_u64).ok_or_else(|| {
        format!(
            "{method} argument {} must be a non-negative integer",
            index + 1
        )
    })
}

fn u32_arg(method: &str, args: &[Value], index: usize) -> Result<u32, String> {
    u32::try_from(u64_arg(method, args, index)?)
        .map_err(|_| format!("{method} argument {} exceeds u32", index + 1))
}

fn validate_touch_phase(phase: &str) -> Result<(), String> {
    match phase {
        "begin" | "move" | "end" | "cancel" => Ok(()),
        _ => Err(format!(
            "unknown touch phase {phase:?}; expected begin, move, end, or cancel"
        )),
    }
}

fn i32_arg(method: &str, args: &[Value], index: usize) -> Result<i32, String> {
    let value = args
        .get(index)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{method} argument {} must be an integer", index + 1))?;
    i32::try_from(value).map_err(|_| format!("{method} argument {} exceeds i32", index + 1))
}

fn validate_key(key: &str) -> Result<(), String> {
    Key::from_name(key).map(|_| ()).ok_or_else(|| {
        format!(
            "unknown key {key:?}; expected A-Z, Up/Down/Left/Right, Space, Enter, Escape, or 0-9"
        )
    })
}

fn mouse_button_arg(method: &str, args: &[Value], index: usize) -> Result<String, String> {
    let button = string_arg(method, args, index)?;
    match button.to_ascii_lowercase().as_str() {
        "left" | "right" | "middle" => Ok(button.to_ascii_lowercase()),
        _ => Err(format!(
            "{method} argument {} must be left, right, or middle",
            index + 1
        )),
    }
}

fn track_input_command(
    command: &Value,
    input_restore: &mut CodeInputRestore,
) -> Result<(), String> {
    let kind = command
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| "input command must be an object with a string `type`".to_string())?;
    match kind {
        "key" => {
            let key = command
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| "key input requires a string `key`".to_string())?;
            validate_key(key)?;
            if !command.get("down").is_some_and(Value::is_boolean) {
                return Err("key input requires a boolean `down`".into());
            }
            input_restore.touch_key(key);
        }
        "mouse_button" => {
            let button = command
                .get("button")
                .and_then(Value::as_str)
                .ok_or_else(|| "mouse_button input requires a string `button`".to_string())?;
            match button.to_ascii_lowercase().as_str() {
                "left" | "right" | "middle" => {}
                _ => {
                    return Err("mouse_button input `button` must be left, right, or middle".into())
                }
            }
            if !command.get("down").is_some_and(Value::is_boolean) {
                return Err("mouse_button input requires a boolean `down`".into());
            }
            input_restore.touch_mouse_button(button);
        }
        "touch" => {
            let phase = command
                .get("phase")
                .and_then(Value::as_str)
                .ok_or_else(|| "touch input requires a string `phase`".to_string())?;
            validate_touch_phase(phase)?;
            let id = command
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
                .ok_or_else(|| "touch input requires a non-negative integer `id`".to_string())?;
            input_restore.touch_contact(id);
        }
        _ => {}
    }
    Ok(())
}

/// Validate the `dts` / `frames` a step tool was given, defaulted. One copy for
/// `step` and `step_all` so the two cannot drift on what they accept.
fn step_args(tool: &str, dts: Option<f64>, frames: Option<u32>) -> Result<(f64, u32), String> {
    let frames = frames.unwrap_or(1);
    if !(1..=MAX_STEP_FRAMES).contains(&frames) {
        return Err(format!(
            "{tool} frames must be between 1 and {MAX_STEP_FRAMES}; got {frames}"
        ));
    }
    let dts = dts.unwrap_or(0.016);
    if !dts.is_finite() || dts <= 0.0 {
        return Err(format!(
            "{tool} dts must be a finite positive number; got {dts}"
        ));
    }
    Ok((dts, frames))
}

fn summarize_state(state: &Value) -> Value {
    serde_json::json!({
        "frame": state.get("frame").cloned().unwrap_or(Value::Null),
        "tts": state.get("tts").cloned().unwrap_or(Value::Null),
        "pending_steps": state.get("pending_steps").cloned().unwrap_or(Value::Null),
        // The networked facts (protocol v10): `frame` alone cannot say whether
        // anything landed on a session a peer can write to.
        "model_revision": state.get("model_revision").cloned().unwrap_or(Value::Null),
        "pending_net": state.get("pending_net").cloned().unwrap_or(Value::Null),
        "held_keys": state.pointer("/input/held_keys").cloned().unwrap_or(Value::Null),
        "model_bytes": json_encoded_len(state.get("model").unwrap_or(&Value::Null)).unwrap_or(0),
    })
}

fn compact_final_state_summary(state: &Value) -> Result<Value, String> {
    let model_json_bytes = json_encoded_len(state.get("model").unwrap_or(&Value::Null))?;
    let mut held_mouse_buttons: Vec<&str> = state
        .pointer("/input/mouse/buttons")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|buttons| buttons.iter())
        .filter_map(|(button, held)| {
            held.as_bool()
                .is_some_and(|held| held)
                .then_some(button.as_str())
        })
        .collect();
    held_mouse_buttons.sort_unstable();

    let mut summary = serde_json::json!({
        "frame": state.get("frame").cloned().unwrap_or(Value::Null),
        "tts": state.get("tts").cloned().unwrap_or(Value::Null),
        "pending_steps": state.get("pending_steps").cloned().unwrap_or(Value::Null),
        "held_keys": state.pointer("/input/held_keys").cloned().unwrap_or(Value::Null),
        "held_mouse_buttons": held_mouse_buttons,
        "model_json_bytes": model_json_bytes,
    });
    // Some future/attached runtimes may expose this clock fact directly.
    // Current protocol versions do not, so never infer it from pending work.
    if let Some(paused) = state.get("paused").filter(|value| value.is_boolean()) {
        summary
            .as_object_mut()
            .expect("compact state summary is an object")
            .insert("paused".into(), paused.clone());
    }
    Ok(summary)
}

fn retain_final_snapshot(
    output: &mut NodeCodeOutput,
    state: Value,
    include_final_state: bool,
) -> Result<(), String> {
    if include_final_state {
        output.output_budget.retain_json(&state)?;
        output.final_state = Some(state);
    } else {
        let summary = compact_final_state_summary(&state)?;
        output.output_budget.retain_json(&summary)?;
        output.final_state_summary = Some(summary);
    }
    Ok(())
}

fn summarize_value(value: &Value) -> Value {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => value.clone(),
        Value::Array(items) => serde_json::json!({
            "type": "array",
            "length": items.len(),
            "json_bytes": json_encoded_len(value).unwrap_or(usize::MAX),
        }),
        Value::Object(fields) => serde_json::json!({
            "type": "object",
            "keys": fields.len(),
            "json_bytes": json_encoded_len(value).unwrap_or(usize::MAX),
        }),
    }
}

fn summarize_sdk_args(method: &str, args: &[Value]) -> Value {
    match method {
        "reloadSource" => serde_json::json!({
            "source_bytes": args.first().and_then(Value::as_str).map(str::len),
        }),
        "reloadProject" | "loadProject" => serde_json::json!({
            "project_json_bytes": args.first().and_then(|value| json_encoded_len(value).ok()),
        }),
        "reloadAsset" => serde_json::json!({
            "path": args.first().cloned().unwrap_or(Value::Null),
            "base64_bytes": args.get(1).and_then(Value::as_str).map(str::len),
        }),
        _ => Value::Array(args.to_vec()),
    }
}

fn truncate_chars(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut boundary = limit;
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
    text.push('…');
    text
}

/// Run image work off the async executor.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("image work failed: {error}"))?
}

impl SceneSummaryOptions {
    fn path(&self, summary: bool) -> Option<String> {
        summary_path("/scene/summary", summary, &[("kind", &self.kinds)], self.limit)
    }
}

impl PhysicsOptions {
    fn path(&self) -> String {
        summary_path("/physics", true, &[("tag", &self.tags)], self.limit).unwrap_or_default()
    }
}

impl UiOptions {
    fn path(&self) -> String {
        summary_path("/ui", true, &[("kind", &self.kinds)], self.limit).unwrap_or_default()
    }
}

impl TraceSummaryOptions {
    fn path(&self, summary: bool) -> Option<String> {
        summary_path("/trace/summary", summary, &[("entry", &self.entries), ("fields", &self.fields)], self.limit)
    }
}

/// The path and query of a bounded read, or `None` when neither `summary` nor
/// an option asks for one.
fn summary_path(
    route: &str,
    summary: bool,
    lists: &[(&str, &Option<Vec<String>>)],
    limit: Option<u32>,
) -> Option<String> {
    let asked = summary || limit.is_some() || lists.iter().any(|(_, names)| names.is_some());
    let mut query = Vec::new();
    for (key, names) in lists {
        if let Some(names) = names.as_ref().filter(|names| !names.is_empty()) {
            query.push(format!("{key}={}", names.iter().map(|name| percent_encode(name)).collect::<Vec<_>>().join(",")));
        }
    }
    if let Some(limit) = limit {
        query.push(format!("limit={limit}"));
    }
    asked.then(|| if query.is_empty() { route.to_string() } else { format!("{route}?{}", query.join("&")) })
}

/// A submitted-code call's options object, which may hold only `keys`; `{}`
/// when it is left out.
fn sdk_options<T: Default + serde::de::DeserializeOwned>(
    method: &str,
    keys: &[&str],
    options: Option<&Value>,
) -> Result<T, String> {
    let Some(options) = options else { return Ok(T::default()) };
    let unknown = options.as_object().and_then(|options| options.keys().find(|key| !keys.contains(&key.as_str())));
    if let Some(key) = unknown {
        return Err(format!("{method} has no option `{key}`: it takes {}", keys.join(", ")));
    }
    T::deserialize(options).map_err(|error| format!("{method} options: {error}"))
}

/// A `POST /capture` answer.
#[derive(Debug)]
struct Picture {
    png: Vec<u8>,
    /// The game frame shown; a runtime before protocol v70 names none.
    frame: Option<u64>,
    step_error: Option<String>,
}

/// A picture a code run captured.
struct CodeCapture {
    png: Vec<u8>,
    frame: Option<u64>,
    label: Option<String>,
}

impl CodeCapture {
    fn metadata(&self, content_index: usize) -> Value {
        let mut metadata = picture_metadata(self.frame, self.label.as_deref());
        metadata["content_index"] = content_index.into();
        metadata["mime_type"] = "image/png".into();
        metadata["bytes"] = self.png.len().into();
        metadata
    }
}

/// `{frame?, label?}`: what a picture shows and what the caller calls it.
fn picture_metadata(frame: Option<u64>, label: Option<&str>) -> Value {
    let mut metadata = serde_json::json!({});
    if let Some(frame) = frame {
        metadata["frame"] = frame.into();
    }
    if let Some(label) = label {
        metadata["label"] = label.into();
    }
    metadata
}

const MAX_CAPTURE_LABEL: usize = 64;

/// `label` made safe for a file name: runs of anything but letters, digits,
/// `.`, `_` and `-` become one `-` (`"boss: phase 2"` → `boss-phase-2`).
fn capture_label(label: &str) -> Result<String, String> {
    let mut safe = String::new();
    for c in label.chars() {
        if safe.len() == MAX_CAPTURE_LABEL {
            break;
        }
        match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => safe.push(c),
            // Never first: no hidden files, options or `..`.
            '.' if !safe.is_empty() && !safe.ends_with('.') => safe.push('.'),
            _ if !safe.is_empty() && !safe.ends_with('-') => safe.push('-'),
            _ => {}
        }
    }
    safe.truncate(safe.trim_end_matches(['-', '.']).len());
    if safe.is_empty() {
        return Err(format!("capture label {:?} has no letters or digits", truncate_chars(label.to_string(), 64)));
    }
    Ok(safe)
}

/// `game.capture({ frame, label })`'s options.
fn capture_options(options: Option<&Value>) -> Result<(Option<u64>, Option<String>), String> {
    let Some(options) = options else { return Ok((None, None)) };
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Options {
        frame: Option<u64>,
        label: Option<String>,
    }
    let options = Options::deserialize(options)
        .map_err(|error| format!("capture options are {{ frame, label }}: {error}"))?;
    Ok((options.frame, options.label.as_deref().map(capture_label).transpose()?))
}

/// The latest `invariant` failure's frame and the oldest recorded frame, if
/// seeking can show that failure.
fn failure_to_redraw(state: &Value) -> Result<(u64, u64), String> {
    let failure = &state["invariant"];
    let Some(failing) = failure["frame"].as_u64() else {
        return Err("no `invariant` failure: `/state` has no `invariant` field".to_string());
    };
    if failure["recorded"] != true {
        return Err(format!(
            "no recorded step holds this failure (input while paused, or a failing `init`): \
frame {failing} is only the frame that was shown. If it is still on screen, `capture_frame` shows it"
        ));
    }
    let recorded = &state["clock"]["recorded"];
    match (recorded["oldest"].as_u64(), recorded["newest"].as_u64()) {
        (Some(oldest), Some(newest)) if (oldest..=newest).contains(&failing) => {
            Ok((failing, oldest))
        }
        _ => Err(format!(
            "the invariant failed at frame {failing}, outside the recorded window {recorded}"
        )),
    }
}

fn ensure_operation_active(
    target: &SessionTarget,
    operation_deadline: Instant,
) -> Result<(), String> {
    if target.quarantined.load(Ordering::Acquire) {
        return Err(format!(
            "runtime at {} is quarantined because abort cleanup could not be confirmed",
            target.url
        ));
    }
    if target.closing.load(Ordering::Acquire) {
        return Err(format!(
            "session at {} is stopping; operation ended at a safe boundary",
            target.url
        ));
    }
    if Instant::now() >= operation_deadline {
        return Err(format!(
            "operation exceeded its {}s wall-clock deadline; split long step batches or code runs",
            OPERATION_TOTAL_TIMEOUT.as_secs()
        ));
    }
    Ok(())
}

async fn acquire_target_operation(
    target: &SessionTarget,
    cancelled: impl Future<Output = ()>,
) -> Result<tokio::sync::OwnedMutexGuard<()>, String> {
    if target.quarantined.load(Ordering::Acquire) {
        return Err(format!(
            "runtime at {} is quarantined because abort cleanup could not be confirmed",
            target.url
        ));
    }
    if target.closing.load(Ordering::Acquire) {
        return Err(format!(
            "session at {} is stopping; no new operation can start",
            target.url
        ));
    }
    let gate = target.operation_gate.clone();
    tokio::pin!(cancelled);
    let guard = tokio::select! {
        biased;
        _ = &mut cancelled => {
            return Err(format!(
                "request for session at {} was cancelled before its operation began",
                target.url
            ));
        }
        guard = gate.lock_owned() => guard,
    };
    // Stop can mark this cloned target while it waits. Holding the gate here
    // proves no runtime operation is active, but it must still reject rather
    // than issue I/O behind the stop boundary.
    if target.quarantined.load(Ordering::Acquire) {
        return Err(format!(
            "runtime at {} became quarantined while the operation waited; queued operation did not run",
            target.url
        ));
    }
    if target.closing.load(Ordering::Acquire) {
        return Err(format!(
            "session at {} is stopping; queued operation did not run",
            target.url
        ));
    }
    Ok(guard)
}

#[tool_handler(
    router = self.router(),
    name = "functor",
    instructions = "Drive Functor games over their debug runtime. Launch or attach to a game \
(launch_game / connect_game). For trusted local multi-step automation, prefer \
`run_game_code_unsafe` when it is listed: it runs a Playwright-style JavaScript function against an injected \
`game` SDK in a Node.js child process, returning its value, SDK-call trace, logs, and captures. \
It is explicitly RCE-equivalent local code, not a security sandbox. For one-off operations or \
clients without Node.js, observe with get_state (read model), get_scene, get_trace, or \
capture_frame, and drive with pause, send_input, step, resume, rewind, or reload_source. The \
lower-level deterministic \
loop is pause → send_input → step → get_state: while the \
clock is pinned nothing advances on its own, and injected input is level state that holds \
across steps. Mutating calls on one session share an async operation gate: overlaps WAIT \
and then run without interleaving (waiter order is unspecified); exact normalized URL \
aliases share the gate, while different URLs remain independent. \
language_guide teaches the LANGUAGE (Functor Lang is not F#/OCaml — read it \
before writing any .fun) and api_reference searches the engine's prelude API; neither needs \
a session, so both answer before anything is launched. A game can also be AUTHORED \
here with no filesystem of your own: launch_game with inline `files` runs source that has \
no home, reload_source edits it live, and save_project writes what the runtime is actually \
running to a directory. init_game scaffolds a starter project on disk instead."
)]
impl ServerHandler for FunctorMcp {}

impl Default for FunctorMcp {
    fn default() -> Self {
        Self::new()
    }
}

/// One API-reference item that matched a search, with the rank that decides
/// how prominently it is reported.
#[derive(Debug)]
struct ApiHit<'a> {
    item: &'a ApiItem,
    /// 0 = the item's own name, 1 = its qualified path, 2 = its signature,
    /// 3 = its prose.
    rank: u8,
}

/// The orienting hint every API teaching error ends with.
fn modules_hint(reference: &ApiReference) -> String {
    format!(
        "The prelude modules are {}.",
        reference
            .modules
            .iter()
            .map(|module| module.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Rank an item against an already-lowercased needle, or `None` if it misses.
fn rank_api_item(needle: &str, item: &ApiItem) -> Option<u8> {
    if item.name.eq_ignore_ascii_case(needle) || item.qualified_name.eq_ignore_ascii_case(needle) {
        return Some(0);
    }
    if item.qualified_name.to_lowercase().contains(needle) {
        return Some(1);
    }
    if item.declaration.to_lowercase().contains(needle) {
        return Some(2);
    }
    item.docs
        .as_deref()
        .is_some_and(|docs| docs.to_lowercase().contains(needle))
        .then_some(3)
}

/// Search the reference, best matches first. `Err` is a teaching message: an
/// unknown module, or a search with nothing to go on.
fn search_api<'a>(
    reference: &'a ApiReference,
    query: &str,
    module: Option<&str>,
) -> Result<Vec<ApiHit<'a>>, String> {
    let wanted = module.map(str::trim);
    let modules = match wanted {
        // A blank module is a client bug, not "no filter": answering it from
        // the whole prelude would silently widen the scope that was asked for.
        Some(wanted) => vec![reference
            .modules
            .iter()
            .find(|module| module.name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| format!("unknown module {wanted:?}. {}", modules_hint(reference)))?],
        None => reference.modules.iter().collect(),
    };
    let needle = query.trim().to_lowercase();
    if needle.is_empty() && wanted.is_none() {
        return Err(format!(
            "give a query to search for, or a module to list. {}",
            modules_hint(reference)
        ));
    }
    let mut hits: Vec<ApiHit> = modules
        .into_iter()
        .flat_map(|module| module.items.iter())
        .filter_map(|item| {
            let rank = if needle.is_empty() {
                Some(1)
            } else {
                rank_api_item(&needle, item)
            };
            rank.map(|rank| ApiHit { item, rank })
        })
        .collect();
    // A stable sort keeps the prelude's own order within a rank, which is how
    // the module-browse listing reads best.
    hits.sort_by_key(|hit| hit.rank);
    Ok(hits)
}

/// Render matches as compact text: qualified name at column 0, then the
/// signature and the prose indented under it — a record type's signature spans
/// several lines, so every line is indented or the shape would be ambiguous.
fn render_api_hits(hits: &[ApiHit], limit: Option<usize>) -> String {
    let shown = limit.unwrap_or(hits.len());
    let mut out = String::new();
    for hit in hits.iter().take(shown) {
        out.push_str(&hit.item.qualified_name);
        out.push('\n');
        let prose = hit.item.docs.as_deref().unwrap_or("");
        for line in hit.item.declaration.lines().chain(prose.lines()) {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }
    if hits.len() > shown {
        out.push_str(&format!(
            "({shown} of {} matches shown — narrow with a more specific query)\n",
            hits.len()
        ));
    }
    out
}

/// One addressable part of the language guide: a markdown heading plus the
/// text under it, stopping at the NEXT heading of any level. Sections are
/// derived from the skill's own headings, never hand-listed, so a restructured
/// skill re-sections itself.
///
/// A subsection is therefore addressed in its own right rather than also
/// living inside its parent (the prelude section alone is tens of kilobytes —
/// carrying its subsections would make one call most of the guide), and a
/// parent that has any says so in a `Continues in:` line.
#[derive(Debug)]
struct GuideSection<'a> {
    /// 2 for `##`, 3 for `###`.
    level: usize,
    slug: String,
    /// The heading line and its body, verbatim.
    text: &'a str,
}

/// Drop the skill's YAML front matter, which is loader metadata rather than
/// language documentation. CRLF is handled because a Windows checkout of a
/// `.md` is not pinned to LF, and leaking the metadata is silent.
fn strip_front_matter(guide: &str) -> &str {
    let Some(rest) = guide
        .strip_prefix("---\n")
        .or_else(|| guide.strip_prefix("---\r\n"))
    else {
        return guide;
    };
    ["\n---\n", "\n---\r\n"]
        .iter()
        .find_map(|delimiter| Some(&rest[rest.find(delimiter)? + delimiter.len()..]))
        .unwrap_or(guide)
}

/// The heading level of a line, for the levels this tool addresses.
fn heading_level(line: &str) -> Option<usize> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    (matches!(level, 2 | 3) && line.as_bytes().get(level) == Some(&b' ')).then_some(level)
}

/// A heading's stable name: lowercase, non-alphanumerics collapsed to `-`.
fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

/// Split the guide into the text before its first heading and its sections,
/// in document order.
fn guide_sections(guide: &str) -> (&str, Vec<GuideSection<'_>>) {
    let body = strip_front_matter(guide);
    // (offset, level, title) per heading. Fenced code blocks are skipped: a
    // shell comment in an example is not a section. A fence is recognized at
    // column 0 only, as every fence in the guide is written.
    let mut headings: Vec<(usize, usize, &str)> = Vec::new();
    let mut fenced = false;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if trimmed.starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            if let Some(level) = heading_level(trimmed) {
                headings.push((offset, level, trimmed[level + 1..].trim()));
            }
        }
        offset += line.len();
    }
    let intro = headings
        .first()
        .map_or(body, |(start, _, _)| &body[..*start]);
    let sections = headings
        .iter()
        .enumerate()
        .map(|(index, &(start, level, title))| {
            let end = headings
                .get(index + 1)
                .map_or(body.len(), |(next_start, _, _)| *next_start);
            GuideSection {
                level,
                slug: slugify(title),
                text: body[start..end].trim_end(),
            }
        })
        .collect();
    (intro, sections)
}

/// A section's one-line summary: its first sentence of prose, code blocks
/// skipped. The guide is hard-wrapped, so lines are joined until one ends a
/// sentence rather than reported as they are broken.
fn guide_summary(section: &GuideSection) -> String {
    let mut fenced = false;
    let mut summary = String::new();
    for line in section.text.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced || trimmed.is_empty() {
            continue;
        }
        if !summary.is_empty() {
            summary.push(' ');
        }
        summary.push_str(trimmed.trim_start_matches(['-', '*', ' ']));
        if summary.ends_with('.') || summary.chars().count() >= 100 {
            break;
        }
    }
    let summary = summary.replace("**", "").replace('`', "");
    match summary.char_indices().nth(120) {
        Some((cut, _)) => format!("{}…", summary[..cut].trim_end()),
        None => summary,
    }
}

/// The guide's front page: what it is, the quick facts every caller needs
/// before writing a line of Functor Lang, and the sections it can ask for.
fn render_guide_contents(intro: &str, sections: &[GuideSection]) -> String {
    let mut out = String::from(
        "The Functor Lang language guide (the `functor-lang` skill, verbatim — the source of \
truth for the language). Call language_guide again with `section` for a section's full \
text; `api_reference` covers the prelude API instead.\n\n",
    );
    out.push_str(intro.trim());
    out.push_str("\n\n");
    if let Some(facts) = sections
        .iter()
        .find(|section| section.slug.starts_with(QUICK_FACTS_SLUG))
    {
        out.push_str(facts.text);
        out.push_str("\n\n");
    }
    out.push_str("## Sections\n\n");
    for section in sections {
        let indent = "  ".repeat(section.level - 2);
        let lines = section.text.lines().count();
        out.push_str(&format!(
            "{indent}- {} ({lines} lines) — {}\n",
            section.slug,
            guide_summary(section)
        ));
    }
    out
}

/// One section as served: its text, plus a pointer to the subsections that
/// continue it — without which a truncation at a `###` heading reads like the
/// end of the topic.
fn render_guide_section(sections: &[GuideSection], index: usize) -> String {
    let section = &sections[index];
    let children: Vec<&str> = sections[index + 1..]
        .iter()
        .take_while(|next| next.level > section.level)
        .map(|next| next.slug.as_str())
        .collect();
    match children.is_empty() {
        true => section.text.to_string(),
        false => format!(
            "{}\n\nContinues in: {}\n",
            section.text,
            children.join(", ")
        ),
    }
}

/// Look a section up by slug, or by a unique fragment of one — an agent
/// naturally asks for "syntax" or "the game contract". `Err` is a teaching
/// message naming what it could have asked for.
fn find_guide_section(sections: &[GuideSection], wanted: &str) -> Result<usize, String> {
    let needle = slugify(wanted);
    let unknown = || {
        format!(
            "unknown guide section {wanted:?}. The sections are {}.",
            join_slugs(sections.iter())
        )
    };
    if needle.is_empty() {
        return Err(unknown());
    }
    if let Some(exact) = sections.iter().position(|section| section.slug == needle) {
        return Ok(exact);
    }
    let matches: Vec<usize> = sections
        .iter()
        .enumerate()
        .filter(|(_, section)| section.slug.contains(&needle))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err(unknown()),
        several => Err(format!(
            "{wanted:?} matches several guide sections: {}. Name one exactly.",
            join_slugs(several.iter().map(|index| &sections[*index]))
        )),
    }
}

/// Name a set of sections the way every teaching error here does.
fn join_slugs<'a>(sections: impl Iterator<Item = &'a GuideSection<'a>>) -> String {
    sections
        .map(|section| section.slug.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A path for display: absolute where the filesystem can say so, and the
/// path as given otherwise (a directory that no longer exists, say).
fn absolute(dir: &std::path::Path) -> String {
    std::fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .display()
        .to_string()
}

/// The `functor.json` a project needs to be launchable, for a pushed file set
/// that carries none. Named entries are a project-file concern; an inline
/// project is by construction the single-entry case.
fn synthesized_manifest(entry: &str) -> String {
    serde_json::json!({ "language": "functor-lang", "entry": entry }).to_string()
}

/// A pushed file's path must name a file INSIDE the project directory: these
/// paths become real writes, and the file set arrives over the wire.
fn check_project_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("a project file needs a path".to_string());
    }
    if path.contains('\\') {
        return Err(format!("{path:?} must use forward slashes"));
    }
    if path.starts_with('/') || path.contains(':') {
        return Err(format!("{path:?} must be a project-relative path"));
    }
    if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(format!(
            "{path:?} must not contain empty, `.` or `..` segments"
        ));
    }
    Ok(())
}

/// The entry module of a file set: the first `.fun`. `functor.json` may travel
/// with the sources, so "the first file" is not enough on its own.
fn entry_of(files: &[(String, String)]) -> Result<&str, String> {
    for (path, _) in files {
        check_project_path(path)?;
    }
    files
        .iter()
        .map(|(path, _)| path.as_str())
        .find(|path| path.ends_with(".fun"))
        .ok_or_else(|| "a project needs at least one .fun file (the entry, first)".to_string())
}

/// The complete file set to write for an inline `launch_game`: the caller's
/// files, plus the manifest the runtime's load path requires when they did
/// not supply one.
fn scratch_project_files(files: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let entry = entry_of(files)?.to_string();
    let mut files = files.to_vec();
    if !files.iter().any(|(path, _)| path == "functor.json") {
        files.push(("functor.json".to_string(), synthesized_manifest(&entry)));
    }
    Ok(files)
}

/// Write a project's files into `dir`, creating it (and any subdirectories the
/// paths name).
fn write_project_files(dir: &std::path::Path, files: &[(String, String)]) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    for (path, source) in files {
        check_project_path(path)?;
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(&target, source)
            .map_err(|error| format!("could not write {}: {error}", target.display()))?;
    }
    Ok(())
}

/// The project files already in `dir` — its manifest and modules, sorted.
/// Anything else there (a README, assets) is not this tool's business.
fn existing_project_files(dir: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name == "functor.json" || name.ends_with(".fun") || name.ends_with(".funi"))
        .collect();
    found.sort();
    found
}

/// What a `functor.json` DECLARES, as sorted `(role, file)` pairs: the single
/// `entry` form as one nameless role, and every `entries` value (both the plain
/// `"client.fun"` form and the same-file `{ "file": …, "module": … }` one).
/// `None` means the text is not a manifest this can reason about.
///
/// The ROLE names matter as much as the files: a same-file multiplayer project
/// declares `client` and `server` against ONE `game.fun`, so comparing files
/// alone cannot tell it apart from a single-entry project on the same file —
/// which is exactly the corruption this exists to catch. An unknown/extra key
/// is not this function's business: the manifest is written verbatim and the
/// loader owns its own validation.
fn manifest_entries(manifest: &str) -> Option<Vec<(String, String)>> {
    let json: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let object = json.as_object()?;
    let mut declared = match (object.get("entry"), object.get("entries")) {
        // Both is what the loader calls Conflicting — not a manifest to reason
        // about. Reading it as "entry wins" would validate against a shape the
        // project could never boot.
        (Some(_), Some(_)) => return None,
        (Some(entry), None) => vec![(String::new(), entry.as_str()?.to_string())],
        (None, Some(serde_json::Value::Object(entries))) => entries
            .iter()
            .map(|(role, value)| {
                let file = match value {
                    serde_json::Value::String(file) => file.clone(),
                    serde_json::Value::Object(object) => object.get("file")?.as_str()?.to_string(),
                    _ => return None,
                };
                Some((role.clone(), file))
            })
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    // A set: `entries` is a map, so its declaration order is not part of what
    // the manifest means.
    declared.sort();
    Some(declared)
}

/// Name declared entries the way both teaching errors below do.
fn render_entries(entries: &[(String, String)]) -> String {
    entries
        .iter()
        .map(|(role, file)| {
            if role.is_empty() {
                file.clone()
            } else {
                format!("{role} → {file}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Persist a session's sources into `dir`, returning what was written.
///
/// A directory that already holds a project is refused unless `overwrite` —
/// "it has the same entry file name" is not evidence that it is the same
/// project, since nearly every Functor project's entry is `game.fun`. With
/// `overwrite`, modules this session does NOT have are removed as well:
/// `file = module`, so a leftover sibling would still load and the saved copy
/// would not be the program that ran.
///
/// `manifest` is the `functor.json` the session BOOTED with, when this server
/// launched it. It is written verbatim rather than reconstructed: a multiplayer
/// project's `entries` map cannot be recovered from `GET /project` (which
/// reports modules, not project metadata), and reconstructing it as
/// `{"entry": "game.fun"}` produces a directory that builds green and then runs
/// the wrong role — the failure this argument exists to prevent. A manifest
/// that no longer describes the file set is REFUSED rather than adjusted.
fn save_project_to(
    dir: &std::path::Path,
    files: &[(String, String)],
    manifest: Option<&str>,
    overwrite: bool,
) -> Result<Vec<String>, String> {
    let entry = entry_of(files)?.to_string();
    let existing = existing_project_files(dir);
    if !existing.is_empty() && !overwrite {
        return Err(format!(
            "{} already holds a project ({}) — save to a new directory, or pass \
overwrite: true to replace it",
            dir.display(),
            existing.join(", ")
        ));
    }
    let mut files = files.to_vec();
    // Overwriting a directory that keeps its OWN manifest is the other way to
    // end up with a project that builds and runs the wrong role: the sources
    // become this session's, the manifest stays whoever's it was. Refuse when
    // the two disagree about the entries rather than write the mismatch.
    if let (Some(booted), true) = (
        manifest,
        existing.iter().any(|name| name == "functor.json"),
    ) {
        let there = std::fs::read_to_string(dir.join("functor.json")).unwrap_or_default();
        if let (Some(mine), Some(theirs)) = (manifest_entries(booted), manifest_entries(&there)) {
            if mine != theirs {
                return Err(format!(
                    "{} already holds a functor.json declaring {}, but this session runs {} — \
saving would leave that manifest in place over these sources, which builds and then runs the \
wrong entry. Save to a directory with no functor.json, or fix that one first.",
                    dir.display(),
                    render_entries(&theirs),
                    render_entries(&mine)
                ));
            }
        }
    }
    // The manifest is not part of what the runtime reports, so write one for a
    // project that has none — and never rewrite the one already there, which
    // may declare named entries this session's sources cannot describe.
    if !files.iter().any(|(path, _)| path == "functor.json")
        && !existing.iter().any(|name| name == "functor.json")
    {
        let manifest = match manifest {
            // The session's own manifest: roles, cursor policy, and every other
            // project-level setting survive the save exactly as launched.
            Some(manifest) => {
                if let Some(declared) = manifest_entries(manifest) {
                    let mut missing: Vec<&str> = declared
                        .iter()
                        .map(|(_, file)| file.as_str())
                        .filter(|file| !files.iter().any(|(path, _)| path == file))
                        .collect();
                    missing.dedup();
                    if !missing.is_empty() {
                        return Err(format!(
                            "the session's functor.json declares {} but the running program \
no longer has {} — saving would write a manifest that builds and then fails at run. Save the \
sources to a directory that already holds the right functor.json instead.",
                            render_entries(&declared),
                            missing.join(", ")
                        ));
                    }
                }
                manifest.to_string()
            }
            // An ATTACHED session: nothing on the wire reports the manifest, so
            // the single-entry one is the only honest guess.
            None => synthesized_manifest(&entry),
        };
        files.push(("functor.json".to_string(), manifest));
    }
    write_project_files(dir, &files)?;
    for stale in existing
        .iter()
        .filter(|name| name.ends_with(".fun") || name.ends_with(".funi"))
        .filter(|name| !files.iter().any(|(path, _)| path == *name))
    {
        std::fs::remove_file(dir.join(stale))
            .map_err(|error| format!("could not remove the stale module {stale}: {error}"))?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

/// A `POST /time` body that pins the clock, naming the agent as who paused
/// it (`/state`'s `clock.paused_by`).
fn pinning(mut command: Value) -> String {
    command["by"] = "agent".into();
    command.to_string()
}

/// How a launched runtime's clock starts: `--paused` on frame 0, and the time
/// to pin it to before the launch returns.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LaunchClock {
    paused: bool,
    tts: Option<f64>,
}

/// A launch's `paused` / `tts`. `tts` implies paused: on a running clock the
/// game would tick on wall-clock time before the pin landed, so which state
/// the pin froze would be a race.
fn launch_clock(paused: Option<bool>, tts: Option<f64>) -> Result<LaunchClock, String> {
    // The runtime's clock is an f32: `1e40` would pin it to infinity.
    if let Some(tts) = tts.filter(|&tts| !(tts >= 0.0 && (tts as f32).is_finite())) {
        return Err(format!("tts must be a game time in seconds, 0 or more (got {tts})"));
    }
    if tts.is_some() && paused == Some(false) {
        return Err(
            "tts pins a paused clock, so it needs paused: true (or paused omitted): a running \
clock would tick before the pin landed"
                .to_string(),
        );
    }
    Ok(LaunchClock {
        paused: paused.unwrap_or(false) || tts.is_some(),
        tts,
    })
}

/// The CLI arguments that run one runtime child: the project, its role, and
/// the runner flags the CLI forwards verbatim after `run native`.
fn runtime_args(
    dir: &Path,
    entry: Option<&str>,
    mode_flag: &str,
    paused: bool,
    embedder_net: bool,
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["-d".into(), dir.into()];
    if let Some(entry) = entry {
        args.extend(["--entry".into(), entry.into()]);
    }
    // Port 0: the OS picks, and the child reports it (see `listening_address`).
    args.extend(["run", "native", "--debug-port", "0", mode_flag].map(Into::into));
    if paused {
        args.push("--paused".into());
    }
    if embedder_net {
        // No socket is opened; the drained ConnCommands wait for
        // `GET /net/outbound`.
        args.extend(["--net-transport", "embedder"].map(Into::into));
    }
    args
}

/// The runtime's current time, from a `/state` document. Never defaulted: a
/// silent 0.0 would pin a paused game (or a rewind) to the start of time.
fn tts_of(state: &Value) -> Result<f64, String> {
    state["tts"].as_f64().ok_or_else(|| {
        format!(
            "GET /state did not report a numeric tts (got {})",
            state["tts"]
        )
    })
}

/// Read a response body, turning a non-2xx into a message that carries the
/// runtime's own text — the 400s from `/input`, `/time` and the reload routes
/// are teaching errors, so they must reach the caller verbatim.
async fn read_body(path: &str, response: reqwest::Response) -> Result<String, String> {
    let (status, body) = read_bounded_response(
        response,
        MAX_RUNTIME_TEXT_BYTES,
        "generic runtime text response",
        &format!("{path} response"),
    )
    .await?;
    let body = String::from_utf8(body).map_err(|error| {
        format!("reading the {path} response failed: body is not UTF-8: {error}")
    })?;
    if status.is_success() {
        Ok(body)
    } else {
        Err(format!("{path} → {status}: {body}"))
    }
}

fn output_limit_error(cap_name: &str, used: usize, limit: usize) -> String {
    format!("{cap_name} cap exceeded: used {used} bytes, limit {limit} bytes")
}

fn checked_output_total(
    retained: usize,
    additional: usize,
    limit: usize,
    cap_name: &str,
) -> Result<usize, String> {
    let used = retained
        .checked_add(additional)
        .ok_or_else(|| output_limit_error(cap_name, usize::MAX, limit))?;
    if used > limit {
        Err(output_limit_error(cap_name, used, limit))
    } else {
        Ok(used)
    }
}

/// Append only after proving the retained buffer remains within its cap.
/// A rejected chunk is never copied into `body`.
fn extend_bounded(
    body: &mut Vec<u8>,
    chunk: &[u8],
    limit: usize,
    cap_name: &str,
) -> Result<(), String> {
    let used = body
        .len()
        .checked_add(chunk.len())
        .ok_or_else(|| output_limit_error(cap_name, usize::MAX, limit))?;
    if used > limit {
        return Err(output_limit_error(cap_name, used, limit));
    }
    body.extend_from_slice(chunk);
    Ok(())
}

#[derive(Default)]
struct CountingWriter {
    bytes: usize,
}

impl io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(buf.len())
            .ok_or_else(|| io::Error::other("serialized JSON byte count overflowed"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_encoded_len(value: &Value) -> Result<usize, String> {
    let mut writer = CountingWriter::default();
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| format!("could not account for submitted-code JSON output: {error}"))?;
    Ok(writer.bytes)
}

struct BoundedWriter<'a> {
    body: Vec<u8>,
    limit: usize,
    cap_name: &'a str,
}

impl io::Write for BoundedWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        extend_bounded(&mut self.body, buf, self.limit, self.cap_name).map_err(io::Error::other)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn serialize_json_bounded(value: &Value, limit: usize, cap_name: &str) -> Result<String, String> {
    let mut writer = BoundedWriter {
        body: Vec::new(),
        limit,
        cap_name,
    };
    serde_json::to_writer(&mut writer, value).map_err(|error| error.to_string())?;
    String::from_utf8(writer.body)
        .map_err(|error| format!("serialized submitted-code JSON was not UTF-8: {error}"))
}

fn base64_encoded_len(raw_bytes: usize) -> Result<usize, String> {
    raw_bytes
        .checked_add(2)
        .map(|bytes| bytes / 3)
        .and_then(|groups| groups.checked_mul(4))
        .ok_or_else(|| "base64 encoded capture byte count overflowed".to_string())
}

fn encoded_capture_total(
    capture_lengths: impl IntoIterator<Item = usize>,
    limit: usize,
) -> Result<usize, String> {
    capture_lengths.into_iter().try_fold(0, |retained, raw| {
        checked_output_total(
            retained,
            base64_encoded_len(raw)?,
            limit,
            "submitted-code aggregate encoded MCP image content",
        )
    })
}

fn node_code_summary(output: &NodeCodeOutput) -> Result<String, String> {
    encoded_capture_total(
        output.captures.iter().map(|capture| capture.png.len()),
        MAX_CODE_ENCODED_CAPTURE_BYTES,
    )?;
    let captures: Vec<Value> = output
        .captures
        .iter()
        .enumerate()
        .map(|(index, capture)| capture.metadata(index + 1))
        .collect();
    let ok = output.failure.is_none() && output.code_error.is_none();
    let mut summary = serde_json::json!({
        "ok": ok,
        "unsafe": {
            "rce_equivalent": true,
            "security_sandbox": false,
            "execution": "local_node_child_process",
        },
        "node_version": &output.node_version,
        "calls_executed": output.calls_executed,
        "return_value": &output.return_value,
        "error": &output.failure,
        "code_error": &output.code_error,
        "trace": &output.trace,
        "logs": &output.logs,
        "captures": captures,
        "final_state": &output.final_state,
    });
    // Preserve the default result shape exactly. Compact callers get one
    // additional, explicitly named field while `final_state` remains null.
    if let Some(final_state_summary) = &output.final_state_summary {
        summary
            .as_object_mut()
            .expect("submitted-code summary is an object")
            .insert("final_state_summary".into(), final_state_summary.clone());
    }
    serialize_json_bounded(
        &summary,
        MAX_CODE_TEXT_BYTES,
        "submitted-code aggregate text output",
    )
}

fn node_code_call_result(output: NodeCodeOutput) -> Result<CallToolResult, String> {
    let mut content = Vec::with_capacity(output.captures.len() + 1);
    content.push(ContentBlock::text(node_code_summary(&output)?));
    let ok = output.failure.is_none() && output.code_error.is_none();
    for CodeCapture { png, .. } in output.captures {
        content.push(ContentBlock::image(
            base64::engine::general_purpose::STANDARD.encode(png),
            "image/png",
        ));
    }
    if ok {
        Ok(CallToolResult::success(content))
    } else {
        Ok(CallToolResult::error(content))
    }
}

fn truncate_code_error(mut text: String) -> String {
    if text.len() <= MAX_CODE_TEXT_BYTES {
        return text;
    }
    let used = text.len();
    let suffix = format!(
        "\n… submitted-code error truncated: used {used} bytes, limit {MAX_CODE_TEXT_BYTES} bytes"
    );
    let keep = MAX_CODE_TEXT_BYTES.saturating_sub(suffix.len());
    let mut boundary = keep.min(text.len());
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
    text.push_str(&suffix[..suffix.len().min(MAX_CODE_TEXT_BYTES - text.len())]);
    text
}

/// Read an HTTP response without trusting `Content-Length`: reject an
/// oversized declared length before body allocation, then enforce the same cap
/// as chunks arrive (including chunked responses with no declared length).
async fn read_bounded_response(
    mut response: reqwest::Response,
    limit: usize,
    cap_name: &str,
    context: &str,
) -> Result<(reqwest::StatusCode, Vec<u8>), String> {
    let status = response.status();
    let declared = response.content_length();
    if declared.is_some_and(|used| used > limit as u64) {
        return Err(output_limit_error(
            cap_name,
            declared
                .unwrap_or(u64::MAX)
                .try_into()
                .unwrap_or(usize::MAX),
            limit,
        ));
    }
    let capacity = declared
        .and_then(|bytes| usize::try_from(bytes).ok())
        .unwrap_or(8 * 1024)
        .min(limit);
    let mut body = Vec::with_capacity(capacity);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("reading {context} failed: {error}"))?
    {
        extend_bounded(&mut body, &chunk, limit, cap_name)?;
    }
    Ok((status, body))
}

/// Await `request` to a launching `child` only while the child runs: an exit
/// ends the wait, and an answer that raced it came from the port's next owner.
async fn while_running<T>(
    child: &mut Child,
    request: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let answer = tokio::select! {
        _ = child.wait() => return Err("the runtime exited".into()),
        answer = request => answer,
    };
    match child.try_wait() {
        Ok(None) => answer,
        _ => Err("the runtime exited".into()),
    }
}

/// Accumulate a child's output into a bounded tail buffer, so a launch that
/// never serves can still report why. With `listening`, also send the address
/// of the first `[debug-server] listening on` line.
fn drain_into<R>(
    mut stream: R,
    log: Arc<Mutex<Vec<u8>>>,
    mut listening: Option<tokio::sync::oneshot::Sender<SocketAddr>>,
) -> tokio::task::JoinHandle<()>
where
    R: AsyncReadExt + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut chunk = [0u8; 4096];
        // The current partial line, kept only until the listening line is seen.
        let mut line = Vec::new();
        while let Ok(read) = stream.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            if listening.is_some() {
                for piece in chunk[..read].split_inclusive(|&byte| byte == b'\n') {
                    line.extend_from_slice(piece);
                    // Longer can't be the listening line; don't hold it all.
                    // Cut, it has no newline, so it never parses.
                    line.truncate(LOG_TAIL_BYTES);
                    if !piece.ends_with(b"\n") {
                        continue;
                    }
                    if let Some(address) = listening_address(&String::from_utf8_lossy(&line)) {
                        let _ = listening.take().map(|sender| sender.send(address));
                        break;
                    }
                    line.clear();
                }
            }
            let mut buffer = log.lock().expect("mcp log poisoned");
            buffer.extend_from_slice(&chunk[..read]);
            if buffer.len() > LOG_TAIL_BYTES {
                let excess = buffer.len() - LOG_TAIL_BYTES;
                buffer.drain(..excess);
            }
        }
    })
}

/// The bound address in the runtime's `[debug-server] listening on http://…`
/// line — with `--debug-port 0`, the only place the real port is reported.
fn listening_address(line: &str) -> Option<SocketAddr> {
    line.strip_suffix('\n')?
        .trim_end_matches('\r')
        .strip_prefix("[debug-server] listening on http://")?
        .parse()
        .ok()
        .filter(|address: &SocketAddr| address.ip().is_loopback())
}

fn tail(log: &Arc<Mutex<Vec<u8>>>) -> String {
    String::from_utf8_lossy(&log.lock().expect("mcp log poisoned")).to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        acquire_target_operation, base64_encoded_len, capture_label, capture_options,
        checked_output_total, declared_entries, sdk_options, CodeCapture, SceneSummaryOptions,
        TraceSummaryOptions,
        deliverable_prefix, encoded_capture_total, group_labels, group_roles, MAX_DELIVERY_BYTES,
        ensure_operation_active, extend_bounded, find_guide_section, guide_sections,
        json_encoded_len, node_code_call_result, node_code_summary, node_executable,
        read_body,
        read_bounded_response, render_api_hits, render_guide_contents, render_guide_section,
        retain_final_snapshot, search_api, serialize_json_bounded, spawn_node_child,
        strip_front_matter, terminate_node_child, truncate_code_error, CodeInputRestore,
        CodeOutputBudget, FunctorMcp,
        NodeCodeOutput, Registry, RunGameCodeUnsafeArgs, SessionTarget, WireFilter,
        ALWAYS_LOADED, LANGUAGE_GUIDE,
        MAX_CODE_CAPTURE_BYTES, MAX_CODE_TEXT_BYTES, QUICK_FACTS_SLUG,
    };
    use functor_docgen::ApiReference;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn reference() -> ApiReference {
        functor_docgen::generate().expect("the embedded prelude documents itself")
    }

    fn empty_node_code_output() -> NodeCodeOutput {
        NodeCodeOutput {
            node_version: "v22.0.0".into(),
            return_value: serde_json::Value::Null,
            code_error: None,
            failure: None,
            trace: Vec::new(),
            open_spans: Default::default(),
            logs: Vec::new(),
            captures: Vec::new(),
            calls_executed: 0,
            final_state: None,
            final_state_summary: None,
            output_budget: CodeOutputBudget::default(),
        }
    }

    async fn fake_http_url(raw: impl AsRef<[u8]>) -> String {
        let raw = raw.as_ref().to_vec();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket.write_all(&raw).await.unwrap();
            socket.shutdown().await.unwrap();
        });
        format!("http://{address}")
    }

    async fn hanging_http_url() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            let _socket = socket;
            std::future::pending::<()>().await;
        });
        format!("http://{address}")
    }

    async fn fake_http_response(raw: &'static [u8]) -> reqwest::Response {
        reqwest::get(format!("{}/", fake_http_url(raw).await))
            .await
            .unwrap()
    }

    // `step` reparses `/state` where `get_state` proxies its text, so a float
    // must survive parse → print byte-for-byte (#674).
    #[test]
    fn state_floats_survive_a_reparse() {
        for literal in ["15.083333702757955", "0.48333337200000004"] {
            let value: serde_json::Value = serde_json::from_str(literal).unwrap();
            assert_eq!(value.to_string(), literal);
        }
    }

    #[test]
    fn the_router_drops_the_code_runner_on_request_and_app_context_off_http() {
        let names = |server: FunctorMcp| -> Vec<String> {
            let router = server.router();
            router.list_all().into_iter().map(|tool| tool.name.to_string()).collect()
        };
        let has = |names: &[String], name: &str| names.iter().any(|n| n == name);
        let stdio = names(FunctorMcp::new());
        assert!(has(&stdio, "run_game_code_unsafe") && !has(&stdio, "app_context"), "{stdio:?}");
        let app = names(FunctorMcp {
            http_mode: true,
            no_unsafe_code: true,
            ..FunctorMcp::new()
        });
        assert!(!has(&app, "run_game_code_unsafe") && has(&app, "app_context"), "{app:?}");
        assert!(has(&stdio, "node_runtime") && !has(&app, "node_runtime"), "{app:?}");
        assert_eq!(app.len(), stdio.len() - 1);
        // The view tools exist only with an app to forward to.
        for names in [&stdio, &app] {
            assert!(!has(names, "show_view") && !has(names, "present"), "{names:?}");
        }
        let linked = names(FunctorMcp {
            http_mode: true,
            app: Some(super::super::mcp_app::AppLink {
                url: "http://127.0.0.1:9/view".into(),
                token: "t".into(),
            }),
            ..FunctorMcp::new()
        });
        assert!(has(&linked, "show_view") && has(&linked, "present"), "{linked:?}");
        assert!(has(&linked, "list_projects") && has(&linked, "open_project"), "{linked:?}");
        assert!(has(&linked, "open_draft_pr"), "{linked:?}");
        assert_eq!(linked.len(), stdio.len() + 6);
    }

    #[test]
    fn http_clients_load_the_common_tools_up_front() {
        let eager = |server: FunctorMcp| -> Vec<String> {
            let mut names: Vec<String> = server
                .router()
                .list_all()
                .into_iter()
                .filter(|tool| {
                    let meta = tool.meta.as_ref().and_then(|m| m.0.get("anthropic/alwaysLoad"));
                    meta == Some(&serde_json::Value::Bool(true))
                })
                .map(|tool| tool.name.to_string())
                .collect();
            names.sort();
            names
        };
        assert!(eager(FunctorMcp::new()).is_empty(), "stdio defers to the client");
        let linked = eager(FunctorMcp {
            http_mode: true,
            app: Some(super::super::mcp_app::AppLink {
                url: "http://127.0.0.1:9/view".into(),
                token: "t".into(),
            }),
            ..FunctorMcp::new()
        });
        let review = ["task_change", "report"];
        let mut want: Vec<String> = (ALWAYS_LOADED.iter())
            .filter(|name| !review.contains(name))
            .map(|name| name.to_string())
            .collect();
        want.sort();
        assert_eq!(linked, want);
        // A review's: all four it has.
        let want = ["api_reference", "language_guide", "report", "task_change"];
        assert_eq!(eager(reviewer()), want);
    }

    /// An HTTP server for a review, its brief at `brief.md` in no directory.
    fn reviewer() -> FunctorMcp {
        FunctorMcp {
            http_mode: true,
            app: Some(super::super::mcp_app::AppLink {
                url: "http://127.0.0.1:9/view".into(),
                token: "t".into(),
            }),
            review: Some("brief.md".into()),
            ..FunctorMcp::new()
        }
    }

    /// A review reads: nothing that writes the project, runs a game or code,
    /// or shows the user views.
    #[test]
    fn a_review_gets_read_only_tools_and_its_own_two() {
        let mut names: Vec<String> = reviewer()
            .router()
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        names.sort();
        let mut want: Vec<String> = super::REVIEW_TOOLS.map(String::from).to_vec();
        want.extend(["task_change".to_string(), "report".to_string()]);
        want.sort();
        assert_eq!(names, want);
        for writes in [
            "save_project",
            "init_game",
            "reload_project",
            "reload_source",
            "connect_game",
            "launch_game",
            "run_game_code_unsafe",
            "present",
            "show_view",
            "app_context",
        ] {
            assert!(!names.iter().any(|n| n == writes), "{writes}");
        }
    }

    /// `task_change` returns the brief as written; a missing one is a tool error.
    #[tokio::test]
    async fn task_change_returns_the_brief() {
        let dir = tempfile::tempdir().unwrap();
        let brief = dir.path().join("brief.md");
        std::fs::write(&brief, "# The change\n+1 −1").unwrap();
        let server = FunctorMcp {
            review: Some(brief.clone()),
            ..reviewer()
        };
        let text = |r: rmcp::model::CallToolResult| {
            let block = serde_json::to_value(&r.content[0]).unwrap();
            (block["text"].as_str().unwrap().to_string(), r.is_error)
        };
        let read = server.task_change().await.unwrap();
        assert_eq!(text(read), ("# The change\n+1 −1".to_string(), Some(false)));
        std::fs::remove_file(&brief).unwrap();
        let (message, error) = text(server.task_change().await.unwrap());
        assert_eq!(error, Some(true));
        assert!(message.starts_with("cannot read the change"), "{message}");
    }

    #[test]
    fn output_accounting_rejects_before_retaining_an_oversized_chunk() {
        assert_eq!(checked_output_total(10, 6, 16, "test output").unwrap(), 16);
        let total_error = checked_output_total(10, 7, 16, "test output").unwrap_err();
        assert!(total_error.contains("used 17 bytes"), "{total_error}");
        assert!(total_error.contains("limit 16 bytes"), "{total_error}");

        let mut retained = b"123456789".to_vec();
        let error = extend_bounded(&mut retained, b"abcdefghi", 16, "test stream").unwrap_err();
        assert_eq!(retained, b"123456789", "the rejected chunk is not copied");
        assert!(error.contains("used 18 bytes"), "{error}");
        assert!(error.contains("limit 16 bytes"), "{error}");
    }

    #[test]
    fn submitted_code_json_and_capture_budgets_are_explicit_and_bounded() {
        let value = serde_json::json!({"answer": 42, "ready": true});
        let encoded = serde_json::to_string(&value).unwrap();
        assert_eq!(json_encoded_len(&value).unwrap(), encoded.len());
        assert_eq!(
            serialize_json_bounded(&value, encoded.len(), "test JSON").unwrap(),
            encoded
        );
        let error = serialize_json_bounded(&value, encoded.len() - 1, "test JSON").unwrap_err();
        assert!(error.contains("test JSON cap exceeded"), "{error}");

        let mut budget = CodeOutputBudget {
            retained_text_bytes: MAX_CODE_TEXT_BYTES - 1,
            capture_bytes: MAX_CODE_CAPTURE_BYTES - 1,
        };
        budget.retain_json(&serde_json::json!(0)).unwrap();
        let text_error = budget.retain_json(&serde_json::json!(0)).unwrap_err();
        assert!(text_error.contains("submitted-code aggregate text output"));
        budget.retain_capture(1).unwrap();
        let capture_error = budget.retain_capture(1).unwrap_err();
        assert!(capture_error.contains("submitted-code aggregate raw capture output"));
    }

    #[test]
    fn submitted_code_final_state_defaults_to_the_compatible_full_response() {
        let args: RunGameCodeUnsafeArgs = serde_json::from_value(serde_json::json!({
            "session": "game",
            "code": "async () => null"
        }))
        .unwrap();
        assert_eq!(args.include_final_state, None);

        let state = serde_json::json!({
            "frame": 42,
            "tts": 1.5,
            "pending_steps": 0,
            "model": {"answer": 42},
            "model_debug": "answer = 42",
            "input": {
                "held_keys": [],
                "mouse": {"buttons": {"left": false, "right": false, "middle": false}}
            }
        });
        let mut output = empty_node_code_output();
        retain_final_snapshot(
            &mut output,
            state.clone(),
            args.include_final_state.unwrap_or(true),
        )
        .unwrap();

        let result: serde_json::Value =
            serde_json::from_str(&node_code_summary(&output).unwrap()).unwrap();
        assert_eq!(result["final_state"], state);
        assert!(
            result.get("final_state_summary").is_none(),
            "the default result shape stays unchanged"
        );
    }

    #[test]
    fn compact_submitted_code_final_state_has_only_runtime_and_input_facts() {
        let state = serde_json::json!({
            "frame": 81,
            "tts": 2.25,
            "paused": true,
            "pending_steps": 0,
            "model": {
                "boids": [
                    {"marker": "BOID_MODEL_MUST_NOT_ESCAPE"},
                    {"marker": "BOID_MODEL_MUST_NOT_ESCAPE"}
                ]
            },
            "model_debug": "MODEL_DEBUG_MUST_NOT_ESCAPE",
            "input": {
                "held_keys": ["W"],
                "mouse": {
                    "buttons": {"left": true, "right": false, "middle": true}
                }
            }
        });
        let expected_model_bytes = json_encoded_len(&state["model"]).unwrap();
        let mut output = empty_node_code_output();
        retain_final_snapshot(&mut output, state, false).unwrap();

        assert!(output.final_state.is_none());
        assert_eq!(
            output.final_state_summary,
            Some(serde_json::json!({
                "frame": 81,
                "tts": 2.25,
                "paused": true,
                "pending_steps": 0,
                "held_keys": ["W"],
                "held_mouse_buttons": ["left", "middle"],
                "model_json_bytes": expected_model_bytes,
            }))
        );
        let encoded = node_code_summary(&output).unwrap();
        assert!(!encoded.contains("BOID_MODEL_MUST_NOT_ESCAPE"));
        assert!(!encoded.contains("MODEL_DEBUG_MUST_NOT_ESCAPE"));
        let result: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert!(result["final_state"].is_null());
        assert!(result["final_state_summary"].get("model").is_none());
        assert!(result["final_state_summary"].get("model_debug").is_none());
    }

    #[test]
    fn compact_final_state_is_still_charged_but_not_charged_as_the_full_model() {
        let state = serde_json::json!({
            "frame": 1,
            "tts": 0.0,
            "pending_steps": 0,
            "model": "x".repeat(MAX_CODE_TEXT_BYTES),
            "model_debug": "also deliberately large",
            "input": {
                "held_keys": [],
                "mouse": {"buttons": {}}
            }
        });

        let mut full = empty_node_code_output();
        let full_error = retain_final_snapshot(&mut full, state.clone(), true).unwrap_err();
        assert!(
            full_error.contains("submitted-code aggregate text output"),
            "{full_error}"
        );
        assert!(full.final_state.is_none());

        let mut compact = empty_node_code_output();
        retain_final_snapshot(&mut compact, state.clone(), false).unwrap();
        let summary = compact.final_state_summary.as_ref().unwrap();
        assert_eq!(
            summary["model_json_bytes"],
            json_encoded_len(&state["model"]).unwrap()
        );
        assert!(compact.output_budget.retained_text_bytes < 256);

        let summary_bytes = json_encoded_len(summary).unwrap();
        let mut exhausted = empty_node_code_output();
        exhausted.output_budget.retained_text_bytes = MAX_CODE_TEXT_BYTES - summary_bytes + 1;
        let compact_error = retain_final_snapshot(&mut exhausted, state, false).unwrap_err();
        assert!(
            compact_error.contains("submitted-code aggregate text output"),
            "{compact_error}"
        );
        assert!(exhausted.final_state_summary.is_none());
    }

    #[test]
    fn submitted_code_input_restoration_canonicalizes_serialized_digit_keys() {
        let mut restore = CodeInputRestore::from_state(&serde_json::json!({
            "input": {
                "held_keys": ["W", "Num1"],
                "mouse": { "buttons": {} },
            }
        }));
        restore.touch_key("w");
        restore.touch_key("1");

        assert!(restore.baseline_keys.contains("W"));
        assert!(restore.baseline_keys.contains("1"));
        assert!(restore.touched_keys.contains("W"));
        assert!(restore.touched_keys.contains("1"));
    }

    #[test]
    fn encoded_capture_accounting_precedes_final_mcp_result_construction() {
        assert_eq!(base64_encoded_len(0).unwrap(), 0);
        assert_eq!(base64_encoded_len(1).unwrap(), 4);
        assert_eq!(base64_encoded_len(2).unwrap(), 4);
        assert_eq!(base64_encoded_len(3).unwrap(), 4);
        assert_eq!(base64_encoded_len(4).unwrap(), 8);
        assert_eq!(encoded_capture_total([1, 2, 3], 12).unwrap(), 12);
        let error = encoded_capture_total([1, 2, 3], 11).unwrap_err();
        assert!(error.contains("encoded MCP image content"), "{error}");

        let result = node_code_call_result(NodeCodeOutput {
            node_version: "v22.0.0".into(),
            return_value: serde_json::json!({"answer": 42}),
            code_error: None,
            failure: None,
            trace: Vec::new(),
            open_spans: Default::default(),
            logs: Vec::new(),
            captures: vec![
                CodeCapture { png: vec![1, 2, 3], frame: None, label: None },
                CodeCapture { png: vec![4], frame: None, label: None },
            ],
            calls_executed: 0,
            final_state: None,
            final_state_summary: None,
            output_budget: CodeOutputBudget::default(),
        })
        .unwrap();
        let value = serde_json::to_value(result).unwrap();
        assert_eq!(value["content"].as_array().unwrap().len(), 3);
        assert_eq!(value["content"][1]["data"], "AQID");
        assert_eq!(value["content"][2]["data"], "BA==");
    }

    #[test]
    fn submitted_code_error_text_is_centrally_utf8_truncated() {
        let original = format!("{}é", "x".repeat(MAX_CODE_TEXT_BYTES));
        let truncated = truncate_code_error(original);
        assert_eq!(truncated.len(), MAX_CODE_TEXT_BYTES);
        assert!(truncated.contains("submitted-code error truncated"));
        assert!(std::str::from_utf8(truncated.as_bytes()).is_ok());
    }

    #[test]
    fn missing_node_has_a_teaching_error() {
        let missing = std::env::temp_dir().join(format!(
            "functor-node-that-does-not-exist-{}",
            std::process::id()
        ));
        let error = spawn_node_child(&missing).unwrap_err();
        assert!(error.contains("requires Node.js 20 or newer"), "{error}");
        assert!(error.contains("FUNCTOR_NODE"), "{error}");
    }

    /// `init_game` takes every `functor init` template by the same table, and
    /// names them all when given an unknown one.
    #[tokio::test]
    async fn init_game_accepts_every_init_template() {
        let server = FunctorMcp::new();
        let root = std::env::temp_dir().join(format!("functor-mcp-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for template in crate::commands::init::TEMPLATES {
            let dir = root.join(template.name);
            let result = server
                .init_game(super::Parameters(super::InitGameArgs {
                    dir: dir.to_string_lossy().into_owned(),
                    template: Some(template.name.to_string()),
                }))
                .await
                .unwrap();
            assert_ne!(result.is_error, Some(true), "{}: {result:?}", template.name);
            for file in template.file_names() {
                assert!(dir.join(file).is_file(), "{}/{file}", template.name);
            }
        }
        let unknown = server
            .init_game(super::Parameters(super::InitGameArgs {
                dir: root.join("unknown").to_string_lossy().into_owned(),
                template: Some("nope".into()),
            }))
            .await
            .unwrap();
        assert_eq!(unknown.is_error, Some(true));
        assert!(format!("{unknown:?}").contains("tetris"), "{unknown:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn bounded_http_reader_rejects_declared_and_streamed_oversize_bodies() {
        let declared = fake_http_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 17\r\nConnection: close\r\n\r\n",
        )
        .await;
        let declared_error =
            read_bounded_response(declared, 16, "test declared body", "test response")
                .await
                .unwrap_err();
        assert!(declared_error.contains("used 17 bytes"), "{declared_error}");
        assert!(
            declared_error.contains("limit 16 bytes"),
            "{declared_error}"
        );

        let streamed = fake_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
9\r\n123456789\r\n9\r\nabcdefghi\r\n0\r\n\r\n",
        )
        .await;
        let streamed_error =
            read_bounded_response(streamed, 16, "test streamed body", "test response")
                .await
                .unwrap_err();
        assert!(streamed_error.contains("used 18 bytes"), "{streamed_error}");
        assert!(
            streamed_error.contains("limit 16 bytes"),
            "{streamed_error}"
        );

        let teaching = fake_http_response(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 19\r\nConnection: close\r\n\r\nunknown key Frobble",
        )
        .await;
        let teaching_error = read_body("/input", teaching).await.unwrap_err();
        assert!(
            teaching_error.contains("400 Bad Request: unknown key Frobble"),
            "{teaching_error}"
        );
    }

    #[tokio::test]
    async fn uncertain_abort_cleanup_quarantines_every_exact_url_alias() {
        let server = FunctorMcp::new();
        let url = fake_http_url(
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 6\r\nConnection: close\r\n\r\nfailed",
        )
        .await;
        {
            let mut registry = server.sessions.lock().unwrap();
            registry.insert(url.clone(), None, None, None);
            registry.insert(url.clone(), None, None, None);
        }
        let target = server.target("s1").await.unwrap();

        let error = server.abort_advance(&target, "advance failed".into()).await;

        assert!(error.contains("quarantined"), "{error}");
        let registry = server.sessions.lock().unwrap();
        let Err(owner_error) = registry.target("s1") else {
            panic!("the quarantined owner must reject mutations");
        };
        let Err(alias_error) = registry.target("s2") else {
            panic!("the quarantined alias must reject mutations");
        };
        assert!(owner_error.contains("quarantined"), "{owner_error}");
        assert!(alias_error.contains("quarantined"), "{alias_error}");
        drop(registry);

        {
            let mut registry = server.sessions.lock().unwrap();
            registry.remove("s1").unwrap();
            registry.remove("s2").unwrap();
            assert!(registry.sessions.is_empty());
        }
        let reconnect = server.reserve_connect(&url);
        let reconnect_target = reconnect.target();
        assert!(
            reconnect_target.quarantined.load(Ordering::Acquire),
            "an attached detach/reconnect must retain the URL tombstone"
        );
        let reconnect_error = acquire_target_operation(&reconnect_target, std::future::pending())
            .await
            .unwrap_err();
        assert!(reconnect_error.contains("quarantined"), "{reconnect_error}");
    }

    #[tokio::test]
    async fn failed_code_input_restoration_quarantines_the_url() {
        let server = FunctorMcp::new();
        let url = fake_http_url(
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 6\r\nConnection: close\r\n\r\nfailed",
        )
        .await;
        let target = SessionTarget {
            url,
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        };
        let input_restore = CodeInputRestore {
            touched_keys: ["space".into()].into_iter().collect(),
            ..CodeInputRestore::default()
        };

        let error = server
            .code_failure(&target, "assertion failed".into(), &input_restore)
            .await;

        assert!(error.contains("quarantined"), "{error}");
        assert!(target.quarantined.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn code_cleanup_does_not_replay_an_already_correct_input_level() {
        let server = FunctorMcp::new();
        let body = r#"{"input":{"held_keys":["W"],"mouse":{"buttons":{}}}}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let target = SessionTarget {
            url: fake_http_url(response).await,
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        };
        let input_restore = CodeInputRestore {
            baseline_keys: ["W".into()].into_iter().collect(),
            touched_keys: ["W".into()].into_iter().collect(),
            ..CodeInputRestore::default()
        };

        let result = server
            .code_failure(&target, "submitted code failed".into(), &input_restore)
            .await;

        assert!(result.contains("levels were restored"), "{result}");
        assert!(
            !target.quarantined.load(Ordering::Acquire),
            "an already-correct level must not trigger a duplicate POST"
        );
    }

    #[tokio::test]
    async fn submitted_code_cleanup_has_one_aggregate_deadline() {
        let server = FunctorMcp::new();
        let target = SessionTarget {
            url: hanging_http_url().await,
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        };
        let input_restore = CodeInputRestore {
            touched_keys: ["Space".into()].into_iter().collect(),
            ..CodeInputRestore::default()
        };
        let started = Instant::now();

        let result = server
            .cleanup_submitted_code_with_timeout(
                &target,
                "submitted code timed out".into(),
                &input_restore,
                false,
                Duration::from_millis(20),
            )
            .await;

        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(result.contains("aggregate deadline"), "{result}");
        assert!(result.contains("quarantined"), "{result}");
        assert!(target.quarantined.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn a_definitive_advance_rejection_does_not_cancel_or_quarantine() {
        let server = FunctorMcp::new();
        let body = "the clock is pinned by --fixed-time";
        let response = format!(
            "HTTP/1.1 409 Conflict\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let target = SessionTarget {
            url: fake_http_url(response).await,
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        };

        let error = server
            .advance(&target, 0.016, 1, Instant::now() + Duration::from_secs(1))
            .await
            .expect_err("the runtime rejected the advance");

        assert!(error.contains("409"), "{error}");
        assert!(error.contains("--fixed-time"), "{error}");
        assert!(
            !target.quarantined.load(Ordering::Acquire),
            "a rejected command never owned queued work to clean up"
        );
    }

    #[test]
    fn an_exact_name_match_is_reported_first() {
        let reference = reference();
        let hits = search_api(&reference, "Scene.cube", None).unwrap();

        assert_eq!(hits[0].item.qualified_name, "Scene.cube");
        assert_eq!(hits[0].rank, 0);
        // The rendered text carries the signature and the prose, not just a name.
        let rendered = render_api_hits(&hits, Some(super::MAX_API_RESULTS));
        assert!(rendered.contains("let cube : () => t"), "{rendered}");
    }

    #[test]
    fn a_bare_item_name_finds_it_across_modules() {
        let reference = reference();
        let hits = search_api(&reference, "cube", None).unwrap();

        assert_eq!(hits[0].rank, 0);
        assert!(
            hits.iter()
                .any(|hit| hit.item.qualified_name == "Scene.cube"),
            "Scene.cube must match its own bare name"
        );
    }

    /// The drift guard. The guide is the `functor-lang` skill embedded
    /// verbatim, so a restructure that broke the embedding (or emptied it)
    /// must fail here rather than quietly serving an empty language surface.
    #[test]
    fn the_embedded_guide_still_teaches_the_language() {
        assert!(
            LANGUAGE_GUIDE.len() > 50_000,
            "the embedded skill is suspiciously small ({} bytes)",
            LANGUAGE_GUIDE.len()
        );
        let lowercase = LANGUAGE_GUIDE.to_lowercase();
        for marker in [
            ":=",                  // assignment, not `<-`
            "thread-last",         // `x |> f(a)` is `f(a, x)`
            "if cond then a else", // the conditional is an expression
            "let init",
            "let tick",
            "let draw",
        ] {
            assert!(
                lowercase.contains(&marker.to_lowercase()),
                "the language guide no longer covers {marker:?}"
            );
        }

        let (intro, sections) = guide_sections(LANGUAGE_GUIDE);
        assert!(sections.len() > 8, "sections: {}", sections.len());
        assert!(
            sections
                .iter()
                .any(|section| section.slug.starts_with(QUICK_FACTS_SLUG)),
            "the quick-facts section fronts the table of contents"
        );
        // Every heading became a section, and the last one runs to the end of
        // the file: an unbalanced code fence (or an unhandled heading level)
        // otherwise swallows the whole tail silently.
        let headings = LANGUAGE_GUIDE
            .lines()
            .filter(|line| line.starts_with("## ") || line.starts_with("### "))
            .count();
        assert_eq!(headings, sections.len(), "a heading was not sectioned");
        let body = strip_front_matter(LANGUAGE_GUIDE).trim_end();
        assert!(body.ends_with(sections.last().unwrap().text));
        // The front matter is loader metadata, not language documentation.
        assert!(intro.trim_start().starts_with("# Functor Lang"), "{intro}");
    }

    #[test]
    fn the_table_of_contents_is_short_and_leads_with_the_quick_facts() {
        let (intro, sections) = guide_sections(LANGUAGE_GUIDE);
        let contents = render_guide_contents(intro, &sections);

        assert!(contents.contains("Assignment is `:=`"), "{contents}");
        assert!(contents.contains("thread-LAST"), "{contents}");
        assert!(contents.contains("- syntax-subset ("), "{contents}");
        // The point of a table of contents is that it is not the whole guide.
        assert!(
            contents.len() < LANGUAGE_GUIDE.len() / 4,
            "the contents are {} bytes",
            contents.len()
        );
    }

    #[test]
    fn a_section_is_addressable_by_slug_or_by_a_unique_fragment() {
        let (_, sections) = guide_sections(LANGUAGE_GUIDE);
        let text = |wanted| {
            render_guide_section(&sections, find_guide_section(&sections, wanted).unwrap())
        };

        let syntax = text("syntax-subset");
        assert!(syntax.starts_with("## Syntax subset"), "{syntax}");
        assert!(syntax.contains("|> APPENDS"), "{syntax}");

        // A fragment, spelled the way an agent would ask for it.
        assert!(text("game contract").contains("let draw = (model, tts)"));
    }

    /// The parser's edges, on a fixture rather than on the skill's prose:
    /// nesting, a heading that is really a shell comment in a code fence, and
    /// the `Continues in:` pointer a truncated parent needs.
    #[test]
    fn sections_nest_fence_aware_and_a_parent_points_at_its_children() {
        const FIXTURE: &str = "---\nname: fixture\n---\n\nIntro prose.\n\n\
## First\n\nOne.\n\n```sh\n## not a heading\n```\n\n\
### Nested\n\nTwo.\n\n## Second\n\nThree.\n";
        let (intro, sections) = guide_sections(FIXTURE);

        assert_eq!(intro.trim(), "Intro prose.");
        assert_eq!(
            sections.iter().map(|s| s.slug.as_str()).collect::<Vec<_>>(),
            ["first", "nested", "second"]
        );
        // The fenced `## not a heading` stayed inside its section's text.
        assert!(sections[0].text.contains("## not a heading"));
        assert!(!sections[0].text.contains("### Nested"));

        let first = render_guide_section(&sections, 0);
        assert!(first.ends_with("Continues in: nested\n"), "{first}");
        assert_eq!(render_guide_section(&sections, 2), sections[2].text);
    }

    #[test]
    fn an_unknown_ambiguous_or_empty_section_names_the_ones_that_exist() {
        const FIXTURE: &str = "## Sound design\n\nOne.\n\n## Sound effects\n\nTwo.\n";
        let (_, sections) = guide_sections(FIXTURE);

        let unknown = find_guide_section(&sections, "monads").unwrap_err();
        assert!(unknown.contains("sound-design, sound-effects"), "{unknown}");
        // A blank name is a client bug, not "give me the first section".
        assert!(find_guide_section(&sections, "   ").is_err());

        let ambiguous = find_guide_section(&sections, "sound").unwrap_err();
        assert!(ambiguous.contains("matches several"), "{ambiguous}");
        assert!(
            ambiguous.contains("sound-design, sound-effects"),
            "{ambiguous}"
        );
    }

    #[test]
    fn front_matter_is_dropped_however_the_file_is_checked_out() {
        assert_eq!(strip_front_matter("---\na: b\n---\n# Title\n"), "# Title\n");
        assert_eq!(
            strip_front_matter("---\r\na: b\r\n---\r\n# Title\r\n"),
            "# Title\r\n"
        );
        // No front matter, or an unterminated one, is served as it is rather
        // than truncated to nothing.
        assert_eq!(strip_front_matter("# Title\n"), "# Title\n");
        assert_eq!(strip_front_matter("---\na: b\n"), "---\na: b\n");
    }

    #[test]
    fn a_module_filter_narrows_and_browses() {
        let reference = reference();
        let browsed = search_api(&reference, "", Some("effect")).unwrap();

        assert!(browsed.len() > 1, "browsing a module lists its items");
        assert!(browsed
            .iter()
            .all(|hit| hit.item.qualified_name.starts_with("Effect.")));
    }

    #[test]
    fn an_unknown_module_names_the_modules_that_exist() {
        let reference = reference();
        let error = search_api(&reference, "cube", Some("Nope")).unwrap_err();

        assert!(error.contains("unknown module"), "{error}");
        assert!(error.contains("Scene"), "{error}");
    }

    #[test]
    fn a_search_with_nothing_to_go_on_names_the_modules() {
        let reference = reference();
        let error = search_api(&reference, "  ", None).unwrap_err();

        assert!(error.contains("Scene"), "{error}");
    }

    #[test]
    fn a_query_matching_nothing_returns_no_hits() {
        let reference = reference();
        assert!(search_api(&reference, "zzzznotathing", None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_truncated_search_says_so_and_a_module_listing_is_whole() {
        let reference = reference();
        let hits = search_api(&reference, "", Some("Scene")).unwrap();
        assert!(hits.len() > super::MAX_API_RESULTS, "Scene is a big module");

        let capped = render_api_hits(&hits, Some(super::MAX_API_RESULTS));
        assert!(capped.contains("matches shown"), "{capped}");
        // Listing a module is not truncated: `module` is already the narrowing
        // the truncation notice would tell the caller to apply.
        let whole = render_api_hits(&hits, None);
        assert!(!whole.contains("matches shown"), "{whole}");
        assert_eq!(
            whole
                .lines()
                .filter(|line| line.starts_with("Scene."))
                .count(),
            hits.len()
        );
    }

    #[test]
    fn a_name_match_outranks_a_signature_match() {
        let reference = reference();
        let hits = search_api(&reference, "texture", None).unwrap();

        let first = &hits[0];
        assert!(
            first.item.qualified_name.to_lowercase().contains("texture"),
            "a name match must come before consumers that merely mention the type: {}",
            first.item.qualified_name
        );
    }

    #[test]
    fn a_blank_module_is_a_teaching_error_rather_than_a_widened_search() {
        let reference = reference();
        let error = search_api(&reference, "cube", Some("  ")).unwrap_err();

        assert!(error.contains("unknown module"), "{error}");
    }

    #[test]
    fn an_inline_project_gets_a_manifest_naming_its_entry() {
        let files =
            super::scratch_project_files(&[("game.fun".into(), "let init = { n: 0.0 }".into())])
                .unwrap();

        assert_eq!(files.len(), 2);
        let (path, manifest) = &files[1];
        assert_eq!(path, "functor.json");
        let parsed: serde_json::Value = serde_json::from_str(manifest).unwrap();
        assert_eq!(parsed["language"], "functor-lang");
        assert_eq!(parsed["entry"], "game.fun");
    }

    /// The entry is the first `.fun`, not the first file: a caller may push
    /// its own manifest ahead of the sources.
    #[test]
    fn a_supplied_manifest_is_kept_and_does_not_become_the_entry() {
        let files = super::scratch_project_files(&[
            ("functor.json".into(), "{\"entry\":\"main.fun\"}".into()),
            ("main.fun".into(), "let init = 1".into()),
        ])
        .unwrap();

        assert_eq!(files.len(), 2, "no manifest is synthesized: {files:?}");
        assert_eq!(super::entry_of(&files).unwrap(), "main.fun");
    }

    #[test]
    fn a_file_set_with_no_module_or_an_escaping_path_is_refused() {
        let no_module =
            super::scratch_project_files(&[("readme.md".into(), "hi".into())]).unwrap_err();
        assert!(no_module.contains(".fun"), "{no_module}");

        for path in ["../evil.fun", "/etc/evil.fun", "a//b.fun", ""] {
            let error =
                super::scratch_project_files(&[(path.into(), "let init = 1".into())]).unwrap_err();
            assert!(!error.is_empty(), "{path} must be refused");
        }
    }

    #[test]
    fn saving_writes_the_sources_and_a_manifest() {
        let dir = std::env::temp_dir().join(format!("functor-mcp-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let written = super::save_project_to(
            &dir,
            &[
                ("game.fun".into(), "let init = 1".into()),
                ("util.fun".into(), "let k = 2".into()),
            ],
            None,
            false,
        )
        .unwrap();

        assert_eq!(written, vec!["game.fun", "util.fun", "functor.json"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("game.fun")).unwrap(),
            "let init = 1"
        );
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("functor.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["entry"], "game.fun");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A MULTI-ENTRY project must survive the round trip. `GET /project`
    /// reports modules, not project metadata, so a reconstructed manifest
    /// would say `{"entry": "game.fun"}` — a directory that builds green and
    /// then runs the client when asked for the server. The session's own
    /// manifest is written verbatim instead, roles and all.
    #[test]
    fn saving_preserves_the_multi_entry_manifest_the_session_booted_with() {
        let dir = std::env::temp_dir().join(format!("functor-mcp-save-mp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let booted = "{\n  \"language\": \"functor-lang\",\n  \"entries\": {\n    \
\"client\": { \"file\": \"game.fun\", \"module\": \"Client\" },\n    \
\"server\": { \"file\": \"game.fun\", \"module\": \"Server\" }\n  }\n}\n";

        super::save_project_to(
            &dir,
            &[("game.fun".into(), "let x = 1".into())],
            Some(booted),
            false,
        )
        .unwrap();

        assert_eq!(
            std::fs::read_to_string(dir.join("functor.json")).unwrap(),
            booted,
            "the manifest is written verbatim, not reconstructed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A manifest that no longer describes the file set is REFUSED, not
    /// quietly adjusted: writing it would produce exactly the failure the
    /// preservation exists to prevent, one step later.
    #[test]
    fn saving_refuses_a_manifest_that_names_a_module_the_session_no_longer_has() {
        let dir = std::env::temp_dir().join(format!("functor-mcp-save-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let error = super::save_project_to(
            &dir,
            &[("game.fun".into(), "let x = 1".into())],
            Some("{\"language\":\"functor-lang\",\"entries\":{\"client\":\"client.fun\"}}"),
            false,
        )
        .unwrap_err();

        assert!(error.contains("client.fun"), "{error}");
        assert!(!dir.join("functor.json").exists(), "nothing was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other way to end up running the wrong role: `overwrite` a directory
    /// that keeps its OWN manifest. The sources become this session's, the
    /// manifest stays whoever's it was — so a disagreement is refused, not
    /// written.
    #[test]
    fn overwriting_refuses_a_directory_whose_manifest_declares_other_entries() {
        let dir = std::env::temp_dir().join(format!("functor-mcp-save-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("functor.json"), "{\"entry\":\"game.fun\"}").unwrap();
        std::fs::write(dir.join("game.fun"), "someone else's game").unwrap();

        let error = super::save_project_to(
            &dir,
            &[("game.fun".into(), "let x = 1".into())],
            Some("{\"language\":\"functor-lang\",\"entries\":{\"client\":{\"file\":\"game.fun\",\"module\":\"Client\"},\"server\":{\"file\":\"game.fun\",\"module\":\"Server\"}}}"),
            true,
        )
        .unwrap_err();

        assert!(error.contains("wrong entry"), "{error}");
        assert_eq!(
            std::fs::read_to_string(dir.join("game.fun")).unwrap(),
            "someone else's game",
            "nothing was written"
        );

        // The same directory, same declared entries: saving over it is fine.
        std::fs::write(dir.join("functor.json"), "{\"entry\":\"game.fun\"}").unwrap();
        super::save_project_to(
            &dir,
            &[("game.fun".into(), "let x = 1".into())],
            Some("{\"language\":\"functor-lang\",\"entry\":\"game.fun\"}"),
            true,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("game.fun")).unwrap(),
            "let x = 1"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ATTACHED session's manifest is not knowable over the wire, so the
    /// synthesized single-entry one remains the honest answer there.
    #[test]
    fn saving_an_attached_session_still_synthesizes_a_single_entry_manifest() {
        let dir = std::env::temp_dir().join(format!("functor-mcp-save-att-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        super::save_project_to(&dir, &[("game.fun".into(), "let x = 1".into())], None, false)
            .unwrap();

        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("functor.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["entry"], "game.fun");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The saved directory must BE the running program — `file = module`, so a
    /// module the session dropped would still load from a stale file.
    #[test]
    fn overwriting_replaces_the_sources_and_removes_modules_the_session_lost() {
        let dir =
            std::env::temp_dir().join(format!("functor-mcp-save-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        super::save_project_to(
            &dir,
            &[
                ("game.fun".into(), "let init = 1".into()),
                ("util.fun".into(), "let k = 2".into()),
            ],
            None,
            false,
        )
        .unwrap();
        std::fs::write(dir.join("functor.json"), "{\"entry\":\"game.fun\"}").unwrap();

        super::save_project_to(&dir, &[("game.fun".into(), "let init = 2".into())], None, true)
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(dir.join("game.fun")).unwrap(),
            "let init = 2"
        );
        assert!(
            !dir.join("util.fun").exists(),
            "a dropped module is removed"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("functor.json")).unwrap(),
            "{\"entry\":\"game.fun\"}",
            "an existing manifest is never rewritten"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nearly every Functor project's entry is named `game.fun`, so a matching
    /// entry name is no evidence that this is the same project: saving into an
    /// occupied directory takes an explicit `overwrite`.
    #[test]
    fn saving_refuses_a_directory_that_already_holds_a_project() {
        let dir =
            std::env::temp_dir().join(format!("functor-mcp-save-other-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("functor.json"), "{}").unwrap();
        std::fs::write(dir.join("game.fun"), "someone else's game").unwrap();

        let error =
            super::save_project_to(&dir, &[("game.fun".into(), "let init = 1".into())], None, false)
                .unwrap_err();

        assert!(error.contains("already holds a project"), "{error}");
        assert!(error.contains("overwrite"), "{error}");
        assert_eq!(
            std::fs::read_to_string(dir.join("game.fun")).unwrap(),
            "someone else's game",
            "nothing may be written"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_are_short_sequential_and_resolve_to_their_url() {
        let mut registry = Registry::default();
        let first = registry.insert("http://127.0.0.1:1".into(), None, None, None);
        let alias = registry.insert("http://127.0.0.1:1".into(), None, None, None);
        let second = registry.insert("http://127.0.0.1:2".into(), None, None, None);

        assert_eq!(first, "s1");
        assert_eq!(alias, "s2");
        assert_eq!(second, "s3");
        assert_eq!(registry.url("s3").unwrap(), "http://127.0.0.1:2");
        let first_target = registry.target("s1").unwrap();
        let alias_target = registry.target("s2").unwrap();
        let second_target = registry.target("s3").unwrap();
        assert!(
            Arc::ptr_eq(&first_target.operation_gate, &alias_target.operation_gate),
            "exact normalized URL aliases serialize on the same operation gate"
        );
        assert!(
            !Arc::ptr_eq(&first_target.closing, &alias_target.closing),
            "aliases remain independently stoppable session ids"
        );
        assert!(
            Arc::ptr_eq(&first_target.quarantined, &alias_target.quarantined),
            "exact-URL aliases share an abort-safety quarantine"
        );
        assert!(
            !Arc::ptr_eq(&first_target.quarantined, &second_target.quarantined),
            "different exact URLs have independent quarantine state"
        );
        assert!(
            !Arc::ptr_eq(&first_target.operation_gate, &second_target.operation_gate),
            "different exact URLs must never block each other"
        );

        first_target.quarantined.store(true, Ordering::Release);
        let Err(first_error) = registry.target("s1") else {
            panic!("the quarantined owner must reject new operations");
        };
        let Err(alias_error) = registry.target("s2") else {
            panic!("the quarantined alias must reject new operations");
        };
        assert!(first_error.contains("quarantined"), "{first_error}");
        assert!(alias_error.contains("quarantined"), "{alias_error}");
        assert!(registry.target("s3").is_ok());
        assert!(
            registry.begin_stop("s1").is_ok(),
            "quarantine must block mutations without preventing explicit cleanup"
        );
    }

    #[tokio::test]
    async fn cancellation_wins_while_a_mutating_request_waits_for_the_gate() {
        let mut registry = Registry::default();
        registry.insert("http://127.0.0.1:1".into(), None, None, None);
        let target = registry.target("s1").unwrap();
        let held = target.operation_gate.clone().lock_owned().await;
        let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
        let waiter = tokio::spawn(async move {
            acquire_target_operation(&target, async {
                let _ = cancelled.await;
            })
            .await
        });

        tokio::task::yield_now().await;
        cancel.send(()).unwrap();
        let error = waiter.await.unwrap().unwrap_err();
        assert!(error.contains("cancelled before"), "{error}");
        drop(held);
    }

    #[test]
    fn operation_boundary_is_absolute_and_observes_stop() {
        let target = SessionTarget {
            url: "http://127.0.0.1:1".into(),
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        };
        let deadline_error =
            ensure_operation_active(&target, std::time::Instant::now()).unwrap_err();
        assert!(
            deadline_error.contains("wall-clock deadline"),
            "{deadline_error}"
        );

        target.closing.store(true, Ordering::Release);
        let stop_error = ensure_operation_active(
            &target,
            std::time::Instant::now() + std::time::Duration::from_secs(60),
        )
        .unwrap_err();
        assert!(stop_error.contains("safe boundary"), "{stop_error}");
    }

    #[tokio::test]
    async fn stop_closing_rejects_queued_clones_but_not_an_alias_id() {
        let mut registry = Registry::default();
        registry.insert("http://127.0.0.1:1".into(), None, None, None);
        registry.insert("http://127.0.0.1:1".into(), None, None, None);
        let queued = registry.target("s1").unwrap();
        let held = queued.operation_gate.clone().lock_owned().await;
        let waiter =
            tokio::spawn(
                async move { acquire_target_operation(&queued, std::future::pending()).await },
            );
        tokio::task::yield_now().await;

        let (stopping, owned) = registry.begin_stop("s1").unwrap();
        assert!(!owned);
        let Err(stopping_error) = registry.target("s1") else {
            panic!("the stopping id must reject new targets");
        };
        assert!(stopping_error.contains("stopping"), "{stopping_error}");
        let alias = registry.target("s2").expect("the alias id remains valid");
        assert!(Arc::ptr_eq(&stopping.operation_gate, &alias.operation_gate));

        drop(held);
        let error = waiter.await.unwrap().unwrap_err();
        assert!(error.contains("queued operation did not run"), "{error}");
        registry.remove("s1").unwrap();
        assert_eq!(registry.url("s2").unwrap(), "http://127.0.0.1:1");
    }

    #[tokio::test]
    async fn forgetting_attached_sessions_cancels_a_connect_in_flight_to_them() {
        let server = FunctorMcp::new();
        let url = "http://127.0.0.1:1";
        server.sessions.lock().unwrap().insert(url.into(), None, None, None);
        let reservation = server.reserve_connect(url);
        server.forget_attached("switched").await;
        let error = reservation.finish().unwrap_err();
        assert!(error.contains("another project's"), "{error}");
        let registry = server.sessions.lock().unwrap();
        assert!(registry.sessions.is_empty() && registry.pending_connects.is_empty());
        assert!(registry.url("s1").unwrap_err().contains("switched"));
        drop(registry);
        // The URL may serve the next project's game now: no later connect
        // reaches it either.
        let refused = server.reserve_connect(url).finish().unwrap_err();
        assert!(refused.contains("another project's"), "{refused}");
        // Unless the switch was refused.
        server.unrevoke(&std::collections::BTreeSet::from([url.to_string()]));
        assert_eq!(server.reserve_connect(url).finish().unwrap(), "s2");
    }

    #[tokio::test]
    async fn forgetting_attached_sessions_revokes_a_first_connect_in_flight() {
        let server = FunctorMcp::new();
        let url = "http://127.0.0.1:1";
        let reservation = server.reserve_connect(url);
        let revoked = server.forget_attached("switched").await;
        assert_eq!(revoked, std::collections::BTreeSet::from([url.to_string()]));
        assert!(reservation.finish().is_err());
        assert!(server.reserve_connect(url).finish().is_err());
    }

    #[tokio::test]
    async fn owned_stop_closes_a_queued_connect_and_keeps_tombstones_until_cleanup() {
        let server = FunctorMcp::new();
        {
            let mut registry = server.sessions.lock().unwrap();
            registry.insert("http://127.0.0.1:1".into(), None, None, None);
            registry.insert("http://127.0.0.1:1".into(), None, None, None);
            registry.sessions.get_mut("s1").unwrap().owned = true;
        }
        let reservation = server.reserve_connect("http://127.0.0.1:1");
        let target = reservation.target();
        let held = target.operation_gate.clone().lock_owned().await;
        let waiter =
            tokio::spawn(
                async move { acquire_target_operation(&target, std::future::pending()).await },
            );
        tokio::task::yield_now().await;

        let stopping = {
            let mut registry = server.sessions.lock().unwrap();
            let (stopping, owned) = registry.begin_stop("s1").unwrap();
            assert!(owned);
            assert!(registry.target("s2").is_err(), "owned stop closes aliases");
            assert!(
                registry
                    .pending_connects
                    .get("http://127.0.0.1:1")
                    .unwrap()
                    .closing
                    .load(Ordering::Acquire),
                "owned stop closes the pending connect lifecycle"
            );
            stopping
        };
        assert_eq!(stopping.url, "http://127.0.0.1:1");

        drop(held);
        let error = waiter.await.unwrap().unwrap_err();
        assert!(error.contains("queued operation did not run"), "{error}");
        let error = reservation.finish().unwrap_err();
        assert!(error.contains("stopping"), "{error}");
        let mut registry = server.sessions.lock().unwrap();
        assert!(
            registry.pending_connects.is_empty(),
            "the transient lifecycle is released"
        );
        assert_eq!(
            registry.sessions.len(),
            2,
            "owner and alias remain closing tombstones until cleanup"
        );
        registry.remove_url("http://127.0.0.1:1");
        assert!(registry.sessions.is_empty());
    }

    #[test]
    fn an_unknown_id_names_the_sessions_that_exist() {
        let mut registry = Registry::default();
        let empty = registry.url("s1").unwrap_err();
        assert!(empty.contains("no sessions yet"), "{empty}");

        registry.insert("http://127.0.0.1:1".into(), None, None, None);
        registry.insert("http://127.0.0.1:2".into(), None, None, None);
        let unknown = registry.url("s9").unwrap_err();
        assert!(unknown.contains("s1, s2"), "{unknown}");
    }

    #[test]
    fn removing_a_session_forgets_it_and_does_not_reuse_its_id() {
        let mut registry = Registry::default();
        registry.insert("http://127.0.0.1:1".into(), None, None, None);
        let removed = registry.remove("s1").unwrap();

        assert_eq!(removed.url, "http://127.0.0.1:1");
        assert!(registry.url("s1").is_err());
        assert_eq!(
            registry.insert("http://127.0.0.1:3".into(), None, None, None),
            "s2"
        );
        let Err(message) = registry.remove("s1") else {
            panic!("a removed id must not resolve again");
        };
        assert!(message.contains("unknown session"), "{message}");
    }

    // ---------------------------------------------------- session groups

    fn packet(from: &str, to: &str, seq: u64) -> crate::commands::mcp_net::Packet {
        crate::commands::mcp_net::Packet {
            seq,
            at_ms: 0.0,
            frame: None,
            from: from.into(),
            to: to.into(),
            conn: 1,
            kind: "message",
            size: 1,
            payload_text: Some("x".into()),
        }
    }

    /// A group's default order puts the AUTHORITY first: a client's `Connect`
    /// has nothing to resolve until something is listening, and the same order
    /// is what `step_all` wants.
    #[test]
    fn the_default_role_order_launches_the_server_first() {
        let declared = vec!["client".to_string(), "server".to_string()];
        assert_eq!(group_roles(None, &declared).unwrap(), ["server", "client"]);
    }

    /// Explicit roles are verbatim — including repeats, which is the only way
    /// to ask for two clients — and an unknown one is refused before anything
    /// launches.
    #[test]
    fn explicit_roles_are_taken_verbatim_and_checked() {
        let declared = vec!["client".to_string(), "server".to_string()];
        let asked = ["server".to_string(), "client".to_string(), "client".to_string()];
        assert_eq!(group_roles(Some(&asked), &declared).unwrap(), asked);

        let typo = ["sevrer".to_string()];
        let error = group_roles(Some(&typo), &declared).unwrap_err();
        assert!(error.contains("unknown role"), "{error}");
        assert!(group_roles(Some(&[]), &declared).is_err());
    }

    /// Labels are what the wire log reads by, so a repeated role has to become
    /// two distinguishable names while a unique one stays plain.
    #[test]
    fn repeated_roles_get_numbered_labels() {
        let roles: Vec<String> = ["server", "client", "client"]
            .iter()
            .map(|r| r.to_string())
            .collect();
        assert_eq!(group_labels(&roles), ["server", "client1", "client2"]);
    }

    #[test]
    fn a_project_with_no_entries_is_not_a_group() {
        let error = declared_entries(r#"{"entry":"game.fun"}"#).unwrap_err();
        assert!(error.contains("no `entries`"), "{error}");
        assert_eq!(
            declared_entries(r#"{"entries":{"client":{"file":"game.fun","module":"Client"},"server":{"file":"game.fun","module":"Server"}}}"#).unwrap(),
            ["client", "server"]
        );
    }

    /// The wire filter resolves against the group's real labels, so a typo is
    /// an ERROR rather than an empty result a caller reads as "no traffic".
    #[test]
    fn the_wire_filter_refuses_labels_the_group_does_not_have() {
        let known = vec!["server".to_string(), "client1".to_string()];
        let error = WireFilter::parse(Some("cleint1"), None, &known).unwrap_err();
        assert!(error.contains("unknown session label"), "{error}");
        let error = WireFilter::parse(Some("server"), Some("upward"), &known).unwrap_err();
        assert!(error.contains("unknown direction"), "{error}");
        // A direction with nothing to be relative to is a mistake, not a
        // silently-ignored argument.
        assert!(WireFilter::parse(None, Some("sent"), &known).is_err());
        assert!(WireFilter::parse(Some("server:client1"), Some("sent"), &known).is_err());
    }

    #[test]
    fn the_wire_filter_selects_by_link_and_direction() {
        let known = vec!["server".to_string(), "client1".to_string(), "client2".to_string()];
        let rows = [
            packet("client1", "server", 0),
            packet("server", "client1", 1),
            packet("server", "client2", 2),
        ];
        let matching = |filter: WireFilter| -> Vec<u64> {
            rows.iter().filter(|p| filter.matches(p)).map(|p| p.seq).collect()
        };
        assert_eq!(matching(WireFilter::parse(None, None, &known).unwrap()), [0, 1, 2]);
        assert_eq!(
            matching(WireFilter::parse(Some("client1"), None, &known).unwrap()),
            [0, 1]
        );
        assert_eq!(
            matching(WireFilter::parse(Some("client1"), Some("sent"), &known).unwrap()),
            [0]
        );
        assert_eq!(
            matching(WireFilter::parse(Some("client1"), Some("received"), &known).unwrap()),
            [1]
        );
        assert_eq!(
            matching(WireFilter::parse(Some("server:client2"), None, &known).unwrap()),
            [2]
        );
    }

    /// `/net/deliver` caps its body, so a backlog must be SPLIT rather than
    /// posted whole: posting whole would 413, be re-queued whole, and 413 again
    /// every round — that session's inbound dead for the rest of the run.
    #[test]
    fn a_delivery_batch_is_split_below_the_endpoint_limit() {
        use functor_runtime_common::net::DeliveredEvent;
        let event = |index: usize| DeliveredEvent::Message {
            key: "ws://127.0.0.1:9101/orbs".into(),
            conn: 1,
            text: format!("{index}").repeat(400),
        };
        let events: Vec<DeliveredEvent> = (0..200).map(event).collect();
        let prefix = deliverable_prefix(&events);
        assert!(prefix > 0 && prefix < events.len(), "split at {prefix}");
        assert!(
            serde_json::to_string(&events[..prefix]).unwrap().len() <= MAX_DELIVERY_BYTES + 4096,
            "the chosen prefix stays near the budget"
        );

        // A small backlog is one body.
        let small: Vec<DeliveredEvent> = (0..3).map(event).collect();
        assert_eq!(deliverable_prefix(&small), 3);

        // A SINGLE event over the budget still goes alone: the runtime's own
        // 413 is then the loud answer, rather than a batch stuck forever.
        let huge = vec![DeliveredEvent::Message {
            key: "k".into(),
            conn: 1,
            text: "x".repeat(MAX_DELIVERY_BYTES * 2),
        }];
        assert_eq!(deliverable_prefix(&huge), 1);
    }

    /// A stateful fake runtime: `/state` reports `frame` (= `model.count`),
    /// `POST /time` advances it, refusing with 409 once `frame` reaches
    /// `refuse_at`. Every connection is answered and closed.
    async fn fake_stepping_runtime(refuse_at: Option<u64>) -> String {
        let clock = std::sync::Mutex::new((0u64, 0.0f64));
        fake_runtime(move |head, body| {
            let mut clock = clock.lock().unwrap();
            let (status, reply) = if head.starts_with("get /state") {
                let state = serde_json::json!({
                    "frame": clock.0,
                    "tts": clock.1,
                    "pending_steps": 0,
                    "input": { "held_keys": [], "mouse": { "buttons": {} } },
                    "model": { "count": clock.0 },
                });
                ("200 OK", state.to_string())
            } else if head.starts_with("post /time") {
                let command: serde_json::Value = serde_json::from_str(body).unwrap();
                if command["type"] == "advance" {
                    if refuse_at == Some(clock.0) {
                        ("409 Conflict", "stepping refused".to_string())
                    } else {
                        let frames = command["frames"].as_u64().unwrap();
                        clock.0 += frames;
                        clock.1 += command["dts"].as_f64().unwrap() * frames as f64;
                        ("200 OK", "ok".to_string())
                    }
                } else {
                    ("200 OK", "ok".to_string())
                }
            } else {
                ("200 OK", "{}".to_string())
            };
            (status, reply.into_bytes())
        })
        .await
    }

    /// Serve `answer(lowercased head, body) -> (status, reply)` over HTTP.
    async fn fake_runtime(
        answer: impl Fn(&str, &str) -> (&'static str, Vec<u8>) + Send + Sync + 'static,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let answer = Arc::new(answer);
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let answer = answer.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head, body) = loop {
                        let read = socket.read(&mut chunk).await.unwrap();
                        assert!(read > 0, "fake runtime: request closed early");
                        request.extend_from_slice(&chunk[..read]);
                        let text = String::from_utf8_lossy(&request).to_string();
                        if let Some(split) = text.find("\r\n\r\n") {
                            let head = text[..split].to_ascii_lowercase();
                            let length = head
                                .lines()
                                .find_map(|line| line.strip_prefix("content-length:"))
                                .map(|value| value.trim().parse::<usize>().unwrap())
                                .unwrap_or(0);
                            if text.len() >= split + 4 + length {
                                break (head, text[split + 4..split + 4 + length].to_string());
                            }
                        }
                    };
                    let (status, reply) = answer(&head, &body);
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.len()
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                    socket.write_all(&reply).await.unwrap();
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{address}")
    }

    /// A paused runtime showing frame 9 of a recorded 1..=9 whose invariant
    /// failed at `failing`; a capture of a frame in `broken` answers that
    /// status. Its seeks land in the returned log.
    async fn fake_failed_runtime(
        failing: u64,
        recorded: bool,
        broken: Option<(u64, &'static str)>,
    ) -> (SessionTarget, Arc<std::sync::Mutex<Vec<u64>>>) {
        let seeks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seeks.clone();
        let png =
            functor_runtime_common::frame_capture::encode_rgba_png(16, 16, &[0; 16 * 16 * 4]).unwrap();
        let url = fake_runtime(move |head, body| {
            let mut log = log.lock().unwrap();
            if head.starts_with("get /state") {
                let state = serde_json::json!({
                    "frame": 9,
                    "tts": 0.15,
                    "clock": { "paused": true, "recorded": { "oldest": 1, "newest": 9 } },
                    "invariant": { "frame": failing, "recorded": recorded, "message": "broke" },
                });
                ("200 OK", state.to_string().into_bytes())
            } else if head.starts_with("post /seek") {
                let command: serde_json::Value = serde_json::from_str(body).unwrap();
                log.push(command["frame"].as_u64().unwrap());
                ("200 OK", b"ok".to_vec())
            } else {
                match broken {
                    Some((frame, status)) if log.last() == Some(&frame) => {
                        let body = if status.starts_with("200") { png.clone() } else { b"no pixels".to_vec() };
                        (status, body)
                    }
                    _ => ("200 OK", png.clone()),
                }
            }
        })
        .await;
        (fake_target(url), seeks)
    }

    #[tokio::test]
    async fn a_capture_waits_for_its_frame_or_says_the_runtime_cannot() {
        let url = fake_runtime(|head, _| {
            assert!(head.starts_with("post /capture?frame=12 "), "{head}");
            ("200 OK\r\nx-functor-frame: 13", b"png".to_vec())
        })
        .await;
        let picture = FunctorMcp::new().capture_png(&url, Some(12)).await.unwrap();
        assert_eq!((picture.png.as_slice(), picture.frame), (&b"png"[..], Some(13)));

        let old = fake_runtime(|_, _| ("200 OK", b"png".to_vec())).await;
        let error = FunctorMcp::new().capture_png(&old, Some(12)).await.err().unwrap();
        assert!(error.contains("protocol v70"), "{error}");
        assert_eq!(FunctorMcp::new().capture_png(&old, None).await.unwrap().frame, None);
    }

    #[test]
    fn summary_options_are_optional_and_named() {
        assert_eq!(SceneSummaryOptions::default().path(false), None, "the whole scene stays the default");
        let none = SceneSummaryOptions { kinds: Some(vec![]), limit: None };
        assert_eq!(none.path(false).as_deref(), Some("/scene/summary"), "an empty option still asks for a summary");
        assert_eq!(SceneSummaryOptions::default().path(true).as_deref(), Some("/scene/summary"));
        let trace = TraceSummaryOptions { entries: Some(vec!["a&b".into()]), fields: Some(vec![]), limit: None };
        assert_eq!(trace.path(false).as_deref(), Some("/trace/summary?entry=a%26b"), "encoded; an empty list is none");
        let options = serde_json::json!({ "kinds": ["cube", "model"], "limit": 5 });
        let options: SceneSummaryOptions = sdk_options("sceneSummary", &["kinds", "limit"], Some(&options)).unwrap();
        assert_eq!(options.path(false).as_deref(), Some("/scene/summary?kind=cube,model&limit=5"));
        // An MCP call may use the route's own names.
        let scene: super::SceneArgs = serde_json::from_value(serde_json::json!({ "session": "s", "kind": ["cube"] })).unwrap();
        assert_eq!(scene.options.path(scene.summary).as_deref(), Some("/scene/summary?kind=cube"));
        let trace: super::TraceArgs = serde_json::from_value(serde_json::json!({ "session": "s", "entry": ["tick"] })).unwrap();
        assert_eq!(trace.options.path(trace.summary).as_deref(), Some("/trace/summary?entry=tick"));
        let physics = super::PhysicsOptions { tags: Some(vec!["tile 3,1".into(), "ball".into()]), limit: None };
        assert_eq!(physics.path(), "/physics?tag=tile%203%2C1,ball");
        let ui = super::UiOptions { kinds: Some(vec!["button".into()]), limit: Some(3) };
        assert_eq!((ui.path(), super::UiOptions::default().path()), ("/ui?kind=button&limit=3".into(), "/ui".into()));
        let typo = serde_json::json!({ "kind": ["cube"] });
        let error = sdk_options::<SceneSummaryOptions>("sceneSummary", &["kinds", "limit"], Some(&typo)).err().unwrap();
        assert!(error.contains("no option `kind`: it takes kinds, limit"), "{error}");
    }

    #[test]
    fn capture_labels_are_safe_bounded_names() {
        for (label, safe) in [
            ("menu", "menu"),
            ("boss: phase 2!", "boss-phase-2"),
            ("../../etc/passwd", "etc-passwd"),
            ("--force", "force"),
            ("v1.2_final", "v1.2_final"),
        ] {
            assert_eq!(capture_label(label).as_deref(), Ok(safe));
        }
        assert_eq!(capture_label(&"a".repeat(500)).unwrap().len(), 64);
        assert!(capture_label(" /é\n").unwrap_err().contains("no letters or digits"));
    }

    #[test]
    fn capture_options_name_what_they_take() {
        let options = |value| capture_options(Some(&value));
        assert_eq!(capture_options(None), Ok((None, None)));
        assert_eq!(
            options(serde_json::json!({ "frame": 4, "label": "a b" })),
            Ok((Some(4), Some("a-b".into())))
        );
        for bad in [serde_json::json!({ "frames": 4 }), serde_json::json!({ "frame": -1 }), serde_json::json!(4)] {
            assert!(options(bad).unwrap_err().contains("{ frame, label }"));
        }
    }

    #[test]
    fn a_code_runs_captures_carry_frame_and_label() {
        let mut output = empty_node_code_output();
        output.captures = vec![
            CodeCapture { png: vec![1, 2, 3], frame: Some(7), label: Some("start".into()) },
            CodeCapture { png: vec![4], frame: None, label: None },
        ];
        let summary: serde_json::Value = serde_json::from_str(&node_code_summary(&output).unwrap()).unwrap();
        assert_eq!(
            summary["captures"],
            serde_json::json!([
                { "content_index": 1, "mime_type": "image/png", "bytes": 3, "frame": 7, "label": "start" },
                { "content_index": 2, "mime_type": "image/png", "bytes": 1 },
            ])
        );
    }

    fn fake_target(url: String) -> SessionTarget {
        SessionTarget {
            url,
            operation_gate: Arc::new(tokio::sync::Mutex::new(())),
            quarantined: Arc::new(AtomicBool::new(false)),
            closing: Arc::new(AtomicBool::new(false)),
        }
    }

    #[tokio::test]
    async fn a_failure_is_captured_frame_by_frame_then_the_shown_frame_returns() {
        let (target, seeks) = fake_failed_runtime(8, true, None).await;
        let failure = FunctorMcp::new().record_failure(&target).await.unwrap();
        assert_eq!((failure.frame, &failure.message), (8, &serde_json::Value::from("broke")));
        assert!(failure.gif.starts_with(b"GIF89a"));
        assert_eq!(*seeks.lock().unwrap(), [2, 5, 8, 9]);
    }

    #[tokio::test]
    async fn a_failed_capture_still_returns_to_the_shown_frame() {
        let broken = Some((5, "500 Internal Server Error"));
        let (target, seeks) = fake_failed_runtime(8, true, broken).await;
        let error = FunctorMcp::new().record_failure(&target).await.err().unwrap();
        assert!(error.contains("no pixels"), "{error}");
        assert_eq!(*seeks.lock().unwrap(), [2, 5, 9]);
    }

    #[tokio::test]
    async fn a_step_error_in_a_failures_frames_is_named_beside_its_gif() {
        let failing = Some((5, "200 OK\r\nx-functor-step-error: draw: no field"));
        let (target, seeks) = fake_failed_runtime(8, true, failing).await;
        let failure = FunctorMcp::new().record_failure(&target).await.unwrap();
        assert_eq!(failure.step_error.as_deref(), Some("frame 5: draw: no field"));
        assert!(failure.gif.starts_with(b"GIF89a"));
        assert_eq!(*seeks.lock().unwrap(), [2, 5, 8, 9]);
    }

    /// Refused before any seek: one would drop an unrecorded failing model.
    #[tokio::test]
    async fn a_failure_no_seek_can_show_is_refused() {
        for (failing, recorded, expected) in [
            (9, false, "no recorded step holds this failure"),
            (12, true, "outside the recorded window"),
        ] {
            let (target, seeks) = fake_failed_runtime(failing, recorded, None).await;
            let error = FunctorMcp::new().record_failure(&target).await.err().unwrap();
            assert!(error.contains(expected), "{error}");
            assert!(seeks.lock().unwrap().is_empty());
        }
    }

    /// Run `code` in the real Node runner against [`fake_stepping_runtime`],
    /// through the same protocol driver `run_game_code_unsafe` uses.
    async fn run_code_against_fake_runtime(
        code: &str,
        refuse_at: Option<u64>,
    ) -> (Result<(), String>, NodeCodeOutput) {
        let server = FunctorMcp::new();
        let target = fake_target(fake_stepping_runtime(refuse_at).await);
        let mut child = spawn_node_child(node_executable()).expect("Node.js is installed");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = tokio::io::BufReader::new(child.stdout.take().unwrap());
        let mut output = empty_node_code_output();
        let result = server
            .drive_node_protocol(
                &target,
                code,
                Instant::now() + Duration::from_secs(60),
                &mut stdin,
                &mut stdout,
                &mut CodeInputRestore::default(),
                &mut false,
                &mut output,
            )
            .await;
        output.close_open_spans(result.as_ref().err().map(String::as_str));
        terminate_node_child(&mut child).await.unwrap();
        (result, output)
    }

    fn polling(entry: &serde_json::Value) -> &serde_json::Value {
        assert_eq!(entry["method"], "stepUntil", "{entry}");
        &entry["polling"]
    }

    #[tokio::test]
    async fn step_until_satisfied_immediately_is_one_entry() {
        let (result, output) = run_code_against_fake_runtime(
            "async (game) => (await game.stepUntil((s) => s.model.count === 0)).frame",
            None,
        )
        .await;
        result.unwrap();
        assert!(output.code_error.is_none(), "{:?}", output.code_error);
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], true);
        assert_eq!(entry["seq"], 1);
        assert_eq!(entry["args"]["maxFrames"], 600);
        let polling = polling(entry);
        assert_eq!(polling["reason"], "satisfied");
        assert_eq!(polling["steps"], 0);
        assert_eq!(polling["calls"], 1);
        assert_eq!(entry["result"]["frame"], 0);
        assert_eq!(output.calls_executed, 1);
        assert_eq!(output.return_value, 0);
    }

    #[tokio::test]
    async fn long_step_until_polling_records_one_entry_but_counts_every_call() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => (await game.stepUntil((s) => s.model.count === 300, {
                maxFrames: 1000, dts: 0.5, description: "frame 300",
            })).frame"#,
            None,
        )
        .await;
        result.unwrap();
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], true);
        assert_eq!(entry["args"]["description"], "frame 300");
        let polling = polling(entry);
        assert_eq!(polling["reason"], "satisfied");
        assert_eq!(polling["steps"], 300);
        assert_eq!(polling["simulated_s"], 150.0);
        assert_eq!(polling["calls"], 601);
        assert_eq!(polling["last_seq"], 601);
        assert_eq!(entry["result"]["frame"], 300);
        assert_eq!(entry["result"]["tts"], 150.0);
        assert_eq!(output.calls_executed, 601);
        // Only the one summary entry (plus the return value) was charged.
        let charged = super::json_encoded_len(entry).unwrap()
            + super::json_encoded_len(&output.return_value).unwrap();
        assert_eq!(output.output_budget.retained_text_bytes, charged);
    }

    #[tokio::test]
    async fn exhausted_step_until_is_a_failed_entry_with_its_teaching_error() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => game.stepUntil(() => false, { maxFrames: 5, description: "never" })"#,
            None,
        )
        .await;
        result.unwrap();
        let thrown = output.code_error.as_ref().expect("stepUntil throws");
        assert!(thrown
            .message
            .contains("exhausted 5 frames waiting for never"));
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], false);
        assert_eq!(polling(entry)["reason"], "exhausted");
        assert_eq!(polling(entry)["steps"], 5);
        assert_eq!(entry["result"]["frame"], 5);
        assert!(entry["error"]
            .as_str()
            .unwrap()
            .contains("exhausted 5 frames"));
        assert_eq!(output.calls_executed, 11);
    }

    #[tokio::test]
    async fn a_throwing_step_until_predicate_is_reported() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => game.stepUntil((s) => {
                if (s.model.count === 2) throw new Error("bad predicate");
                return false;
            })"#,
            None,
        )
        .await;
        result.unwrap();
        assert!(output.code_error.unwrap().message.contains("bad predicate"));
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], false);
        assert_eq!(polling(entry)["reason"], "predicate_threw");
        assert_eq!(polling(entry)["steps"], 2);
        assert_eq!(entry["error"], "bad predicate");
    }

    #[tokio::test]
    async fn a_failed_step_inside_step_until_surfaces_its_error() {
        let (result, output) =
            run_code_against_fake_runtime("async (game) => game.stepUntil(() => false)", Some(3))
                .await;
        result.unwrap();
        assert!(output
            .code_error
            .unwrap()
            .message
            .contains("stepping refused"));
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], false);
        assert_eq!(polling(entry)["reason"], "error");
        assert_eq!(polling(entry)["steps"], 3);
        let error = entry["error"].as_str().unwrap();
        assert!(error.contains("step (seq 8) failed"), "{error}");
        assert!(error.contains("stepping refused"), "{error}");
    }

    #[tokio::test]
    async fn sdk_calls_inside_a_step_until_predicate_stay_in_the_trace() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => (await game.stepUntil(async (s) => {
                await game.isKeyDown("w");
                return s.model.count === 2;
            })).frame"#,
            None,
        )
        .await;
        result.unwrap();
        // The span keeps its call-order slot; three predicate calls follow it.
        assert_eq!(output.trace.len(), 4, "{:?}", output.trace);
        assert_eq!(polling(&output.trace[0])["calls"], 5);
        assert_eq!(polling(&output.trace[0])["last_seq"], 7);
        let user: Vec<_> = output.trace[1..]
            .iter()
            .map(|entry| {
                (
                    entry["method"].as_str().unwrap(),
                    entry["seq"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(user, [("state", 2), ("state", 5), ("state", 8)]);
        assert_eq!(output.calls_executed, 8);
    }

    #[tokio::test]
    async fn step_until_trace_steps_records_every_polling_call() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => (await game.stepUntil((s) => s.model.count === 3, {
                trace: "steps",
            })).frame"#,
            None,
        )
        .await;
        result.unwrap();
        let methods: Vec<_> = output
            .trace
            .iter()
            .map(|entry| entry["method"].as_str().unwrap())
            .collect();
        assert_eq!(
            methods,
            ["state", "step", "state", "step", "state", "step", "state"]
        );
        assert_eq!(output.calls_executed, 7);
    }

    #[tokio::test]
    async fn step_until_rejects_an_unknown_trace_mode() {
        let (result, output) = run_code_against_fake_runtime(
            r#"async (game) => game.stepUntil(() => true, { trace: "all" })"#,
            None,
        )
        .await;
        result.unwrap();
        assert!(output
            .code_error
            .unwrap()
            .message
            .contains(r#"trace must be "summary" or "steps""#));
        assert!(output.trace.is_empty());
        assert_eq!(output.calls_executed, 0);
    }

    #[tokio::test]
    async fn an_unfinished_step_until_span_is_closed_as_an_error() {
        // Not awaited: the program completes while the span is still open.
        // The child may exit before the parent answers its in-flight call, so
        // the driver can end Ok or with a closed pipe; the span closes either way.
        let (_, output) =
            run_code_against_fake_runtime("async (game) => { game.stepUntil(() => false); }", None)
                .await;
        assert_eq!(output.trace.len(), 1, "{:?}", output.trace);
        let entry = &output.trace[0];
        assert_eq!(entry["ok"], false);
        assert_eq!(polling(entry)["reason"], "error");
        assert!(entry["error"]
            .as_str()
            .unwrap()
            .contains("ended before stepUntil finished"));
    }

    #[test]
    fn launch_clock_defaults_to_running_and_tts_implies_paused() {
        use super::{launch_clock, LaunchClock};
        let running = LaunchClock { paused: false, tts: None };
        assert_eq!(launch_clock(None, None), Ok(running));
        assert_eq!(launch_clock(Some(false), None), Ok(running));
        assert_eq!(
            launch_clock(Some(true), None),
            Ok(LaunchClock { paused: true, tts: None })
        );
        let pinned = LaunchClock { paused: true, tts: Some(2.5) };
        assert_eq!(launch_clock(None, Some(2.5)), Ok(pinned));
        assert_eq!(launch_clock(Some(true), Some(2.5)), Ok(pinned));
        let refused = launch_clock(Some(false), Some(2.5)).unwrap_err();
        assert!(refused.contains("paused: true"), "{refused}");
        for bad in [-1.0, 1e40] {
            let refused = launch_clock(None, Some(bad)).unwrap_err();
            assert!(refused.contains("0 or more"), "{refused}");
        }
    }

    #[test]
    fn only_the_debug_servers_listening_line_reports_an_address() {
        use super::listening_address;
        assert_eq!(
            listening_address("[debug-server] listening on http://127.0.0.1:4321\r\n"),
            Some("127.0.0.1:4321".parse().unwrap())
        );
        assert_eq!(listening_address("[mcp] listening on http://127.0.0.1:4321/mcp\n"), None);
        assert_eq!(listening_address("log: [debug-server] listening on http://127.0.0.1:1\n"), None);
        assert_eq!(listening_address("[debug-server] listening on http://10.0.0.1:4321\n"), None);
    }

    #[tokio::test]
    async fn the_drain_reports_a_listening_line_split_across_reads_and_keeps_the_log() {
        use super::{drain_into, tail};
        use std::sync::{Arc, Mutex};
        use tokio::io::AsyncReadExt as _;
        let stream = (&b"booting\n[debug-server] listen"[..])
            .chain(&b"ing on http://127.0.0.1:4321\nlater\n"[..]);
        let log = Arc::new(Mutex::new(Vec::new()));
        let (sender, receiver) = tokio::sync::oneshot::channel();
        drain_into(stream, log.clone(), Some(sender)).await.unwrap();
        assert_eq!(receiver.await.unwrap(), "127.0.0.1:4321".parse().unwrap());
        assert_eq!(
            tail(&log),
            "booting\n[debug-server] listening on http://127.0.0.1:4321\nlater\n"
        );
    }

    // The OS gave a crashed game's port to the next launch: the launch is
    // refused before it is asked anything, and the old session can't reach it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_crashed_sessions_port_given_to_a_new_launch_isolates_the_two() {
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = requests.clone();
        let url = fake_runtime(move |_, _| {
            seen.fetch_add(1, Ordering::AcqRel);
            ("200 OK", b"[]".to_vec())
        })
        .await;
        let address: std::net::SocketAddr = url.strip_prefix("http://").unwrap().parse().unwrap();
        let mut crashed = tokio::process::Command::new("false").spawn().unwrap();
        crashed.wait().await.unwrap();
        let server = FunctorMcp::new();
        let session = server.sessions.lock().unwrap().insert(url.clone(), Some((crashed, "dead".into())), None, None);

        let exited = |error: String| assert!(error.contains("\"s1\"'s runtime at"), "{error}");
        exited(server.get(&url, "/state").await.unwrap_err());
        exited(server.post(&url, "/input", "{}".into()).await.unwrap_err());
        exited(server.post_binary(&url, "/asset", Vec::new()).await.unwrap_err());
        exited(server.capture_png(&url, None).await.unwrap_err());
        assert!(matches!(
            server.post_advance(&url, "{}".into()).await,
            Err(super::AdvanceRequestError::Rejected(_))
        ));
        // Its group neither drains the new runtime nor delivers to it.
        let mut net = super::NetCoordinator::new();
        net.add_session("server");
        let mut group = super::Group {
            members: vec![super::GroupMember {
                session: session.clone(),
                label: "server".into(),
                role: "server".into(),
                url: url.clone(),
            }],
            net,
            unreachable: Default::default(),
        };
        server.pump_locked(&mut group).await;
        assert!(matches!(
            server.post_delivery(&url, "[]".into()).await,
            super::DeliveryOutcome::NotApplied(_)
        ));

        let launch = || {
            let listening = reported(address);
            (listening, sleeping_child("60"))
        };
        let (listening, mut child) = launch();
        let error = server.await_runtime(listening, &mut child, "expected").await.unwrap_err();
        assert!(error.contains("stop \"s1\""), "{error}");
        assert_eq!(requests.load(Ordering::Acquire), 0, "nothing reached the new runtime");

        // Once the crashed session is stopped, its port is as good as any.
        server.sessions.lock().unwrap().remove(&session).unwrap();
        server.pump_locked(&mut group).await;
        assert_eq!(requests.load(Ordering::Acquire), 0, "a stopped member is not routed");
        server.get(&url, "/state").await.unwrap();
        server.sessions.lock().unwrap().refuse_taken(&url).unwrap();
        // Unless a connect to it is under way.
        let connect = server.reserve_connect(&url);
        server.sessions.lock().unwrap().refuse_taken(&url).unwrap_err();
        drop(connect);
        server.sessions.lock().unwrap().refuse_taken(&url).unwrap();
    }

    #[cfg(unix)]
    fn reported(address: std::net::SocketAddr) -> tokio::sync::oneshot::Receiver<std::net::SocketAddr> {
        let (sender, listening) = tokio::sync::oneshot::channel();
        sender.send(address).unwrap();
        listening
    }

    #[cfg(unix)]
    fn sleeping_child(seconds: &str) -> tokio::process::Child {
        tokio::process::Command::new("sleep").arg(seconds).kill_on_drop(true).spawn().unwrap()
    }

    // Discovery and the clock pin both wait this way.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_request_counts_only_while_the_child_runs() {
        use super::while_running;
        let mut alive = sleeping_child("60");
        assert_eq!(while_running(&mut alive, async { Ok(1) }).await, Ok(1));
        let mut exits = sleeping_child("1");
        let hung = std::future::pending::<Result<(), String>>();
        while_running(&mut exits, hung).await.unwrap_err();
        // Ready together: whichever wins, the answer isn't this child's.
        for _ in 0..32 {
            while_running(&mut exits, async { Ok(()) }).await.unwrap_err();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_child_that_exits_before_reporting_an_address_fails_the_launch() {
        let mut child = tokio::process::Command::new("false").spawn().unwrap();
        let (_, listening) = tokio::sync::oneshot::channel();
        let error = FunctorMcp::new().await_runtime(listening, &mut child, "expected").await.unwrap_err();
        assert!(error.contains("exited before serving a debug server"), "{error}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_child_that_exits_while_discovery_hangs_fails_the_launch_at_once() {
        let url = hanging_http_url().await;
        let mut child = sleeping_child("1");
        let listening = reported(url.strip_prefix("http://").unwrap().parse().unwrap());
        let started = Instant::now();
        let error = FunctorMcp::new().await_runtime(listening, &mut child, "expected").await.unwrap_err();
        assert!(error.contains(&format!("exited before serving {url}")), "{error}");
        assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn the_drain_ignores_a_listening_line_inside_an_over_long_one() {
        use super::{drain_into, LOG_TAIL_BYTES};
        // Cut at the limit, it would read as an address and padding.
        let mut long = b"[debug-server] listening on http://127.0.0.1:1".to_vec();
        long.resize(LOG_TAIL_BYTES + 1, b' ');
        let stream = std::io::Cursor::new(long)
            .chain(&b"[debug-server] listening on http://127.0.0.1:1\n"[..])
            .chain(&b"[debug-server] listening on http://127.0.0.1:2\n"[..]);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        drain_into(stream, Default::default(), Some(sender)).await.unwrap();
        assert_eq!(receiver.await.unwrap(), "127.0.0.1:2".parse().unwrap());
    }

    #[cfg(unix)]
    fn launch_info(id: &str) -> String {
        serde_json::json!({
            "service": super::DEBUG_PROTOCOL_SERVICE,
            "protocol_version": super::REQUIRED_PROTOCOL_VERSION,
            "launch_id": id,
        }).to_string()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_live_child_cannot_claim_another_runtimes_listening_line() {
        let server = FunctorMcp::new();
        let url = fake_runtime(|_, _| {
            ("200 OK", launch_info("different").into_bytes())
        }).await;
        let mut child = sleeping_child("60");
        let listening = reported(url.strip_prefix("http://").unwrap().parse().unwrap());
        let error = server.await_runtime(listening, &mut child, "expected").await.unwrap_err();
        assert!(error.contains("different runtime launch"), "{error}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn redirected_discovery_cannot_claim_the_right_child() {
        let child_url = fake_runtime(|_, _| ("200 OK", launch_info("expected").into_bytes())).await;
        let url = fake_http_url(format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: {child_url}/\r\nContent-Length: 0\r\n\r\n"
        )).await;
        let listening = reported(url.strip_prefix("http://").unwrap().parse().unwrap());
        let mut child = sleeping_child("60");
        let error = FunctorMcp::new().await_runtime(listening, &mut child, "expected").await.unwrap_err();
        assert!(error.contains("307"), "{error}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn owned_requests_and_their_aliases_name_the_launch() {
        let server = FunctorMcp::new();
        let url = fake_runtime(|head, _| {
            if head.starts_with("get /launch/expected/ ") {
                return ("200 OK", launch_info("expected").into_bytes());
            }
            // A replacement would accept an unscoped command.
            if head.starts_with("post /launch/expected/profile ") {
                return ("409 Conflict", b"different runtime launch".to_vec());
            }
            ("200 OK", head.lines().next().unwrap().as_bytes().to_vec())
        }).await;
        let child = || sleeping_child("60");
        let id = server.sessions.lock().unwrap().insert(
            url.clone(), Some((child(), "expected".into())), None, None,
        );
        let (alias, _) = server.attach(&url, std::future::pending()).await.unwrap();
        let response = server.profile_functions(super::Parameters(super::ProfileArgs {
            session: alias.clone(), frames: Some(1),
        })).await.unwrap();
        assert_eq!(response.is_error, Some(true));
        let message = serde_json::to_value(&response.content[0]).unwrap();
        assert!(message["text"].as_str().unwrap().contains("409"), "{message}");
        let (read, target) = {
            let mut registry = server.sessions.lock().unwrap();
            let read = registry.read_url(&alias).unwrap();
            let target = registry.target(&id).unwrap();
            // Stop and reuse the port between resolution and dispatch.
            registry.remove_url(&url);
            registry.insert(url.clone(), Some((child(), "replacement".into())), None, None);
            (read, target)
        };
        let get = server.get(&read, "/state?model=0").await.unwrap();
        assert!(get.starts_with("get /launch/expected/state?model=0 "), "{get}");
        let post = server.post(&target.url, "/reset", String::new()).await.unwrap();
        assert!(post.starts_with("post /launch/expected/reset "), "{post}");
    }

    const FIRST: &str = "9879701b-b354-4313-9b45-041f92053601";

    #[cfg(unix)]
    #[tokio::test]
    async fn a_rebound_debug_listener_never_dispatches_a_stale_mcp_reset() {
        let server = FunctorMcp::new();
        let original = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = original.local_addr().unwrap();
        let url = format!("http://{address}");
        let id = server.sessions.lock().unwrap().insert(
            url.clone(), Some((sleeping_child("60"), FIRST.into())), None, None,
        );
        let target = server.target(&id).await.unwrap();
        server.sessions.lock().unwrap().remove_url(&url);
        drop(original);

        // A real debug server without this launch ID now owns the same port.
        let (_, requests) = functor_runtime_common::debug_http::spawn(address).unwrap();
        let error = server.post(&target.url, "/reset", String::new()).await.unwrap_err();
        assert!(error.contains("409"), "{error}");
        assert!(matches!(requests.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn only_a_local_launch_uuid_is_reserved() {
        for host in ["127.0.0.1", "[::1]", "localhost", "localhost."] {
            let base = format!("http://{host}:1234");
            assert!(super::launch_scoped(&format!("{base}/launch/{FIRST}")));
            assert!(!super::launch_scoped(&format!("{base}/gateway/launch/{FIRST}")));
            assert!(!super::launch_scoped(&format!("{base}/?next=/launch/{FIRST}")));
        }
    }

    #[tokio::test]
    async fn a_gateway_can_mount_a_game_below_the_launch_prefix() {
        let url = fake_runtime(|_, _| {
            ("200 OK", functor_runtime_common::debug_protocol::discovery_json().into_bytes())
        }).await;
        let server = FunctorMcp::new();
        for mount in ["/launch/counter", "/launch/games/counter"] {
            let base = format!("{url}{mount}");
            let (id, _) = server.attach(&base, std::future::pending()).await.unwrap();
            assert_eq!(server.read_url(&id).await.unwrap(), base);
            assert!(std::ptr::eq(server.runtime_http(&base), &server.http));
        }
    }

    #[tokio::test]
    async fn launch_scoped_commands_never_follow_redirects() {
        let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let addr = destination.local_addr().unwrap();
        let url = fake_http_url(format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{addr}/reset\r\nContent-Length: 0\r\n\r\n"
        )).await;
        let error = FunctorMcp::new().post(&format!("{url}/launch/{FIRST}"), "/reset", String::new())
            .await.unwrap_err();
        assert!(error.contains("307"), "{error}");
        assert_eq!(destination.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_attach_cannot_outlive_the_launch_it_discovered() {
        let server = FunctorMcp::new();
        let url = "http://127.0.0.1:1234";
        let session = server.sessions.lock().unwrap().insert(
            url.into(), Some((sleeping_child("60"), FIRST.into())), None, None,
        );
        server.reserve_connect(url).finish().unwrap();
        let pending = server.reserve_connect(url);
        assert_eq!(pending.endpoint, format!("{url}/launch/{FIRST}"));
        let error = server.attach(&pending.endpoint, std::future::pending()).await.unwrap_err();
        assert!(error.contains("without /launch/"), "{error}");
        let member = super::GroupMember {
            session, label: "first".into(), role: "client".into(), url: url.into(),
        };
        assert!(server.abandon_group_members(&[member]).await.is_empty());
        assert!(pending.finish().unwrap_err().contains("stopping"));
        assert!(server.sessions.lock().unwrap().sessions.is_empty());
    }

    // The address comes from the child, and an answer there counts only while
    // the child lives: after it exits, someone else may hold the port.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_adopts_the_reported_address_only_while_the_child_lives() {
        let discovery = launch_info("expected");
        for exits_while_answering in [false, true] {
            let mut child = sleeping_child("60");
            let pid = child.id().unwrap().to_string();
            let reply = discovery.clone();
            let url = fake_runtime(move |_, _| {
                if exits_while_answering {
                    let run = |program: &str, args: &[&str]| {
                        std::process::Command::new(program).args(args).output().unwrap()
                    };
                    assert!(run("kill", &["-9", &pid]).status.success());
                    // Dead but unreaped (`Z`), or already reaped (no output).
                    let dead = (0..2000).any(|_| {
                        std::thread::sleep(Duration::from_millis(5));
                        matches!(run("ps", &["-o", "stat=", "-p", &pid]).stdout.first(), None | Some(b'Z'))
                    });
                    assert!(dead, "the killed child is still running");
                }
                ("200 OK", reply.clone().into_bytes())
            })
            .await;
            let address = url.strip_prefix("http://").unwrap().parse().unwrap();
            let listening = reported(address);
            let launched = FunctorMcp::new().await_runtime(listening, &mut child, "expected").await;
            if exits_while_answering {
                let error = launched.unwrap_err();
                assert!(error.contains(&format!("exited before serving {url}")), "{error}");
            } else {
                assert_eq!(launched.unwrap().0, address);
            }
        }
    }

    #[test]
    fn runtime_args_pass_paused_to_the_runner() {
        use super::runtime_args;
        let args = |paused, embedder_net| -> Vec<String> {
            runtime_args(
                std::path::Path::new("/game"),
                Some("server"),
                "--headless",
                paused,
                embedder_net,
            )
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
        };
        assert_eq!(
            args(false, false),
            ["-d", "/game", "--entry", "server", "run", "native", "--debug-port", "0", "--headless"]
        );
        assert_eq!(
            args(true, true)[8..],
            ["--headless", "--paused", "--net-transport", "embedder"]
        );
    }
}
