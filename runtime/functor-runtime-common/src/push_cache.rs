//! The pushed-file cache: project files a host has sent, kept on the device
//! by content hash so a file it already holds is not sent again — across
//! pushes, launches and projects. A push names its files and their hashes
//! first (`POST /push-manifest`); the device installs those it holds and
//! answers with the hashes it lacks; only those are uploaded, and each is
//! checked against its hash before it is kept (on a writer thread: the
//! upload does not wait for it).
//!
//! One file per entry, named by its sha256, written to a temporary name and
//! renamed: an interrupted write leaves no entry. The least recently used
//! entries go when the cache passes its cap.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::SystemTime;

use crate::asset::SharedBytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What the cache holds by default before evicting.
pub const DEFAULT_CAP_BYTES: u64 = 2 << 30;

/// One file of a push: `POST /push-manifest`'s body is `{"files": [...]}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    /// Project-relative, as `/reload-asset` names it.
    pub path: String,
    pub size: u64,
    /// Lowercase hex sha256 of its bytes.
    pub hash: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub files: Vec<ManifestFile>,
}

/// `POST /push-manifest`'s answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestAnswer {
    /// The hashes the device lacks: upload the files that have them.
    pub missing: Vec<String>,
}

/// Lowercase hex sha256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_hash(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One in-flight manifest. A path is private to the push, while identical
/// bytes can be shared by any path in any project.
struct Stage {
    progress: crate::load_status::Transfer,
    identity: Arc<()>,
    live: bool,
    session: u64,
    files: HashMap<String, (String, u64)>,
    blobs: HashMap<String, SharedBytes>,
    // A superseded manifest takes its partial envelope with it.
    #[cfg(not(target_arch = "wasm32"))]
    partial: Option<crate::debug_http::Upload>,
}

impl Stage {
    fn owns(&self, transfer: &Weak<()>) -> bool {
        transfer.as_ptr() == Arc::as_ptr(&self.identity)
    }
}

/// All changed files plus the complete set of paths to keep.
#[derive(Debug)]
pub struct StagedAssets {
    // A completed batch may still be queued on the way to the Quest loop.
    pub(crate) lifetime: Weak<()>,
    // Hold the watcher slot through application or a dropped request.
    _live: Option<Arc<()>>,
    pub session: u64,
    pub live: bool,
    pub paths: HashSet<String>,
    pub changed: HashMap<String, SharedBytes>,
}

impl PushCache {
    // Claim the load before checking its candidate. A competing sync must
    // fail before it retires the ticket needed to retry a missing file.
    #[must_use]
    pub fn hold_replacements(&self) -> Arc<()> {
        self.replacements.lock().unwrap().loading.clone()
    }

    pub fn set_running(&self, session: Option<u64>) {
        let mut pushes = self.staged.lock().unwrap();
        let mut running = self.running.lock().unwrap();
        // Discard a retired watcher's partial data, keeping any distinct
        // replacement. An explicit unload ends every transfer.
        pushes.retain(|s| session.is_some() && Some(s.session) != *running && Some(s.session) != session);
        self.retire_progress(&pushes);
        if *running != session {
            self.manifests.lock().unwrap().applying = Weak::new();
        }
        *running = session;
        if session.is_none() {
            *self.lifetime.lock().unwrap() = Arc::new(());
            self.replacements.lock().unwrap().latest = None;
        }
        self.end();
        #[cfg(not(target_arch = "wasm32"))]
        crate::debug_http::clear_legacy_push();
    }

