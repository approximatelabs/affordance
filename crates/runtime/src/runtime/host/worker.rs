//! A worker's loop: it takes messages for the agents it owns, feeds each its next input and sends out
//! what the agent asked for once the input is on disk.
use super::*;

fn is_urgent(msg: &Msg) -> bool {
    matches!(msg, Msg::Input(_, InputKind::Event { urgent: true, .. }, _))
}

/// Insert `msg` into `queue`, applying pre-delivery coalescing and urgent ordering.
/// When an older undelivered event with the same `(target, coalesce)` key is replaced,
/// its acknowledgement is settled as superseded and the in-flight/queued counters stay exact.
fn enqueue(queue: &mut VecDeque<Msg>, msg: Msg, shared: &Shared, queued_worker: Option<usize>) {
    if let Msg::Input(
        ref id,
        InputKind::Event {
            urgent, ref coalesce, ..
        },
        _,
    ) = msg
    {
        if let Some(key) = coalesce
            && let Some(pos) = queue.iter().position(|existing| {
                matches!(
                    existing,
                    Msg::Input(qid, InputKind::Event { coalesce: Some(qkey), .. }, _)
                        if qid == id && qkey == key
                )
            })
        {
            if let Some(Msg::Input(_, InputKind::Event { ack: Some(ack), .. }, _)) = queue.remove(pos) {
                ack.superseded();
            }
            shared.inflight.fetch_sub(1, Ordering::SeqCst);
            if let Some(w) = queued_worker {
                shared.gauges[w].queued.fetch_sub(1, Ordering::Relaxed);
            }
        }
        if urgent {
            let mut at = 0;
            for (i, existing) in queue.iter().enumerate() {
                if is_urgent(existing)
                    || matches!(existing, Msg::Shutdown)
                    || matches!(
                        existing,
                        Msg::Input(qid, InputKind::Mount { .. } | InputKind::Unmount, _) if qid == id
                    )
                {
                    at = i + 1;
                }
            }
            queue.insert(at, msg);
            return;
        }
    }
    queue.push_back(msg);
}

fn drain_rx(pending: &mut VecDeque<Msg>, rx: &Receiver<Msg>, shared: &Shared, w: usize) {
    for _ in 0..1024 {
        let Ok(message) = rx.try_recv() else { break };
        enqueue(pending, message, shared, Some(w));
    }
}

/// Queue work for this worker: it counts as in flight until the worker has fed it, so the
/// coordinator never sees an idle runtime with work still queued here.
pub(super) fn push_local(shared: &Shared, local: &mut VecDeque<Msg>, item: (String, InputKind)) {
    shared.inflight.fetch_add(1, Ordering::SeqCst);
    enqueue(local, Msg::Input(item.0, item.1, Instant::now()), shared, None);
}

