//! What an agent asks for, carried out: model calls, machine calls, storage, timers, messages to other
//! agents and new agents.
use super::*;

/// Issue a command. What leaves the process (a model request, a machine call, a store
/// operation) is held until the input that caused it is committed; deliveries to other
/// instances, timers and the instance tree are not.
pub(super) fn dispatch(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    cmd: Command,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    let waits = match &cmd {
        Command::Generate { .. } => true,
        Command::Call { name, .. } => name.starts_with("machine:"),
        // A fresh mount over an old instance retires it, which no recovery undoes: the worker
        // waits for the commit of the input that mounts it (rare, and in order with the tree).
        Command::Mount { key, persistence, .. }
            if *persistence != Persistence::Ephemeral
                && shared.instance_dir(&format!("{}/{key}", slot.spec.id)).is_some() =>
        {
            if let Err(error) = shared.durable.wait(slot.epoch) {
                slot.error = Some(error);
                return flush(shared, slot, timers);
            }
            false
        }
        Command::Cancel { task } => {
            let found = slot.held.iter().position(|(_, held)| matches!(held, Held::Command(Command::Generate { task: t, .. } | Command::Call { task: t, .. }) if t == task));
            // A held request that is no longer needed is never issued.
            if let Some(i) = found {
                slot.held.remove(i);
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
                return;
            }
            false
        }
        // A held model call that is stopped before it starts answers at once, with nothing.
        Command::Abort { task } => {
            let task = *task;
            let found = slot
                .held
                .iter()
                .position(|(_, held)| matches!(held, Held::Command(Command::Generate { task: t, .. }) if *t == task));
            if let Some(i) = found {
                let Some((
                    _,
                    Held::Command(Command::Generate {
                        ids,
                        prompt_hash,
                        in_think,
                        publisher,
                        ..
                    }),
                )) = slot.held.remove(i)
                else {
                    unreachable!()
                };
                shared.inflight.fetch_sub(1, Ordering::SeqCst);
                let reply = InputKind::Reply {
                    task,
                    ids: vec![],
                    cut_off: false,
                    aborted: true,
                    stats: json!({"t": "generate", "task": task, "tokens": 0, "aborted": true}),
                    prompt: prompt_hash.unwrap_or_else(|| super::super::instance::prompt_hash(&ids)),
                    in_think,
                    publisher: publisher.map(Box::new),
                };
                return push_local(shared, local, (slot.spec.id.clone(), reply));
            }
            false
        }
        _ => false,
    };
    if waits {
        hold(shared, w, slot, Held::Command(cmd), timers, local)
    } else {
        dispatch_now(shared, w, slot, cmd, timers, local)
    }
}

pub(super) fn dispatch_now(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    cmd: Command,
    timers: &mut Timers,
    local: &mut VecDeque<Msg>,
) {
    let id = slot.spec.id.clone();
    let incarnation = slot.incarnation;
    match cmd {
        Command::Timer { at_ms } => timers.push(at_ms, id),
        // The instance tree: children live on their parent's worker.
        Command::Mount {
            key,
            app,
            entry,
            props,
            model,
            machines,
            mount,
            persistence,
        } => push_local(
            shared,
            local,
            (
                format!("{id}/{key}"),
                InputKind::Mount {
                    app,
                    entry,
                    props,
                    model,
                    machines,
                    restore: false,
                    boot: false,
                    mount,
                    persistence,
                },
            ),
        ),
        Command::Props { key, props } => push_local(shared, local, (format!("{id}/{key}"), InputKind::Props { props })),
        Command::Unmount { key } => push_local(shared, local, (format!("{id}/{key}"), InputKind::Unmount)),
        // A child calls a callback its parent passed in props: an event in the parent.
        Command::Callback { name, args } => {
            if let Some((parent, key)) = id.rsplit_once('/') {
                push_local(
                    shared,
                    local,
                    (
                        parent.to_string(),
                        InputKind::Event {
                            name: format!("mount:{key}:{name}"),
                            payload: json!({"$args": args}),
                            ack: None,
                            id: None,
                            urgent: false,
                            coalesce: None,
                        },
                    ),
                );
            }
        }
        Command::Cancel { task } => {
            let live = lock(&shared.cancels).remove(&(id.clone(), incarnation, task));
            if let Some(live) = live {
                live.token.cancel("the agent no longer needs it");
            }
            evict_queued_model(shared, &id, incarnation, task, false);
        }
        // The model call stops immediately (even during prefill, a silent mid-stream stall, or
        // while parked in the model gate) and answers with what it generated so far. A call
        // already answered is not found: its whole reply is journaled.
        Command::Abort { task } => {
            // Clone handles and release `cancels` before invoking cancel callbacks or evicting.
            let target = lock(&shared.cancels)
                .get(&(id.clone(), incarnation, task))
                .map(|live| (live.token.clone(), live.abort.clone()));
            if let Some((token, abort)) = target {
                if let Some(flag) = abort {
                    flag.store(true, Ordering::SeqCst);
                }
                token.cancel_by_signal("aborted by signal");
            }
            evict_queued_model(shared, &id, incarnation, task, true);
        }
        cmd @ Command::Generate { .. } => dispatch_generate(shared, w, slot, cmd, local),
        Command::Call { task, name, args } => dispatch_call(shared, w, slot, task, name, args, local),
    }
}

