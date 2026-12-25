//! Starting an agent on its worker: a new one's first input, or a saved one rebuilt from its recovery
//! image and journal; and the recovery images taken while it runs.
use super::*;

/// Rebuild an agent from its recovery image and the journal after it, or from the whole journal.
/// For compacted instances (`gen > 0` or a compacted checkpoint), the active checkpoint is
/// authoritative and a `t=0` fallback is refused explicitly.
#[allow(clippy::too_many_arguments)]
fn restore_instance(
    shared: &Shared,
    cfg: InstanceConfig,
    view: &View,
    enc: &Encoder,
    dir: &std::path::Path,
    (generation, committed): (u64, u64),
    persistence: Persistence,
    allow_cache: bool,
) -> Result<(Instance, Vec<Command>, super::super::checkpoint::Seed, ReplayMode), String> {
    if generation > 0 && persistence == Persistence::Full {
        return Err(format!(
            "cannot restore compacted instance (generation {generation}) in full persistence mode: history before generation {generation} was compacted"
        ));
    }
    let key = compaction::identity_for(shared, &cfg, view, enc, persistence, generation);
    let setup = |a: &mut Instance| {
        a.persistence = persistence;
        if let Some(b) = shared.store.blobs() {
            a.set_blobs(b.clone());
        }
        a.strict_replay = shared.cfg.strict_replay;
    };
    let mut cached = None;
    let mut load_error = None;
    if allow_cache || generation > 0 {
        let attempt = timed(1, || {
            super::super::checkpoint::load(dir, generation, &key, shared.store.blobs().map(AsRef::as_ref))
        })
        .and_then(|saved| {
            saved
                .map(|saved| {
                    let inputs = saved.image.inputs();
                    let compacted = saved.compacted;
                    let base_inputs = saved.base_inputs;
                    timed(2, || saved.image.restore(cfg.clone(), view, setup))
                        .map(|a| (a, saved.offset, inputs, saved.refs, compacted, base_inputs))
                })
                .transpose()
        });
        match attempt {
            Ok(image) => cached = image,
            Err(e) => {
                if generation > 0 {
                    return Err(format!(
                        "compacted instance cannot fall back to full t=0 replay (generation {generation}): {e}"
                    ));
                }
                eprintln!("{}: checkpoint ignored: {e}", cfg.id);
                load_error = Some(e);
            }
        }
    }
    if generation > 0 && cached.is_none() {
        return Err(format!(
            "compacted instance is missing its authoritative {} (generation {generation}): cannot fall back to full t=0 replay{}",
            super::super::checkpoint::checkpoint_filename(generation),
            load_error.map_or(String::new(), |e| format!(" ({e})"))
        ));
    }
    let offset = cached.as_ref().map_or(0, |(_, offset, _, _, _, _)| *offset);
    let mut refs = std::collections::BTreeSet::new();
    let path = dir.join(durable::journal_filename(generation));
    // Validate the history this restore reads: from the image's offset (the image's own blobs
    // were checked when it loaded), or all of it for a full replay. An image does not excuse an
    // incomplete journal; a full replay, when one happens, still reads every record.
    let validate = Instant::now();
    if let Some(reader) = super::super::jsonl::JsonLines::<Input>::open_at(&path, "journal", offset, committed)? {
        for row in reader {
            let input = serde_json::to_value(&row?.value).unwrap_or_default();
            if let Some(missing) = shared.store.blobs().and_then(|b| b.missing(&input)) {
                return Err(format!(
                    "the journal refers to a missing blob ({missing}); copy the run's blobs/ directory with it"
                ));
            }
            super::super::checkpoint::refs_in(&input.to_string(), &mut refs);
        }
    }
    PHASES[4].fetch_add(validate.elapsed().as_micros() as u64, Ordering::Relaxed);
    let journal = super::super::jsonl::JsonLines::<Input>::open_at(&path, "journal", offset, committed)?
        .into_iter()
        .flatten();
    if let Some((mut agent, _, from, mut seen, compacted, base_inputs)) = cached {
        let mut boundary = None;
        let replay = (|| -> Result<(), String> {
            // An image taken at a step boundary: the rest of its input's effects pass first.
            timed(3, || agent.finish_boundary(view, enc))?;
            let suffix = Instant::now();
            for row in journal {
                let row = row?;
                agent.handle(view, enc, row.value)?;
                agent.take_trace();
                if let Some(n) = agent.boundary_inputs().filter(|n| *n == agent.journal_len()) {
                    boundary = Some((n, row.end));
                }
            }
            PHASES[5].fetch_add(suffix.elapsed().as_micros() as u64, Ordering::Relaxed);
            Ok(())
        })();
        if let Err(error) = replay {
            if compacted || generation > 0 {
                return Err(format!(
                    "compacted instance suffix replay failed after input {base_inputs} (generation {generation}): {error}"
                ));
            }
            eprintln!("{}: checkpoint suffix failed ({error}); retrying full replay", cfg.id);
            drop(agent);
            return restore_instance(shared, cfg, view, enc, dir, (generation, committed), persistence, false);
        }
        let bytes = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        let commands = agent.outstanding();
        let replayed = agent.journal_len() - from;
        let replay_mode = if compacted || generation > 0 {
            ReplayMode::CheckpointTail
        } else {
            ReplayMode::CheckpointCache
        };
        agent.trace_checkpoint_restore_mode(from, replayed, replay_mode.as_str(), base_inputs);
        seen.extend(refs);
        Ok((
            agent,
            commands,
            super::super::checkpoint::Seed {
                saved: Some(from),
                bytes,
                boundary,
                refs: seen,
                compacted_before_input: base_inputs,
            },
            replay_mode,
        ))
    } else {
        // The validation pass above read every record; a record that cannot be read now (an
        // I/O error since) fails the restore after the replay, not a replay that stops early.
        // Where the latest step boundary falls is noted, so the next image need not wait for a new one.
        // Each line's end, by the inputs applied through it (a batch line holds several).
        let ends = std::cell::RefCell::new(std::collections::HashMap::new());
        let count = std::cell::Cell::new(0usize);
        let unread = std::cell::RefCell::new(None);
        let full = Instant::now();
        let (agent, commands) = Instance::restore_with(
            cfg,
            journal
                .map_while(|row| row.map_err(|e| *unread.borrow_mut() = Some(e)).ok())
                .map(|row| {
                    count.set(
                        count.get()
                            + match &row.value {
                                Input::Batch { inputs } => inputs.len(),
                                _ => 1,
                            },
                    );
                    ends.borrow_mut().insert(count.get(), row.end);
                    row.value
                }),
            view,
            enc,
            setup,
        )?;
        if let Some(e) = unread.into_inner() {
            return Err(format!("the journal could not be read during replay: {e}"));
        }
        PHASES[6].fetch_add(full.elapsed().as_micros() as u64, Ordering::Relaxed);
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let boundary = agent
            .boundary_inputs()
            .and_then(|n| ends.borrow().get(&n).map(|end| (n, *end)));
        Ok((
            agent,
            commands,
            super::super::checkpoint::Seed {
                saved: None,
                bytes,
                boundary,
                refs,
                compacted_before_input: 0,
            },
            ReplayMode::FullT0,
        ))
    }
}

