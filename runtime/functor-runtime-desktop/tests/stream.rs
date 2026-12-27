//! `GET /stream` against a real session: a hidden window streams JPEG parts
//! at the requested size while `/state` and `/input` stay answerable, and
//! `--headless` refuses with a 503.
//!
//! Drives the `functor` CLI next to this test binary (`cargo build --bin
//! functor` first; skipped without it). The hidden-window test needs a GL
//! display, so it is ignored by default:
//!
//! ```sh
//! cargo test -p functor-runtime-desktop --test stream -- --include-ignored
//! ```

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::functor_bin_or_skip;

/// A game session on an OS-assigned debug port, killed on drop.
struct Session {
    child: Child,
    port: u16,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn launch(mode: &str) -> Option<Session> {
    let functor = functor_bin_or_skip()?;
    let primitives = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/primitives");
    let mut child = Command::new(functor)
        .args(["-d", primitives, "run", "native", mode, "--debug-port", "0"])
        .args(if mode == "--hidden" {
            &["--capture-size", "320x180"][..]
        } else {
            &[]
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn functor");
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in stderr.lines().map_while(Result::ok) {
            if let Some(address) = line.split("listening on http://").nth(1) {
                let _ = tx.send(
                    address
                        .rsplit(':')
                        .next()
                        .unwrap()
                        .trim()
                        .parse::<u16>()
                        .unwrap(),
                );
            }
        }
    });
    let port = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("debug server port");
    Some(Session { child, port })
}

fn request(port: u16, method: &str, path: &str, body: &str) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    stream
}

fn whole(port: u16, method: &str, path: &str, body: &str) -> String {
    let mut response = String::new();
    request(port, method, path, body)
        .read_to_string(&mut response)
        .unwrap();
    response
}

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

fn header<'a>(head: &'a str, name: &str) -> &'a str {
    head.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
        .unwrap_or_else(|| panic!("no {name} in {head}"))
}

/// The next part of a stream: its head and picture.
fn read_part(stream: &mut impl BufRead) -> (String, image::RgbImage) {
    let head = read_head(stream);
    let mut jpeg = vec![0; header(&head, "Content-Length").parse().unwrap()];
    stream.read_exact(&mut jpeg).unwrap();
    let mut crlf = [0; 2];
    stream.read_exact(&mut crlf).unwrap();
    assert_eq!(&crlf, b"\r\n");
    let image = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    (head, image.to_rgb8())
}

#[test]
fn headless_refuses_the_stream() {
    let Some(session) = launch("--headless") else {
        return;
    };
    let response = whole(session.port, "GET", "/stream", "");
    assert!(
        response.starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
        "{response}"
    );
    assert!(
        response.ends_with("streaming is unavailable in --headless mode"),
        "{response}"
    );
}