fn dispatch_generate(shared: &Arc<Shared>, w: usize, slot: &mut Slot, cmd: Command, local: &mut VecDeque<Msg>) {
    let Command::Generate {
        task,
        ids,
        stop,
        max_new,
        opts,
        prompt_hash,
        images,
        media,
        in_think,
        publisher,
    } = cmd
    else {
        unreachable!();
    };
    let id = slot.spec.id.clone();
    let incarnation = slot.incarnation;
    if shared.closing.load(Ordering::SeqCst) {
        return;
    }
    // Restore race: if `outstanding` already marked this task as aborting before dispatch, answer
    // immediately with an empty aborted reply without touching the model gate or network.
    if slot.agent.is_aborting(task) {
        let reply = InputKind::Reply {
            task,
            ids: vec![],
            cut_off: false,
            aborted: true,
            stats: json!({"t": "generate", "task": task, "tokens": 0, "aborted": true}),
            prompt: prompt_hash.unwrap_or_else(|| super::super::instance::prompt_hash(&ids)),
            in_think,
            publisher: publisher.map(Box::new),
        };
        return push_local(shared, local, (id, reply));
    }
    let binding_name = slot.agent.cfg.model.as_deref().unwrap_or("default").to_string();
    let Some((binding_enc, model)) = slot
        .agent
        .cfg
        .model
        .as_ref()
        .and_then(|m| shared.models.get(m))
        .cloned()
    else {
        shared.done(&id, incarnation, task);
        return push_local(
            shared,
            local,
            (
                id.clone(),
                InputKind::ModelError {
                    task,
                    kind: super::super::model::FailureKind::Refused,
                    retry_after_ms: None,
                    error: format!("no model binding {:?}", slot.agent.cfg.model),
                    evidence: Some(Box::new(super::super::model::ModelErrorEvidence {
                        code: super::super::model::FailureCode::RequestRejected,
                        phase: Some(super::super::model::AttemptPhase::Unsent),
                        tag: opts.tag,
                        status: None,
                        request_id: None,
                        generation_id: None,
                        rate_limited: false,
                        usage: None,
                        model: None,
                    })),
                },
            ),
        );
    };
    let quota_group = shared.quota_groups.get(&binding_name).cloned();
    // The call is live from here: one record, with its token and its abort flag.
    let (cancel, abort) = shared.model_token(&id, incarnation, task);
    // Listed, then checked: the run's close either sees this call or this call sees the
    // close (and stays outstanding for a restore), never neither.
    if shared.closing.load(Ordering::SeqCst) {
        shared.done(&id, incarnation, task);
        return;
    }
    let ranks = model.ranks();
    let rank = slot
        .spec
        .rank
        .or_else(|| (ranks > 1).then(|| (stable_hash(&id) % ranks as u64) as usize));
    let call = slot
        .agent
        .task_owner(task)
        .map(|(handler, effect)| super::super::model::CallId {
            instance: id.clone(),
            incarnation,
            handler,
            effect,
            task,
        });
    let mut req = GenRequest {
        sampling: opts.sampling,
        extra_body: opts.extra_body,
        tag: opts.tag,
        images,
        media,
        diagnostics: shared.diagnostics.clone(),
        call,
        ..GenRequest::new(&id, ids, max_new, stop, rank, cancel.clone())
    };
    // A pipe: validate the bound machine role up front, but defer spawning its writer thread
    // until this call is admitted by the model gate so parked calls hold no OS threads.
    let pipe_spec = if let Some(options) = opts.pipe.as_deref() {
        let role = options["machine"].as_str().unwrap_or_default();
        let exec = shared
            .machines
            .get(role)
            .cloned()
            .filter(|_| slot.agent.cfg.machines.iter().any(|m| m == role));
        let Some(exec) = exec else {
            shared.done(&id, incarnation, task);
            return push_local(
                shared,
                local,
                (
                    id.clone(),
                    InputKind::ModelError {
                        task,
                        kind: super::super::model::FailureKind::Refused,
                        retry_after_ms: None,
                        error: format!("model(): pipe: no machine {role:?} is bound to this agent"),
                        evidence: Some(Box::new(super::super::model::ModelErrorEvidence {
                            code: super::super::model::FailureCode::RequestRejected,
                            phase: Some(super::super::model::AttemptPhase::Unsent),
                            tag: req.tag,
                            status: None,
                            request_id: None,
                            generation_id: None,
                            rate_limited: false,
                            usage: None,
                            model: None,
                        })),
                    },
                ),
            );
        };
        // Cancel the pipe only on task cancel or host close, not on an app `AbortSignal`: already
        // emitted deltas still drain cleanly to the sink before the aborted reply resolves.
        let pipe_cancel = CancelToken::new();
        let req_cancel = req.cancel.clone();
        let pc = pipe_cancel.clone();
        req.cancel.on_cancel(move || {
            if !req_cancel.cancelled_by_signal() {
                pc.cancel(&req_cancel.reason());
            }
        });
        let ctx = CallContext {
            client: Client {
                id: shared.instance_key(&id),
                name: id.clone(),
            },
            call: task,
            env: slot.agent.cfg.env.clone(),
            cancel: pipe_cancel,
            blobs: None,
            output: None,
        };
        Some((exec, ctx, options.clone(), binding_enc.clone()))
    } else {
        None
    };
    let stream = opts.abortable || pipe_spec.is_some();
    // The job's inflight unit is released when the worker consumes the reply it posts.
    shared.inflight.fetch_add(1, Ordering::SeqCst);
    let job_shared = shared.clone();
    let queued_at = Instant::now();
    let abort_shared = shared.clone();
    let abort_id = id.clone();
    let abort_prompt = prompt_hash
        .clone()
        .unwrap_or_else(|| super::super::instance::prompt_hash(&req.ids));
    let abort_publisher = publisher.clone();
    let on_abort: Box<dyn FnOnce() + Send> = Box::new(move || {
        let kind = InputKind::Reply {
            task,
            ids: vec![],
            cut_off: false,
            aborted: true,
            stats: json!({"t": "generate", "task": task, "tokens": 0, "aborted": true}),
            prompt: abort_prompt,
            in_think,
            publisher: abort_publisher.map(Box::new),
        };
        abort_shared.answer(
            w,
            Msg::Input(
                abort_id,
                InputKind::Completion {
                    incarnation,
                    input: Box::new(kind),
                },
                Instant::now(),
            ),
        );
    });
    let job_group = quota_group.clone();
    submit_model(
        shared,
        shared.lane_of(&binding_name, rank.unwrap_or(0)),
        QueuedModel {
            agent: id,
            incarnation,
            task,
            priority: opts.priority,
            quota_group,
            cancel,
            on_abort: Some(on_abort),
            job: Box::new(move |lease| {
                // RAII guard ensures a probe lease is always finished (even on panic or early
                // return) and at most once.
                struct QuotaGuard {
                    shared: Arc<Shared>,
                    lease: Mutex<Option<QuotaLease>>,
                }
                impl QuotaGuard {
                    fn finish(&self, outcome: QuotaOutcome) {
                        if let Some(lease) = lock(&self.lease).take() {
                            self.shared.quota.finish(&lease, outcome, Instant::now());
                            if lease.is_probe {
                                pump_model(&self.shared);
                            }
                        }
                    }
                }
                impl Drop for QuotaGuard {
                    fn drop(&mut self) {
                        self.finish(QuotaOutcome::Inconclusive);
                    }
                }
                let guard = lease.map(|lease| {
                    Arc::new(QuotaGuard {
                        shared: job_shared.clone(),
                        lease: Mutex::new(Some(lease)),
                    })
                });
                if let (Some(group), Some(guard)) = (&job_group, &guard) {
                    let hook_shared = job_shared.clone();
                    let hook_group = group.clone();
                    let hook_guard = guard.clone();
                    req.with_attempt_hook(move |meta| {
                        if meta.rate_limited {
                            let wait = meta.retry_after_ms.map(Duration::from_millis);
                            hook_shared.quota.record_rate_limit(&hook_group, Instant::now(), wait);
                            hook_guard.finish(QuotaOutcome::RateLimited);
                        } else if meta.phase >= super::super::model::AttemptPhase::ResponseHead && meta.status.is_some()
                        {
                            hook_guard.finish(QuotaOutcome::Recovered);
                        }
                    });
                }
                let (started, at_ms) = (Instant::now(), job_shared.clock_ms());
                let queue_ms = queued_at.elapsed().as_secs_f64() * 1000.0;
                let observer = job_shared
                    .cfg
                    .observer
                    .clone()
                    .filter(|_| job_shared.cfg.observe_deltas);
                // Stopped by its signal: what was generated before is the reply.
                let mut aborted = abort.load(Ordering::SeqCst);
                let mut pipe = (!aborted)
                    .then(|| pipe_spec.map(|(exec, ctx, options, enc)| Pipe::new(exec, ctx, &options, Some(enc))))
                    .flatten();
                // A client that panics fails this call, which the agent hears as a model error.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if aborted {
                        return Ok(super::super::model::GenReply::default());
                    }
                    if observer.is_none() && !stream {
                        return model.generate(&req);
                    }
                    model.generate_stream(&req, &mut |delta| {
                        if let Some(pipe) = &mut pipe {
                            pipe.write(delta);
                        }
                        if let Some(f) = &observer {
                            (f.0)(&req.client, task, delta.into());
                        }
                        aborted = abort.load(Ordering::SeqCst);
                        !aborted
                    })
                }))
                .unwrap_or_else(|panic| {
                    Err(super::super::model::ModelError::fatal(format!(
                        "the model client {}",
                        panicked(panic)
                    )))
                });
                // Fallback quota settlement for custom `Model` implementations that return
                // `AttemptMeta` without invoking `req.observe_attempt`.
                if let (Some(group), Some(guard)) = (&job_group, &guard) {
                    match &result {
                        Ok(r) => match &r.attempt {
                            Some(meta) if meta.rate_limited => {
                                let wait = meta.retry_after_ms.map(Duration::from_millis);
                                job_shared.quota.record_rate_limit(group, Instant::now(), wait);
                                guard.finish(QuotaOutcome::RateLimited);
                            }
                            Some(meta) if meta.status.is_some() => guard.finish(QuotaOutcome::Recovered),
                            Some(_) => guard.finish(QuotaOutcome::Inconclusive),
                            None if !aborted && !r.aborted => guard.finish(QuotaOutcome::Recovered),
                            None => guard.finish(QuotaOutcome::Inconclusive),
                        },
                        Err(e) => match e.attempt.as_deref() {
                            Some(meta) if meta.rate_limited => {
                                let wait = meta.retry_after_ms.map(Duration::from_millis).or(e.retry_after);
                                job_shared.quota.record_rate_limit(group, Instant::now(), wait);
                                guard.finish(QuotaOutcome::RateLimited);
                            }
                            Some(meta) if meta.status.is_some() => guard.finish(QuotaOutcome::Recovered),
                            _ => guard.finish(QuotaOutcome::Inconclusive),
                        },
                    }
                }
                // A call the host cancelled (the run closing) is not the model's failure:
                // nothing is journaled, the call stays outstanding, and a restore issues it again.
                if result.is_err() && req.cancel.cancelled_by_host() {
                    job_shared.done(&req.client, incarnation, task);
                    job_shared.inflight.fetch_sub(1, Ordering::SeqCst);
                    return;
                }
                let kind = match result {
                    Ok(r) => {
                        aborted = aborted || r.aborted;
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        let stats = json!({"t": "generate", "task": task, "at_ms": at_ms, "prompt_tokens": req.ids.len(), "tokens": r.ids.len(), "ms": ms, "harness_queue_ms": queue_ms,
                        "first_token_ms": r.first_token_ms, "tokens_per_s": r.ids.len() as f64 / (ms / 1000.0).max(1e-9),
                        "cached_tokens": r.cached_tokens, "cut_off": r.cut_off, "aborted": aborted, "rank": req.rank, "tag": req.tag,
                        "model_meta": r.model_meta, "request_id": r.request_id, "attempts": r.attempts});
                        InputKind::Reply {
                            task,
                            ids: r.ids,
                            cut_off: r.cut_off,
                            aborted,
                            stats,
                            prompt: prompt_hash.unwrap_or_else(|| super::super::instance::prompt_hash(&req.ids)),
                            in_think,
                            publisher: publisher.map(Box::new),
                        }
                    }
                    // A reply partly written to a pipe cannot be started again: whoever reads
                    // the pipe would get its beginning twice. The app gets the error.
                    Err(e) if pipe.as_ref().is_some_and(|p| p.wrote) => {
                        let mut evidence = e.evidence(req.tag.clone());
                        evidence.code = super::super::model::FailureCode::Partial;
                        InputKind::ModelError {
                            task,
                            kind: super::super::model::FailureKind::Partial,
                            retry_after_ms: None,
                            error: format!(
                                "{e}, after part of the reply was written to its pipe ({}ms)",
                                started.elapsed().as_millis()
                            ),
                            evidence: Some(Box::new(evidence)),
                        }
                    }
                    Err(e) => {
                        let evidence = e.evidence(req.tag.clone());
                        InputKind::ModelError {
                            task,
                            kind: e.kind,
                            retry_after_ms: e.retry_after.map(|d| d.as_millis() as u64),
                            error: format!("{e} ({}ms)", started.elapsed().as_millis()),
                            evidence: Some(Box::new(evidence)),
                        }
                    }
                };
                job_shared.done(&req.client, incarnation, task);
                let post = move || {
                    job_shared.answer(
                        w,
                        Msg::Input(
                            req.client,
                            InputKind::Completion {
                                incarnation,
                                input: Box::new(kind),
                            },
                            Instant::now(),
                        ),
                    )
                };
                // The reply reaches the app after every piece piped before it reached its sink
                // (what the app writes next comes after them), on the pipe's own time: this
                // model thread is free for the next call.
                match pipe {
                    Some(pipe) => {
                        std::thread::spawn(move || {
                            pipe.finish();
                            post();
                        });
                    }
                    None => post(),
                }
            }),
        },
    );
}

