//! URL assets as the Quest shell loads them: its own fetcher install, app-storage
//! cache and background decoding, polled once a frame. Host-run, no GPU.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

mod glb;
use glb::minimal_glb;

use functor_runtime_common::asset::{build_pipeline, pipelines::ModelPipeline, AssetCache, AssetPollState};
use functor_runtime_common::io::install_device_remote_assets;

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

    /// What the shell does as a project load lands. Nothing left counts as loading.
    fn project_loaded(&self) {
        for path in self.assets.forget_unloaded_remote() {
            self.models.evict(&path);
        }
        assert!(self.assets.settled_revision().is_some());
        let progress = self.assets.progress();
        assert_eq!((progress.loaded, progress.failed.len()), (progress.total, 0));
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
                let glb = minimal_glb();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", glb.len());
                let _ = stream.write_all(&glb);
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
    let other = format!("{url}/b.glb");
    assert!(app.load(&other).is_err());
    assert_eq!(kept(), 1);

    // A project load drops it, and another caught mid-download; the asset that
    // did load stays.
    let started = app.assets.load_asset_with_pipeline(app.models.clone(), &format!("{url}/c.glb"));
    assert!(matches!(started.poll_state(), AssetPollState::Loading));
    drop(started);
    app.project_loaded();
    assert_eq!(app.assets.progress().loaded, 1);

    // Online again, it loads.
    online.store(true, Ordering::SeqCst);
    assert_eq!(app.load(&other), Ok(0));
    assert_eq!(kept(), 2);
}

/// Slow storage doesn't hold up the frame: a cached entry replaced by a pipe
/// can't be read until this test writes to it, which it does after the poll.
#[cfg(unix)]
#[test]
fn a_cached_model_is_read_off_the_polling_thread() {
    let (_alone, dir) = device();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/slow.glb", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let glb = minimal_glb();
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", glb.len());
        let _ = stream.write_all(&glb);
    });
    let before = entries(dir);
    assert_eq!(App::launch().load(&url), Ok(0));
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
