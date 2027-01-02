//! The headset's project files under `functor run vr`: what the host pushed,
//! plus files fetched from the host on demand (`external` prefixes, or
//! anything not pushed). A read the device can't satisfy is queued, never
//! waited on: the reader fails like a missing file, the host polls
//! `GET /project-files`, answers each request (`POST /project-files`), then
//! reloads the game once. Fetched files persist in app storage under the
//! host's version (size + mtime, or a zip entry's crc + size), so the next
//! session confirms them instead of resending. When one changes on the host,
//! `functor run vr` sends the new copy (or `missing`) unasked, then reloads.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::asset::AssetCache;
use crate::debug_protocol::{
    ProjectFileReply, ProjectFileRequest, ProjectFileRequests, ProjectFileStatus, ProjectSession,
};
use crate::storage::{ProjectReadError, ProjectReader};
use crate::push_cache::StagedAssets;

/// Requests queued at once; more wait for a later load.
const MAX_PENDING: usize = 256;
/// A host that polled this recently is taken to be fetching.
const HOST_FRESH: Duration = Duration::from_secs(5);
/// What the persisted store holds by default before evicting the least
/// recently used files.
pub const DEFAULT_STORE_BYTES: u64 = 1 << 30;

pub struct DeviceFiles {
    pushed: Arc<AssetCache>,
    /// Where fetched files persist (`None`: memory only).
    store: Option<PathBuf>,
    cap: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    session: Option<ProjectSession>,
    polled: Option<Instant>,
    /// Path → the version the device holds, if any, to confirm.
    pending: BTreeMap<String, Option<String>>,
    /// Fetched this session but not stored (no store, or over its cap).
    ready: HashMap<String, Arc<[u8]>>,
    /// Stored and confirmed this session (or fetched into the store).
    confirmed: HashSet<String>,
    /// Confirmed files' bytes while the game still holds them, so a reload
    /// shares them instead of reading the store again.
    held: HashMap<String, Weak<[u8]>>,
    /// The index changed since it was last saved.
    dirty: bool,
    /// The host doesn't have it either: its reason.
    missing: HashMap<String, String>,
    index: Index,
}

impl State {
    /// The host answered `path` this session (bytes, confirmed or missing).
    fn got(&self, path: &str) -> bool {
        self.confirmed.contains(path)
            || self.ready.contains_key(path)
            || self.missing.contains_key(path)
    }
}

/// `index.json` in the store.
#[derive(Default, Serialize, Deserialize)]
struct Index {
    next: u64,
    clock: u64,
    files: BTreeMap<String, Stored>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    version: String,
    len: u64,
    /// The blob's name in the store.
    file: String,
    /// `Index::clock` at last use, for eviction.
    used: u64,
}

/// Files visible only to a candidate load, including its top-level reads.
/// The renderer and running game keep their current files until commit.
pub struct Candidate {
    assets: StagedAssets,
    pub reader: Arc<DeviceFiles>,
}

impl Candidate {
    pub fn new(assets: StagedAssets, active: &DeviceFiles) -> Result<Self, String> {
        if assets.lifetime.upgrade().is_none() {
            return Err("project unloaded or superseded before asset delivery".into());
        }
        // One file proxy serves one session. A replacement must not intercept
        // the running project's requests, even if the replacement fails.
        if active.session().is_some_and(|s| s.id == assets.session) {
            return Err("a replacement needs a fresh session".into());
        }
        let pushed = Arc::new(AssetCache::new());
        for (path, bytes) in &assets.changed {
            pushed.replace_shared_upload(path, bytes.clone());
        }
        Ok(Self { assets, reader: Arc::new(DeviceFiles::new(pushed, None, 0)) })
    }

    pub fn session(&self) -> u64 {
        self.assets.session
    }

    pub fn start(&self, session: ProjectSession) -> Result<Arc<DeviceFiles>, String> {
        if self.session() != session.id {
            return Err("assets belong to another session".into());
        }
        // Claim at start, too. A newer sync can retire this candidate
        // between delivery to the shell and the load request.
        let _claim = self.assets.lifetime.upgrade().ok_or("superseded before load")?;
        self.reader.begin(Some(session));
        Ok(self.reader.clone())
    }

    pub fn commit(self, active: &DeviceFiles) -> Vec<String> {
        let mut current = active.lock();
        let mut next = self.reader.lock();
        // Keep the persistent store. Only requests and replies from the
        // successfully loaded game survive the switch.
        next.index = std::mem::take(&mut current.index);
        next.dirty = current.dirty;
        *current = std::mem::take(&mut *next);
        self.assets.install(&active.pushed)
    }
}

