//! Durable local save slots — the store behind `Persistence.save` / `Persistence.load`.
//!
//! A slot is a named blob of PLAIN DATA (the same structural codec
//! `Effect.sendMsg` uses: [`crate::functor_lang_prelude::EffectValue`] as
//! canonical JSON), so what a game persists is exactly what can cross a wire
//! or land in the effect log — no closures, no host handles.
//!
//! Two backends, one API:
//!
//! - **native** — `<project>/.functor/saves/<slot>.json`, written atomically
//!   (a per-process temp file in the same directory, then rename) so a reader
//!   never sees a half-written slot. The project root is declared by the
//!   producer at load ([`set_project_root`]); until then it falls back to the
//!   process's working directory — which is the project directory for
//!   `functor run native` (the CLI chdirs), but NOT for the embedded producer
//!   on Quest, where saves are not yet wired to a writable app directory.
//! - **wasm** — one `localStorage` key per slot, scoped by the page path AND
//!   the entry the page booted (`functor:save:<pathname>|<entry>:<slot>`):
//!   the site serves every game from one `player.html`, so the page alone
//!   would make all of them share an `"autosave"`.
//!
//! The store is process-global (one root, one page) because a process runs
//! one game. Two producers in one process would share it — the same
//! constraint the physics world and the audio queue already carry.
//!
//! Slot keys are restricted to a safe charset ([`validate_slot`]) — a slot is
//! a NAME, never a path, so `../` can never escape the saves directory.

/// The longest accepted slot key. Long enough for any human-authored slot
/// name (`"autosave"`, `"profile-2"`), short enough to stay a filename on
/// every filesystem.
pub const MAX_SLOT_LEN: usize = 64;

