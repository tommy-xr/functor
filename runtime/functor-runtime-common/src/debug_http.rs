//! Small native HTTP transport for the shared debug protocol.
//!
//! This intentionally uses only `std::net`: desktop and Android share every
//! route and status rule without either shell pulling in an HTTP framework.
//! Requests are handed to the runtime loop through [`DebugRequest`]'s response
//! channels, keeping game state and graphics access on that loop's thread.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;

use crate::debug_protocol::{
    self, CaptureError, DebugRequest, InputCommand, LoadHost, ProjectAssetPaths, ProjectSources, FRAME_HEADER, STEP_ERROR_HEADER,
    RewindCommand, RuntimeState, StateModel, TimeRequest,
};
use crate::frame_stream;
use crate::function_profile::{self, ProfileCommand};
use crate::{inspector, physics_summary, scene_summary, ui_controls};

const MAX_HEADER_LINE_BYTES: u64 = 8 * 1024;
const MAX_HEADER_LINES: usize = 64;
const MAX_COMMAND_BYTES: usize = 64 * 1024;
const MAX_UPLOAD_BODY_BYTES: usize =
    debug_protocol::MAX_ASSET_BYTES + 2 * debug_protocol::MAX_ASSET_PATH_BYTES + 4;
const CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
const RUNTIME_REPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// A capture is answered at the end of the next rendered frame; give up
/// before the SDK client's 10 s timeout so the caller gets a reason, not a hang.
const CAPTURE_REPLY_TIMEOUT: Duration = Duration::from_secs(8);
/// How often a `/capture?frame=N` asks whether the picture shows N yet.
const CAPTURE_RETRY: Duration = Duration::from_millis(5);
/// A push is answered when its load lands, which off the frame thread can
/// take a heavy decode's time.
pub const LOAD_REPLY_TIMEOUT: Duration = Duration::from_secs(180);

/// Bind `address`, start the transport thread, and return the actually-bound
/// address plus the frame loop's request receiver. Port 0 binds an
/// OS-assigned free port — the returned address carries the real one, which
/// callers must report (automation reads it to find the server). Runtime
/// shells choose their own bind/error policy.
pub fn spawn(
    address: impl ToSocketAddrs,
) -> std::io::Result<(std::net::SocketAddr, mpsc::Receiver<DebugRequest>)> {
    let listener = TcpListener::bind(address)?;
    let bound = listener.local_addr()?;
    Ok((bound, spawn_listener(listener)?))
}

fn spawn_listener(listener: TcpListener) -> std::io::Result<mpsc::Receiver<DebugRequest>> {
    let launch = std::env::var(debug_protocol::LAUNCH_ID_ENV).ok();
    let (tx, rx) = mpsc::channel::<DebugRequest>();
    std::thread::Builder::new()
        .name("functor-debug-http".to_string())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                if handle_launch(stream, &tx, launch.as_deref()).is_none() {
                    break;
                }
            }
        })?;
    Ok(rx)
}

