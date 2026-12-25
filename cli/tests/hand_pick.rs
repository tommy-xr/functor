//! `POST /pick {"hand":…}` end to end through the real binary, headless: aim an
//! injected or emulated controller and get the line that drew what it is on. And
//! `{"x","y","source"}` in a hidden window, which needs a GL display:
//!
//! ```sh
//! cargo test -p functor-cli --test hand_pick -- --ignored
//! ```

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

// The controllers look down +Z from the origin, so their right is -X. A cube is
// ahead of each emulated hand, a sphere above, a billboard below.
const GAME: &str = r#"
let init = 0.0
let tick = (model, dt: float, tts: float) => model
let at = (x, y, shape) => shape |> Scene.translate(Vec3.make(x, y, 5.0))
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0), Vec3.make(0.0, 0.0, 1.0)),
    Scene.group([
      Scene.cube() |> at(0.6, 0.0),
      Scene.cube() |> at(-0.6, 0.0),
      Scene.sphere() |> at(0.0, 3.0),
      Scene.billboard() |> at(0.0, -3.0)]))
"#;

/// The runtime, killed (and its project removed) on drop.
struct Session(Child, std::path::PathBuf, u16);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

impl Session {
    /// Start `game` with `flags`, in its own `name`d project.
    fn launch(name: &str, game: &str, flags: &[&str]) -> Session {
        let dir = std::env::temp_dir().join(format!("functor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("functor.json"),
            r#"{"language":"functor-lang","entry":"game.fun"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("game.fun"), game).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_functor"))
            .arg("-d")
            .arg(&dir)
            .args(["run", "native", "--debug-port", "0"])
            .args(flags)
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut session = Session(child, dir, 0);
        // Keep draining stderr after the port, or the next log line hits a closed pipe.
        let mut lines = BufReader::new(session.0.stderr.take().unwrap()).lines();
        session.2 = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| {
                let rest = line.split("listening on http://127.0.0.1:").nth(1)?.to_string();
                rest.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()
            })
            .expect("debug server port on stderr");
        std::thread::spawn(move || lines.for_each(drop));
        session
    }

    /// `POST path`: the 200 body, or a 400's.
    fn post(&self, path: &str, body: Value) -> Result<String, String> {
        let body = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.2)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\n\
Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        if head.contains(" 200 ") {
            return Ok(body.to_string());
        }
        assert!(head.contains(" 400 "), "{path}: {response}");
        Err(body.to_string())
    }

    /// Aim an injected right controller from `(x, y)`, with the head turned `head`.
    fn aim(&self, x: f32, y: f32, head: [f32; 4]) {
        let right = json!({ "aim": { "position": [x, y, 0.0] } });
        let xr = json!({ "type": "xr", "head": { "orientation": head }, "right": right });
        self.post("/input", xr).unwrap();
    }

    /// The `draw` line `hand` points at; `None` for nothing.
    fn line(&self, hand: &str) -> Result<Option<u64>, String> {
        let pick = self.post("/pick", json!({ "hand": hand }))?;
        let pick: Value = serde_json::from_str(&pick).unwrap();
        let hit = &pick["source"]["hit"];
        assert_eq!(pick["hit"].is_null(), hit.is_null(), "{pick:#}");
        Ok((!hit.is_null()).then(|| hit["source"]["line"].as_u64().unwrap()))
    }
}

const AHEAD: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const LEFT_CUBE: u64 = 9;
const RIGHT_CUBE: u64 = 10;
const SPHERE: u64 = 11;
const BILLBOARD: u64 = 12;

#[test]
fn an_injected_controller_picks_the_line_it_points_at() {
    let game = Session::launch("hand-pick", GAME, &["--headless"]);
    let refused = game.line("right").unwrap_err();
    assert!(refused.contains("--emulate-xr") && refused.contains("/input"), "{refused}");

    // A billboard faces the view, which has no head here: turning that 90° leaves
    // the billboard facing the controller.
    let quarter_turn = [0.0, 0.70710677, 0.0, 0.70710677];
    for (x, y, head, line) in [
        (-0.6, 0.0, AHEAD, Some(LEFT_CUBE)),
        (0.6, 0.0, AHEAD, Some(RIGHT_CUBE)),
        (0.0, 3.0, AHEAD, Some(SPHERE)),
        (0.0, -3.0, quarter_turn, Some(BILLBOARD)),
        (0.0, 20.0, AHEAD, None),
    ] {
        game.aim(x, y, head);
        assert_eq!(game.line("right").unwrap(), line, "from {x}, {y}");
    }
    assert!(game.line("left").unwrap_err().contains("left"));
}

#[test]
fn emulated_controllers_both_pick_until_one_is_injected() {
    let game = Session::launch("hand-pick-emulated", GAME, &["--headless", "--emulate-xr"]);
    let both = || (game.line("left").unwrap(), game.line("right").unwrap());
    assert_eq!(both(), (Some(LEFT_CUBE), Some(RIGHT_CUBE)));

    game.aim(0.0, 3.0, AHEAD);
    assert_eq!(game.line("right").unwrap(), Some(SPHERE));
    assert!(game.line("left").is_err());
    game.post("/input", json!({ "type": "xr_clear" })).unwrap();
    assert_eq!(both(), (Some(LEFT_CUBE), Some(RIGHT_CUBE)));
}

/// Each time the code is what the picture's own depth shows there.
#[test]
#[ignore = "needs a GL display"]
fn a_point_of_the_picture_picks_the_line_that_drew_it() {
    // A billboard writes no depth.
    let solid = GAME.replace("Scene.billboard()", "Scene.cube()");
    let floor = "\nlet config = Config.create() |> Config.xr(Xr.create() |> Xr.floorLocked(true))\n";
    let game = Session::launch("point-pick", &format!("{solid}{floor}"), &["--hidden"]);
    let line = |x: f32, y: f32| {
        let pick = game.post("/pick", json!({ "x": x, "y": y, "source": true })).unwrap();
        let pick: Value = serde_json::from_str(&pick).unwrap();
        let (seen, code) = (&pick["hit"], &pick["source"]["hit"]);
        assert!(pick["source"]["error"].is_null(), "{pick:#}");
        assert_eq!(seen.is_null(), code.is_null(), "{pick:#}");
        let line = code["source"]["line"].as_u64()?;
        for axis in 0..3 {
            let [seen, code] = [seen, code].map(|hit| hit["position"][axis].as_f64().unwrap());
            assert!((seen - code).abs() < 0.05, "{pick:#}");
        }
        Some(line)
    };
    // Held, so the code is of the frame in the picture.
    game.post("/time", json!({ "type": "set", "tts": 1.0 })).unwrap();
    let rendered = || std::thread::sleep(Duration::from_millis(300));
    rendered();
    assert_eq!((line(0.45, 0.5), line(0.55, 0.5)), (Some(LEFT_CUBE), Some(RIGHT_CUBE)));
    assert_eq!((line(0.05, 0.5), line(1.0, 1.0)), (None, None));

    // The head raises a floor-locked view to the sphere.
    let head = json!({ "position": [0.0, 3.0, 0.0] });
    game.post("/input", json!({ "type": "xr", "head": head })).unwrap();
    rendered();
    assert_eq!(line(0.5, 0.5), Some(SPHERE));

    // The debug camera, from below.
    game.post("/camera", json!({ "type": "set", "eye": [0.0, -3.0, 0.0], "target": [0.0, -3.0, 5.0] })).unwrap();
    rendered();
    assert_eq!(line(0.5, 0.5), Some(BILLBOARD));
}