/// Windows reserved device names: `con.json` still resolves to the console
/// device there, so a slot named `con` would write nowhere on that platform
/// while working everywhere else. Refuse them on every platform, so a game
/// cannot be portable-by-accident.
const RESERVED_SLOTS: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Accept a slot key, or teach why it was refused. The charset is
/// deliberately narrow — letters, digits, `_` and `-` — so a slot cannot
/// carry a path separator, a `..`, a drive letter, or a leading dot: the key
/// is a name the store places, never a path the game chooses.
///
/// Note that slots are case-SENSITIVE in `localStorage` but not on a
/// case-insensitive filesystem (macOS, Windows), so `"Save"` and `"save"` are
/// one slot natively and two on the web. Pick one casing per game.
pub fn validate_slot(slot: &str) -> Result<(), String> {
    if slot.is_empty() {
        return Err("slot key must not be empty — name the slot, e.g. \"autosave\"".to_string());
    }
    if slot.len() > MAX_SLOT_LEN {
        return Err(format!(
            "slot key is too long ({} chars, max {MAX_SLOT_LEN}) — name the slot, \
e.g. \"autosave\"",
            slot.len()
        ));
    }
    if let Some(bad) = slot
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '-'))
    {
        return Err(format!(
            "slot key {slot:?} contains {bad:?} — a slot is a NAME, not a path: use \
letters, digits, '_' or '-' (e.g. \"autosave\", \"profile-2\")"
        ));
    }
    if RESERVED_SLOTS.contains(&slot.to_ascii_lowercase().as_str()) {
        return Err(format!(
            "slot key {slot:?} is a reserved device name on Windows — pick another \
name (e.g. \"autosave\")"
        ));
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use once_cell::sync::Lazy;

    /// The project directory saves live under. Declared by the producer at
    /// load; `None` means "the working directory" (the embedded native
    /// producer runs from pushed sources and has no directory of its own).
    static ROOT: Lazy<Mutex<Option<PathBuf>>> = Lazy::new(|| Mutex::new(None));

    /// Point the store at a project — its saves land in
    /// `<project>/.functor/saves`. The producers name a project by either its
    /// DIRECTORY or its entry FILE (both are valid `functor run` inputs), so
    /// a file path is normalized to its containing directory here rather than
    /// at each call site.
    pub fn set_project_root(root: PathBuf) {
        let root = if root.extension().is_some() && !root.is_dir() {
            root.parent()
                .map(|dir| dir.to_path_buf())
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            root
        };
        *ROOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(root);
    }

    /// The running project's directory (the working directory until a
    /// producer declares one) — saves, and project files like fonts.
    pub fn project_dir() -> PathBuf {
        ROOT.lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }

    /// `<project>/.functor/saves` — the directory holding every slot file.
    pub fn saves_dir() -> PathBuf {
        project_dir().join(".functor").join("saves")
    }

    /// The on-disk file for a slot. Callers validate the key first (see
    /// [`super::validate_slot`]), so this join cannot escape the directory —
    /// which is why it stays private to the backend.
    fn slot_path(slot: &str) -> PathBuf {
        saves_dir().join(format!("{slot}.json"))
    }

    /// Write a slot ATOMICALLY: a temp file beside the target, flushed, then
    /// renamed over it. A crash (or a full disk) leaves the previous save
    /// readable instead of a half-written one.
    ///
    /// The temp name is unique per process AND per call (the `io` disk
    /// cache's rule, one step further): two `functor` processes on one project
    /// — a game plus an MCP session, a `run` plus a debug client — must not
    /// interleave into one shared temp, and `create_new` refuses to follow a
    /// pre-existing file or symlink at that path.
    pub fn write_slot(slot: &str, text: &str) -> Result<(), String> {
        use std::io::Write;
        super::validate_slot(slot)?;
        let path = slot_path(slot);
        let dir = saves_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tmp = dir.join(format!(
            "{slot}.{}-{}.tmp",
            std::process::id(),
            NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let write = || -> Result<(), String> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
            file.write_all(text.as_bytes())
                .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
            // Deliberately NO `fsync`: this runs inline on the frame thread
            // (a game may autosave on a timer), and the property being bought
            // is that a READER never sees a half-written slot — which the
            // rename alone gives. Surviving a power cut mid-write is not
            // promised, and the crate's other atomic write (`io::cache_write`)
            // makes the same trade.
            drop(file);
            std::fs::rename(&tmp, &path)
                .map_err(|e| format!("could not replace {}: {e}", path.display()))
        };
        let result = write();
        if result.is_err() {
            // Never leave a stray temp behind for a later `create_new` to trip on.
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    /// Read a slot's text, or `None` when the slot has never been written.
    /// An unreadable file is an error (the caller reports it and answers
    /// `Option.None`, so a broken save never kills a running game).
    pub fn read_slot(slot: &str) -> Result<Option<String>, String> {
        super::validate_slot(slot)?;
        let path = slot_path(slot);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("could not read {}: {e}", path.display())),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    /// Every slot lives under one prefix, scoped by the PROJECT: the page's
    /// path plus the entry the page booted (`window.__functorLangGamePath` —
    /// the wasm counterpart of `--game-path`, which every host page sets).
    /// The page alone is not enough: the site's player serves many games from
    /// one `player.html`, and they must not share an `"autosave"`. The entry
    /// path is stable across edits (a source hash would not be), so a save
    /// survives hot-pushed source.
    fn storage_key(slot: &str) -> String {
        let page = web_sys::window()
            .and_then(|w| w.location().pathname().ok())
            .unwrap_or_default();
        let entry = web_sys::window()
            .and_then(|w| {
                js_sys::Reflect::get(&w, &wasm_bindgen::JsValue::from_str("__functorLangGamePath"))
                    .ok()
            })
            .and_then(|value| value.as_string())
            .unwrap_or_default();
        // A `data:` entry is a whole inline program (the docs' "try it"
        // buttons) — it is neither stable nor short, so those share one
        // scratch scope instead of minting a key per edit.
        let entry = if entry.starts_with("data:") {
            "inline"
        } else {
            entry
                .char_indices()
                .nth(128)
                .map_or(entry.as_str(), |(byte, _)| &entry[..byte])
        };
        format!("functor:save:{page}|{entry}:{slot}")
    }

    fn local_storage() -> Result<web_sys::Storage, String> {
        web_sys::window()
            .ok_or_else(|| "no window".to_string())?
            .local_storage()
            .map_err(|_| "localStorage is unavailable (blocked by the browser?)".to_string())?
            .ok_or_else(|| "localStorage is unavailable".to_string())
    }

    /// Write a slot. `localStorage` is already atomic per key — a set either
    /// lands whole or raises (a quota error, which is reported like a failed
    /// disk write on native).
    pub fn write_slot(slot: &str, text: &str) -> Result<(), String> {
        super::validate_slot(slot)?;
        local_storage()?
            .set_item(&storage_key(slot), text)
            .map_err(|_| "localStorage write failed (quota exceeded?)".to_string())
    }

    /// Read a slot's text, or `None` when the key has never been written.
    pub fn read_slot(slot: &str) -> Result<Option<String>, String> {
        super::validate_slot(slot)?;
        local_storage()?
            .get_item(&storage_key(slot))
            .map_err(|_| "localStorage read failed".to_string())
    }
}

pub use backend::{read_slot, write_slot};

#[cfg(not(target_arch = "wasm32"))]
pub use backend::{project_dir, set_project_root};

/// How this platform reads project files (`File.bytes`, `Typeface.file`).
/// Paths arrive passing `validate_project_asset_path` (`File.*` paths are
/// stricter: `functor_lang_prelude::path`). Desktop reads the
/// project directory; the Quest shell installs its pushed-file cache.
pub trait ProjectReader: Send + Sync {
    /// A failed read can be waiting for a host reply.
    fn pending(&self, _path: &str) -> bool {
        false
    }

    fn read(&self, path: &str) -> Result<std::sync::Arc<[u8]>, ProjectReadError>;
    /// A background job may expire while waiting for a host reader's lock.
    /// Readers that queue requests check this before touching the queue.
    fn read_if_current(&self, path: &str, _current: &dyn Fn() -> bool) -> Result<std::sync::Arc<[u8]>, ProjectReadError> {
        self.read(path)
    }
    /// Without reading the file.
    fn exists(&self, path: &str) -> bool;
    /// A renderer path's bytes if at hand; unlike [`Self::read`], never asks
    /// another machine for them.
    fn peek(&self, path: &str) -> Option<std::sync::Arc<[u8]>> {
        self.read(path).ok()
    }
    /// What changes when the file does (size + mtime on disk, crc + size in
    /// a zip); `None` when it's missing (or this reader doesn't track
    /// versions), an error when it can't tell right now (an archive mid-write).
    fn version(&self, _path: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

pub enum ProjectReadError {
    /// The path resolves outside the project (a symlink).
    Outside,
    /// Missing or unreadable; the reason.
    Unreadable(String),
}

static PROJECT_READER: std::sync::RwLock<Option<std::sync::Arc<dyn ProjectReader>>> =
    std::sync::RwLock::new(None);

/// Replace the platform's default project reader (see [`project_reader`]);
/// `None` restores the default.
pub fn set_project_reader(reader: Option<std::sync::Arc<dyn ProjectReader>>) {
    *PROJECT_READER.write().unwrap_or_else(|e| e.into_inner()) = reader;
}

thread_local! {
    /// The reader of the job running on this thread ([`scope_reader`]).
    static SCOPED_READER: std::cell::RefCell<Option<Option<std::sync::Arc<dyn ProjectReader>>>> =
        const { std::cell::RefCell::new(None) };
}

/// While alive, [`project_reader`] on this thread answers `reader`: a job
/// reads its producer's project, not the process's.
pub(crate) struct ScopedReader(Option<Option<std::sync::Arc<dyn ProjectReader>>>);

pub(crate) fn scope_reader(reader: Option<std::sync::Arc<dyn ProjectReader>>) -> ScopedReader {
    ScopedReader(SCOPED_READER.with(|scoped| scoped.replace(Some(reader))))
}

impl Drop for ScopedReader {
    fn drop(&mut self) {
        SCOPED_READER.with(|scoped| *scoped.borrow_mut() = self.0.take());
    }
}

/// The installed reader, else the platform default: the project directory on
/// desktop, none on the web or Quest until a shell installs one. A job sees
/// its own ([`scope_reader`]).
pub fn project_reader() -> Option<std::sync::Arc<dyn ProjectReader>> {
    if let Some(scoped) = SCOPED_READER.with(|scoped| scoped.borrow().clone()) {
        return scoped;
    }
    let installed = PROJECT_READER
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    let installed = installed.or_else(|| Some(std::sync::Arc::new(ProjectDirReader(project_dir()))));
    installed
}

/// Reads [`project_dir`] as of when it was made (see [`read_confined`]), so
/// a job holding it keeps reading its producer's project.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub(crate) struct ProjectDirReader(pub(crate) std::path::PathBuf);

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
impl ProjectReader for ProjectDirReader {
    fn read(&self, path: &str) -> Result<std::sync::Arc<[u8]>, ProjectReadError> {
        read_confined(&self.0, path)
    }
    fn exists(&self, path: &str) -> bool {
        is_file_confined(&self.0, path)
    }
    fn version(&self, path: &str) -> Result<Option<String>, String> {
        Ok(version_confined(&self.0, path))
    }
}

/// `root/path`, resolving symlinks so none reaches outside `root`.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub fn resolve_confined(
    root: &std::path::Path,
    path: &str,
) -> Result<std::path::PathBuf, ProjectReadError> {
    let unreadable = |e: std::io::Error| ProjectReadError::Unreadable(e.to_string());
    let root = std::fs::canonicalize(root).map_err(unreadable)?;
    let full = std::fs::canonicalize(root.join(path)).map_err(unreadable)?;
    if full.starts_with(&root) {
        Ok(full)
    } else {
        Err(ProjectReadError::Outside)
    }
}

/// The file at `root/path`; symlinks may not resolve outside `root`.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub fn read_confined(
    root: &std::path::Path,
    path: &str,
) -> Result<std::sync::Arc<[u8]>, ProjectReadError> {
    std::fs::read(resolve_confined(root, path)?)
        .map(Into::into)
        .map_err(|e| ProjectReadError::Unreadable(e.to_string()))
}

/// Whether [`read_confined`] would find a file, without reading it.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub fn is_file_confined(root: &std::path::Path, path: &str) -> bool {
    resolve_confined(root, path).is_ok_and(|full| full.is_file())
}

/// [`ProjectReader::version`] of the file at `root/path`: `"size:mtime_ns"`.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub fn version_confined(root: &std::path::Path, path: &str) -> Option<String> {
    let meta = std::fs::metadata(resolve_confined(root, path).ok()?).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!("{}:{}", meta.len(), mtime.as_nanos()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
use backend::saves_dir;

/// Serializes tests that point the (process-global) native store at a
/// throwaway directory — `Persistence.save`/`load` tests live in the prelude too.
#[cfg(test)]
pub(crate) static SAVE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// A slot key is a NAME: traversal, separators, and empties are refused
    /// at the door, with a message that teaches the shape.
    #[test]
    fn slot_keys_are_names_not_paths() {
        for ok in ["autosave", "profile-2", "SLOT_9", "a"] {
            assert!(validate_slot(ok).is_ok(), "{ok} should be a valid slot");
        }
        for bad in ["", "../escape", "a/b", "a\\b", ".hidden", "с", "with space", "x.json"] {
            assert!(validate_slot(bad).is_err(), "{bad:?} should be refused");
        }
        assert!(validate_slot(&"a".repeat(MAX_SLOT_LEN)).is_ok());
        assert!(validate_slot(&"a".repeat(MAX_SLOT_LEN + 1)).is_err());
        let message = validate_slot("../escape").unwrap_err();
        assert!(
            message.contains("a slot is a NAME, not a path"),
            "expected the teaching error, got: {message}"
        );
    }

    /// Native round-trip through a real directory: absent reads as `None`,
    /// a write lands under `<root>/.functor/saves/<slot>.json`, and no temp
    /// file survives a successful write.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn writes_land_under_the_project_root_and_read_back() {
        let _guard = SAVE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        set_project_root(dir.path().to_path_buf());
        assert_eq!(read_slot("fresh").unwrap(), None);
        write_slot("fresh", "{\"n\":1}").unwrap();
        let path = dir.path().join(".functor/saves/fresh.json");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"n\":1}");
        assert_eq!(read_slot("fresh").unwrap().as_deref(), Some("{\"n\":1}"));
        // Overwrite in place, leaving no temp behind.
        write_slot("fresh", "{\"n\":2}").unwrap();
        assert_eq!(read_slot("fresh").unwrap().as_deref(), Some("{\"n\":2}"));
        assert!(!dir.path().join(".functor/saves/fresh.json.tmp").exists());
    }

    /// The desktop reader: files inside the project read; missing files and
    /// symlinks resolving outside it don't, and neither counts as existing.
    #[cfg(unix)]
    #[test]
    fn project_dir_reader_confines_reads() {
        let _guard = SAVE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.bin"), [7]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/a.bin"), [1, 2, 3]).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.bin"),
            dir.path().join("out.bin"),
        )
        .unwrap();
        std::os::unix::fs::symlink(dir.path().join("data/a.bin"), dir.path().join("in.bin"))
            .unwrap();
        set_project_root(dir.path().to_path_buf());
        let reader = ProjectDirReader(project_dir());
        assert_eq!(
            reader.read("data/a.bin").ok().as_deref(),
            Some(&[1u8, 2, 3][..])
        );
        assert_eq!(
            reader.read("in.bin").ok().as_deref(),
            Some(&[1u8, 2, 3][..])
        );
        assert!(reader.exists("data/a.bin") && reader.exists("in.bin"));
        assert!(matches!(
            reader.read("out.bin"),
            Err(ProjectReadError::Outside)
        ));
        assert!(matches!(
            reader.read("missing.bin"),
            Err(ProjectReadError::Unreadable(_))
        ));
        assert!(!reader.exists("out.bin") && !reader.exists("missing.bin"));
        assert!(!reader.exists("data"), "a directory is not a file");
    }

    /// A project is named by its directory OR its entry file (both are valid
    /// `functor run` inputs) — an entry file resolves to the directory
    /// holding it, so saves never land beside a path like `game.fun/…`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_entry_file_names_its_directory() {
        let _guard = SAVE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("game.fun"), "let init = 0.0\n").unwrap();
        set_project_root(dir.path().join("game.fun"));
        assert_eq!(saves_dir(), dir.path().join(".functor").join("saves"));
        set_project_root(dir.path().to_path_buf());
        assert_eq!(saves_dir(), dir.path().join(".functor").join("saves"));
    }
}