    // Keep legacy admission and mutation together. Never wait for a
    // frame-thread response while holding this guard.
    pub(crate) fn legacy_guard(&self, ticket: &Weak<()>) -> Option<std::sync::MutexGuard<'_, Option<u64>>> {
        let guard = self.running.lock().unwrap();
        (guard.is_none() && ticket.ptr_eq(&self.lifetime())).then_some(guard)
    }

    pub fn running(&self) -> Option<u64> {
        *self.running.lock().unwrap()
    }

    /// Snapshot before reading an HTTP body. An unload invalidates manifests,
    /// and replacing a manifest invalidates every part and sync it admitted.
    pub fn lifetime(&self) -> Weak<()> {
        Arc::downgrade(&self.lifetime.lock().unwrap())
    }

    // Order manifests before reading their bodies. A slow listener must
    // not evict a replacement already accepted on the other listener.
    pub fn manifest_ticket(&self) -> (Weak<()>, u64) {
        let mut order = self.manifests.lock().unwrap();
        order.issued += 1;
        (self.lifetime(), order.issued)
    }

    pub fn transfer(&self, session: u64) -> Weak<()> {
        self.staged.lock().unwrap().iter().find(|s| s.session == session)
            .map(|s| Arc::downgrade(&s.identity)).unwrap_or_default()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_partial<T, E>(
        &self,
        transfer: &Weak<()>,
        append: impl FnOnce(&mut Option<crate::debug_http::Upload>, &dyn Fn(&str, u64, bool) -> bool) -> Result<T, E>,
    ) -> Option<Result<T, E>> {
        let mut pushes = self.staged.lock().unwrap();
        let index = pushes.iter().position(|s| s.owns(transfer))?;
        let stage = &mut pushes[index];

        let accepts = |path: &str, size: u64, replacing: bool| {
            stage.files.get(path).is_some_and(|(hash, expected)| {
                *expected == size && (!replacing || !stage.blobs.contains_key(hash))
            })
        };
        let result = append(&mut stage.partial, &accepts);
        let missing = stage.partial.as_ref()
            .and_then(|p| p.path().ok().flatten())
            .and_then(|path| stage.files.get(path))
            .is_some_and(|(hash, _)| !stage.blobs.contains_key(hash));
        if result.is_ok() && missing {
            pushes[index..].rotate_left(1);
            self.publish_progress(&pushes);
        }
        Some(result)
    }

    // The frame loop reads a small snapshot without waiting on a multipart copy.
    pub fn progress(&self) -> Option<crate::load_status::Transfer> {
        *self.progress.lock().unwrap()
    }

    pub(crate) fn legacy_activity(&self) {
        *self.progress.lock().unwrap() = None;
    }

    // A rejected envelope has already consumed the buffered parts.
    // Leave any more recent transfer on screen.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn rejected_upload(&self, transfer: &Weak<()>) {
        let pushes = self.staged.lock().unwrap();
        let mut shown = self.progress.lock().unwrap();
        if pushes.iter().any(|s| s.owns(transfer) && s.partial.is_none()
            && shown.is_some_and(|p| p.sequence == s.progress.sequence)) {
            *shown = None;
        }
    }

    // Finishing one upload is not activity on a stalled sibling.
    fn retire_progress(&self, pushes: &[Stage]) {
        let mut shown = self.progress.lock().unwrap();
        if shown.is_some_and(|p| !pushes.iter().any(|s| s.progress.sequence == p.sequence)) {
            *shown = None;
        }
    }

    fn publish_progress(&self, pushes: &[Stage]) {
        *self.progress.lock().unwrap() = pushes.last().map(|stage| {
            let mut progress = stage.progress;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(part) = &stage.partial {
                if let Some((hash, _)) = part.path().ok().flatten().and_then(|path| stage.files.get(path)) {
                    if !stage.blobs.contains_key(hash) {
                        progress.bytes += part.payload_bytes();
                    }
                }
            }
            progress
        });
    }

    fn resident(&self, hash: &str) -> Option<SharedBytes> {
        self.resident.lock().unwrap().get(hash).and_then(Weak::upgrade)
    }

    // Two listeners can finish the same content concurrently. Recheck
    // under the lock after reading disk or verifying an upload.
    fn share(&self, hash: &str, bytes: Vec<u8>) -> SharedBytes {
        let mut pool = self.resident.lock().unwrap();
        if let Some(existing) = pool.get(hash).and_then(Weak::upgrade) {
            return existing;
        }
        let shared = Arc::new(Arc::from(bytes));
        pool.insert(hash.to_owned(), Arc::downgrade(&shared));
        shared
    }

    pub fn stage(&self, (lifetime, sequence): (Weak<()>, u64), session: u64, live: bool, manifest: Manifest) -> Result<ManifestAnswer, String> {
        // A rapid project switch can reuse uploads still queued for disk.
        self.settle();
        self.resident.lock().unwrap().retain(|_, bytes| bytes.strong_count() != 0);
        let mut stage = Stage {
            progress: crate::load_status::Transfer {
                sequence, files: 0, bytes: 0,
                total: crate::load_status::Push { files: 0, bytes: 0, held_bytes: 0, from_manifest: true },
            },
            identity: Arc::new(()), live, session, files: HashMap::new(), blobs: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            partial: None,
        };
        let mut missing = Vec::new();
        let mut sizes = HashMap::new();
        for file in manifest.files {
            if !is_hash(&file.hash) || stage.files.insert(file.path, (file.hash.clone(), file.size)).is_some() {
                return Err("invalid hash or duplicate asset path".into());
            }
            if let Some(size) = sizes.insert(file.hash.clone(), file.size) {
                if size != file.size {
                    return Err("inconsistent sizes for shared content".into());
                }
                continue;
            }
            let bytes = self.resident(&file.hash).or_else(|| {
                let bytes = self.get(&file.hash, file.size)?;
                // Do not let a damaged disk entry shadow a valid upload.
                (sha256_hex(&bytes) == file.hash).then(|| self.share(&file.hash, bytes))
            });
            if let Some(bytes) = bytes {
                if bytes.len() as u64 != file.size {
                    return Err("inconsistent size for resident asset".into());
                }
                stage.progress.total.held_bytes = stage.progress.total.held_bytes.saturating_add(file.size);
                stage.blobs.insert(file.hash, bytes);
            } else {
                stage.progress.total.files += 1;
                stage.progress.total.bytes = stage.progress.total.bytes.checked_add(file.size).ok_or("manifest too large")?;
                missing.push(file.hash);
            }
        }
        let mut pushes = self.staged.lock().unwrap();
        // Reserve one slot for the running watcher. A replacement may
        // supersede an abandoned replacement, never the watcher's push.
        let running = self.running();
        // Ownership can change while the listener reads the body or disk.
        if !lifetime.ptr_eq(&self.lifetime()) {
            return Err("project unloaded during manifest".into());
        }
        if live != (Some(session) == running) {
            return Err("stale edit or replacement needs a fresh session".into());
        }
        {
            let mut order = self.manifests.lock().unwrap();
            if live && order.applying.strong_count() != 0 {
                return Err("previous live edit is still being applied".into());
            }
            let last = if live { &mut order.live } else { &mut order.replacement };
            if sequence <= *last {
                return Err("superseded asset manifest".into());
            }
            *last = sequence;
        }
        pushes.retain(|s| s.session != session && (Some(session) == running || Some(s.session) == running));
        pushes.push(stage);
        self.publish_progress(&pushes);
        Ok(ManifestAnswer { missing })
    }

    pub fn upload(self: &Arc<Self>, transfer: Weak<()>, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        // Hash off the frame thread, before either the live project or the
        // persistent cache can see bytes changed since the manifest.
        let hash = sha256_hex(&bytes);
        let mut guard = self.staged.lock().unwrap();
        let index = guard.iter().position(|s| s.owns(&transfer)).ok_or("stale upload")?;
        let stage = &mut guard[index];
        if !matches!(stage.files.get(path), Some((expected, size)) if expected == &hash && *size == bytes.len() as u64) {
            return Err(format!("unexpected asset or content changed during push: {path}"));
        }
        if stage.blobs.contains_key(&hash) {
            return Ok(());
        }
        let bytes = self.share(&hash, bytes);
        stage.blobs.insert(hash.clone(), bytes.clone());
        stage.progress.files += 1;
        stage.progress.bytes += bytes.len() as u64;
        guard[index..].rotate_left(1);
        self.publish_progress(&guard);
        drop(guard);
        let cache = self.clone();
        self.later(Box::new(move || {
            if let Err(error) = cache.write_verified(&hash, &bytes) {
                log::warn!("push cache: {error}");
            }
        }));
        Ok(())
    }

    pub fn finish(&self, transfer: Weak<()>, live: bool, paths: Vec<String>) -> Result<StagedAssets, String> {
        let mut guard = self.staged.lock().unwrap();
        let stage = guard.iter().find(|s| s.owns(&transfer)).ok_or("stale manifest")?;
        let session = stage.session;
        if stage.live != live || live != (self.running() == Some(session)) {
            return Err("stale asset manifest".into());
        }
        let paths: HashSet<_> = paths.into_iter().collect();
        if (!live && paths.len() != stage.files.len()) || !stage.files.keys().all(|p| paths.contains(p)) {
            return Err("asset manifest changed during push".into());
        }
        let mut changed = HashMap::new();
        for (path, (hash, _)) in &stage.files {
            let bytes = stage.blobs.get(hash).ok_or_else(|| format!("missing upload for {path}"))?;
            changed.insert(path.clone(), bytes.clone());
        }
        // A later complete replacement supersedes even a batch waiting
        // for delivery on the other listener. Live edits are incremental.
        let _live = live.then(|| stage.identity.clone());
        let lifetime = if live {
            self.manifests.lock().unwrap().applying = transfer;
            self.lifetime()
        } else {
            let mut replacements = self.replacements.lock().unwrap();
            if Arc::strong_count(&replacements.loading) > 1 {
                return Err("a project is loading".into());
            }
            replacements.latest = Some(stage.identity.clone());
            transfer
        };
        guard.retain(|s| s.session != session);
        self.retire_progress(&guard);
        Ok(StagedAssets { lifetime, _live, session, live, paths, changed })
    }
}

