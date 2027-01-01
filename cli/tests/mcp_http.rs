//! `functor mcp --http`: the token gate, tool parity with stdio, `app_context`,
//! `--no-unsafe-code`, `--attach`, the `--app-url` view tools, and shutdown — against the real binary, no GPU (docs/mcp.md).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const TOKEN: &str = "test-token-0123456789";

fn functor() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_functor"));
    command.env_remove("FUNCTOR_MCP_TOKEN").env_remove("FUNCTOR_NODE");
    command
}

/// `functor mcp --http 0 <extra>` with the token set; its URL from stderr.
struct HttpServer {
    child: Child,
    stdin: Option<ChildStdin>,
    url: String,
}

impl HttpServer {
    fn start(extra: &[&str]) -> Self {
        Self::start_env(extra, &[])
    }

    /// As `start`, with `env` set too.
    fn start_env(extra: &[&str], env: &[(&str, &str)]) -> Self {
        let mut child = functor()
            .args(["mcp", "--http", "0"])
            .args(extra)
            .env("FUNCTOR_MCP_TOKEN", TOKEN)
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn functor mcp --http");
        let stdin = child.stdin.take();
        let (tx, rx) = mpsc::channel();
        let stderr = child.stderr.take().unwrap();
        // Forward lines (and keep draining so the child never blocks on a full pipe).
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        const MARK: &str = "[mcp] listening on ";
        let deadline = Instant::now() + Duration::from_secs(30);
        let url = loop {
            let line = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("the server printed its listening line");
            if let Some(url) = line.strip_prefix(MARK) {
                break url.to_string();
            }
        };
        assert!(url.starts_with("http://127.0.0.1:") && url.ends_with("/mcp"), "{url}");
        Self { child, stdin, url }
    }

    fn base(&self) -> &str {
        self.url.trim_end_matches("/mcp")
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap()
}

/// POST one JSON-RPC message to `/mcp`; returns (status, session id, body).
fn post_mcp(
    url: &str,
    token: Option<&str>,
    session: Option<&str>,
    message: &Value,
) -> (u16, Option<String>, String) {
    let mut request = client()
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(message.to_string());
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(session) = session {
        request = request.header("Mcp-Session-Id", session);
    }
    let response = request.send().unwrap();
    let status = response.status().as_u16();
    let session = response
        .headers()
        .get("mcp-session-id")
        .map(|value| value.to_str().unwrap().to_string());
    (status, session, response.text().unwrap())
}

/// The JSON-RPC response with `id` from an SSE (or plain JSON) body.
fn response_with_id(body: &str, id: u64) -> Value {
    body.lines()
        .map(|line| line.strip_prefix("data:").unwrap_or(line))
        .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
        .find(|message| message["id"] == id)
        .unwrap_or_else(|| panic!("no response {id} in {body}"))
}

/// An initialized MCP session over HTTP.
struct HttpMcp {
    url: String,
    session: String,
    next_id: u64,
}

impl HttpMcp {
    fn connect(url: &str) -> Self {
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "mcp-http-test", "version": "0"}}});
        let (status, session, body) = post_mcp(url, Some(TOKEN), None, &init);
        assert_eq!(status, 200, "{body}");
        assert!(response_with_id(&body, 0)["result"]["serverInfo"].is_object(), "{body}");
        let session = session.expect("an Mcp-Session-Id header");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let (status, _, _) = post_mcp(url, Some(TOKEN), Some(&session), &initialized);
        assert_eq!(status, 202);
        Self { url: url.to_string(), session, next_id: 1 }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.response(method, params)["result"].clone()
    }

    /// The whole JSON-RPC response (`result` or `error`).
    fn response(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let (status, _, body) = post_mcp(&self.url, Some(TOKEN), Some(&self.session), &message);
        assert_eq!(status, 200, "{body}");
        response_with_id(&body, id)
    }

    /// A tool call's text, asserting it succeeded.
    fn call(&mut self, tool: &str, arguments: Value) -> String {
        let result = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        assert_ne!(result["isError"], true, "{tool}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

fn tool_names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// Run `functor mcp <extra>` over stdio: initialize, then each request in
/// order; returns their results. Closing stdin ends the server.
fn stdio_requests(extra: &[&str], requests: &[(&str, Value)]) -> Vec<Value> {
    let responses = stdio_responses(extra, requests);
    responses.into_iter().map(|response| response["result"].clone()).collect()
}

/// As [`stdio_requests`], but the whole responses (`result` or `error`), in
/// request order whatever order they arrived in.
fn stdio_responses(extra: &[&str], requests: &[(&str, Value)]) -> Vec<Value> {
    let mut child = functor()
        .arg("mcp")
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut send = |message: Value| writeln!(stdin, "{message}").unwrap();
    send(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "mcp-http-test", "version": "0"}}}));
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    for (id, (method, params)) in requests.iter().enumerate() {
        send(json!({"jsonrpc": "2.0", "id": id + 1, "method": method, "params": params}));
    }
    let mut results = Vec::new();
    let mut line = String::new();
    while results.len() < requests.len() {
        line.clear();
        assert!(stdout.read_line(&mut line).unwrap() > 0, "stdio server closed early");
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"].as_u64().is_some_and(|id| id > 0) {
            results.push(message);
        }
    }
    drop(stdin);
    assert!(wait_exit(&mut child, Duration::from_secs(10)).is_some());
    results.sort_by_key(|message| message["id"].as_u64());
    results
}

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// A request's head, read a byte at a time up to its blank line.
fn read_head(stream: &mut std::net::TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).to_string()
}

