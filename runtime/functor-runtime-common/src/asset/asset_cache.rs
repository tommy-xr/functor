use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
};

use crate::io::load_bytes_async2;

use super::{AssetHandle, AssetPipeline, AssetPipelineContext, BuiltAssetPipeline};

/// A snapshot of asset loading, the data behind `Sub.assets`: how many
/// distinct assets have been referenced, how many are decoded, and which
/// byte-loads failed (missing file, HTTP error). The "all settled" gate — a
/// loading screen's dismiss condition — is `total > 0 && loaded +
/// failed.len() == total`: failures never join `loaded`, and frame one can
/// deliver `0/0` before anything is referenced. Bytes a pipeline cannot
/// decode are NOT here: the pipelines fall back (checkerboard / empty model)
/// and count as loaded. A decoder that crashes on a worker thread is.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AssetProgress {
    pub loaded: usize,
    pub total: usize,
    /// (path, error) per failed byte-load, in stable path order.
    pub failed: Vec<(String, String)>,
}

#[derive(Default)]
struct ProgressState {
    /// Start revision per path. Pipelines share it until eviction or project change.
    started: HashMap<String, u64>,
    /// Paths whose bytes loaded AND decoded (`loaded`).
    loaded: HashSet<String>,
    /// Byte-load failures, keyed by path (BTreeMap for stable order).
    failed: BTreeMap<String, String>,
    /// Evicted (or re-uploaded) paths not requested since: pending in
    /// `progress()`, but no load is in flight, so they don't hold
    /// `settled_revision` unsettled.
    idle: HashSet<String>,
    /// The resident `?v=` URL locators (see [`AssetCache::sweep_superseded`]).
    versions: HashMap<String, Version>,
    /// Counts versioned loads started, to order them.
    version_starts: u64,
    /// Counts [`AssetCache::sweep_superseded`] calls: the clock for
    /// [`Version::requested`].
    sweeps: u64,
    /// Bumped whenever a load starts or settles, or a path's bytes are
    /// evicted, replaced or forgotten (see [`AssetCache::settled_revision`]).
    revision: u64,
}

/// One `?v=` URL locator.
struct Version {
    /// [`version_key`]: what its versions share.
    key: String,
    /// `version_starts` when its load began.
    started: u64,
    /// `sweeps` when it was last requested.
    requested: u64,
}

/// How many sweeps (one per rendered view, so two per stereo frame) a
/// superseded version may go unrequested before it is released.
const SUPERSEDED_AFTER_SWEEPS: u64 = 120;

/// A URL locator without its `v` query parameter — what the versions of one
/// URL share: `http://host/a.glb?v=7` and `…?v=8` both give
/// `http://host/a.glb?`. `None` for a file path or a URL with no `v`.
fn version_key(locator: &str) -> Option<String> {
    let (base, query) = locator.split_once('?')?;
    if !crate::io::is_remote_path(base) {
        return None;
    }
    let rest: Vec<&str> = query.split('&').filter(|p| !p.starts_with("v=")).collect();
    (rest.len() < query.split('&').count()).then(|| format!("{base}?{}", rest.join("&")))
}

// The push cache weakly indexes the small handle. Weak<[u8]> would
// retain the entire allocation after the last project dropped it.
pub type SharedBytes = Arc<Arc<[u8]>>;

pub struct AssetCache {
    bytes_cache: Arc<Mutex<HashMap<String, SharedBytes>>>,
    progress: Arc<Mutex<ProgressState>>,
    /// Paths whose bytes came from the debug protocol rather than disk/CDN.
    /// The final manifest of each sync removes uploads deleted on the host.
    uploaded_paths: Mutex<HashSet<String>>,
    /// Decode on worker threads ([`AssetCache::decode_in_background`]).
    background: bool,
}

impl AssetCache {
    pub fn new() -> AssetCache {
        AssetCache {
            bytes_cache: Arc::new(Mutex::new(HashMap::new())),
            progress: Arc::new(Mutex::new(ProgressState::default())),
            uploaded_paths: Mutex::new(HashSet::new()),
            background: false,
        }
    }

    /// Decode assets on worker threads instead of the thread that polls
    /// their handles (the render thread): a large model takes seconds to
    /// decode, which an interactive shell must not spend in one frame. An
    /// asset then shows its fallback for the frames its decode takes, so a
    /// shell whose captures must be reproducible leaves this off.
    pub fn decode_in_background(mut self) -> Self {
        self.background = true;
        self
    }

    /// The current loading snapshot (see [`AssetProgress`]).
    pub fn progress(&self) -> AssetProgress {
        let state = self.progress.lock().unwrap();
        AssetProgress {
            loaded: state.loaded.len(),
            total: state.started.len(),
            failed: state
                .failed
                .iter()
                .map(|(path, err)| (path.clone(), err.clone()))
                .collect(),
        }
    }

    /// A stamp of what assets can draw: it changes whenever a load starts or
    /// settles, or bytes are evicted, replaced or forgotten. `None` while a
    /// started load has not settled — a pass drawing then may show a fallback.
    /// An evicted path not requested again isn't loading, so it doesn't count.
    pub fn settled_revision(&self) -> Option<u64> {
        let state = self.progress.lock().unwrap();
        let settled = |path: &String| {
            state.loaded.contains(path)
                || state.failed.contains_key(path)
                || state.idle.contains(path)
        };
        state.started.keys().all(settled).then_some(state.revision)
    }

    /// Every asset path with loaded bytes — the set the asset hot-reload
    /// watcher stats each frame.
    pub fn loaded_paths(&self) -> Vec<String> {
        self.bytes_cache.lock().unwrap().keys().cloned().collect()
    }

    /// Bytes already resident in the shared cache (shared, not copied),
    /// without starting a filesystem/network load. Native audio uses this for
    /// remotely uploaded sounds; render pipelines use the async handle path below.
    pub fn cached_bytes(&self, path: &str) -> Option<Arc<[u8]>> {
        self.bytes_cache.lock().unwrap().get(path).map(|bytes| Arc::clone(bytes.as_ref()))
    }

