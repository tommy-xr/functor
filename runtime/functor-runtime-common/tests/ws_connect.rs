//! `Sub.connect` end to end the way the Quest shell drives it: the embedded
//! producer, its drained connection commands performed by `ws_host` on a
//! background tokio runtime, and the socket events delivered back — against
//! a real localhost echo server. Its own test binary, so no unit test
//! drains the process-wide connection queue.

use std::time::{Duration, Instant};

use functor_runtime_common::functor_lang_game_embedded::{FunctorLangEmbeddedGame, NativePlatform};
use functor_runtime_common::net::{ws_host, ConnCommand};
use functor_runtime_common::protocol::GameProducer;
use functor_runtime_common::FrameTime;
use futures::{SinkExt, StreamExt};

const GAME: &str = r#"
type Msg = | Ws(ev: Net.NetEvent)
let init = { status: "connecting", last: "" }
let update = (m, msg) =>
  match msg with
  | Ws(ev) =>
    (match ev with
     | Net.Connected(id) => ({ m with status: "connected" }, Effect.send(id, "hello"))
     | Net.Message(id, text) => { m with status: "echoed", last: text }
     | Net.Data(id, _) => m
     | Net.Disconnected(id) => { m with status: "disconnected" }
     | Net.Error(id, e) => { m with status: e })
let subscriptions = (m) => Sub.connect("URL", Ws)
let tick = (m, dt, tts) => m
let draw = (m, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
"#;

/// A localhost WebSocket echo server on `runtime`; its port.
fn spawn_echo_server(runtime: &tokio::runtime::Runtime) -> u16 {
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                while let Some(Ok(msg)) = ws.next().await {
                    if msg.is_text() || msg.is_binary() {
                        let _ = ws.send(msg).await;
                    }
                }
            });
        }
    });
    port
}

/// Step the game like a shell frame loop until its model shows `want`.
fn run_until(url: &str, want: &str) -> String {
    // One game at a time: the connection queue is process-wide.
    static QUEUE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let source = GAME.replace("URL", &url.replace("{PORT}", &spawn_echo_server(&runtime).to_string()));
    let mut game = FunctorLangEmbeddedGame::create(vec![("game.fun".to_string(), source)], Box::new(NativePlatform))
        .expect("game loads");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut sockets = ws_host::WsManager::new(tx, runtime.handle().clone());
    let started = Instant::now();
    let mut frame = 0;
    loop {
        while let Ok(event) = rx.try_recv() {
            functor_runtime_common::net::note_inbound_delivered();
            ws_host::deliver(&mut game, event);
        }
        frame += 1;
        game.tick(FrameTime {
            tts: frame as f32 / 60.0,
            dts: 1.0 / 60.0,
        });
        let commands: Vec<ConnCommand> = serde_json::from_str(&game.net_drain_conn_commands()).unwrap();
        for command in commands {
            sockets.handle(command);
        }
        let state = game.state_debug();
        if state.contains(want) || started.elapsed() > Duration::from_secs(5) {
            return state;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_connected_game_hears_its_echo() {
    let state = run_until("ws://127.0.0.1:{PORT}/", "echoed");
    assert!(state.contains("echoed") && state.contains("hello"), "{state}");
}

#[test]
fn wss_reaches_the_game_as_a_teaching_error() {
    let state = run_until("wss://127.0.0.1:{PORT}/", "plain ws://");
    assert!(state.contains(ws_host::WSS_UNSUPPORTED), "{state}");
}