/// The body of the request with `head`.
fn read_body(stream: &mut std::net::TcpStream, head: &str) -> Vec<u8> {
    let length = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    body
}

/// A stand-in debug runtime answering `GET /` (discovery) and `GET /state`.
fn fake_debug_runtime() -> String {
    tunnelled_runtime(Default::default())
}

fn answers(url: &str) -> bool {
    client()
        .get(format!("{url}/state"))
        .timeout(Duration::from_secs(2))
        .send()
        .is_ok_and(|response| response.status().is_success())
}

#[test]
fn http_without_the_token_env_is_a_startup_error() {
    let output = functor().args(["mcp", "--http", "0"]).stdin(Stdio::null()).output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("FUNCTOR_MCP_TOKEN"), "{stderr}");
    assert_eq!(stderr.trim().lines().count(), 1, "{stderr}");
    // A token that could never match a header (here a trailing newline) too.
    let output = functor()
        .args(["mcp", "--http", "0"])
        .env("FUNCTOR_MCP_TOKEN", format!("{TOKEN}\n"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("FUNCTOR_MCP_TOKEN"));
}

#[test]
fn requests_without_the_exact_token_get_401() {
    let server = HttpServer::start(&[]);
    let ping = json!({"jsonrpc": "2.0", "id": 0, "method": "ping"});
    for token in [None, Some("wrong"), Some("test-token-012345678"), Some("test-token-01234567890")] {
        let (status, _, _) = post_mcp(&server.url, token, None, &ping);
        assert_eq!(status, 401, "token {token:?}");
    }
    // A non-Bearer scheme carrying the right secret is still refused.
    let status = client()
        .post(&server.url)
        .header("Authorization", format!("Basic {TOKEN}"))
        .send()
        .unwrap()
        .status();
    assert_eq!(status, 401);
    // The scheme is case-insensitive (RFC 9110); the token is not.
    let auth = |value: String| {
        let request = client().post(&server.url).header("Authorization", value);
        request.send().unwrap().status().as_u16()
    };
    assert_eq!(auth(format!("bearer {}", TOKEN.to_uppercase())), 401);
    assert_ne!(auth(format!("bearer {TOKEN}")), 401);
    // rmcp's loopback `Host` check stays on behind the token (DNS rebinding).
    let status = client()
        .post(&server.url)
        .bearer_auth(TOKEN)
        .header("Host", "attacker.example")
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(ping.to_string())
        .send()
        .unwrap()
        .status();
    assert_eq!(status, 403);
}

#[test]
fn http_lists_the_stdio_tools_plus_app_context_and_none_reserved() {
    let server = HttpServer::start(&[]);
    let http = tool_names(&HttpMcp::connect(&server.url).request("tools/list", json!({})));
    let stdio = tool_names(&stdio_requests(&[], &[("tools/list", json!({}))])[0]);
    let mut expected = stdio.clone();
    expected.push("app_context".to_string());
    expected.sort();
    assert_eq!(http, expected);
    assert!(http.contains(&"get_state".to_string()));
    assert!(http.contains(&"run_game_code_unsafe".to_string()));
    // An embedding agent runner reserves these for its own tools.
    for reserved in ["report_status", "report_evidence", "report_result", "approve", "merge_pr"] {
        assert!(!http.contains(&reserved.to_string()), "{reserved}");
    }
}

