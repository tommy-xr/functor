//! URL assets as the Quest shell loads them: its own fetcher install, app-storage
//! cache and background decoding, polled once a frame. Host-run, no GPU.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

mod glb;
use glb::minimal_glb;

use functor_runtime_common::asset::preload::{PreloadCommand, PreloadKind};
use functor_runtime_common::asset::{build_pipeline, pipelines::ModelPipeline, AssetCache, AssetPollState};
use functor_runtime_common::io::install_device_remote_assets;
use functor_runtime_common::SceneContext;

/// The cache directory, for one test at a time. Installed once: it and the
/// fetcher are process-global.
fn device() -> (MutexGuard<'static, ()>, &'static Path) {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    static TESTING: Mutex<()> = Mutex::new(());
    let alone = TESTING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        install_device_remote_assets(dir.path().join("remote-assets")).unwrap();
        dir
    });
    (alone, dir.path())
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("remote-assets")).map_or(vec![], |dir| dir.map(|e| e.unwrap().path()).collect())
}

/// An app launch: nothing loaded yet.
struct App {
    assets: Arc<AssetCache>,
    models: Arc<functor_runtime_common::asset::BuiltAssetPipeline<functor_runtime_common::model::Model>>,
}

impl App {
    fn launch() -> App {
        App {
            assets: Arc::new(AssetCache::new().decode_in_background()),
            models: build_pipeline(Box::new(ModelPipeline)),
        }
    }

    /// Poll `url` once a frame until it settles: its mesh count, or the error.
    fn load(&self, url: &str) -> Result<usize, String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match self.assets.load_asset_with_pipeline(self.models.clone(), url).poll_state() {
                AssetPollState::Loading => {
                    assert!(Instant::now() < deadline, "{url} did not settle");
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                AssetPollState::Loaded(model) => return Ok(model.meshes.len()),
                AssetPollState::Failed => return Err(self.assets.progress().failed[0].1.clone()),
            }
        }
    }
}

/// A 200 response with the glb.
fn answer(stream: &mut TcpStream) {
    let glb = minimal_glb();
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", glb.len());
    let _ = stream.write_all(&glb);
}

#[test]
fn truncated_models_without_content_length_are_not_cached() {
    let (_alone, _) = device();
    for (ext, bytes) in [
        ("glb", minimal_glb()),
        ("gltf", br#"{"asset":{"version":"2.0"}}"#.to_vec()),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/short.{ext}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for payload in [&bytes[..bytes.len() - 1], &bytes] {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]);
                stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").unwrap();
                stream.write_all(payload).unwrap();
            }
        });
        assert!(App::launch().load(&url).is_err(), "{url}");
        assert_eq!(App::launch().load(&url), Ok(0), "{url}");
    }
}

#[test]
fn a_url_model_downloads_once_then_loads_offline() {
    let (_alone, dir) = device();
    let before = entries(dir).len();
    let kept = || entries(dir).len() - before;

    // Offline, the server hangs up without answering.
    let online = Arc::new(AtomicBool::new(true));
    let requests = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn({
        let (online, requests) = (online.clone(), requests.clone());
        move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                requests.fetch_add(1, Ordering::SeqCst);
                if !online.load(Ordering::SeqCst) {
                    continue;
                }
                let _ = stream.read(&mut [0; 4096]);
                answer(&mut stream);
            }
        }
    });

    // Cold: downloaded, and kept in app storage.
    assert_eq!(App::launch().load(&format!("{url}/a.glb")), Ok(0));
    assert_eq!((requests.load(Ordering::SeqCst), kept()), (1, 1));

    // The next launch, offline: served from storage without asking.
    online.store(false, Ordering::SeqCst);
    let app = App::launch();
    assert_eq!(app.load(&format!("{url}/a.glb")), Ok(0));
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    // Never downloaded: fails (the fallback draws) and leaves nothing behind.
    assert!(app.load(&format!("{url}/b.glb")).is_err());
    assert_eq!(kept(), 1);
}