    /// Forget the cached bytes for `path` so the next load re-reads the file
    /// (asset hot-reload). Pipelines cache decoded handles separately — evict
    /// there too (`SceneContext::evict_asset` does both). The path counts as
    /// pending again in `progress()` until the reload settles.
    pub fn evict(&self, path: &str) {
        self.bytes_cache.lock().unwrap().remove(path);
        let mut progress = self.progress.lock().unwrap();
        progress.idle.insert(path.to_string());
        progress.loaded.remove(path);
        progress.failed.remove(path);
        progress.revision += 1;
    }

    /// Install bytes uploaded by a remote-development client. Returns whether
    /// the bytes changed and decoded pipeline handles therefore need eviction.
    ///
    /// Uploaded bytes use the exact locator as the cache key, so existing
    /// renderer code remains unaware of where they came from. A later draw
    /// decodes from this warm byte cache instead of touching Android's
    /// filesystem.
    pub fn replace_uploaded(&self, path: &str, bytes: Vec<u8>) -> bool {
        if self.cached_bytes(path).is_some_and(|old| old.as_ref() == bytes) {
            self.uploaded_paths.lock().unwrap().insert(path.to_string());
            return false;
        }
        self.replace_shared_upload(path, Arc::new(bytes.into()))
    }

    pub(crate) fn replace_shared_upload(&self, path: &str, bytes: SharedBytes) -> bool {
        let changed = {
            let mut cache = self.bytes_cache.lock().unwrap();
            let changed = cache.get(path).is_none_or(|current| !Arc::ptr_eq(current, &bytes) && current != &bytes);
            cache.insert(path.to_string(), bytes);
            changed
        };
        self.uploaded_paths.lock().unwrap().insert(path.to_string());
        if changed {
            let mut progress = self.progress.lock().unwrap();
            progress.idle.insert(path.to_string());
            progress.loaded.remove(path);
            progress.failed.remove(path);
            progress.revision += 1;
        }
        changed
    }

    /// Complete an uploaded-project sync, forgetting assets that are absent
    /// from its current manifest. Returns removed locators so shells can evict
    /// their decoded model/texture/skybox handles too.
    pub fn retain_uploaded(&self, current: &HashSet<String>) -> Vec<String> {
        let removed = {
            let mut uploaded = self.uploaded_paths.lock().unwrap();
            let mut removed: Vec<String> = uploaded.difference(current).cloned().collect();
            removed.sort();
            uploaded.retain(|path| current.contains(path));
            removed
        };
        for path in &removed {
            self.forget(path);
        }
        removed
    }

    /// Forget every URL asset that hasn't loaded — failed (no network yet) or
    /// still downloading — so a newly loaded game tries those it uses afresh,
    /// and isn't kept "loading" by those it doesn't. Returns their locators, for
    /// `SceneContext::forget_unloaded_remote` to drop their handles.
    pub(crate) fn forget_unloaded_remote(&self) -> Vec<String> {
        let unloaded: Vec<String> = {
            let progress = self.progress.lock().unwrap();
            let remote = progress.started.keys().filter(|path| crate::io::is_remote_path(path));
            remote.filter(|path| !progress.loaded.contains(*path)).cloned().collect()
        };
        for path in &unloaded {
            self.forget(path);
        }
        unloaded
    }

    /// Drop `path`'s bytes and its progress entry, as if never requested.
    pub(crate) fn forget(&self, path: &str) {
        self.uploaded_paths.lock().unwrap().remove(path);
        self.bytes_cache.lock().unwrap().remove(path);
        let mut progress = self.progress.lock().unwrap();
        progress.started.remove(path);
        progress.loaded.remove(path);
        progress.failed.remove(path);
        progress.idle.remove(path);
        progress.versions.remove(path);
        progress.revision += 1;
    }

    /// Note that `path` is in use, if it is a `?v=` URL: a load does, and so
    /// must whatever keeps drawing a decode without asking for it again.
    pub fn note_request(&self, path: &str) {
        if !path.contains("v=") {
            return;
        }
        let mut progress = self.progress.lock().unwrap();
        let progress = &mut *progress;
        if let Some(version) = progress.versions.get_mut(path) {
            version.requested = progress.sweeps;
        } else if let Some(key) = version_key(path) {
            progress.version_starts += 1;
            let version = Version { key, started: progress.version_starts, requested: progress.sweeps };
            progress.versions.insert(path.to_string(), version);
        }
    }

    /// Release superseded URL versions. A locator like
    /// `http://host/preview.glb?v=7` names one version of a URL; once a
    /// version started later has loaded, and an older settled one has gone
    /// unrequested for [`SUPERSEDED_AFTER_SWEEPS`], the older one's bytes and
    /// progress entry are dropped, so an app polling a fresh `?v=` every
    /// second holds a couple of versions, not all of them. Returns the
    /// released locators for the caller to drop decoded and GPU state
    /// (`SceneContext` does). Call once per rendered view.
    ///
    /// Never released: a load in flight, the newest version (drawn or not, so
    /// a preloaded one waits), and a version still being requested. "Newest"
    /// is by when its load started, not by the value of `v`. A released
    /// locator requested again loads again, as the newest — so alternating
    /// between versions, or scrubbing time back to a frame that drew a
    /// released one, refetches.
    pub fn sweep_superseded(&self) -> Vec<String> {
        let mut progress = self.progress.lock().unwrap();
        progress.sweeps += 1;
        if progress.versions.len() < 2 {
            return Vec::new();
        }
        // The latest-started loaded version of each URL.
        let mut newest: HashMap<&str, u64> = HashMap::new();
        for (path, version) in &progress.versions {
            if progress.loaded.contains(path) {
                let started = newest.entry(&version.key).or_default();
                *started = (*started).max(version.started);
            }
        }
        let mut released: Vec<String> = progress
            .versions
            .iter()
            .filter(|(path, version)| {
                (progress.loaded.contains(*path) || progress.failed.contains_key(*path))
                    && progress.sweeps - version.requested > SUPERSEDED_AFTER_SWEEPS
                    && newest.get(version.key.as_str()).is_some_and(|n| *n > version.started)
            })
            .map(|(path, _)| path.clone())
            .collect();
        released.sort();
        drop(progress);
        for path in &released {
            self.forget(path);
        }
        released
    }

