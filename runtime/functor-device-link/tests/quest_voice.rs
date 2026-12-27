//! Push-to-talk on a Quest attached over adb (`npm run test:quest-voice`):
//! with `FUNCTOR_QUEST_E2E=1` and a debuggable `dev.functor.runner`
//! installed, on the same Wi-Fi as this machine. A stub desktop pairs with
//! it by its file and is found by mDNS; held thumbstick presses are injected
//! (`debug.functor.pair_input`), since nobody wears the headset. A first
//! pass records a test tone (`debug.functor.voice_tone`), so the stub can
//! check the audio, and records again when the stub asks as a desktop's
//! composer does (D50); a second records the real microphone (room sound),
//! checked for shape only. Both must name the floor of a pushed game, past
//! the hand it draws at the controller; a third revokes `RECORD_AUDIO` and walks the
//! permission prompt. The stub sends statuses the toast must show, then
//! spoken replies the headset must play, and stop. The headset's pairing
//! file, properties and permission are put back afterwards; stills land in
//! `FUNCTOR_QUEST_CAPTURES` when set.
#![cfg(feature = "client")]

mod stub;

use stub::until;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use functor_device_link::adb::{self, PACKAGE};
use functor_device_link::client::Stored;
use functor_device_link::voice::{
    Capsule, Clip, Listen, Speech, Stage, Status, CLIP_CHANNEL, LISTEN_CHANNEL, PLAYS,
    SAMPLE_RATE, SPEECH_CHANNEL,
};
use functor_device_link::{hex, os_random, Secret, SERVICE};
use serde_json::{json, Value};

const PROPS: [&str; 3] = [
    // Guardian would hold the app at its boundary dialog.
    "debug.oculus.guardian_pause",
    "debug.functor.pair_input",
    "debug.functor.voice_tone",
];

/// A floor with crates, and a hand of eight parts along the controller's aim.
const GAME: &str = r#"
let floor = Scene.plane() |> Scene.scale(20.0) |> Scene.lit(Color.rgb(0.35, 0.37, 0.45))
let crate = (x, z) => Scene.cube() |> Scene.scale(0.6) |> Scene.translate(Vec3.make(x, 0.3, z)) |> Scene.lit(Color.rgb(0.8, 0.5, 0.25))
let part = (i) => Scene.sphere() |> Scene.scale(0.03) |> Scene.translate(Vec3.make(0.0, 0.0, 0.04 + 0.03 * i)) |> Scene.lit(Color.rgb(0.8, 0.8, 0.85))
let init = { aim: Option.None }
let sampledInput = (m, s: Input.snapshot) =>
  { m with aim: match s.xr with
    | Option.Some(xr) => xr.right.aim
    | Option.None => Option.None }
let tick = (m, dt, tts) => m
let camera = Camera3D.lookAt(Vec3.make(0.0, 1.6, 0.0), Vec3.make(0.0, 1.6, -1.0))
let draw = (m, tts) =>
  let hand = match m.aim with
    | Option.Some(pose) => [Scene.group(List.range(8.0) |> List.map(part)) |> Scene.atPose(Camera3D.mapTrackedPose(camera, pose))]
    | Option.None => [] in
  Frame.createLit(camera, Scene.group([floor, crate(0.8, -2.5), crate(-0.9, -3.0), ..hand]), [
    Light.ambient(Color.rgb(0.4, 0.4, 0.45)),
    Light.directional(Vec3.make(-0.4, -1.0, -0.3), Color.rgb(1.0, 0.95, 0.9), 0.8)])
"#;