#[derive(Default)]
struct ManifestOrder {
    issued: u64,
    replacement: u64,
    live: u64,
    applying: Weak<()>,
}

#[derive(Default)]
struct Replacements {
    latest: Option<Arc<()>>,
    loading: Arc<()>,
}

pub struct PushCache {
    resident: Mutex<HashMap<String, Weak<Arc<[u8]>>>>,
    manifests: Mutex<ManifestOrder>,
    progress: Mutex<Option<crate::load_status::Transfer>>,
    dir: PathBuf,
    cap: u64,
    running: Mutex<Option<u64>>,
    lifetime: Mutex<Arc<()>>,
    replacements: Mutex<Replacements>,
    staged: Mutex<Vec<Stage>>,
    /// Path → hash for a legacy push.
    expected: Mutex<HashMap<String, String>>,
    writer: Mutex<Option<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>>,
    /// Bytes held, once counted.
    held: Mutex<Option<u64>>,
}

impl PushCache {
    pub fn new(dir: PathBuf, cap: u64) -> PushCache {
        PushCache {
            dir, cap,
            resident: Mutex::default(),
            manifests: Mutex::default(),
            progress: Mutex::default(),
            running: Mutex::new(None),
            lifetime: Mutex::new(Arc::new(())),
            replacements: Mutex::default(),
            staged: Mutex::new(Vec::new()),
            expected: Mutex::new(HashMap::new()),
            writer: Mutex::new(None),
            held: Mutex::new(None),
        }
    }

