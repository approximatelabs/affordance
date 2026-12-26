//! Group commit: journal lines are written when their inputs are applied and made durable
//! together, by a barrier.
//!
//! A barrier closes the open epoch, syncs every journal written in it (in parallel, so their
//! syncs share the file system's commits; with many of them on a file system whose `syncfs` is
//! trusted, that one call instead), and then appends the cut, each such journal's length, to
//! `<dir>/commit.jsonl`. Stores (`store.jsonl`) are cut the same way, and blob files
//! are synced in the commit before the record covering the first line that refers to them. Only then is the epoch committed. Recovery truncates every
//! journal to the last committed cut. A crash therefore leaves the journals in a state the run
//! passed through. A line survives only together with every line written before it in any
//! journal, and so with everything that caused it.
//!
//! What waits for a commit is what leaves the process: model requests, machine calls, a fresh
//! mount's archiving of an old directory, the answer to an embedder's post and the clock record.
//! A store put does not wait: its record is committed with the lines after it, and a put made
//! again on restore returns the key it already got (`Store::call_for`). A delivery to another instance does not wait. Its line in the receiver's journal is
//! written after the sender's line that caused it, so no cut has the delivery without its cause,
//! and none has the sender's acknowledgement without the delivery.
use super::super::blobs::Unsynced;
use super::*;
use std::fs::File;
use std::path::Path;
use std::sync::{Condvar, Weak};

/// How long a barrier waits after the first line it will cover for more lines to join, unless
/// something waits on it (an effect, a post's answer, a clock write, a drained worker).
const GROUP: Duration = Duration::from_millis(2);
/// The commit log is rewritten as one complete cut when it grows past this.
const COMPACT_BYTES: u64 = 4 << 20;
/// Threads a barrier syncs journals on.
const PARALLEL: usize = 32;
pub(super) const LOG: &str = "commit.jsonl";

/// Each file's place in a cut, by instance id: `(incarnation, generation, bytes)`.
pub(super) type Files = BTreeMap<String, (u64, u64, u64)>;

/// Filename for an instance's journal at compaction generation `generation`.
pub(crate) fn journal_filename(generation: u64) -> String {
    if generation == 0 {
        "journal.jsonl".to_owned()
    } else {
        format!("journal.{generation}.jsonl")
    }
}

/// A committed state of the run's append-only files: every instance's journal and store.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Cut {
    pub journals: Files,
    pub stores: Files,
    /// Instances whose files are shorter than their last commit says (bytes the commit made
    /// durable are gone), with what is missing: each fails its own restore (`recover`).
    pub damaged: BTreeMap<String, String>,
    /// Instances whose journal the commit log names, in the incarnation their record names: their
    /// start was committed, so they are restored. Any other is started anew (nothing it did was
    /// committed, and its record may not be durable).
    pub registered: BTreeSet<String>,
    /// Instances whose start the commit log names but whose `instance.json` recovery could not
    /// read (missing or damaged), with why: one declared or mounted again fails its start instead
    /// of starting anew, which would issue its committed calls again under a new identity.
    pub lost: BTreeMap<String, String>,
}

/// The append-only files a cut covers, and their names in an instance's directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Journal,
    Store,
}
impl Kind {
    fn file(self, generation: u64) -> String {
        match self {
            Kind::Journal => journal_filename(generation),
            Kind::Store => super::super::store::store_filename(generation),
        }
    }
    fn key(self) -> &'static str {
        match self {
            Kind::Journal => "journals",
            Kind::Store => "stores",
        }
    }
}
impl Cut {
    fn of(&self, kind: Kind) -> &Files {
        match kind {
            Kind::Journal => &self.journals,
            Kind::Store => &self.stores,
        }
    }
    fn of_mut(&mut self, kind: Kind) -> &mut Files {
        match kind {
            Kind::Journal => &mut self.journals,
            Kind::Store => &mut self.stores,
        }
    }
}

/// An instance's journal. Only its worker appends to it.
pub(super) struct Journal {
    file: Arc<File>,
    id: String,
    incarnation: u64,
    pub(super) generation: u64,
    len: u64,
    /// The file system it is on (a commit can sync the run's file system at once: `syncfs`).
    dev: Option<u64>,
}

impl Journal {
    #[cfg(test)]
    pub(super) fn new(file: File, id: &str, incarnation: u64) -> Result<Journal, String> {
        Journal::new_gen(file, id, incarnation, 0)
    }
    pub(super) fn new_gen(file: File, id: &str, incarnation: u64, generation: u64) -> Result<Journal, String> {
        let meta = file.metadata().map_err(|e| e.to_string())?;
        Ok(Journal {
            dev: device(&meta),
            file: Arc::new(file),
            id: id.into(),
            incarnation,
            generation,
            len: meta.len(),
        })
    }
}

/// A file written in the open epoch: a journal (its open handle) or a store (by path).
struct Entry {
    file: Result<Arc<File>, PathBuf>,
    incarnation: u64,
    generation: u64,
    len: u64,
    dir: Option<PathBuf>,
    dev: Option<u64>,
    /// Generation rotations require a full sync of new files and `commit.jsonl` even when `fsync: false`
    /// so old generation files are never unlinked before the new generation is durable on disk.
    force_sync: bool,
}

#[derive(Default)]
struct State {
    /// The epoch new lines join.
    open: u64,
    /// The epoch of the latest line written (or journal registered).
    written: u64,
    /// Every line of this epoch or earlier is durable.
    committed: u64,
    dirty: HashMap<(Kind, String), Entry>,
    since: Option<Instant>,
    requested: bool,
    stop: bool,
    /// At the stop, record that every line written is committed.
    close: bool,
    failed: Option<String>,
    /// Instances with effects waiting for a commit, by worker.
    waiting: BTreeMap<usize, BTreeSet<String>>,
}

impl State {
    fn put(&mut self, kind: Kind, id: &str, entry: Entry) {
        match self.dirty.get_mut(&(kind, id.to_string())) {
            Some(old) if old.incarnation == entry.incarnation && old.generation == entry.generation => {
                old.len = entry.len;
                old.file = entry.file;
                if entry.dir.is_some() {
                    old.dir = entry.dir;
                }
                old.force_sync |= entry.force_sync;
            }
            // A remount under the same id or a generation rotation: sync an earlier incarnation's
            // file before replacing it; a superseded generation is about to be unlinked after rotate.
            Some(old) => {
                if old.incarnation != entry.incarnation {
                    let _ = sync_one(old);
                }
                *old = entry;
            }
            None => {
                self.dirty.insert((kind, id.to_string()), entry);
            }
        }
    }
}

pub(super) enum Ready {
    Now,
    Later,
    Failed(String),
}

#[derive(Default)]
pub(super) struct Durable {
    state: Mutex<State>,
    work: std::sync::Condvar,
    done: Condvar,
    failed: AtomicBool,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    unsynced: Mutex<Option<Arc<Unsynced>>>,
    /// How long recent commits took (microseconds, the latest `TIMINGS`) and how many there were.
    timings: Mutex<(VecDeque<u64>, u64, u64)>,
}

/// Commit durations kept for the run's status.
const TIMINGS: usize = 1024;

impl Durable {
    pub(super) fn new() -> Durable {
        Durable {
            state: Mutex::new(State {
                open: 1,
                ..State::default()
            }),
            ..Durable::default()
        }
    }

    /// Write a line. Returns the epoch whose commit makes it durable.
    pub(super) fn append(&self, journal: &mut Journal, line: &[u8]) -> Result<u64, String> {
        if let Some(error) = self.failed() {
            return Err(error);
        }
        (&*journal.file).write_all(line).map_err(|e| e.to_string())?;
        journal.len += line.len() as u64;
        Ok(self.mark(journal, None))
    }

    /// A journal created by this run: the next commit records it (and syncs its directory), and
    /// what the new instance does first waits for that commit.
    pub(super) fn register(&self, journal: &Journal, dir: &Path) {
        self.mark(journal, Some(dir.to_path_buf()));
    }

