//! Large strings on disk (the browser's external strings). A string of at least `min_bytes` is
//! written once to `blobs/<sha256>` and travels through state, transcript, journal, store and
//! commands as a short reference string, `"\0blob:<sha256>:<bytes>:<chars>"`. The language reads
//! a reference as host text (`value::Text::Host`) backed by a read-only map of the file, so its
//! bytes are reclaimable page cache rather than heap. Apps see an ordinary string.
//!
//! References are content addresses: the same text always has the same reference, replay is
//! unchanged, and a reference compares equal exactly when the texts do. Any incoming string
//! that starts with the reference prefix is itself stored as a blob, so a reference is never
//! ambiguous. Blobs are written before anything that refers to them is journaled. In a runtime
//! they are synced by the journal commit that covers the first line referring to them
//! (`Unsynced`); without one, at once.
use crate::value::{HostResolver, HostText};
use memmap2::Mmap;
use serde_json::Value as J;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const PREFIX: &str = "\u{0}blob:";

/// Strings at least this long are stored as blobs unless the runtime configures otherwise.
pub const DEFAULT_MIN_BYTES: usize = 64 << 10;

/// Files written but not yet synced, with the directories whose entries are new. A journal
/// commit syncs them before it records lines: every line that refers to one was written after
/// it was added here, so the commit that covers the line covers the file.
#[derive(Debug, Default)]
pub struct Unsynced {
    pending: Mutex<(BTreeSet<PathBuf>, BTreeSet<PathBuf>)>,
    /// Files written through a descriptor that is kept open until they are synced: a sync through
    /// the descriptor that wrote is told of a write that failed, which one opened later may not be.
    open: Mutex<Vec<(PathBuf, std::fs::File)>>,
    /// Held while files taken from `pending` are being synced: a commit that finds `pending`
    /// empty must still wait for those, or it records lines whose files are not on disk yet.
    /// After a failed sync it holds that failure, and every later sync fails with it.
    syncing: Mutex<Option<String>>,
}