fn read_line_capped(reader: &mut BufReader<TcpStream>, cap: u64) -> Option<String> {
    let mut limited = Read::by_ref(reader).take(cap);
    let mut line = String::new();
    match limited.read_line(&mut line) {
        Ok(0) => None,
        Ok(_) if line.ends_with('\n') => Some(line),
        Ok(_) | Err(_) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyError {
    MissingLength,
    TooLarge,
    Invalid,
}

fn read_body(
    reader: &mut BufReader<TcpStream>,
    content_length: Option<usize>,
    max: usize,
) -> Result<Vec<u8>, BodyError> {
    let len = match content_length {
        Some(len) if len <= max => len,
        Some(_) => return Err(BodyError::TooLarge),
        None => return Err(BodyError::MissingLength),
    };
    let mut body = vec![0; len];
    reader
        .read_exact(&mut body)
        .map_err(|_| BodyError::Invalid)?;
    Ok(body)
}

fn parse_json<T: DeserializeOwned>(
    reader: &mut BufReader<TcpStream>,
    content_length: Option<usize>,
) -> Result<T, String> {
    parse_json_capped(reader, content_length, MAX_COMMAND_BYTES)
}

fn parse_json_capped<T: DeserializeOwned>(
    reader: &mut BufReader<TcpStream>,
    content_length: Option<usize>,
    max_bytes: usize,
) -> Result<T, String> {
    let body = read_body(reader, content_length, max_bytes).map_err(|error| match error {
        BodyError::MissingLength => "missing Content-Length".to_string(),
        BodyError::TooLarge => "body too large".to_string(),
        BodyError::Invalid => "bad body".to_string(),
    })?;
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

fn recv<T>(rx: mpsc::Receiver<T>) -> Result<T, mpsc::RecvTimeoutError> {
    rx.recv_timeout(RUNTIME_REPLY_TIMEOUT)
}

/// Ask the game what a bounded read projects. A bad `query` is a 400 and asks
/// nothing; `Err` is what the connection's handler returns, already answered.
fn ask<Q, T>(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    tx: &mpsc::Sender<DebugRequest>,
    query: Result<Q, String>,
    request: impl FnOnce(&Q, mpsc::Sender<T>) -> DebugRequest,
) -> Result<(Q, Result<T, mpsc::RecvTimeoutError>), Option<()>> {
    let query = query.map_err(|error| {
        respond_text(stream, cors_origin, 400, "Bad Request", &error);
        Some(())
    })?;
    let (resp_tx, resp_rx) = mpsc::channel();
    if tx.send(request(&query, resp_tx)).is_err() {
        return Err(runtime_gone(stream, cors_origin));
    }
    Ok((query, recv(resp_rx)))
}

/// `None` means the frame-loop receiver is gone and the accept loop should end.
#[cfg(test)]
fn handle(stream: TcpStream, tx: &mpsc::Sender<DebugRequest>) -> Option<()> {
    handle_launch(stream, tx, None)
}

fn handle_launch(mut stream: TcpStream, tx: &mpsc::Sender<DebugRequest>, launch: Option<&str>) -> Option<()> {
    let _ = stream.set_read_timeout(Some(CLIENT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CLIENT_TIMEOUT));
    let mut reader = match stream.try_clone() {
        Ok(stream) => BufReader::new(stream),
        Err(_) => return Some(()),
    };

    let Some(request_line) = read_line_capped(&mut reader, MAX_HEADER_LINE_BYTES) else {
        respond_text(&mut stream, None, 400, "Bad Request", "bad request line");
        return Some(());
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path_with_query = parts.next().unwrap_or("");
    let (path, query) = path_with_query
        .split_once('?')
        .unwrap_or((path_with_query, ""));

    let mut content_length = None;
    let mut origin = None;
    let mut duplicate_origin = false;
    let mut header_ok = false;
    for _ in 0..MAX_HEADER_LINES {
        let Some(line) = read_line_capped(&mut reader, MAX_HEADER_LINE_BYTES) else {
            break;
        };
        let line = line.trim_end();
        if line.is_empty() {
            header_ok = true;
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().ok();
            } else if name.eq_ignore_ascii_case("origin") {
                if origin.is_some() {
                    duplicate_origin = true;
                } else {
                    origin = Some(value.trim().to_string());
                }
            }
        }
    }
    if !header_ok {
        respond_text(&mut stream, None, 400, "Bad Request", "bad headers");
        return Some(());
    }
    if duplicate_origin
        || origin
            .as_deref()
            .is_some_and(|value| !is_loopback_origin(value))
    {
        respond_text(&mut stream, None, 403, "Forbidden", "origin is not allowed");
        return Some(());
    }
    let cors_origin = origin.as_deref();

    // A stale launcher must fail before dispatch. Older servers also
    // reject these paths as unknown if the port has been reused.
    let path = if let Some(rest) = path.strip_prefix(debug_protocol::LAUNCH_PATH_PREFIX) {
        let (id, route) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if id.is_empty() || Some(id) != launch {
            // Unread uploads can reset the connection and hide the rejection.
            // Keep the serial listener available even for a stalled sender.
            if method == "POST" {
                let deadline = Instant::now() + Duration::from_secs(1);
                let mut left = content_length.unwrap_or(0).min(MAX_UPLOAD_BODY_BYTES);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                while left > 0 && Instant::now() < deadline {
                    let n = match reader.fill_buf() {
                        Ok([]) | Err(_) => break,
                        Ok(bytes) => bytes.len().min(left),
                    };
                    reader.consume(n);
                    left -= n;
                }
            }
            respond_text(&mut stream, cors_origin, 409, "Conflict", "different runtime launch");
            return Some(());
        }
        route
    } else {
        path
    };

    let stage = match query_number::<u64>(query, "stage") {
        Ok(id) => id,
        Err(error) => {
            respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
            return Some(());
        }
    };
    let asset_request = method == "POST" && matches!(path, "/push-manifest" | "/reload-asset" | "/sync-assets");
    let (admission, sequence) = if asset_request {
        crate::push_cache::installed().map(|cache| match stage {
            Some(id) if path != "/push-manifest" => (cache.transfer(id), 0),
            Some(_) => cache.manifest_ticket(),
            None => (cache.lifetime(), 0),
        }).unwrap_or_default()
    } else {
        Default::default()
    };
    let live = query.split('&').any(|p| p == "live=1");
    if asset_request {
        let owner = crate::push_cache::installed().and_then(|cache| cache.running());
        let error = if stage.is_none() && owner.is_some() {
            Some("unload the staged project before using an older sender")
        } else if stage.is_some() && path != "/push-manifest" && live != (stage == owner) {
            Some("stale asset edit")
        } else {
            None
        };
        if let Some(message) = error {
            let _ = read_body(&mut reader, content_length, MAX_UPLOAD_BODY_BYTES);
            respond_text(&mut stream, cors_origin, 409, "Conflict", message);
            return Some(());
        }
    }
    match (method, path) {
        ("OPTIONS", path) if is_protocol_path(path) => respond_bytes(
            &mut stream,
            cors_origin,
            204,
            "No Content",
            "text/plain",
            &[],
        ),
        ("GET", "/") => respond_bytes(
            &mut stream,
            cors_origin,
            200,
            "OK",
            "application/json",
            debug_protocol::launch_discovery(launch).as_bytes(),
        ),
        ("POST", "/capture") => {
            // Capture takes no body, but one sent must still be read: closing
            // with request bytes unread resets the connection, which can
            // destroy the PNG before the client reads it.
            if read_body(&mut reader, content_length.or(Some(0)), MAX_COMMAND_BYTES).is_err() {
                respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                return Some(());
            }
            let frame = match query_number(query, "frame") {
                Ok(frame) => frame,
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            if frame.is_none() {
                return capture(&mut stream, tx, frame, cors_origin);
            }
            // The step it waits for may be yet to arrive, so it waits on its
            // own thread and the accept loop stays free.
            let tx = tx.clone();
            let cors_origin = cors_origin.map(str::to_string);
            let _ = std::thread::Builder::new()
                .name("functor-debug-capture".to_string())
                .spawn(move || capture(&mut stream, &tx, frame, cors_origin.as_deref()));
        }
        // A stream outlives its request, so it gets its own thread and the
        // accept loop stays free for `/input`, `/state` and the rest.
        ("GET", "/stream") => {
            let (tx, query) = (tx.clone(), query.to_string());
            let cors_origin = cors_origin.map(str::to_string);
            let _ = std::thread::Builder::new()
                .name("functor-debug-stream".to_string())
                .spawn(move || stream_frames(stream, &tx, &query, cors_origin.as_deref()));
        }
        ("GET", "/state") => {
            let model = match state_model(query) {
                Ok(model) => model,
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel::<RuntimeState>();
            if tx.send(DebugRequest::State(model, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(state) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    state.to_json().as_bytes(),
                ),
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "state failed",
                ),
            }
        }
        // The render loop hands over shared pointers; the JSON is written
        // here, on this connection's thread, so a poll costs it no frame time.
        ("GET", "/mirror") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Mirror(resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx).map(|snapshot| snapshot.map(|s| serde_json::to_vec(&s))) {
                Ok(Some(Ok(json))) if json.len() > debug_protocol::MAX_MIRROR_BYTES => respond_text(
                    &mut stream,
                    cors_origin,
                    413,
                    "Payload Too Large",
                    &format!(
                        "the frame is {} MiB as JSON, over the mirror's {} MiB",
                        json.len() >> 20,
                        debug_protocol::MAX_MIRROR_BYTES >> 20
                    ),
                ),
                Ok(Some(Ok(json))) => {
                    respond_bytes(&mut stream, cors_origin, 200, "OK", "application/json", &json)
                }
                Ok(None) => respond_text(
                    &mut stream,
                    cors_origin,
                    503,
                    "Service Unavailable",
                    "no frame rendered yet",
                ),
                Ok(Some(Err(_))) | Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "mirror failed",
                ),
            }
        }
        // Walked here, on this connection's thread, from the frame the mirror
        // shares: it costs the render loop a pointer.
        ("GET", "/scene/summary") => {
            let query = scene_summary::SceneQuery::parse(query);
            let (query, answer) = match ask(&mut stream, cors_origin, tx, query, |_, answer| DebugRequest::Mirror(answer)) {
                Ok(asked) => asked,
                Err(end) => return end,
            };
            match answer {
                Ok(None) => respond_text(&mut stream, cors_origin, 503, "Service Unavailable", "no frame rendered yet"),
                snapshot => respond_report(
                    &mut stream,
                    cors_origin,
                    snapshot.map(|snapshot| snapshot.map(|snapshot| scene_summary::summarize(&snapshot, query))),
                ),
            }
        }
        ("GET", "/trace/summary") => {
            let query = inspector::TraceQuery::parse(query);
            let (query, answer) = match ask(&mut stream, cors_origin, tx, query, |_, answer| DebugRequest::Trace(answer)) {
                Ok(asked) => asked,
                Err(end) => return end,
            };
            match answer.map(|doc| inspector::summarize_trace(&doc, &query)) {
                Ok(Err(error)) => respond_text(&mut stream, cors_origin, 500, "Internal Server Error", &error),
                summary => respond_report(&mut stream, cors_origin, summary.map(Result::ok)),
            }
        }
        ("GET", "/physics") => {
            let query = physics_summary::PhysicsQuery::parse(query);
            let request = |query: &physics_summary::PhysicsQuery, answer| DebugRequest::Physics(query.clone(), answer);
            match ask(&mut stream, cors_origin, tx, query, request) {
                Ok((_, answer)) => respond_report(&mut stream, cors_origin, answer),
                Err(end) => return end,
            }
        }
        ("GET", "/ui") => {
            let query = ui_controls::UiQuery::parse(query);
            let (query, answer) = match ask(&mut stream, cors_origin, tx, query, |_, answer| DebugRequest::Ui(answer)) {
                Ok(asked) => asked,
                Err(end) => return end,
            };
            let controls = answer.map(|trees| ui_controls::list(&trees, query));
            respond_report(&mut stream, cors_origin, controls);
        }
        ("GET", "/scene") | ("GET", "/trace") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            let request = if path == "/scene" {
                DebugRequest::Scene(resp_tx)
            } else {
                DebugRequest::Trace(resp_tx)
            };
            if tx.send(request).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(json) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    json.as_bytes(),
                ),
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    if path == "/scene" {
                        "scene failed"
                    } else {
                        "trace failed"
                    },
                ),
            }
        }
        ("GET", "/frames") => {
            let last = match query_number(query, "last") {
                Ok(last) => last,
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Frames(last, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_report(&mut stream, cors_origin, recv(resp_rx));
        }
        ("GET", "/input-log") => {
            let from = match query_number(query, "from") {
                Ok(from) => from.unwrap_or(0),
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::InputLog(from, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_report(&mut stream, cors_origin, recv(resp_rx));
        }
        ("GET", "/spikes") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Spikes(resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_report(&mut stream, cors_origin, recv(resp_rx));
        }
        // Answered only once its frames have run, so it waits on its own thread
        // and the accept loop stays free for `/input`, `/state` and the rest.
        ("POST", "/profile") => {
            let command = parse_json::<ProfileCommand>(&mut reader, content_length)
                .and_then(ProfileCommand::check);
            let command = match command {
                Ok(command) => command,
                Err(error) => {
                    let message = format!("bad profile json: {error}");
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &message);
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            let until = Instant::now() + function_profile::DEADLINE;
            if tx.send(DebugRequest::Profile(command, until, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            let cors_origin = cors_origin.map(str::to_string);
            let _ = std::thread::Builder::new()
                .name("functor-debug-profile".to_string())
                .spawn(move || {
                    let cors_origin = cors_origin.as_deref();
                    match resp_rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                        Ok(Ok(profile)) => respond_report(&mut stream, cors_origin, Ok(profile)),
                        Ok(Err(message)) => {
                            respond_text(&mut stream, cors_origin, 409, "Conflict", &message)
                        }
                        Err(_) if Instant::now() >= until => respond_text(
                            &mut stream,
                            cors_origin,
                            503,
                            "Service Unavailable",
                            &format!(
                                "the game didn't run {} frames in {} s: ask for fewer, or wake it if it sleeps",
                                command.frames,
                                function_profile::DEADLINE.as_secs()
                            ),
                        ),
                        Err(_) => respond_text(
                            &mut stream,
                            cors_origin,
                            409,
                            "Conflict",
                            "another profile was started before this one finished",
                        ),
                    }
                });
        }
        ("GET", "/project") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Project(resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Some(files)) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&files)
                        .expect("project sources are strings")
                        .as_bytes(),
                ),
                // Not "no files": this producer's logic is not source-shaped at
                // all (a replay, a compiled dylib), so there is nothing a
                // caller could save or edit.
                Ok(None) => respond_text(
                    &mut stream,
                    cors_origin,
                    501,
                    "Not Implemented",
                    "this runtime is not running .fun sources, so it has no project to report",
                ),
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "project failed",
                ),
            }
        }
        ("POST", "/input") => {
            let command = match parse_json::<InputCommand>(&mut reader, content_length) {
                Ok(command) => command,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad input json: {error}"),
                    );
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Input(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(())) => respond_text(&mut stream, cors_origin, 200, "OK", "ok"),
                Ok(Err(message)) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &message)
                }
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "input failed",
                ),
            }
        }
        ("POST", "/time") => {
            let mut command = match parse_json::<TimeRequest>(&mut reader, content_length) {
                Ok(command) => command,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad time json: {error}"),
                    );
                    return Some(());
                }
            };
            // Queued together, not one per answer: a frame takes them all.
            let mut inputs = Vec::new();
            for input in std::mem::take(&mut command.input) {
                let (resp_tx, resp_rx) = mpsc::channel();
                if tx.send(DebugRequest::Input(input, resp_tx)).is_err() {
                    return runtime_gone(&mut stream, cors_origin);
                }
                inputs.push(resp_rx);
            }
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Time(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            let timed = recv(resp_rx);
            // Each input is answered before the command. One not named here was
            // delivered; one without an answer may still be, after a stall.
            let refused = inputs.into_iter().enumerate().filter_map(|(i, rx)| {
                match rx.try_recv() {
                    Ok(answer) => answer.err().map(|why| format!("input {i} refused: {why}")),
                    Err(_) => Some(format!("input {i} got no answer")),
                }
            });
            let refused = refused.collect::<Vec<_>>();
            let (code, reason, said) = match timed {
                Ok(Ok(())) if refused.is_empty() => (200, "OK", "ok".to_string()),
                Ok(Ok(())) => (400, "Bad Request", "the command was applied".to_string()),
                // The runtime CANNOT honor this command in its current mode
                // (a `--fixed-time` pin). Silently answering `ok` to a no-op is
                // the bug this replaces: a stepping harness then waits forever
                // for a frame that will never come.
                Ok(Err(message)) => (409, "Conflict", message),
                Err(_) => (500, "Internal Server Error", "time failed".to_string()),
            };
            let said = [vec![said], refused].concat().join("; ");
            respond_text(&mut stream, cors_origin, code, reason, &said)
        }
        ("POST", "/rewind") => {
            let command = match parse_json::<RewindCommand>(&mut reader, content_length) {
                Ok(command) => command,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad rewind json: {error}"),
                    );
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx
                .send(DebugRequest::Rewind(command.frame, resp_tx))
                .is_err()
            {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "rewind")
        }
        ("POST", "/seek") => {
            let command =
                match parse_json::<debug_protocol::SeekCommand>(&mut reader, content_length) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad seek json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Seek(command.frame, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "seek")
        }
        ("POST", "/camera") => {
            let command =
                match parse_json::<debug_protocol::CameraCommand>(&mut reader, content_length) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad camera json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Camera(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "camera")
        }
        ("POST", "/pick") => {
            let command =
                match parse_json::<debug_protocol::PickCommand>(&mut reader, content_length) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad pick json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Pick(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(pick)) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    &serde_json::to_vec(&pick).unwrap_or_default(),
                ),
                refused => respond_result(
                    &mut stream,
                    cors_origin,
                    refused.map(|r| r.map(|_| String::new())),
                    "pick",
                ),
            }
        }
        ("POST", "/surface") => {
            let command =
                match parse_json::<debug_protocol::SurfaceCommand>(&mut reader, content_length) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad surface json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Surface(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "surface")
        }
        ("POST", "/visitor") => {
            let command =
                match parse_json_capped::<debug_protocol::VisitorCommand>(&mut reader, content_length, debug_protocol::MAX_VISITOR_BYTES) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad visitor json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Visitor(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "visitor")
        }
        ("POST", "/preview") => {
            let command =
                match parse_json::<debug_protocol::PreviewCommand>(&mut reader, content_length) {
                    Ok(command) => command,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("bad preview json: {error}"),
                        );
                        return Some(());
                    }
                };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Preview(command, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "preview")
        }
        ("POST", "/display-refresh-rate") => {
            let command = match parse_json::<debug_protocol::DisplayRefreshRateCommand>(
                &mut reader,
                content_length,
            ) {
                Ok(command) => command,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad display refresh rate json: {error}"),
                    );
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx
                .send(DebugRequest::DisplayRefreshRate(command.hz, resp_tx))
                .is_err()
            {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(
                &mut stream,
                cors_origin,
                recv(resp_rx),
                "display refresh rate request",
            )
        }
        ("GET", "/net/outbound") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::NetOutbound(resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(json)) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    json.as_bytes(),
                ),
                // The same 409 discipline `/time` uses: a runtime that cannot
                // honor the request in its current mode says so loudly, rather
                // than answering an empty `[]` a coordinator would read as
                // "the game sent nothing" forever.
                Ok(Err(message)) => {
                    respond_text(&mut stream, cors_origin, 409, "Conflict", &message)
                }
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "net outbound failed",
                ),
            }
        }
        ("POST", "/net/deliver") => {
            let body = match read_body(&mut reader, content_length, MAX_COMMAND_BYTES) {
                Ok(body) => body,
                Err(BodyError::MissingLength | BodyError::TooLarge) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        413,
                        "Payload Too Large",
                        "delivery too large (or missing Content-Length); limit is 64KB",
                    );
                    return Some(());
                }
                Err(BodyError::Invalid) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                    return Some(());
                }
            };
            let events = match std::str::from_utf8(&body)
                .map_err(|error| error.to_string())
                .and_then(crate::net::parse_delivered_events)
            {
                Ok(events) => events,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad net delivery: {error}"),
                    );
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::NetDeliver(events, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(status)) => respond_text(&mut stream, cors_origin, 200, "OK", &status),
                Ok(Err(message)) => {
                    respond_text(&mut stream, cors_origin, 409, "Conflict", &message)
                }
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "net delivery failed",
                ),
            }
        }
        ("POST", "/reload-asset") => {
            let max = debug_protocol::MAX_ASSET_BYTES + debug_protocol::MAX_ASSET_PATH_BYTES + 4;
            let body = match read_body(&mut reader, content_length, max) {
                Ok(body) => body,
                Err(BodyError::MissingLength | BodyError::TooLarge) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        413,
                        "Payload Too Large",
                        "asset too large (or missing Content-Length); limit is 256MB",
                    );
                    return Some(());
                }
                Err(BodyError::Invalid) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                    return Some(());
                }
            };
            let legacy = crate::push_cache::installed().filter(|_| stage.is_none());
            let legacy_admission = legacy.as_ref().map(|cache| cache.legacy_guard(&admission));
            if matches!(legacy_admission, Some(None)) {
                respond_text(&mut stream, cors_origin, 409, "Conflict", "stale legacy upload");
                return Some(());
            }
            let (upload, part_bytes) = match upload_part(query, body, max, &admission) {
                Ok(upload) => upload,
                Err((status, reason, message)) => {
                    respond_text(&mut stream, cors_origin, status, reason, &message);
                    return Some(());
                }
            };
            let staged = crate::push_cache::installed().filter(|_| stage.is_some());
            let asset = match upload.map(debug_protocol::decode_project_asset).transpose() {
                Ok(asset) => asset,
                Err(error) => {
                    if let Some(cache) = &staged {
                        cache.rejected_upload(&admission);
                    }
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("bad asset body: {error}"),
                    );
                    return Some(());
                }
            };
            // Staged uploads have their own counters. Even a rejected
            // late part would otherwise wake the legacy progress card.
            if stage.is_none() && (asset.is_some() || part_bytes > 0) {
                let part_bytes = if query_number::<u64>(query, "upload") == Ok(None) {
                    asset.as_ref().map_or(0, |a| a.bytes.len() as u64)
                } else { part_bytes };
                let mut push = PUSH.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cache) = &legacy {
                    cache.legacy_activity();
                }
                ASSET_BYTES.fetch_add(part_bytes, std::sync::atomic::Ordering::Relaxed);
                if asset.is_some() {
                    ASSET_FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if let (Ok(Some(files)), Ok(Some(bytes))) =
                    (query_number::<u64>(query, "push_files"), query_number::<u64>(query, "push_bytes"))
                {
                    if push.is_none_or(|push| !push.from_manifest) {
                        *push = Some(Push { files, bytes, held_bytes: 0, from_manifest: false });
                    }
                }
            }
            let Some(asset) = asset else {
                respond_text(&mut stream, cors_origin, 200, "OK", "part received");
                return Some(());
            };
            if stage.is_some() {
                let result = staged.as_ref().ok_or_else(|| "no push cache".to_string())
                    .and_then(|cache| cache.upload(admission.clone(), &asset.path, asset.bytes));
                match result {
                    Ok(()) => {
                        respond_text(&mut stream, cors_origin, 200, "OK", "staged");
                    }
                    Err(error) => {
                        if let Some(cache) = &staged {
                            cache.rejected_upload(&admission);
                        }
                        respond_text(&mut stream, cors_origin, 409, "Conflict", &error)
                    }
                }
                return Some(());
            }
            // Kept by content when the push named it and its bytes are the
            // ones named.
            if let Some(cache) = crate::push_cache::installed() {
                cache.accept_later(&asset.path, &asset.bytes);
            }
            let (resp_tx, resp_rx) = mpsc::channel();
            drop(legacy_admission);
            if tx.send(DebugRequest::ReloadAsset(asset, admission, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "asset reload")
        }
        ("GET", "/project-files") => {
            let (resp_tx, resp_rx) = mpsc::channel();
            let session = match query_number::<u64>(query, "session") {
                Ok(id) => id,
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            if tx.send(DebugRequest::ProjectFileRequests(session, resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(requests)) => respond_bytes(
                    &mut stream,
                    cors_origin,
                    200,
                    "OK",
                    "application/json",
                    serde_json::to_string(&requests)
                        .expect("requests are plain data")
                        .as_bytes(),
                ),
                Ok(Err(message)) => {
                    respond_text(&mut stream, cors_origin, 409, "Conflict", &message)
                }
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "project files failed",
                ),
            }
        }
        ("POST", "/project-files") => {
            let body = match read_body(
                &mut reader,
                content_length,
                MAX_UPLOAD_BODY_BYTES,
            ) {
                Ok(body) => body,
                Err(BodyError::MissingLength | BodyError::TooLarge) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        413,
                        "Payload Too Large",
                        "file too large (or missing Content-Length); limit is 256MB",
                    );
                    return Some(());
                }
                Err(BodyError::Invalid) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                    return Some(());
                }
            };
            let reply = match debug_protocol::decode_project_file_reply(body) {
                Ok(reply) => reply,
                Err(error) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx
                .send(DebugRequest::ProjectFileReply(reply, resp_tx))
                .is_err()
            {
                return runtime_gone(&mut stream, cors_origin);
            }
            match recv(resp_rx) {
                Ok(Ok(status)) => respond_text(&mut stream, cors_origin, 200, "OK", &status),
                Ok(Err(message)) => {
                    respond_text(&mut stream, cors_origin, 409, "Conflict", &message)
                }
                Err(_) => respond_text(
                    &mut stream,
                    cors_origin,
                    500,
                    "Internal Server Error",
                    "project file reply failed",
                ),
            }
        }
        ("POST", "/push-manifest") => {
            let manifest = match parse_json_capped::<crate::push_cache::Manifest>(
                &mut reader,
                content_length,
                debug_protocol::MAX_ASSET_MANIFEST_BYTES,
            ) {
                Ok(manifest) => manifest,
                Err(error) => {
                    let message = format!("body must be {{\"files\": [{{path, size, hash}}]}}: {error}");
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", &message);
                    return Some(());
                }
            };
            if let Some(error) = manifest
                .files
                .iter()
                .find_map(|file| debug_protocol::validate_project_asset_path(&file.path).err())
            {
                let message = format!("bad push manifest: {error}");
                respond_text(&mut stream, cors_origin, 400, "Bad Request", &message);
                return Some(());
            }
            // Without a cache (desktop), everything is asked for.
            let cache = crate::push_cache::installed();
            if let Some(id) = stage {
                let result = cache.ok_or_else(|| "no push cache".to_string())
                    .and_then(|cache| cache.stage((admission, sequence), id, live, manifest));
                match result {
                    Ok(answer) => respond_bytes(&mut stream, cors_origin, 200, "OK", "application/json",
                        &serde_json::to_vec(&answer).unwrap()),
                    Err(error) => respond_text(&mut stream, cors_origin, 409, "Conflict", &error),
                }
                return Some(());
            }
            let (held, mut answer) = match &cache {
                Some(cache) => {
                    let Some(_guard) = cache.legacy_guard(&admission) else {
                        respond_text(&mut stream, cors_origin, 409, "Conflict", "stale legacy manifest");
                        return Some(());
                    };
                    cache.begin(&manifest)
                }
                None => (Vec::new(), Default::default()),
            };
            // What it holds installs as an upload would, without counting as
            // one. Sent ahead of their answers (the shell takes a frame for
            // each batch, not each file), a few at a time (they are in
            // memory until it does).
            let mut installing = Vec::new();
            let mut pending = 0;
            let mut installed = true;
            for file in &manifest.files {
                let bytes = held.contains(file).then(|| cache.as_ref()?.get(&file.hash, file.size)).flatten();
                let Some(bytes) = bytes else {
                    // Not held, or gone since it was listed.
                    if !answer.missing.contains(&file.hash) {
                        answer.missing.push(file.hash.clone());
                    }
                    continue;
                };
                pending += bytes.len();
                let (resp_tx, resp_rx) = mpsc::channel();
                let asset = debug_protocol::ProjectAsset { path: file.path.clone(), bytes };
                if tx.send(DebugRequest::ReloadAsset(asset, admission.clone(), resp_tx)).is_err() {
                    return runtime_gone(&mut stream, cors_origin);
                }
                installing.push(resp_rx);
                if pending > MANIFEST_BATCH_BYTES {
                    installed &= installing.drain(..).all(|answer| matches!(recv(answer), Ok(Ok(_))));
                    pending = 0;
                }
            }
            installed &= installing.into_iter().all(|answer| matches!(recv(answer), Ok(Ok(_))));
            let publication = cache.as_ref().map(|cache| cache.legacy_guard(&admission));
            if matches!(publication, Some(None)) {
                respond_text(&mut stream, cors_origin, 409, "Conflict", "stale legacy manifest");
                return Some(());
            }
            if !installed {
                // The sender falls back to sending everything.
                *PUSH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
                let message = "the runtime did not install a cached file";
                respond_text(&mut stream, cors_origin, 503, "Service Unavailable", message);
                return Some(());
            }
            let lacks = |file: &&crate::push_cache::ManifestFile| answer.missing.contains(&file.hash);
            let (sending, have): (Vec<_>, Vec<_>) = manifest.files.iter().partition(lacks);
            let announced = Push {
                files: sending.len() as u64,
                bytes: sending.iter().map(|file| file.size).sum(),
                held_bytes: have.iter().map(|file| file.size).sum(),
                from_manifest: true,
            };
            {
                let mut push = PUSH.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cache) = &cache {
                    cache.legacy_activity();
                }
                *push = Some(announced);
            }
            let body = serde_json::to_vec(&answer).unwrap_or_default();
            respond_bytes(&mut stream, cors_origin, 200, "OK", "application/json", &body)
        }
        ("POST", "/clear-push-cache") => {
            let freed = crate::push_cache::installed().map_or(0, |cache| cache.clear());
            let message = format!("cleared the pushed-file cache ({freed} bytes)");
            respond_text(&mut stream, cors_origin, 200, "OK", &message)
        }
        ("POST", "/sync-assets") => {
            let paths = match parse_json_capped::<ProjectAssetPaths>(
                &mut reader,
                content_length,
                debug_protocol::MAX_ASSET_MANIFEST_BYTES,
            ) {
                Ok(paths) => paths,
                Err(error) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        400,
                        "Bad Request",
                        &format!("body must be a JSON array of asset paths: {error}"),
                    );
                    return Some(());
                }
            };
            if let Some(error) = paths
                .iter()
                .find_map(|path| debug_protocol::validate_project_asset_path(path).err())
            {
                respond_text(
                    &mut stream,
                    cors_origin,
                    400,
                    "Bad Request",
                    &format!("bad asset manifest: {error}"),
                );
                return Some(());
            }
            let (resp_tx, resp_rx) = mpsc::channel();
            let request = if stage.is_some() {
                let result = crate::push_cache::installed().ok_or_else(|| "no push cache".to_string())
                    .and_then(|cache| cache.finish(admission, live, paths));
                match result {
                    Ok(assets) => DebugRequest::StageAssets(assets, resp_tx),
                    Err(error) => {
                        respond_text(&mut stream, cors_origin, 409, "Conflict", &error);
                        return Some(());
                    }
                }
            } else {
                if let Some(cache) = crate::push_cache::installed() {
                    let Some(_guard) = cache.legacy_guard(&admission) else {
                        respond_text(&mut stream, cors_origin, 409, "Conflict", "stale legacy sync");
                        return Some(());
                    };
                    clear_legacy_push();
                    cache.end();
                } else {
                    clear_legacy_push();
                }
                DebugRequest::SyncAssets(paths, admission, resp_tx)
            };
            if tx.send(request).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            respond_result(&mut stream, cors_origin, recv(resp_rx), "asset sync")
        }
        ("POST", "/reset") => {
            // No body, but one sent is read (see `/capture`).
            if read_body(&mut reader, content_length.or(Some(0)), MAX_COMMAND_BYTES).is_err() {
                respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                return Some(());
            }
            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send(DebugRequest::Reset(resp_tx)).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            // A reset re-checks the program, as a load does.
            let reply = resp_rx.recv_timeout(LOAD_REPLY_TIMEOUT);
            respond_result(&mut stream, cors_origin, reply, "reset")
        }
        ("POST", "/reload-source") | ("POST", "/reload-project") | ("POST", "/load-project") => {
            let body = match read_body(
                &mut reader,
                content_length,
                debug_protocol::MAX_RELOAD_BYTES,
            ) {
                Ok(body) => body,
                Err(BodyError::MissingLength | BodyError::TooLarge) => {
                    respond_text(
                        &mut stream,
                        cors_origin,
                        413,
                        "Payload Too Large",
                        "source too large (or missing Content-Length); limit is 4MB",
                    );
                    return Some(());
                }
                Err(BodyError::Invalid) => {
                    respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                    return Some(());
                }
            };
            let (resp_tx, resp_rx) = mpsc::channel();
            let request = if path == "/reload-project" || path == "/load-project" {
                let files = match serde_json::from_slice::<ProjectSources>(&body) {
                    Ok(files) => files,
                    Err(error) => {
                        respond_text(
                            &mut stream,
                            cors_origin,
                            400,
                            "Bad Request",
                            &format!("body must be a JSON array of [path, source] pairs: {error}"),
                        );
                        return Some(());
                    }
                };
                // A load may name the host session serving missing files,
                // and the project.
                let (host, query) = match debug_protocol::take_load_host(query) {
                    Ok(split) if path == "/load-project" || split.0 == LoadHost::default() => {
                        split
                    }
                    Ok(_) => {
                        let error = "only /load-project declares a session or name";
                        respond_text(&mut stream, cors_origin, 400, "Bad Request", error);
                        return Some(());
                    }
                    Err(error) => {
                        respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                        return Some(());
                    }
                };
                // The push may DECLARE its same-file entry role in the query
                // string; no query means the running role stands.
                let role = match debug_protocol::parse_entry_role_query(&query) {
                    Ok(role) => role,
                    Err(error) => {
                        respond_text(&mut stream, cors_origin, 400, "Bad Request", &error);
                        return Some(());
                    }
                };
                if path == "/load-project" {
                    DebugRequest::LoadProject(files, role, host, resp_tx)
                } else {
                    DebugRequest::ReloadProject(files, role, resp_tx)
                }
            } else {
                let source = match String::from_utf8(body) {
                    Ok(source) => source,
                    Err(_) => {
                        respond_text(&mut stream, cors_origin, 400, "Bad Request", "bad body");
                        return Some(());
                    }
                };
                DebugRequest::ReloadSource(source, resp_tx)
            };
            if tx.send(request).is_err() {
                return runtime_gone(&mut stream, cors_origin);
            }
            let reply = resp_rx.recv_timeout(LOAD_REPLY_TIMEOUT);
            respond_result(&mut stream, cors_origin, reply, "reload")
        }
        _ => respond_text(&mut stream, cors_origin, 404, "Not Found", "not found"),
    }
    Some(())
}