impl StagedAssets {
    fn install(self, cache: &AssetCache) -> Vec<String> {
        let mut evicted = cache.retain_uploaded(&self.paths);
        for (path, bytes) in self.changed {
            if cache.replace_shared_upload(&path, bytes) {
                evicted.push(path);
            }
        }
        evicted
    }
}

impl DeviceFiles {
    pub fn apply_edit(&self, assets: StagedAssets) -> Result<Vec<String>, String> {
        let state = self.lock();
        if assets.lifetime.upgrade().is_none() || !assets.live || state.session.as_ref().map(|s| s.id) != Some(assets.session) {
            return Err("asset edit belongs to another session".into());
        }
        Ok(assets.install(&self.pushed))
    }

    /// The load worker inherits this reader through the job system.
    pub fn during_load<T>(self: Arc<Self>, load: impl FnOnce() -> T) -> T {
        let _scope = crate::storage::scope_reader(Some(self));
        load()
    }

    /// `store` is created if missing; an unreadable index starts empty, and
    /// blobs it doesn't list (an interrupted write) are deleted.
    pub fn new(pushed: Arc<AssetCache>, store: Option<PathBuf>, cap: u64) -> DeviceFiles {
        let index: Index = store
            .as_ref()
            .and_then(|dir| std::fs::read(dir.join("index.json")).ok())
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default();
        if let Some(entries) = store.as_ref().and_then(|dir| std::fs::read_dir(dir).ok()) {
            let listed: HashSet<&str> = index.files.values().map(|s| s.file.as_str()).collect();
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name != "index.json" && !listed.contains(name.as_ref()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        DeviceFiles {
            pushed,
            store,
            cap,
            state: Mutex::new(State {
                index,
                ..State::default()
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn session(&self) -> Option<ProjectSession> {
        self.lock().session.clone()
    }

    /// A load, from a host session (`run vr`) or none (pushed files only).
    /// Another session forgets what the last one fetched, confirmed or ruled
    /// missing; the store stays. Whether it was another.
    pub fn begin(&self, session: Option<ProjectSession>) -> bool {
        let mut state = self.lock();
        let another = state.session != session;
        if another {
            state.pending.clear();
            state.ready.clear();
            state.confirmed.clear();
            state.held.clear();
            state.missing.clear();
        }
        state.session = session;
        another
    }

    /// A failed top-level file read needs the host to answer before retrying.
    pub fn has_pending_requests(&self) -> bool {
        !self.lock().pending.is_empty()
    }

    /// The entry-relative alias used by read() for a nested project's upload.
    pub fn entry_alias<'a>(&self, locator: &'a str) -> Option<&'a str> {
        let state = self.lock();
        let dir = &state.session.as_ref()?.entry_dir;
        locator.strip_prefix(dir.as_str()).filter(|_| !dir.is_empty())
    }

    /// `GET /project-files`; also marks the host as connected.
    pub fn requests(&self) -> ProjectFileRequests {
        let mut state = self.lock();
        state.polled = Some(Instant::now());
        self.save_index(&mut state);
        ProjectFileRequests {
            session: state.session.as_ref().map_or(0, |s| s.id),
            requests: state
                .pending
                .iter()
                .map(|(path, have)| ProjectFileRequest {
                    path: path.clone(),
                    have: have.clone(),
                })
                .collect(),
        }
    }

    /// `POST /project-files`: an answer to a request, or an update of a file
    /// the host answered this session. Returns a status line and, when new
    /// bytes are ready (or a held file is gone), the project-root locator
    /// whose decoded asset to evict.
    pub fn accept(&self, reply: ProjectFileReply) -> Result<(String, Option<String>), String> {
        let mut state = self.lock();
        let Some(session) = state.session.clone().filter(|s| s.id == reply.session) else {
            return Err(format!("stale reply for {} (another session)", reply.path));
        };
        // The host also sends changed copies of files it gave this session.
        let update = matches!(
            reply.status,
            ProjectFileStatus::Bytes { .. } | ProjectFileStatus::Missing { .. }
        ) && state.got(&reply.path);
        if !state.pending.contains_key(&reply.path) && !update {
            return Err(format!("{} wasn't requested", reply.path));
        }
        // A reply is the host at work, even when the last poll was a while ago.
        state.polled = Some(Instant::now());
        let path = reply.path;
        let locator = format!("{}{path}", session.entry_dir);
        match reply.status {
            ProjectFileStatus::Bytes { version, bytes } => {
                let len = bytes.len();
                let bytes: Arc<[u8]> = bytes.into();
                // Write the blob without holding the lock the game's reads take.
                let blob = self
                    .store
                    .as_ref()
                    .filter(|_| len as u64 <= self.cap)
                    .map(|dir| {
                        state.index.next += 1;
                        dir.join(format!("{}.bin", state.index.next))
                    });
                drop(state);
                let written = blob.filter(|blob| match write_atomically(blob, &bytes) {
                    Ok(()) => true,
                    Err(e) => {
                        log::warn!(
                            "couldn't keep {path} on the headset ({e}); it's in memory only"
                        );
                        false
                    }
                });
                let mut state = self.lock();
                let expected = state.pending.remove(&path).is_some() || state.got(&path);
                if state.session.as_ref().map(|s| s.id) != Some(session.id) || !expected {
                    if let Some(blob) = written {
                        let _ = std::fs::remove_file(blob);
                    }
                    return Err(format!("stale reply for {path} (another session)"));
                }
                // Stored files are read back on use, so memory holds only what
                // the game does.
                state.missing.remove(&path);
                match written {
                    Some(blob) => {
                        self.store_blob(&mut state, &path, &version, len as u64, blob);
                        state.ready.remove(&path);
                        state.held.insert(path.clone(), Arc::downgrade(&bytes));
                        state.confirmed.insert(path.clone());
                    }
                    None => {
                        state.ready.insert(path.clone(), bytes);
                    }
                }
                log::info!("proxied {path} ({len} bytes) from the host");
                Ok((format!("stored {path}"), Some(locator)))
            }
            ProjectFileStatus::Current { version } => {
                let have = state.pending.remove(&path).flatten();
                if have.as_ref() != Some(&version)
                    || state.index.files.get(&path).map(|s| &s.version) != Some(&version)
                {
                    // The stored copy changed or went away: ask for the bytes.
                    state.pending.insert(path.clone(), None);
                    return Ok((format!("refetching {path}"), None));
                }
                state.index.clock += 1;
                let clock = state.index.clock;
                if let Some(stored) = state.index.files.get_mut(&path) {
                    stored.used = clock;
                }
                state.dirty = true;
                state.confirmed.insert(path.clone());
                log::info!("{path} on the headset is current");
                Ok((format!("confirmed {path}"), Some(locator)))
            }
            ProjectFileStatus::Missing { message } => {
                state.pending.remove(&path);
                log::info!("the host has no {path}: {message}");
                // Gone on the host since: drop this session's copy too.
                let had = state.ready.remove(&path).is_some() | state.confirmed.remove(&path);
                state.held.remove(&path);
                state.missing.insert(path.clone(), message);
                Ok((format!("missing {path}"), had.then_some(locator)))
            }
        }
    }

    /// Index a written blob for `path`, replacing its old one and evicting
    /// least recently used files to stay under the cap.
    fn store_blob(&self, state: &mut State, path: &str, version: &str, len: u64, blob: PathBuf) {
        let Some(dir) = &self.store else { return };
        if let Some(old) = state.index.files.remove(path) {
            let _ = std::fs::remove_file(dir.join(old.file));
        }
        let mut total: u64 = state.index.files.values().map(|s| s.len).sum();
        while total + len > self.cap {
            let Some(oldest) = state
                .index
                .files
                .iter()
                .min_by_key(|(_, stored)| stored.used)
                .map(|(path, _)| path.clone())
            else {
                break;
            };
            let stored = state.index.files.remove(&oldest).expect("just found");
            total -= stored.len;
            let _ = std::fs::remove_file(dir.join(stored.file));
            state.confirmed.remove(&oldest);
            state.held.remove(&oldest);
        }
        state.index.clock += 1;
        let file = blob
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let used = state.index.clock;
        state.index.files.insert(
            path.to_string(),
            Stored {
                version: version.to_string(),
                len,
                file,
                used,
            },
        );
        state.dirty = true;
    }

    /// Save the index once per batch (each poll), not per file.
    fn save_index(&self, state: &mut State) {
        let Some(dir) = &self.store else { return };
        if !std::mem::take(&mut state.dirty) {
            return;
        }
        let json = serde_json::to_vec(&state.index).expect("the index serializes");
        if let Err(e) = write_atomically(&dir.join("index.json"), &json) {
            log::warn!("couldn't save the headset's file index ({e})");
        }
    }

    /// Queue `path` for the host (unless already queued, ruled missing, or
    /// over the cap) and say why it isn't here yet.
    fn miss(&self, state: &mut State, path: &str) -> String {
        if state.session.is_none() {
            return "not pushed to this device; paths are case-sensitive, and hidden or ignored \
files aren't pushed"
                .to_string();
        }
        if !state.pending.contains_key(path) {
            if state.pending.len() >= MAX_PENDING {
                return format!(
                    "not on the headset yet; {MAX_PENDING} files are already queued for \
`functor run vr`, so it's asked for after they arrive"
                );
            }
            let have = state.index.files.get(path).map(|s| s.version.clone());
            state.pending.insert(path.to_string(), have);
        }
        if state.polled.is_some_and(|at| at.elapsed() < HOST_FRESH) {
            "not on the headset yet — `functor run vr` is fetching it from your computer and \
reloads the game when it arrives"
                .to_string()
        } else {
            "not on the headset, and no `functor run vr` is connected to fetch it — restart it"
                .to_string()
        }
    }
}

/// Write `bytes` to `path` through a temp file, so a reader never sees half.
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

impl ProjectReader for DeviceFiles {
    fn pending(&self, path: &str) -> bool {
        self.lock().pending.contains_key(path)
    }

    /// What the renderer loads from, under the path it uses.
    fn peek(&self, path: &str) -> Option<Arc<[u8]>> {
        self.pushed.cached_bytes(path)
    }

    fn read(&self, path: &str) -> Result<Arc<[u8]>, ProjectReadError> {
        self.read_if_current(path, &|| true)
    }

    fn read_if_current(&self, path: &str, current: &dyn Fn() -> bool) -> Result<Arc<[u8]>, ProjectReadError> {
        let mut state = self.lock();
        // begin() takes the same lock. A retired job cannot ask a new host.
        if !current() {
            return Err(ProjectReadError::Unreadable("project changed".into()));
        }
        let entry_dir = state.session.as_ref().map_or("", |s| &s.entry_dir);
        let pushed = format!("{entry_dir}{path}");
        if self.pushed.exists(&pushed) {
            return self.pushed.read(&pushed);
        }
        if let Some(bytes) = state.ready.get(path) {
            return Ok(bytes.clone());
        }
        if let Some(message) = state.missing.get(path) {
            return Err(ProjectReadError::Unreadable(message.clone()));
        }
        if let Some(bytes) = state.held.get(path).and_then(Weak::upgrade) {
            return Ok(bytes);
        }
        // A confirmed stored copy, read outside the lock.
        let stored = state
            .confirmed
            .contains(path)
            .then(|| state.index.files.get(path).map(|s| s.file.clone()))
            .flatten();
        if let (Some(file), Some(dir)) = (stored, &self.store) {
            let session = state.session.as_ref().map(|s| s.id);
            drop(state);
            let read = std::fs::read(dir.join(&file));
            let mut state = self.lock();
            // A new session (or a refetch) in the meantime confirms afresh.
            let still = state.session.as_ref().map(|s| s.id) == session
                && state.index.files.get(path).is_some_and(|s| s.file == file);
            match read {
                Ok(bytes) => {
                    let bytes: Arc<[u8]> = bytes.into();
                    if still {
                        state.held.insert(path.to_string(), Arc::downgrade(&bytes));
                    }
                    return Ok(bytes);
                }
                Err(_) if still && current() => {
                    // Gone from the store: fetch it again.
                    state.confirmed.remove(path);
                    state.index.files.remove(path);
                    return Err(ProjectReadError::Unreadable(self.miss(&mut state, path)));
                }
                Err(e) => return Err(ProjectReadError::Unreadable(e.to_string())),
            }
        }
        Err(ProjectReadError::Unreadable(self.miss(&mut state, path)))
    }

    fn exists(&self, path: &str) -> bool {
        let mut state = self.lock();
        let entry_dir = state.session.as_ref().map_or("", |s| &s.entry_dir);
        if self.pushed.exists(&format!("{entry_dir}{path}"))
            || state.ready.contains_key(path)
            || state.confirmed.contains(path)
        {
            return true;
        }
        if !state.missing.contains_key(path) {
            self.miss(&mut state, path);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: u64, entry_dir: &str) -> ProjectSession {
        ProjectSession {
            id,
            entry_dir: entry_dir.to_string(),
        }
    }

    fn reply(session: u64, path: &str, status: ProjectFileStatus) -> ProjectFileReply {
        ProjectFileReply {
            session,
            path: path.to_string(),
            status,
        }
    }

    fn bytes(version: &str, data: &[u8]) -> ProjectFileStatus {
        ProjectFileStatus::Bytes {
            version: version.to_string(),
            bytes: data.to_vec(),
        }
    }

    fn read(files: &DeviceFiles, path: &str) -> Result<Vec<u8>, String> {
        match files.read(path) {
            Ok(bytes) => Ok(bytes.to_vec()),
            Err(ProjectReadError::Unreadable(e)) => Err(e),
            Err(ProjectReadError::Outside) => Err("outside".to_string()),
        }
    }

    fn paths(files: &DeviceFiles) -> Vec<(String, Option<String>)> {
        files
            .requests()
            .requests
            .into_iter()
            .map(|r| (r.path, r.have))
            .collect()
    }

    #[test]
    fn staged_projects_share_bytes_without_sharing_paths_or_pending_reads() {
        use crate::push_cache::{sha256_hex, Manifest, ManifestFile, PushCache};
        let dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(PushCache::new(dir.path().to_owned(), 1024));
        let file = |name: &str, data: &[u8]| ManifestFile {
            path: name.into(), size: data.len() as u64, hash: sha256_hex(data),
        };
        let a = || Manifest { files: vec![file("loop.wav", b"a"), file("copy.wav", b"a")] };
        let paths = || vec!["loop.wav".into(), "copy.wav".into()];
        let active = DeviceFiles::new(Arc::new(AssetCache::new()), None, 0);

        // One transfer covers two paths. A live edit cannot impersonate a new load.
        assert_eq!(cache.stage(cache.manifest_ticket(), 1, false, a()).unwrap().missing, [sha256_hex(b"a")]);
        assert!(cache.finish(cache.transfer(1), false, paths()).is_err());
        assert!(cache.upload(cache.transfer(1), "loop.wav", b"changed".to_vec()).is_err());
        cache.upload(cache.transfer(1), "loop.wav", b"a".to_vec()).unwrap();
        let first = Candidate::new(cache.finish(cache.transfer(1), false, paths()).unwrap(), &active).unwrap();
        first.start(session(1, "")).unwrap();
        assert!(Arc::ptr_eq(&first.assets.changed["loop.wav"], &first.assets.changed["copy.wav"]));
        first.commit(&active);
        cache.set_running(Some(1));

        assert!(read(&active, "pending").is_err());
        assert!(cache.stage(cache.manifest_ticket(), 1, false, a()).is_err());
        assert_eq!(active.requests().requests[0].path, "pending");

        // B has a different loop but reuses A's content under a third name.
        let b = Manifest { files: vec![file("loop.wav", b"b"), file("shared.wav", b"a")] };
        assert_eq!(cache.stage(cache.manifest_ticket(), 2, false, b).unwrap().missing, [sha256_hex(b"b")]);
        assert!(cache.upload(cache.transfer(1), "loop.wav", b"a".to_vec()).is_err());
        // A watcher starts a deletion while B is still uploading.
        cache.stage(cache.manifest_ticket(), 1, true, Manifest::default()).unwrap();
        cache.upload(cache.transfer(2), "loop.wav", b"b".to_vec()).unwrap();
        active.apply_edit(cache.finish(cache.transfer(1), true, paths()).unwrap()).unwrap();
        let next = Candidate::new(cache.finish(cache.transfer(2), false, vec!["loop.wav".into(), "shared.wav".into()]).unwrap(), &active).unwrap();
        let loading = next.start(session(2, "")).unwrap();
        let original = active.read("loop.wav").ok().unwrap();
        assert!(Arc::ptr_eq(&original, &loading.read("shared.wav").ok().unwrap()));
        assert!(!Arc::ptr_eq(&original, &loading.read("loop.wav").ok().unwrap()));
        assert_eq!(read(&loading, "loop.wav").unwrap(), b"b");
        assert!(read(&loading, "needed").is_err());
        assert_eq!(read(&active, "loop.wav").unwrap(), b"a");
        assert_eq!(active.requests().requests[0].path, "pending");
        active.accept(reply(1, "pending", bytes("v1", b"answer"))).unwrap();
        assert_eq!(read(&active, "pending").unwrap(), b"answer");
        assert_eq!(loading.requests().requests.len(), 1);
        assert!(next.start(session(3, "")).is_err());
        next.commit(&active);
        cache.set_running(Some(2));
        assert_eq!(read(&active, "loop.wav").unwrap(), b"b");
        assert!(!active.exists("copy.wav"));
        assert_eq!(active.requests().session, 2);

        // Returning to A transfers zero bytes. A late edit from B is rejected.
        assert!(cache.stage(cache.manifest_ticket(), 3, false, a()).unwrap().missing.is_empty());
        let again = Candidate::new(cache.finish(cache.transfer(3), false, paths()).unwrap(), &active).unwrap();
        let returning = again.start(session(3, "")).unwrap();
        assert!(Arc::ptr_eq(&original, &returning.read("copy.wav").ok().unwrap()));
        again.commit(&active);
        cache.set_running(Some(3));
        assert!(cache.stage(cache.manifest_ticket(), 2, true, Manifest::default()).is_err());
        assert_eq!(read(&active, "loop.wav").unwrap(), b"a");
        assert_eq!(read(&active, "copy.wav").unwrap(), b"a");
    }

    #[test]
    fn a_retired_sound_cannot_queue_a_read_on_the_next_host() {
        let cache = Arc::new(AssetCache::new());
        let files = DeviceFiles::new(cache.clone(), None, DEFAULT_STORE_BYTES);
        files.begin(Some(session(1, "")));
        let owner = Arc::new(());
        let ticket = Arc::downgrade(&owner);
        drop(owner);
        files.begin(Some(session(2, "")));
        let read = |live: &dyn Fn() -> bool| crate::audio::sound_bytes_if_current(&cache, Some(&files), "absent.wav", live);
        assert!(read(&|| ticket.strong_count() != 0).is_err());
        assert!(!files.has_pending_requests());
        assert!(read(&|| true).is_err());
        assert!(files.has_pending_requests());
    }

    #[test]
    fn sounds_use_exact_uploads_then_entry_relative_files() {
        let pushed = Arc::new(AssetCache::new());
        let files = DeviceFiles::new(pushed.clone(), None, DEFAULT_STORE_BYTES);
        files.begin(Some(session(42, "src/")));
        let sound = |path| crate::audio::sound_bytes(&pushed, Some(&files), path).unwrap();
        pushed.replace_uploaded("shot.wav", vec![1]);
        assert_eq!(sound("shot.wav"), vec![1]);
        pushed.replace_uploaded("src/shot.wav", vec![2]);
        assert_eq!(sound("shot.wav"), vec![1]);
        assert_eq!(sound("src/shot.wav"), vec![2]);
        pushed.replace_uploaded("src/loop.wav", vec![3]);
        assert_eq!(sound("loop.wav"), vec![3]);
        assert!(!files.has_pending_requests());
    }

    /// Without a host session it's the pushed files only, as before.
    #[test]
    fn without_a_session_only_pushed_files_read() {
        let pushed = Arc::new(AssetCache::new());
        pushed.replace_uploaded("data/a.bin", vec![1]);
        let files = DeviceFiles::new(pushed, None, DEFAULT_STORE_BYTES);
        assert_eq!(read(&files, "data/a.bin"), Ok(vec![1]));
        assert!(read(&files, "ss2/x.bin")
            .unwrap_err()
            .starts_with("not pushed"));
        assert!(!files.exists("ss2/x.bin"));
        assert_eq!(files.requests().requests, vec![]);
    }

    /// Paths start at the entry's folder; a miss is queued (never waited
    /// on) and the host's bytes then read, persisted, with the locator to
    /// evict.
    #[test]
    fn misses_are_queued_and_fetched_bytes_read() {
        let store = tempfile::tempdir().unwrap();
        let pushed = Arc::new(AssetCache::new());
        pushed.replace_uploaded("src/data.bin", vec![1]);
        let files = DeviceFiles::new(pushed, Some(store.path().into()), DEFAULT_STORE_BYTES);
        files.begin(Some(session(7, "src/")));
        assert_eq!(files.entry_alias("src/data.bin"), Some("data.bin"));
        assert_eq!(files.entry_alias("other/data.bin"), None);
        assert_eq!(read(&files, "data.bin"), Ok(vec![1]));

        let err = read(&files, "ss2/a.bin").unwrap_err();
        assert!(files.pending("ss2/a.bin"));
        assert!(err.contains("no `functor run vr` is connected"), "{err}");
        assert!(!files.exists("ss2/b.bin"));
        assert_eq!(
            paths(&files),
            [
                ("ss2/a.bin".to_string(), None),
                ("ss2/b.bin".to_string(), None)
            ]
        );
        // Polled: the host is fetching.
        let err = read(&files, "ss2/a.bin").unwrap_err();
        assert!(err.contains("is fetching it"), "{err}");

        let accepted = files.accept(reply(7, "ss2/a.bin", bytes("v1", b"abc")));
        assert_eq!(
            accepted,
            Ok((
                "stored ss2/a.bin".to_string(),
                Some("src/ss2/a.bin".to_string())
            ))
        );
        assert_eq!(read(&files, "ss2/a.bin"), Ok(b"abc".to_vec()));
        assert!(files.exists("ss2/a.bin"));
        assert_eq!(paths(&files), [("ss2/b.bin".to_string(), None)]);
        assert!(store.path().join("index.json").is_file());
    }

    /// Replies for another session, or for paths nobody asked for, are
    /// refused; "missing" sticks for the session without re-asking.
    #[test]
    fn stale_unrequested_and_missing_replies() {
        let files = DeviceFiles::new(Arc::new(AssetCache::new()), None, DEFAULT_STORE_BYTES);
        files.begin(Some(session(1, "")));
        assert!(read(&files, "ss2/a.bin").is_err());
        let stale = files.accept(reply(2, "ss2/a.bin", bytes("v", b"x")));
        assert!(stale.unwrap_err().contains("another session"));
        let unasked = files.accept(reply(1, "ss2/other.bin", bytes("v", b"x")));
        assert!(unasked.unwrap_err().contains("wasn't requested"));

        let missing = ProjectFileStatus::Missing {
            message: "ss2/ isn't mapped".to_string(),
        };
        assert!(files.accept(reply(1, "ss2/a.bin", missing)).is_ok());
        assert_eq!(
            read(&files, "ss2/a.bin"),
            Err("ss2/ isn't mapped".to_string())
        );
        assert!(!files.exists("ss2/a.bin"));
        assert_eq!(paths(&files), []);

        // A new session asks again.
        files.begin(Some(session(2, "")));
        assert!(read(&files, "ss2/a.bin").is_err());
        assert_eq!(paths(&files), [("ss2/a.bin".to_string(), None)]);
    }

    /// Peeking takes the renderer's path, whatever folder the entry is in,
    /// and never asks the host for a file.
    #[test]
    fn a_peek_answers_only_from_memory() {
        let pushed = Arc::new(AssetCache::new());
        pushed.replace_uploaded("models/a.glb", b"abc".to_vec());
        let files = DeviceFiles::new(pushed, None, DEFAULT_STORE_BYTES);
        files.begin(Some(session(1, "src/")));
        assert_eq!(files.peek("models/a.glb").as_deref(), Some(&b"abc"[..]));
        assert_eq!(files.peek("models/b.glb"), None);
        assert_eq!(paths(&files), []);
    }

    /// After an app restart the store survives: the next session offers the
    /// stored version and the host confirms it instead of resending; a
    /// changed version is fetched again.
    #[test]
    fn stored_files_are_confirmed_across_restarts() {
        let store = tempfile::tempdir().unwrap();
        let open = || {
            DeviceFiles::new(
                Arc::new(AssetCache::new()),
                Some(store.path().into()),
                DEFAULT_STORE_BYTES,
            )
        };
        let files = open();
        files.begin(Some(session(1, "")));
        let _ = read(&files, "ss2/a.bin");
        let _ = read(&files, "ss2/b.bin");
        files
            .accept(reply(1, "ss2/a.bin", bytes("v1", b"abc")))
            .unwrap();
        files
            .accept(reply(1, "ss2/b.bin", bytes("v1", b"old")))
            .unwrap();
        files.requests(); // the next poll saves the index
        drop(files);

        let files = open();
        files.begin(Some(session(2, "")));
        assert!(
            !files.exists("ss2/a.bin"),
            "unconfirmed until the host says so"
        );
        let _ = read(&files, "ss2/b.bin");
        assert_eq!(
            paths(&files),
            [
                ("ss2/a.bin".to_string(), Some("v1".to_string())),
                ("ss2/b.bin".to_string(), Some("v1".to_string()))
            ]
        );
        let current = ProjectFileStatus::Current {
            version: "v1".to_string(),
        };
        assert_eq!(
            files.accept(reply(2, "ss2/a.bin", current)).map(|(s, _)| s),
            Ok("confirmed ss2/a.bin".to_string())
        );
        assert_eq!(read(&files, "ss2/a.bin"), Ok(b"abc".to_vec()));
        // b changed on the host: new bytes replace the stored copy.
        files
            .accept(reply(2, "ss2/b.bin", bytes("v2", b"new")))
            .unwrap();
        assert_eq!(read(&files, "ss2/b.bin"), Ok(b"new".to_vec()));
        // A "current" for a version the device doesn't hold refetches.
        files.begin(Some(session(3, "")));
        let _ = read(&files, "ss2/a.bin");
        let stale = ProjectFileStatus::Current {
            version: "v0".to_string(),
        };
        files.accept(reply(3, "ss2/a.bin", stale)).unwrap();
        assert_eq!(paths(&files), [("ss2/a.bin".to_string(), None)]);

        // A blob the index doesn't list (killed before the save) is cleaned up.
        std::fs::write(store.path().join("99.bin"), b"orphan").unwrap();
        drop(files);
        drop(open());
        assert!(!store.path().join("99.bin").exists());
    }

    /// The host may send a changed copy of a file it gave this session, or
    /// say it's gone, unasked; anything else unasked is still refused.
    #[test]
    fn the_host_updates_files_it_gave_this_session() {
        let store = tempfile::tempdir().unwrap();
        let files = DeviceFiles::new(
            Arc::new(AssetCache::new()),
            Some(store.path().into()),
            DEFAULT_STORE_BYTES,
        );
        files.begin(Some(session(1, "")));
        let _ = read(&files, "ss2/a.bin");
        files
            .accept(reply(1, "ss2/a.bin", bytes("v1", b"one")))
            .unwrap();
        let held = files.read("ss2/a.bin").ok().unwrap();

        let updated = files.accept(reply(1, "ss2/a.bin", bytes("v2", b"two")));
        assert_eq!(
            updated,
            Ok(("stored ss2/a.bin".into(), Some("ss2/a.bin".into())))
        );
        assert_eq!(read(&files, "ss2/a.bin"), Ok(b"two".to_vec()));
        assert_eq!(&*held, b"one", "the old copy stays valid while held");

        let gone = ProjectFileStatus::Missing {
            message: "deleted".into(),
        };
        let gone = files.accept(reply(1, "ss2/a.bin", gone));
        assert_eq!(
            gone,
            Ok(("missing ss2/a.bin".into(), Some("ss2/a.bin".into())))
        );
        assert_eq!(read(&files, "ss2/a.bin"), Err("deleted".to_string()));
        assert!(!files.exists("ss2/a.bin"));
        files
            .accept(reply(1, "ss2/a.bin", bytes("v3", b"three")))
            .unwrap();
        assert_eq!(read(&files, "ss2/a.bin"), Ok(b"three".to_vec()));
        assert_eq!(paths(&files), []);

        let current = ProjectFileStatus::Current {
            version: "v3".into(),
        };
        let unasked = files.accept(reply(1, "ss2/a.bin", current));
        assert!(unasked.unwrap_err().contains("wasn't requested"));
        let unasked = files.accept(reply(1, "ss2/b.bin", bytes("v", b"x")));
        assert!(unasked.unwrap_err().contains("wasn't requested"));
        files.begin(Some(session(2, "")));
        let stale = files.accept(reply(2, "ss2/a.bin", bytes("v4", b"four")));
        assert!(
            stale.unwrap_err().contains("wasn't requested"),
            "a new session starts over"
        );
    }

    /// Over the cap, the least recently used files go first.
    #[test]
    fn the_store_evicts_least_recently_used_files() {
        let store = tempfile::tempdir().unwrap();
        let files = DeviceFiles::new(Arc::new(AssetCache::new()), Some(store.path().into()), 5);
        files.begin(Some(session(1, "")));
        for path in ["a.bin", "b.bin", "c.bin"] {
            let _ = read(&files, path);
        }
        files.accept(reply(1, "a.bin", bytes("v", b"aa"))).unwrap();
        files.accept(reply(1, "b.bin", bytes("v", b"bb"))).unwrap();
        files.accept(reply(1, "c.bin", bytes("v", b"cc"))).unwrap();
        files.requests();
        let state = files.lock();
        let stored: Vec<&String> = state.index.files.keys().collect();
        assert_eq!(stored, ["b.bin", "c.bin"]);
        let blobs = std::fs::read_dir(store.path()).unwrap().count();
        assert_eq!(blobs, 3, "two blobs and the index");
        // Evicted means asked for again, not kept in memory.
        drop(state);
        assert!(read(&files, "a.bin").is_err());
        assert_eq!(paths(&files), [("a.bin".to_string(), None)]);
    }

    /// Stored files aren't kept in memory once the game lets go: the next
    /// read comes from the store. A load without a host forgets the session.
    #[test]
    fn memory_holds_only_what_the_game_holds() {
        let store = tempfile::tempdir().unwrap();
        let files = DeviceFiles::new(
            Arc::new(AssetCache::new()),
            Some(store.path().into()),
            DEFAULT_STORE_BYTES,
        );
        files.begin(Some(session(1, "")));
        let _ = read(&files, "a.bin");
        files.accept(reply(1, "a.bin", bytes("v", b"abc"))).unwrap();
        let held = files.read("a.bin").ok().unwrap();
        assert!(
            Arc::ptr_eq(&held, &files.read("a.bin").ok().unwrap()),
            "shared while held"
        );
        drop(held);
        assert!(files.lock().held["a.bin"].upgrade().is_none(), "released");
        assert_eq!(read(&files, "a.bin"), Ok(b"abc".to_vec()), "from the store");

        files.begin(None);
        assert!(read(&files, "a.bin").unwrap_err().starts_with("not pushed"));
        assert_eq!(files.requests().session, 0);
    }
}