/// A game replaced while a URL asset it preloads is still downloading. The
/// download's end must not count toward the next game's loading, which asks for
/// the same URL and gets a fresh try.
#[test]
fn a_project_load_drops_what_the_last_game_was_downloading() {
    let (_alone, _) = device();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/preload.glb", listener.local_addr().unwrap());
    let (assets, scene) = (Arc::new(AssetCache::new().decode_in_background()), SceneContext::new());
    let preload = |token| PreloadCommand { kind: PreloadKind::Model, locator: url.clone(), token: Some(token) };
    let counts = || {
        let progress = assets.progress();
        (progress.loaded, progress.failed.len(), progress.total)
    };
    // Drive frames until one settles a preload.
    let settle = || {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let settled = scene.drive_preloads(&assets, vec![]);
            if !settled.is_empty() {
                return settled;
            }
            assert!(Instant::now() < deadline, "the preload did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // Drive frames until the server gets a request, which it doesn't answer.
    let request = || {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(scene.drive_preloads(&assets, vec![]).is_empty());
            if let Ok((stream, _)) = listener.accept() {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            assert!(Instant::now() < deadline, "no request");
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    scene.drive_preloads(&assets, vec![preload(1)]);
    let mut first = request();
    assert_eq!(counts(), (0, 0, 1));
    scene.forget_unloaded_remote(&assets);
    assert_eq!(counts(), (0, 0, 0));
    // Its download ends: the connection closes unanswered.
    first.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    first.read_to_end(&mut Vec::new()).unwrap();

    // The next game's own try fails (the server hangs up), then a later one loads.
    scene.drive_preloads(&assets, vec![preload(2)]);
    drop(request());
    assert_eq!(settle(), [2]);
    assert_eq!(counts(), (0, 1, 1));
    scene.forget_unloaded_remote(&assets);
    assert_eq!(counts(), (0, 0, 0));
    scene.drive_preloads(&assets, vec![preload(3)]);
    let mut third = request();
    let _ = third.read(&mut [0; 4096]);
    answer(&mut third);
    assert_eq!(settle(), [3]);
    assert_eq!(counts(), (1, 0, 1));
    // What loaded stays.
    scene.forget_unloaded_remote(&assets);
    assert_eq!(counts(), (1, 0, 1));
}

/// Slow storage doesn't hold up the frame: a cached entry replaced by a pipe
/// can't be read until this test writes to it, which it does after the poll.
/// The download before that evicts the oldest entry of a full cache.
#[cfg(unix)]
#[test]
fn a_full_cache_evicts_and_reads_off_the_polling_thread() {
    let (_alone, dir) = device();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/slow.glb", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        answer(&mut stream);
    });
    // Another old download fills the cache's whole 1 GiB (sparse): it makes way.
    let old = dir.join("remote-assets").join("0".repeat(64));
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    let file = std::fs::File::create(&old).unwrap();
    file.set_len(1 << 30).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    let before = entries(dir);
    assert_eq!(App::launch().load(&url), Ok(0));
    assert!(!old.exists());
    let entry = entries(dir).into_iter().find(|path| !before.contains(path)).unwrap();
    std::fs::remove_file(&entry).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&entry).status().unwrap().success());

    // A poll that read the pipe itself would wait out the writer's patience.
    let polled = Arc::new(AtomicBool::new(false));
    let writer = std::thread::spawn({
        let polled = polled.clone();
        move || {
            let patience = Instant::now() + Duration::from_secs(5);
            while !polled.load(Ordering::SeqCst) && Instant::now() < patience {
                std::thread::sleep(Duration::from_millis(5));
            }
            let first = polled.load(Ordering::SeqCst);
            std::fs::write(entry, minimal_glb()).unwrap();
            first
        }
    });
    let app = App::launch();
    let handle = app.assets.load_asset_with_pipeline(app.models.clone(), &url);
    assert!(matches!(handle.poll_state(), AssetPollState::Loading));
    polled.store(true, Ordering::SeqCst);
    assert!(writer.join().unwrap(), "the poll waited for the disk");
    assert_eq!(app.load(&url), Ok(0));
}

/// vr-lab's default glove, from its CDN over https. Needs the network:
/// `cargo test -p functor_runtime_common --test device_remote_assets -- --ignored --nocapture`
#[test]
#[ignore]
fn vr_labs_gloves_load_over_https() {
    let _alone = device();
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vr-lab");
    for hand in ["handLeft", "handRight"] {
        let sidecar = std::fs::read(project.join(format!("{hand}.asset.json"))).unwrap();
        let sidecar: serde_json::Value = serde_json::from_slice(&sidecar).unwrap();
        let url = sidecar["url"].as_str().unwrap();
        for launch in ["cold", "from storage"] {
            let started = Instant::now();
            let meshes = App::launch().load(url).unwrap();
            println!("{hand} {launch}: {meshes} mesh(es) in {:?}", started.elapsed());
            assert!(meshes > 0);
        }
    }
}
