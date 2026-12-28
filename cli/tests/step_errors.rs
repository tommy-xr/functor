//! `GET /state.errors` and `reload.last.first_step_ok` end to end through the
//! real binary, headless: a push whose `tick` reads a field as another type
//! than the kept model's fails every step, and `/state` says so; a fix clears
//! it, and a file edit's reload or a load is no push's. `POST /reset` recovers
//! such a game from its new `init`. A field the kept model lacks is filled. `/state.pointing_at` carries the game's `pointingAt`
//! answer, and a failing hook is a step error that fails no step.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const GAME: &str = r#"
let init = { spin: 0.0 }
let tick = (model, dt: float, tts: float) => { spin: model.spin + dt }
let draw = (model, tts: float) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 3.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

/// The runtime, killed (and its project removed) on drop.
struct Session(Child, std::path::PathBuf);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// Start the game headless in its own `name`d project; its debug port.
fn launch(name: &str) -> (Session, u16) {
    let dir = std::env::temp_dir().join(format!("functor-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("functor.json"),
        r#"{"language":"functor-lang","entry":"game.fun"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("game.fun"), GAME).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_functor"))
        .arg("-d")
        .arg(&dir)
        .args(["run", "native", "--headless", "--debug-port", "0"])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut session = Session(child, dir);
    // Keep draining stderr after the port, or the next log line hits a closed pipe.
    let mut lines = BufReader::new(session.0.stderr.take().unwrap()).lines();
    let port = lines
        .by_ref()
        .map_while(Result::ok)
        .find_map(|line| {
            let rest = line.split("listening on http://127.0.0.1:").nth(1)?.to_string();
            rest.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()
        })
        .expect("debug server port on stderr");
    std::thread::spawn(move || lines.for_each(drop));
    (session, port)
}

fn http(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\n\
Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(head.contains(" 200 "), "{method} {path}: {response}");
    body.to_string()
}

fn state(port: u16) -> serde_json::Value {
    serde_json::from_str(&http(port, "GET", "/state?model=0", "")).unwrap()
}

/// `/state` with the model.
fn full_state(port: u16) -> serde_json::Value {
    serde_json::from_str(&http(port, "GET", "/state", "")).unwrap()
}

/// Run `n` paused steps and wait for them.
fn step(port: u16, n: u32) {
    http(
        port,
        "POST",
        "/time",
        &format!(r#"{{"type":"advance","dts":0.016,"frames":{n}}}"#),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while state(port)["pending_steps"].as_u64() != Some(0) {
        assert!(Instant::now() < deadline, "{n} steps never ran");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn push(port: u16, source: &str) -> String {
    let body = serde_json::json!([["game.fun", source]]).to_string();
    http(port, "POST", "/reload-project", &body)
}

/// `GAME` with `spin` a record, which the kept model's isn't.
fn reshaped() -> String {
    GAME.replace("{ spin: 0.0 }", "{ spin: { turns: 2.0 } }")
        .replace("{ spin: model.spin + dt }", "{ spin: { turns: model.spin.turns + dt } }")
}

/// A pushed or saved edit that adds a field and its reader plays on from the
/// kept model; `reload.last` names the field for a push.
#[test]
fn a_reload_fills_the_fields_the_kept_model_lacks() {
    let (session, port) = launch("filled");
    http(port, "POST", "/time", r#"{"type":"set","tts":0}"#);
    step(port, 3);
    let spin = full_state(port)["model"]["spin"].as_f64().unwrap();
    assert!(spin > 0.0);

    let grown = GAME
        .replace("{ spin: 0.0 }", "{ spin: 0.0, scroll: 2.0 }")
        .replace("{ spin: model.spin + dt }", "{ spin: model.spin, scroll: model.scroll + 1.0 }");
    let status = push(port, &grown);
    assert!(status.contains("filled `scroll` from the new `init`"), "{status}");
    step(port, 1);
    let s = full_state(port);
    assert_eq!(s["model"], serde_json::json!({ "spin": spin, "scroll": 3.0 }));
    assert_eq!(s["errors"]["count"], 0, "{}", s["errors"]);
    assert_eq!(s["reload"]["last"]["first_step_ok"], true, "{}", s["reload"]);
    assert_eq!(s["reload"]["last"]["filled_fields"], serde_json::json!(["scroll"]));

    // The next push fills nothing; nor does a save's field name a push's.
    push(port, &format!("{grown}// edited\n"));
    assert!(state(port)["reload"]["last"].get("filled_fields").is_none());
    let saved = grown
        .replace("scroll: 2.0 }", "scroll: 2.0, zoom: 4.0 }")
        .replace("scroll + 1.0 }", "scroll, zoom: model.zoom }");
    std::fs::write(session.1.join("game.fun"), saved).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while full_state(port)["model"].get("zoom").is_none() {
        assert!(Instant::now() < deadline, "the file edit never reloaded");
        step(port, 1);
    }
    let s = full_state(port);
    assert_eq!((&s["model"]["zoom"], &s["errors"]["count"]), (&4.0.into(), &0.into()), "{s}");
    assert!(s["reload"]["last"].get("filled_fields").is_none(), "{}", s["reload"]);
}

#[test]
fn state_reports_a_failing_tick_and_the_reload_that_caused_it() {
    let (session, port) = launch("step-errors");
    http(port, "POST", "/time", r#"{"type":"set","tts":0}"#);
    step(port, 2);
    let s = state(port);
    assert_eq!(s["errors"], serde_json::json!({ "count": 0, "failing": false, "last": [] }));

    push(port, &reshaped());
    step(port, 1);
    let s = state(port);
    assert_eq!(s["reload"]["last"]["first_step_ok"], false, "one step settles it: {}", s["reload"]);
    step(port, 2);
    let s = state(port);
    let errors = &s["errors"];
    assert_eq!(errors["failing"], true, "{errors}");
    assert_eq!(errors["count"], 3, "{errors}");
    let tick = &errors["last"][0];
    assert_eq!(tick["entry"], "tick", "{tick}");
    assert!(tick["at"].as_str().unwrap().contains("game.fun:3:"), "{tick}");
    assert!(tick["message"].as_str().unwrap().contains("turns"), "{tick}");
    assert_eq!(tick["frame"], s["frame"], "raised by the latest step");
    assert_eq!(s["reload"]["last"]["ok"], true, "the code swapped in");
    assert_eq!(s["reload"]["last"]["first_step_ok"], false, "{}", s["reload"]);

    let fixed = GAME.replace("spin + dt", "spin + dt + dt");
    push(port, &fixed);
    step(port, 1);
    let s = state(port);
    assert_eq!(s["errors"], serde_json::json!({ "count": 0, "failing": false, "last": [] }));
    assert_eq!(s["reload"]["last"]["first_step_ok"], true, "{}", s["reload"]);

    // A file-watch reload replaces the pushed program: no push describes it.
    let revision = s["clock"]["program_revision"].clone();
    std::fs::write(session.1.join("game.fun"), GAME.replace("spin + dt", "spin + 2.0 * dt")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while state(port)["clock"]["program_revision"] == revision {
        assert!(Instant::now() < deadline, "the file edit never reloaded");
        step(port, 1);
    }
    step(port, 2);
    let s = state(port);
    assert_eq!(s["errors"]["failing"], false, "{}", s["errors"]);
    assert_eq!(s["reload"]["last"]["ok"], true, "{}", s["reload"]);
    assert!(s["reload"]["last"].get("first_step_ok").is_none(), "{}", s["reload"]);

    // So does a load.
    push(port, &fixed);
    step(port, 1);
    assert_eq!(state(port)["reload"]["last"]["first_step_ok"], true);
    let body = serde_json::json!([["game.fun", GAME]]).to_string();
    http(port, "POST", "/load-project", &body);
    step(port, 1);
    let s = state(port);
    assert!(s["reload"]["last"].get("first_step_ok").is_none(), "{}", s["reload"]);
}

#[test]
fn reset_recovers_a_model_a_reload_outgrew() {
    let (_session, port) = launch("reset");
    http(port, "POST", "/time", r#"{"type":"set","tts":0}"#);
    step(port, 3);

    let grown = reshaped();
    push(port, &grown);
    step(port, 2);
    let before = state(port);
    assert_eq!(before["errors"]["failing"], true, "{}", before["errors"]);
    let frame = before["frame"].as_u64().unwrap();
    assert!(frame >= 5, "{before}");

    // A body is read and ignored.
    let status = http(port, "POST", "/reset", "{}");
    assert!(status.contains("model initialized"), "{status}");
    let s = full_state(port);
    assert_eq!(s["errors"], serde_json::json!({ "count": 0, "failing": false, "last": [] }));
    assert_eq!(s["model"], serde_json::json!({ "spin": { "turns": 2.0 } }), "the new init");
    assert_eq!(s["tts"], 0.0);
    assert!(s["frame"].as_u64().unwrap() < frame, "{}", s["frame"]);
    assert_ne!(s["clock"]["generation"], before["clock"]["generation"], "a new history");
    assert_eq!(s["clock"]["paused"], true, "the pause holds: {}", s["clock"]);

    // The code is kept, and it runs clean now.
    let project: serde_json::Value = serde_json::from_str(&http(port, "GET", "/project", "")).unwrap();
    assert_eq!(project[0][1], grown.as_str());
    step(port, 1);
    let s = full_state(port);
    assert_eq!(s["errors"]["failing"], false, "{}", s["errors"]);
    assert!(s["model"]["spin"]["turns"].as_f64() > Some(2.0), "{}", s["model"]);
}

#[test]
fn state_reports_what_the_game_points_at() {
    let (_session, port) = launch("pointing-at");
    http(port, "POST", "/time", r#"{"type":"set","tts":0}"#);
    step(port, 1);
    assert!(full_state(port).get("pointing_at").is_none(), "no hook");

    let pointing = format!(
        "{GAME}let pointingAt = (model) => if model.spin > 0.0 then Option.Some(\"panel:tasks\") \
else Option.None\n"
    );
    push(port, &pointing);
    step(port, 1);
    assert_eq!(full_state(port)["pointing_at"], "panel:tasks");
    assert!(state(port).get("pointing_at").is_none(), "?model=0 skips it");

    // The model has no `name`: the hook fails, and says so.
    let failing = format!("{GAME}let pointingAt = (model) => Option.Some(model.name)\n");
    push(port, &failing);
    step(port, 1);
    let s = full_state(port);
    assert!(s.get("pointing_at").is_none(), "{s}");
    assert_eq!(s["errors"]["failing"], false, "reading fails no step: {}", s["errors"]);
    let error = &s["errors"]["last"][0];
    assert_eq!(error["entry"], "pointingAt", "{}", s["errors"]);
    assert!(error["message"].as_str().unwrap().contains("name"), "{error}");
}

/// `--capture-frame` of a failing game writes the picture and exits 1, naming
/// the error; a healthy game's exits 0.
#[test]
#[ignore = "needs a GL display"]
fn capturing_a_failing_game_fails() {
    let dir = std::env::temp_dir().join(format!("functor-capture-failing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("functor.json"), r#"{"language":"functor-lang","entry":"game.fun"}"#).unwrap();
    let capture = |game: &str| {
        std::fs::write(dir.join("game.fun"), game).unwrap();
        let png = dir.join("shot.png");
        let _ = std::fs::remove_file(&png);
        let output = Command::new(env!("CARGO_BIN_EXE_functor"))
            .arg("-d")
            .arg(&dir)
            .args(["run", "native", "--fixed-time", "1", "--capture-size", "320x180", "--capture-frame"])
            .arg(&png)
            .output()
            .unwrap();
        (output.status.code(), String::from_utf8_lossy(&output.stderr).into_owned(), png.exists())
    };
    let healthy = capture(GAME);
    // A memo's deps are plain data, which a `Vec3` isn't.
    let failing = capture(&GAME.replace(
        "Scene.cube())",
        r#"Scene.memo("cube", Vec3.make(0.0, 0.0, 0.0), (at) => Scene.cube()))"#,
    ));
    let no_frame = capture(&format!("{}let draw = (model, tts: float) => 42.0\n", GAME.split("let draw").next().unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((healthy.0, healthy.2), (Some(0), true), "{}", healthy.1);
    assert_eq!((failing.0, failing.2), (Some(1), true), "{}", failing.1);
    assert!(failing.1.contains("the game was failing when captured: draw at "), "{}", failing.1);
    assert_eq!(no_frame.0, Some(1), "{}", no_frame.1);
    assert!(no_frame.1.contains("draw: must return Frame.create"), "{}", no_frame.1);
}
