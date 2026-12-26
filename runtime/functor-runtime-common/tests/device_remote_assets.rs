//! URL assets as the Quest shell loads them: its own fetcher install, app-storage
//! cache and background decoding, polled once a frame. Host-run, no GPU.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use functor_runtime_common::asset::{build_pipeline, pipelines::ModelPipeline, AssetCache, AssetPollState};
use functor_runtime_common::io::install_device_remote_assets;

/// Installed once: the fetcher and its cache directory are process-global.
fn cache_dir() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        install_device_remote_assets(dir.path().join("remote-assets")).unwrap();
        dir
    })
    .path()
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
    /// Never settled by the first poll: that would be disk work on the frame.
    fn load(&self, url: &str) -> Result<usize, String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        for frame in 0.. {
            let settled = match self.assets.load_asset_with_pipeline(self.models.clone(), url).poll_state() {
                AssetPollState::Loading => {
                    assert!(Instant::now() < deadline, "{url} did not settle");
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                AssetPollState::Loaded(model) => Ok(model.meshes.len()),
                AssetPollState::Failed => Err(self.assets.progress().failed[0].1.clone()),
            };
            assert!(frame > 0, "{url} settled within one poll");
            return settled;
        }
        unreachable!()
    }
}

/// The smallest valid .glb: an empty glTF 2.0 asset.
fn minimal_glb() -> Vec<u8> {
    let json = br#"{"asset":{"version":"2.0"}} "#;
    let mut out = b"glTF".to_vec();
    for word in [2, 20 + json.len() as u32, json.len() as u32] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json);
    out
}

#[test]
fn a_url_model_downloads_once_then_loads_offline() {
    let entries = || std::fs::read_dir(cache_dir().join("remote-assets")).map_or(0, |dir| dir.count());
    assert_eq!(entries(), 0);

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
    assert_eq!((requests.load(Ordering::SeqCst), entries()), (1, 1));

    // The next launch, offline: served from storage without asking.
    online.store(false, Ordering::SeqCst);
    let app = App::launch();
    assert_eq!(app.load(&format!("{url}/a.glb")), Ok(0));
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    // Never downloaded: fails (the fallback draws) and leaves nothing behind.
    let other = format!("{url}/b.glb");
    assert!(app.load(&other).is_err());
    assert_eq!(entries(), 1);

    // Online again: evicted, as the shell does on the next project load, it loads.
    online.store(true, Ordering::SeqCst);
    app.assets.evict(&other);
    app.models.evict(&other);
    assert_eq!(app.load(&other), Ok(0));
    assert_eq!(entries(), 2);
}

/// vr-lab's default glove, from its CDN over https. Needs the network:
/// `cargo test -p functor_runtime_common --test device_remote_assets -- --ignored --nocapture`
#[test]
#[ignore]
fn vr_labs_gloves_load_over_https() {
    cache_dir();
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