struct Quest {
    serial: String,
    debug: String,
    pairing: Vec<u8>,
    props: Vec<(&'static str, String)>,
    /// `RECORD_AUDIO` as found.
    microphone: bool,
}

const RECORD_AUDIO: &str = "android.permission.RECORD_AUDIO";

impl Quest {
    fn attach() -> Quest {
        let devices = Command::new("adb").arg("devices").output().unwrap();
        let serial = adb::devices(&String::from_utf8_lossy(&devices.stdout))
            .into_iter()
            .find(|e| e.state == "device")
            .expect("a Quest attached over adb")
            .serial;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut quest = Quest {
            serial,
            debug: format!("127.0.0.1:{port}"),
            pairing: Vec::new(),
            props: Vec::new(),
            microphone: false,
        };
        quest.microphone = quest.microphone_granted();
        let saved = quest.adb(&["shell", adb::READ_PAIRING]);
        assert!(
            saved.status.success(),
            "a debuggable {PACKAGE} is installed"
        );
        quest.pairing = saved.stdout;
        for name in PROPS {
            let before = quest.shell(&format!("getprop {name}"));
            quest.props.push((name, before));
            quest.shell(&format!("setprop {name} 1"));
        }
        quest.adb(&["forward", &format!("tcp:{port}"), "tcp:8123"]);
        quest
    }

    fn adb(&self, args: &[&str]) -> Output {
        Command::new("adb")
            .args(["-s", &self.serial])
            .args(args)
            .output()
            .unwrap()
    }

