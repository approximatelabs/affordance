//! Model admission: how many calls each binding has in flight, queued fairly per lane, and
//! gated by shared per-`quota_group` provider cooldowns.
use super::*;

/// Admission to the model pool: at most `limit` calls in flight, split evenly across the model's
/// data-parallel ranks (one lane per rank, FIFO within a lane), the rest queued. With data-parallel
/// attention the ranks step in lockstep, so the busiest rank sets everyone's pace: balancing the
/// lanes is worth more than a global count. The pool stays as wide as `model_threads`; the limit
/// is what moves at runtime.
pub(super) struct ModelGate {
    lanes: Mutex<Vec<Lane>>,
    limit: AtomicUsize,
    next_lane: AtomicUsize,
}

#[derive(Default)]
pub(super) struct Lane {
    queue: VecDeque<QueuedModel>,
    inflight: usize,
}

pub(super) struct QueuedModel {
    pub(super) agent: String,
    pub(super) incarnation: u64,
    pub(super) task: u64,
    pub(super) priority: bool,
    pub(super) quota_group: Option<String>,
    pub(super) cancel: CancelToken,
    pub(super) on_abort: Option<Box<dyn FnOnce() + Send>>,
    pub(super) job: Box<dyn FnOnce(Option<QuotaLease>) + Send>,
}

impl ModelGate {
    pub(super) fn new(ranks: usize, limit: usize) -> ModelGate {
        ModelGate {
            lanes: Mutex::new((0..ranks.max(1)).map(|_| Lane::default()).collect()),
            limit: AtomicUsize::new(limit),
            next_lane: AtomicUsize::new(0),
        }
    }
    pub(super) fn set_limit(&self, n: usize) -> bool {
        // Serialize changes with admission. A decrease drains existing calls;
        // zero holds queued calls until the controller assigns capacity again.
        let _lanes = super::lock(&self.lanes);
        self.limit.swap(n, Ordering::SeqCst) != n
    }
    pub(super) fn take_next(
        &self,
        quota: &dyn QuotaCoordinator,
        now: Instant,
    ) -> Option<(usize, QueuedModel, Option<QuotaLease>)> {
        let mut lanes = super::lock(&self.lanes);
        let limit = self.limit.load(Ordering::SeqCst);
        if lanes.iter().map(|l| l.inflight).sum::<usize>() >= limit {
            return None;
        }
        let per_lane = limit.div_ceil(lanes.len());
        let start = self.next_lane.load(Ordering::SeqCst);
        // Preserve balanced per-rank shares and FIFO within each rank. Rotate
        // equal-load ties so a budget smaller than the rank count cannot leave
        // later ranks waiting behind a continually replenished early rank.
        let mut candidates: Vec<usize> = (0..lanes.len())
            .map(|offset| (start + offset) % lanes.len())
            .filter(|&i| lanes[i].inflight < per_lane && !lanes[i].queue.is_empty())
            .collect();
        candidates.sort_by_key(|&i| lanes[i].inflight);
        let mut cooling_groups: Vec<String> = Vec::new();
        for i in candidates {
            let group = lanes[i].queue.front().and_then(|q| q.quota_group.clone());
            let lease = match group {
                None => None,
                Some(ref g) => {
                    if cooling_groups.iter().any(|seen| seen == g) {
                        continue;
                    }
                    match quota.try_acquire(g, now) {
                        QuotaAdmission::Allow(lease) => Some(lease),
                        QuotaAdmission::Wait(_) => {
                            cooling_groups.push(g.clone());
                            continue;
                        }
                    }
                }
            };
            lanes[i].inflight += 1;
            let job = lanes[i].queue.pop_front().unwrap();
            self.next_lane.store((i + 1) % lanes.len(), Ordering::SeqCst);
            return Some((i, job, lease));
        }
        None
    }
    pub(super) fn release(&self, lane: usize) {
        super::lock(&self.lanes)[lane].inflight -= 1;
    }
    /// (in flight, queued) over all lanes.
    pub(super) fn counts(&self) -> (usize, usize) {
        let lanes = super::lock(&self.lanes);
        (
            lanes.iter().map(|l| l.inflight).sum(),
            lanes.iter().map(|l| l.queue.len()).sum(),
        )
    }
    pub(super) fn has_queued(&self) -> bool {
        super::lock(&self.lanes).iter().any(|l| !l.queue.is_empty())
    }
    pub(super) fn evict_one(&self, agent: &str, incarnation: u64, task: u64) -> Option<QueuedModel> {
        let mut lanes = super::lock(&self.lanes);
        for lane in lanes.iter_mut() {
            if let Some(pos) = lane
                .queue
                .iter()
                .position(|q| q.agent == agent && q.incarnation == incarnation && q.task == task)
            {
                return lane.queue.remove(pos);
            }
        }
        None
    }
    pub(super) fn evict_agent(&self, agent: &str) -> Vec<QueuedModel> {
        let mut lanes = super::lock(&self.lanes);
        let mut evicted = Vec::new();
        for lane in lanes.iter_mut() {
            let mut kept = VecDeque::with_capacity(lane.queue.len());
            for job in lane.queue.drain(..) {
                if job.agent == agent {
                    evicted.push(job);
                } else {
                    kept.push_back(job);
                }
            }
            lane.queue = kept;
        }
        evicted
    }
}