    /// Whether `path` was started but has not yet settled (loaded or failed)
    /// — [`resolve_while_pending`]'s liveness check. A started load must
    /// keep being polled to completion (futures advance only when polled),
    /// or `Sub.assets`' settled gate (`loaded + failed == total`) never
    /// fires.
    pub fn is_unsettled(&self, path: &str) -> bool {
        let progress = self.progress.lock().unwrap();
        progress.started.contains_key(path)
            && !progress.loaded.contains(path)
            && !progress.failed.contains_key(path)
    }

    pub fn load_asset_with_pipeline<T: Send + 'static>(
        self: &Arc<Self>,
        pipeline: Arc<BuiltAssetPipeline<T>>,
        asset_path: &str,
    ) -> Arc<AssetHandle<T>> {
        self.note_request(asset_path);

        // First - does the pipeline already have a reference to this?
        if let Some(asset) = pipeline.clone().get_opt(asset_path) {
            return asset.clone();
        }

        let asset_path_owned = asset_path.to_string();
        let bytes_cache = self.bytes_cache.clone();

        let self_arc = Arc::clone(self);
        let generation = self.start_progress(asset_path);

        // Check cache
        if let Some(cached_bytes) = self.bytes_cache.lock().unwrap().get(&asset_path_owned) {
            let bytes = cached_bytes.to_vec();

            let pipeline = pipeline.clone();
            let context = super::AssetPipelineContext {};
            let default_asset = pipeline.unloaded_asset(context);

            let decoder = pipeline.decoder();
            // If bytes are already cached, return a handle immediately
            let future = async move {
                // Pushed projects (`functor run vr`) pre-seed this cache: resolve a .gltf's files here too.
                let bytes = super::gltf_externals::embed_externals(&asset_path_owned, bytes).await;
                decode(decoder, self_arc, asset_path_owned, generation, bytes).await
            };
            let handle = Arc::new(AssetHandle::new(future, Arc::new(default_asset)));
            // Cache the handle like the cold path below does — without this,
            // every later request down this branch (bytes cached by ANOTHER
            // pipeline's load: e.g. preloaded as a model, then sampled as a
            // texture) minted a fresh handle and re-decoded per call.
            pipeline.cache(asset_path, handle.clone());
            return handle;
        }

        let context = AssetPipelineContext {};
        let pipeline = pipeline.clone();
        let default_asset = pipeline.unloaded_asset(context);

        let outer_pipeline = pipeline.clone();
        // If not cached, load bytes asynchronously
        let bytes_future = async move {
            // A `.gltf` may reference sibling .bin/image files: load them and pack one GLB.
            let bytes = match load_bytes_async2(asset_path_owned.clone()).await {
                Ok(bytes) => bytes,
                Err(e) => {
                    self_arc.count_decoded(&asset_path_owned, generation, Some(&e));
                    return Err(e);
                }
            };
            // Region-aware debug line (see docs/cli-output.md): under the CLI's
            // logger this becomes an `Event::Log` printed above the live panel;
            // silent unless `-v`/`RUST_LOG=debug`. Fires once per asset (on the
            // first load), not on the per-frame hot path.
            log::debug!(
                "loaded asset '{}' ({} bytes)",
                asset_path_owned,
                bytes.len()
            );
            bytes_cache
                .lock()
                .unwrap()
                .insert(asset_path_owned.clone(), Arc::new(bytes.as_slice().into()));
            // A `.gltf` may reference sibling .bin/image files: load them and pack one GLB. The raw
            // .gltf bytes stay in `bytes_cache` (and so in the hot-reload watch set) either way.
            let bytes = super::gltf_externals::embed_externals(&asset_path_owned, bytes).await;

            decode(pipeline.decoder(), self_arc, asset_path_owned, generation, bytes).await
        };

        let handle = Arc::new(AssetHandle::new(bytes_future, Arc::new(default_asset)));
        outer_pipeline.cache(asset_path, handle.clone());
        handle
    }
}

impl AssetCache {
    /// Note a load of `path` starting: counted in `progress()` from now, and
    /// in flight for [`AssetCache::settled_revision`] until it settles.
    fn start_progress(&self, path: &str) -> u64 {
        let mut progress = self.progress.lock().unwrap();
        if !progress.idle.remove(path) {
            if let Some(&generation) = progress.started.get(path) {
                return generation;
            }
        }
        progress.revision += 1;
        let generation = progress.revision;
        progress.started.insert(path.to_string(), generation);
        generation
    }

    /// Count `path`'s finished load as loaded, or failed with `error`.
    /// An earlier project may still be decoding the same URL.
    /// One path can load through several pipelines, but counts once: as loaded
    /// if any of them loaded it, in either order.
    fn count_decoded(&self, path: &str, generation: u64, error: Option<&String>) {
        let mut progress = self.progress.lock().unwrap();
        if progress.started.get(path) != Some(&generation) || progress.idle.contains(path) {
            return;
        }
        match error {
            None => {
                progress.failed.remove(path);
                progress.loaded.insert(path.to_string());
            }
            Some(_) if progress.loaded.contains(path) => {}
            Some(error) => {
                progress.failed.insert(path.to_string(), error.clone());
            }
        }
        progress.revision += 1;
    }
}