    fn entry(&self, hash: &str) -> Option<PathBuf> {
        is_hash(hash).then(|| self.dir.join(hash))
    }

    /// The bytes with `hash`, marking them used; `None` when not held (or
    /// its file is not the size the push says: a truncated entry). Trusted
    /// by size: entries are written whole and checked then, not re-hashed.
    pub fn get(&self, hash: &str, size: u64) -> Option<Vec<u8>> {
        let path = self.entry(hash)?;
        let bytes = std::fs::read(&path).ok()?;
        if bytes.len() as u64 != size {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        // Best effort: an entry not touched is only evicted sooner.
        if let Ok(file) = std::fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    /// Keep `bytes` under `hash`. Refused, with nothing written, unless they
    /// hash to it.
    pub fn put(&self, hash: &str, bytes: &[u8]) -> Result<(), String> {
        let actual = sha256_hex(bytes);
        if actual != hash {
            return Err(format!("the file hashes to {actual}, not the {hash} its push named"));
        }
        self.write_verified(hash, bytes)
    }

    fn write_verified(&self, hash: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.entry(hash).ok_or_else(|| format!("not a sha256: {hash:?}"))?;
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.dir)?;
            let partial = self.dir.join(format!("{hash}.partial"));
            std::fs::write(&partial, bytes)?;
            std::fs::rename(&partial, &path)
        };
        write().map_err(|e| format!("could not cache the file: {e}"))?;
        // Listing the cache costs a stat per entry: only once it may be over.
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let now = match *held {
            Some(before) => before + bytes.len() as u64,
            None => self.size(),
        };
        *held = Some(if now > self.cap { self.evict(hash) } else { now });
        Ok(())
    }

