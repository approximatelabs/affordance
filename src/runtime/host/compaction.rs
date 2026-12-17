//! Rolling generational compaction, checkpoint identity calculation, and size-bounded trace
//! log rotation for hosted instances.
use super::*;

/// Size-bounded trace log writer: rotates `trace.jsonl` to `trace.1.jsonl` once `max_bytes` is reached.
pub(super) struct TraceWriter {
    path: PathBuf,
    file: std::fs::File,
    bytes: u64,
    max_bytes: Option<u64>,
}

impl TraceWriter {
    pub(super) fn open(path: PathBuf, max_bytes: Option<u64>) -> Result<Self, String> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        let bytes = file.metadata().map_or(0, |m| m.len());
        Ok(Self {
            path,
            file,
            bytes,
            max_bytes,
        })
    }

    pub(super) fn write_line(&mut self, line: &str) {
        if writeln!(self.file, "{line}").is_ok() {
            self.bytes = self.bytes.saturating_add(line.len() as u64 + 1);
            if self.max_bytes.is_some_and(|limit| limit > 0 && self.bytes >= limit) {
                let backup = self.path.with_file_name("trace.1.jsonl");
                if std::fs::rename(&self.path, &backup).is_ok()
                    && let Ok(fresh) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)
                {
                    self.file = fresh;
                    self.bytes = 0;
                }
            }
        }
    }

    pub(super) fn sync_all(&self) -> Result<(), String> {
        self.file.sync_all().map_err(|e| e.to_string())
    }
}

/// What a recovery image was computed under in `full` mode: what the agent computes and how its
/// journal replays. Only that: an operational setting (workers, thread pools, `model_inflight`,
/// `restore_concurrency`, timeouts, machines' commands, where the app is installed) changes
/// none of it, and an image kept across a change of one saves its agent a full replay.
pub(super) fn checkpoint_identity(shared: &Shared, cfg: &InstanceConfig, view: &View, enc: &Encoder) -> String {
    let model = cfg
        .model
        .as_ref()
        .and_then(|name| shared.models.get(name))
        .and_then(|(_, m)| m.replay_identity());
    let root = std::path::Path::new(&*view.prog.root)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    super::super::model_config::fingerprint(json!({
        "contract": CONTRACT_VERSION,
        "app": view.source_hash,
        "root": root,
        "entry": &*view.prog.entry,
        "tokenizer": enc.identity,
        "model": model,
        "config": cfg,
        "strict": shared.cfg.strict_replay,
        "spill_bytes": shared.cfg.spill_bytes,
    }))
}

/// Narrowed identity for authoritative `compact` checkpoints (`generation > 0` or `compact`
/// persistence). Pins app code, tokenizer, model replay identity, contract, instance identity,
/// seed, start clock, and initial props, while excluding operational parameters (`env` / rotated
/// secrets, `max_turns`, `max_new`, `max_prompt`, `machines`, `retry`) so rotating a secret or
/// adjusting operational limits does not strand compacted instances.
pub(super) fn compacted_checkpoint_identity(
    shared: &Shared,
    cfg: &InstanceConfig,
    view: &View,
    enc: &Encoder,
) -> String {
    let model = cfg
        .model
        .as_ref()
        .and_then(|name| shared.models.get(name))
        .and_then(|(_, m)| m.replay_identity());
    let root = std::path::Path::new(&*view.prog.root)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    super::super::model_config::fingerprint(json!({
        "contract": CONTRACT_VERSION,
        "compacted_identity": 1,
        "app": view.source_hash,
        "root": root,
        "entry": &*view.prog.entry,
        "tokenizer": enc.identity,
        "model": model,
        "id": cfg.id,
        "seed": cfg.seed,
        "start_ms": cfg.start_ms,
        "props": cfg.props,
        "template": cfg.template,
        "context": cfg.context,
        "strict": shared.cfg.strict_replay,
        "spill_bytes": shared.cfg.spill_bytes,
    }))
}

/// Checkpoint identity key used for saving and loading under `(persistence, generation)`.
pub(super) fn identity_for(
    shared: &Shared,
    cfg: &InstanceConfig,
    view: &View,
    enc: &Encoder,
    persistence: Persistence,
    generation: u64,
) -> String {
    if persistence == Persistence::Compact || generation > 0 {
        compacted_checkpoint_identity(shared, cfg, view, enc)
    } else {
        checkpoint_identity(shared, cfg, view, enc)
    }
}