    /// Atomically promote a compacted generation (`journal.<new_gen>.jsonl` and optional
    /// `store.<new_gen>.jsonl`) into `commit.jsonl` and wait until both the new files and
    /// `commit.jsonl` are synced to disk (even when `fsync: false`).
    pub(super) fn rotate(&self, journal: &Journal, dir: &Path, store: Option<(&Path, u64)>) -> Result<(), String> {
        if let Some(error) = self.failed() {
            return Err(error);
        }
        let epoch = {
            let mut st = super::lock(&self.state);
            let e = st.open;
            st.put(
                Kind::Journal,
                &journal.id,
                Entry {
                    file: Ok(journal.file.clone()),
                    incarnation: journal.incarnation,
                    generation: journal.generation,
                    len: journal.len,
                    dir: Some(dir.to_path_buf()),
                    dev: journal.dev,
                    force_sync: true,
                },
            );
            if let Some((path, len)) = store {
                let dev = std::fs::metadata(path).ok().as_ref().and_then(device);
                st.put(
                    Kind::Store,
                    &journal.id,
                    Entry {
                        file: Err(path.to_path_buf()),
                        incarnation: journal.incarnation,
                        generation: journal.generation,
                        len,
                        dir: Some(dir.to_path_buf()),
                        dev,
                        force_sync: true,
                    },
                );
            }
            st.written = e;
            st.requested = true;
            if st.since.is_none() {
                st.since = Some(Instant::now());
            }
            self.work.notify_one();
            e
        };
        self.wait(epoch)
    }

    fn mark(&self, journal: &Journal, dir: Option<PathBuf>) -> u64 {
        let mut st = super::lock(&self.state);
        let e = st.open;
        st.put(
            Kind::Journal,
            &journal.id,
            Entry {
                file: Ok(journal.file.clone()),
                incarnation: journal.incarnation,
                generation: journal.generation,
                len: journal.len,
                dir,
                dev: journal.dev,
                force_sync: false,
            },
        );
        // A registration counts as written too: the new instance's first calls (from its start,
        // before it has a line) wait for the commit that makes its directory durable, so a power
        // loss cannot bring it back under another id after a machine call it made.
        st.written = e;
        if st.since.is_none() {
            st.since = Some(Instant::now());
            self.work.notify_one();
        }
        e
    }

    /// An instance's store file (`path`) now ends at `len`: the next commit syncs it and records
    /// the length, which recovery truncates the store to. `created`: its directory entry is new.
    /// `writer`: the descriptor that wrote it, which the commit syncs it through.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stored(
        &self,
        id: &str,
        incarnation: u64,
        generation: u64,
        path: &Path,
        writer: Option<std::sync::Arc<File>>,
        len: u64,
        created: bool,
    ) {
        let dev = std::fs::metadata(path).ok().as_ref().and_then(device);
        let mut st = super::lock(&self.state);
        // A store record is written too: a wait for everything written (before a remount moves
        // its file) covers it.
        st.written = st.open;
        let dir = created.then(|| path.parent().unwrap().to_path_buf());
        st.put(
            Kind::Store,
            id,
            Entry {
                file: writer.ok_or_else(|| path.to_path_buf()),
                incarnation,
                generation,
                len,
                dir,
                dev,
                force_sync: false,
            },
        );
        if st.since.is_none() {
            st.since = Some(Instant::now());
            self.work.notify_one();
        }
    }

    /// The epoch of the latest line written (or journal registered) anywhere: its commit covers
    /// everything before now.
    pub(super) fn written(&self) -> u64 {
        super::lock(&self.state).written
    }

    pub(super) fn failed(&self) -> Option<String> {
        if !self.failed.load(Ordering::Acquire) {
            return None;
        }
        super::lock(&self.state).failed.clone()
    }

    pub(super) fn is_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// Whether epoch `e` is committed. If not yet, instance `id` on worker `w` is woken
    /// (`Msg::Durable`) when it is, and a barrier starts at once.
    pub(super) fn watch(&self, w: usize, id: &str, e: u64) -> Ready {
        let mut st = super::lock(&self.state);
        if let Some(error) = &st.failed {
            return Ready::Failed(error.clone());
        }
        if st.committed >= e {
            return Ready::Now;
        }
        st.waiting.entry(w).or_default().insert(id.to_string());
        st.requested = true;
        self.work.notify_one();
        Ready::Later
    }

    /// How long commits take: the count so far, how many synced the file system at once, and the
    /// median, 99th percentile and longest of the latest ones, in milliseconds (for the status).
    pub(super) fn commit_times(&self) -> J {
        let (mut recent, count, syncfs) = {
            let t = super::lock(&self.timings);
            (t.0.iter().copied().collect::<Vec<u64>>(), t.1, t.2)
        };
        recent.sort_unstable();
        let at = |q: f64| {
            recent
                .get(((recent.len().saturating_sub(1)) as f64 * q).round() as usize)
                .map_or(0.0, |us| *us as f64 / 1000.0)
        };
        json!({"count": count, "syncfs": syncfs, "p50_ms": at(0.5), "p99_ms": at(0.99), "max_ms": at(1.0)})
    }

    /// Wait until epoch `e` is committed.
    pub(super) fn wait(&self, e: u64) -> Result<(), String> {
        let mut st = super::lock(&self.state);
        loop {
            if let Some(error) = &st.failed {
                return Err(error.clone());
            }
            if st.committed >= e {
                return Ok(());
            }
            if super::lock(&self.thread).is_none() {
                return Err("the journal barrier is not running".into());
            }
            st.requested = true;
            self.work.notify_one();
            st = super::wait(&self.done, st);
        }
    }

    /// A file written without a sync through `file`, made durable by the next commit through that
    /// descriptor (with its directory entry, when `dir` is given): what waits for that commit waits
    /// for it too. Without a run directory, nothing.
    pub(super) fn defer(&self, path: &Path, file: File, dir: Option<&Path>) {
        if let Some(u) = super::lock(&self.unsynced).as_ref() {
            u.add_open(path, file, dir);
        }
    }

    /// Whether a commit is syncing blob and store files now: a sync started here would wait for it.
    pub(super) fn files_busy(&self) -> bool {
        super::lock(&self.unsynced).as_ref().is_some_and(|u| u.busy())
    }

    /// Sync the blob and store files written so far, on this thread. A failure fails the run,
    /// as a failed commit does: the kernel may report a lost write once, so a later sync of
    /// the same file can succeed with the data gone.
    pub(super) fn sync_files(&self) -> Result<(), String> {
        let unsynced = super::lock(&self.unsynced).clone();
        let Some(Err(error)) = unsynced.map(|u| u.sync_now()) else {
            return Ok(());
        };
        let error = format!("journal durability failed: syncing blob and store files: {error}");
        eprintln!("affordance: {error}");
        let mut st = super::lock(&self.state);
        st.failed.get_or_insert(error.clone());
        self.failed.store(true, Ordering::Release);
        self.done.notify_all();
        Err(error)
    }

    /// A worker has nothing queued: commit what it wrote now rather than after `GROUP`.
    pub(super) fn request(&self) {
        let mut st = super::lock(&self.state);
        if !st.dirty.is_empty() && !st.requested {
            st.requested = true;
            self.work.notify_one();
        }
    }

    /// Start the barrier thread over the run directory, whose journals are the recovered `cut`.
    pub(super) fn start(
        self: &Arc<Self>,
        dir: &Path,
        cut: Cut,
        unsynced: Arc<Unsynced>,
        shared: Weak<Shared>,
        syncfs: bool,
        fsync: bool,
    ) -> Result<(), String> {
        *super::lock(&self.unsynced) = Some(unsynced.clone());
        let fs = if syncfs && fsync {
            File::open(dir)
                .ok()
                .filter(syncfs_is_trusted)
                .and_then(|f| f.metadata().ok().as_ref().and_then(device).map(|dev| (f, dev)))
        } else {
            None
        };
        let mut log = Log {
            path: dir.join(LOG),
            dir: dir.to_path_buf(),
            file: None,
            bytes: 0,
            cut,
            unsynced,
            fs,
            fsync,
            deferred_entries: HashMap::new(),
            deferred_dirs: BTreeSet::new(),
            deferred_log_dir: false,
            #[cfg(test)]
            on_commit: None,
        };
        log.snapshot(0, false)
            .map_err(|e| format!("{}: {e}", log.path.display()))?;
        let me = self.clone();
        let thread = std::thread::Builder::new()
            .name("journal-commit".into())
            .spawn(move || me.run(log, shared))
            .map_err(|e| e.to_string())?;
        *super::lock(&self.thread) = Some(thread);
        Ok(())
    }

    /// Commit everything written, then stop the barrier thread. With `close` (no line can be
    /// written after this), the log records that the journals are complete as they stand: a
    /// restore after a clean shutdown truncates nothing, so the journals stay authoritative.
    pub(super) fn finish(&self, close: bool) -> Result<(), String> {
        {
            let mut st = super::lock(&self.state);
            st.stop = true;
            st.close |= close;
            st.requested = true;
            self.work.notify_one();
        }
        let thread = super::lock(&self.thread).take();
        if let Some(thread) = thread {
            thread.join().map_err(|_| "the journal barrier panicked".to_string())?;
        }
        self.failed().map_or(Ok(()), Err)
    }

    fn fail_on_panic(&self, shared: &Weak<Shared>) {
        let error = "journal durability failed: the journal barrier panicked".to_string();
        // Publish terminal failure and wake all waiters before best-effort stderr output so a
        // broken stderr cannot double-panic and abort the process during unwinding.
        let waiting = {
            let mut st = super::lock(&self.state);
            st.failed.get_or_insert(error.clone());
            self.failed.store(true, Ordering::Release);
            self.done.notify_all();
            std::mem::take(&mut st.waiting)
        };
        if let Some(shared) = shared.upgrade() {
            for (w, ids) in waiting {
                shared.post(w, Msg::Durable(ids.into_iter().collect()));
            }
        }
        let _ = writeln!(std::io::stderr(), "affordance: {error}");
    }

    fn run(&self, mut log: Log, shared: Weak<Shared>) {
        // If the commit thread panics, publish a terminal failure and wake every waiter so
        // `Durable::wait` and queued workers never hang indefinitely.
        struct PanicGuard<'a> {
            barrier: &'a Durable,
            shared: Weak<Shared>,
        }
        impl Drop for PanicGuard<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.barrier.fail_on_panic(&self.shared);
                }
            }
        }
        let _guard = PanicGuard {
            barrier: self,
            shared: shared.clone(),
        };
        loop {
            let (epoch, batch) = {
                let mut st = super::lock(&self.state);
                loop {
                    if !st.dirty.is_empty() {
                        if st.requested || st.stop {
                            break;
                        }
                        let since = st.since.map_or(Duration::ZERO, |s| s.elapsed());
                        if since >= GROUP {
                            break;
                        }
                        st = super::wait_timeout(&self.work, st, GROUP - since).0;
                    } else if st.stop {
                        if st.close
                            && st.failed.is_none()
                            && let Err(error) = log.close()
                        {
                            eprintln!("affordance: journal commit failed: {error}");
                            st.failed = Some(format!("journal durability failed: {error}"));
                            self.failed.store(true, Ordering::Release);
                        }
                        self.done.notify_all();
                        return;
                    } else {
                        st = super::wait(&self.work, st);
                    }
                }
                let e = st.open;
                st.open += 1;
                st.requested = false;
                st.since = None;
                (e, std::mem::take(&mut st.dirty))
            };
            #[cfg(test)]
            if let Some(hook) = log.on_commit.take() {
                hook();
            }
            let started = Instant::now();
            let result = log.commit(epoch, batch);
            {
                let mut t = super::lock(&self.timings);
                if t.0.len() == TIMINGS {
                    t.0.pop_front();
                }
                t.0.push_back(started.elapsed().as_micros() as u64);
                t.1 += 1;
                t.2 += u64::from(matches!(result, Ok(true)));
            }
            let result = result.map(|_| ());
            let failed = result.is_err();
            let waiting = {
                let mut st = super::lock(&self.state);
                match result {
                    Ok(()) => st.committed = epoch,
                    Err(error) => {
                        eprintln!("affordance: journal commit failed: {error}");
                        st.failed = Some(format!("journal durability failed: {error}"));
                        self.failed.store(true, Ordering::Release);
                    }
                }
                self.done.notify_all();
                std::mem::take(&mut st.waiting)
            };
            if let Some(shared) = shared.upgrade() {
                for (w, ids) in waiting {
                    shared.post(w, Msg::Durable(ids.into_iter().collect()));
                }
            }
            if failed {
                return;
            }
        }
    }
}