/// Run `pipeline` over `path`'s `bytes` and count the outcome: on a worker
/// thread when `cache` decodes in the background (the future is pending until
/// it answers), else here. The worker counts it, so an asset no longer drawn
/// (its handle no longer polled) still settles.
async fn decode<T: Send + 'static>(
    pipeline: Arc<dyn AssetPipeline<T>>,
    cache: Arc<AssetCache>,
    path: String,
    generation: u64,
    bytes: Vec<u8>,
) -> Result<Arc<T>, String> {
    if !cache.background || cfg!(target_arch = "wasm32") {
        let decoded = pipeline.process(bytes, &cache, AssetPipelineContext {});
        cache.count_decoded(&path, generation, None);
        return Ok(Arc::new(decoded));
    }
    let (done, decoded) = futures::channel::oneshot::channel();
    let counting = cache.clone();
    let counted = path.clone();
    decoders().execute(move || {
        let process = || pipeline.process(bytes, &cache, AssetPipelineContext {});
        let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(process))
            .map_err(|_| "the asset's decoder crashed".to_string());
        // Publish before counting: once settled, a poll must see the result,
        // or a pass drawing the fallback would be retained as settled.
        let error = decoded.as_ref().err().cloned();
        let _ = done.send(decoded);
        cache.count_decoded(&path, generation, error.as_ref());
    });
    match decoded.await {
        Ok(decoded) => decoded.map(Arc::new),
        // Never run: no decode worker could start.
        Err(_) => {
            let error = "no asset decode thread could start".to_string();
            counting.count_decoded(&counted, generation, Some(&error));
            Err(error)
        }
    }
}

/// The process's asset decode workers.
fn decoders() -> &'static Decoders {
    static DECODERS: std::sync::OnceLock<Decoders> = std::sync::OnceLock::new();
    DECODERS.get_or_init(Decoders::start)
}

type Decode = Box<dyn FnOnce() + Send>;

/// A few threads draining one queue of decodes.
struct Decoders {
    queue: std::sync::mpsc::Sender<Decode>,
}

impl Decoders {
    fn start() -> Decoders {
        let (queue, decodes) = std::sync::mpsc::channel::<Decode>();
        let decodes = Arc::new(Mutex::new(decodes));
        // As many as the job pool, and below the frame's threads like it.
        for worker in 0..crate::jobs::workers() {
            let decodes = decodes.clone();
            let spawned = std::thread::Builder::new().name(format!("functor-asset-{worker}")).spawn(move || {
                crate::jobs::lower_priority();
                loop {
                    let next = decodes.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(decode) = next else { return };
                    decode();
                }
            });
            if let Err(e) = spawned {
                log::warn!("couldn't start an asset decode thread: {e}");
            }
        }
        Decoders { queue }
    }

    fn execute(&self, decode: impl FnOnce() + Send + 'static) {
        // With no worker left the decode is dropped, and its load fails.
        let _ = self.queue.send(Box::new(decode));
    }
}

/// Project files pushed over the debug protocol (`functor run vr`): the Quest
/// shell's `File.bytes`. Only uploads count, not bytes loaded from elsewhere.
impl crate::storage::ProjectReader for AssetCache {
    fn read(&self, path: &str) -> Result<Arc<[u8]>, crate::storage::ProjectReadError> {
        self.exists(path)
            .then(|| self.cached_bytes(path))
            .flatten()
            .ok_or_else(|| {
                crate::storage::ProjectReadError::Unreadable(
                    "not pushed to this device; paths are case-sensitive, and hidden or \
ignored files aren't pushed"
                        .to_string(),
                )
            })
    }
    fn exists(&self, path: &str) -> bool {
        self.uploaded_paths.lock().unwrap().contains(path)
            && self.bytes_cache.lock().unwrap().contains_key(path)
    }
}

/// The asset to RENDER for a primary that carries an `Asset.whilePending`
/// chain: the primary when LOADED; while it is still loading, the first
/// LOADED chain entry; otherwise the pipeline fallback. A FAILED primary
/// falls back exactly like a chainless one — failure is not pending, and a
/// placeholder must not mask it (`Sub.assets` still reports it).
///
/// New entries are requested only while the primary is pending (a warm-cache
/// primary never touches its placeholders), but every entry the cache has
/// STARTED is requested again here until it settles, even once the primary (or
/// an earlier entry) has landed: a hot reload evicts its handle, and nothing
/// else would load it again. It would otherwise sit in `Sub.assets`' `total`
/// forever and hold the settled gate (`loaded + failed == total`) open.
pub fn resolve_while_pending<T: Send + 'static>(
    cache: &Arc<AssetCache>,
    pipeline: &Arc<super::BuiltAssetPipeline<T>>,
    primary: &AssetHandle<T>,
    while_pending: &[String],
) -> Arc<T> {
    match resolve_while_pending_state(cache, pipeline, primary, while_pending) {
        WhilePendingState::Loaded(asset) | WhilePendingState::Loading(Some(asset)) => asset,
        WhilePendingState::Loading(None) | WhilePendingState::Failed => primary.fallback(),
    }
}

/// Explicit state behind [`resolve_while_pending`]. Callers that hydrate
/// long-lived shell resources need to distinguish a loaded placeholder from
/// a loaded primary: the placeholder may be published, but the request must
/// remain active so the primary future keeps advancing.
#[derive(Clone, Debug, PartialEq)]
pub enum WhilePendingState<T> {
    Loading(Option<Arc<T>>),
    Loaded(Arc<T>),
    Failed,
}

pub fn resolve_while_pending_state<T: Send + 'static>(
    cache: &Arc<AssetCache>,
    pipeline: &Arc<super::BuiltAssetPipeline<T>>,
    primary: &AssetHandle<T>,
    while_pending: &[String],
) -> WhilePendingState<T> {
    let primary_state = primary.poll_state();
    let pending = matches!(primary_state, super::AssetPollState::Loading);
    let mut stand_in: Option<Arc<T>> = None;
    for locator in while_pending {
        if pending || cache.is_unsettled(locator) {
            let handle = cache.load_asset_with_pipeline(pipeline.clone(), locator);
            if let super::AssetPollState::Loaded(asset) = handle.poll_state() {
                if pending && stand_in.is_none() {
                    stand_in = Some(asset);
                }
            }
        }
    }
    match primary_state {
        super::AssetPollState::Loaded(asset) => WhilePendingState::Loaded(asset),
        super::AssetPollState::Failed => WhilePendingState::Failed,
        super::AssetPollState::Loading => WhilePendingState::Loading(stand_in),
    }
}