fn dispatch_call(
    shared: &Arc<Shared>,
    w: usize,
    slot: &mut Slot,
    task: u64,
    name: String,
    args: J,
    local: &mut VecDeque<Msg>,
) {
    // Held requests remain outstanding and are reissued by journal recovery.
    if shared.closing.load(Ordering::SeqCst) {
        return;
    }
    let id = slot.spec.id.clone();
    let incarnation = slot.incarnation;
    let reply = |local: &mut VecDeque<Msg>, outcome: Outcome| {
        push_local(shared, local, (id.clone(), InputKind::Result { task, outcome }))
    };
    if name != "inspect" && !name.starts_with("machine:") && !slot.spec.allows(&name) {
        return reply(local, Outcome::Error(format!("this instance may not call {name}")));
    }
    match name.as_str() {
        "send" => {
            if let Err(error) = delivery::send(shared, &id, incarnation, task, &args) {
                reply(local, Outcome::Error(error));
            }
        }
        "inspect" => dispatch_inspect(shared, w, slot, task, &args, local),
        n if n.starts_with("store.") => {
            let mutates = n == "store.put" || n == "store.delete";
            let before = mutates.then(|| shared.store.file_len_gen(&id)).flatten();
            // Identified by the call (the incarnation's task), which a restore issues again
            // with the same id: a put or delete made again returns its recorded outcome.
            let request = format!("{incarnation}:{task}");
            let outcome = shared.store.call_for(&id, n, &args, Some(&request));
            // A put or delete record is committed with the journals: synced and recorded in the
            // cut before any line that learns its result, and cut back with them.
            if let Some((path, generation, was)) = before
                && let Some((_, _, len)) = shared.store.file_len_gen(&id)
                && len != was
            {
                let writer = shared.store.writer(&id);
                shared
                    .durable
                    .stored(&id, incarnation, generation, &path, writer, len, was == 0);
            }
            reply(local, outcome.map_or_else(Outcome::Error, Outcome::Ok))
        }
        n if n.starts_with("machine:") => {
            dispatch_machine_call(shared, w, slot, task, &n["machine:".len()..], args, local)
        }
        other => reply(local, Outcome::Error(format!("{other} is not a harness API"))),
    }
}