pub(super) fn worker(
    w: usize,
    shared: Arc<Shared>,
    specs: Vec<InstanceSpec>,
    restored: HashSet<String>,
    rx: Receiver<Msg>,
) -> Result<Vec<InstanceReport>, String> {
    let mut views = Views { loaded: HashMap::new() };
    let mut slots: BTreeMap<String, Slot> = BTreeMap::new();
    let mut timers = Timers::default();
    let mut local: VecDeque<Msg> = VecDeque::new();
    let mut pending: VecDeque<Msg> = VecDeque::new();
    // A profile of the TSX this worker runs, merged into the run's when the worker ends.
    let profiling = std::env::var_os("AFFORDANCE_TSX_PROFILE").is_some();
    if profiling {
        crate::profile::tsx_start();
    }
    // The boot's own time, from the runtime's start to the last worker's last agent started. A
    // worker counts down however its boot ends, a panic included, so the runtime can finish.
    struct Booting<'a>(&'a Shared);
    impl Drop for Booting<'_> {
        fn drop(&mut self) {
            let shared = self.0;
            if std::thread::panicking() {
                fail_boot(shared);
            }
            if shared.booting.fetch_sub(1, Ordering::SeqCst) != 1 {
                return;
            }
            // Every agent is running: time passes from now (a restore takes none from timers).
            // Then the work held from the boot is released (`parked`).
            if std::thread::panicking() || shared.boot_failed.load(Ordering::SeqCst) {
                fail_boot(shared);
                return;
            }
            shared.clock.start();
            shared.released.store(true, Ordering::SeqCst);
            eprintln!(
                "affordance: started {} agents on {} workers in {} ms{}",
                read_lock(&shared.route).len(),
                shared.workers.len(),
                shared.started.elapsed().as_millis(),
                if std::env::var("AFFORDANCE_RESTORE_TIMING").is_ok() {
                    format!(" [{}]", restore_timing())
                } else {
                    String::new()
                }
            );
        }
    }
    let booting = Booting(&shared);
    for spec in specs {
        let mut env = shared.cfg.env.clone();
        env.extend(spec.env.clone());
        let app = spec
            .app
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| shared.cfg.view.clone());
        let (id, journal) = (spec.id.clone(), restored.contains(&spec.id));
        // An agent that cannot start fails alone; the worker starts the rest.
        if let Err(error) = start_instance(
            &shared,
            w,
            &mut views,
            &mut slots,
            spec,
            app,
            env,
            journal,
            &mut timers,
            &mut local,
        ) {
            match slots.get_mut(&id) {
                Some(slot) => {
                    eprintln!("{id}: {error}");
                    slot.error = Some(error);
                    flush(&shared, slot, &mut timers);
                }
                None => lost(&shared, w, &id, error),
            }
        }
    }
    // Restored children, and theirs, are rebuilt before the boot ends: the whole tree exists, with
    // its routes, before any agent's work is sent (a child is mounted on its parent's worker).
    // Other inputs (a restored child's current props) wait, in order, until the work is released.
    let mut later = VecDeque::new();
    while let Some(msg) = local.pop_front() {
        let Msg::Input(id, kind, queued) = msg else {
            later.push_back(msg);
            continue;
        };
        if !matches!(kind, InputKind::Mount { boot: true, .. }) {
            later.push_back(Msg::Input(id, kind, queued));
            continue;
        }
        let inputs = vec![kind];
        let count = inputs.len() as i64;
        take_turn(
            &shared,
            w,
            &mut views,
            &mut slots,
            &id,
            inputs,
            queued,
            &mut timers,
            &mut local,
        );
        shared.inflight.fetch_sub(count, Ordering::SeqCst);
    }
    local = later;
    // The last worker to finish starts the clock; every worker then sends its agents' work. After
    // a failed boot it is dropped, outstanding in the journals for a restore.
    drop(booting);
    while !shared.released.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let failed = shared.boot_failed.load(Ordering::SeqCst);
    for slot in slots.values_mut() {
        for c in std::mem::take(&mut slot.parked) {
            if !failed {
                dispatch(&shared, w, slot, c, &mut timers, &mut local);
            }
            shared.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    }
    // After a failed boot nothing more runs here: inputs waiting stay outstanding in the
    // journals, and the worker waits to be stopped.
    if failed {
        shared.inflight.fetch_sub(local.len() as i64, Ordering::SeqCst);
        local.clear();
        timers = Timers::default();
    }
    loop {
        // Pull any ready channel messages first so urgent interrupts jump ahead of queued work
        // and coalesced frames collapse before an older frame is taken.
        drain_rx(&mut pending, &rx, &shared, w);
        // Give each source a turn: local completions cannot starve timers or control.
        let mut progressed = false;
        let urgent_pending = pending.front().is_some_and(is_urgent);
        if !urgent_pending && let Some(Msg::Input(id, kind, queued)) = local.pop_front() {
            let inputs = batching::collect(&mut local, &id, kind, shared.cfg.input_batch);
            let count = inputs.len() as i64;
            take_turn(
                &shared,
                w,
                &mut views,
                &mut slots,
                &id,
                inputs,
                queued,
                &mut timers,
                &mut local,
            );
            shared.inflight.fetch_sub(count, Ordering::SeqCst);
            progressed = true;
        }
        let now = shared.clock_ms();
        if !urgent_pending && let Some(id) = timers.pop_due(now) {
            // A timer's turn is measured as any input's: the worker's gauge and `long_input`.
            take_turn(
                &shared,
                w,
                &mut views,
                &mut slots,
                &id,
                vec![InputKind::Tick],
                Instant::now(),
                &mut timers,
                &mut local,
            );
            progressed = true;
        }
        let wait = if progressed || !local.is_empty() {
            0
        } else {
            timers.next_at().map_or(50, |at| (at - now).max(1) as u64).min(50)
        };
        // Nothing queued here: what this worker wrote is committed now, not after a group window.
        if !progressed && pending.is_empty() && local.is_empty() {
            shared.durable.request();
        }
        if pending.is_empty() {
            match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(message) => {
                    enqueue(&mut pending, message, &shared, Some(w));
                    drain_rx(&mut pending, &rx, &shared, w);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        match pending.pop_front() {
            Some(Msg::Input(id, kind, queued)) => {
                let inputs = batching::collect(&mut pending, &id, kind, shared.cfg.input_batch);
                let count = inputs.len() as i64;
                shared.gauges[w].queued.fetch_sub(count, Ordering::Relaxed);
                take_turn(
                    &shared,
                    w,
                    &mut views,
                    &mut slots,
                    &id,
                    inputs,
                    queued,
                    &mut timers,
                    &mut local,
                );
                shared.inflight.fetch_sub(count, Ordering::SeqCst);
            }
            Some(Msg::Inspect(g, ids)) => {
                inspect_here(&shared, &slots, &g, &ids);
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
            }
            Some(Msg::Durable(ids)) => {
                for id in ids {
                    if let Some(slot) = slots.get_mut(&id) {
                        release(&shared, w, slot, &mut timers, &mut local);
                    }
                }
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
            }
            Some(Msg::CollectBlobRoots(gather)) => {
                gc::collect_worker_blob_roots(&shared, &slots, &local, &pending, &gather);
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
            }
            Some(Msg::Shutdown) => break,
            None => {}
        }
    }
    if profiling {
        let mut merged = lock(&shared.tsx_profile);
        for (name, p) in crate::profile::tsx_take() {
            let e = merged.entry(name).or_default();
            e.calls += p.calls;
            e.inclusive_ns += p.inclusive_ns;
            e.self_ns += p.self_ns;
            e.same_props += p.same_props;
        }
    }
    // Images and snapshots are of committed journals.
    shared.durable.wait(shared.durable.written())?;
    // Then what was held for it: posts are answered; held requests are not issued while the
    // runtime stops, so they stay outstanding for the restore.
    for slot in slots.values_mut() {
        release(&shared, w, slot, &mut timers, &mut local);
    }
    // Each instance's recovery image and snapshot are worked out here, one instance after
    // another, and then written together. They are separate files that do not refer to each
    // other, and each write waits for the disk twice (the file, then its directory): written in
    // turn, a stop would take that long for every instance; written together, it takes that
    // long once, whatever the number of instances.
    let mut images = vec![];
    let mut snapshots = vec![];
    for slot in slots.values_mut() {
        let entry = slot.spec.entry.as_deref().unwrap_or(&shared.cfg.entry);
        if let Ok((view, _)) = views.get(&shared, &slot.app, entry, slot.agent.cfg.model.as_deref()) {
            if slot.persistence == Persistence::Compact {
                // Compact instances never overwrite their authoritative `checkpoint.<G>.json` in
                // place; clean shutdown rotates to a fresh generation with full sync instead.
                compaction::maybe_compact(&shared, slot, &view, true);
            } else if let Some(image) = due_image(slot, &view) {
                images.push((slot.spec.id.clone(), image));
            }
        }
        // A lost instance's placeholder never ran: the snapshot the instance left is kept, for
        // whoever repairs it. (A fresh child mounted later under its name writes its own.)
        let placeholder = shared.lost.contains(&slot.spec.id) && slot.error.is_some() && slot.journal.is_none();
        if slot.persistence != Persistence::Ephemeral
            && let Some(dir) = shared.instance_dir(&slot.spec.id).filter(|_| !placeholder)
        {
            // Secrets redacted, as in the trace: a snapshot is diagnostics, read by people.
            let value = redact(
                json!({"state": shared.expand_snapshot(&slot.agent.state()), "metrics": slot.agent.metrics, "clock_ms": slot.agent.clock_ms(), "error": slot.error}),
                &slot.secrets,
            );
            snapshots.push((dir.join("snapshot.json"), value.to_string().into_bytes()));
        }
    }
    // An image may refer to blobs no committed line refers to yet: they are synced first.
    let blobs = if images.is_empty() {
        Ok(())
    } else {
        shared.durable.sync_files()
    };
    let written = match &blobs {
        Ok(()) => together(&images, |(_, image)| image.write()),
        Err(error) => images.iter().map(|_| Err(error.clone())).collect(),
    };
    for ((id, image), result) in images.iter().zip(written) {
        let Some(slot) = slots.get_mut(id) else { continue };
        match result {
            Ok(()) => {
                if let Some(cache) = &mut slot.checkpoint {
                    cache.wrote(image);
                }
            }
            Err(error) => trace(slot, json!({"t":"checkpoint_error","error":error})),
        }
    }
    let snapshots_written = together(&snapshots, |(path, bytes)| atomic_bytes(path, bytes));
    // The traces last: a failed image is a line in one.
    let traces: Vec<&TraceWriter> = slots.values().filter_map(|slot| slot.trace.as_ref()).collect();
    let traces_synced = together(&traces, |writer| writer.sync_all());
    traces_synced
        .into_iter()
        .chain(snapshots_written)
        .collect::<Result<(), String>>()?;
    Ok(slots.values().map(|s| report_of(&shared, s)).collect())
}

fn report_of(shared: &Shared, s: &Slot) -> InstanceReport {
    InstanceReport {
        id: s.spec.id.clone(),
        worker: read_lock(&shared.route).get(&s.spec.id).copied().unwrap_or(0),
        diverged_at: s.agent.diverged_at(),
        metrics: s.agent.metrics.clone(),
        render_stats: s.agent.render_stats.clone(),
        stopped: s.agent.stopped().cloned(),
        state: if shared.cfg.report_state {
            shared.expand(&s.agent.state())
        } else {
            J::Null
        },
        journal_len: s.agent.journal_len(),
        persistence: s.persistence,
        compacted_before_input: s.compacted_before_input,
        replay_mode: s.replay_mode.as_str().to_owned(),
        error: s.error.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn feed(
    shared: &Arc<Shared>,
    w: usize,
    views: &mut Views,
    slots: &mut BTreeMap<String, Slot>,
    id: &str,
    kind: InputKind,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    let kind = match kind {
        InputKind::Completion { incarnation, input } => {
            if slots.get(id).is_none_or(|slot| slot.incarnation != incarnation) {
                return;
            }
            *input
        }
        kind => kind,
    };
    match kind {
        InputKind::Mount {
            app,
            entry,
            props,
            model,
            machines,
            restore,
            boot: _,
            mount,
            persistence,
        } => {
            let Some((parent, _)) = id.rsplit_once('/') else { return };
            let Some(p) = slots.get(parent) else { return };
            if slots.contains_key(id) {
                return;
            }
            let child_persistence = if persistence.rank() > p.persistence.rank() {
                p.persistence
            } else {
                persistence
            };
            let restore = restore && child_persistence != Persistence::Ephemeral;
            // Its start was committed and its record is gone: started anew it would repeat what
            // it did. It is reported failed, its files left as they are (`Cut::lost`).
            if restore
                && shared.lost.contains(id)
                && let Some(why) = shared.damaged.get(id)
            {
                lost(shared, w, id, why.clone());
                return;
            }
            lock(&shared.retired).remove(id);
            // The child's bindings come from its parent: machines a subset, the model one that exists.
            let base = PathBuf::from(&app);
            let mut spec = InstanceSpec::new(id, props);
            spec.max_new = p.spec.max_new;
            // Each child its own random sequence: from its parent's seed and its own id.
            spec.seed = p.spec.seed.wrapping_mul(31).wrapping_add(stable_hash(id));
            spec.machines = Some(
                machines
                    .into_iter()
                    .filter(|m| p.agent.cfg.machines.contains(m))
                    .collect(),
            );
            spec.model = model;
            spec.app = Some(base.display().to_string());
            spec.entry = Some(entry);
            spec.mount = Some(mount);
            spec.rank = p.spec.rank;
            spec.max_turns = p.spec.max_turns;
            spec.max_prompt = p.spec.max_prompt;
            spec.capabilities = p.spec.capabilities.clone();
            spec.inspectable = p.spec.inspectable;
            spec.persistence = Some(child_persistence);
            spec.compact = p.spec.compact;
            let env = p.agent.cfg.env.clone();
            // Restored if its start was committed (`Cut::registered`); a committed journal that is
            // missing is then damage, which fails its restore rather than starting it anew.
            let started = shared
                .instance_dir(id)
                .and_then(|d| std::fs::read(d.join("instance.json")).ok())
                .and_then(|b| serde_json::from_slice::<J>(&b).ok());
            // The files under this name are this mount's: a crash after the parent replaced the
            // child (its input committed) and before the old one's files were retired leaves the
            // old one's, which start anew (their files go aside) instead of being restored.
            let same_mount = started
                .as_ref()
                .and_then(|v| v["mount"].as_u64())
                .is_none_or(|m| m == mount);
            let restored = restore && same_mount && shared.registered.contains(id) && shared.instance_dir(id).is_some();
            // A restored child replays from the props it started with; the parent's current props,
            // if different, are then one more input.
            let current = spec.props.clone();
            if restored && let Some(first) = started.map(|v| v["props"].clone()) {
                spec.props = first;
            }
            if let Err(e) = start_instance(shared, w, views, slots, spec, base, env, restored, timers, local) {
                // As for an instance that fails at boot: it is reported failed, so the run's
                // report names it and a send to it says why it was not delivered.
                lost(shared, w, id, e);
                return;
            }
            if let Some(slot) = slots.get(id) {
                let mut now = slot.agent.state().clone();
                if let Some(fields) = now.as_object_mut() {
                    fields.remove("__ui");
                }
                if now != current {
                    push_local(shared, local, (id.to_string(), InputKind::Props { props: current }));
                }
            }
            return;
        }
        InputKind::Unmount => {
            let gone: Vec<String> = slots
                .keys()
                .filter(|k| *k == id || k.starts_with(&format!("{id}/")))
                .cloned()
                .collect();
            for k in gone {
                let Some(mut slot) = slots.remove(&k) else { continue };
                // Its held effects, and work it holds from the boot, are dropped: they stay
                // outstanding in its journal.
                shared.inflight.fetch_sub(
                    (std::mem::take(&mut slot.held).len() + std::mem::take(&mut slot.parked).len()) as i64,
                    Ordering::SeqCst,
                );
                let tokens: Vec<CancelToken> = lock(&shared.cancels)
                    .iter()
                    .filter(|((agent, _, _), _)| *agent == k)
                    .map(|(_, live)| live.token.clone())
                    .collect();
                for token in tokens {
                    token.cancel("unmounted");
                }
                evict_queued_agent_models(shared, &k);
                timers.forget(&k);
                let entry = slot.spec.entry.as_deref().unwrap_or(&shared.cfg.entry);
                if let Ok((view, _)) = views.get(shared, &slot.app, entry, slot.agent.cfg.model.as_deref()) {
                    if slot.persistence == Persistence::Compact {
                        compaction::maybe_compact(shared, &mut slot, &view, true);
                    } else {
                        save_checkpoint(shared, &mut slot, &view, true);
                    }
                }
                let entries = slot.agent.take_trace();
                for e in entries {
                    trace(&mut slot, e);
                }
                if slot.persistence != Persistence::Ephemeral
                    && let Some(dir) = shared.instance_dir(&k)
                {
                    let _ = atomic_value(
                        &dir.join("snapshot.json"),
                        &redact(
                            json!({"state": shared.expand_snapshot(&slot.agent.state()), "metrics": slot.agent.metrics, "clock_ms": slot.agent.clock_ms(), "error": slot.error}),
                            &slot.secrets,
                        ),
                    );
                }
                lock(&shared.retired).insert(k.clone(), report_of(shared, &slot));
                lock(&shared.status).remove(&k);
                write_lock(&shared.route).remove(&k);
            }
            // Its store (and its children's) is read from its file if it is mounted again; the
            // commit syncs its last puts through descriptors of its own (`Durable::stored`).
            shared.store.forget_tree(id);
            return;
        }
        _ => {}
    }
    // A message the sender waits on: acknowledged once journaled here, refused if this instance
    // is gone or failed.
    let (ack, kind) = match kind {
        InputKind::Event {
            name,
            payload,
            id,
            ack,
            urgent,
            coalesce,
        } => (
            ack,
            InputKind::Event {
                name,
                payload,
                id,
                ack: None,
                urgent,
                coalesce,
            },
        ),
        other => (None, other),
    };
    let Some(slot) = slots.get_mut(id) else { return };
    if slot.error.is_some() {
        return;
    }
    let clock_ms = shared.clock_ms().max(slot.agent.clock_ms());
    let input = match kind {
        InputKind::Reply {
            task,
            ids,
            cut_off,
            stats,
            prompt,
            aborted,
            in_think,
            publisher,
        } => {
            // A watcher sees the call's statistics too (time to first token, tokens per second).
            if let Some(f) = &shared.cfg.observer {
                (f.0)(
                    &slot.spec.id,
                    task,
                    Observed::Trace(&redact(stats.clone(), &slot.secrets)),
                );
            }
            let server = json!({"cached_tokens": stats["cached_tokens"], "ms": stats["ms"], "first_token_ms": stats["first_token_ms"],
                "wall_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)});
            trace(slot, stats);
            Input::Reply {
                task,
                ids,
                cut_off,
                clock_ms,
                prompt: Some(prompt),
                aborted,
                server: Some(server),
                in_think,
                publisher: publisher.map(|p| *p),
            }
        }
        InputKind::ModelError {
            task,
            error,
            kind,
            retry_after_ms,
            evidence,
        } => Input::ModelError {
            task,
            error,
            kind,
            retry_after_ms,
            evidence: evidence.map(|e| *e),
            clock_ms,
        },
        InputKind::Result { task, outcome } => Input::Result {
            task,
            outcome,
            clock_ms,
        },
        InputKind::Event { name, payload, id, .. } => Input::Event {
            name,
            payload,
            id,
            clock_ms,
        },
        InputKind::Props { props } => Input::Props { props, clock_ms },
        InputKind::Tick => Input::Tick { clock_ms },
        InputKind::Mount { .. } | InputKind::Unmount | InputKind::Completion { .. } => unreachable!(),
    };
    let entry = slot.spec.entry.clone().unwrap_or_else(|| shared.cfg.entry.clone());
    let (view, enc) = match views.get(shared, &slot.app, &entry, slot.agent.cfg.model.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            slot.error = Some(e);
            return;
        }
    };
    let journaled = apply(shared, w, &view, &enc, slot, input, timers, local);
    settle(shared, w, slot, ack.map(|a| *a), journaled, timers, local);
}

/// Answer a delivery's sender once its event is journaled here: a `send` at once (its answer is
/// itself an input, committed after this one), an embedder's post once the line is committed.
pub(super) fn settle(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    ack: Option<delivery::Ack>,
    journaled: bool,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    let Some(ack) = ack else { return };
    if journaled && ack.waits_for_commit() && slot.journal.is_some() {
        hold(shared, w, slot, Held::Answer(ack), timers, local);
    } else {
        ack.finish(journaled);
    }
}

/// Prepare an input for `slot`: durable instances lower large strings into `blobs/` before
/// journaling, while ephemeral instances expand any incoming blob references from durable
/// parents or peers so they receive plain strings without creating disk state.
pub(super) fn prepare_input(shared: &Shared, slot: &Slot, input: &mut Input) -> Result<(), String> {
    if slot.persistence == Persistence::Ephemeral {
        expand_input_for_ephemeral(shared, input)
    } else {
        slot.agent.lower_input(input)
    }
}

fn expand_input_for_ephemeral(shared: &Shared, input: &mut Input) -> Result<(), String> {
    let Some(blobs) = shared.store.blobs() else {
        return Ok(());
    };
    match input {
        Input::Batch { inputs } => {
            for member in inputs {
                expand_input_for_ephemeral(shared, member)?;
            }
        }
        Input::Event { payload, .. } => {
            *payload = blobs.expand(payload)?;
        }
        Input::Props { props, .. } => {
            *props = blobs.expand(props)?;
        }
        Input::Result { outcome, .. } => match outcome {
            Outcome::Ok(v) => *v = blobs.expand(v)?,
            Outcome::Error(e) => *e = blobs.text(e)?.into_owned(),
            Outcome::CodedError { message, .. } => *message = blobs.text(message)?.into_owned(),
        },
        _ => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
/// Journal `input`, then apply it. Returns whether it was journaled (durable).
pub(super) fn apply(
    shared: &Arc<Shared>,
    w: usize,
    view: &View,
    enc: &Encoder,
    slot: &mut Slot,
    mut input: Input,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) -> bool {
    // Large strings are lowered on disk for durable instances or expanded for ephemeral ones.
    if let Err(e) = prepare_input(shared, slot, &mut input) {
        slot.error = Some(format!("blob storage failed: {e}"));
        flush(shared, slot, timers);
        return false;
    }
    // Journal first. The line is durable at its epoch's commit, before any effect it causes
    // leaves the process (`hold`).
    if let Some(journal) = slot.journal.as_mut() {
        let line = format!("{}\n", serde_json::to_string(&input).unwrap());
        match shared.durable.append(journal, line.as_bytes()) {
            Ok(epoch) => slot.epoch = epoch,
            Err(e) => {
                slot.error = Some(format!("journal durability failed: {e}"));
                flush(shared, slot, timers);
                return false;
            }
        }
        if let Some(cache) = &mut slot.checkpoint {
            cache.appended(line.as_bytes());
        }
    }
    let was_stopped = slot.agent.stopped().is_some();
    match contained(|| slot.agent.handle(view, enc, input)) {
        Ok(commands) => {
            for c in commands {
                dispatch(shared, w, slot, c, timers, local);
            }
        }
        Err(e) => {
            // An app error that escapes the agent (not a handler error, which becomes a tool
            // result), or a panic, stops this agent; the others continue.
            slot.error = Some(e.clone());
            trace(slot, json!({"t": "agent_error", "error": e}));
        }
    }
    flush(shared, slot, timers);
    if let Some(cache) = &mut slot.checkpoint {
        cache.handled(&slot.agent);
    }
    let just_stopped = !was_stopped && slot.agent.stopped().is_some();
    if slot.persistence == Persistence::Compact {
        compaction::maybe_compact(shared, slot, view, just_stopped);
    } else {
        save_checkpoint(shared, slot, view, just_stopped);
    }
    true
}

/// One live call of an instance: what cancels it (the run closing, the agent no longer
/// needing it), and for a model call the flag its app's abort signal sets.
pub(super) struct Live {
    pub(super) token: CancelToken,
    pub(super) abort: Option<Arc<AtomicBool>>,
}

/// A worker's timers: when each of its instances is next due. Ordered by time, and listed by
/// instance, so finding the next one and dropping an instance's stale ones cost what that
/// instance has, not what the whole worker has.
#[derive(Default)]
pub(super) struct Timers {
    due: BTreeSet<(i64, String)>,
    of: HashMap<String, Vec<i64>>,
}

impl Timers {
    pub(super) fn push(&mut self, at: i64, id: String) {
        if self.due.insert((at, id.clone())) {
            self.of.entry(id).or_default().push(at);
        }
    }
    /// The instance whose timer is due first, taken off.
    fn pop_due(&mut self, now: i64) -> Option<String> {
        let (at, id) = self.due.first().filter(|(at, _)| *at <= now)?.clone();
        self.due.remove(&(at, id.clone()));
        if let Some(ats) = self.of.get_mut(&id) {
            ats.retain(|t| *t != at);
        }
        Some(id)
    }
    fn next_at(&self) -> Option<i64> {
        self.due.first().map(|(at, _)| *at)
    }
    /// Keep only `id`'s timers that are in `live` (sorted): a wait that ended early leaves none.
    fn keep(&mut self, id: &str, live: &[i64]) {
        let Timers { due, of } = self;
        if let Some(ats) = of.get_mut(id) {
            ats.retain(|at| {
                let live = live.binary_search(at).is_ok();
                if !live {
                    due.remove(&(*at, id.to_string()));
                }
                live
            });
            if ats.is_empty() {
                of.remove(id);
            }
        }
    }
    fn forget(&mut self, id: &str) {
        for at in self.of.remove(id).unwrap_or_default() {
            self.due.remove(&(at, id.to_string()));
        }
    }
}

/// One turn of a worker: a group of inputs to one instance. The worker's gauge shows it while it
/// runs. A turn longer than `long_input_ms`, counted from when its first input was queued, writes
/// a `long_input` trace record: how long it waited, how long it ran, and how much of that was
/// rendering and layout (the rest is handlers and writing the journal), as a browser reports a
/// long task.
#[allow(clippy::too_many_arguments)]
fn take_turn(
    shared: &Arc<Shared>,
    w: usize,
    views: &mut Views,
    slots: &mut BTreeMap<String, Slot>,
    id: &str,
    inputs: Vec<InputKind>,
    queued: Instant,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    let gauge = &shared.gauges[w];
    let started = Instant::now();
    let count = inputs.len();
    *lock(&gauge.current) = id.to_string();
    gauge.busy_since_ms.store(now_ms(), Ordering::Relaxed);
    let before = slots
        .get(id)
        .map(|s| (s.agent.render_stats.render_us, s.agent.render_stats.layout_us));
    batching::feed_group(shared, w, views, slots, id, inputs, timers, local);
    gauge.busy_since_ms.store(0, Ordering::Relaxed);
    let (wait, ran) = (started.duration_since(queued), started.elapsed());
    gauge.last_wait_ms.store(wait.as_millis() as u64, Ordering::Relaxed);
    let Some(limit) = shared.cfg.long_input_ms else { return };
    if (wait + ran).as_millis() as u64 <= limit {
        return;
    }
    gauge.long_turns.fetch_add(1, Ordering::Relaxed);
    let (Some(slot), Some((render0, layout0))) = (slots.get_mut(id), before) else {
        return;
    };
    let ms = |us: u64| us as f64 / 1000.0;
    let render = slot.agent.render_stats.render_us.saturating_sub(render0);
    let layout = slot.agent.render_stats.layout_us.saturating_sub(layout0);
    let ran_us = ran.as_micros() as u64;
    let entry = json!({"t": "long_input", "worker": w, "inputs": count, "queued_ms": ms(wait.as_micros() as u64),
        "turn_ms": ms(ran_us), "render_ms": ms(render), "layout_ms": ms(layout),
        "other_ms": ms(ran_us.saturating_sub(render + layout))});
    if let Some(f) = &shared.cfg.observer {
        (f.0)(id, 0, Observed::Trace(&redact(entry.clone(), &slot.secrets)));
    }
    trace(slot, entry);
}

/// Run `item` once the input that caused it is committed: now if it is, otherwise after the
/// effects held before it.
pub(super) fn hold(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    item: Held,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    if slot.held.is_empty() {
        match shared.durable.watch(w, &slot.spec.id, slot.epoch) {
            Ready::Now => return run_held(shared, w, slot, item, timers, local),
            Ready::Failed(error) => {
                slot.error = Some(error);
                return flush(shared, slot, timers);
            }
            Ready::Later => {}
        }
    }
    // A held item counts as in flight: the run is not idle while it waits.
    shared.inflight.fetch_add(1, Ordering::SeqCst);
    slot.held.push_back((slot.epoch, item));
}

/// After a commit: run the held effects it covers, in order.
fn release(shared: &Arc<Shared>, w: usize, slot: &mut Slot, timers: &mut Timers, local: &mut VecDeque<Msg>) {
    while let Some(&(epoch, _)) = slot.held.front() {
        match shared.durable.watch(w, &slot.spec.id, epoch) {
            Ready::Later => return,
            Ready::Failed(error) => {
                shared
                    .inflight
                    .fetch_sub(std::mem::take(&mut slot.held).len() as i64, Ordering::SeqCst);
                slot.error = Some(error);
                return flush(shared, slot, timers);
            }
            Ready::Now => {
                let (_, item) = slot.held.pop_front().unwrap();
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
                run_held(shared, w, slot, item, timers, local);
            }
        }
    }
}

fn run_held(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    item: Held,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    match item {
        Held::Command(cmd) => dispatch_now(shared, w, slot, cmd, timers, local),
        Held::Answer(ack) => ack.finish(true),
    }
}

pub(super) fn trace(slot: &mut Slot, mut entry: J) {
    // Every record has its time, in the journal's clock (the agent's records carry their own).
    if let Some(o) = entry.as_object_mut() {
        o.entry("at_ms").or_insert(json!(slot.agent.clock_ms()));
    }
    if let Some(f) = slot.trace.as_mut() {
        let line = serde_json::to_string(&redact(entry, &slot.secrets)).unwrap();
        f.write_line(&line);
    }
}

/// Write the agent's trace entries and publish its status for the coordinator.
pub(super) fn flush(shared: &Shared, slot: &mut Slot, timers: &mut Timers) {
    let entries = slot.agent.take_trace();
    for e in entries {
        if let Some(f) = &shared.cfg.observer {
            (f.0)(&slot.spec.id, 0, Observed::Trace(&redact(e.clone(), &slot.secrets)));
        }
        trace(slot, e);
    }
    let summary = slot.agent.outstanding_summary();
    // The agent's own timers are the live ones: a wait that ended early leaves none behind.
    let mut live = summary.timers;
    live.sort_unstable();
    timers.keep(&slot.spec.id, &live);
    let (outstanding, phase, retrying) = (summary.count, summary.phase, summary.retrying);
    let stopped = slot.agent.stopped().is_some() || slot.error.is_some();
    lock(&shared.status).insert(
        slot.spec.id.clone(),
        Status {
            stopped,
            outstanding,
            turns: slot.agent.metrics.turns,
            generated_tokens: slot.agent.metrics.generated_tokens,
            handler_errors: slot.agent.metrics.handler_errors,
            last_activity_ms: now_ms(),
            failed: slot.error.is_some(),
            phase,
            retrying,
            persistence: slot.persistence,
            compacted_before_input: slot.compacted_before_input,
            compaction_blocked: slot.checkpoint.as_ref().and_then(|c| c.blocked_reason()),
            replay_mode: slot.replay_mode,
        },
    );
}
