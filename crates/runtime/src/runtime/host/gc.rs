//! Online mark-and-sweep garbage collection for content-addressed files in `blobs/`.
//!
//! A sweep takes an epoch watermark `safe_before_epoch = min(blobs.current_epoch(), active_jobs)`,
//! asks every render worker to scan its live instances and queued inputs, unions those roots with
//! live store entries and streaming on-disk scans of every instance directory, and then unlinks
//! only unreferenced blobs older than `safe_before_epoch`. Disk scanning is fail-closed: any
//! unexpected I/O error aborts the sweep rather than deleting blobs on partial roots.
use super::*;

/// Coordinates online blob GC passes and owns background sweep threads so shutdown joins them
/// before releasing `runtime.lock`.
#[derive(Default)]
pub(super) struct BlobGc {
    running: AtomicBool,
    pending: AtomicBool,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl BlobGc {
    fn spawn(&self, f: impl FnOnce() + Send + 'static) {
        let mut threads = lock(&self.threads);
        let mut alive = Vec::with_capacity(threads.len() + 1);
        for h in threads.drain(..) {
            if h.is_finished() {
                let _ = h.join();
            } else {
                alive.push(h);
            }
        }
        alive.push(std::thread::spawn(f));
        *threads = alive;
    }

    /// Wait for any in-flight GC sweep thread to finish before releasing the run directory lock.
    pub(super) fn shutdown_and_join(&self) {
        self.pending.store(false, Ordering::SeqCst);
        loop {
            let batch: Vec<_> = {
                let mut threads = lock(&self.threads);
                std::mem::take(&mut *threads)
            };
            if batch.is_empty() {
                break;
            }
            for h in batch {
                let _ = h.join();
            }
        }
    }
}

pub(super) struct BlobRootGather {
    safe_before_epoch: u64,
    pending: AtomicUsize,
    roots: Mutex<BTreeSet<String>>,
    reply: Mutex<Option<Sender<Result<GcStats, String>>>>,
    background: bool,
}

/// Start an online mark-and-sweep GC pass over `blobs/` across all render workers.
pub(super) fn start_blob_gc(shared: &Arc<Shared>, reply: Option<Sender<Result<GcStats, String>>>) {
    let Some(blobs) = shared.store.blobs() else {
        if let Some(tx) = reply {
            let _ = tx.send(Ok(GcStats::default()));
        }
        return;
    };
    let background = reply.is_none();
    if background {
        if shared.closing.load(Ordering::SeqCst) {
            return;
        }
        if shared.gc.running.swap(true, Ordering::SeqCst) {
            shared.gc.pending.store(true, Ordering::SeqCst);
            return;
        }
    }
    let cur = blobs.current_epoch();
    let active_min = lock(&shared.active_jobs).values().copied().min();
    let safe_before_epoch = active_min.map_or(cur, |m| m.min(cur));
    let gather = Arc::new(BlobRootGather {
        safe_before_epoch,
        pending: AtomicUsize::new(shared.workers.len()),
        roots: Mutex::new(BTreeSet::new()),
        reply: Mutex::new(reply),
        background,
    });
    for w in 0..shared.workers.len() {
        shared.post(w, Msg::CollectBlobRoots(gather.clone()));
    }
}

fn collect_command_blob_refs(cmd: &Command, out: &mut BTreeSet<String>) {
    match cmd {
        Command::Call { args, .. } | Command::Callback { args, .. } => {
            super::super::blobs::scan_json_hashes(args, out);
        }
        Command::Mount { props, .. } | Command::Props { props, .. } => {
            super::super::blobs::scan_json_hashes(props, out);
        }
        _ => {}
    }
}

fn collect_input_kind_blob_refs(kind: &InputKind, out: &mut BTreeSet<String>) {
    match kind {
        InputKind::Completion { input, .. } => collect_input_kind_blob_refs(input, out),
        InputKind::Event { payload, .. } => super::super::blobs::scan_json_hashes(payload, out),
        InputKind::Result { outcome, .. } => {
            if let Ok(val) = serde_json::to_value(outcome) {
                super::super::blobs::scan_json_hashes(&val, out);
            }
        }
        InputKind::Mount { props, .. } | InputKind::Props { props } => {
            super::super::blobs::scan_json_hashes(props, out);
        }
        _ => {}
    }
}

pub(super) fn collect_worker_blob_roots(
    shared: &Arc<Shared>,
    slots: &BTreeMap<String, Slot>,
    local: &VecDeque<Msg>,
    pending: &VecDeque<Msg>,
    gather: &Arc<BlobRootGather>,
) {
    let mut roots = BTreeSet::new();
    for slot in slots.values() {
        if slot.persistence == Persistence::Ephemeral {
            continue;
        }
        slot.agent.collect_blob_refs(&mut roots);
        for (_, held) in &slot.held {
            if let Held::Command(cmd) = held {
                collect_command_blob_refs(cmd, &mut roots);
            }
        }
        for cmd in &slot.parked {
            collect_command_blob_refs(cmd, &mut roots);
        }
    }
    for msg in local.iter().chain(pending.iter()) {
        if let Msg::Input(_, kind, _) = msg {
            collect_input_kind_blob_refs(kind, &mut roots);
        }
    }
    lock(&gather.roots).extend(roots);
    if gather.pending.fetch_sub(1, Ordering::SeqCst) == 1 {
        let shared_clone = shared.clone();
        let gather = gather.clone();
        shared.gc.spawn(move || finish_blob_gc(shared_clone, gather));
    }
}

/// Fail-closed streaming scan of all durable files in `instances/*/` for blob hashes (covers full
/// journals, stopped/unmounted instances, damaged/lost instances, and `instance.json` initial
/// props). A concurrent generation rotation that unlinks an old file mid-scan retries that
/// instance directory once; any other I/O error aborts the sweep so blobs are never deleted on
/// incomplete roots.
pub(super) fn collect_disk_blob_roots(run_dir: &std::path::Path, out: &mut BTreeSet<String>) -> Result<(), String> {
    let inst_root = run_dir.join(super::super::layout::INSTANCES);
    let entries = match std::fs::read_dir(&inst_root) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("gc scan {}: {e}", inst_root.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("gc scan {}: {e}", inst_root.display()))?;
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        scan_instance_dir(&dir, out)?;
    }
    Ok(())
}