/// The commit log: one line per barrier with the journals it covered, after a first line with
/// the complete cut.
struct Log {
    path: PathBuf,
    dir: PathBuf,
    file: Option<File>,
    bytes: u64,
    cut: Cut,
    unsynced: Arc<Unsynced>,
    /// The run directory, open for the whole run, and its file system: a commit of many files
    /// syncs that file system through it (`syncfs`). Opened once, so a write error anywhere on
    /// the file system since the run started is reported to it.
    fs: Option<(File, u64)>,
    /// Whether live commits call `fdatasync`/`fsync` (false = buffered writes, synced at close).
    fsync: bool,
    /// Journal and store files written while `fsync == false`, synced on clean shutdown before
    /// `{"closed":true}` is appended to `commit.jsonl`.
    deferred_entries: HashMap<(Kind, String), Entry>,
    /// Directories whose entries were created while `fsync == false`, synced on clean shutdown.
    deferred_dirs: BTreeSet<PathBuf>,
    /// Whether `commit.jsonl`'s directory entry was updated while `fsync == false` and must be
    /// synced on clean shutdown.
    deferred_log_dir: bool,
    #[cfg(test)]
    on_commit: Option<Box<dyn FnOnce() + Send>>,
}

fn record(epoch: u64, cut: &Cut) -> String {
    format!(
        "{}\n",
        json!({"epoch": epoch, "journals": cut.journals, "stores": cut.stores})
    )
}