/// A copy of other instances' state, made on their workers between their inputs.
fn dispatch_inspect(shared: &Arc<Shared>, w: usize, slot: &Slot, task: u64, args: &J, local: &mut VecDeque<Msg>) {
    let id = slot.spec.id.clone();
    let incarnation = slot.incarnation;
    let reply = |local: &mut VecDeque<Msg>, outcome: Outcome| {
        push_local(shared, local, (id.clone(), InputKind::Result { task, outcome }))
    };
    if slot.spec.inspect.is_empty() {
        return reply(
            local,
            Outcome::Error("this instance may not call inspect (its spec grants no `inspect`)".into()),
        );
    }
    let select = match super::super::inspect::parse_select(&args["select"]) {
        Ok(s) => s,
        Err(e) => return reply(local, Outcome::Error(e)),
    };
    let text = match &args["as"] {
        J::Null => false,
        J::String(a) if a == "text" => true,
        _ => return reply(local, Outcome::Error("inspect: `as` is \"text\" or absent".into())),
    };
    let star = args["targets"] == "*";
    let route = shared.route.read().unwrap_or_else(|e| e.into_inner());
    let ids: Vec<String> = match &args["targets"] {
        _ if star => {
            let mut ids: Vec<String> = route
                .keys()
                .filter(|t| **t != id && slot.spec.may_inspect(t))
                .cloned()
                .collect();
            ids.sort();
            ids
        }
        J::String(t) => vec![t.clone()],
        J::Array(a) if a.iter().all(J::is_string) => a.iter().map(|t| t.as_str().unwrap().to_string()).collect(),
        _ => {
            return reply(
                local,
                Outcome::Error("inspect(targets): an id, a list of ids, or \"*\"".into()),
            );
        }
    };
    if let Some(t) = ids.iter().find(|t| !slot.spec.may_inspect(t)) {
        return reply(
            local,
            Outcome::Error(format!(
                "this agent may not inspect {t} (its spec's `inspect` does not name it)"
            )),
        );
    }
    let mut by_worker: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut parts = BTreeMap::new();
    for t in ids {
        match route.get(&t) {
            Some(&tw) => by_worker.entry(tw).or_default().push(t),
            None => {
                parts.insert(t.clone(), (json!({"error": format!("no instance {t}")}), None));
            }
        }
    }
    drop(route);
    let g = Arc::new(Gather {
        caller: id.clone(),
        incarnation,
        worker: w,
        task,
        select,
        since: args["since"].clone(),
        text,
        star,
        pending: AtomicUsize::new(by_worker.len().max(1)),
        parts: Mutex::new(parts),
    });
    if by_worker.is_empty() {
        answer_inspect(shared, &g)
    }
    for (tw, ids) in by_worker {
        shared.post(tw, Msg::Inspect(g.clone(), ids));
    }
}

