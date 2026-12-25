//! Where a run keeps each instance's files. An instance's name is a label for addressing it
//! (`a`, `a/kid`) and never becomes a path: each instance lives in `instances/<id>/`, under an id
//! the runtime assigns when it is first created (a UUIDv7: random, ordered by creation), and its
//! `instance.json` records its name. The run's own files (`run.json`, `commit.jsonl`, `blobs/`,
//! `clock.json`, the lock) sit beside `instances/`, where no name can reach them. An instance
//! replaced by a fresh mount moves to `retired/<id>/`; the new one gets a new id.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The directory of every instance, in a run directory.
pub(crate) const INSTANCES: &str = "instances";
const RETIRED: &str = "retired";
/// The run's own record: it says the directory holds a run, and which contract wrote it.
pub const RUN: &str = "run.json";
/// The lock a runtime takes on its run directory (`host::durable::own`), in every version.
const LOCK: &str = "runtime.lock";

/// The instances of a run directory, by name.
pub(crate) struct Layout {
    root: PathBuf,
    by_name: Mutex<HashMap<String, PathBuf>>,
}

impl Layout {
    /// The layout of the run directory `root`, as its instances' records say.
    pub(crate) fn open(root: &Path) -> Layout {
        Layout {
            root: root.to_path_buf(),
            by_name: Mutex::new(scan(root).into_iter().collect()),
        }
    }

    /// An existing instance's directory.
    pub(crate) fn dir(&self, name: &str) -> Option<PathBuf> {
        self.by_name.lock().unwrap().get(name).cloned()
    }