impl Log {
    /// Replace the log with one line: the complete cut.
    fn snapshot(&mut self, epoch: u64, force_sync: bool) -> std::io::Result<()> {
        let has_compacted =
            self.cut.journals.values().any(|&(_, g, _)| g > 0) || self.cut.stores.values().any(|&(_, g, _)| g > 0);
        let do_sync = self.fsync || force_sync || has_compacted;
        let line = record(epoch, &self.cut);
        let temp = self.path.with_extension("tmp");
        let mut file = File::create(&temp)?;
        file.write_all(line.as_bytes())?;
        if do_sync {
            file.sync_all()?;
        }
        // The log's next appends go through a handle opened before the rename publishes it (it
        // follows the file): nothing that can fail on its own comes after the new log is in place
        // but its directory's sync.
        let append = std::fs::OpenOptions::new().append(true).open(&temp)?;
        std::fs::rename(&temp, &self.path)?;
        self.file = Some(append);
        self.bytes = line.len() as u64;
        if do_sync {
            File::open(&self.dir)?.sync_all()?;
            self.deferred_log_dir = false;
        } else {
            self.deferred_log_dir = true;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        if !self.deferred_entries.is_empty() {
            let entries: Vec<Entry> = self.deferred_entries.drain().map(|(_, e)| e).collect();
            let refs: Vec<&Entry> = entries.iter().collect();
            parallel(&refs, |e| sync_data(e)).map_err(|e| format!("syncing journals and stores: {e}"))?;
        }
        if !self.deferred_dirs.is_empty() {
            let dirs: Vec<PathBuf> = std::mem::take(&mut self.deferred_dirs)
                .into_iter()
                .filter(|d| d.exists())
                .collect();
            parallel(&dirs, |d| {
                File::open(d)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", d.display())))
            })
            .map_err(|e| format!("syncing journal directories: {e}"))?;
        }
        self.unsynced
            .sync_now()
            .map_err(|e| format!("syncing blob and store files: {e}"))?;
        if self.deferred_log_dir {
            File::open(&self.dir)
                .and_then(|f| f.sync_all())
                .map_err(|e| format!("{}: {e}", self.dir.display()))?;
            self.deferred_log_dir = false;
        }
        let file = self.file.as_mut().expect("the commit log is open");
        let done = file
            .write_all(b"{\"closed\":true}\n")
            .and_then(|_| if self.fsync { file.sync_data() } else { file.sync_all() });
        if done.is_err() {
            // Not closed: a restore must cut the journals to the last commit, not trust them.
            let _ = file.set_len(self.bytes).and_then(|_| file.sync_all());
        }
        done.map_err(|e| format!("{}: {e}", self.path.display()))
    }

    /// Make the epoch's files durable and record the cut. `Ok(true)`: the file system was synced
    /// at once.
    fn commit(&mut self, epoch: u64, batch: HashMap<(Kind, String), Entry>) -> Result<bool, String> {
        // Every blob a line in this epoch refers to was added before the line was written, so
        // before the epoch closed: it is in this set, synced with the journals and stores,
        // before the record that commits them.
        // (A worker writing a recovery image may be syncing some of them now: this waits for it.)
        // The files, then the directory entries of the journals created in this epoch: each
        // directory once (every new instance's entry is in `instances/`).
        let mut files: Vec<&Entry> = batch.values().collect();
        let force_sync = files.iter().any(|e| e.force_sync);
        let do_sync = self.fsync || force_sync;
        let mut whole = false;
        if do_sync {
            // The directory entries of the journals created in this epoch: each directory once (every
            // new instance's entry is in `instances/`).
            let mut dirs: Vec<&Path> = files
                .iter()
                .filter_map(|e| e.dir.as_deref())
                .flat_map(|d| [Some(d), d.parent()])
                .flatten()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            // Many files on the run's file system: one `syncfs` makes all of them durable, with every
            // directory entry on that file system and the blob and record files waiting to be synced
            // there, where one sync per file grows with the fleet. Files and directories elsewhere,
            // and a commit of few files, are synced one by one.
            let on_fs = |p: &Path, dev: u64| std::fs::metadata(p).ok().as_ref().and_then(device) == Some(dev);
            match &self.fs {
                Some((fs, dev))
                    if files.iter().filter(|e| e.dev == Some(*dev)).count() + self.unsynced.len() >= SYNCFS_FROM =>
                {
                    self.unsynced
                        .sync_with(|pending_files, pending_dirs, open| {
                            sync_file_system(fs).map_err(std::io::Error::other)?;
                            // Files written through a kept descriptor elsewhere are synced through it.
                            let open_elsewhere: Vec<&(PathBuf, File)> =
                                open.iter().filter(|(p, _)| !on_fs(p, *dev)).collect();
                            open_elsewhere.iter().try_for_each(|(p, f)| {
                                f.sync_data()
                                    .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", p.display())))
                            })?;
                            let elsewhere = |set: &BTreeSet<PathBuf>| -> BTreeSet<PathBuf> {
                                set.iter().filter(|p| !on_fs(p, *dev)).cloned().collect()
                            };
                            super::super::blobs::sync_all_paths(&elsewhere(pending_files))?;
                            super::super::blobs::sync_all_dirs(&elsewhere(pending_dirs))
                        })
                        .map_err(|e| e.to_string())?;
                    whole = true;
                    files.retain(|e| e.dev != Some(*dev));
                    dirs.retain(|d| !on_fs(d, *dev));
                }
                _ => self.unsynced.sync_now().map_err(|e| e.to_string())?,
            }
            parallel(&files, |e| sync_data(e)).map_err(|e| e.to_string())?;
            parallel(&dirs, |d| {
                File::open(d)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", d.display())))
            })
            .map_err(|e| e.to_string())?;
            if force_sync && self.deferred_log_dir {
                File::open(&self.dir)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| format!("{}: {e}", self.dir.display()))?;
                self.deferred_log_dir = false;
            }
        } else {
            // Buffered durability: keep every written journal, store, blob and directory queued
            // so clean shutdown (and any recovery-image write) syncs them before closing the log,
            // while releasing open blob descriptors so FD usage stays bounded.
            self.unsynced.release_open();
            for e in &files {
                if let Some(d) = e.dir.as_deref() {
                    self.deferred_dirs.insert(d.to_path_buf());
                    if let Some(parent) = d.parent() {
                        self.deferred_dirs.insert(parent.to_path_buf());
                    }
                }
            }
        }
        let mut changes = Cut::default();
        for ((kind, id), e) in batch {
            let (new_inc, new_gen, entry_forced) = (e.incarnation, e.generation, e.force_sync);
            changes.of_mut(kind).insert(id.clone(), (new_inc, new_gen, e.len));
            self.cut.of_mut(kind).insert(id.clone(), (new_inc, new_gen, e.len));
            if !self.fsync {
                if entry_forced {
                    // Already synced during this forced rotation; drop any stale deferred handle
                    // to the previous generation so it can be unlinked cleanly.
                    self.deferred_entries.remove(&(kind, id));
                } else if let Some(old) = self.deferred_entries.insert((kind, id), e) {
                    // If a remount replaced an older incarnation before shutdown, keep its
                    // directory synced and sync the retired file if still present.
                    if let Some(d) = old.dir.as_deref() {
                        if let Some(parent) = d.parent() {
                            self.deferred_dirs.insert(parent.to_path_buf());
                        }
                        self.deferred_dirs.insert(d.to_path_buf());
                    }
                    if old.incarnation != new_inc {
                        let _ = sync_data(&old);
                    }
                }
            }
        }
        let written = if self.bytes > COMPACT_BYTES {
            self.snapshot(epoch, force_sync)
        } else {
            let line = record(epoch, &changes);
            let file = self.file.as_mut().expect("the commit log is open");
            let done = if force_sync && !self.fsync {
                file.write_all(line.as_bytes()).and_then(|_| file.sync_all())
            } else if do_sync {
                file.write_all(line.as_bytes()).and_then(|_| file.sync_data())
            } else {
                file.write_all(line.as_bytes())
            };
            if done.is_err() {
                // The run fails and reports this commit as not made: its record must not stay
                // in the file (or the page cache) for a restore to read as committed. Best
                // effort; if this fails too, the error already ends the run.
                let _ = file.set_len(self.bytes).and_then(|_| file.sync_all());
                return done
                    .map(|()| false)
                    .map_err(|e| format!("{}: {e}", self.path.display()));
            }
            self.bytes += line.len() as u64;
            done
        };
        written.map_err(|e| format!("{}: {e}", self.path.display()))?;
        Ok(whole)
    }
}

fn sync_data(e: &Entry) -> std::io::Result<()> {
    match &e.file {
        Ok(file) => file.sync_data(),
        Err(path) => File::open(path)
            .and_then(|f| f.sync_data())
            .map_err(|err| std::io::Error::new(err.kind(), format!("{}: {err}", path.display()))),
    }
}

/// A file and, for a journal this run created, its directory entry and its directory's.
fn sync_one(e: &Entry) -> std::io::Result<()> {
    sync_data(e)?;
    if let Some(dir) = &e.dir {
        File::open(dir)?.sync_all()?;
        if let Some(parent) = dir.parent() {
            File::open(parent)?.sync_all()?;
        }
    }
    Ok(())
}

/// Run `f` on every item, on up to `PARALLEL` threads (syncs run together share the file
/// system's commits).
fn parallel<T: std::marker::Sync>(
    items: &[T],
    f: impl Fn(&T) -> std::io::Result<()> + std::marker::Sync,
) -> std::io::Result<()> {
    if items.len() <= 1 {
        return items.iter().try_for_each(&f);
    }
    let chunk = items.len().div_ceil(PARALLEL);
    let f = &f;
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().try_for_each(f)))
            .collect();
        handles.into_iter().try_for_each(|h| {
            h.join()
                .unwrap_or_else(|_| Err(std::io::Error::other("a journal sync panicked")))
        })
    })
}

/// A commit covering at least this many files on the run's file system syncs it at once.
const SYNCFS_FROM: usize = 16;

fn device(meta: &std::fs::Metadata) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Whether one `syncfs` on the run directory makes its files durable and reports their write
/// errors, as syncing each one would. Only on Linux 5.17 and later (earlier, a failed journal
/// commit of the file system is not reported) and on file systems whose sync writes everything
/// out: ext4, btrfs and f2fs. Not on FUSE (a sync the server is never asked for), overlayfs
/// (errors of the layer below are not reported), network or memory file systems.
fn syncfs_is_trusted(dir: &File) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let mut parts = release.trim().split(|c: char| !c.is_ascii_digit());
        let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        if (major, minor) < (5, 17) {
            return false;
        }
        unsafe extern "C" {
            fn fstatfs(fd: i32, buf: *mut u64) -> i32;
        }
        // `struct statfs` begins with `f_type` (a long) on Linux; 32 words hold all of it.
        let mut buf = [0u64; 32];
        // Safety: `dir` is open and `buf` is larger than `struct statfs`.
        if unsafe { fstatfs(dir.as_raw_fd(), buf.as_mut_ptr()) } != 0 {
            return false;
        }
        // ext4's magic is ext2's and ext3's too; their sync writes everything out as well. XFS is
        // left out: a file on its realtime device is flushed by the file's sync, not the file
        // system's.
        const EXT4: u64 = 0xEF53;
        const BTRFS: u64 = 0x9123_683E;
        const F2FS: u64 = 0xF2F5_2010;
        matches!(buf[0], EXT4 | BTRFS | F2FS)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
        false
    }
}

#[cfg(target_os = "linux")]
fn sync_file_system(fs: &File) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn syncfs(fd: i32) -> i32;
    }
    // Safety: `fs` is an open descriptor for the whole call.
    if unsafe { syncfs(fs.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(format!("syncfs: {}", std::io::Error::last_os_error()))
    }
}

#[cfg(not(target_os = "linux"))]
fn sync_file_system(_: &File) -> Result<(), String> {
    unreachable!("syncfs is used only on Linux")
}

