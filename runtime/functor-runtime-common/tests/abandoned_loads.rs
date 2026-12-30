//! A URL asset nothing asks for any more while it downloads still settles, so
//! `Sub.assets` (and a loading screen waiting on it) does too.

mod glb;

use std::sync::{Arc, Mutex};

use functor_runtime_common::asset::preload::{PreloadCommand, PreloadKind};
use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::io::{set_remote_fetcher, RemoteFetchSender};
use functor_runtime_common::SceneContext;

/// One test: the fetcher and `FUNCTOR_ASSET_CACHE` are process-global.
#[test]
fn a_download_abandoned_midway_still_settles() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FUNCTOR_ASSET_CACHE", dir.path());
    // Hold each download until the test answers it.
    let downloads: Arc<Mutex<Vec<(String, RemoteFetchSender)>>> = Arc::default();
    let started = downloads.clone();
    set_remote_fetcher(move |url, answer| started.lock().unwrap().push((url, answer)));

    let (ctx, cache) = (SceneContext::new(), Arc::new(AssetCache::new()));
    let preload = |name: &str| PreloadCommand {
        kind: PreloadKind::Model,
        locator: format!("https://example.test/{name}.glb"),
        token: None,
    };
    ctx.drive_preloads(&cache, vec![preload("good"), preload("gone")]);
    ctx.reset_preloads();
    for _ in 0..3 {
        ctx.drive_preloads(&cache, vec![]);
    }
    let progress = cache.progress();
    assert_eq!((progress.loaded, progress.total), (0, 2), "still downloading");

    for (url, answer) in downloads.lock().unwrap().drain(..) {
        let body = if url.contains("good") { Ok(glb::minimal_glb()) } else { Err("404".to_string()) };
        answer.send(body).unwrap();
    }
    ctx.drive_preloads(&cache, vec![]);
    let progress = cache.progress();
    assert_eq!((progress.loaded, progress.failed.len(), progress.total), (1, 1, 2), "{progress:?}");
    assert!(cache.settled_revision().is_some());
}