    /// Entries as `(path, bytes, last used)`; partial writes are dropped.
    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let Ok(dir) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        dir.flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !entry.file_name().to_str().is_some_and(is_hash) {
                    let _ = std::fs::remove_file(&path);
                    return None;
                }
                let meta = entry.metadata().ok()?;
                Some((path, meta.len(), meta.modified().ok()?))
            })
            .collect()
    }

    /// Bytes held.
    pub fn size(&self) -> u64 {
        self.entries().iter().map(|(_, len, _)| len).sum()
    }

    /// Drop the least recently used entries until the cache fits its cap,
    /// never `keep` (the one just written). The bytes left.
    pub(crate) fn evict(&self, keep: &str) -> u64 {
        let mut entries = self.entries();
        let mut held: u64 = entries.iter().map(|(_, len, _)| len).sum();
        entries.sort_by_key(|(_, _, used)| *used);
        for (path, len, _) in entries {
            if held <= self.cap {
                break;
            }
            if path.file_name().and_then(|name| name.to_str()) == Some(keep) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                held -= len;
            }
        }
        held
    }

    /// Forget everything held, once the writes queued before it are done;
    /// the bytes freed.
    pub fn clear(self: &Arc<Self>) -> u64 {
        let (done, freed) = std::sync::mpsc::channel();
        let cache = self.clone();
        self.later(Box::new(move || {
            let bytes = cache.size();
            let _ = std::fs::remove_dir_all(&cache.dir);
            *cache.held.lock().unwrap_or_else(|e| e.into_inner()) = Some(0);
            let _ = done.send(bytes);
        }));
        self.expected.lock().unwrap_or_else(|e| e.into_inner()).clear();
        freed.recv().unwrap_or(0)
    }

    /// Whether an entry of `size` bytes is held under `hash`.
    fn holds(&self, hash: &str, size: u64) -> bool {
        let len = self.entry(hash).and_then(|path| std::fs::metadata(path).ok()).map(|meta| meta.len());
        len == Some(size)
    }

    /// Begin a push of `manifest` (one at a time per device): the files
    /// held, to install with [`Self::get`], and the hashes to ask for. Its
    /// uploads are then checked ([`Self::accept_later`]).
    pub fn begin(&self, manifest: &Manifest) -> (Vec<ManifestFile>, ManifestAnswer) {
        let mut held = Vec::new();
        let mut missing = Vec::new();
        let mut asked = HashSet::new();
        let mut expected = HashMap::new();
        for file in &manifest.files {
            expected.insert(file.path.clone(), file.hash.clone());
            if self.holds(&file.hash, file.size) {
                held.push(file.clone());
            } else if asked.insert(file.hash.clone()) {
                missing.push(file.hash.clone());
            }
        }
        *self.expected.lock().unwrap_or_else(|e| e.into_inner()) = expected;
        (held, ManifestAnswer { missing })
    }

    /// An upload of `path` arrived: keep it when the push in flight named
    /// it and it hashes to what was named (else it is logged). Off the
    /// caller's thread: hashing and writing a large file takes seconds on a
    /// device, which the upload need not wait for.
    pub fn accept_later(self: &Arc<Self>, path: &str, bytes: &[u8]) {
        let hash = self.expected.lock().unwrap_or_else(|e| e.into_inner()).get(path).cloned();
        // Unnamed (a sender without manifests): not cached.
        let Some(hash) = hash else { return };
        let (cache, path, bytes) = (self.clone(), path.to_string(), bytes.to_vec());
        self.later(Box::new(move || {
            if let Err(error) = cache.put(&hash, &bytes) {
                log::warn!("push cache: {path}: {error}");
            }
        }));
    }

    /// Wait for every [`Self::accept_later`] so far.
    pub fn settle(&self) {
        let (done, settled) = std::sync::mpsc::channel();
        self.later(Box::new(move || {
            let _ = done.send(());
        }));
        let _ = settled.recv();
    }

    /// Run `work` on the cache's writer thread (started on first use), in order.
    fn later(&self, work: Box<dyn FnOnce() + Send>) {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if writer.is_none() {
            let (queue, work) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
            let spawned = std::thread::Builder::new().name("functor-push-cache".to_string()).spawn(move || {
                crate::jobs::lower_priority();
                for work in work {
                    work();
                }
            });
            *writer = spawned.is_ok().then_some(queue);
        }
        // Without a writer the file is not cached: it is sent again next time.
        if let Some(queue) = writer.as_ref() {
            let _ = queue.send(work);
        }
    }

    /// The push ended (`/sync-assets`).
    pub fn end(&self) {
        self.expected.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

static INSTALLED: RwLock<Option<Arc<PushCache>>> = RwLock::new(None);

/// Keep pushed files under `dir` (a device shell with app storage).
pub fn install(dir: &Path, cap: u64) {
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(PushCache::new(dir.to_path_buf(), cap)));
}