pub(super) fn save_checkpoint(shared: &Shared, slot: &mut Slot, view: &View, force: bool) {
    if slot.error.is_some() {
        return;
    }
    // A recovery image only shortens a restore: one that would wait for a commit's sync (a whole
    // file system's, on a slow disk) is saved after a later input instead, unless it must be now.
    if !force && shared.durable.files_busy() {
        return;
    }
    if let Some(cache) = &mut slot.checkpoint {
        // An image is synced when written, and may refer to blobs no committed line refers to yet.
        match cache.save(&slot.agent, view, force, &|| shared.durable.sync_files()) {
            Ok(None) => {}
            // Why a restore will replay more of the journal than an interval.
            Ok(Some(reason)) => {
                let inputs = slot.agent.journal_len();
                trace(slot, json!({"t":"checkpoint_refused","inputs":inputs,"reason":reason}));
            }
            Err(error) => trace(slot, json!({"t":"checkpoint_error","error":error})),
        }
    }
}

/// The image to write for an instance as its worker stops, after everything held for a commit
/// has been released.
pub(super) fn due_image(slot: &mut Slot, view: &View) -> Option<super::super::checkpoint::Ready> {
    if slot.error.is_some() {
        return None;
    }
    let due = slot.checkpoint.as_mut()?.prepare(&slot.agent, view, true);
    match due {
        Ok(super::super::checkpoint::Due::Image(image)) => return Some(image),
        Ok(super::super::checkpoint::Due::Nothing(None)) => {}
        Ok(super::super::checkpoint::Due::Nothing(Some(reason))) => {
            let inputs = slot.agent.journal_len();
            trace(slot, json!({"t":"checkpoint_refused","inputs":inputs,"reason":reason}));
        }
        Err(error) => trace(slot, json!({"t":"checkpoint_error","error":error})),
    }
    None
}