pub(super) fn submit_model(shared: &Arc<Shared>, lane: usize, queued: QueuedModel) {
    {
        let mut lanes = super::lock(&shared.model_gate.lanes);
        // Checked under the lanes' lock, which closing's `suspend_queued_models` also takes: a call
        // queued after the run began closing would sit in a queue nothing drains any more.
        if shared.closing.load(Ordering::SeqCst) {
            drop(lanes);
            shared.done(&queued.agent, queued.incarnation, queued.task);
            shared.inflight.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let n = lanes.len();
        if queued.priority {
            lanes[lane % n].queue.push_front(queued)
        } else {
            lanes[lane % n].queue.push_back(queued)
        }
    }
    pump_model(shared);
}

fn requeue_model(shared: &Arc<Shared>, lane: usize, queued: QueuedModel) {
    let mut lanes = super::lock(&shared.model_gate.lanes);
    if shared.closing.load(Ordering::SeqCst) {
        drop(lanes);
        shared.done(&queued.agent, queued.incarnation, queued.task);
        shared.inflight.fetch_sub(1, Ordering::SeqCst);
        return;
    }
    let n = lanes.len();
    lanes[lane % n].queue.push_front(queued);
}

/// Remove a still-queued call from the gate on `Command::Cancel` or `Command::Abort`.
/// On abort, invokes the call's `on_abort` closure outside the gate lock to post an empty
/// aborted reply without ever starting a pool job or network call.
pub(super) fn evict_queued_model(shared: &Shared, agent: &str, incarnation: u64, task: u64, abort: bool) -> bool {
    let Some(mut job) = shared.model_gate.evict_one(agent, incarnation, task) else {
        return false;
    };
    shared.done(&job.agent, job.incarnation, job.task);
    if abort {
        if let Some(on_abort) = job.on_abort.take() {
            on_abort();
        } else {
            shared.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    } else {
        shared.inflight.fetch_sub(1, Ordering::SeqCst);
    }
    true
}

/// Remove all still-queued calls for an unmounted instance without dispatching them.
pub(super) fn evict_queued_agent_models(shared: &Shared, agent: &str) {
    let evicted = shared.model_gate.evict_agent(agent);
    for job in evicted {
        shared.done(&job.agent, job.incarnation, job.task);
        shared.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Start queued model calls in every lane that has room under its share of the limit and whose
/// quota group is open (or eligible to probe).
pub(super) fn pump_model(shared: &Arc<Shared>) {
    loop {
        if shared.closing.load(Ordering::SeqCst) {
            return;
        }
        let Some((lane, mut job, mut lease)) = shared.model_gate.take_next(shared.quota.as_ref(), Instant::now())
        else {
            return;
        };
        // The slot is released however the job ends, a panic included.
        struct Lease(Arc<Shared>, usize);
        impl Drop for Lease {
            fn drop(&mut self) {
                self.0.model_gate.release(self.1);
                pump_model(&self.0);
            }
        }
        let done = Lease(shared.clone(), lane);
        let pool_shared = shared.clone();
        shared.model_pool.submit(Box::new(move || {
            let _done = done;
            // Re-check quota admission when the worker thread actually picks up the job: when
            // `model_inflight > model_threads`, another in-flight call may have recorded a 429
            // cooldown while this job waited in `model_pool`'s queue.
            if let Some(ref current) = lease
                && !current.is_probe
                && let Some(ref group) = job.quota_group
            {
                if job.cancel.is_cancelled() {
                    if job.cancel.cancelled_by_signal()
                        && let Some(on_abort) = job.on_abort.take()
                    {
                        pool_shared.done(&job.agent, job.incarnation, job.task);
                        on_abort();
                        return;
                    }
                    pool_shared.done(&job.agent, job.incarnation, job.task);
                    pool_shared.inflight.fetch_sub(1, Ordering::SeqCst);
                    return;
                }
                match pool_shared.quota.try_acquire(group, Instant::now()) {
                    QuotaAdmission::Allow(fresh) => {
                        lease = Some(fresh);
                    }
                    QuotaAdmission::Wait(_) => {
                        requeue_model(&pool_shared, lane, job);
                        return;
                    }
                }
            }
            (job.job)(lease);
        }));
    }
}

pub(super) fn suspend_queued_models(shared: &Shared) {
    let queued: Vec<_> = super::lock(&shared.model_gate.lanes)
        .iter_mut()
        .flat_map(|lane| lane.queue.drain(..))
        .collect();
    for job in queued {
        // The journal still contains the outstanding Generate. Resuming submits it
        // again without inventing an error or starting a new decode while the run closes.
        shared.done(&job.agent, job.incarnation, job.task);
        shared.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod model_gate_tests {
    use super::*;

    pub(super) fn enqueue(gate: &ModelGate, rank: usize, task: u64) {
        gate.lanes.lock().unwrap()[rank].queue.push_back(QueuedModel {
            agent: format!("rank-{rank}"),
            incarnation: 0,
            task,
            priority: false,
            quota_group: None,
            cancel: CancelToken::new(),
            on_abort: None,
            job: Box::new(|_| {}),
        });
    }

    pub(super) fn populated(limit: usize) -> ModelGate {
        let gate = ModelGate::new(8, limit);
        for rank in 0..8 {
            for task in 0..300 {
                enqueue(&gate, rank, task);
            }
        }
        gate
    }

    #[test]
    pub(super) fn model_gate_exact_global_limits_and_balanced_ranks() {
        let quota = LocalQuotaCoordinator::new();
        let now = Instant::now();
        for limit in [1, 7, 9, 256, 896, 2048] {
            let gate = populated(limit);
            let mut by_rank = [0; 8];
            for _ in 0..limit {
                let (rank, _, _) = gate.take_next(&quota, now).expect("remaining global capacity");
                by_rank[rank] += 1;
                assert!(gate.counts().0 <= limit);
            }
            assert!(gate.take_next(&quota, now).is_none(), "cap {limit}");
            assert_eq!(gate.counts().0, limit);
            assert!(by_rank.iter().max().unwrap() - by_rank.iter().min().unwrap() <= 1);
            for (rank, &count) in by_rank.iter().enumerate() {
                for _ in 0..count {
                    gate.release(rank);
                }
            }
            assert_eq!(gate.counts().0, 0);
        }
    }

    #[test]
    pub(super) fn model_gate_waiting_ranks_make_progress_despite_continual_refill() {
        let quota = LocalQuotaCoordinator::new();
        let now = Instant::now();
        let gate = ModelGate::new(8, 1);
        for rank in 0..8 {
            enqueue(&gate, rank, 0);
        }
        let mut ranks = Vec::new();
        for _ in 0..24 {
            let (rank, job, _) = gate.take_next(&quota, now).unwrap();
            ranks.push(rank);
            enqueue(&gate, rank, job.task + 1);
            gate.release(rank);
        }
        assert_eq!(ranks, (0..24).map(|i| i % 8).collect::<Vec<_>>());
    }

    #[test]
    pub(super) fn model_gate_concurrent_pumps_cannot_exceed_allocation() {
        let quota = Arc::new(LocalQuotaCoordinator::new());
        let gate = Arc::new(populated(9));
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let handles: Vec<_> = (0..16)
            .map(|_| {
                let gate = gate.clone();
                let quota = quota.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    let mut admitted = 0;
                    while gate.take_next(quota.as_ref(), Instant::now()).is_some() {
                        admitted += 1;
                    }
                    admitted
                })
            })
            .collect();
        let admitted: usize = handles.into_iter().map(|handle| handle.join().unwrap()).sum();
        assert_eq!(admitted, 9);
        assert_eq!(gate.counts().0, 9);
    }

    #[test]
    pub(super) fn model_gate_uneven_demand_retains_rank_share_and_fifo() {
        let quota = LocalQuotaCoordinator::new();
        let now = Instant::now();
        let gate = ModelGate::new(8, 9);
        for task in 0..6 {
            enqueue(&gate, 0, task);
        }
        for rank in 1..4 {
            enqueue(&gate, rank, 100 + rank as u64);
        }
        let mut rank_zero = Vec::new();
        while let Some((rank, job, _)) = gate.take_next(&quota, now) {
            if rank == 0 {
                rank_zero.push(job.task);
            }
        }
        assert_eq!(rank_zero, [0, 1]);
        assert_eq!(gate.counts(), (5, 4));
        gate.release(0);
        let (rank, job, _) = gate.take_next(&quota, now).unwrap();
        assert_eq!((rank, job.task), (0, 2));
        assert_eq!(gate.counts(), (5, 3));
    }

    #[test]
    pub(super) fn model_gate_decrease_drains_without_cancelling_and_zero_holds() {
        let quota = LocalQuotaCoordinator::new();
        let now = Instant::now();
        let gate = populated(9);
        let active: Vec<_> = (0..9).map(|_| gate.take_next(&quota, now).unwrap().0).collect();
        assert!(gate.set_limit(1));
        assert_eq!(gate.counts().0, 9);
        for &rank in &active[..8] {
            assert!(gate.take_next(&quota, now).is_none());
            gate.release(rank);
        }
        assert!(gate.take_next(&quota, now).is_none());
        gate.release(active[8]);
        assert!(gate.take_next(&quota, now).is_some());
        assert!(gate.set_limit(0));
        assert!(gate.take_next(&quota, now).is_none());
        let rank = gate
            .lanes
            .lock()
            .unwrap()
            .iter()
            .position(|lane| lane.inflight == 1)
            .unwrap();
        gate.release(rank);
        assert_eq!(gate.counts().0, 0);
        assert!(gate.take_next(&quota, now).is_none());
        assert!(gate.set_limit(7));
        for _ in 0..7 {
            assert!(gate.take_next(&quota, now).is_some());
        }
        assert!(gate.take_next(&quota, now).is_none());
    }

    #[test]
    pub(super) fn model_gate_pump_releases_cancelled_returned_and_panicked_jobs_and_wakes_next() {
        let shared = Arc::new(Shared {
            cfg: RuntimeConfig::new("unused"),
            models: BTreeMap::new(),
            quota_groups: BTreeMap::new(),
            quota: Arc::new(LocalQuotaCoordinator::new()),
            machines: BTreeMap::new(),
            store: Store::new(None),
            route: Default::default(),
            workers: Vec::new(),
            inflight: AtomicI64::new(0),
            status: Mutex::new(HashMap::new()),
            gauges: Vec::new(),
            tsx_profile: Default::default(),
            registered: Default::default(),
            generations: Default::default(),
            store_generations: Default::default(),
            active_jobs: Default::default(),
            next_job_id: AtomicU64::new(1),
            gc: BlobGc::default(),
            cancels: Mutex::new(HashMap::new()),
            model_pool: Pool::new(1, "gate-test"),
            exec_pool: Pool::new(1, "gate-test-exec"),
            model_gate: ModelGate::new(8, 0),
            closing: AtomicBool::new(false),
            started: Instant::now(),
            clock: Clock::new(0),
            diagnostics: Default::default(),
            damaged: Default::default(),
            lost: Default::default(),
            retired: Default::default(),
            booting: Default::default(),
            released: Default::default(),
            boot_failed: Default::default(),
            durable: Default::default(),
            restoring: Permits::new(1),
        });
        let (tx, rx) = channel();
        let token = CancelToken::new();
        let queued_token = token.clone();
        let first_tx = tx.clone();
        // A job that panics releases its slot, and the pool's one thread runs the next.
        submit_model(
            &shared,
            0,
            QueuedModel {
                agent: "panics".into(),
                incarnation: 0,
                task: 2,
                priority: false,
                quota_group: None,
                cancel: CancelToken::new(),
                on_abort: None,
                job: Box::new(|_| panic!("a model job panicked")),
            },
        );
        submit_model(
            &shared,
            0,
            QueuedModel {
                agent: "cancelled".into(),
                incarnation: 0,
                task: 0,
                priority: false,
                quota_group: None,
                cancel: token.clone(),
                on_abort: None,
                job: Box::new(move |_| {
                    first_tx.send((0, queued_token.check().is_err())).unwrap();
                }),
            },
        );
        submit_model(
            &shared,
            0,
            QueuedModel {
                agent: "next-in-lane".into(),
                incarnation: 0,
                task: 1,
                priority: false,
                quota_group: None,
                cancel: CancelToken::new(),
                on_abort: None,
                job: Box::new(move |_| {
                    tx.send((1, false)).unwrap();
                }),
            },
        );
        token.cancel("queued cancellation");
        assert_eq!(shared.model_gate.counts(), (0, 3));
        shared.model_gate.set_limit(1);
        pump_model(&shared);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), (0, true));
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), (1, false));
        let deadline = Instant::now() + Duration::from_secs(2);
        while shared.model_gate.counts() != (0, 0) {
            assert!(Instant::now() < deadline, "slots should release after returns");
            std::thread::yield_now();
        }
    }
}