/// This process's cache, when its shell installed one.
pub fn installed() -> Option<Arc<PushCache>> {
    INSTALLED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, bytes: &[u8]) -> ManifestFile {
        ManifestFile { path: path.into(), size: bytes.len() as u64, hash: sha256_hex(bytes) }
    }

    fn cache(dir: &Path, cap: u64) -> Arc<PushCache> {
        Arc::new(PushCache::new(dir.to_path_buf(), cap))
    }

    /// What a push of `manifest` finds: the paths held, and the hashes asked for.
    fn push(cache: &PushCache, manifest: &Manifest) -> (Vec<String>, Vec<String>) {
        let (held, answer) = cache.begin(manifest);
        (held.into_iter().map(|file| file.path).collect(), answer.missing)
    }

    #[test]
    fn overlapping_uploads_share_one_allocation_until_both_retire() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), 1024);
        cache.set_running(Some(1));
        let hash = sha256_hex(b"fish");
        std::fs::write(dir.path().join(&hash), b"bad!").unwrap();
        for id in [1, 2] {
            let manifest = Manifest { files: vec![file("a", b"fish")] };
            let answer = cache.stage(cache.manifest_ticket(), id, id == 1, manifest).unwrap();
            assert_eq!(answer.missing, [hash.clone()]);
        }
        let upload = |id| {
            cache.upload(cache.transfer(id), "a", b"fish".to_vec()).unwrap();
            cache.finish(cache.transfer(id), id == 1, vec!["a".into()]).unwrap()
        };
        let a = upload(1);
        let b = upload(2);
        assert!(Arc::ptr_eq(&a.changed["a"], &b.changed["a"]));
        cache.settle();
        drop(a);
        assert!(cache.resident(&hash).is_some());
        drop(b);
        assert!(cache.resident(&hash).is_none());
    }

    #[test]
    fn a_push_asks_only_for_what_the_cache_lacks() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(&dir.path().join("push"), 1 << 20);
        let (fish, game, edited) = (b"fish".as_slice(), b"let init = 0".as_slice(), b"let init = 1".as_slice());
        let manifest = Manifest { files: vec![file("fish.glb", fish), file("copy/fish.glb", fish), file("game.fun", game)] };
        // Nothing held: both hashes asked for, the shared one once.
        assert_eq!(push(&cache, &manifest), (vec![], vec![sha256_hex(fish), sha256_hex(game)]));
        cache.accept_later("fish.glb", fish);
        cache.accept_later("game.fun", game);
        // An upload the push did not name is not kept.
        cache.accept_later("stray.bin", b"stray");
        cache.settle();
        assert_eq!(cache.size(), (fish.len() + game.len()) as u64);
        cache.end();

        // The same project again: everything installs from the cache.
        let (held, missing) = push(&cache, &manifest);
        assert!(missing.is_empty());
        assert_eq!(held, ["fish.glb", "copy/fish.glb", "game.fun"]);
        assert_eq!(cache.get(&sha256_hex(fish), 4).as_deref(), Some(fish));

        // A one-line edit, and another project with the same model: one file to send.
        let other = Manifest { files: vec![file("models/shark.glb", fish), file("game.fun", edited)] };
        assert_eq!(push(&cache, &other), (vec!["models/shark.glb".to_string()], vec![sha256_hex(edited)]));
    }

    #[test]
    fn a_file_is_kept_only_when_it_hashes_to_what_the_push_named() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), 1 << 20);
        let whole = b"the whole file".as_slice();
        let manifest = Manifest { files: vec![file("a.bin", whole)] };
        let asked = vec![sha256_hex(whole)];
        cache.begin(&manifest);
        // Cut short, or other bytes: not kept, and nothing is left behind.
        cache.accept_later("a.bin", &whole[..5]);
        cache.settle();
        assert_eq!(cache.size(), 0);
        assert_eq!(push(&cache, &manifest).1, asked, "still asked for: the push resumes");
        assert!(cache.put(&asked[0], b"other bytes").unwrap_err().contains("hashes to"));
        // A write that never finished is not an entry.
        std::fs::write(dir.path().join(format!("{}.partial", asked[0])), b"the wh").unwrap();
        assert_eq!(push(&cache, &manifest).1, asked);
        cache.accept_later("a.bin", whole);
        cache.settle();
        assert!(push(&cache, &manifest).1.is_empty());
        // An entry truncated behind the cache's back is asked for again, not served.
        std::fs::write(dir.path().join(&asked[0]), b"the wh").unwrap();
        assert_eq!(push(&cache, &manifest), (vec![], asked.clone()));
        assert!(cache.get(&asked[0], whole.len() as u64).is_none());
        assert!(cache.put("../escape", b"x").is_err());
    }

    #[test]
    fn the_least_recently_used_go_first_and_clear_empties_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), 25);
        let blobs: Vec<Vec<u8>> = (0..3u8).map(|n| vec![n; 10]).collect();
        let hashes: Vec<String> = blobs.iter().map(|blob| sha256_hex(blob)).collect();
        let age = |hash: &str, secs: u64| {
            let file = std::fs::File::options().write(true).open(dir.path().join(hash)).unwrap();
            file.set_modified(SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
        };
        cache.put(&hashes[0], &blobs[0]).unwrap();
        cache.put(&hashes[1], &blobs[1]).unwrap();
        age(&hashes[0], 100);
        age(&hashes[1], 200);
        // Using the older one makes it the newer.
        assert!(cache.get(&hashes[1], 10).is_some());
        cache.put(&hashes[2], &blobs[2]).unwrap();
        assert!(cache.get(&hashes[0], 10).is_none(), "evicted: least recently used");
        assert!(cache.get(&hashes[1], 10).is_some() && cache.get(&hashes[2], 10).is_some());
        assert_eq!(cache.size(), 20);
        // One file over the whole cap is still kept (it was just sent).
        let big = vec![9u8; 40];
        cache.put(&sha256_hex(&big), &big).unwrap();
        assert_eq!(cache.size(), 40);
        // A clear waits for what was being written, then nothing is held.
        cache.begin(&Manifest { files: vec![file("late.bin", b"late")] });
        cache.accept_later("late.bin", b"late");
        assert_eq!(cache.clear(), 4, "the write landed (evicting the big one) before the clear");
        assert_eq!(cache.size(), 0);
        cache.put(&hashes[0], &blobs[0]).unwrap();
        assert_eq!(cache.size(), 10);
    }
}