impl Unsynced {
    /// Note a written file (and its directory) as not yet synced to disk.
    pub fn add(&self, file: &Path, dir: Option<&Path>) {
        let mut p = self.pending.lock().unwrap();
        p.0.insert(file.to_path_buf());
        if let Some(dir) = dir {
            p.1.insert(dir.to_path_buf());
        }
    }
    /// Note a file written through `file`, kept open to be synced (and its directory).
    /// The file and its directory are added together (under `pending`, then `open`, the order
    /// every reader takes them in): a sync never takes the file without its directory entry.
    pub fn add_open(&self, path: &Path, file: std::fs::File, dir: Option<&Path>) {
        let mut p = self.pending.lock().unwrap();
        self.open.lock().unwrap().push((path.to_path_buf(), file));
        if let Some(dir) = dir {
            p.1.insert(dir.to_path_buf());
        }
    }
    /// Whether a sync is running now (a commit's, which may be a whole file system's).
    pub fn busy(&self) -> bool {
        matches!(self.syncing.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }
    /// Whether nothing waits to be synced.
    pub fn is_empty(&self) -> bool {
        let p = self.pending.lock().unwrap();
        p.0.is_empty() && p.1.is_empty() && self.open.lock().unwrap().is_empty()
    }
    /// How many files and directories wait to be synced.
    pub fn len(&self) -> usize {
        let p = self.pending.lock().unwrap();
        p.0.len() + self.open.lock().unwrap().len()
    }
    /// Release open write descriptors while keeping their paths queued for a later `sync_now()`.
    /// Used by buffered durability (`fsync: false`) so live commits do not hold descriptors open
    /// indefinitely while clean shutdown and recovery-image writes still sync every file.
    pub fn release_open(&self) {
        let mut p = self.pending.lock().unwrap();
        let open = std::mem::take(&mut *self.open.lock().unwrap());
        for (path, _file) in open {
            p.0.insert(path);
        }
    }
    /// Sync everything added before this call (files, then directories, each in parallel).
    pub fn sync_now(&self) -> std::io::Result<()> {
        self.sync_with(|files, dirs, open| {
            sync_open(open)?;
            sync_all_paths(files).and_then(|()| sync_all_dirs(dirs))
        })
    }
    /// Sync everything added before this call with `sync` (given the files and the directories).
    /// Another thread syncing files it took first is waited for, so when this returns `Ok` every
    /// file added before the call is on disk, whoever synced it. A sync that fails is final: the
    /// kernel may report a lost write once, after which syncing the same file again succeeds
    /// with the data gone, so this and every later call fail with that error.
    pub fn sync_with(
        &self,
        sync: impl FnOnce(&BTreeSet<PathBuf>, &BTreeSet<PathBuf>, &[(PathBuf, std::fs::File)]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        // A sync that panicked left its files neither synced nor pending: that is a failure too.
        let Ok(mut syncing) = self.syncing.lock() else {
            return Err(std::io::Error::other("a blob sync panicked"));
        };
        if let Some(error) = &*syncing {
            return Err(std::io::Error::other(error.clone()));
        }
        let ((files, dirs), open) = {
            let mut p = self.pending.lock().unwrap();
            (std::mem::take(&mut *p), std::mem::take(&mut *self.open.lock().unwrap()))
        };
        let synced = sync(&files, &dirs, &open);
        if let Err(error) = &synced {
            *syncing = Some(error.to_string());
            let mut p = self.pending.lock().unwrap();
            p.0.extend(files);
            p.1.extend(dirs);
            self.open.lock().unwrap().extend(open);
        }
        synced
    }
}

/// Sync files through the descriptors that wrote them (named in any error).
pub(crate) fn sync_open(open: &[(PathBuf, std::fs::File)]) -> std::io::Result<()> {
    open.iter().try_for_each(|(path, file)| {
        file.sync_data()
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    })
}

/// Sync directories whose entries changed. One that is gone (an instance whose start failed,
/// its directory since retired) has no entries left to make durable: it is skipped.
pub(crate) fn sync_all_dirs(dirs: &BTreeSet<PathBuf>) -> std::io::Result<()> {
    let present: BTreeSet<PathBuf> = dirs.iter().filter(|d| d.exists()).cloned().collect();
    sync_all_paths(&present)
}

/// Sync files on up to 32 threads (their syncs share the file system's commits).
pub(crate) fn sync_all_paths(files: &BTreeSet<PathBuf>) -> std::io::Result<()> {
    let files: Vec<&PathBuf> = files.iter().collect();
    if files.len() <= 1 {
        return files.iter().try_for_each(|p| sync_path(p));
    }
    let chunk = files.len().div_ceil(32);
    std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().try_for_each(|p| sync_path(p))))
            .collect();
        handles.into_iter().try_for_each(|h| {
            h.join()
                .unwrap_or_else(|_| Err(std::io::Error::other("a blob sync panicked")))
        })
    })
}

/// `fdatasync` a file (or `fsync` a directory) by path.
pub fn sync_path(path: &Path) -> std::io::Result<()> {
    let sync = || {
        let f = std::fs::File::open(path)?;
        if f.metadata()?.is_dir() {
            f.sync_all()
        } else {
            f.sync_data()
        }
    };
    sync().map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

#[derive(Debug, Clone, Copy)]
enum BlobState {
    /// One or more puts are publishing this hash (active writers, latest epoch).
    Writing(usize, u64),
    /// The blob file is published on disk (last touched epoch).
    Ready(u64),
}

/// Summary of one mark-and-sweep pass over the blob directory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GcStats {
    pub kept: usize,
    pub removed: usize,
    pub freed_bytes: u64,
}

#[derive(Debug)]
/// Where the runtime keeps large strings: on disk, by content hash, so journals and state hold references instead of the bytes.
pub struct Blobs {
    dir: PathBuf,
    min_bytes: usize,
    unsynced: Option<Arc<Unsynced>>,
    /// Blobs whose files this process wrote or checked, with their last-touched epoch so GC does
    /// not unlink a blob while a put or in-flight job still relies on it.
    known: Mutex<HashMap<String, BlobState>>,
    /// Monotonic counter bumped on every put (including cache hits) to fence online GC.
    put_epoch: AtomicU64,
    /// This store, among every one the process opens (two may use one directory in turn).
    id: u64,
}