static ASSET_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Held files a manifest installs before waiting for the shell to take them.
const MANIFEST_BATCH_BYTES: usize = 64 * 1024 * 1024;

static ASSET_FILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Legacy files `POST /reload-asset` has received in this process (not those a
/// push's manifest installed from the cache).
pub fn asset_files_received() -> u64 {
    ASSET_FILES.load(std::sync::atomic::Ordering::Relaxed)
}

pub use crate::load_status::Push;

/// The push in flight, until its `/sync-assets`.
static PUSH: std::sync::Mutex<Option<Push>> = std::sync::Mutex::new(None);

/// Sample legacy counters and sender selection together. A legacy
/// writer cannot clear staged progress halfway through this read.
pub fn upload_progress() -> (u64, u64, Option<Push>, Option<crate::load_status::Transfer>) {
    let push = PUSH.lock().unwrap_or_else(|e| e.into_inner());
    let transfer = crate::push_cache::installed().and_then(|cache| cache.progress());
    (asset_files_received(), asset_bytes_received(), *push, transfer)
}

/// What the push in flight will send; `None` between pushes and from a
/// sender that says nothing.
pub fn push_announced() -> Option<Push> {
    *PUSH.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Legacy bytes `POST /reload-asset` has received in this process, parts of an
/// unfinished upload included: a shell's "receiving" progress.
pub fn asset_bytes_received() -> u64 {
    ASSET_BYTES.load(std::sync::atomic::Ordering::Relaxed)
}

/// An asset envelope arriving in parts (`POST /reload-asset?upload=…`).
pub(crate) struct Upload {
    id: u64,
    total: usize,
    bytes: Vec<u8>,
}

impl Upload {
    pub(crate) fn path(&self) -> Result<Option<&str>, String> {
        let Some(prefix) = self.bytes.first_chunk::<4>() else { return Ok(None) };
        let len = u32::from_be_bytes(*prefix) as usize;
        if len > debug_protocol::MAX_ASSET_PATH_BYTES || 4 + len > self.total || self.total - 4 - len > debug_protocol::MAX_ASSET_BYTES {
            return Err("invalid asset envelope length".into());
        }
        let Some(path) = self.bytes.get(4..4 + len) else { return Ok(None) };
        let path = std::str::from_utf8(path).map_err(|_| "asset path must be UTF-8")?;
        debug_protocol::validate_project_asset_path(path)?;
        Ok(Some(path))
    }

    // The manifest counts file contents, excluding the length-prefixed path.
    pub(crate) fn payload_bytes(&self) -> u64 {
        let Some(header) = self.bytes.first_chunk::<4>() else { return 0 };
        (self.bytes.len() as u64).saturating_sub(4 + u32::from_be_bytes(*header) as u64)
    }
}

/// Only legacy senders lack a manifest that owns their partial envelope.
static UPLOAD: std::sync::Mutex<Option<Upload>> = std::sync::Mutex::new(None);

pub(crate) fn clear_legacy_push() {
    *UPLOAD.lock().unwrap() = None;
    *PUSH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// The whole envelope `part` belongs to: `part` itself when `query` names no
/// upload, the finished upload once this part completes it, `None` before
/// that. `Err` is the status to answer.
fn upload_part(
    query: &str,
    part: Vec<u8>,
    max: usize,
    admission: &std::sync::Weak<()>,
) -> Result<(Option<Vec<u8>>, u64), (u16, &'static str, String)> {
    let bad = |message: String| (400, "Bad Request", message);
    let Some(id) = query_number::<u64>(query, "upload").map_err(bad)? else {
        return Ok((Some(part), 0));
    };
    let number = |key| query_number::<usize>(query, key)?.ok_or(format!("a part needs {key}"));
    let offset = number("offset").map_err(bad)?;
    let total = number("total").map_err(bad)?;
    if total > max || offset.checked_add(part.len()).is_none_or(|end| end > total) {
        let message = format!("the parts exceed their total or the limit ({max} bytes)");
        return Err((413, "Payload Too Large", message));
    }
    let session = query_number::<u64>(query, "stage").map_err(bad)?;
    let append = |slot: &mut Option<Upload>, accepts: &dyn Fn(&str, u64, bool) -> bool| {
        let replacing = offset == 0 && slot.is_some();
        // Keep the previous upload until a replacement passes validation.
        let mut first = Upload { id, total, bytes: Vec::new() };
        let upload = if offset == 0 {
            &mut first
        } else if let Some(upload) = slot.as_mut().filter(|u| u.id == id && u.total == total && u.bytes.len() == offset) {
            upload
        } else {
            return Err((409, "Conflict", "part out of order: send the upload again from offset 0".into()));
        };
        upload.bytes.extend_from_slice(&part);
        let path = match upload.path() {
            Ok(None) if upload.bytes.len() == total => {
                upload.bytes.truncate(offset);
                return Err(bad("incomplete asset header".into()));
            }
            Ok(None) if replacing => {
                return Err((409, "Conflict", "a replacement needs the complete asset header".into()));
            }
            Ok(path) => path,
            Err(error) => {
                upload.bytes.truncate(offset);
                return Err(bad(error));
            }
        };
        if let Some(path) = path {
            let size = (total - 4 - path.len()) as u64;
            if !accepts(path, size, replacing) {
                upload.bytes.truncate(offset);
                return Err((409, "Conflict", "unexpected asset or duplicate during another upload".into()));
            }
        }
        let received = upload.payload_bytes().min(part.len() as u64);
        if offset == 0 {
            *slot = Some(first);
        }
        let complete = offset + part.len() == total;
        Ok((if complete { slot.take().map(|u| u.bytes) } else { None }, received))
    };
    match session {
        None => append(&mut UPLOAD.lock().unwrap(), &|_, _, _| true),
        Some(_) => crate::push_cache::installed()
            .and_then(|cache| cache.with_partial(admission, append))
            .ok_or_else(|| (409, "Conflict", "stale upload".to_string()))?,
    }
}

/// Answer `POST /capture`, waiting for the picture of game `frame` or later
/// when one is given. `None` as for [`handle`].
fn capture(
    stream: &mut TcpStream,
    tx: &mpsc::Sender<DebugRequest>,
    frame: Option<u64>,
    cors_origin: Option<&str>,
) -> Option<()> {
    let until = Instant::now() + CAPTURE_REPLY_TIMEOUT;
    let mut retried = None;
    let answer = loop {
        let (resp_tx, resp_rx) = mpsc::channel();
        if tx.send(DebugRequest::Capture(frame, resp_tx)).is_err() {
            return runtime_gone(stream, cors_origin);
        }
        match resp_rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            // A capture naming no frame holds the accept loop: it never retries.
            Ok(Err(error @ (CaptureError::NotYet(_) | CaptureError::Busy)))
                if frame.is_some() && Instant::now() < until =>
            {
                retried = Some(error);
                std::thread::sleep(CAPTURE_RETRY);
            }
            // The last ask ran out of time: why the one before it was refused.
            Err(mpsc::RecvTimeoutError::Timeout) => {
                break retried.map_or(Err(mpsc::RecvTimeoutError::Timeout), |error| Ok(Err(error)))
            }
            answer => break answer,
        }
    };
    let (code, reason, message) = match answer {
        Ok(Ok(captured)) => {
            let mut headers = header_line(FRAME_HEADER, &captured.frame.to_string());
            if let Some(error) = captured.step_error {
                headers += &header_line(STEP_ERROR_HEADER, &error.to_string());
            }
            respond_with(stream, cors_origin, 200, "OK", "image/png", &headers, &captured.png);
            return Some(());
        }
        Ok(Err(CaptureError::Unavailable(message))) => (503, "Service Unavailable", message),
        Ok(Err(CaptureError::Failed(message))) => (500, "Internal Server Error", message),
        Ok(Err(CaptureError::Busy)) => {
            (503, "Service Unavailable", "another capture is still being taken".to_string())
        }
        Ok(Err(CaptureError::NotYet(shown))) => (
            504,
            "Gateway Timeout",
            format!(
                "no picture of game frame {} within {} s; the last one seen shows frame {shown}: \
                 step or resume the clock to reach it (`GET /state`: frame, pending_steps, clock.paused)",
                frame.unwrap_or_default(),
                CAPTURE_REPLY_TIMEOUT.as_secs()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Timeout) => (
            503,
            "Service Unavailable",
            format!(
                "runtime rendered no frame to capture within {} s (is `GET /state`'s \
                 frame still advancing?)",
                CAPTURE_REPLY_TIMEOUT.as_secs()
            ),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            (500, "Internal Server Error", "capture failed".to_string())
        }
    };
    respond_text(stream, cors_origin, code, reason, &message);
    Some(())
}

fn state_model(query: &str) -> Result<StateModel, String> {
    let model = query_number::<u8>(query, "model")?;
    let mut fields = query.split('&').filter_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key == "fields").then_some(value)
    });
    let Some(raw) = fields.next() else {
        return Ok(if model == Some(0) { StateModel::Omit } else { StateModel::Full });
    };
    if model == Some(0) || fields.next().is_some() {
        return Err("give fields once and without model=0".into());
    }
    // URLSearchParams escapes the comma. Record identifiers cannot contain one.
    let decoded = debug_protocol::percent_decode(raw)?;
    let names: Vec<_> = decoded.split(',').map(String::from).collect();
    if names.iter().any(String::is_empty) {
        return Err("fields needs comma-separated names".into());
    }
    Ok(StateModel::Fields(names))
}