#[test]
#[ignore = "needs a GL display"]
fn hidden_session_streams_parts_while_other_routes_answer() {
    let Some(session) = launch("--hidden") else {
        return;
    };
    let mut stream = BufReader::new(request(session.port, "GET", "/stream?w=160", ""));
    let head = read_head(&mut stream);
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains("Content-Type: multipart/x-mixed-replace; boundary=functor-frame\r\n"));

    let mut first_frame = None;
    let mut last_frame = None;
    for _ in 0..5 {
        let (part, image) = read_part(&mut stream);
        assert!(part.starts_with("--functor-frame\r\n"), "{part}");
        assert_eq!(header(&part, "Content-Type"), "image/jpeg");
        let rendered: u64 = header(&part, "X-Rendered-Frame").parse().unwrap();
        // A part no newer frame follows soon is sent again.
        assert!(
            last_frame <= Some(rendered),
            "parts never go back: {rendered} after {last_frame:?}"
        );
        first_frame = first_frame.or(Some(rendered));
        last_frame = Some(rendered);
        let captured: f64 = header(&part, "X-Capture-Ms").parse().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        assert!(
            (now.as_secs_f64() * 1000.0 - captured).abs() < 10_000.0,
            "capture time is unix ms"
        );
        assert_eq!(
            (image.width(), image.height()),
            (160, 90),
            "fitted to w=160, aspect kept"
        );
    }

    assert!(first_frame < last_frame, "parts advance while playing");

    // With the stream open, other requests are answered promptly.
    let started = Instant::now();
    let state = whole(session.port, "GET", "/state", "");
    assert!(state.starts_with("HTTP/1.1 200 OK\r\n"), "{state}");
    let input = whole(
        session.port,
        "POST",
        "/input",
        r#"{"type":"key","key":"w","down":true}"#,
    );
    assert!(input.starts_with("HTTP/1.1 200 OK\r\n"), "{input}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let state: serde_json::Value =
        serde_json::from_str(state.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(state["rendered_frames"].as_u64() >= last_frame);
}

/// `POST /surface` gives an open stream its new shape, paused or not.
#[test]
#[ignore = "needs a GL display"]
fn a_resized_hidden_session_streams_its_new_shape() {
    let Some(session) = launch("--hidden") else {
        return;
    };
    let post = |path: &str, body: &str| whole(session.port, "POST", path, body);
    let paused = post("/time", r#"{"type":"set","tts":1.0}"#);
    assert!(paused.starts_with("HTTP/1.1 200 OK\r\n"), "{paused}");
    let mut stream = BufReader::new(request(session.port, "GET", "/stream", ""));
    read_head(&mut stream);
    let mut size = || read_part(&mut stream).1.dimensions();
    assert_eq!(size(), (320, 180));

    let resized = post("/surface", r#"{"width":400,"height":300}"#);
    assert!(resized.ends_with("400x300"), "{resized}");
    // A frame drawn before the resize may still be on its way.
    assert!((0..5).any(|_| size() == (400, 300)));
    let state = whole(session.port, "GET", "/state?model=0", "");
    let state: serde_json::Value =
        serde_json::from_str(state.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let mouse = &state["input"]["mouse"];
    assert_eq!(
        (&mouse["surface_width"], &mouse["surface_height"]),
        (&400.into(), &300.into())
    );

    let refused = post("/surface", r#"{"width":400,"height":30}"#);
    assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
}

/// `POST /visitor` is in the stream, moving though the game is paused, and in
/// neither `/capture` nor `/pick`; after it leaves, the stream is as before.
#[test]
#[ignore = "needs a GL display"]
fn a_visitor_is_streamed_but_never_captured_or_picked() {
    let Some(session) = launch("--hidden") else {
        return;
    };
    let post = |path: &str, body: &str| whole(session.port, "POST", path, body);
    let ok = |answer: String| {
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        answer.split("\r\n\r\n").nth(1).unwrap().to_string()
    };
    let capture = || {
        let mut answer = vec![];
        request(session.port, "POST", "/capture", "").read_to_end(&mut answer).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 200 OK\r\n"));
        let body = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        image::load_from_memory_with_format(&answer[body..], image::ImageFormat::Png).unwrap().to_rgb8()
    };
    ok(post("/time", r#"{"type":"set","tts":1.0}"#));
    // Slower than a debug build compares pictures: a client that falls 10 s
    // behind is dropped.
    let mut stream = BufReader::new(request(session.port, "GET", "/stream?fps=4", ""));
    read_head(&mut stream);
    let mut picture = || read_part(&mut stream).1;
    // How many pixels two pictures clearly differ in.
    let differ = |a: &image::RgbImage, b: &image::RgbImage| {
        a.pixels().zip(b.pixels()).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 40)).count()
    };
    let (alone, captured) = (picture(), capture());
    let spot = r#"{"x":0.5,"y":0.8}"#;
    let picked = ok(post("/pick", spot));
    let hit = serde_json::from_str::<serde_json::Value>(&picked).unwrap()["hit"].clone();
    let stand = serde_json::json!({
        "type": "stand", "position": hit["position"], "normal": hit["normal"], "mood": "focused",
        "diff": "-let a = 1\n+let a = 2",
    });
    ok(post("/visitor", &stand.to_string()));
    // Its thread loads it first: slow in a debug build.
    let started = Instant::now();
    while differ(&alone, &picture()) <= 200 {
        assert!(started.elapsed() < Duration::from_secs(120), "no visitor came");
    }
    // 10 s: it has arrived.
    let there = (0..40).map(|_| picture()).last().unwrap();
    assert!((0..60).any(|_| differ(&there, &picture()) > 20), "it stands still");
    assert_eq!(ok(post("/pick", spot)), picked);
    // Through its middle too: the same as once it left, below.
    let mut on: Vec<_> = alone.enumerate_pixels().filter(|(x, y, p)| (0..3).any(|i| p[i].abs_diff(there.get_pixel(*x, *y)[i]) > 40)).map(|(x, y, _)| (y, x)).collect();
    on.sort();
    let (y, x) = on[on.len() / 2];
    let middle = serde_json::json!({"x": x as f32 / alone.width() as f32, "y": y as f32 / alone.height() as f32}).to_string();
    let through = ok(post("/pick", &middle));
    assert!(capture() == captured, "the capture has the visitor");

    ok(post("/visitor", r#"{"type":"leave"}"#));
    let started = Instant::now();
    while differ(&alone, &picture()) > 0 {
        assert!(started.elapsed() < Duration::from_secs(60), "it never left");
    }
    assert_eq!(ok(post("/pick", &middle)), through);
    let refused = post("/visitor", r#"{"type":"stand","position":[0,0,0],"normal":[0,0,0],"mood":"stuck"}"#);
    assert!(refused.starts_with("HTTP/1.1 400 "), "{refused}");
}

/// A smaller frame is scaled on the GPU: the same picture, the right way up
/// and in the same colours.
#[test]
#[ignore = "needs a GL display"]
fn a_scaled_stream_shows_the_same_picture() {
    let Some(session) = launch("--hidden") else {
        return;
    };
    let paused = whole(session.port, "POST", "/time", r#"{"type":"set","tts":1.0}"#);
    assert!(paused.starts_with("HTTP/1.1 200 OK\r\n"), "{paused}");
    let frame = |query: &str| {
        let mut stream = BufReader::new(request(session.port, "GET", query, ""));
        read_head(&mut stream);
        read_part(&mut stream).1
    };
    // The mean colour of each cell of a 4x4 grid.
    let grid = |image: &image::RgbImage| {
        let (w, h) = image.dimensions();
        let mut cells = [[0.0; 4]; 16];
        for (x, y, pixel) in image.enumerate_pixels() {
            let cell = &mut cells[(y * 4 / h * 4 + x * 4 / w) as usize];
            for (sum, value) in cell.iter_mut().zip(pixel.0) {
                *sum += f64::from(value);
            }
            cell[3] += 1.0;
        }
        cells.map(|[r, g, b, n]| [r / n, g / n, b / n])
    };
    // One the GPU only halves, then entirely its work. The whole picture last:
    // a stream just closed may still count toward the size read back.
    let small = [64, 160, 240].map(|width| frame(&format!("/stream?w={width}")));
    let full = grid(&frame("/stream"));
    assert!(
        full.iter().any(|cell| cell != &full[0]),
        "a blank picture proves nothing"
    );
    for (width, small) in [64, 160, 240].into_iter().zip(&small) {
        assert_eq!(small.width(), width);
        for (at, (a, b)) in full.iter().zip(grid(small)).enumerate() {
            for (a, b) in a.iter().zip(b) {
                assert!(
                    (a - b).abs() < 6.0,
                    "w={width}, cell {at}: {a:.1} became {b:.1}"
                );
            }
        }
    }
}