/// A machine call, checked against the agent's bindings here too: the host, not the agent, holds
/// the authority.
fn dispatch_machine_call(
    shared: &Arc<Shared>,
    w: usize,
    slot: &Slot,
    task: u64,
    role: &str,
    args: J,
    local: &mut VecDeque<Msg>,
) {
    let id = slot.spec.id.clone();
    let incarnation = slot.incarnation;
    let Some(exec) = shared
        .machines
        .get(role)
        .cloned()
        .filter(|_| slot.agent.cfg.machines.iter().any(|m| m == role))
    else {
        return push_local(
            shared,
            local,
            (
                id,
                InputKind::Result {
                    task,
                    outcome: Outcome::Error(format!("no machine {role} is bound to this agent")),
                },
            ),
        );
    };
    let ephemeral = slot.persistence == Persistence::Ephemeral;
    let ctx = CallContext {
        client: Client {
            id: shared.instance_key(&id),
            name: id.clone(),
        },
        call: task,
        env: slot.agent.cfg.env.clone(),
        cancel: shared.token(&id, incarnation, task),
        blobs: if ephemeral { None } else { shared.store.blobs().cloned() },
        // A command's output as it is written, for live views.
        output: shared.cfg.observer.clone().map(|f| {
            let agent = id.clone();
            super::super::exec::Output(Arc::new(move |bytes: &[u8]| {
                (f.0)(&agent, task, Observed::Output(bytes))
            }))
        }),
    };
    // Listed (above), then checked, as a model call is.
    if shared.closing.load(Ordering::SeqCst) {
        shared.done(&id, incarnation, task);
        return;
    }
    let limit = shared.cfg.call_timeout;
    let blob_job = if ephemeral { None } else { shared.begin_blob_job() };
    struct BlobJobGuard(Arc<Shared>, Option<u64>);
    impl Drop for BlobJobGuard {
        fn drop(&mut self) {
            self.0.end_blob_job(self.1.take());
        }
    }
    let blob_guard = BlobJobGuard(shared.clone(), blob_job);
    shared.inflight.fetch_add(1, Ordering::SeqCst);
    let job_shared = shared.clone();
    shared.exec_pool.submit(Box::new(move || {
        let _blob_guard = blob_guard;
        let (agent, token) = (ctx.client.name.clone(), ctx.cancel.clone());
        // Executors get text, never references; a large result goes to disk here,
        // on the executor's thread, before it is queued for the agent (skipped for ephemeral).
        let blobs = job_shared.store.blobs().cloned();
        let outcome = match blobs.as_ref().map_or_else(|| Ok(args.clone()), |b| b.expand(&args)) {
            Ok(args) => super::super::exec::with_deadline(move || exec.call(&ctx, &args), limit, &token),
            Err(e) => Err(e),
        };
        // A call the host cancelled (the run closing) is not the app's
        // failure: no result is journaled, the call stays outstanding, and a
        // restore issues it again.
        if outcome.is_err() && token.cancelled_by_host() {
            job_shared.done(&agent, incarnation, task);
            job_shared.inflight.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let outcome = match (outcome, (!ephemeral).then_some(blobs).flatten()) {
            (Ok(mut v), Some(b)) => b.lower(&mut v).map(|_| v),
            (other, _) => other,
        }
        .map_or_else(Outcome::Error, Outcome::Ok);
        job_shared.done(&agent, incarnation, task);
        job_shared.answer(
            w,
            Msg::Input(
                id,
                InputKind::Completion {
                    incarnation,
                    input: Box::new(InputKind::Result { task, outcome }),
                },
                Instant::now(),
            ),
        );
    }));
}