/// The last committed cut in a commit log (`None`: there is no log), and whether the run that
/// wrote it shut down with everything committed (`closed`: nothing is past the cut). Only the
/// final line may be torn: it is the barrier a crash interrupted, whose cut was never committed.
/// A bad line before it is damage, not an older cut, and is refused (as `jsonl.rs` refuses a bad
/// journal line).
fn read_log(path: &Path) -> Result<Option<(Cut, bool)>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut cut = Cut::default();
    let mut lines = bytes.split_inclusive(|&b| b == b'\n').peekable();
    let mut at = 0;
    while let Some(line) = lines.next() {
        // A record is a cut (an epoch with its journals and stores) or the closing record; any
        // other shape is damage, as a line that is not JSON is.
        let record = |v: &J| {
            let Some(o) = v.as_object() else { return false };
            if o.len() == 1 && v["closed"] == true {
                return true;
            }
            o.len() == 3
                && v["epoch"].is_u64()
                && [Kind::Journal, Kind::Store].iter().all(|k| {
                    v[k.key()].as_object().is_some_and(|files| {
                        files
                            .values()
                            .all(|f| f.as_array().is_some_and(|f| f.len() == 3 && f.iter().all(J::is_u64)))
                    })
                })
        };
        // A last line that is not JSON (or has no newline) is the barrier a crash interrupted:
        // no effect waited on it. A line that is JSON but not a record was written whole and
        // damaged since, and is refused wherever it is.
        let Some(value) = serde_json::from_slice::<J>(line).ok().filter(|_| line.ends_with(b"\n")) else {
            if lines.peek().is_none() {
                break;
            }
            return Err(format!(
                "{}: byte {at}: not a commit record, and lines follow it; refusing to cut the journals",
                path.display()
            ));
        };
        if !record(&value) {
            return Err(format!(
                "{}: byte {at}: a commit record of the wrong shape; refusing to cut the journals",
                path.display()
            ));
        }
        if value["closed"] == true {
            if lines.peek().is_some() {
                return Err(format!(
                    "{}: byte {at}: a closing record with lines after it; refusing to cut the journals",
                    path.display()
                ));
            }
            return Ok(Some((cut, true)));
        }
        for kind in [Kind::Journal, Kind::Store] {
            for (id, file) in value[kind.key()].as_object().into_iter().flatten() {
                let (Some(incarnation), Some(generation), Some(len)) =
                    (file[0].as_u64(), file[1].as_u64(), file[2].as_u64())
                else {
                    return Err(format!("{}: byte {at}: invalid entry for {id}", path.display()));
                };
                cut.of_mut(kind).insert(id.clone(), (incarnation, generation, len));
            }
        }
        at += line.len();
    }
    Ok(Some((cut, false)))
}

/// The lock on a run directory, held until dropped. Recovery truncates the journals and the
/// barrier replaces the commit log, so only one runtime may run over a directory: a second is
/// refused, not queued (a Web Lock taken with `ifAvailable`). The kernel drops the lock with its
/// process, so a crash leaves nothing to clear.
pub(super) struct Owner(File);

/// Own the run directory: an exclusive lock on `<dir>/runtime.lock`.
pub(super) fn own(dir: &Path) -> Result<Owner, String> {
    match crate::runtime::layout::lock(dir)? {
        Some(file) => Ok(Owner(file)),
        None => Err(format!(
            "{}: the run directory is in use by another runtime",
            dir.display()
        )),
    }
}

/// Unlocked, not just closed: a process forked meanwhile (by any thread) holds a copy of the
/// descriptor until it execs, and the lock lasts until its last copy closes.
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Every instance directory of the run directory, by name (`layout::scan`).
fn instances(dir: &Path) -> Vec<(String, PathBuf)> {
    crate::runtime::layout::scan(dir)
}

/// True if `name` is a compacted generation file (`journal.<g>.jsonl`, `checkpoint.<g>.json`,
/// or `store.<g>.jsonl` with `g > 0`).
fn has_nonzero_generation(name: &str) -> bool {
    let parse_gen = |prefix: &str, suffix: &str| {
        name.strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .and_then(|g| g.parse::<u64>().ok())
            .is_some_and(|g| g > 0)
    };
    parse_gen("journal.", ".jsonl") || parse_gen("checkpoint.", ".json") || parse_gen("store.", ".jsonl")
}

/// Truncate every journal and store under `dir` to the last committed cut and return the cut
/// the run starts from. A file the cut does not name (or names for another incarnation) was
/// created after the last commit: it is emptied. Bytes past the cut are kept aside in
/// `uncommitted-journal-<offset>.bin` (or `-store-`). Without a commit log, nothing is truncated.
/// An instance whose `instance.json` cannot be read is left as it is, and keeps its place in the cut:
/// its own restore fails, not the run.
pub(super) fn recover(dir: &Path) -> Result<Cut, String> {
    // After a clean shutdown nothing is cut, but committed bytes must still be there.
    let (committed, closed) = match read_log(&dir.join(LOG))? {
        Some((cut, closed)) => (Some(cut), closed),
        None => (None, false),
    };
    if committed.is_none() {
        for (id, path) in instances(dir) {
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                        continue;
                    };
                    if has_nonzero_generation(&name) {
                        return Err(format!(
                            "{}: {} is missing, but {id} has compacted generation file {name}; refusing to recover without {LOG}",
                            dir.display(),
                            LOG
                        ));
                    }
                }
            }
        }
    }
    let mut cut = Cut::default();
    let mut scanned = BTreeSet::new();
    for (id, path) in instances(dir) {
        scanned.insert(id.clone());
        let saved = std::fs::read(path.join("instance.json"))
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice::<J>(&b).map_err(|e| e.to_string()));
        // A record without its incarnation is damaged as an unreadable one is: read as "never
        // committed", its instance would start anew and repeat what it did.
        let saved = saved.and_then(|v| {
            v["incarnation"]
                .as_u64()
                .ok_or_else(|| "it names no incarnation".to_string())
        });
        let incarnation = match saved {
            Ok(incarnation) => incarnation,
            Err(e) => {
                eprintln!("{id}: instance.json is unreadable ({e}); its journal and store are left as they are");
                for kind in [Kind::Journal, Kind::Store] {
                    if let Some(&at) = committed.as_ref().and_then(|c| c.of(kind).get(&id)) {
                        cut.of_mut(kind).insert(id.clone(), at);
                    }
                }
                // Its start was committed: it fails, as a lost one does, instead of starting anew.
                // Unless that incarnation was set aside (a replacement whose new record was being
                // written when the run stopped).
                let committed_at = committed.as_ref().and_then(|c| c.journals.get(&id)).map(|&(i, _, _)| i);
                if let Some(incarnation) = committed_at
                    && !crate::runtime::layout::retired_incarnations(dir).contains(&(id.clone(), incarnation))
                {
                    cut.lost.insert(
                        id.clone(),
                        format!("its start was committed but its instance.json is damaged ({e}), so it is not started anew (restore its files from a copy, or start over with --fresh)"),
                    );
                }
                continue;
            }
        };
        // Its start was committed: the log names its journal in this incarnation. One that is
        // not registered is started anew: its files are cut back here and left out of the cut,
        // so the next commit log does not name it either (a second crash must not promote it).
        let registered = committed.is_none()
            || committed
                .as_ref()
                .and_then(|c| c.journals.get(&id))
                .is_some_and(|&(i, _, _)| i == incarnation);
        if registered {
            cut.registered.insert(id.clone());
        }
        let active_journal_gen = committed
            .as_ref()
            .and_then(|c| c.journals.get(&id))
            .and_then(|&(i, g, _)| (i == incarnation).then_some(g))
            .unwrap_or(0);
        let active_store_gen = committed
            .as_ref()
            .and_then(|c| c.stores.get(&id))
            .and_then(|&(i, g, _)| (i == incarnation).then_some(g))
            .unwrap_or(active_journal_gen);
        for kind in [Kind::Journal, Kind::Store] {
            let named = committed
                .as_ref()
                .and_then(|c| c.of(kind).get(&id))
                .and_then(|&(i, g, n)| (i == incarnation).then_some((g, n)));
            let generation = named.map_or(
                match kind {
                    Kind::Journal => active_journal_gen,
                    Kind::Store => active_store_gen,
                },
                |(g, _)| g,
            );
            let file_name = kind.file(generation);
            let file = path.join(&file_name);
            if committed.is_none() {
                end_last_line(&id, &file, kind);
            }
            let len = std::fs::metadata(&file).map(|m| m.len()).ok();
            let keep = match (&committed, named) {
                (None, _) => len.unwrap_or(0),
                (Some(_), Some((_, n))) => n,
                (Some(_), None) => 0,
            };
            // Committed bytes that are gone, or a committed file (even empty at a compacted
            // generation) that was removed: what it recorded is lost or its active generation
            // cannot be verified, so refuse to restore or fall back to an earlier generation.
            // A commit covers whole lines, so one that does not end a line was changed since.
            let why = if len.is_none() && named.is_some() {
                Some(format!(
                    "{file_name} is missing, though its last commit recorded generation {generation} ({keep} bytes): refusing to fall back to an earlier generation (restore its files from a copy)"
                ))
            } else if len.unwrap_or(0) < keep {
                Some(format!(
                    "{file_name} is {} bytes, shorter than its last commit ({keep} bytes): committed inputs are missing, so it is not restored (restore its files from a copy)",
                    len.unwrap_or(0)
                ))
            } else if !ends_a_line(&file, keep) {
                Some(format!(
                    "{file_name} has no line end at its last commit ({keep} bytes): committed inputs are damaged, so it is not restored (restore its files from a copy)"
                ))
            } else {
                None
            };
            if let Some(why) = why {
                eprintln!("{id}: {why}");
                cut.damaged.insert(id.clone(), why);
                cut.of_mut(kind).insert(id.clone(), (incarnation, generation, keep));
                continue;
            }
            let Some(len) = len else { continue };
            // Closed cleanly: the files stand as they are (lines added since are taken); the
            // baseline stays what was committed.
            if keep < len && !closed {
                let saved = set_aside(&file, keep).map_err(|e| format!("{}: {e}", file.display()))?;
                eprintln!("{id}: {file_name} cut to its last commit, {len} -> {keep} bytes (the rest is in {saved})");
            }
            if registered {
                cut.of_mut(kind).insert(id.clone(), (incarnation, generation, keep));
            }
        }
        // Remove stale generation files left behind by a crash during compaction rotation
        // (either partial `gen+1` files before commit, or superseded `gen` files after commit).
        if registered && committed.is_some() && !cut.damaged.contains_key(&id) {
            cleanup_stale_generations(&path, active_journal_gen, active_store_gen);
        }
    }
    // What the log says of an instance not found (its record unreadable, so its name unknown) is
    // kept as it is: its files stay untouched, and a later recovery still knows their commit.
    if let Some(c) = &committed {
        for kind in [Kind::Journal, Kind::Store] {
            for (id, at) in c.of(kind).iter().filter(|(id, _)| !scanned.contains(*id)) {
                cut.of_mut(kind).entry(id.clone()).or_insert(*at);
            }
        }
        // A child's name is also left behind when it, or its parent, is mounted anew and the old
        // tree set aside: that incarnation's record is then under `retired/`, and it is no loss.
        let retired = crate::runtime::layout::retired_incarnations(dir);
        for (id, _) in c.of(Kind::Journal).iter().filter(|(id, (incarnation, _, _))| {
            !scanned.contains(*id) && (!id.contains('/') || !retired.contains(&((*id).clone(), *incarnation)))
        }) {
            cut.lost.insert(
                id.clone(),
                "its start was committed but its instance.json is missing or unreadable, so it is not started anew (restore its files from a copy, or start over with --fresh)".into(),
            );
        }
    }
    Ok(cut)
}