    /// An instance's directory: its own if it has one, else a new one under a new id (created).
    pub(crate) fn dir_or_new(&self, name: &str) -> Result<PathBuf, String> {
        let mut by_name = self.by_name.lock().unwrap();
        if let Some(d) = by_name.get(name) {
            return Ok(d.clone());
        }
        // The first instance of a run creates `instances/`: its entry in the run directory is
        // made durable now (a new instance's commit syncs its own directory and `instances/`).
        let parent = self.root.join(INSTANCES);
        if !parent.exists() {
            std::fs::create_dir_all(&parent)
                .and_then(|()| std::fs::File::open(&self.root)?.sync_all())
                .map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let d = parent.join(uuid_v7());
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        // Named from the start: a directory a crash leaves before its full record (the runtime
        // writes that next) is still found by its name.
        let record = d.join("instance.json");
        std::fs::write(&record, serde_json::json!({"id": name}).to_string())
            .map_err(|e| format!("{}: {e}", record.display()))?;
        by_name.insert(name.to_string(), d.clone());
        Ok(d)
    }

    /// Whether an instance or any of its descendants has a directory (what `retire_tree` moves).
    pub(crate) fn has_tree(&self, name: &str) -> bool {
        let prefix = format!("{name}/");
        self.by_name
            .lock()
            .unwrap()
            .keys()
            .any(|k| k == name || k.starts_with(&prefix))
    }

    /// Move an instance's files, and its descendants', to `retired/<id>/` (a fresh mount over
    /// it): the names are free for new instances.
    pub(crate) fn retire_tree(&self, name: &str) -> Result<(), String> {
        let gone: Vec<PathBuf> = {
            let mut by_name = self.by_name.lock().unwrap();
            let names: Vec<String> = by_name
                .keys()
                .filter(|n| *n == name || n.strip_prefix(name).is_some_and(|rest| rest.starts_with('/')))
                .cloned()
                .collect();
            names.iter().filter_map(|n| by_name.remove(n)).collect()
        };
        if gone.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(self.root.join(RETIRED)).map_err(|e| e.to_string())?;
        for d in &gone {
            let to = self.root.join(RETIRED).join(d.file_name().unwrap_or_default());
            std::fs::rename(d, &to).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        // The moves are durable before the new instance's first line is.
        for dir in [self.root.join(INSTANCES), self.root.join(RETIRED)] {
            std::fs::File::open(&dir)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Set aside, in one pass, every instance not in `registered` (its start was never committed:
    /// it starts anew). Before any worker runs, so a fleet a crash caught while starting restores
    /// as fast as it started, rather than each instance waiting for a commit to move its files.
    pub(crate) fn retire_unregistered(&self, registered: &std::collections::HashSet<String>) -> Result<usize, String> {
        let gone: Vec<PathBuf> = {
            let mut by_name = self.by_name.lock().unwrap();
            let names: Vec<String> = by_name.keys().filter(|n| !registered.contains(*n)).cloned().collect();
            names.iter().filter_map(|n| by_name.remove(n)).collect()
        };
        if gone.is_empty() {
            return Ok(0);
        }
        std::fs::create_dir_all(self.root.join(RETIRED)).map_err(|e| e.to_string())?;
        for d in &gone {
            let to = self.root.join(RETIRED).join(d.file_name().unwrap_or_default());
            std::fs::rename(d, &to).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        for dir in [self.root.join(INSTANCES), self.root.join(RETIRED)] {
            std::fs::File::open(&dir)
                .and_then(|f| f.sync_all())
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        Ok(gone.len())
    }
}

/// Every instance of the run directory `root`, by name: each `instances/<id>/` whose `instance.json`
/// names it. A directory whose record cannot be read is not listed (its own restore reports it).
pub(crate) fn scan(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = vec![];
    let Ok(entries) = std::fs::read_dir(root.join(INSTANCES)) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = std::fs::read(path.join("instance.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v["id"].as_str().map(str::to_owned));
        if let Some(name) = name {
            found.push((name, path));
        }
    }
    found.sort();
    found
}

/// Every instance set aside under `retired/` (a fresh mount over it, or over an ancestor), by id
/// and the incarnation its record names.
pub(crate) fn retired_incarnations(root: &Path) -> std::collections::HashSet<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(root.join(RETIRED)) else {
        return Default::default();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(entry.path().join("instance.json")).ok()?).ok()?;
            Some((v["id"].as_str()?.to_owned(), v["incarnation"].as_u64()?))
        })
        .collect()
}

/// What a run directory holds, as its stamp says: a run directory belongs to the version of
/// Affordance that wrote it. A directory holds a run when it has the run's lock file (every version
/// takes it when a run starts) or its stamp, `run.json`, which records the contract it was written
/// under; nothing else in the directory is read to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holds {
    /// No run (absent, no lock or stamp, or only runs set aside under `retired/`): one may start.
    Nothing,
    /// A run written by this version.
    ThisVersion,
}

/// What `root` holds; an error when it holds a run of another version (another contract in its
/// stamp, or files and no stamp, which only a version before stamps leaves). That run is
/// finished with the version that wrote it, or set aside with `--fresh`; it is never read.
pub fn holds(root: &Path, contract: u32) -> Result<Holds, String> {
    if !root.join(LOCK).exists() && !root.join(RUN).exists() {
        return Ok(Holds::Nothing);
    }
    // A lock and none of a run's files: a run that stopped between taking the lock and writing
    // its stamp. It wrote nothing to read. (A directory may hold other files: an app's own.)
    if !root.join(RUN).exists()
        && [INSTANCES, "commit.jsonl", "blobs", "clock.json"]
            .iter()
            .all(|f| !root.join(f).exists())
    {
        return Ok(Holds::Nothing);
    }
    let written = std::fs::read(root.join(RUN))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["contract"].as_u64());
    match written {
        Some(c) if c == contract as u64 => Ok(Holds::ThisVersion),
        Some(c) => Err(format!(
            "{} holds a run written by another version of Affordance (contract {c}; this one is contract {contract}): finish it with that version, or start over with --fresh (its files are kept under retired/)",
            root.display()
        )),
        None => Err(format!(
            "{} holds a run written by an earlier version of Affordance (before contract 9): finish it with that version, or start over with --fresh (its files are kept under retired/)",
            root.display()
        )),
    }
}

/// Set everything in `root` aside, under `retired/<time>/`, whatever version wrote it: a fresh
/// run starts in an empty directory, and nothing of the old one is lost.
pub fn set_aside(root: &Path) -> Result<(), String> {
    if !root.is_dir() {
        return Ok(());
    }
    // Not while a runtime runs over it: its files would move out from under it, and the next
    // runtime would start beside it. The runtime's own lock says so (`durable::own`); it is
    // taken (made, if there is none) before the directory is read, so no runtime starts or
    // writes a file while the run is moved.
    let held = match lock(root)? {
        Some(file) => file,
        None => {
            return Err(format!(
                "{}: the run directory is in use by another runtime; stop it before starting over",
                root.display()
            ));
        }
    };
    let entries = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let to = root
        .join(RETIRED)
        .join(chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string());
    let mut names: Vec<std::ffi::OsString> = entries.flatten().map(|e| e.file_name()).collect();
    names.retain(|n| n != RETIRED);
    // The run's own retired instances go with it: a restore of the saved run reads them (an
    // instance replaced by a fresh mount is told apart by its record there). Runs set aside
    // before stay where they are.
    let retired = match std::fs::read_dir(root.join(RETIRED)) {
        Ok(retired) => Some(retired),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", root.join(RETIRED).display())),
    };
    // Every record is found before any moves: one that cannot be read leaves the run as it was.
    let mut records = vec![];
    for entry in retired.into_iter().flatten() {
        let entry = entry.map_err(|e| format!("{}: {e}", root.join(RETIRED).display()))?;
        let record = entry.path().join("instance.json");
        if record.try_exists().map_err(|e| format!("{}: {e}", record.display()))? {
            records.push(entry);
        }
    }
    for entry in records {
        let into = to.join(RETIRED);
        std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
        std::fs::rename(entry.path(), into.join(entry.file_name()))
            .map_err(|e| format!("{}: {e}", entry.path().display()))?;
    }
    // The lock moves last, still held: a runtime that starts during the move finds it taken.
    names.sort_by_key(|n| n == LOCK);
    for name in names {
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        std::fs::rename(root.join(&name), to.join(&name))
            .map_err(|e| format!("{}: {e}", root.join(&name).display()))?;
    }
    let _ = held.unlock();
    Ok(())
}

/// Lock `<root>/runtime.lock` (made if there is none) for this process: `None` when another
/// holds it. The lock is on the file now at that path: one that `set_aside` moved away after it
/// was opened and before it was locked is let go and the path opened again, so two runtimes
/// never hold locks on different files for the same directory.
pub(crate) fn lock(root: &Path) -> Result<Option<std::fs::File>, String> {
    use std::os::unix::fs::MetadataExt;
    let path = root.join(LOCK);
    loop {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(format!("{}: {e}", path.display())),
        }
        let held = file.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
        match std::fs::metadata(&path) {
            Ok(now) if (now.dev(), now.ino()) == (held.dev(), held.ino()) => return Ok(Some(file)),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
        let _ = file.unlock();
    }
}

/// A UUIDv7: 48 bits of Unix milliseconds, then random bits (RFC 9562), as lowercase hex.
fn uuid_v7() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut random = [0u8; 10];
    let filled = std::fs::File::open("/dev/urandom").and_then(|mut f| {
        use std::io::Read;
        f.read_exact(&mut random)
    });
    if filled.is_err() {
        // No system randomness: a process-unique fallback (ids need only be unique, not secret).
        use std::hash::{BuildHasher, Hasher};
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        h.write_u128(std::time::Instant::now().elapsed().as_nanos());
        random[..8].copy_from_slice(&h.finish().to_le_bytes());
    }
    let mut b = [0u8; 16];
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    b[6..].copy_from_slice(&random);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_uuid_v7_has_its_version_and_variant_and_is_ordered_by_time() {
        let a = super::uuid_v7();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = super::uuid_v7();
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "7");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
        assert!(a < b, "{a} {b}");
    }

    #[test]
    fn names_that_look_like_the_runs_own_files_are_only_names() {
        let root = std::env::temp_dir().join(format!("aff-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let layout = super::Layout::open(&root);
        for name in ["blobs", "commit.jsonl", "instances", "a b", "..x"] {
            let d = layout.dir_or_new(name).unwrap();
            assert!(d.starts_with(root.join("instances")), "{name}: {}", d.display());
            std::fs::write(d.join("instance.json"), serde_json::json!({"id": name}).to_string()).unwrap();
        }
        assert!(!root.join("blobs").exists());
        let found: Vec<String> = super::scan(&root).into_iter().map(|(n, _)| n).collect();
        assert_eq!(found.len(), 5);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `--fresh` sets a run aside only when no runtime runs over it: with the lock held its files
    /// stay where they are; once it is released they move under `retired/`.
    #[test]
    fn starting_over_refuses_a_run_directory_a_runtime_holds() {
        let root = std::env::temp_dir().join(format!("aff-layout-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("commit.jsonl"), "{}\n").unwrap();
        let lock = std::fs::File::create(root.join("runtime.lock")).unwrap();
        lock.try_lock().unwrap();
        let error = super::set_aside(&root).unwrap_err();
        assert!(error.contains("in use by another runtime"), "{error}");
        assert!(root.join("commit.jsonl").exists());
        lock.unlock().unwrap();
        drop(lock);
        super::set_aside(&root).unwrap();
        assert!(!root.join("commit.jsonl").exists());
        // A directory set aside holds no run (`holds`), lock file included.
        assert_eq!(super::holds(&root, 9).unwrap(), super::Holds::Nothing);
        let _ = std::fs::remove_dir_all(&root);
    }
}