/// `key=N` from a query (`None` when absent): `GET /frames`' `last`,
/// `GET /input-log`'s `from`, `GET /state`'s `model`.
fn query_number<T: std::str::FromStr>(query: &str, key: &str) -> Result<Option<T>, String> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
        .map(|n| n.parse().map_err(|_| format!("{key} must be a whole number, got {n:?}")))
        .transpose()
}

fn is_protocol_path(path: &str) -> bool {
    debug_protocol::DEBUG_ROUTES
        .iter()
        .any(|route| route.path == path)
}

/// Browser access is intentionally limited to IDEs served from this machine.
/// Origin syntax is much smaller than general URL syntax: a scheme and
/// authority only, with no credentials, path, query, or fragment.
fn is_loopback_origin(origin: &str) -> bool {
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    if authority.is_empty()
        || authority.contains('/')
        || authority.contains('?')
        || authority.contains('#')
        || authority.contains('@')
        || authority.chars().any(char::is_whitespace)
    {
        return false;
    }

    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((address, suffix)) = rest.split_once(']') else {
            return false;
        };
        if address != "::1" {
            return false;
        }
        if suffix.is_empty() {
            ("[::1]", None)
        } else if let Some(port) = suffix.strip_prefix(':') {
            ("[::1]", Some(port))
        } else {
            return false;
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, Some(port))
    } else {
        (authority, None)
    };

    if !host.eq_ignore_ascii_case("localhost") && host != "127.0.0.1" && host != "[::1]" {
        return false;
    }
    match port {
        None => true,
        Some(port) => !port.is_empty() && port.parse::<u16>().is_ok(),
    }
}

/// Answer a telemetry report as JSON, serialized on this transport thread.
fn respond_report<T: serde::Serialize>(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    report: Result<T, mpsc::RecvTimeoutError>,
) {
    match report {
        Ok(report) => respond_bytes(
            stream,
            cors_origin,
            200,
            "OK",
            "application/json",
            serde_json::to_string(&report)
                .expect("telemetry reports are plain data")
                .as_bytes(),
        ),
        Err(_) => respond_text(stream, cors_origin, 500, "Internal Server Error", "telemetry failed"),
    }
}