/// Whether a placeholder in `while_pending` was started and still needs
/// polling. Long-lived shell requests must remain registered until this is
/// false even after the primary settles, or `Sub.assets` can be stranded.
pub fn while_pending_chain_is_unsettled(
    cache: &AssetCache,
    while_pending: &[String],
) -> bool {
    while_pending
        .iter()
        .any(|locator| cache.is_unsettled(locator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetPollState;

    struct BytesLen;
    impl AssetPipeline<usize> for BytesLen {
        fn process(&self, bytes: Vec<u8>, _: &AssetCache, _: AssetPipelineContext) -> usize {
            bytes.len()
        }
        fn unloaded_asset(&self, _: AssetPipelineContext) -> usize {
            0
        }
    }

    fn temp_file(name: &str, contents: &[u8]) -> String {
        let path = std::env::temp_dir().join(format!(
            "functor-asset-progress-{}-{}",
            std::process::id(),
            name
        ));
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().to_string()
    }

    /// Drive a handle to settled the way the render loop does.
    fn settle<T>(handle: &AssetHandle<T>) {
        for _ in 0..100 {
            match handle.poll_state() {
                AssetPollState::Loading => {}
                _ => return,
            }
        }
        panic!("asset did not settle");
    }

    /// Where it ran, or a panic for the bytes `boom`.
    struct DecodedOn;
    impl AssetPipeline<Option<std::thread::ThreadId>> for DecodedOn {
        fn process(&self, bytes: Vec<u8>, _: &AssetCache, _: AssetPipelineContext) -> Option<std::thread::ThreadId> {
            assert!(bytes != b"boom", "a decoder that panics");
            Some(std::thread::current().id())
        }
        fn unloaded_asset(&self, _: AssetPipelineContext) -> Option<std::thread::ThreadId> {
            None
        }
    }

    /// Poll like a frame loop until the handle settles.
    fn wait<T>(handle: &AssetHandle<T>) -> AssetPollState<T> {
        for _ in 0..2000 {
            match handle.poll_state() {
                AssetPollState::Loading => std::thread::sleep(std::time::Duration::from_millis(1)),
                settled => return settled,
            }
        }
        panic!("asset did not settle");
    }

    /// Wait until `progress()` satisfies `done`. A worker publishes its result
    /// before counting it, so a settled poll can run ahead of the count.
    fn wait_progress(cache: &AssetCache, done: impl Fn(&AssetProgress) -> bool) {
        for _ in 0..2000 {
            if done(&cache.progress()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("progress never settled: {:?}", cache.progress());
    }

    #[test]
    fn a_background_cache_decodes_off_the_polling_thread() {
        let pipeline = super::super::build_pipeline(Box::new(DecodedOn));
        let here = std::thread::current().id();
        let inline = Arc::new(AssetCache::new());
        inline.replace_uploaded("a.bin", b"a".to_vec());
        let handle = inline.load_asset_with_pipeline(pipeline.clone(), "a.bin");
        assert!(matches!(handle.poll_state(), AssetPollState::Loaded(on) if *on == Some(here)));

        let background = Arc::new(AssetCache::new().decode_in_background());
        background.replace_uploaded("b.bin", b"b".to_vec());
        background.replace_uploaded("c.bin", b"boom".to_vec());
        let pipeline = super::super::build_pipeline(Box::new(DecodedOn));
        let handle = background.load_asset_with_pipeline(pipeline.clone(), "b.bin");
        assert!(matches!(wait(&handle), AssetPollState::Loaded(on) if on.is_some_and(|on| on != here)));
        wait_progress(&background, |p| p.loaded == 1);
        // An asset no longer drawn (its handle never polled again) settles too.
        background.replace_uploaded("e.bin", b"e".to_vec());
        // Polled once (the decode starts), then never again.
        let _ = background.load_asset_with_pipeline(pipeline.clone(), "e.bin").poll_state();
        wait_progress(&background, |p| p.loaded == 2);
        // A decoder that panics fails its load; the workers carry on.
        let crashed = background.load_asset_with_pipeline(pipeline.clone(), "c.bin");
        assert!(matches!(wait(&crashed), AssetPollState::Failed));
        wait_progress(&background, |p| p.failed.len() == 1);
        background.replace_uploaded("d.bin", b"d".to_vec());
        let after = background.load_asset_with_pipeline(pipeline, "d.bin");
        assert!(matches!(wait(&after), AssetPollState::Loaded(_)));
    }

    /// Once the cache reads settled, a poll sees the decoded value: a pass
    /// drawing the fallback then would be retained as up to date. A race, so
    /// it's tried many times.
    #[test]
    fn a_settled_background_load_polls_loaded() {
        let cache = Arc::new(AssetCache::new().decode_in_background());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        for i in 0..200 {
            let path = format!("s{i}.bin");
            cache.replace_uploaded(&path, b"s".to_vec());
            let handle = cache.load_asset_with_pipeline(pipeline.clone(), &path);
            let _ = handle.poll_state(); // starts the decode
            while cache.settled_revision().is_none() {
                std::hint::spin_loop();
            }
            assert!(
                matches!(handle.poll_state(), AssetPollState::Loaded(_)),
                "load {i}"
            );
        }
    }

    /// A path loading through two pipelines whose outcomes differ counts once,
    /// or `loaded + failed == total` never holds.
    #[test]
    fn a_path_loaded_and_failed_counts_as_loaded_in_either_order() {
        for failure_first in [true, false] {
            let cache = AssetCache::new();
            let generation = cache.start_progress("a.png");
            let error = "404".to_string();
            let mut outcomes = [Some(&error), None];
            if !failure_first {
                outcomes.reverse();
            }
            for outcome in outcomes {
                cache.count_decoded("a.png", generation, outcome);
            }
            let progress = cache.progress();
            assert_eq!((progress.loaded, progress.failed.len(), progress.total), (1, 0, 1));
        }
    }

    /// An evicted load isn't driven on: it would count the old bytes.
    #[test]
    fn an_evicted_load_is_no_longer_driven() {
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        let polled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = polled.clone();
        let load = async move {
            seen.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(Arc::new(1))
        };
        pipeline.cache("a.png", Arc::new(AssetHandle::new(load, Arc::new(0))));
        pipeline.evict("a.png");
        pipeline.drive_loads();
        assert!(!polled.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn progress_counts_loads_failures_and_evictions() {
        let cache = Arc::new(AssetCache::new());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        assert_eq!(cache.progress(), AssetProgress::default());

        // A real file loads: 1/1, no failures.
        let good = temp_file("good.bin", b"12345");
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), &good));
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 1));
        assert!(progress.failed.is_empty());

        // A missing file fails: 1/2 with the path in `failed`.
        let missing = "does/not/exist.bin";
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), missing));
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 2));
        assert_eq!(progress.failed.len(), 1);
        assert_eq!(progress.failed[0].0, missing);

        // Re-requesting settled assets never double-counts.
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), &good));
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 2));

        // Eviction (hot-reload) makes the path pending again...
        cache.evict(&good);
        pipeline.evict(&good);
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (0, 2));
        // ...until the reload settles.
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), &good));
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 2));

        let _ = std::fs::remove_file(&good);
    }

    #[test]
    fn version_key_drops_only_the_v_parameter() {
        assert_eq!(version_key("http://h/a.glb?v=7").as_deref(), Some("http://h/a.glb?"));
        assert_eq!(version_key("http://h/a.glb?id=3&v=7"), version_key("http://h/a.glb?v=8&id=3"));
        assert_ne!(version_key("http://h/a.glb?id=3&v=7"), version_key("http://h/a.glb?id=4&v=7"));
        assert_eq!(version_key("http://h/a.glb?id=3"), None);
        assert_eq!(version_key("http://h/a.glb"), None);
        assert_eq!(version_key("models/a.glb?v=7"), None, "not a URL");
        assert_eq!(version_key("file://a.glb?v=7"), None, "not fetched");
    }

    /// A cache holding `bytes` for each URL, as a finished fetch leaves it.
    fn fetched(urls: &[&str]) -> Arc<AssetCache> {
        let cache = Arc::new(AssetCache::new());
        for url in urls {
            cache.bytes_cache.lock().unwrap().insert(url.to_string(), Arc::new([1u8, 2].as_slice().into()));
        }
        cache
    }

    /// Request `url` and sweep, as one rendered view does.
    fn draw(cache: &Arc<AssetCache>, pipeline: &Arc<BuiltAssetPipeline<usize>>, url: &str) -> Vec<String> {
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), url));
        let released = cache.sweep_superseded();
        for path in &released {
            pipeline.evict(path);
        }
        released
    }

    /// The leak this fixes: a new `?v=` every second, each drawn for a while.
    #[test]
    fn polling_a_new_version_keeps_the_cache_flat() {
        let urls: Vec<String> = (1..=20).map(|v| format!("http://h/preview.glb?v={v}")).collect();
        let cache = fetched(&urls.iter().map(String::as_str).collect::<Vec<_>>());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        let mut released = Vec::new();
        for url in &urls {
            for _ in 0..=SUPERSEDED_AFTER_SWEEPS {
                released.extend(draw(&cache, &pipeline, url));
            }
            assert!(cache.loaded_paths().len() <= 20 - released.len());
            assert!(cache.progress().total <= 2, "{:?}", cache.progress());
        }
        assert_eq!(released, urls[..19], "every version but the newest, oldest first");
        assert_eq!(cache.loaded_paths(), vec![urls[19].clone()]);
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 1), "still settled");
    }

    #[test]
    fn a_version_is_kept_while_requested_newest_or_in_flight() {
        let (v1, v2, v3) = ("http://h/a.glb?v=1", "http://h/a.glb?v=2", "http://h/a.glb?v=3");
        let cache = fetched(&[v1, v2]);
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        // v2 is preloaded (requested once) while v1 goes on being drawn:
        // neither goes — v1 is requested, v2 is the newest.
        draw(&cache, &pipeline, v1);
        settle(&cache.load_asset_with_pipeline(pipeline.clone(), v2));
        for _ in 0..3 * SUPERSEDED_AFTER_SWEEPS {
            assert!(draw(&cache, &pipeline, v1).is_empty());
        }
        // A newer version still in flight supersedes nothing.
        pipeline.cache(
            v3,
            Arc::new(AssetHandle::new(std::future::pending::<Result<Arc<usize>, String>>(), Arc::new(0))),
        );
        cache.load_asset_with_pipeline(pipeline.clone(), v3);
        cache.progress.lock().unwrap().started.insert(v3.to_string(), 0);
        // The game switches to v2: v1 goes once it has gone unrequested.
        let mut released = Vec::new();
        for _ in 0..=SUPERSEDED_AFTER_SWEEPS {
            released.extend(draw(&cache, &pipeline, v2));
        }
        assert_eq!(released, [v1]);
        // v2 and the in-flight v3 stay, however long.
        for _ in 0..3 * SUPERSEDED_AFTER_SWEEPS {
            assert!(cache.sweep_superseded().is_empty());
        }
        assert!(cache.is_unsettled(v3));
        // Released, v1 is no placeholder left pending, and loads again if asked.
        assert!(!cache.is_unsettled(v1));
    }

    #[test]
    fn uploaded_bytes_replace_disk_loading_and_report_real_changes() {
        let cache = AssetCache::new();
        assert!(cache.replace_uploaded("textures/a.png", vec![1, 2, 3]));
        let first = cache.cached_bytes("textures/a.png").unwrap();
        assert!(!cache.replace_uploaded("textures/a.png", vec![1, 2, 3]));
        assert!(Arc::ptr_eq(&first, &cache.cached_bytes("textures/a.png").unwrap()));
        assert!(cache.replace_uploaded("textures/a.png", vec![4, 5]));
        assert_eq!(
            cache
                .bytes_cache
                .lock()
                .unwrap()
                .get("textures/a.png")
                .map(|bytes| bytes.to_vec()),
            Some(vec![4, 5])
        );
    }

    /// `File.bytes` on Quest: pushed files read back (hit, replaced, then
    /// deleted by a manifest); misses and non-uploaded bytes don't.
    #[test]
    fn project_reader_serves_uploads_only() {
        use crate::storage::{ProjectReadError, ProjectReader};
        let cache = AssetCache::new();
        let read = |path: &str| match cache.read(path) {
            Ok(bytes) => Ok(bytes.to_vec()),
            Err(ProjectReadError::Unreadable(e)) => Err(e),
            Err(ProjectReadError::Outside) => Err("outside".to_string()),
        };
        assert!(read("data/a.bin").is_err_and(|e| e.starts_with("not pushed to this device")));
        assert!(!cache.exists("data/a.bin"));

        cache.replace_uploaded("data/a.bin", vec![1, 2]);
        assert_eq!(read("data/a.bin"), Ok(vec![1, 2]));
        assert!(cache.exists("data/a.bin"));
        cache.replace_uploaded("data/a.bin", vec![3]);
        assert_eq!(read("data/a.bin"), Ok(vec![3]));

        cache.retain_uploaded(&HashSet::new());
        assert!(read("data/a.bin").is_err());
        assert!(!cache.exists("data/a.bin"));

        // Bytes cached by a renderer load aren't project files.
        cache
            .bytes_cache
            .lock()
            .unwrap()
            .insert("loaded.png".to_string(), Arc::new([9u8].as_slice().into()));
        assert!(read("loaded.png").is_err());
        assert!(!cache.exists("loaded.png"));
    }

    #[test]
    fn a_discarded_decode_cannot_settle_the_next_project() {
        let cache = AssetCache::new();
        let url = "https://example.org/glove.glb";
        let old = cache.start_progress(url);
        assert_eq!(cache.forget_unloaded_remote(), [url]);
        let new = cache.start_progress(url);
        cache.count_decoded(url, old, None);
        cache.count_decoded(url, old, Some(&"late failure".to_string()));
        assert_eq!(cache.settled_revision(), None);
        assert_eq!(cache.progress(), AssetProgress { total: 1, ..Default::default() });
        cache.count_decoded(url, new, None);
        assert_eq!(cache.progress().loaded, 1);
    }

    #[test]
    fn settled_revision_moves_with_every_load_and_eviction() {
        let cache = AssetCache::new();
        let start = cache.settled_revision().expect("nothing loading");
        let generation = cache.start_progress("a.png");
        assert_eq!(cache.settled_revision(), None, "a started load is unsettled");
        cache.count_decoded("a.png", generation, None);
        let loaded = cache.settled_revision().expect("settled");
        assert_ne!(loaded, start);
        // Eviction moves the revision; an evicted path no one requests again
        // (pending in `progress()` until then) doesn't hold it unsettled.
        // Reloaded, it settles at a NEW revision, so a pass drawn before the
        // reload is never mistaken for one after.
        cache.evict("a.png");
        let evicted = cache.settled_revision().expect("not requested again");
        assert!(evicted > loaded);
        let generation = cache.start_progress("a.png");
        assert_eq!(cache.settled_revision(), None, "re-requested: loading");
        cache.count_decoded("a.png", generation, None);
        let reloaded = cache.settled_revision().unwrap();
        assert!(reloaded > evicted);
        // Likewise new uploaded bytes no one draws.
        assert!(cache.replace_uploaded("a.png", vec![1]));
        assert!(cache.settled_revision().is_some_and(|r| r > reloaded));
    }

    #[test]
    fn uploaded_manifest_removes_deleted_assets_only() {
        let cache = AssetCache::new();
        cache.replace_uploaded("keep.glb", vec![1]);
        cache.replace_uploaded("delete.png", vec![2]);
        {
            let mut progress = cache.progress.lock().unwrap();
            progress.started.insert("delete.png".to_string(), 0);
            progress.loaded.insert("delete.png".to_string());
        }

        let current = HashSet::from(["keep.glb".to_string()]);
        assert_eq!(cache.retain_uploaded(&current), vec!["delete.png"]);
        let bytes = cache.bytes_cache.lock().unwrap();
        assert!(bytes.contains_key("keep.glb"));
        assert!(!bytes.contains_key("delete.png"));
        drop(bytes);
        assert_eq!(cache.progress(), AssetProgress::default());
    }

    /// `Asset.whilePending` resolution: the first LOADED chain entry stands
    /// in while the primary loads (failed entries skipped); a loaded primary
    /// wins outright; a FAILED primary keeps the fallback (a placeholder
    /// must not mask failure). Local reads settle on their first poll, so a
    /// genuinely-pending primary is a hand-built never-resolving handle.
    #[test]
    fn while_pending_resolves_placeholders_only_while_loading() {
        let cache = Arc::new(AssetCache::new());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));

        let pending_forever: AssetHandle<usize> = AssetHandle::new(
            std::future::pending::<Result<Arc<usize>, String>>(),
            Arc::new(0),
        );
        let placeholder = temp_file("wp-placeholder.bin", b"12");
        let real = temp_file("wp-real.bin", b"1234567");

        // Pending primary + a chain whose FIRST entry fails (missing file):
        // the failed entry is skipped and the loaded one stands in. The
        // resolve call itself requests the chain loads.
        let chain = vec!["wp/does-not-exist.bin".to_string(), placeholder.clone()];
        let shown = resolve_while_pending(&cache, &pipeline, &pending_forever, &chain);
        assert_eq!(*shown, 2, "loaded placeholder (2 bytes) stands in");

        // An empty chain on a pending primary keeps today's fallback.
        let shown = resolve_while_pending(&cache, &pipeline, &pending_forever, &[]);
        assert_eq!(*shown, 0, "no chain -> pipeline fallback");

        // A loaded primary wins even with a loaded placeholder available.
        let primary = cache.load_asset_with_pipeline(pipeline.clone(), &real);
        settle(&primary);
        let shown = resolve_while_pending(&cache, &pipeline, &primary, &chain);
        assert_eq!(*shown, 7, "loaded primary wins");

        // A FAILED primary falls back to the pipeline default (0), NOT the
        // placeholder — failure is not pending, and must stay visible.
        let failed = cache.load_asset_with_pipeline(pipeline.clone(), "wp/missing-primary.bin");
        settle(&failed);
        let shown = resolve_while_pending(&cache, &pipeline, &failed, &chain);
        assert_eq!(*shown, 0, "failed primary keeps the fallback");

        for f in [placeholder, real] {
            let _ = std::fs::remove_file(&f);
        }
    }

    #[test]
    fn while_pending_state_keeps_placeholder_requests_alive_until_primary_promotes() {
        use std::{cell::Cell, rc::Rc, task::Poll};

        let cache = Arc::new(AssetCache::new());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        let placeholder = temp_file("wp-promote-placeholder.bin", b"12");
        let polls = Rc::new(Cell::new(0));
        let primary = AssetHandle::new(
            futures::future::poll_fn({
                let polls = polls.clone();
                move |_| {
                    if polls.replace(polls.get() + 1) == 0 {
                        Poll::Pending
                    } else {
                        Poll::Ready(Ok(Arc::new(7)))
                    }
                }
            }),
            Arc::new(0),
        );

        let first = resolve_while_pending_state(
            &cache,
            &pipeline,
            &primary,
            std::slice::from_ref(&placeholder),
        );
        assert!(matches!(
            first,
            WhilePendingState::Loading(Some(value)) if *value == 2
        ));

        let second = resolve_while_pending_state(
            &cache,
            &pipeline,
            &primary,
            std::slice::from_ref(&placeholder),
        );
        assert!(matches!(
            second,
            WhilePendingState::Loaded(value) if *value == 7
        ));

        let _ = std::fs::remove_file(placeholder);
    }

    #[test]
    fn settled_primary_reports_a_still_pending_started_placeholder() {
        let cache = Arc::new(AssetCache::new());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));
        let real = temp_file("wp-settled-primary.bin", b"1234567");
        let primary = cache.load_asset_with_pipeline(pipeline.clone(), &real);
        settle(&primary);

        let pending = "wp/pending-placeholder.bin".to_string();
        cache
            .progress
            .lock()
            .unwrap()
            .started
            .insert(pending.clone(), 0);
        pipeline.cache(
            &pending,
            Arc::new(AssetHandle::new(
                std::future::pending::<Result<Arc<usize>, String>>(),
                Arc::new(0),
            )),
        );
        assert!(matches!(
            resolve_while_pending_state(
                &cache,
                &pipeline,
                &primary,
                std::slice::from_ref(&pending)
            ),
            WhilePendingState::Loaded(value) if *value == 7
        ));
        assert!(while_pending_chain_is_unsettled(
            &cache,
            std::slice::from_ref(&pending)
        ));

        let _ = std::fs::remove_file(real);
    }

    /// The cached-bytes branch must CACHE its handle like the cold path: a
    /// path whose bytes another pipeline loaded (preloaded as a model, then
    /// requested as a texture) must hand back one stable handle, not a fresh
    /// re-decoding handle per call.
    #[test]
    fn cached_bytes_branch_caches_the_handle() {
        let cache = Arc::new(AssetCache::new());
        let pipeline_a = super::super::build_pipeline(Box::new(BytesLen));
        let pipeline_b = super::super::build_pipeline(Box::new(BytesLen));
        let path = temp_file("cross-pipeline.bin", b"12345");

        // Pipeline A's cold load populates the bytes cache.
        settle(&cache.load_asset_with_pipeline(pipeline_a.clone(), &path));

        // Pipeline B's first request goes down the cached-bytes branch...
        let first = cache.load_asset_with_pipeline(pipeline_b.clone(), &path);
        // ...and a second request must return the SAME handle, not a fresh
        // re-decoding one.
        let second = cache.load_asset_with_pipeline(pipeline_b.clone(), &path);
        assert!(Arc::ptr_eq(&first, &second), "handle must be cached");
        settle(&first);
        assert_eq!(*first.get(), 5);

        let _ = std::fs::remove_file(&path);
    }

    /// Liveness: a STARTED chain entry keeps being driven to settled even
    /// once the primary has landed — an abandoned placeholder would sit in
    /// `Sub.assets`' total forever and hold the settled gate open. The
    /// synchronously-testable strand is hot-reload eviction: evicting an
    /// inactive placeholder leaves it started-but-not-loaded, and only the
    /// resolve call re-drives it.
    #[test]
    fn while_pending_drives_started_entries_to_settled() {
        let cache = Arc::new(AssetCache::new());
        let pipeline = super::super::build_pipeline(Box::new(BytesLen));

        let placeholder = temp_file("wp-live-placeholder.bin", b"12");
        let real = temp_file("wp-live-real.bin", b"1234567");
        let chain = vec![placeholder.clone()];

        // Pending primary requests + settles the placeholder (sync read).
        let pending_forever: AssetHandle<usize> = AssetHandle::new(
            std::future::pending::<Result<Arc<usize>, String>>(),
            Arc::new(0),
        );
        let _ = resolve_while_pending(&cache, &pipeline, &pending_forever, &chain);
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 1));

        // The primary lands; hot reload then evicts the (now inactive)
        // placeholder: started-but-unsettled — the strand.
        let primary = cache.load_asset_with_pipeline(pipeline.clone(), &real);
        settle(&primary);
        cache.evict(&placeholder);
        pipeline.evict(&placeholder);
        assert!(cache.is_unsettled(&placeholder));
        let progress = cache.progress();
        assert_eq!((progress.loaded, progress.total), (1, 2), "placeholder pending again");

        // The next resolve — primary LOADED, so no new placeholder is
        // NEEDED for display — still re-drives the started entry, and the
        // settled gate can fire again.
        let shown = resolve_while_pending(&cache, &pipeline, &primary, &chain);
        assert_eq!(*shown, 7, "primary still shown");
        let progress = cache.progress();
        assert_eq!(
            (progress.loaded, progress.total),
            (2, 2),
            "started placeholder driven back to settled"
        );
        assert!(!cache.is_unsettled(&placeholder));

        // An entry that was NEVER started is not requested once the primary
        // is loaded (placeholders stay lazy).
        let never = temp_file("wp-live-never.bin", b"123");
        let shown =
            resolve_while_pending(&cache, &pipeline, &primary, &[never.clone()]);
        assert_eq!(*shown, 7);
        let progress = cache.progress();
        assert_eq!(progress.total, 2, "never-needed placeholder never counted");

        for f in [placeholder, real, never] {
            let _ = std::fs::remove_file(&f);
        }
    }
}