struct WriteGuard<'a> {
    blobs: &'a Blobs,
    hash: String,
    active: bool,
}

impl Drop for WriteGuard<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut known = self.blobs.known.lock().unwrap();
        if let Some(BlobState::Writing(n, ep)) = known.get(&self.hash).copied() {
            if n <= 1 {
                known.remove(&self.hash);
            } else {
                known.insert(self.hash.clone(), BlobState::Writing(n - 1, ep));
            }
        }
    }
}

static TMP: AtomicU64 = AtomicU64::new(0);
static STORES: AtomicU64 = AtomicU64::new(0);

struct Mapped {
    map: Mmap,
    json: String,
    chars: usize,
}

impl HostText for Mapped {
    // Validated as UTF-8 when mapped; blob files are never rewritten.
    fn as_str(&self) -> &str {
        unsafe { std::str::from_utf8_unchecked(&self.map) }
    }
    fn json(&self) -> &str {
        &self.json
    }
    fn char_count(&self) -> usize {
        self.chars
    }
}

/// `(sha256, bytes, chars)` of a well-formed reference.
fn parse(s: &str) -> Option<(&str, usize, usize)> {
    let mut it = s.strip_prefix(PREFIX)?.split(':');
    let (hash, bytes, chars) = (it.next()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    (it.next().is_none() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some((hash, bytes, chars))
}

/// The 64-character hex sha256 of a well-formed blob reference string.
pub(crate) fn ref_hash(s: &str) -> Option<&str> {
    parse(s).map(|(hash, _, _)| hash)
}

/// Extract every blob sha256 referenced inside a serialized JSON text.
pub(crate) fn extract_hashes_from_json(json_text: &str, out: &mut BTreeSet<String>) {
    let needle = "\\u0000blob:";
    let mut i = 0;
    while let Some(found) = json_text[i..].find(needle) {
        let at = i + found;
        i = at + needle.len();
        if at == 0 || !opens_string(json_text.as_bytes(), at - 1) {
            continue;
        }
        let Some(end) = json_text[i..].find('"') else {
            break;
        };
        let rest = &json_text[i..i + end];
        let mut parts = rest.split(':');
        let (Some(hash), Some(bytes), Some(chars), None) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && bytes.parse::<usize>().is_ok()
            && chars.parse::<usize>().is_ok()
        {
            out.insert(hash.to_owned());
        }
    }
}

fn opens_string(bytes: &[u8], quote: usize) -> bool {
    bytes[quote] == b'"' && bytes[..quote].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0
}

/// Collect every blob sha256 referenced inside a JSON value.
pub(crate) fn scan_json_hashes(v: &J, out: &mut BTreeSet<String>) {
    match v {
        J::String(s) => {
            if let Some(hash) = ref_hash(s) {
                out.insert(hash.to_owned());
            }
        }
        J::Array(a) => {
            for x in a {
                scan_json_hashes(x, out);
            }
        }
        J::Object(o) => {
            for x in o.values() {
                scan_json_hashes(x, out);
            }
        }
        _ => {}
    }
}

/// Collect every blob sha256 referenced inside a runtime JS value graph (cycle-safe).
pub(crate) fn scan_value_hashes(
    v: &crate::value::Value,
    out: &mut BTreeSet<String>,
    seen: &mut std::collections::HashSet<usize>,
) {
    use crate::value::{Text, Value};
    match v {
        Value::Str(Text::Host(h)) => {
            let s = h.json();
            let raw = s.trim_matches('"');
            if let Some(hash) = ref_hash(&raw.replace("\\u0000", "\0")) {
                out.insert(hash.to_owned());
            }
        }
        Value::Str(Text::Heap(s)) => {
            if let Some(hash) = ref_hash(s) {
                out.insert(hash.to_owned());
            }
        }
        Value::List(l) => {
            if seen.insert(Rc::as_ptr(l) as usize) {
                for x in l.read().iter() {
                    scan_value_hashes(x, out, seen);
                }
            }
        }
        Value::Map(m) => {
            if seen.insert(Rc::as_ptr(m) as usize) {
                for x in m.read().values() {
                    scan_value_hashes(x, out, seen);
                }
            }
        }
        _ => {}
    }
}

/// Stream a JSON/JSONL file line by line and extract every blob sha256 reference without
/// loading the whole file into memory.
pub(crate) fn scan_file_hashes(path: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        extract_hashes_from_json(&line, out);
    }
    Ok(())
}

impl Blobs {
    /// A blob store in `dir` for strings of at least `min_bytes`.
    pub fn new(dir: PathBuf, min_bytes: usize) -> Result<Blobs, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Blobs {
            dir,
            min_bytes: min_bytes.max(1),
            unsynced: None,
            known: Mutex::new(HashMap::new()),
            put_epoch: AtomicU64::new(0),
            id: STORES.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Current monotonic put epoch; any blob touched at or after this epoch is protected from GC
    /// passes whose `safe_before_epoch` is at most this value.
    pub fn current_epoch(&self) -> u64 {
        self.put_epoch.load(Ordering::SeqCst)
    }

    /// Remove every blob file in `dir` that is neither in `live_hashes` nor touched at or after
    /// `safe_before_epoch` (nor currently being published). Synchronizes `known` eviction with
    /// file removal so a concurrent put cannot trust an unlinked entry.
    pub fn sweep(&self, live_hashes: &BTreeSet<String>, safe_before_epoch: u64) -> Result<GcStats, String> {
        let mut stats = GcStats::default();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(stats),
            Err(e) => return Err(format!("{}: {e}", self.dir.display())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", self.dir.display()))?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let path = entry.path();
            let mut known = self.known.lock().unwrap();
            if live_hashes.contains(&name) {
                stats.kept += 1;
                continue;
            }
            match known.get(&name).copied() {
                Some(BlobState::Writing(_, _)) => {
                    stats.kept += 1;
                    continue;
                }
                Some(BlobState::Ready(ep)) if ep >= safe_before_epoch => {
                    stats.kept += 1;
                    continue;
                }
                _ => {}
            }
            let size = std::fs::metadata(&path).map_or(0, |m| m.len());
            known.remove(&name);
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    stats.removed += 1;
                    stats.freed_bytes = stats.freed_bytes.saturating_add(size);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("gc {}: {e}", path.display())),
            }
        }
        Ok(stats)
    }

    fn begin_put(&self, hash: &str) -> Option<WriteGuard<'_>> {
        let mut known = self.known.lock().unwrap();
        let epoch = self.put_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        match known.get_mut(hash) {
            Some(BlobState::Ready(ep)) => {
                *ep = epoch;
                None
            }
            Some(BlobState::Writing(n, ep)) => {
                *n += 1;
                *ep = epoch;
                Some(WriteGuard {
                    blobs: self,
                    hash: hash.to_owned(),
                    active: true,
                })
            }
            None => {
                known.insert(hash.to_owned(), BlobState::Writing(1, epoch));
                Some(WriteGuard {
                    blobs: self,
                    hash: hash.to_owned(),
                    active: true,
                })
            }
        }
    }

    fn finish_put(&self, mut guard: WriteGuard<'_>) {
        let mut known = self.known.lock().unwrap();
        let epoch = self.put_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        known.insert(guard.hash.clone(), BlobState::Ready(epoch));
        guard.active = false;
    }

    /// Leave syncing to whoever drains `unsynced` (the runtime's journal commit).
    pub fn deferring(mut self, unsynced: Arc<Unsynced>) -> Blobs {
        self.unsynced = Some(unsynced);
        self
    }

    /// The file for `hash` is in place: sync it now, or record it for the next commit.
    /// A blob file is in place: it and the directory entry naming it are synced (now, or by the
    /// commit). The directory is synced even for a file that was already there: another worker
    /// may have just renamed it in and not yet queued its entry.
    /// Publish the written file `tmp` (holding `bytes`) as the blob at `path`, synced (by the
    /// next commit, when syncs are deferred) through `writer`, the descriptor that wrote it. A
    /// link, not a rename: two puts of the same new text may both find no blob, and the second
    /// must not replace a file the first already had synced with one that is not; it syncs the
    /// one that is there. A file there that does not hold `bytes` (a crash left the name without
    /// its content) is replaced.
    fn publish(&self, tmp: &Path, path: &Path, writer: std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
        match std::fs::hard_link(tmp, path) {
            Ok(()) => std::fs::remove_file(tmp)?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && self.holds(path, bytes) => {
                std::fs::remove_file(tmp)?;
                return self.placed(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::rename(tmp, path)?,
            Err(e) => return Err(e),
        }
        match &self.unsynced {
            Some(u) => {
                u.add_open(path, writer, Some(self.dir.as_path()));
                Ok(())
            }
            None => {
                writer.sync_all()?;
                sync_path(&self.dir)
            }
        }
    }

    fn placed(&self, path: &Path) -> std::io::Result<()> {
        match &self.unsynced {
            Some(u) => {
                u.add(path, Some(self.dir.as_path()));
                Ok(())
            }
            None => {
                sync_path(path)?;
                sync_path(&self.dir)
            }
        }
    }

    /// Whether the existing file for `hash` holds exactly `bytes`. A crash may leave a blob file
    /// named for its content without that content (renamed before it was synced, and no
    /// committed line refers to it): a later put of the same text must not trust it unchecked.
    fn holds(&self, path: &Path, bytes: &[u8]) -> bool {
        let Ok(file) = std::fs::File::open(path) else {
            return false;
        };
        if file.metadata().map_or(true, |m| m.len() != bytes.len() as u64) {
            return false;
        }
        if bytes.is_empty() {
            return true;
        }
        // Safety: blob files are immutable once renamed into place.
        unsafe { Mmap::map(&file) }.is_ok_and(|map| map[..] == *bytes)
    }

    /// Strings at least this long are stored as blobs.
    pub fn min_bytes(&self) -> usize {
        self.min_bytes
    }

    /// A fresh path in the blob directory for writing a blob in place (see `put_file`).
    pub fn temp_path(&self) -> PathBuf {
        self.dir.join(format!(
            ".tmp.{}.{}",
            std::process::id(),
            TMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Store the file at `tmp`, written by the caller through `file` (opened to read and write,
    /// e.g. a spooled capture), as a blob and return its reference; `None` (file left in place)
    /// if it is not UTF-8. The blob is synced through `file`: the descriptor that wrote is told
    /// of a write that failed, which one opened later may not be.
    pub fn put_file(&self, file: std::fs::File, tmp: &std::path::Path) -> Result<Option<String>, String> {
        let err = |e: std::io::Error| format!("blob {}: {e}", tmp.display());
        let len = file.metadata().map_err(err)?.len();
        // Safety: the caller has finished writing `tmp` and nothing else writes it.
        let map = if len == 0 {
            None
        } else {
            Some(unsafe { Mmap::map(&file) }.map_err(err)?)
        };
        let bytes: &[u8] = map.as_deref().unwrap_or(b"");
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Ok(None);
        };
        let hash: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        let chars = text.chars().count();
        let path = self.dir.join(&hash);
        if let Some(guard) = self.begin_put(&hash) {
            if self.holds(&path, bytes) {
                let _ = std::fs::remove_file(tmp);
                self.placed(&path).map_err(err)?;
            } else {
                let writer = file.try_clone().map_err(err)?;
                self.publish(tmp, &path, writer, bytes).map_err(err)?;
            }
            self.finish_put(guard);
        } else {
            let _ = std::fs::remove_file(tmp);
        }
        Ok(Some(format!("{PREFIX}{hash}:{len}:{chars}")))
    }

    /// Store `text` (once per distinct text) and return its reference.
    pub fn put(&self, text: &str) -> Result<String, String> {
        let hash: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let path = self.dir.join(&hash);
        if let Some(guard) = self.begin_put(&hash) {
            let err = |e: std::io::Error| format!("blob {}: {e}", path.display());
            if self.holds(&path, text.as_bytes()) {
                self.placed(&path).map_err(err)?;
            } else {
                let tmp = self.temp_path();
                let write = || -> std::io::Result<()> {
                    let mut f = std::fs::File::create(&tmp)?;
                    f.write_all(text.as_bytes())?;
                    self.publish(&tmp, &path, f, text.as_bytes())
                };
                write().map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    err(e)
                })?;
            }
            self.finish_put(guard);
        }
        Ok(format!("{PREFIX}{hash}:{}:{}", text.len(), text.chars().count()))
    }

    /// True if `s` is a reference to a stored blob, its sizes the blob's own. A string from
    /// outside the runtime is one only if this holds: a forged char count would have the
    /// language index the blob's bytes as chars.
    pub fn is_ref(&self, s: &str) -> bool {
        self.present(s) && self.open(s).is_ok()
    }

    /// Whether `s` is a reference whose blob is stored with its byte size (references the
    /// runtime wrote itself: a journal, an image).
    fn present(&self, s: &str) -> bool {
        parse(s).is_some_and(|(hash, bytes, _)| {
            std::fs::metadata(self.dir.join(hash)).is_ok_and(|m| m.len() == bytes as u64)
        })
    }

    /// The first reference in `j` whose blob is missing or has the wrong size: a journal copied
    /// without its blob directory must not replay reference text as if it were the content.
    pub fn missing(&self, j: &J) -> Option<String> {
        match j {
            J::String(s) => self.missing_str(s),
            J::Array(a) => a.iter().find_map(|x| self.missing(x)),
            J::Object(o) => o.values().find_map(|x| self.missing(x)),
            _ => None,
        }
    }

    /// `missing` for one string.
    pub fn missing_str(&self, s: &str) -> Option<String> {
        (parse(s).is_some() && !self.present(s)).then(|| s.trim_start_matches('\0').to_string())
    }

    fn touch_ref(&self, s: &str) {
        if let Some((hash, _, _)) = parse(s) {
            let mut known = self.known.lock().unwrap();
            let epoch = self.put_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            match known.get_mut(hash) {
                Some(BlobState::Ready(ep)) => *ep = epoch,
                Some(BlobState::Writing(_, ep)) => *ep = epoch,
                None => {
                    known.insert(hash.to_owned(), BlobState::Ready(epoch));
                }
            }
        }
    }

    /// Replace every string of at least `min_bytes`, and any string that looks like a reference
    /// without being one, with a reference. References already present are left as they are and
    /// pinned at the current GC epoch.
    pub fn lower(&self, j: &mut J) -> Result<(), String> {
        match j {
            J::String(s) if s.starts_with(PREFIX) => {
                if self.is_ref(s) {
                    self.touch_ref(s);
                } else {
                    *s = self.put(s)?;
                }
            }
            J::String(s) if s.len() >= self.min_bytes => *s = self.put(s)?,
            J::Array(a) => {
                for x in a {
                    self.lower(x)?;
                }
            }
            J::Object(o) => {
                for (_, x) in o.iter_mut() {
                    self.lower(x)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `lower` for a language value: its long strings become blob text (host text backed by the
    /// blob file). Unchanged parts keep their identity (the same `Rc`), so a caller can tell what
    /// changed by pointer.
    pub fn lower_value(&self, v: &crate::value::Value) -> Result<crate::value::Value, String> {
        Ok(self.lower_changed(v)?.unwrap_or_else(|| v.clone()))
    }

    fn lower_changed(&self, v: &crate::value::Value) -> Result<Option<crate::value::Value>, String> {
        use crate::value::{Text, Value};
        Ok(match v {
            Value::Str(Text::Heap(s)) if (s.starts_with(PREFIX) && !self.is_ref(s)) || s.len() >= self.min_bytes => {
                let reference = self.put(s)?;
                Some(Value::Str(Text::Host(self.mapped(&reference)?)))
            }
            // A frozen subtree already lowered cannot have changed.
            Value::List(l) if l.is_lowered() => None,
            Value::Map(m) if m.is_lowered() => None,
            Value::List(l) => {
                let mut out: Option<Vec<Value>> = None;
                for (i, x) in l.read().iter().enumerate() {
                    if let Some(y) = self.lower_changed(x)? {
                        out.get_or_insert_with(|| l.read().to_vec())[i] = y;
                    }
                }
                if out.is_none() {
                    l.mark_lowered();
                }
                out.map(Value::list)
            }
            Value::Map(m) => {
                let mut out: Option<crate::value::Map> = None;
                for (k, x) in m.read().iter() {
                    if let Some(y) = self.lower_changed(x)? {
                        out.get_or_insert_with(|| m.read().clone()).insert(k.clone(), y);
                    }
                }
                if out.is_none() {
                    m.mark_lowered();
                }
                out.map(Value::map)
            }
            _ => None,
        })
    }

    /// The blob of `reference`, mapped once per thread: every value on the thread that refers to
    /// it, in any agent, shares the one map. Each map is a kernel mapping, and a process may hold
    /// only so many (`vm.max_map_count`); a fleet's agents on a worker thread share its blobs.
    fn mapped(&self, reference: &str) -> Result<Rc<Mapped>, String> {
        thread_local! {
            static MAPS: RefCell<HashMap<(u64, String), Weak<Mapped>>> = RefCell::new(HashMap::new());
        }
        let key = (self.id, reference.to_owned());
        if let Some(m) = MAPS.with(|maps| maps.borrow().get(&key).and_then(Weak::upgrade)) {
            return Ok(m);
        }
        let m = Rc::new(self.open(reference)?);
        MAPS.with(|maps| {
            let mut maps = maps.borrow_mut();
            if maps.len() > 1024 && maps.len().is_power_of_two() {
                maps.retain(|_, w| w.strong_count() > 0);
            }
            maps.insert(key, Rc::downgrade(&m));
        });
        Ok(m)
    }

    fn open(&self, reference: &str) -> Result<Mapped, String> {
        let (hash, bytes, chars) = parse(reference).ok_or("not a blob reference")?;
        let path = self.dir.join(hash);
        let file = std::fs::File::open(&path).map_err(|e| format!("blob {}: {e}", path.display()))?;
        // Safety: blob files are immutable once renamed into place.
        let map = unsafe { Mmap::map(&file) }.map_err(|e| format!("blob {}: {e}", path.display()))?;
        if map.len() != bytes {
            return Err(format!(
                "blob {}: {} bytes, reference says {bytes}",
                path.display(),
                map.len()
            ));
        }
        let text = std::str::from_utf8(&map).map_err(|e| format!("blob {}: {e}", path.display()))?;
        // The count is the text's, never the reference's: the language takes a count equal to
        // the byte size to mean ASCII, and indexes bytes as chars.
        let counted = text.chars().count();
        if counted != chars {
            return Err(format!(
                "blob {}: {counted} chars, reference says {chars}",
                path.display()
            ));
        }
        Ok(Mapped {
            map,
            json: reference.to_owned(),
            chars,
        })
    }

    /// The text of `s`: a reference's blob, or `s` itself.
    pub fn text<'a>(&self, s: &'a str) -> Result<std::borrow::Cow<'a, str>, String> {
        if !self.present(s) {
            return Ok(s.into());
        }
        Ok(self.open(s)?.as_str().to_owned().into())
    }

    /// Call `f` with the text of `s` without copying a blob onto the heap.
    pub fn with_text<R>(&self, s: &str, f: impl FnOnce(&str) -> R) -> Result<R, String> {
        if !self.present(s) {
            return Ok(f(s));
        }
        Ok(f(self.open(s)?.as_str()))
    }

    /// A copy of `j` with every reference replaced by its text (for whatever leaves the runtime).
    pub fn expand(&self, j: &J) -> Result<J, String> {
        Ok(match j {
            J::String(s) => J::String(self.text(s)?.into_owned()),
            J::Array(a) => J::Array(a.iter().map(|x| self.expand(x)).collect::<Result<_, _>>()?),
            J::Object(o) => J::Object(
                o.iter()
                    .map(|(k, x)| Ok((k.clone(), self.expand(x)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }

    /// `expand`, but a reference to a blob over `max_bytes` stays a reference (its text is in the
    /// blob directory): a snapshot of a state holding large outputs stays small.
    pub fn expand_up_to(&self, j: &J, max_bytes: usize) -> Result<J, String> {
        Ok(match j {
            J::String(s) if parse(s).is_some_and(|(_, bytes, _)| bytes > max_bytes) && self.present(s) => j.clone(),
            J::String(s) => J::String(self.text(s)?.into_owned()),
            J::Array(a) => J::Array(
                a.iter()
                    .map(|x| self.expand_up_to(x, max_bytes))
                    .collect::<Result<_, _>>()?,
            ),
            J::Object(o) => J::Object(
                o.iter()
                    .map(|(k, x)| Ok((k.clone(), self.expand_up_to(x, max_bytes)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }

    /// How the language reads references: as host text mapped from the blob file, each blob
    /// mapped once per thread (`mapped`) and shared by every value that refers to it.
    pub fn resolver(self: &Arc<Self>) -> HostResolver {
        let blobs = self.clone();
        Rc::new(move |s: &str| {
            parse(s)?;
            match blobs.mapped(s) {
                Ok(m) => Some(m as Rc<dyn HostText>),
                // The text then stands as its reference. That is wrong content, so it is said.
                Err(e) => {
                    eprintln!("affordance: a blob could not be read, its reference is shown in its place: {e}");
                    None
                }
            }
        })
    }
}

#[cfg(test)]
mod unsynced_tests {
    use super::Unsynced;
    use std::path::Path;

    /// A commit that finds nothing pending still waits while another thread (a worker writing a
    /// recovery image) is syncing files it took: it cannot record lines before they are on disk.
    #[test]
    fn a_commit_waits_for_files_another_thread_is_syncing() {
        let unsynced = std::sync::Arc::new(Unsynced::default());
        let syncing = unsynced.syncing.lock().unwrap();
        let (sent, synced) = std::sync::mpsc::channel();
        let other = unsynced.clone();
        let commit = std::thread::spawn(move || sent.send(other.sync_now().is_ok()).unwrap());
        assert!(
            synced.recv_timeout(std::time::Duration::from_millis(200)).is_err(),
            "the commit went ahead while another thread was syncing"
        );
        drop(syncing);
        assert!(synced.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
        commit.join().unwrap();
    }

    /// A sync that fails leaves what it took to be synced, and fails every later sync: nothing
    /// that refers to those files is recorded as if they were on disk (a lost write is reported once).
    #[test]
    fn a_failed_sync_leaves_its_files_to_be_synced() {
        let unsynced = Unsynced::default();
        unsynced.add(Path::new("/nonexistent/blob"), Some(Path::new("/nonexistent")));
        assert!(unsynced.sync_now().is_err());
        assert!(!unsynced.is_empty());
        // And later syncs fail too, even of files that would sync: the failure is not retried.
        let file = std::env::temp_dir().join(format!("aff-unsynced-after-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        unsynced.add(&file, None);
        assert!(unsynced.sync_now().is_err());
        let _ = std::fs::remove_file(&file);
        let file = std::env::temp_dir().join(format!("aff-unsynced-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let ok = Unsynced::default();
        ok.add(&file, None);
        ok.sync_now().unwrap();
        assert!(ok.is_empty());
        let _ = std::fs::remove_file(&file);
    }
}