/// How long a stream waits for a frame before checking that its client is
/// still there.
const STREAM_IDLE_CHECK: Duration = Duration::from_secs(1);
/// An uncapped stream's read-ahead frame older than this is skipped for a
/// newer one.
const STREAM_STALE_MS: f64 = 100.0;
/// A multipart part no newer frame follows within this is sent again, with
/// its original headers: a browser `<img>` shows a part only once the next
/// one arrives, and a paused hidden session renders only when its picture
/// can change.
const STREAM_REPEAT_AFTER: Duration = Duration::from_millis(50);

/// Serve `GET /stream` until the client goes away (see [`frame_stream`]).
fn stream_frames(
    mut stream: TcpStream,
    tx: &mpsc::Sender<DebugRequest>,
    query: &str,
    cors_origin: Option<&str>,
) {
    let params = match frame_stream::parse_query(query) {
        Ok(params) => params,
        Err(error) => return respond_text(&mut stream, cors_origin, 400, "Bad Request", &error),
    };
    let (resp_tx, resp_rx) = mpsc::channel();
    if tx.send(DebugRequest::Stream(params, resp_tx)).is_err() {
        runtime_gone(&mut stream, cors_origin);
        return;
    }
    let tap = match resp_rx.recv_timeout(CAPTURE_REPLY_TIMEOUT) {
        Ok(Ok(tap)) => tap,
        Ok(Err(message)) => {
            return respond_text(&mut stream, cors_origin, 503, "Service Unavailable", &message)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let message =
                "runtime did not start the stream (is `GET /state`'s rendered_frames advancing?)";
            return respond_text(&mut stream, cors_origin, 503, "Service Unavailable", message);
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let message = "stream failed";
            return respond_text(&mut stream, cors_origin, 500, "Internal Server Error", message);
        }
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: no-store\r\n{}Connection: close\r\n\r\n",
        params.content_type(),
        cors_headers(cors_origin),
    );
    let _ = stream.set_nodelay(true);
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let uncapped = params.interval().is_zero();
    // By deadline, so `fps` is the mean rate rather than interval + wait.
    let mut pacer = crate::FramePacer::new(params.interval());
    let mut seen = tap.joined_at;
    // The last part written, until it has been repeated.
    let mut unrepeated: Option<Vec<u8>> = None;
    loop {
        std::thread::sleep(pacer.delay(Instant::now()));
        tap.request();
        let wait = if unrepeated.is_some() { STREAM_REPEAT_AFTER } else { STREAM_IDLE_CHECK };
        let Some((mut seq, mut frame)) = tap.newer_than(seen, wait) else {
            if let Some(part) = unrepeated.take() {
                if stream.write_all(&part).is_err() {
                    return;
                }
                continue;
            }
            // No frame yet: stop if the client left or the render loop ended.
            if client_closed(&stream) || tap.is_closed() {
                return;
            }
            continue;
        };
        if uncapped {
            // A frame read ahead while a slow write was blocked is stale:
            // skip to the next one, unless it is a paused session's last.
            if frame_stream::unix_ms() - frame.captured_ms > STREAM_STALE_MS {
                tap.request();
                if let Some(newer) = tap.newer_than(seq, STREAM_REPEAT_AFTER) {
                    (seq, frame) = newer;
                }
            }
            // Read the next frame back while this one encodes.
            tap.request();
        }
        seen = seq;
        let Ok(jpeg) = frame_stream::encode_jpeg(&frame, &params) else {
            return;
        };
        let part = frame_stream::part(&jpeg, frame.rendered_frame, frame.captured_ms);
        if stream.write_all(&part).is_err() {
            return;
        }
        // Only an `<img>` (multipart) needs it.
        unrepeated = (!params.octet).then_some(part);
    }
}

/// Whether the peer has closed its end: end-of-stream or an error. A read
/// that would block, or bytes it sent, mean it is still there.
fn client_closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let closed = match stream.peek(&mut [0]) {
        Ok(read) => read == 0,
        Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(false);
    closed
}

fn runtime_gone(stream: &mut TcpStream, cors_origin: Option<&str>) -> Option<()> {
    respond_text(
        stream,
        cors_origin,
        503,
        "Service Unavailable",
        "runtime gone",
    );
    None
}