fn scan_instance_dir(dir: &std::path::Path, out: &mut BTreeSet<String>) -> Result<(), String> {
    for attempt in 0..2 {
        let files = match std::fs::read_dir(dir) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("gc scan {}: {e}", dir.display())),
        };
        let mut retry = false;
        for file in files {
            let file = match file {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempt == 0 => {
                    retry = true;
                    break;
                }
                Err(e) => return Err(format!("gc scan {}: {e}", dir.display())),
            };
            let Some(name) = file.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let is_durable = name == "instance.json"
                || (name.starts_with("journal") && name.ends_with(".jsonl"))
                || (name.starts_with("store") && name.ends_with(".jsonl"))
                || (name.starts_with("checkpoint") && name.ends_with(".json"));
            if !is_durable {
                continue;
            }
            let path = file.path();
            match super::super::blobs::scan_file_hashes(&path, out) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempt == 0 => {
                    retry = true;
                    break;
                }
                Err(e) => return Err(format!("gc scan {}: {e}", path.display())),
            }
        }
        if !retry {
            return Ok(());
        }
    }
    Err(format!(
        "gc scan {}: directory changed repeatedly during scan",
        dir.display()
    ))
}

fn finish_blob_gc(shared: Arc<Shared>, gather: Arc<BlobRootGather>) {
    let res = (|| -> Result<GcStats, String> {
        let Some(blobs) = shared.store.blobs() else {
            return Ok(GcStats::default());
        };
        shared.durable.sync_files()?;
        let mut roots = std::mem::take(&mut *lock(&gather.roots));
        shared.store.live_blob_refs(&mut roots);
        if let Some(dir) = &shared.cfg.dir {
            collect_disk_blob_roots(dir, &mut roots)?;
        }
        blobs.sweep(&roots, gather.safe_before_epoch)
    })();
    if let Some(tx) = lock(&gather.reply).take() {
        let _ = tx.send(res);
    }
    if gather.background {
        shared.gc.running.store(false, Ordering::SeqCst);
        if shared.gc.pending.swap(false, Ordering::SeqCst) && !shared.closing.load(Ordering::SeqCst) {
            start_blob_gc(&shared, None);
        }
    }
}