/// Trigger rolling generational compaction for a `compact` instance when its policy thresholds
/// (`every_inputs` or `max_journal_bytes`) are met, or on forced shutdown/unmount.
pub(super) fn maybe_compact(shared: &Arc<Shared>, slot: &mut Slot, view: &View, force: bool) {
    if slot.error.is_some() || slot.persistence != Persistence::Compact {
        return;
    }
    if !force && shared.durable.files_busy() {
        return;
    }
    let plan = {
        let Some(cache) = slot.checkpoint.as_mut() else {
            return;
        };
        match cache.prepare_compaction(&slot.agent, view, force) {
            Ok(super::super::checkpoint::CompactDue::Nothing) => {
                if let Some(status) = lock(&shared.status).get_mut(&slot.spec.id) {
                    status.compaction_blocked = cache.blocked_reason();
                }
                return;
            }
            Ok(super::super::checkpoint::CompactDue::Blocked(reason)) => {
                let inputs = slot.agent.journal_len();
                if let Some(status) = lock(&shared.status).get_mut(&slot.spec.id) {
                    status.compaction_blocked = Some(reason);
                }
                trace(
                    slot,
                    json!({"t": "compaction_blocked", "inputs": inputs, "reason": reason}),
                );
                return;
            }
            Ok(super::super::checkpoint::CompactDue::Ready(plan)) => plan,
            Err(error) => {
                trace(slot, json!({"t": "compaction_error", "error": error}));
                return;
            }
        }
    };
    let Some(dir) = shared.instance_dir(&slot.spec.id) else {
        return;
    };
    let pending_store_reqs = slot.agent.outstanding_store_reqs(slot.incarnation);
    let run = (|| -> Result<(), String> {
        shared.durable.sync_files()?;
        plan.write_checkpoint()?;
        {
            let mut jf = std::fs::File::create(&plan.journal_path)
                .map_err(|e| format!("{}: {e}", plan.journal_path.display()))?;
            if !plan.tail_bytes.is_empty() {
                jf.write_all(&plan.tail_bytes)
                    .map_err(|e| format!("{}: {e}", plan.journal_path.display()))?;
            }
            jf.sync_all()
                .map_err(|e| format!("{}: {e}", plan.journal_path.display()))?;
        }
        let store_comp = shared
            .store
            .compact_to(&slot.spec.id, plan.new_gen, &pending_store_reqs)?;
        std::fs::File::open(&dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(&plan.journal_path)
            .map_err(|e| format!("{}: {e}", plan.journal_path.display()))?;
        let new_journal = Journal::new_gen(file, &slot.spec.id, slot.incarnation, plan.new_gen)?;
        shared
            .durable
            .rotate(&new_journal, &dir, store_comp.as_ref().and_then(|c| c.file()))?;
        slot.journal = Some(new_journal);
        if let Some(comp) = store_comp {
            shared.store.finish_compact(&slot.spec.id, comp);
        }
        if let Some(cache) = slot.checkpoint.as_mut() {
            cache.committed_rotation(&plan);
        }
        slot.compacted_before_input = plan.base_inputs;
        slot.agent.clear_boundary();
        if let Some(status) = lock(&shared.status).get_mut(&slot.spec.id) {
            status.compacted_before_input = plan.base_inputs;
            status.compaction_blocked = None;
        }
        let _ = std::fs::remove_file(dir.join(super::super::checkpoint::checkpoint_filename(plan.old_gen)));
        let _ = std::fs::remove_file(dir.join(durable::journal_filename(plan.old_gen)));
        let _ = std::fs::remove_file(dir.join(super::super::store::store_filename(plan.old_gen)));
        Ok(())
    })();
    match run {
        Ok(()) => {
            trace(
                slot,
                json!({
                    "t": "compacted",
                    "generation": plan.new_gen,
                    "base_inputs": plan.base_inputs,
                    "tail_bytes": plan.tail_bytes.len(),
                }),
            );
            super::gc::start_blob_gc(shared, None);
        }
        Err(error) => {
            trace(slot, json!({"t": "compaction_error", "error": error}));
        }
    }
}