fn respond_result(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    result: Result<Result<String, String>, mpsc::RecvTimeoutError>,
    operation: &str,
) {
    match result {
        Ok(Ok(status)) => respond_text(stream, cors_origin, 200, "OK", &status),
        Ok(Err(message)) => respond_text(stream, cors_origin, 400, "Bad Request", &message),
        Err(mpsc::RecvTimeoutError::Timeout) => respond_text(
            stream,
            cors_origin,
            503,
            "Service Unavailable",
            &format!("runtime did not apply the {operation} in time"),
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => respond_text(
            stream,
            cors_origin,
            500,
            "Internal Server Error",
            &format!("{operation} failed"),
        ),
    }
}

fn respond_text(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    code: u16,
    reason: &str,
    body: &str,
) {
    respond_bytes(
        stream,
        cors_origin,
        code,
        reason,
        "text/plain; charset=utf-8",
        body.as_bytes(),
    )
}

fn cors_headers(cors_origin: Option<&str>) -> String {
    cors_origin.map_or_else(String::new, |origin| {
        format!(
            "Access-Control-Allow-Origin: {origin}\r\n\
             Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type\r\n\
             Access-Control-Allow-Private-Network: true\r\n\
             Vary: Origin\r\n"
        )
    })
}

fn respond_bytes(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) {
    respond_with(stream, cors_origin, code, reason, content_type, "", body)
}

/// One header line. The value may quote the game's own strings, so it is cut
/// to 1000 printable ASCII characters: a newline would start another header.
fn header_line(name: &str, value: &str) -> String {
    let value: String = value
        .chars()
        .take(1000)
        .map(|c| match c {
            ' '..='~' => c,
            c if c.is_control() => ' ',
            _ => '?',
        })
        .collect();
    format!("{name}: {value}\r\n")
}

/// [`respond_bytes`] with more header lines, each ending in `\r\n`.
fn respond_with(
    stream: &mut TcpStream,
    cors_origin: Option<&str>,
    code: u16,
    reason: &str,
    content_type: &str,
    headers: &str,
    body: &[u8],
) {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         {headers}{}Connection: close\r\n\r\n",
        body.len(),
        cors_headers(cors_origin),
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use std::net::Shutdown;

    use super::*;
    use crate::debug_protocol::{Captured, PausedBy, TimeCommand};

    fn connect(listener: &TcpListener, request: String) -> std::thread::JoinHandle<String> {
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        })
    }

    #[test]
    fn scoped_routes_check_the_launch_before_dispatch() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let (tx, rx) = mpsc::channel();
        let send = |launch, request: &str| {
            let client = connect(&listener, format!("{request} HTTP/1.1\r\nContent-Length: 0\r\n\r\n"));
            handle_launch(listener.accept().unwrap().0, &tx, launch).unwrap();
            client.join().unwrap()
        };
        for route in ["GET /", "GET /launch/one/"] {
            let response = send(Some("one"), route);
            let (_, body) = response.split_once("\r\n\r\n").unwrap();
            assert_eq!(serde_json::from_str::<serde_json::Value>(body).unwrap()["launch_id"], "one");
        }
        for launch in [Some("two"), None] {
            let response = send(launch, "POST /launch/one/reset");
            assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        }
        let body = "a".repeat(128 * 1024);
        let upload = connect(&listener, format!(
            "POST /launch/one/reload-asset HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}", body.len()
        ));
        handle_launch(listener.accept().unwrap().0, &tx, Some("two")).unwrap();
        assert!(upload.join().unwrap().starts_with("HTTP/1.1 409"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn discovery_is_served_from_the_shared_contract() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(
            &listener,
            "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n".into(),
        );
        let (tx, _rx) = mpsc::channel();
        handle(listener.accept().unwrap().0, &tx).unwrap();

        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Content-Type: application/json\r\n"));
        assert!(!response.contains("Access-Control-Allow-Origin"));
        let body = response.split("\r\n\r\n").nth(1).unwrap();
        assert_eq!(body, debug_protocol::discovery_json());
    }

    #[test]
    fn frames_passes_last_through_and_rejects_a_bad_one() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(&listener, "GET /frames?last=2 HTTP/1.1\r\n\r\n".into());
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
        match rx.recv().unwrap() {
            DebugRequest::Frames(last, response) => {
                assert_eq!(last, Some(2));
                let mut telemetry = crate::frame_telemetry::FrameTelemetry::new(60.0);
                for frame in 0..5 {
                    telemetry.push(crate::frame_telemetry::FrameRecord { frame, ..Default::default() });
                }
                response.send(telemetry.frames(last)).unwrap();
            }
            _ => panic!("expected a frames request"),
        }
        server.join().unwrap();
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        let body: serde_json::Value =
            serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["frames"][0]["frame"], 3);
        assert_eq!(body["frames"].as_array().unwrap().len(), 2);

        assert_eq!(query_number::<usize>("", "last"), Ok(None));
        assert!(query_number::<usize>("last=many", "last").is_err());
    }

    #[test]
    fn a_profile_waits_without_holding_up_the_server() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let (tx, rx) = mpsc::channel();
        let ask = |body: &str| {
            let request = format!("POST /profile HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            let client = connect(&listener, request);
            // Back before the answer is sent, free for the next connection.
            handle(listener.accept().unwrap().0, &tx).unwrap();
            client
        };
        let asked = || match rx.try_recv() {
            Ok(DebugRequest::Profile(command, _, respond)) => (command.frames, respond),
            _ => panic!("expected a profile request"),
        };
        assert!(ask(r#"{"frames": 0}"#).join().unwrap().starts_with("HTTP/1.1 400"));

        let client = ask("{}");
        let (frames, respond) = asked();
        assert_eq!(frames, function_profile::DEFAULT_FRAMES);
        respond.send(Ok(function_profile::FunctionProfile { frames, functions: vec![] })).unwrap();
        let answer = client.join().unwrap();
        assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with(r#"{"frames":120,"functions":[]}"#), "{answer}");

        // Replaced by another, its sender is dropped.
        let client = ask(r#"{"frames": 5}"#);
        drop(asked());
        assert!(client.join().unwrap().starts_with("HTTP/1.1 409"));
    }

    /// `GET /mirror` answered with `snapshot`: the raw response.
    fn mirror(snapshot: Option<debug_protocol::MirrorSnapshot>) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(&listener, "GET /mirror HTTP/1.1\r\n\r\n".into());
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
        match rx.recv().unwrap() {
            DebugRequest::Mirror(response) => response.send(snapshot).unwrap(),
            _ => panic!("expected a mirror request"),
        }
        server.join().unwrap();
        client.join().unwrap()
    }

    #[test]
    fn mirror_serves_the_frame_and_its_view_compactly_and_bounded() {
        use crate::{Camera, Frame, Scene3D};
        let snapshot = |scene: Scene3D| debug_protocol::MirrorSnapshot {
            rendered_frames: 7,
            tts: 1.5,
            view: Some(Camera::default()),
            scene: std::sync::Arc::new(Frame::new(Camera::default(), scene)),
        };
        let small = snapshot(Scene3D::cube());
        let response = mirror(Some(small.clone()));
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        let body = response.split("\r\n\r\n").nth(1).unwrap();
        assert!(!body.contains('\n'), "compact JSON");
        let back: debug_protocol::MirrorSnapshot = serde_json::from_str(body).unwrap();
        assert_eq!(back, small);

        assert!(mirror(None).starts_with("HTTP/1.1 503 "));

        // A frame past the bound is refused, not sent.
        let huge = Scene3D {
            obj: crate::SceneObject::Group(vec![Scene3D::cube(); 200_000]),
            xform: cgmath::SquareMatrix::identity(),
        };
        let response = mirror(Some(snapshot(huge)));
        assert!(response.starts_with("HTTP/1.1 413 "), "{}", &response[..80]);
        assert!(response.contains("over the mirror's 8 MiB"));
    }

    #[test]
    fn input_log_parses_from() {
        assert_eq!(query_number::<u64>("x=1&from=42", "from"), Ok(Some(42)));
        assert_eq!(query_number::<u64>("fromage=1", "from"), Ok(None));
        assert!(query_number::<u64>("from=-1", "from").is_err());
    }

    #[test]
    fn reload_project_decodes_and_round_trips_runtime_status() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let body = r#"[["game.fun","let init = 1"]]"#;
        let request = format!(
            "POST /reload-project HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = connect(&listener, request);
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::ReloadProject(files, role, response) => {
                assert_eq!(role, None);
                assert_eq!(files, vec![("game.fun".into(), "let init = 1".into())]);
                response.send(Ok("reloaded project".into())).unwrap();
            }
            _ => panic!("expected project reload request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("reloaded project"));
    }

    #[test]
    fn project_reports_the_running_sources_as_json() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(
            &listener,
            "GET /project HTTP/1.1\r\nHost: localhost\r\n\r\n".into(),
        );
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::Project(response) => response
                .send(Some(vec![("game.fun".into(), "let init = 1".into())]))
                .unwrap(),
            _ => panic!("expected a project request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Content-Type: application/json\r\n"));
        assert!(response.ends_with(r#"[["game.fun","let init = 1"]]"#));
    }

    /// A producer with no source-shaped logic must say so, rather than answer
    /// an empty project a caller would happily save over its real files.
    #[test]
    fn project_is_not_implemented_when_the_producer_has_no_sources() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(
            &listener,
            "GET /project HTTP/1.1\r\nHost: localhost\r\n\r\n".into(),
        );
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::Project(response) => response.send(None).unwrap(),
            _ => panic!("expected a project request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        assert!(client
            .join()
            .unwrap()
            .starts_with("HTTP/1.1 501 Not Implemented\r\n"));
    }

    #[test]
    fn load_project_is_distinct_from_model_preserving_reload() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let body = r#"[["game.fun","let init = 1"]]"#;
        let request = format!(
            "POST /load-project HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = connect(&listener, request);
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::LoadProject(files, role, host, response) => {
                assert_eq!(files, vec![("game.fun".into(), "let init = 1".into())]);
                assert_eq!(role, None, "no query = the running role stands");
                assert_eq!(host, LoadHost::default());
                response.send(Ok("loaded project".into())).unwrap();
            }
            _ => panic!("expected new project load request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("loaded project"));
    }

    /// The project-files routes: a load names its host session, the device's
    /// requests come back as JSON, and a reply reaches the runtime decoded;
    /// the runtime's refusals are 409s.
    #[test]
    fn project_files_routes_carry_sessions_requests_and_replies() {
        use crate::debug_protocol::{
            encode_project_file_reply, ProjectFileReply, ProjectFileRequest, ProjectFileRequests,
            ProjectFileStatus, ProjectSession,
        };
        let serve = |request: String| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            (client, server, rx)
        };

        let body = r#"[["game.fun","let init = 1"]]"#;
        let (client, server, rx) = serve(format!(
            "POST /load-project?prefix=&session=5&dir=src&name=my%20game HTTP/1.1\r\nHost: localhost\r\n\
Content-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        match rx.recv().unwrap() {
            DebugRequest::LoadProject(_, role, host, response) => {
                assert!(role.is_some());
                let entry_dir = "src/".to_string();
                assert_eq!(host.session, Some(ProjectSession { id: 5, entry_dir }));
                assert_eq!(host.name.as_deref(), Some("my game"));
                response.send(Ok("loaded".into())).unwrap();
            }
            _ => panic!("expected a load"),
        }
        server.join().unwrap();
        assert!(client.join().unwrap().starts_with("HTTP/1.1 200 OK\r\n"));

        let (client, server, rx) =
            serve("GET /project-files HTTP/1.1\r\nHost: localhost\r\n\r\n".into());
        match rx.recv().unwrap() {
            DebugRequest::ProjectFileRequests(_, response) => response
                .send(Ok(ProjectFileRequests {
                    session: 5,
                    requests: vec![ProjectFileRequest {
                        path: "ss2/a.bin".into(),
                        have: None,
                    }],
                }))
                .unwrap(),
            _ => panic!("expected a requests poll"),
        }
        server.join().unwrap();
        assert!(client
            .join()
            .unwrap()
            .ends_with(r#"{"session":5,"requests":[{"path":"ss2/a.bin","have":null}]}"#));

        let reply = ProjectFileReply {
            session: 4,
            path: "ss2/a.bin".into(),
            status: ProjectFileStatus::Bytes {
                version: "v".into(),
                bytes: b"abc".to_vec(),
            },
        };
        let body = String::from_utf8(encode_project_file_reply(&reply)).unwrap();
        let (client, server, rx) = serve(format!(
            "POST /project-files HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        match rx.recv().unwrap() {
            DebugRequest::ProjectFileReply(got, response) => {
                assert_eq!(got, reply);
                response.send(Err("stale session".into())).unwrap();
            }
            _ => panic!("expected a reply"),
        }
        server.join().unwrap();
        let response = client.join().unwrap();
        assert!(
            response.starts_with("HTTP/1.1 409 Conflict\r\n"),
            "{response}"
        );

        // Only a load declares a session.
        let (client, server, _rx) = serve(format!(
            "POST /reload-project?session=5 HTTP/1.1\r\nHost: localhost\r\n\
Content-Length: {}\r\n\r\n{}",
            2, "[]"
        ));
        server.join().unwrap();
        assert!(client.join().unwrap().starts_with("HTTP/1.1 400"));
    }

    /// A project push may DECLARE its same-file entry role in the query
    /// string — how a device session (which has no command line) learns which
    /// contract to boot. A malformed declaration is a 400, not a silently
    /// wrong contract.
    #[test]
    fn a_project_push_carries_the_entry_role_it_declares() {
        use crate::functor_lang_producer::EntryRole;
        let push = |query: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let body = r#"[["game.fun","let init = 1"]]"#;
            let request = format!(
                "POST /reload-project{query} HTTP/1.1\r\nHost: localhost\r\n\
Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            let role = match rx.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(DebugRequest::ReloadProject(_, role, response)) => {
                    response.send(Ok("reloaded".into())).unwrap();
                    Some(role)
                }
                Ok(_) => panic!("expected a project reload"),
                // A rejected query never reaches the runtime loop.
                Err(_) => None,
            };
            server.join().unwrap();
            (role, client.join().unwrap())
        };

        let (role, response) = push("?module=Server");
        assert_eq!(role, Some(Some(EntryRole::Module("Server".into()))));
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");

        let (role, _) = push("?prefix=server");
        assert_eq!(role, Some(Some(EntryRole::Prefix("server".into()))));

        // The plain contract declares itself explicitly, so a live role can be
        // switched back off — unlike silence, which keeps the running role.
        let (role, _) = push("?prefix=");
        assert_eq!(role, Some(Some(EntryRole::Prefix(String::new()))));

        let (role, response) = push("?module=Server&prefix=server");
        assert_eq!(role, None, "a doubly-declared role never loads");
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{response}"
        );

        let (role, response) = push("?module=Ser%20ver");
        assert_eq!(role, None, "a non-identifier role never loads");
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{response}"
        );

        // A typo'd key is a 400, not a silent "declared nothing" that would
        // keep the running contract while reporting success.
        let (role, response) = push("?moduel=Server");
        assert_eq!(role, None, "an unknown role key never loads");
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{response}"
        );
    }

    /// A body on `POST /capture` (clients often send `{}`) is drained before
    /// the reply: closing with request bytes unread resets the connection,
    /// which can drop the PNG before the client reads it.
    #[test]
    fn a_capture_with_a_body_returns_the_whole_png() {
        let png = vec![7u8; 1 << 20];
        for _ in 0..20 {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            let client = std::thread::spawn(move || {
                let mut stream = TcpStream::connect(address).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                // Headers and body in separate writes, as HTTP clients send
                // them, so the body lands after the server's first read.
                stream
                    .write_all(b"POST /capture HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n")
                    .unwrap();
                std::thread::sleep(Duration::from_millis(20));
                stream.write_all(b"{}").unwrap();
                let mut response = Vec::new();
                stream.read_to_end(&mut response).map(|_| response)
            });
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            match rx.recv().unwrap() {
                DebugRequest::Capture(_, response) => {
                    let captured = Captured { png: png.clone(), frame: 0, step_error: None };
                    response.send(Ok(captured)).unwrap_or_else(|_| panic!("the reply is wanted"))
                }
                _ => panic!("expected capture request"),
            }
            assert_eq!(server.join().unwrap(), Some(()));
            let response = client.join().unwrap().expect("the response arrives whole");
            assert!(response.starts_with(b"HTTP/1.1 200 OK\r\n"));
            assert!(response.ends_with(&png));
            let head = String::from_utf8_lossy(&response[..response.len() - png.len()]).into_owned();
            assert!(!head.contains(STEP_ERROR_HEADER), "{head}");
        }
    }

    /// A failing game's picture says so, on one header line whatever the
    /// game's message holds.
    #[test]
    fn a_failing_games_capture_names_its_error() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let request = "POST /capture HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        let client = connect(&listener, request.into());
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
        let DebugRequest::Capture(None, response) = rx.recv().unwrap() else {
            panic!("expected capture request")
        };
        let step_error = Some(crate::step_errors::StepError {
            entry: "draw".into(),
            at: "game.fun:3:7".into(),
            message: "no \u{201c}door\u{201d}\r\nEvil: 1".into(),
            frame: 4,
            count: 1,
        });
        let _ = response.send(Ok(Captured { png: b"png".to_vec(), frame: 4, step_error }));
        server.join().unwrap();
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(
            response.contains("\r\nx-functor-step-error: draw at game.fun:3:7: no ?door?  Evil: 1\r\n"),
            "{response}"
        );
        assert!(response.contains("\r\nx-functor-frame: 4\r\n"), "{response}");
        assert!(response.ends_with("\r\n\r\npng"), "{response}");
    }

    /// `?frame=N` keeps asking until the picture shows N, and the accept loop
    /// serves the step it waits for meanwhile.
    #[test]
    fn a_capture_waits_for_its_frame_while_other_requests_are_served() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let rx = spawn_listener(listener.try_clone().unwrap()).unwrap();
        let send = |request: &str| connect(&listener, request.into());
        let captured = send("POST /capture?frame=3 HTTP/1.1\r\nContent-Length: 0\r\n\r\n");
        // Refused once each way before the step it waits for is even sent.
        let mut refusals = vec![CaptureError::Busy, CaptureError::NotYet(2)];
        let mut shown = 2;
        let mut stepped = None;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                DebugRequest::Capture(Some(3), response) if shown < 3 => {
                    let refusal = refusals.pop().unwrap_or(CaptureError::NotYet(shown));
                    let _ = response.send(Err(refusal));
                    if !refusals.is_empty() {
                        continue;
                    }
                    let step = r#"{"type":"advance","dts":0.016}"#;
                    stepped.get_or_insert_with(|| {
                        send(&format!(
                            "POST /time HTTP/1.1\r\nContent-Length: {}\r\n\r\n{step}",
                            step.len()
                        ))
                    });
                }
                DebugRequest::Capture(Some(3), response) => {
                    let _ = response.send(Ok(Captured { png: b"png".to_vec(), frame: shown, step_error: None }));
                    break;
                }
                DebugRequest::Time(_, response) => {
                    shown += 1;
                    response.send(Ok(())).unwrap();
                }
                _ => panic!("unexpected request"),
            }
        }
        assert!(stepped.unwrap().join().unwrap().starts_with("HTTP/1.1 200"));
        let captured = captured.join().unwrap();
        assert!(captured.contains("\r\nx-functor-frame: 3\r\n"), "{captured}");
    }

    /// A scene summary answers from the frame the mirror shares, never asking
    /// the render loop to serialize the scene. A bad query asks it nothing.
    #[test]
    fn summaries_are_bounded_and_the_whole_documents_stay() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let rx = spawn_listener(listener.try_clone().unwrap()).unwrap();
        let get = |path: &str| connect(&listener, format!("GET {path} HTTP/1.1\r\n\r\n"));
        let answer = |request: DebugRequest| match request {
            DebugRequest::Mirror(response) => {
                let scene = std::sync::Arc::new(crate::Frame::new(crate::Camera::default(), crate::Scene3D::cube()));
                let _ = response.send(Some(debug_protocol::MirrorSnapshot { rendered_frames: 3, tts: 0.0, view: None, scene }));
            }
            DebugRequest::Scene(response) => response.send("WHOLE".into()).unwrap(),
            DebugRequest::Trace(response) => response
                .send(r#"{"paused":true,"frame":1,"tts":0.5,"invocations":[{"entry":"draw"}],"coverage":{}}"#.into())
                .unwrap(),
            DebugRequest::Physics(query, response) => {
                response.send(physics_summary::of_game(&query)).unwrap();
            }
            DebugRequest::Ui(response) => {
                let ui = crate::ui::View::Button { slot: 0, label: "Go".into() };
                response.send(ui_controls::UiTrees { ui, open_ui: vec![true], ..Default::default() }).unwrap();
            }
            _ => panic!("unexpected request"),
        };
        for (path, expected) in [
            ("/ui?kind=button", r#"[{"event":"ui_event","slot":0,"kind":"button","label":"Go","enabled":true}]"#),
            ("/physics?tag=ball", r#"{"bodies":{"total":0,"truncated":false,"items":[]},"contacts":{"total":0,"#),
            ("/physics?id=ball", "unknown key `id`"),
            ("/ui?kinds=button", "unknown key `kinds`"),
            ("/scene/summary?limit=1", "\"nodes\":{\"total\":1,\"truncated\":false,\"items\":[{\"path\":\"scene\""),
            ("/scene/summary?limit=0", "HTTP/1.1 400"),
            ("/scene/summary?depth=2", "unknown key `depth`"),
            ("/scene", "WHOLE"),
            ("/trace/summary?entry=tick", r#"{"paused":true,"frame":1,"tts":0.5,"invocations":{"total":0,"#),
            ("/trace/summary?field=result", "unknown key `field`"),
            ("/trace", r#""coverage""#),
        ] {
            let client = get(path);
            let refused = expected.contains("400") || expected.contains("unknown");
            if !refused {
                answer(rx.recv().unwrap());
            }
            let response = client.join().unwrap();
            assert!(response.contains(expected), "{path}: {response}");
            assert_eq!(response.starts_with("HTTP/1.1 400"), refused, "{path}");
        }
    }

    /// A frame that never comes answers within the bound, saying what is shown.
    #[test]
    fn a_capture_of_a_frame_that_never_comes_times_out() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let client = connect(
            &listener,
            "POST /capture?frame=9 HTTP/1.1\r\nContent-Length: 0\r\n\r\n".into(),
        );
        let rx = spawn_listener(listener).unwrap();
        let started = Instant::now();
        while let Ok(DebugRequest::Capture(_, response)) = rx.recv_timeout(Duration::from_secs(1)) {
            let _ = response.send(Err(CaptureError::NotYet(2)));
            assert!(started.elapsed() < CAPTURE_REPLY_TIMEOUT + Duration::from_secs(2), "still asking");
        }
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 504 "), "{response}");
        assert!(response.contains("no picture of game frame 9 within 8 s; the last one seen shows frame 2"), "{response}");
    }

    /// A clock command the runtime cannot honor must be a LOUD 409, not a `200
    /// ok` that did nothing — the silence a stepping harness cannot detect.
    #[test]
    fn a_time_command_the_runtime_refuses_is_a_conflict_not_an_ok() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let body = r#"{"type":"advance","dts":0.016,"frames":4,"by":"agent"}"#;
        let request = format!(
            "POST /time HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = connect(&listener, request);
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::Time(command, response) => {
                assert_eq!(
                    command,
                    TimeRequest {
                        command: TimeCommand::Advance {
                            dts: 0.016,
                            frames: 4
                        },
                        by: Some(PausedBy::Agent),
                        input: vec![],
                    }
                );
                response.send(Err("pinned by --fixed-time".into())).unwrap();
            }
            _ => panic!("expected time request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(
            response.starts_with("HTTP/1.1 409 Conflict\r\n"),
            "{response}"
        );
        assert!(response.ends_with("pinned by --fixed-time"));
    }

    /// `/time`'s `input` reaches the runtime before the command, without a
    /// frame's wait between them; a refused event is reported.
    #[test]
    fn a_time_commands_input_goes_ahead_of_it() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let body = r#"{"type":"advance","dts":0.016,"input":[{"type":"key","key":"W","down":true},{"type":"key","key":"Nope","down":true}]}"#;
        let request = format!(
            "POST /time HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = connect(&listener, request);
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        // All three arrive before any is answered.
        let [first, second, third] = [(); 3].map(|()| rx.recv().unwrap());
        let key = |request| match request {
            DebugRequest::Input(InputCommand::Key { key, down: true }, response) => (key, response),
            _ => panic!("expected key input"),
        };
        let ((w, w_answer), (nope, nope_answer)) = (key(first), key(second));
        assert_eq!((w.as_str(), nope.as_str()), ("W", "Nope"));
        w_answer.send(Ok(())).unwrap();
        nope_answer.send(Err("unknown key: Nope".into())).unwrap();
        match third {
            DebugRequest::Time(command, response) => {
                assert!(command.input.is_empty());
                response.send(Ok(())).unwrap();
            }
            _ => panic!("expected time request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{response}");
        assert!(response.ends_with("the command was applied; input 1 refused: unknown key: Nope"));
    }

    /// `?model=0` asks the runtime for a state without the model; absent or
    /// any other number keeps it, and a malformed value never reaches it.
    #[test]
    fn state_takes_model_from_the_query() {
        let get = |path: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let client = connect(
                &listener,
                format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
            );
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            // The reply is dropped unanswered (a 500): only the request matters.
            // A refused query sends none, and the server's exit ends the wait.
            let model = match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(DebugRequest::State(model, _)) => Some(model),
                Ok(_) => panic!("expected a state request"),
                Err(_) => None,
            };
            server.join().unwrap();
            (model, client.join().unwrap())
        };
        assert_eq!(get("/state").0, Some(StateModel::Full));
        assert_eq!(get("/state?model=1").0, Some(StateModel::Full));
        assert_eq!(get("/state?model=0").0, Some(StateModel::Omit));
        assert_eq!(
            get("/state?fields=score%2Cplayer%5Fid").0,
            Some(StateModel::Fields(vec!["score".into(), "player_id".into()]))
        );
        for query in ["fields=", "fields=x,,y", "fields=%xx", "fields=a&fields=b", "model=0&fields=a"] {
            let (model, response) = get(&format!("/state?{query}"));
            assert_eq!(model, None);
            assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
        }
        let (model, response) = get("/state?model=no");
        assert_eq!(model, None);
        assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
    }

    /// The seek target reaches the runtime as the state frame; its refusal
    /// and a malformed body are 400s.
    #[test]
    fn seek_forwards_the_frame_and_reports_refusal() {
        let post = |body: &str, answer: Option<Result<String, String>>| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let request = format!(
                "POST /seek HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            if let Some(answer) = answer {
                match rx.recv().unwrap() {
                    DebugRequest::Seek(frame, response) => {
                        assert_eq!(frame, 42);
                        response.send(answer).unwrap();
                    }
                    _ => panic!("expected a seek request"),
                }
            }
            server.join().unwrap();
            client.join().unwrap()
        };
        let ok = post(r#"{"frame":42}"#, Some(Ok("showing frame 42".into())));
        assert!(
            ok.starts_with("HTTP/1.1 200 OK\r\n") && ok.ends_with("showing frame 42"),
            "{ok}"
        );
        let refused = post(
            r#"{"frame":42}"#,
            Some(Err("seek: nothing recorded yet".into())),
        );
        assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
        for malformed in [r#"{"frame":-1}"#, r#"{"frame":42,"branch":true}"#] {
            let response = post(malformed, None);
            assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
        }
    }

    /// The switch reaches the runtime as sent; its refusal and a malformed
    /// body are 400s.
    #[test]
    fn preview_forwards_the_switch_and_reports_refusal() {
        let post = |body: &str, answer: Option<Result<String, String>>| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let request = format!(
                "POST /preview HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            if let Some(answer) = answer {
                match rx.recv().unwrap() {
                    DebugRequest::Preview(command, response) => {
                        assert!(command.extrapolate);
                        response.send(answer).unwrap();
                    }
                    _ => panic!("expected a preview request"),
                }
            }
            server.join().unwrap();
            client.join().unwrap()
        };
        let ok = post(r#"{"extrapolate":true}"#, Some(Ok("extrapolate on".into())));
        assert!(
            ok.starts_with("HTTP/1.1 200 OK\r\n") && ok.ends_with("extrapolate on"),
            "{ok}"
        );
        let refused = post(r#"{"extrapolate":true}"#, Some(Err("no rendered view".into())));
        assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
        for malformed in [r#"{"extrapolate":1}"#, r#"{"extrapolate":true,"seconds":2}"#] {
            let response = post(malformed, None);
            assert!(response.starts_with("HTTP/1.1 400 "), "{response}");
        }
    }

    /// The requested rate reaches the runtime as Hz; malformed JSON and the
    /// runtime's refusal are 400s.
    #[test]
    fn display_refresh_rate_forwards_hz_and_reports_refusal() {
        let post = |body: &str, answer: Option<Result<String, String>>| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let request = format!(
                "POST /display-refresh-rate HTTP/1.1\r\nHost: localhost\r\n\
Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            if let Some(answer) = answer {
                match rx.recv().unwrap() {
                    DebugRequest::DisplayRefreshRate(hz, response) => {
                        assert_eq!(hz, 90.0);
                        response.send(answer).unwrap();
                    }
                    _ => panic!("expected a display refresh rate request"),
                }
            }
            server.join().unwrap();
            client.join().unwrap()
        };

        let ok = post(r#"{"hz":90}"#, Some(Ok("requested 90 Hz".into())));
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "{ok}");
        let refused = post(r#"{"hz":90}"#, Some(Err("no display".into())));
        assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
        let malformed = post(r#"{"rate":90}"#, None);
        assert!(malformed.starts_with("HTTP/1.1 400 "), "{malformed}");
    }

    /// The embedder transport's egress: the runtime's answer is the drained
    /// `ConnCommand` JSON verbatim, and a runtime on the socket transport
    /// REFUSES with 409 rather than answering an empty array — a coordinator
    /// must be able to tell "nothing was sent" from "you asked the wrong
    /// runtime".
    #[test]
    fn net_outbound_returns_the_drained_commands_and_409s_off_transport() {
        let drain = |answer: Result<String, String>| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let client = connect(
                &listener,
                "GET /net/outbound HTTP/1.1\r\nHost: localhost\r\n\r\n".into(),
            );
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            match rx.recv().unwrap() {
                DebugRequest::NetOutbound(response) => response.send(answer).unwrap(),
                _ => panic!("expected a net outbound request"),
            }
            server.join().unwrap();
            client.join().unwrap()
        };

        let commands = r#"[{"Listen":{"key":"127.0.0.1:9101","addr":"127.0.0.1:9101"}}]"#;
        let response = drain(Ok(commands.to_string()));
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.contains("Content-Type: application/json\r\n"));
        assert!(response.ends_with(commands), "{response}");

        let response = drain(Err("on the socket transport".into()));
        assert!(response.starts_with("HTTP/1.1 409 Conflict\r\n"), "{response}");
    }

    /// Ingress parses through the SHARED `DeliveredEvent` type (the same one
    /// the web embedder posts), so a malformed batch is a 400 that never
    /// reaches the runtime loop.
    #[test]
    fn net_deliver_parses_the_shared_event_shape_and_rejects_malformed_batches() {
        use crate::net::DeliveredEvent;
        let deliver = |body: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let request = format!(
                "POST /net/deliver HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let client = connect(&listener, request);
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            let events = match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(DebugRequest::NetDeliver(events, response)) => {
                    response.send(Ok("delivered".into())).unwrap();
                    Some(events)
                }
                Ok(_) => panic!("expected a net deliver request"),
                Err(_) => None,
            };
            server.join().unwrap();
            (events, client.join().unwrap())
        };

        let (events, response) =
            deliver(r#"[{"kind":"message","key":"ws://x/","conn":3,"text":"hi"}]"#);
        assert_eq!(
            events,
            Some(vec![DeliveredEvent::Message {
                key: "ws://x/".into(),
                conn: 3,
                text: "hi".into()
            }])
        );
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");

        // A negative conn would reach the game as u64::MAX; the shared parser
        // rejects it, and so this never reaches the runtime loop.
        let (events, response) = deliver(r#"[{"kind":"connected","key":"k","conn":-1}]"#);
        assert_eq!(events, None);
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{response}");
    }

    #[test]
    fn asset_manifest_accepts_more_than_the_ordinary_command_limit() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let paths: Vec<String> = (0..4_000)
            .map(|index| format!("textures/{index:04}.png"))
            .collect();
        let body = serde_json::to_string(&paths).unwrap();
        assert!(body.len() > MAX_COMMAND_BYTES);
        let request = format!(
            "POST /sync-assets HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let client = connect(&listener, request);
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::SyncAssets(actual, _, response) => {
                assert_eq!(actual, paths);
                response.send(Ok("synced assets".into())).unwrap();
            }
            _ => panic!("expected asset sync request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    #[test]
    fn reload_asset_decodes_binary_and_round_trips_runtime_status() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let body = debug_protocol::encode_project_asset("textures/grid.png", &[0, 1, 255]).unwrap();
        let mut request = format!(
            "POST /reload-asset HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        request.extend_from_slice(&body);
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(&request).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        });
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));

        match rx.recv().unwrap() {
            DebugRequest::ReloadAsset(asset, _, response) => {
                assert_eq!(asset.path, "textures/grid.png");
                assert_eq!(asset.bytes, vec![0, 1, 255]);
                response.send(Ok("reloaded asset".into())).unwrap();
            }
            _ => panic!("expected asset reload request"),
        }

        assert_eq!(server.join().unwrap(), Some(()));
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("reloaded asset"));
    }

    #[test]
    fn staged_progress_excludes_a_split_path_and_the_last_missing_byte() {
        let path = "a".repeat(128);
        let bytes = debug_protocol::encode_project_asset(&path, &[7; 5]).unwrap();
        for (end, expected) in [(2, 0), (80, 0), (bytes.len() - 1, 4), (bytes.len(), 5)] {
            let part = Upload { id: 1, total: bytes.len(), bytes: bytes[..end].to_vec() };
            assert_eq!(part.payload_bytes(), expected);
        }
    }

    /// An envelope sent in parts reaches the runtime once, whole, when its
    /// last part lands; a part out of order is refused and drops nothing
    /// already held.
    #[test]
    fn reload_asset_parts_arrive_as_one_upload() {
        let body = debug_protocol::encode_project_asset("models/big.glb", &[7; 10]).unwrap();
        let total = body.len();
        let send = |query: String, part: &[u8]| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let mut request = format!(
                "POST /reload-asset?{query} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
                part.len()
            )
            .into_bytes();
            request.extend_from_slice(part);
            let address = listener.local_addr().unwrap();
            let client = std::thread::spawn(move || {
                let mut stream = TcpStream::connect(address).unwrap();
                stream.write_all(&request).unwrap();
                stream.shutdown(Shutdown::Write).unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                response
            });
            let (tx, rx) = mpsc::channel();
            let server = std::thread::spawn(move || handle(listener.accept().unwrap().0, &tx));
            (client, server, rx)
        };
        let part = |offset: usize, len: usize| {
            let (client, server, rx) = send(
                format!("upload=9&offset={offset}&total={total}"),
                &body[offset..offset + len],
            );
            server.join().unwrap();
            (client.join().unwrap(), rx)
        };

        let (response, rx) = part(0, 8);
        assert!(response.ends_with("part received"), "{response}");
        assert!(rx.try_recv().is_err(), "nothing reaches the runtime yet");
        let (response, _) = part(12, 4);
        assert!(response.starts_with("HTTP/1.1 409"), "{response}");
        let (response, _) = part(8, 8);
        assert!(response.ends_with("part received"), "{response}");

        let rest = total - 16;
        let (client, server, rx) = send(
            format!("upload=9&offset=16&total={total}"),
            &body[16..16 + rest],
        );
        match rx.recv().unwrap() {
            DebugRequest::ReloadAsset(asset, _, response) => {
                assert_eq!(asset.path, "models/big.glb");
                assert_eq!(asset.bytes, vec![7; 10]);
                response.send(Ok("reloaded asset".into())).unwrap();
            }
            _ => panic!("expected asset reload request"),
        }
        server.join().unwrap();
        assert!(client.join().unwrap().ends_with("reloaded asset"));

        // Over its total: refused.
        let (client, server, _rx) = send("upload=10&offset=0&total=2".into(), &body[..4]);
        server.join().unwrap();
        assert!(client.join().unwrap().starts_with("HTTP/1.1 413"));
    }

    /// A fake render loop for `/stream`: hands out `tap` (or refuses, like
    /// `--headless`), publishes a frame whenever one is requested, and answers
    /// `GET /frames`. Ends when the transport drops its sender or `stop` is
    /// set, dropping (closing) the tap.
    fn fake_stream_runtime(
        rx: mpsc::Receiver<DebugRequest>,
        tap: Option<frame_stream::FrameTapOwner>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let mut rendered = 0;
            loop {
                match rx.recv_timeout(Duration::from_millis(2)) {
                    Ok(DebugRequest::Stream(params, response)) => {
                        let _ = response.send(
                            tap.as_ref()
                                .map(|tap| tap.join(&params))
                                .ok_or_else(|| {
                                    "streaming is unavailable in --headless mode".into()
                                }),
                        );
                    }
                    Ok(DebugRequest::Frames(last, response)) => {
                        let _ = response
                            .send(crate::frame_telemetry::FrameTelemetry::new(60.0).frames(last));
                    }
                    Ok(_) => panic!("unexpected request"),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                rendered += 1;
                if let Some(tap) = tap.as_ref().filter(|tap| tap.take_request()) {
                    tap.publish(frame_stream::StreamFrame {
                        width: 4,
                        height: 2,
                        rgba: vec![128; 4 * 2 * 4],
                        rendered_frame: rendered,
                        captured_ms: frame_stream::unix_ms(),
                    });
                }
            }
        })
    }

    fn get(address: std::net::SocketAddr, path: &str) -> TcpStream {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        stream
    }

    /// Read through the end of the response head (or a part's headers).
    fn read_head(reader: &mut impl BufRead) -> String {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(
                reader.read_line(&mut head).unwrap() > 0,
                "closed mid-head: {head}"
            );
        }
        head
    }

    /// One stream part's raw bytes.
    fn read_part(reader: &mut impl BufRead) -> Vec<u8> {
        let head = read_head(reader);
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .unwrap()
            .parse()
            .unwrap();
        let mut rest = vec![0; length + 2];
        reader.read_exact(&mut rest).unwrap();
        [head.into_bytes(), rest].concat()
    }

    /// Both framings carry the same part bytes; only the response's
    /// `Content-Type` differs. A stream left open does not hold up other
    /// requests, and closing it frees its thread and its hold on the tap.
    #[test]
    fn stream_frames_parts_identically_in_both_framings_without_blocking_requests() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let owner = frame_stream::FrameTapOwner::default();
        let tap = owner.join(&Default::default());
        let stop = Default::default();
        let _runtime = fake_stream_runtime(spawn_listener(listener).unwrap(), Some(owner), stop);

        let mut multipart = BufReader::new(get(address, "/stream?w=2"));
        let head = read_head(&mut multipart);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(
            head.contains("Content-Type: multipart/x-mixed-replace; boundary=functor-frame\r\n")
        );
        let part = read_part(&mut multipart);
        let text = String::from_utf8_lossy(&part);
        assert!(
            text.starts_with("--functor-frame\r\nContent-Type: image/jpeg\r\n"),
            "{text}"
        );
        assert!(text.contains("X-Rendered-Frame: ") && text.contains("X-Capture-Ms: "));

        // The stream stays open while another request is answered.
        let mut frames = String::new();
        get(address, "/frames?last=1")
            .read_to_string(&mut frames)
            .unwrap();
        assert!(frames.starts_with("HTTP/1.1 200 OK\r\n"), "{frames}");

        let mut octet = BufReader::new(get(address, "/stream?w=2&octet=1"));
        let head = read_head(&mut octet);
        assert!(
            head.contains("Content-Type: application/octet-stream\r\n"),
            "{head}"
        );
        let without_frame_number = |part: &[u8]| {
            String::from_utf8_lossy(part)
                .lines()
                .filter(|line| !line.starts_with("X-Rendered-Frame:") && !line.starts_with("X-Capture-Ms:"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(
            without_frame_number(&read_part(&mut octet)),
            without_frame_number(&part)
        );

        drop((multipart, octet));
        let deadline = Instant::now() + Duration::from_secs(5);
        while tap.streams() > 1 {
            assert!(
                Instant::now() < deadline,
                "closed streams still hold the tap"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Two open streams each hold the tap; when the render loop ends, both
    /// end, rather than each keeping the other's count above one.
    #[test]
    fn every_stream_ends_when_the_render_loop_does() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let owner = frame_stream::FrameTapOwner::default();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let runtime =
            fake_stream_runtime(spawn_listener(listener).unwrap(), Some(owner), stop.clone());
        let mut streams: Vec<_> = (0..2)
            .map(|_| {
                let mut stream = BufReader::new(get(address, "/stream"));
                assert!(read_head(&mut stream).starts_with("HTTP/1.1 200 OK\r\n"));
                read_part(&mut stream);
                stream
            })
            .collect();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        runtime.join().unwrap();
        for stream in &mut streams {
            // Parts already sent, then the end (not the 5 s read timeout).
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).expect("the stream ended");
        }
    }

    /// A paused session's last frame, read ahead behind a slow write, is old
    /// by the time it is sent, and no newer one comes.
    #[test]
    fn stream_sends_a_stale_frame_when_it_is_the_last() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let rx = spawn_listener(listener).unwrap();
        let runtime = std::thread::spawn(move || {
            let Ok(DebugRequest::Stream(params, response)) = rx.recv() else {
                panic!("not a stream request");
            };
            let tap = frame_stream::FrameTapOwner::default();
            response.send(Ok(tap.join(&params))).unwrap();
            tap.publish(frame_stream::StreamFrame {
                width: 4,
                height: 2,
                rgba: vec![128; 4 * 2 * 4],
                rendered_frame: 1,
                captured_ms: frame_stream::unix_ms() - 10.0 * STREAM_STALE_MS,
            });
            // Until the client left.
            while !tap.unshared() {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let mut stream = BufReader::new(get(address, "/stream"));
        read_head(&mut stream);
        read_part(&mut stream);
        drop(stream);
        runtime.join().unwrap();
    }

    #[test]
    fn stream_refuses_a_bad_query_and_a_runtime_without_frames() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let _runtime =
            fake_stream_runtime(spawn_listener(listener).unwrap(), None, Default::default());
        let mut response = String::new();
        get(address, "/stream?w=0")
            .read_to_string(&mut response)
            .unwrap();
        assert!(
            response.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{response}"
        );
        let mut response = String::new();
        get(address, "/stream")
            .read_to_string(&mut response)
            .unwrap();
        assert!(
            response.starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
            "{response}"
        );
        assert!(response.ends_with("streaming is unavailable in --headless mode"));
    }

    #[test]
    fn loopback_origin_answers_browser_private_network_preflight() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let request = "OPTIONS /reload-project HTTP/1.1\r\n\
                       Host: localhost\r\n\
                       Origin: http://localhost:3000\r\n\
                       Access-Control-Request-Method: POST\r\n\
                       Access-Control-Request-Private-Network: true\r\n\r\n";
        let client = connect(&listener, request.into());
        let (tx, _rx) = mpsc::channel();
        handle(listener.accept().unwrap().0, &tx).unwrap();

        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 204 No Content\r\n"));
        assert!(response.contains("Access-Control-Allow-Origin: http://localhost:3000\r\n"));
        assert!(response.contains("Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n"));
        assert!(response.contains("Access-Control-Allow-Headers: Content-Type\r\n"));
        assert!(response.contains("Access-Control-Allow-Private-Network: true\r\n"));
        assert!(response.contains("Vary: Origin\r\n"));
        assert!(response.ends_with("\r\n\r\n"));
    }

    #[test]
    fn non_loopback_browser_origin_is_rejected_before_routing() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let request = "GET / HTTP/1.1\r\n\
                       Host: localhost\r\n\
                       Origin: https://evil.example\r\n\r\n";
        let client = connect(&listener, request.into());
        let (tx, _rx) = mpsc::channel();
        handle(listener.accept().unwrap().0, &tx).unwrap();

        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(!response.contains("Access-Control-Allow-Origin"));
        assert!(!response.contains("Access-Control-Allow-Private-Network"));
        assert!(response.ends_with("origin is not allowed"));
    }

    #[test]
    fn origin_parser_accepts_only_exact_loopback_hosts_and_numeric_ports() {
        for origin in [
            "http://localhost",
            "https://LOCALHOST:443",
            "http://127.0.0.1:8123",
            "https://[::1]",
            "http://[::1]:3000",
        ] {
            assert!(is_loopback_origin(origin), "should allow {origin}");
        }
        for origin in [
            "https://evil.example",
            "https://localhost.evil.example",
            "https://127.0.0.1.evil.example",
            "https://user@localhost",
            "https://localhost:not-a-port",
            "https://localhost:65536",
            "https://localhost/path",
            "file://localhost",
            "null",
        ] {
            assert!(!is_loopback_origin(origin), "should reject {origin}");
        }
    }
}