    fn shell(&self, command: &str) -> String {
        let out = self.adb(&["shell", command]);
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn put_pairing(&self, bytes: &[u8]) {
        let mut child = Command::new("adb")
            .args(["-s", &self.serial, "shell", adb::WRITE_PAIRING])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        assert!(child.wait().unwrap().success());
    }

    fn launch(&self) {
        self.shell("am broadcast -a com.oculus.vrpowermanager.prox_close");
        self.shell(&format!(
            "am start -S -n {PACKAGE}/android.app.NativeActivity"
        ));
        let rendered = || self.state().ok()?["rendered_frames"].as_u64();
        let first = until("the app answers", rendered);
        until("it renders", || rendered().filter(|n| *n > first));
        // It starts in the boot scene.
        self.load(GAME);
    }

    fn microphone_granted(&self) -> bool {
        self.shell(&format!("dumpsys package {PACKAGE}"))
            .contains(&format!("{RECORD_AUDIO}: granted=true"))
    }

    /// Grants or revokes `RECORD_AUDIO`; revoking stops the app.
    fn microphone(&self, granted: bool) {
        let verb = if granted { "grant" } else { "revoke" };
        self.shell(&format!("pm {verb} {PACKAGE} {RECORD_AUDIO}"));
        assert_eq!(self.microphone_granted(), granted);
    }

    fn state(&self) -> Result<Value, String> {
        let (status, body) = http(&self.debug, "GET", "/state?model=0", b"")?;
        if status != 200 {
            return Err(format!("{status}"));
        }
        serde_json::from_slice(&body).map_err(|e| e.to_string())
    }

    /// The app's AAudio output streams open now, as `dumpsys audio` lists
    /// its players (a closed stream's is gone).
    fn outputs(&self) -> usize {
        let uid = self.shell(&format!("pm list packages -U {PACKAGE}"));
        let uid = uid.rsplit("uid:").next().unwrap();
        let audio = self.shell("dumpsys audio");
        let players = audio.split("\n  players:").nth(1).expect("a players list");
        let players = players.split("ducked players").next().unwrap();
        let ours = format!("u/pid:{uid}/");
        players
            .lines()
            .filter(|l| l.contains("type:AAudio") && l.contains(&ours))
            .count()
    }

    fn voice(&self) -> Value {
        self.state().unwrap()["link"]["voice"].clone()
    }

    /// The right controller with `fields` set.
    fn hold(&self, fields: Value) {
        let mut right = json!({"active": true});
        right
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let sample = json!({"type": "xr", "right": right}).to_string();
        let (status, body) = http(&self.debug, "POST", "/input", sample.as_bytes()).unwrap();
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    }

    /// Starts `source` as the game.
    fn load(&self, source: &str) {
        let project = json!([["game.fun", source]]).to_string();
        let (status, body) = http(&self.debug, "POST", "/load-project", project.as_bytes()).unwrap();
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    }

    fn capture(&self, name: &str) {
        let Some(dir) = std::env::var_os("FUNCTOR_QUEST_CAPTURES") else {
            return;
        };
        let (status, png) = until("a capture", || {
            http(&self.debug, "POST", "/capture", b"")
                .ok()
                .filter(|(s, _)| *s == 200)
        });
        assert_eq!(status, 200);
        std::fs::write(Path::new(&dir).join(name), png).unwrap();
    }
}

impl Drop for Quest {
    fn drop(&mut self) {
        let _ = http(&self.debug, "POST", "/input", br#"{"type":"xr_clear"}"#);
        self.put_pairing(&self.pairing);
        for (name, value) in &self.props {
            let value = if value.is_empty() { "0" } else { value };
            self.shell(&format!("setprop {name} {value}"));
        }
        // Asleep again, so it does not keep rendering while nobody wears it.
        self.shell(&format!("am force-stop {PACKAGE}"));
        if self.microphone_granted() != self.microphone {
            self.microphone(self.microphone);
        }
        self.shell("am broadcast -a com.oculus.vrpowermanager.automation_disable");
        let port = self.debug.rsplit(':').next().unwrap().to_string();
        let _ = self.adb(&["forward", "--remove", &format!("tcp:{port}")]);
    }
}

/// One HTTP/1.1 exchange: status and body.
fn http(addr: &str, method: &str, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let mut stream = TcpStream::connect(addr).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.write_all(body).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no head")?;
    let status = String::from_utf8_lossy(&bytes[..split])
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("no status")?;
    Ok((status, bytes[split + 4..].to_vec()))
}

type Message = (u32, u16, Vec<u8>);

/// Leaves only clips on `received`; the rest (`PLAYS`, load statuses) come
/// on the receiver returned.
fn split(received: &mut Receiver<Message>) -> Receiver<Message> {
    let (clips_tx, clips) = mpsc::channel();
    let (others_tx, others) = mpsc::channel();
    let all = std::mem::replace(received, clips);
    std::thread::spawn(move || {
        for message in all {
            let to = if message.1 == CLIP_CHANNEL {
                &clips_tx
            } else {
                &others_tx
            };
            let _ = to.send(message);
        }
    });
    others
}

/// `seconds` of a quiet 440 Hz tone at the link's rate.
fn tone(seconds: f64) -> Vec<i16> {
    let step = 440.0 * std::f64::consts::TAU / SAMPLE_RATE as f64;
    (0..(seconds * SAMPLE_RATE as f64) as usize)
        .map(|i| ((i as f64 * step).sin() * 2000.0) as i16)
        .collect()
}

/// The stub's clip messages until `End` or `Cancel`.
fn receive(stub: &stub::Stub) -> Vec<Clip> {
    let mut got = Vec::new();
    loop {
        let (_, channel, data) = stub
            .received
            .recv_timeout(Duration::from_secs(20))
            .expect("the utterance arrives");
        assert_eq!(channel, CLIP_CHANNEL);
        let clip = Clip::decode(&data).expect("well formed");
        let done = matches!(clip, Clip::End { .. } | Clip::Cancel { .. });
        got.push(clip);
        if done {
            return got;
        }
    }
}

/// One utterance as the stub received it: its id and its audio. Checks it
/// is well formed: `Start` with a capsule, gapless chunks, `End`.
fn received_utterance(stub: &stub::Stub) -> (u64, Vec<i16>) {
    let clips = receive(stub);
    let Clip::Start { utterance, capsule } = &clips[0] else {
        panic!("starts with Start: {:?}", clips[0]);
    };
    let utterance = *utterance;
    let parsed = Capsule::from_json(capsule).expect("a capsule");
    assert!(parsed.frame.is_some() && parsed.tts.is_some(), "{capsule}");
    let spot = parsed.spot.expect("the floor it aims at");
    // 1.3 m down at 35 degrees, from the hand `talk` holds out.
    let off = [0.2, 0.0, -2.16].iter().zip(spot.position).map(|(want, got): (&f32, f32)| (want - got).abs());
    assert!(off.fold(0.0, f32::max) < 0.05, "{capsule}");
    assert!(spot.code.is_some_and(|c| c.within.as_deref() == Some("floor") && c.file == "game.fun"), "{capsule}");
    assert_eq!(clips.last(), Some(&Clip::End { utterance }));
    let mut pcm = Vec::new();
    for (seq, clip) in clips[1..clips.len() - 1].iter().enumerate() {
        let Clip::Chunk {
            utterance: u,
            seq: s,
            data,
        } = clip
        else {
            panic!("chunks between: {clip:?}");
        };
        assert_eq!((*u, *s as usize), (utterance, seq));
        pcm.extend(data.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
    }
    (utterance, pcm)
}

/// Holds to talk, captured as `name` while listening (`loud`: once the
/// meter moves), then 2.5 s more (a capture stalls the headset's frames for
/// seconds); how long it was held.
fn talk(quest: &Quest, name: &str, loud: bool) -> Duration {
    let held = Instant::now();
    // Down at the floor, a little ahead.
    let aim = json!({"position": [0.2, -0.3, -0.3], "orientation": [-0.3007, 0.0, 0.0, 0.9537]});
    quest.hold(json!({"thumbstick_pressed": true, "aim": aim}));
    let listening = until("listening", || {
        let voice = quest.voice();
        assert_ne!(voice["stage"], "not_sent", "{voice}");
        let level = voice["level"].as_u64().unwrap_or(0);
        (voice["stage"] == "listening" && (level > 0 || !loud)).then_some(voice)
    });
    assert!(listening["seconds_left"].is_null());
    quest.capture(name);
    std::thread::sleep(Duration::from_millis(2500));
    quest.hold(json!({}));
    let released = held.elapsed();
    until("sending", || {
        let voice = quest.voice();
        assert_ne!(voice["stage"], "not_sent", "{voice}");
        (voice["stage"] == "sending").then_some(())
    });
    released
}

/// `pcm` covers the hold, less the gesture's first quarter second.
fn assert_length(pcm: &[i16], held: Duration) {
    let seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
    let most = held.as_secs_f64();
    assert!(
        seconds > 1.0 && seconds <= most,
        "{seconds} s of {most} s held"
    );
}

/// Advertises the stub as desktop `id` on `port`, under a host name of its
/// own (never the machine's).
fn advertise(id: &[u8; 16], port: u16) -> mdns_sd::ServiceDaemon {
    let daemon = mdns_sd::ServiceDaemon::new().unwrap();
    let props: HashMap<String, String> = [
        ("v".to_string(), functor_device_link::VERSION.to_string()),
        ("id".to_string(), hex(id)),
    ]
    .into();
    let host = format!("functor-{}.local.", hex(id));
    let info = mdns_sd::ServiceInfo::new(SERVICE, "Voice Stub", &host, "", port, props)
        .unwrap()
        .enable_addr_auto();
    daemon.register(info).unwrap();
    daemon
}

#[test]
fn quest_talks_to_a_desktop() {
    if std::env::var_os("FUNCTOR_QUEST_E2E").is_none() {
        eprintln!("skipped: set FUNCTOR_QUEST_E2E=1 with a Quest attached");
        return;
    }
    let quest = Quest::attach();
    let (id, secret) = (os_random::<16>(), Secret(os_random::<32>()));
    let mut stub = stub::start("0.0.0.0:0", id, secret.clone());
    let others = split(&mut stub.received);
    let port = stub.addr.rsplit(':').next().unwrap().parse().unwrap();
    let _mdns = advertise(&id, port);
    // Paired by its file, keeping the headset's own id.
    let mut stored = Stored::parse(&quest.pairing);
    stored.desktop = Some(hex(&id));
    stored.desktop_name = Some("Voice Stub".into());
    stored.secret = Some(secret.to_hex());
    quest.put_pairing(stored.to_json().as_bytes());
    quest.launch();
    until("linked", || {
        (quest.state().ok()?["link"]["linked"] == true).then_some(())
    });

    // A short click is the game's: nothing is recorded.
    quest.hold(json!({"thumbstick_pressed": true}));
    std::thread::sleep(Duration::from_millis(100));
    quest.hold(json!({}));
    std::thread::sleep(Duration::from_millis(500));
    assert!(quest.voice().is_null(), "{}", quest.voice());
    assert!(stub.received.try_recv().is_err());

    // Held: listening, then sending; the stub gets the tone.
    let held = talk(&quest, "voice-listening.png", true);
    quest.capture("voice-sending.png");
    let (utterance, pcm) = received_utterance(&stub);
    assert_length(&pcm, held);
    // The test tone: 440 Hz, so 880 zero crossings a second.
    let seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
    let crossings = pcm.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    let rate = crossings as f64 / seconds;
    assert!((800.0..960.0).contains(&rate), "{rate} crossings/s");

    // The desktop's progress shows on the toast.
    let say = |stage: Stage| {
        let status = Status {
            utterance: Some(utterance),
            stage,
        };
        stub.send.send(Some(status.frame())).unwrap();
    };
    let shows = |what: &str, stage: &str| {
        until(what, || (quest.voice()["stage"] == stage).then_some(()));
    };
    say(Stage::Heard);
    shows("heard", "heard");
    quest.capture("voice-heard.png");
    say(Stage::Transcribed {
        text: "make the ball red".into(),
    });
    until("the transcript", || {
        (quest.voice()["transcript"] == "make the ball red").then_some(())
    });
    quest.capture("voice-transcribed.png");
    say(Stage::Working);
    shows("working", "working");
    quest.capture("voice-working.png");
    say(Stage::Reloaded);
    shows("reloaded", "reloaded");
    quest.capture("voice-reloaded.png");
    until("it fades", || quest.voice().is_null().then_some(()));

    // B while talking cancels.
    quest.hold(json!({"thumbstick_pressed": true}));
    until("listening again", || {
        (quest.voice()["stage"] == "listening").then_some(())
    });
    quest.hold(json!({"thumbstick_pressed": true, "secondary_pressed": true}));
    until("cancelled", || {
        (quest.voice()["reason"] == "Cancelled").then_some(())
    });
    quest.capture("voice-cancelled.png");
    quest.hold(json!({}));
    let clips = receive(&stub);
    assert!(
        matches!(clips.last(), Some(Clip::Cancel { .. })),
        "{clips:?}"
    );
    // Gone before the next hold, which must not see it.
    until("it fades again", || quest.voice().is_null().then_some(()));

    // The desktop's composer asks for the mic (D50): the tone goes up as an
    // utterance naming the ask, under the same toast, until it is stopped.
    let listen = |listen: Listen| stub.send.send(Some(listen.frame())).unwrap();
    listen(Listen::Start { ask: 7 });
    until("listening for the desktop", || {
        (quest.voice()["stage"] == "listening").then_some(())
    });
    quest.capture("voice-asked.png");
    std::thread::sleep(Duration::from_millis(1500));
    listen(Listen::Stop { ask: 7 });
    let clips = receive(&stub);
    let Clip::Start { capsule, .. } = &clips[0] else {
        panic!("starts with Start: {:?}", clips[0]);
    };
    assert_eq!(Capsule::from_json(capsule).unwrap().asked, Some(7), "{capsule}");
    assert!(matches!(clips.last(), Some(Clip::End { .. })), "{clips:?}");
    // Cancelled from the desktop: dropped.
    listen(Listen::Start { ask: 8 });
    until("listening for the desktop again", || {
        (quest.voice()["stage"] == "listening").then_some(())
    });
    listen(Listen::Cancel { ask: 8 });
    let clips = receive(&stub);
    assert!(matches!(clips.last(), Some(Clip::Cancel { .. })), "{clips:?}");
    until("it fades once more", || quest.voice().is_null().then_some(()));

    // The real microphone: the AAudio stream, its reads and the resampler.
    // Room sound, so only its shape is checked.
    quest.shell("setprop debug.functor.voice_tone 0");
    if !quest.microphone_granted() {
        quest.microphone(true);
    }
    let held = talk(&quest, "voice-microphone.png", false);
    let (_, pcm) = received_utterance(&stub);
    assert_length(&pcm, held);
    let (lo, hi) = (pcm.iter().min().unwrap(), pcm.iter().max().unwrap());
    assert!(lo < hi, "not constant: {lo}..{hi}");

    // First use: the prompt. Revoking stops the app, so it starts again.
    quest.microphone(false);
    quest.launch();
    until("linked again", || {
        (quest.state().ok()?["link"]["linked"] == true).then_some(())
    });
    quest.hold(json!({"thumbstick_pressed": true}));
    until("asks for the microphone", || {
        (quest.voice()["stage"] == "allow_microphone").then_some(())
    });
    quest.capture("voice-allow-microphone.png");
    quest.hold(json!({}));
    // Allowed while it runs: it says so, and the next hold talks.
    quest.microphone(true);
    until("says it is allowed", || {
        (quest.voice()["stage"] == "microphone_allowed").then_some(())
    });
    quest.capture("voice-microphone-allowed.png");
    let held = talk(&quest, "voice-microphone-2.png", false);
    let (_, pcm) = received_utterance(&stub);
    assert_length(&pcm, held);

    // Each link (one per launch) was told replies play here, once, and that
    // the headset is worn.
    let mut plays = HashMap::new();
    let mut worn = HashMap::new();
    for (link, channel, data) in others.try_iter() {
        let count = plays.entry(link).or_insert(0);
        *count += (channel == SPEECH_CHANNEL && data == PLAYS) as u32;
        if channel == LISTEN_CHANNEL {
            let ready = matches!(Listen::decode(&data), Ok(Listen::Ready { worn: true }));
            *worn.entry(link).or_insert(false) |= ready;
        }
    }
    assert!(
        plays.len() >= 2 && plays.values().all(|n| *n == 1),
        "{plays:?}"
    );
    assert!(plays.keys().all(|link| worn.get(link) == Some(&true)), "{worn:?}");

    // A 2 s reply: an output stream while it plays, closed once it idles.
    let since = quest.shell("date +%s");
    let quiet = quest.outputs();
    let say = |reply, seconds| {
        for frame in Speech::frames(reply, &tone(seconds)) {
            stub.send.send(Some(frame)).unwrap();
        }
    };
    let sent = Instant::now();
    say(1, 2.0);
    until("it plays", || (quest.outputs() > quiet).then_some(()));
    eprintln!("playing after {:?}", sent.elapsed());
    std::thread::sleep(Duration::from_millis(1000));
    assert!(quest.outputs() > quiet, "still playing at 1 s");
    until("it closes", || (quest.outputs() == quiet).then_some(()));
    let closed = sent.elapsed();
    eprintln!("closed after {closed:?}");
    // 2 s, the last half second from the stream's buffer, then the
    // speaker's 2 s idle.
    assert!(
        closed > Duration::from_secs(3) && closed < Duration::from_secs(6),
        "{closed:?}"
    );

    // Stopped mid-way, a long reply goes at once.
    say(2, 20.0);
    until("it plays again", || (quest.outputs() > quiet).then_some(()));
    std::thread::sleep(Duration::from_millis(1000));
    let stop = Instant::now();
    stub.send
        .send(Some(Speech::Stop { reply: 2 }.frame().unwrap()))
        .unwrap();
    until("it stops", || (quest.outputs() == quiet).then_some(()));
    let stopped = stop.elapsed();
    eprintln!("stopped after {stopped:?}");
    assert!(stopped < Duration::from_millis(1500), "{stopped:?}");

    // The speaker said nothing went wrong.
    let log = quest.shell(&format!("logcat -d -T {since}.000 -s functor:W"));
    assert!(!log.contains("voice:"), "{log}");

    // Paired with a desktop that is not there: holding says so.
    let mut away = stored.clone();
    away.desktop = Some(hex(&[0u8; 16]));
    away.secret = Some(Secret(os_random::<32>()).to_hex());
    quest.put_pairing(away.to_json().as_bytes());
    until("unlinked", || {
        (quest.state().ok()?["link"]["linked"] == false).then_some(())
    });
    quest.hold(json!({"thumbstick_pressed": true}));
    until("not connected", || {
        (quest.voice()["stage"] == "not_connected").then_some(())
    });
    quest.capture("voice-not-connected.png");
    quest.hold(json!({}));
}