/// Parse the generation number of a versioned `journal`, `store`, or `checkpoint` file.
fn generation_of(name: &str, stem: &str, ext: &str) -> Option<u64> {
    let base = format!("{stem}.{ext}");
    if name == base {
        return Some(0);
    }
    let rest = name
        .strip_prefix(stem)?
        .strip_prefix('.')?
        .strip_suffix(ext)?
        .strip_suffix('.')?;
    (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        .then(|| rest.parse::<u64>().ok())
        .flatten()
}

/// Remove stale generation files left behind by an interrupted compaction rotation.
fn cleanup_stale_generations(dir: &Path, active_journal_gen: u64, active_store_gen: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let stale = generation_of(&name, "journal", "jsonl").is_some_and(|g| g != active_journal_gen)
            || generation_of(&name, "checkpoint", "json").is_some_and(|g| g != active_journal_gen)
            || generation_of(&name, "store", "jsonl").is_some_and(|g| g != active_store_gen);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether a line of the file ends at byte `at`, or none comes before it. True of a file that
/// cannot be read: the instance's restore says why.
fn ends_a_line(file: &Path, at: u64) -> bool {
    use std::os::unix::fs::FileExt;
    let mut last = [0];
    let read = |file: File| file.read_exact_at(&mut last, at - 1);
    at == 0 || File::open(file).and_then(read).is_err() || last == [b'\n']
}

/// Without a commit log a file's own records are what was committed. A last line without its end is
/// completed, or moved aside if a crash cut it, before the first commit records the file's length.
/// A file with anything else wrong stays as it is, and the instance's restore refuses it.
fn end_last_line(id: &str, file: &Path, kind: Kind) {
    let len = std::fs::metadata(file).map_or(0, |m| m.len());
    if ends_a_line(file, len) {
        return;
    }
    let kind = match kind {
        Kind::Journal => "journal",
        Kind::Store => "store",
    };
    let rows = crate::runtime::jsonl::JsonLines::<J>::open(file, kind, 0);
    let errors = rows.map(|rows| rows.into_iter().flatten().find_map(Result::err));
    if let Err(e) | Ok(Some(e)) = errors {
        eprintln!("{id}: {e}");
    }
}

/// Move a file's bytes past `keep`, where its last commit ends, into a new file beside it, and return that file's name.
fn set_aside(journal: &Path, keep: u64) -> std::io::Result<String> {
    let kind = journal.file_stem().and_then(|s| s.to_str()).unwrap_or("journal");
    use std::io::{Read, Seek, SeekFrom};
    let parent = journal.parent().unwrap();
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(journal)?;
    let mut tail = vec![];
    file.seek(SeekFrom::Start(keep))?;
    file.read_to_end(&mut tail)?;
    let mut number = 0;
    let (mut saved, name) = loop {
        let name = if number == 0 {
            format!("uncommitted-{kind}-{keep}.bin")
        } else {
            format!("uncommitted-{kind}-{keep}-{number}.bin")
        };
        match std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(parent.join(&name))
        {
            Ok(file) => break (file, name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(e) => return Err(e),
        }
    };
    saved.write_all(&tail)?;
    saved.sync_all()?;
    File::open(parent)?.sync_all()?;
    crate::runtime::jsonl::cut_back(&file, keep, keep)?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aff-durable-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// An instance's directory in a test run directory (its id is a label: any directory name).
    fn at(root: &Path, id: &str) -> PathBuf {
        root.join("instances")
            .join(crate::runtime::exec::instance_component(id))
    }
    fn instance(root: &Path, id: &str, incarnation: u64, journal: &str) {
        let d = at(root, id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("instance.json"),
            json!({"id": id, "incarnation": incarnation}).to_string(),
        )
        .unwrap();
        std::fs::write(d.join("journal.jsonl"), journal).unwrap();
    }

    /// Recovery cuts every journal to the last whole commit line: past it, lines are set aside;
    /// a journal of another incarnation (a remount after the commit) or one the cut does not
    /// name (created after it) is emptied; children are found inside their parents.
    #[test]
    fn recovery_truncates_every_journal_to_the_last_committed_cut() {
        let d = dir("cut");
        instance(&d, "a", 7, "1\n2\n3\n");
        instance(&d, "a/kid", 8, "k1\nk2\n");
        instance(&d, "b", 9, "x\n");
        instance(&d, "c", 3, "new\n");
        std::fs::write(at(&d, "a").join("store.jsonl"), "s1\ns2\n").unwrap();
        std::fs::write(
            d.join(LOG),
            concat!(
                "{\"epoch\":0,\"journals\":{\"a\":[7,0,2],\"b\":[5,0,2]},\"stores\":{}}\n",
                "{\"epoch\":1,\"journals\":{\"a\":[7,0,4],\"a/kid\":[8,0,3]},\"stores\":{\"a\":[7,0,3]}}\n",
                "{\"epoch\":2,\"journals\":{\"a\":[7,0,6]"
            ),
        )
        .unwrap();
        let cut = recover(&d).unwrap();
        // `b` (another incarnation than the one committed) and `c` (never committed) are cut to
        // nothing and left out: their starts were not committed, so they start anew.
        assert_eq!(
            cut.journals,
            Files::from([("a".into(), (7, 0, 4)), ("a/kid".into(), (8, 0, 3))])
        );
        assert_eq!(cut.registered, BTreeSet::from(["a".into(), "a/kid".into()]));
        assert_eq!(cut.stores, Files::from([("a".into(), (7, 0, 3))]));
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("store.jsonl")).unwrap(),
            "s1\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("uncommitted-store-3.bin")).unwrap(),
            "s2\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("journal.jsonl")).unwrap(),
            "1\n2\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("uncommitted-journal-4.bin")).unwrap(),
            "3\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "a/kid").join("journal.jsonl")).unwrap(),
            "k1\n"
        );
        assert_eq!(std::fs::read_to_string(at(&d, "b").join("journal.jsonl")).unwrap(), "");
        assert_eq!(std::fs::read_to_string(at(&d, "c").join("journal.jsonl")).unwrap(), "");
        // Recovering again changes nothing; without a log nothing is cut.
        assert_eq!(recover(&d).unwrap(), cut);
        std::fs::remove_file(d.join(LOG)).unwrap();
        std::fs::write(at(&d, "a").join("journal.jsonl"), "1\n2\n3\n").unwrap();
        assert_eq!(recover(&d).unwrap().journals["a"], (7, 0, 6));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Without a log, a last line without its end is repaired before the first commit records the
    /// file's length: a crash right after that commit leaves the file as the commit says.
    #[test]
    fn a_last_line_is_repaired_before_the_first_commit_records_a_length() {
        for (tail, journal) in [("{\"cut", "1\n2\n"), ("3", "1\n2\n3\n")] {
            let d = dir("unlogged");
            instance(&d, "a", 7, &format!("1\n2\n{tail}"));
            let first = recover(&d).unwrap();
            assert_eq!(first.journals["a"], (7, 0, journal.len() as u64));
            let file = at(&d, "a").join("journal.jsonl");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), journal);
            std::fs::write(d.join(LOG), record(0, &first)).unwrap();
            assert_eq!(recover(&d).unwrap(), first);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// Only the last line of the log may be torn. A bad line with lines after it is damage, not
    /// an older cut: recovery refuses it and truncates nothing (reading it as a cut emptied `b`
    /// and cut `a` back to its first commit, silently).
    #[test]
    fn a_corrupt_line_before_the_last_is_refused_not_read_as_a_cut() {
        let d = dir("corrupt");
        instance(&d, "a", 7, "1\n2\n3\n");
        instance(&d, "b", 9, "x\ny\n");
        let first = "{\"epoch\":0,\"journals\":{\"a\":[7,0,2]},\"stores\":{}}\n";
        std::fs::write(
            d.join(LOG),
            format!("{first}{{\"epoch\":1,\"jour\n{{\"epoch\":2,\"journals\":{{\"a\":[7,0,6],\"b\":[9,0,4]}}}}\n"),
        )
        .unwrap();
        let error = recover(&d).unwrap_err();
        assert!(error.contains(&format!("byte {}", first.len())), "{error}");
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("journal.jsonl")).unwrap(),
            "1\n2\n3\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "b").join("journal.jsonl")).unwrap(),
            "x\ny\n"
        );
        // A record of the wrong shape is refused the same way.
        std::fs::write(d.join(LOG), format!("{first}[1]\n{first}")).unwrap();
        assert!(recover(&d).is_err());
        // The same bad bytes as the last line are a torn barrier: the cut before them holds.
        std::fs::write(d.join(LOG), format!("{first}{{\"epoch\":1,\"jour\n")).unwrap();
        assert_eq!(recover(&d).unwrap().journals, Files::from([("a".into(), (7, 0, 2))]));
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("journal.jsonl")).unwrap(),
            "1\n"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An instance whose `instance.json` cannot be read is not taken for incarnation 0 (and
    /// emptied): its files are left as they are, and it keeps its place in the cut.
    #[test]
    fn an_unreadable_agent_json_leaves_its_instance_untouched() {
        let d = dir("unreadable");
        instance(&d, "a", 7, "1\n2\n3\n");
        instance(&d, "b", 9, "x\ny\n");
        std::fs::write(at(&d, "a").join("instance.json"), "{\"id\":\"a\",\"incarn").unwrap();
        std::fs::write(
            d.join(LOG),
            "{\"epoch\":0,\"journals\":{\"a\":[7,0,2],\"b\":[9,0,2]},\"stores\":{}}\n",
        )
        .unwrap();
        let cut = recover(&d).unwrap();
        assert_eq!(
            cut.journals,
            Files::from([("a".into(), (7, 0, 2)), ("b".into(), (9, 0, 2))])
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "a").join("journal.jsonl")).unwrap(),
            "1\n2\n3\n"
        );
        assert_eq!(
            std::fs::read_to_string(at(&d, "b").join("journal.jsonl")).unwrap(),
            "x\n"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// One owner at a time. Dropping the owner releases the lock even while a copy of its
    /// descriptor lives on (a process another thread forked, before it execs): closing alone
    /// left the next runtime in this process refused.
    #[test]
    fn the_owner_releases_the_directory_when_dropped() {
        let d = dir("owner");
        let owner = own(&d).unwrap();
        assert!(own(&d).err().is_some_and(|e| e.contains("in use by another runtime")));
        let forked = owner.0.try_clone().unwrap();
        drop(owner);
        let again = own(&d).unwrap();
        drop((forked, again));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An instance whose start was never committed stays unregistered across crashes: the cut a
    /// restarted run writes first does not name it, so a second crash does not promote it to a
    /// restored instance.
    #[test]
    fn an_uncommitted_start_stays_uncommitted_after_a_second_crash() {
        let d = dir("twice");
        instance(&d, "a", 1, "1\n");
        instance(&d, "x", 5, "never committed\n");
        std::fs::write(
            d.join(LOG),
            "{\"epoch\":0,\"journals\":{\"a\":[1,0,2]},\"stores\":{}}\n",
        )
        .unwrap();
        let first = recover(&d).unwrap();
        assert!(first.registered.contains("a") && !first.registered.contains("x"));
        // The restarted run writes its first log (the recovered cut), then dies.
        let durable = Arc::new(Durable::new());
        durable
            .start(&d, first, Default::default(), Weak::new(), true, true)
            .unwrap();
        durable.finish(false).unwrap();
        let second = recover(&d).unwrap();
        assert!(second.registered.contains("a"));
        assert!(
            !second.registered.contains("x"),
            "x was promoted by the restarted run's log"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A new instance's first calls come before it has written a line. They wait for the commit
    /// that makes its journal's directory durable: registering it is a write they wait on.
    #[test]
    fn a_new_instances_first_calls_wait_for_its_registration() {
        let d = dir("register");
        let durable = Arc::new(Durable::new());
        let cut = recover(&d).unwrap();
        // Created after recovery, as a new instance is: only its registration names it.
        instance(&d, "a", 1, "");
        assert!(!cut.journals.contains_key("a"));
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(at(&d, "a").join("journal.jsonl"))
            .unwrap();
        let journal = Journal::new(file, "a", 1).unwrap();
        // Registered before any commit can run: its first call is held, not issued.
        durable.register(&journal, &at(&d, "a"));
        let e = durable.written();
        assert!(e > 0, "the registration is something to wait for");
        assert!(matches!(durable.watch(0, "a", e), Ready::Later));
        // The commit that records it releases the call.
        durable
            .start(&d, cut, Default::default(), Weak::new(), true, true)
            .unwrap();
        durable.wait(e).unwrap();
        assert!(matches!(durable.watch(0, "a", e), Ready::Now));
        durable.finish(false).unwrap();
        assert_eq!(read_log(&d.join(LOG)).unwrap().unwrap().0.journals["a"], (1, 0, 0));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A commit of many new journals syncs the run's file system once (where that is trusted to
    /// make them durable) and records each one; a commit of fewer files syncs them one by one.
    /// On a real disk (under `target/`): `/tmp` may be a memory file system, where syncs do
    /// nothing and `syncfs` is not used.
    #[test]
    fn a_commit_of_many_journals_syncs_the_file_system_once_and_records_them_all() {
        let root = affordance_test_support::repository()
            .join("target")
            .join(format!("aff-durable-syncfs-{}", std::process::id()));
        for (n, whole) in [(SYNCFS_FROM - 1, false), (SYNCFS_FROM + 4, true)] {
            let d = root.join(n.to_string());
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let trusted = syncfs_is_trusted(&File::open(&d).unwrap());
            let durable = Arc::new(Durable::new());
            let cut = recover(&d).unwrap();
            let ids: Vec<String> = (0..n).map(|i| format!("i{i}")).collect();
            let mut journals = vec![];
            for id in &ids {
                instance(&d, id, 1, "");
                let file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(at(&d, id).join("journal.jsonl"))
                    .unwrap();
                let journal = Journal::new(file, id, 1).unwrap();
                // New journals: the commit makes their directory entries durable too.
                durable.register(&journal, &at(&d, id));
                journals.push(journal);
            }
            // Written before the commit thread starts, so one commit covers them all.
            let e = journals
                .iter_mut()
                .map(|j| durable.append(j, b"line\n").unwrap())
                .max()
                .unwrap();
            durable
                .start(&d, cut, Default::default(), Weak::new(), true, true)
                .unwrap();
            durable.wait(e).unwrap();
            let times = durable.commit_times();
            durable.finish(false).unwrap();
            assert_eq!(times["count"], 1, "{times}");
            assert_eq!(times["syncfs"], u64::from(whole && trusted), "{n} files: {times}");
            let cut = read_log(&d.join(LOG)).unwrap().unwrap().0;
            for id in &ids {
                assert_eq!(cut.journals[id], (1, 0, 5), "{id}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Lines join the open epoch; a commit covers them, wakes the waiting instances' workers
    /// and is recorded in the log, which recovery reads back.
    #[test]
    fn a_barrier_commits_what_was_written_and_records_the_cut() {
        let d = dir("barrier");
        instance(&d, "a", 1, "");
        let durable = Arc::new(Durable::new());
        durable
            .start(&d, recover(&d).unwrap(), Default::default(), Weak::new(), true, true)
            .unwrap();
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(at(&d, "a").join("journal.jsonl"))
            .unwrap();
        let mut journal = Journal::new(file, "a", 1).unwrap();
        assert!(matches!(durable.watch(0, "a", 0), Ready::Now));
        let e = durable.append(&mut journal, b"one\n").unwrap();
        assert_eq!(durable.written(), e);
        durable.wait(e).unwrap();
        assert!(matches!(durable.watch(0, "a", e), Ready::Now));
        let e2 = durable.append(&mut journal, b"two\n").unwrap();
        assert!(e2 > e);
        durable.finish(false).unwrap();
        assert_eq!(read_log(&d.join(LOG)).unwrap().unwrap().0.journals["a"], (1, 0, 8));
        // A clean shutdown closes the log: the journals are complete as they stand.
        let durable = Arc::new(Durable::new());
        durable
            .start(&d, recover(&d).unwrap(), Default::default(), Weak::new(), true, true)
            .unwrap();
        durable.finish(true).unwrap();
        assert!(read_log(&d.join(LOG)).unwrap().unwrap().1, "closed");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A commit record of the wrong shape before the last line is damage, as a line that is not
    /// JSON is: the journals are not cut by what is left.
    #[test]
    fn a_record_of_the_wrong_shape_is_refused() {
        let d = dir("shape");
        let good = r#"{"epoch":1,"journals":{"a":[1,0,100]},"stores":{}}"#;
        for bad in [
            r#"{"epoch":2,"journalx":{"a":[1,0,200]},"stores":{}}"#,
            r#"{"epoch":2,"journals":{"a":[1,0,200]},"storex":{}}"#,
            r#"{"epoch":2,"journals":{"a":[1,0,200]}}"#,
            r#"{"epoch":2,"journals":{"a":[1,0,200]},"stores":{},"closed":true}"#,
            r#"{"epoch":2,"journals":{"a":[1,200]},"stores":{}}"#,
            r#"{"epoch":2,"journals":{"a":[1,0,200,3]},"stores":{}}"#,
            r#"{"closed":true}"#,
            r#"[1,2]"#,
        ] {
            let log = format!("{good}\n{bad}\n{}\n", good.replace("\"epoch\":1", "\"epoch\":3"));
            std::fs::write(d.join(LOG), log).unwrap();
            assert!(read_log(&d.join(LOG)).is_err(), "{bad}");
        }
        // A whole last line of the wrong shape is damage too.
        let wrong = r#"{"epoch":1,"journals":{"a":[7,0,"80"]},"stores":{}}"#;
        std::fs::write(d.join(LOG), format!("{good}\n{wrong}\n")).unwrap();
        assert!(read_log(&d.join(LOG)).is_err(), "{wrong}");
        // The last line may be torn, whatever it holds.
        std::fs::write(d.join(LOG), format!("{good}\n{{\"epoch\":2,\"jour")).unwrap();
        assert_eq!(read_log(&d.join(LOG)).unwrap().unwrap().0.journals["a"], (1, 0, 100));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn waiter_wakes_with_failure_when_commit_thread_panics() {
        let d = dir("commit-panic");
        let cut = recover(&d).unwrap();
        instance(&d, "a", 1, "");
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(at(&d, "a").join("journal.jsonl"))
            .unwrap();
        let journal = Journal::new(file, "a", 1).unwrap();

        let durable = Arc::new(Durable::new());
        durable.register(&journal, &at(&d, "a"));
        let e = durable.written();
        assert!(matches!(durable.watch(0, "a", e), Ready::Later));

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mut log = Log {
            path: d.join(LOG),
            dir: d.clone(),
            file: None,
            bytes: 0,
            cut,
            unsynced: Default::default(),
            fs: None,
            fsync: true,
            deferred_entries: HashMap::new(),
            deferred_dirs: BTreeSet::new(),
            deferred_log_dir: false,
            on_commit: Some(Box::new(move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                panic!("simulated commit panic");
            })),
        };
        log.snapshot(0, false).unwrap();
        let me = durable.clone();
        let thread = std::thread::spawn(move || me.run(log, Weak::new()));
        *super::lock(&durable.thread) = Some(thread);

        // Wait until the real commit loop has dequeued the batch, then register a waiter and
        // release the panic inside `Durable::run`.
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("commit thread should reach hook");
        let (wait_tx, wait_rx) = std::sync::mpsc::channel();
        let d2 = durable.clone();
        let waiter = std::thread::spawn(move || {
            let _ = wait_tx.send(d2.wait(e));
        });
        // Wait until `wait(e)` has re-requested the commit before releasing the panic.
        while !super::lock(&durable.state).requested {
            std::thread::yield_now();
        }
        let _ = release_tx.send(());

        let err = wait_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("waiter should wake instead of hanging")
            .unwrap_err();
        assert!(err.contains("panicked"), "unexpected error: {err}");
        assert!(durable.is_failed(), "durable must record terminal failure");
        assert!(
            matches!(durable.watch(0, "a", e), Ready::Failed(msg) if msg.contains("panicked")),
            "subsequent watch must see failure"
        );
        assert!(
            super::lock(&durable.state).waiting.is_empty(),
            "waiting workers must be drained on panic"
        );
        waiter.join().unwrap();
        let _ = super::lock(&durable.thread).take().map(|t| t.join());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn buffered_fsync_false_retains_unsynced_files_and_syncs_everything_on_close() {
        let d = dir("buffered-close");
        let cut = recover(&d).unwrap();
        let inst_dir = at(&d, "a");
        std::fs::create_dir_all(&inst_dir).unwrap();
        let jpath = inst_dir.join("journal.jsonl");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&jpath)
            .unwrap();
        let mut journal = Journal::new(file, "a", 1).unwrap();
        let blob_path = d.join("blob.bin");
        let mut blob_file = File::create(&blob_path).unwrap();
        blob_file.write_all(b"payload").unwrap();

        let unsynced = Arc::new(Unsynced::default());
        unsynced.add_open(&blob_path, blob_file, Some(&d));

        let mut log = Log {
            path: d.join(LOG),
            dir: d.clone(),
            file: None,
            bytes: 0,
            cut,
            unsynced: unsynced.clone(),
            fs: None,
            fsync: false,
            deferred_entries: HashMap::new(),
            deferred_dirs: BTreeSet::new(),
            deferred_log_dir: false,
            on_commit: None,
        };
        log.snapshot(0, false).unwrap();
        assert!(log.deferred_log_dir);

        let line = b"{\"kind\":\"start\"}\n";
        (&*journal.file).write_all(line).unwrap();
        journal.len += line.len() as u64;
        let mut batch = HashMap::new();
        batch.insert(
            (Kind::Journal, "a".into()),
            Entry {
                file: Ok(journal.file.clone()),
                incarnation: 1,
                generation: 0,
                len: journal.len,
                dir: Some(inst_dir.clone()),
                dev: journal.dev,
                force_sync: false,
            },
        );
        log.commit(1, batch).unwrap();

        // Live buffered commit must not discard unsynced blobs or deferred journal/dir syncs.
        assert!(!unsynced.is_empty(), "unsynced blob must stay queued until close");
        assert!(log.deferred_entries.contains_key(&(Kind::Journal, "a".into())));
        assert!(log.deferred_dirs.contains(&inst_dir));

        log.close().unwrap();
        assert!(unsynced.is_empty(), "close() must sync all pending blobs");
        assert!(log.deferred_entries.is_empty(), "close() must sync deferred journals");
        assert!(log.deferred_dirs.is_empty(), "close() must sync deferred dirs");
        assert!(!log.deferred_log_dir, "close() must sync commit log dir");
        let commit_log = std::fs::read_to_string(d.join(LOG)).unwrap();
        assert!(commit_log.ends_with("{\"closed\":true}\n"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