/// Run `write` for every item, several at a time, and give each one's result in order. For
/// writes to separate files that each wait for the disk: together they wait once.
pub(super) fn together<T: Sync>(
    items: &[T],
    write: impl Fn(&T) -> Result<(), String> + Sync,
) -> Vec<Result<(), String>> {
    const AT_ONCE: usize = 32;
    if items.len() <= 1 {
        return items.iter().map(write).collect();
    }
    let write = &write;
    std::thread::scope(|scope| {
        let parts: Vec<_> = items
            .chunks(items.len().div_ceil(AT_ONCE))
            .map(|part| scope.spawn(move || part.iter().map(write).collect::<Vec<_>>()))
            .collect();
        parts
            .into_iter()
            .zip(items.chunks(items.len().div_ceil(AT_ONCE)))
            .flat_map(|(part, items)| {
                part.join()
                    .unwrap_or_else(|_| items.iter().map(|_| Err("a write panicked".to_string())).collect())
            })
            .collect()
    })
}

/// Start one instance on this worker: a fresh start, or its journal replayed. A restored
/// instance's children are started (and restored) after it.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_instance(
    shared: &Arc<Shared>,
    w: usize,
    views: &mut Views,
    slots: &mut BTreeMap<String, Slot>,
    spec: InstanceSpec,
    app: PathBuf,
    env: BTreeMap<String, String>,
    restored: bool,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) -> Result<(), String> {
    let incarnation = fresh_incarnation();
    let persistence = spec.persistence.unwrap_or(shared.cfg.persistence);
    let ephemeral = persistence == Persistence::Ephemeral;
    let compact_cfg = spec.compact.unwrap_or(shared.cfg.compact);
    let restored = restored && !ephemeral;
    let secrets: Vec<(String, String)> = env
        .iter()
        .filter(|(k, _)| shared.cfg.secrets.contains(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let machines = spec
        .machines
        .clone()
        .unwrap_or_else(|| shared.machines.keys().cloned().collect());
    let props = if ephemeral && let Some(blobs) = shared.store.blobs() {
        blobs.expand(&spec.props)?
    } else {
        spec.props.clone()
    };
    let mut cfg = InstanceConfig {
        id: spec.id.clone(),
        props,
        env,
        max_new: spec.max_new,
        max_turns: spec.max_turns,
        max_prompt: spec.max_prompt,
        start_ms: shared.clock_ms(),
        seed: spec.seed.max(1),
        machines,
        model: spec.model.clone(),
        template: spec
            .model
            .as_ref()
            .and_then(|name| shared.models.get(name))
            .and_then(|(_, client)| client.template()),
        context: spec
            .model
            .as_ref()
            .and_then(|name| shared.models.get(name))
            .and_then(|(_, client)| client.context()),
        retry: spec
            .model
            .as_ref()
            .and_then(|name| shared.models.get(name))
            .map(|(_, client)| client.retry())
            .unwrap_or_default(),
    };
    write_lock(&shared.route).insert(spec.id.clone(), w);
    let fail = |slots: &mut BTreeMap<String, Slot>,
                cfg: InstanceConfig,
                spec: InstanceSpec,
                app: PathBuf,
                e: String|
     -> Result<(), String> {
        eprintln!("{}: {e}", spec.id);
        let id = spec.id.clone();
        let mut agent = Instance::new(cfg)?;
        agent.persistence = persistence;
        let mut slot = Slot {
            incarnation,
            persistence,
            compacted_before_input: 0,
            replay_mode: if ephemeral {
                ReplayMode::EphemeralNone
            } else {
                ReplayMode::Failed
            },
            agent,
            spec,
            app,
            secrets: vec![],
            journal: None,
            checkpoint: None,
            trace: None,
            error: Some(e),
            epoch: 0,
            held: VecDeque::new(),
            parked: vec![],
        };
        flush(shared, &mut slot, &mut Timers::default());
        slots.insert(id, slot);
        Ok(())
    };
    // A lost root fails at every start; a lost child when its restored parent mounts it again
    // (`Mount` with `restore`), not when a parent mounts a new one under its key.
    if !ephemeral
        && let Some(why) = shared
            .damaged
            .get(&spec.id)
            .filter(|_| restored || (shared.lost.contains(&spec.id) && !spec.id.contains('/')))
    {
        return fail(slots, cfg, spec, app, why.clone());
    }
    if let Some((k, _)) = secrets.iter().find(|(_, v)| v.len() < MIN_SECRET) {
        return fail(
            slots,
            cfg,
            spec,
            app,
            format!("secret {k} is shorter than {MIN_SECRET} bytes, too short to redact"),
        );
    }
    let entry = spec.entry.clone().unwrap_or_else(|| shared.cfg.entry.clone());
    let (view, enc) = match views.get(shared, &app, &entry, cfg.model.as_deref()) {
        Ok(v) => v,
        Err(e) => return fail(slots, cfg, spec, app, e),
    };
    let (mut journal_file, mut trace_file) = (None, None);
    let (active_gen, committed) = if restored {
        shared.generations.get(&spec.id).copied().unwrap_or((0, 0))
    } else {
        (0, 0)
    };
    let (active_store_gen, committed_store) = if restored {
        shared
            .store_generations
            .get(&spec.id)
            .copied()
            .unwrap_or((active_gen, 0))
    } else {
        (0, 0)
    };
    if !restored {
        shared.store.forget_tree(&spec.id);
    }
    if ephemeral {
        shared.store.mark_ephemeral(&spec.id);
    }
    // The instance's own directory (`layout.rs`): found by its name, never made from it. A fresh
    // mount over an instance retires the old one's files (and its children's). Ephemeral instances
    // keep no directory, journal, store file, or blobs on disk.
    let inst: Option<PathBuf> = if ephemeral {
        None
    } else {
        match shared.store.layout() {
            Some(layout) => {
                if !restored && layout.has_tree(&spec.id) {
                    // The tree's newest files (a child started since the last commit) are registered
                    // by path, and the commit syncs them by that path: they are committed before they
                    // move.
                    shared.durable.wait(shared.durable.written())?;
                    layout.retire_tree(&spec.id)?;
                }
                Some(layout.dir_or_new(&spec.id)?)
            }
            None => None,
        }
    };
    if let Some(d) = &inst {
        let mut stored = spec.clone();
        for k in &shared.cfg.secrets {
            stored.env.remove(k);
        }
        let before = restored
            .then(|| std::fs::read(d.join("instance.json")).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice::<J>(&b).ok());
        let start = before.as_ref().and_then(|v| v["start_ms"].as_i64());
        // What the journal was written against. A restore under other code or tokenizer is
        // reported, and replay then checks every turn's prompt (`diverged_at`). A journal of
        // another contract is refused: its inputs mean something else (like IndexedDB's
        // `VersionError`), so it needs the binary it was written with.
        let mut pins = json!({"contract": CONTRACT_VERSION, "app": view.source_hash, "tokenizer": enc.identity});
        if let Some((name, client)) = cfg
            .model
            .as_ref()
            .and_then(|name| shared.models.get(name).map(|(_, client)| (name, client)))
            && let Some(identity) = client.replay_identity()
        {
            pins["model"] = super::super::model_config::fingerprint(json!({"binding":name,"client":identity})).into();
        }
        // (The run directory's stamp says which contract wrote it, checked once for the whole run
        // before any instance is opened: `layout::holds`.)
        let pinned = before.as_ref().map(|v| v["pins"].clone()).filter(|p| !p.is_null());
        if restored && pinned.as_ref().and_then(|old| old.get("model")) != pins.get("model") {
            if shared.cfg.strict_replay {
                return fail(slots,cfg,spec,app,"strict restore refused: model binding identity changed or was not recorded; restore the original binding configuration, or use warning replay explicitly".into());
            }
            eprintln!(
                "{}: warning: model binding identity changed or was not recorded",
                spec.id
            );
        }
        if let Some(old) = pinned.as_ref().filter(|old| **old != pins) {
            eprintln!("{}: restoring under changed pins {old} -> {pins}", spec.id);
        }
        let mut stored_json = serde_json::to_value(&stored).map_err(|e| e.to_string())?;
        // A restored instance replays under what it was started with: its seed and its retry
        // policy. Either one read from today's deployment could send the replay down a branch
        // the journal did not take.
        if restored && let Some(old) = &before {
            let was: super::super::model::RetryPolicy =
                serde_json::from_value(old["retry"].clone()).map_err(|e| format!("instance.json retry: {e}"))?;
            if was != cfg.retry {
                eprintln!(
                    "{}: model calls keep the retry policy this run was started with; a fresh run takes the new one",
                    spec.id
                );
            }
            cfg.retry = was;
            if let Some(seed) = old["seed"].as_u64() {
                cfg.seed = seed.max(1);
            }
        }
        stored_json["retry"] = json!(cfg.retry);
        stored_json["seed"] = json!(cfg.seed);
        stored_json["start_ms"] = json!(start.unwrap_or(cfg.start_ms));
        stored_json["pins"] = pinned.unwrap_or_else(|| {
            let mut initial = pins;
            // A warning restore cannot certify the model used by an unpinned old journal.
            if restored && initial.get("model").is_some() {
                initial["model"] = J::Null;
            }
            initial
        });
        stored_json["incarnation"] = if restored {
            before.as_ref().and_then(|v| v["incarnation"].as_u64()).unwrap_or(0)
        } else {
            incarnation
        }
        .into();
        let clean = redact(stored_json, &secrets);
        let record = d.join("instance.json");
        if !restored {
            // A new instance's record is made durable by the commit that registers its journal,
            // which its first calls wait for: no sync per instance here. A crash before that
            // commit can leave the record unreadable; the directory is then not found by name
            // (`layout::scan`) and the instance starts fresh, having done nothing committed.
            let written = write_unsynced(&record, clean.to_string().as_bytes())?;
            shared.durable.defer(&record, written, Some(d));
        } else if before.as_ref() != Some(&clean) {
            atomic_value(&record, &clean)?;
        }
        let open = |name: String| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(d.join(name))
                .map_err(|e| e.to_string())
        };
        journal_file = Some(open(durable::journal_filename(active_gen))?);
        trace_file = Some(TraceWriter::open(d.join("trace.jsonl"), shared.cfg.max_trace_bytes)?);
        if let Err(e) = timed(0, || shared.store.load_gen(&spec.id, active_store_gen, committed_store)) {
            return fail(slots, cfg, spec, app, format!("store recovery failed: {e}"));
        }
    }
    let allow_checkpoint = secrets.is_empty() || persistence == Persistence::Compact;
    let secure_perms = !secrets.is_empty() && persistence == Persistence::Compact;
    let dir = inst.clone().filter(|_| restored);
    let (agent, commands, error, restored_from, replay_mode) = match &dir {
        Some(d) => {
            let start = std::fs::read(d.join("instance.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<J>(&b).ok())
                .and_then(|v| v["start_ms"].as_i64())
                .unwrap_or(cfg.start_ms);
            let replay_cfg = InstanceConfig {
                start_ms: start,
                ..cfg.clone()
            };
            // A restore's working set (its journal's parsed inputs, the replay's garbage) is
            // freed when it returns, but glibc keeps the pages: they are returned before the
            // next restore takes the turn, so the boot peak is the steady heap plus the restores
            // in progress.
            let restored = {
                let _turn = shared.restoring.take();
                let restored = contained(|| {
                    restore_instance(
                        shared,
                        replay_cfg,
                        &view,
                        &enc,
                        d,
                        (active_gen, committed),
                        persistence,
                        allow_checkpoint,
                    )
                });
                trim_heap();
                restored
            };
            match restored {
                Ok((a, cmds, seed, mode)) => (a, cmds, None, Some(seed), mode),
                Err(e) => {
                    eprintln!("{}: restore failed: {e}", spec.id);
                    let mut a = Instance::new(cfg)?;
                    a.persistence = persistence;
                    (
                        a,
                        vec![],
                        Some(format!("restore failed: {e}")),
                        None,
                        ReplayMode::Failed,
                    )
                }
            }
        }
        None => {
            let mut a = Instance::new(cfg)?;
            a.persistence = persistence;
            if !ephemeral && let Some(b) = shared.store.blobs() {
                a.set_blobs(b.clone());
            }
            let mode = if ephemeral {
                ReplayMode::EphemeralNone
            } else {
                ReplayMode::Fresh
            };
            match contained(|| a.start(&view, &enc)) {
                Ok(c) => (a, c, None, None, mode),
                Err(e) => (a, vec![], Some(e), None, mode),
            }
        }
    };
    let compacted_before_input = restored_from.as_ref().map_or(0, |s| s.compacted_before_input);
    let checkpoint = inst
        .as_ref()
        .filter(|_| allow_checkpoint && error.is_none())
        .and_then(|d| {
            let key = compaction::identity_for(shared, &agent.cfg, &view, &enc, persistence, active_gen);
            match super::super::checkpoint::Checkpoint::new(
                d,
                active_gen,
                key,
                persistence,
                compact_cfg,
                secure_perms,
                restored_from,
            ) {
                Ok(cache) => Some(cache),
                Err(e) => {
                    eprintln!("{}: checkpoint cache unavailable: {e}", spec.id);
                    None
                }
            }
        });
    let id = spec.id.clone();
    let children: Vec<(String, J)> = if dir.is_some() {
        agent.children().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    } else {
        vec![]
    };
    let incarnation = if restored {
        inst.as_ref()
            .and_then(|d| std::fs::read(d.join("instance.json")).ok())
            .and_then(|b| serde_json::from_slice::<J>(&b).ok())
            .and_then(|v| v["incarnation"].as_u64())
            .unwrap_or(0)
    } else {
        incarnation
    };
    let journal = match journal_file {
        Some(file) => Some(Journal::new_gen(file, &id, incarnation, active_gen)?),
        None => None,
    };
    if let (Some(journal), Some(d), false) = (&journal, &inst, restored) {
        shared.durable.register(journal, d);
    }
    // Its start's effects wait for whatever caused it (a parent's mount) to be committed.
    let epoch = shared.durable.written();
    slots.insert(
        id.clone(),
        Slot {
            incarnation,
            persistence,
            compacted_before_input,
            replay_mode,
            agent,
            spec,
            app,
            secrets,
            journal,
            checkpoint,
            trace: trace_file,
            error,
            epoch,
            held: VecDeque::new(),
            parked: vec![],
        },
    );
    let slot = slots.get_mut(&id).unwrap();
    // The journal's clock is logical: it stands still while the run restores and from when it
    // begins closing (a wait does not expire while the run is closed). Each start records where it stands against wall time, so a host can map any
    // later `at_ms` or `clock_ms` to wall time: wall = at_ms + (wall_ms - at_ms) of this record.
    trace(
        slot,
        json!({"t": "clock", "at_ms": shared.clock_ms(), "wall_ms": now_ms()}),
    );
    for c in commands {
        if shared.booting.load(Ordering::SeqCst) > 0 {
            shared.inflight.fetch_add(1, Ordering::SeqCst);
            slot.parked.push(c);
        } else {
            dispatch(shared, w, slot, c, timers, local);
        }
    }
    // A restored instance's children were mounted by its replay: start them too. They are queued
    // (in flight) before this instance's status says idle, so the runtime cannot look finished
    // in between and stop without them. Ephemeral children always mount fresh (`restore: false`).
    for (key, d) in children {
        let machines = d["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect();
        let child_persistence = d["persistence"]
            .as_str()
            .and_then(|s| Persistence::parse(s).ok())
            .unwrap_or(persistence);
        push_local(
            shared,
            local,
            (
                format!("{id}/{key}"),
                InputKind::Mount {
                    app: d["app"].as_str().unwrap_or_default().into(),
                    entry: d["entry"].as_str().unwrap_or_default().into(),
                    props: d["props"].clone(),
                    model: d["model"].as_str().map(str::to_owned),
                    machines,
                    restore: child_persistence != Persistence::Ephemeral,
                    boot: true,
                    mount: d["mount"].as_u64().unwrap_or(0),
                    persistence: child_persistence,
                },
            ),
        );
    }
    flush(shared, slot, timers);
    if slot.persistence == Persistence::Compact {
        compaction::maybe_compact(shared, slot, &view, slot.agent.stopped().is_some());
    } else {
        save_checkpoint(shared, slot, &view, slot.agent.stopped().is_some());
    }
    Ok(())
}

/// Fail the boot: the workers waiting for it are released, and drop the work they hold from it.
pub(super) fn fail_boot(shared: &Shared) {
    // The run closes at once: no call starts after this, held work stays outstanding.
    shared.begin_closing();
    shared.boot_failed.store(true, Ordering::SeqCst);
    shared.released.store(true, Ordering::SeqCst);
}