#[test]
fn app_context_returns_what_was_last_put() {
    let server = HttpServer::start(&[]);
    let mut mcp = HttpMcp::connect(&server.url);
    let none: Value = serde_json::from_str(&mcp.call("app_context", json!({}))).unwrap();
    assert_eq!(none["context"], Value::Null, "{none}");

    let endpoint = format!("{}/app-context", server.base());
    let put = |token: Option<&str>, body: String| {
        let mut request = client().put(&endpoint).body(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        request.send().unwrap().status().as_u16()
    };
    let context = json!({"view": "game", "file": "game.fun", "session": "s1"});
    assert_eq!(put(None, context.to_string()), 401);
    assert_eq!(put(Some("wrong"), context.to_string()), 401);
    assert_eq!(put(Some(TOKEN), "[1, 2]".into()), 400);
    assert_eq!(put(Some(TOKEN), "{not json".into()), 400);
    assert_eq!(put(Some(TOKEN), context.to_string()), 204);
    let huge = json!({"file": "x".repeat(70 * 1024)}).to_string();
    assert_eq!(put(Some(TOKEN), huge), 413);

    let got: Value = serde_json::from_str(&mcp.call("app_context", json!({}))).unwrap();
    assert_eq!(got["context"], context, "the oversize body did not replace it");

    // Over stdio no app can set one, so the tool is not there.
    let call = json!({"name": "app_context", "arguments": {}});
    let stdio = &stdio_responses(&[], &[("tools/call", call)])[0];
    assert!(stdio["error"].is_object(), "{stdio}");
}

/// `--no-unsafe-code` (the desktop app's tool server): the arbitrary-code tool
/// is unlisted and refused on both transports; the rest stay.
#[test]
fn no_unsafe_code_hides_and_refuses_the_code_runner() {
    const UNSAFE: &str = "run_game_code_unsafe";
    let call = json!({"name": UNSAFE, "arguments": {"session": "s1", "code": "async () => 1"}});
    let server = HttpServer::start(&["--no-unsafe-code"]);
    let mut mcp = HttpMcp::connect(&server.url);
    let http = tool_names(&mcp.request("tools/list", json!({})));
    assert!(!http.contains(&UNSAFE.to_string()) && http.contains(&"get_state".to_string()), "{http:?}");
    assert!(!http.contains(&"node_runtime".to_string()), "{http:?}");
    let refused = mcp.response("tools/call", call.clone());
    assert!(refused["error"]["message"].as_str().unwrap().contains("not found"), "{refused}");

    let stdio = stdio_responses(&["--no-unsafe-code"], &[("tools/list", json!({})), ("tools/call", call)]);
    let names = tool_names(&stdio[0]["result"]);
    assert!(!names.contains(&UNSAFE.to_string()) && names.contains(&"get_state".to_string()), "{names:?}");
    assert!(stdio[1]["error"]["message"].as_str().unwrap().contains("not found"), "{}", stdio[1]);
}

/// An executable script standing in for `node`, alone in its directory.
#[cfg(unix)]
struct FakeNode(tempfile::TempDir);

#[cfg(unix)]
impl FakeNode {
    fn new(body: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Written by a child: a file this process holds open for writing can
        // be inherited by another test's fork, and running it then fails with
        // "Text file busy".
        let wrote = Command::new("/bin/sh")
            .args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\" && chmod 755 \"$0\""])
            .arg(dir.path().join("node"))
            .arg(body)
            .status()
            .unwrap();
        assert!(wrote.success());
        Self(dir)
    }

    fn path(&self) -> String {
        self.0.path().join("node").to_str().unwrap().to_string()
    }

    /// The lines the script appended to `runs` beside itself.
    fn runs(&self) -> String {
        std::fs::read_to_string(self.0.path().join("runs")).unwrap_or_default()
    }

    /// Wait for the first run, before any tool call asked for one.
    fn wait_for_startup_run(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.runs().is_empty() {
            assert!(Instant::now() < deadline, "the server probed Node at startup");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn node_runtime(mcp: &mut HttpMcp) -> Value {
    serde_json::from_str(&mcp.call("node_runtime", json!({}))).unwrap()
}

/// The real Node on this machine: `[execPath, version]`, asked directly.
fn real_node() -> Value {
    let code = "console.log(JSON.stringify([process.execPath, process.version]))";
    let args = ["--input-type=module", "--eval", code];
    let output = Command::new("node").args(args).output().expect("Node.js is installed");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// A script running the real Node, made to believe it is 18.
#[cfg(unix)]
fn node_18() -> String {
    format!(
        r#"exec {} --import 'data:text/javascript,
for (const [key, value] of [["version", "v18.19.1"], ["versions", {{ node: "18.19.1" }}]])
  Object.defineProperty(process, key, {{ value }});' "$@""#,
        real_node()[0]
    )
}

/// Every launch checks the version, so a Node switched after the check that
/// `node_runtime` reports is still refused.
#[cfg(unix)]
#[test]
fn a_node_switched_to_an_old_one_is_refused() {
    let new = format!("exec {} \"$@\"", real_node()[0]);
    let fake = FakeNode::new(&format!("if [ ! -e \"$0.old\" ]; then {new}; fi\n{}", node_18()));
    let runtime = fake_debug_runtime();
    let server = HttpServer::start_env(&["--attach", &runtime], &[("FUNCTOR_NODE", &fake.path())]);
    let mut mcp = HttpMcp::connect(&server.url);
    node_runtime(&mut mcp);
    std::fs::write(format!("{}.old", fake.path()), "").unwrap();
    let ran = fake.0.path().join("ran");
    let code = format!("async () => (await import('node:fs')).writeFileSync({ran:?}, '')");
    let error = call_error(&mut mcp, "run_game_code_unsafe", json!({"session": "s1", "code": code}));
    assert!(error.contains("found v18.19.1") && error.contains("set FUNCTOR_NODE"), "{error}");
    assert!(!ran.exists());
}

#[test]
fn node_runtime_reports_the_default_node_before_any_game() {
    let server = HttpServer::start(&[]);
    let node = node_runtime(&mut HttpMcp::connect(&server.url));
    let real = real_node();
    assert_eq!(node, json!({"command": "node", "path": real[0], "version": real[1]}));
}

/// `FUNCTOR_NODE` wins over `node` on PATH, is probed once however often it is
/// asked for or runs code, and is what runs the code.
#[cfg(unix)]
#[test]
fn functor_node_is_probed_once_and_runs_the_code() {
    let real = real_node();
    let fake = FakeNode::new(&format!("echo run >> \"$(dirname \"$0\")/runs\"\nexec {} \"$@\"", real[0]));
    let runtime = fake_debug_runtime();
    let server = HttpServer::start_env(&["--attach", &runtime], &[("FUNCTOR_NODE", &fake.path())]);
    fake.wait_for_startup_run();
    let mut mcp = HttpMcp::connect(&server.url);
    for _ in 0..3 {
        let node = node_runtime(&mut mcp);
        assert_eq!(node, json!({"command": fake.path(), "path": real[0], "version": real[1]}));
    }
    let code = json!({"session": "s1", "code": "async (game) => (await game.state()).model.count"});
    for _ in 0..2 {
        let ran: Value = serde_json::from_str(&mcp.call("run_game_code_unsafe", code.clone())).unwrap();
        assert_eq!(ran["return_value"], 7, "{ran}");
    }
    assert_eq!(fake.runs(), "run\n".repeat(3), "the probe, then each code call");
}

/// An old, missing or non-Node executable fails both tools with what was
/// selected and the fix; every other tool still works.
#[cfg(unix)]
#[test]
fn an_unusable_node_is_named_and_spares_the_other_tools() {
    let old = FakeNode::new(&node_18());
    let real = real_node();
    let other = FakeNode::new("echo 'not node' >&2; exit 3");
    let endless = FakeNode::new("exec yes");
    let runtime = fake_debug_runtime();
    for (node, says) in [
        (old.path(), vec!["v18.19.1", real[0].as_str().unwrap(), "Node.js 20 or newer"]),
        (other.path(), vec!["did not start as Node.js 20", "not node"]),
        (endless.path(), vec!["did not start as Node.js 20", "invalid protocol JSON"]),
        ("/nowhere/node".to_string(), vec!["was not found", "Node.js 20 or newer"]),
        (std::env::temp_dir().to_str().unwrap().to_string(), vec!["could not start"]),
    ] {
        let server = HttpServer::start_env(&["--attach", &runtime], &[("FUNCTOR_NODE", &node)]);
        let mut mcp = HttpMcp::connect(&server.url);
        let error = call_error(&mut mcp, "node_runtime", json!({}));
        for text in says.into_iter().chain([node.as_str(), "set FUNCTOR_NODE"]) {
            assert!(error.contains(text), "{text:?} in {error}");
        }
        let code = json!({"session": "s1", "code": "async () => 1"});
        assert_eq!(call_error(&mut mcp, "run_game_code_unsafe", code), error);
        assert!(mcp.call("get_state", json!({"session": "s1"})).contains("model"));
    }
}

/// A failure is not remembered: Node installed later works without a restart.
/// `timeout_ms` covers the check that finds it and the code together.
#[cfg(unix)]
#[test]
fn a_node_installed_later_is_found_within_the_calls_timeout() {
    let fake = FakeNode::new(&format!("sleep 1\nexec {} \"$@\"", real_node()[0]));
    let (script, away) = (fake.0.path().join("node"), fake.0.path().join("away"));
    std::fs::rename(&script, &away).unwrap();
    let runtime = fake_debug_runtime();
    let server = HttpServer::start_env(&["--attach", &runtime], &[("FUNCTOR_NODE", &fake.path())]);
    let mut mcp = HttpMcp::connect(&server.url);
    assert!(call_error(&mut mcp, "node_runtime", json!({})).contains("was not found"));
    std::fs::rename(&away, &script).unwrap();
    // A second for the check, then another to launch the code's own Node.
    let mut code = json!({"session": "s1", "code": "async () => 1", "timeout_ms": 1900});
    let error = call_error(&mut mcp, "run_game_code_unsafe", code.clone());
    assert!(error.contains("1900ms wall-clock timeout"), "{error}");
    code["timeout_ms"] = json!(30_000);
    let ran: Value = serde_json::from_str(&mcp.call("run_game_code_unsafe", code)).unwrap();
    assert_eq!(ran["return_value"], 1, "{ran}");
}

/// A wrapper may leave a process behind holding its output open.
#[cfg(unix)]
#[test]
fn a_wrapper_with_a_background_process_works() {
    let fake = FakeNode::new(&format!("sleep 30 &\nexec {} \"$@\"", real_node()[0]));
    let server = HttpServer::start_env(&[], &[("FUNCTOR_NODE", &fake.path())]);
    let node = node_runtime(&mut HttpMcp::connect(&server.url));
    assert_eq!(node["version"], real_node()[1]);
}

/// A Node that hangs holds up neither startup nor
/// other tools; what needs it fails within one probe's time, or its own.
#[cfg(unix)]
#[test]
fn a_hanging_node_does_not_hold_up_the_server() {
    let fake = FakeNode::new("echo run >> \"$(dirname \"$0\")/runs\"\nexec sleep 60");
    let runtime = fake_debug_runtime();
    let server = HttpServer::start_env(&["--attach", &runtime], &[("FUNCTOR_NODE", &fake.path())]);
    fake.wait_for_startup_run();
    let started = Instant::now();
    let mut mcp = HttpMcp::connect(&server.url);
    mcp.call("api_reference", json!({"query": "cube"}));
    let code = json!({"session": "s1", "code": "async () => 1", "timeout_ms": 200});
    let error = call_error(&mut mcp, "run_game_code_unsafe", code);
    assert!(error.contains("200ms wall-clock timeout during the Node check"), "{error}");
    // Still the startup probe, which gives Node 10 s.
    assert_eq!(fake.runs(), "run\n");
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());

    // The same session's other calls go ahead of a code call waiting on Node.
    let url = server.url.clone();
    let waiting = std::thread::spawn(move || {
        let code = json!({"session": "s1", "code": "async () => 1"});
        call_error(&mut HttpMcp::connect(&url), "run_game_code_unsafe", code)
    });
    std::thread::sleep(Duration::from_millis(300));
    let paused = Instant::now();
    mcp.call("pause", json!({"session": "s1", "tts": 0.0}));
    assert!(paused.elapsed() < Duration::from_secs(4), "{:?}", paused.elapsed());
    assert!(!waiting.is_finished(), "pause waited for the Node check");

    let error = call_error(&mut mcp, "node_runtime", json!({}));
    assert_eq!(waiting.join().unwrap(), error);
    assert!(error.contains("did not start within 10s"), "{error}");
    assert!(error.contains(&fake.path()) && error.contains("set FUNCTOR_NODE"), "{error}");
    assert_eq!(fake.runs(), "run\n", "it waited for the startup probe, not its own");

    // A retry goes on for later callers when the one that began it gives up.
    let code = json!({"session": "s1", "code": "async () => 1", "timeout_ms": 1000});
    for _ in 0..2 {
        let error = call_error(&mut mcp, "run_game_code_unsafe", code.clone());
        assert!(error.contains("1000ms wall-clock timeout during the Node check"), "{error}");
    }
    assert_eq!(fake.runs(), "run\nrun\n");
}

#[test]
fn attach_makes_game_tools_work_without_a_launch() {
    let runtime = fake_debug_runtime();
    let attach = format!("{runtime}/");
    let server = HttpServer::start(&["--attach", &attach]);
    let mut mcp = HttpMcp::connect(&server.url);
    let sessions = mcp.call("list_sessions", json!({}));
    assert!(sessions.contains(&runtime) && sessions.contains("\"s1\""), "{sessions}");
    let state: Value = serde_json::from_str(&mcp.call("get_state", json!({"session": "s1"}))).unwrap();
    assert_eq!(state["model"]["count"], 7);

    // Same over stdio.
    let stdio = &stdio_requests(
        &["--attach", &runtime],
        &[("tools/call", json!({"name": "get_state", "arguments": {"session": "s1"}}))],
    )[0];
    assert!(stdio["content"][0]["text"].as_str().unwrap().contains("\"frame\":42"), "{stdio}");
}

/// A debug runtime behind a device tunnel: while `away` it answers every
/// request 503 as the tunnel does, else as [`fake_debug_runtime`].
fn tunnelled_runtime(away: std::sync::Arc<std::sync::atomic::AtomicBool>) -> String {
    tunnelled_runtime_on(TcpListener::bind("127.0.0.1:0").unwrap(), away)
}

fn tunnelled_runtime_on(
    listener: TcpListener,
    away: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> String {
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let head = read_head(&mut stream);
            read_body(&mut stream, &head);
            let path = head.split_whitespace().nth(1).unwrap_or("");
            let (status, body) = match (away.load(std::sync::atomic::Ordering::SeqCst), path) {
                (true, _) => ("503 Service Unavailable", "the headset is away; try again when it is back".to_string()),
                (false, "/") => ("200 OK", json!({"service": "functor debug runtime", "protocol_version": 8}).to_string()),
                (false, _) => ("200 OK", json!({"frame": 42, "tts": 0.7, "model": {"count": 7}}).to_string()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

/// The tool call's error text, asserting it failed.
fn call_error(mcp: &mut HttpMcp, tool: &str, arguments: Value) -> String {
    let result = mcp.request("tools/call", json!({"name": tool, "arguments": arguments}));
    assert_eq!(result["isError"], true, "{tool}: {result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// A headset that is away when the server starts: the server listens with
/// its session, a game tool says why at once, and once it is back the same
/// session works.
#[test]
fn attach_to_an_away_headset_keeps_its_session_until_it_is_back() {
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let runtime = tunnelled_runtime(away.clone());
    let server = HttpServer::start(&["--attach", &runtime]);
    let mut mcp = HttpMcp::connect(&server.url);
    let sessions = mcp.call("list_sessions", json!({}));
    assert!(sessions.contains("\"s1\"") && sessions.contains("\"alive\":false"), "{sessions}");
    let asked = Instant::now();
    let error = call_error(&mut mcp, "get_state", json!({"session": "s1"}));
    assert!(asked.elapsed() < Duration::from_secs(3), "answered in {:?}", asked.elapsed());
    assert!(error.contains("the headset is away; try again when it is back"), "{error}");
    // Non-game tools are unaffected.
    assert!(mcp.call("api_reference", json!({"query": "Ui.row"})).contains("Ui.row"));

    away.store(false, std::sync::atomic::Ordering::SeqCst);
    let state: Value = serde_json::from_str(&mcp.call("get_state", json!({"session": "s1"}))).unwrap();
    assert_eq!(state["model"]["count"], 7);
    // Away again: said by the tunnel's answer, and the server lives on.
    away.store(true, std::sync::atomic::Ordering::SeqCst);
    let error = call_error(&mut mcp, "get_state", json!({"session": "s1"}));
    assert!(error.contains("503") && error.contains("the headset is away"), "{error}");
    away.store(false, std::sync::atomic::Ordering::SeqCst);
    mcp.call("get_state", json!({"session": "s1"}));
}

/// A local game that stopped (nothing listens): the session is kept and
/// works once a runtime listens there again.
#[test]
fn attach_to_a_dead_url_keeps_its_session() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let dead = format!("http://{addr}");
    let server = HttpServer::start(&["--attach", &dead]);
    let mut mcp = HttpMcp::connect(&server.url);
    let asked = Instant::now();
    let error = call_error(&mut mcp, "get_state", json!({"session": "s1"}));
    assert!(error.contains("could not be attached yet") && error.contains(&dead), "{error}");
    assert!(asked.elapsed() < Duration::from_secs(3), "answered in {:?}", asked.elapsed());
    let Ok(listener) = TcpListener::bind(addr) else {
        return; // The port was taken meanwhile: the rest cannot be shown.
    };
    tunnelled_runtime_on(listener, Default::default());
    let state: Value = serde_json::from_str(&mcp.call("get_state", json!({"session": "s1"}))).unwrap();
    assert_eq!(state["model"]["count"], 7);
}

/// A URL that answers, but not as a Functor debug runtime, is still a
/// startup error naming it.
#[test]
fn attach_to_something_else_fails_at_startup() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            read_head(&mut stream);
            let body = "{\"service\": \"something else\"}";
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let output = functor()
        .args(["mcp", "--http", "0", "--attach", &other])
        .env("FUNCTOR_MCP_TOKEN", TOKEN)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(&other) && !stderr.contains("listening"), "{stderr}");
}

#[test]
fn owned_loopback_requests_bypass_the_environment_proxy() {
    // A proxy would answer as another runtime, with tts 0.7 and no launch ID.
    let proxy = fake_debug_runtime();
    let server = HttpServer::start_env(&[], &[
        ("HTTP_PROXY", &proxy), ("http_proxy", &proxy), ("NO_PROXY", ""), ("no_proxy", ""),
    ]);
    let mut mcp = HttpMcp::connect(&server.url);
    let counter = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/counter");
    let launched: Value = serde_json::from_str(&mcp.call("launch_game", json!({
        "dir": counter, "mode": "headless", "tts": 2.0,
    }))).unwrap();
    let state: Value = serde_json::from_str(&mcp.call("get_state", json!({
        "session": launched["session"],
    }))).unwrap();
    assert_eq!(state["tts"], 2.0);
}

/// Closing stdin (the child convention) kills launched games but never an
/// attached runtime. Launches a real HEADLESS game: no GPU needed.
#[test]
fn closing_stdin_stops_launched_games_and_spares_attached_ones() {
    let runtime = fake_debug_runtime();
    let mut server = HttpServer::start(&["--attach", &runtime]);
    let mut mcp = HttpMcp::connect(&server.url);
    let counter = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/counter");
    let launched: Value =
        serde_json::from_str(&mcp.call("launch_game", json!({"dir": counter, "mode": "headless"})))
            .unwrap();
    let game = launched["url"].as_str().unwrap().to_string();
    assert!(answers(&game));
    let info: Value = serde_json::from_reader(client().get(&game).send().unwrap()).unwrap();
    let id = info["launch_id"].as_str().unwrap();
    assert!(answers(&format!("{game}/launch/{id}")));
    let stale = client().post(format!("{game}/launch/stale/reset")).send().unwrap();
    assert_eq!(stale.status(), 409);

    drop(server.stdin.take());
    let status = wait_exit(&mut server.child, Duration::from_secs(10)).expect("exits on stdin EOF");
    assert!(status.success(), "{status}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while answers(&game) {
        assert!(Instant::now() < deadline, "the launched game outlived the server");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(answers(&runtime), "the attached runtime was left alone");
}

/// SIGTERM is Unix-only; Windows hosts use the stdin convention above.
#[cfg(unix)]
#[test]
fn sigterm_exits_promptly_and_spares_attached_runtimes() {
    let runtime = fake_debug_runtime();
    let mut server = HttpServer::start(&["--attach", &runtime]);
    let started = Instant::now();
    let killed = Command::new("kill")
        .args(["-TERM", &server.child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let status = wait_exit(&mut server.child, Duration::from_secs(5)).expect("exits on SIGTERM");
    assert!(status.success(), "{status} after {:?}", started.elapsed());
    assert!(answers(&runtime));
}

const APP_TOKEN: &str = "app-secret-0123456789";

/// One request the stub app received: its request line, headers and body.
struct AppRequest {
    line: String,
    headers: String,
    body: Value,
}

/// A stand-in app endpoint: records each request and answers with the next
/// of `replies` (`None`: never answers, holding the connection).
fn stub_app(replies: Vec<Option<Value>>) -> (String, mpsc::Receiver<AppRequest>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/agent/view", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for mut stream in listener.incoming().map_while(Result::ok) {
            let head = read_head(&mut stream);
            let body = read_body(&mut stream, &head);
            let (line, headers) = head.split_once("\r\n").unwrap();
            let _ = tx.send(AppRequest {
                line: line.to_string(),
                headers: headers.to_ascii_lowercase(),
                body: serde_json::from_slice(&body).unwrap(),
            });
            match replies.next().flatten() {
                Some(reply) => {
                    let reply = reply.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                }
                None => {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(30));
                        drop(stream);
                    });
                }
            }
        }
    });
    (url, rx)
}

/// `functor mcp --http 0 --app-url <url>` with both secrets set.
fn app_server(url: &str) -> HttpServer {
    HttpServer::start_env(&["--no-unsafe-code", "--app-url", url], &[("FUNCTOR_MCP_APP_TOKEN", APP_TOKEN)])
}

#[test]
fn without_app_url_there_are_no_view_tools_and_app_url_needs_its_secret() {
    let server = HttpServer::start(&[]);
    let http = tool_names(&HttpMcp::connect(&server.url).request("tools/list", json!({})));
    let stdio = tool_names(&stdio_requests(&[], &[("tools/list", json!({}))])[0]);
    for names in [&http, &stdio] {
        assert!(!names.contains(&"show_view".into()) && !names.contains(&"present".into()), "{names:?}");
    }
    // Only over HTTP, only to loopback, only with the secret in the environment.
    let fails = |args: &[&str], secret: bool| {
        let mut command = functor();
        command.arg("mcp").args(args).env("FUNCTOR_MCP_TOKEN", TOKEN).env_remove("FUNCTOR_MCP_APP_TOKEN");
        if secret {
            command.env("FUNCTOR_MCP_APP_TOKEN", APP_TOKEN);
        }
        let output = command.stdin(Stdio::null()).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        String::from_utf8_lossy(&output.stderr).to_string()
    };
    let app = "http://127.0.0.1:9/agent/view";
    assert!(fails(&["--app-url", app], true).contains("--http"));
    assert!(fails(&["--http", "0", "--app-url", app], false).contains("FUNCTOR_MCP_APP_TOKEN"));
    for remote in ["http://example.com/agent/view", "https://127.0.0.1:9/agent/view"] {
        let stderr = fails(&["--http", "0", "--app-url", remote], true);
        assert!(stderr.contains("must be an http:// URL on 127.0.0.1"), "{stderr}");
    }
}

#[test]
fn view_tools_forward_typed_requests_with_the_secret_and_relay_the_answer() {
    let (url, requests) = stub_app(vec![
        Some(json!({"ok": true, "message": "Opened game.fun beside your pane"})),
        Some(json!({"ok": false, "message": "notes.txt is not one of the project's files"})),
        Some(json!({"ok": true, "message": "Added a walkthrough of 2 steps"})),
        Some(json!({"ok": true, "message": "Added a walkthrough of 2 steps"})),
    ]);
    let server = app_server(&url);
    let mut mcp = HttpMcp::connect(&server.url);
    let names = tool_names(&mcp.request("tools/list", json!({})));
    assert!(names.contains(&"show_view".into()) && names.contains(&"present".into()), "{names:?}");

    let view = json!({"kind": "file", "path": "game.fun", "lines": [4, 5]});
    assert_eq!(mcp.call("show_view", json!({"view": view})), "Opened game.fun beside your pane");
    let got = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(got.line.starts_with("POST /agent/view "), "{}", got.line);
    assert!(got.headers.contains(&format!("authorization: bearer {}", APP_TOKEN.to_ascii_lowercase())), "{}", got.headers);
    assert!(!got.headers.contains(TOKEN), "the MCP token stays on this side");
    assert_eq!(got.body, json!({"op": "show", "view": view}));

    // A refusal is a tool error carrying the app's reason.
    let refused = mcp.request("tools/call", json!({"name": "show_view", "arguments": {"view": {"kind": "file", "path": "notes.txt"}}}));
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(refused["content"][0]["text"].as_str().unwrap().contains("not one of the project's files"));
    requests.recv_timeout(Duration::from_secs(10)).unwrap();

    let steps = json!([
        {"title": "The new step", "note": "It counts by two.", "view": {"kind": "changes", "path": "game.fun"}},
        {"title": "The game", "view": {"kind": "game"}}
    ]);
    assert_eq!(mcp.call("present", json!({"steps": steps.clone()})), "Added a walkthrough of 2 steps");
    let got = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(got.body["op"], "present");
    assert_eq!(got.body["steps"][1]["view"], json!({"kind": "game"}));
    assert_eq!(got.body["steps"][0]["note"], "It counts by two.");
    assert_eq!(got.body["notes"], Value::Null, "no report: none");

    // With the report on the change (D35), forwarded as given.
    let report = json!({
        "summary": "The counter counts by two.",
        "notes": ["Not tried with a held key."],
        "evidence": [{"ran": "functor test", "result": "3 expects pass", "ok": true}],
    });
    let mut args = report.clone();
    args["steps"] = steps;
    assert_eq!(mcp.call("present", args), "Added a walkthrough of 2 steps");
    let got = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    for field in ["summary", "notes", "evidence"] {
        assert_eq!(got.body[field], report[field], "{field}");
    }
}

/// `list_projects` and `open_project` go to the app as the view tools do.
/// The attached game is forgotten before the switch is sent, and its URL
/// revoked unless the app refused: a headset's URL serves the next
/// project's game, which this run must not reach, even if the reply is lost.
#[test]
fn a_project_switch_forgets_the_attached_game() {
    let (url, requests) = stub_app(vec![
        Some(json!({"ok": true, "message": "Projects in /repo (this task's is a):\na (open)\nb"})),
        Some(json!({"ok": false, "message": "the user has turned off \"Let the agent arrange views\""})),
        Some(json!({"garbled": true})),
        Some(json!({"ok": true, "message": "The app now shows b."})),
    ]);
    let runtime = fake_debug_runtime();
    let server = HttpServer::start_env(
        &["--no-unsafe-code", "--app-url", &url, "--attach", &runtime],
        &[("FUNCTOR_MCP_APP_TOKEN", APP_TOKEN)],
    );
    let mut mcp = HttpMcp::connect(&server.url);
    let names = tool_names(&mcp.request("tools/list", json!({})));
    assert!(names.contains(&"list_projects".into()) && names.contains(&"open_project".into()), "{names:?}");
    let text = |reply: &Value| reply["content"][0]["text"].as_str().unwrap().to_string();

    assert!(mcp.call("list_projects", json!({})).contains("a (open)"));
    assert_eq!(requests.recv_timeout(Duration::from_secs(10)).unwrap().body, json!({"op": "list_projects"}));

    // Refused: nothing switched, so the game may be reconnected.
    let refused = mcp.request("tools/call", json!({"name": "open_project", "arguments": {"path": "b"}}));
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(text(&refused).contains("reconnect with connect_game"), "{refused}");
    requests.recv_timeout(Duration::from_secs(10)).unwrap();
    let gone = mcp.request("tools/call", json!({"name": "get_state", "arguments": {"session": "s1"}}));
    assert!(text(&gone).contains("detached by open_project"), "{gone}");
    assert!(mcp.call("connect_game", json!({"url": runtime})).contains("\"s2\""));
    assert!(mcp.call("get_state", json!({"session": "s2"})).contains("\"frame\":42"));

    // No answer to trust: the game stays out of reach.
    let lost = mcp.request("tools/call", json!({"name": "open_project", "arguments": {"path": "b"}}));
    assert_eq!(lost["isError"], true, "{lost}");
    requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!mcp.call("list_sessions", json!({})).contains("\"s2\""));
    let again = mcp.request("tools/call", json!({"name": "connect_game", "arguments": {"url": runtime}}));
    assert!(text(&again).contains("may be another project's now"), "{again}");

    assert_eq!(mcp.call("open_project", json!({"path": "b"})), "The app now shows b.");
    let got = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(got.body, json!({"op": "open_project", "path": "b"}));

    // Unknown fields are refused before forwarding.
    let bad = mcp.request("tools/call", json!({"name": "open_project", "arguments": {"path": "b", "force": true}}));
    assert!(bad["isError"] == true || !bad["error"].is_null(), "{bad}");
    assert!(requests.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn malformed_view_requests_are_rejected_before_forwarding() {
    let (url, requests) = stub_app(vec![]);
    let server = app_server(&url);
    let mut mcp = HttpMcp::connect(&server.url);
    let file = json!({"kind": "file", "path": "game.fun"});
    let step = json!({"title": "t", "view": file});
    for (tool, arguments) in [
        ("show_view", json!({})),
        ("show_view", json!({"view": {"kind": "task", "task": 1}})),
        ("show_view", json!({"view": file, "beside": true})),
        ("show_view", json!({"view": {"kind": "file", "path": "game.fun", "lines": [0, 3]}})),
        ("show_view", json!({"view": {"kind": "file", "path": "game.fun", "lines": [5, 4]}})),
        ("show_view", json!({"view": {"kind": "file", "path": "game.fun", "lines": [5]}})),
        ("present", json!({"steps": []})),
        ("present", json!({"steps": vec![step.clone(); 9]})),
        ("present", json!({"steps": [{"view": file}]})),
    ] {
        let response = mcp.response("tools/call", json!({"name": tool, "arguments": arguments}));
        let refused = response["error"].is_object() || response["result"]["isError"] == true;
        assert!(refused, "{tool} {arguments}: {response}");
    }
    assert!(requests.recv_timeout(Duration::from_millis(300)).is_err(), "nothing was forwarded");
}

#[test]
fn an_app_that_does_not_answer_times_out_cleanly() {
    let (url, requests) = stub_app(vec![None]);
    let server = app_server(&url);
    let mut mcp = HttpMcp::connect(&server.url);
    let started = Instant::now();
    let result = mcp.request("tools/call", json!({"name": "show_view", "arguments": {"view": {"kind": "game"}}}));
    assert_eq!(result["isError"], true, "{result}");
    assert!(result["content"][0]["text"].as_str().unwrap().contains("did not answer"), "{result}");
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    assert!(requests.try_recv().is_ok(), "the request went out");
    // An app that is not there at all is a tool error too, not a hang.
    let dead = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/agent/view", listener.local_addr().unwrap())
    };
    let server = app_server(&dead);
    let mut mcp = HttpMcp::connect(&server.url);
    let result = mcp.request("tools/call", json!({"name": "show_view", "arguments": {"view": {"kind": "game"}}}));
    assert!(result["content"][0]["text"].as_str().unwrap().contains("cannot reach the app"), "{result}");
}

/// `--review`: only the language and API tools and its own two; `task_change` reads the
/// brief, `report` forwards; no attaching a game, and an app is required.
#[test]
fn a_review_server_reads_its_brief_and_forwards_its_report() {
    let dir = tempfile::tempdir().unwrap();
    let brief = dir.path().join("brief.md");
    std::fs::write(&brief, "# Task: Faster\n\n## The diff\n").unwrap();
    let brief = brief.to_str().unwrap();
    let (url, requests) = stub_app(vec![Some(json!({"ok": true, "message": "Saved on the decision page."}))]);
    let server = HttpServer::start_env(&["--app-url", &url, "--review", brief], &[("FUNCTOR_MCP_APP_TOKEN", APP_TOKEN)]);
    let mut mcp = HttpMcp::connect(&server.url);
    let list = mcp.request("tools/list", json!({}));
    assert_eq!(tool_names(&list), ["api_reference", "language_guide", "report", "task_change"]);
    assert_eq!(mcp.call("task_change", json!({})), "# Task: Faster\n\n## The diff\n");
    let report = json!({
        "summary": "The hero jumps 2 m higher.",
        "notes": [],
        "evidence": [{"ran": "functor test", "result": "3 expects pass", "ok": true}],
    });
    assert_eq!(mcp.call("report", report.clone()), "Saved on the decision page.");
    let got = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(got.body["op"], "report");
    for field in ["summary", "notes", "evidence"] {
        assert_eq!(got.body[field], report[field], "{field}");
    }
    assert_eq!(got.body["steps"], json!([]));
    // A write tool is refused, not just unlisted.
    let refused = mcp.response("tools/call", json!({"name": "save_project", "arguments": {}}));
    assert!(refused["error"].is_object() || refused["result"]["isError"] == true, "{refused}");

    let attach = ["--app-url", &url, "--review", brief, "--attach", "http://127.0.0.1:9"];
    for args in [&["--review", brief][..], &attach[..]] {
        let output = functor()
            .args(["mcp", "--http", "0"])
            .args(args)
            .env("FUNCTOR_MCP_TOKEN", TOKEN)
            .env("FUNCTOR_MCP_APP_TOKEN", APP_TOKEN)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
    }
}
