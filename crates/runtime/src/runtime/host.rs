//! The multi-agent runtime (the browser): many agents (tabs) in one process.
//!
//! - One `Encoder` for the process; each render worker thread loads its own `View` from it and
//!   owns a fixed set of agents (`View` is single-threaded; an agent never changes thread).
//! - Model calls and executor calls run on thread pools and come back to the agent's worker as
//!   inputs. An agent waiting on a slow command or a `wait` costs no model calls.
//! - Built-in primitives: `send` (the runtime sets the sender), `store.*` (blob storage), plus the
//!   agent-internal ones (`wait`, `measure`, `history.push`, `harness.now/random/stop`).
//!   Everything else is a registered executor (`exec`, `summarize`, ...), allowed per agent by
//!   its capabilities.
//! - The environ is app-scoped: deployment layer, then per-agent. Values of `secrets` keys are
//!   redacted in traces; apps may read them (like a page reading its cookies).
//! - With `dir`, each agent has `instance.json`, `journal.jsonl` (its inputs: the agent can be
//!   rebuilt from it), `trace.jsonl` (renders, model calls, effects, timings) and `store.jsonl`.
use super::blobs::{Blobs, GcStats};
use super::cancel::CancelToken;
use super::exec::{CallContext, Client, Executor};
use super::instance::{Command, Input, Instance, InstanceConfig, Metrics, Persistence};
use super::model::{GenRequest, Model};
use super::store::Store;
use crate::View;
use crate::effects::Outcome;
use crate::emit::Encoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
mod alloc;
mod batching;
mod compaction;
mod config;
mod delivery;
mod dispatch;
pub(crate) mod durable;
mod gc;
mod model_gate;
mod pipe;
mod quota;
mod start;
mod status;
mod worker;
use alloc::*;
pub use alloc::{pad_heaps, tune_allocator};
use compaction::TraceWriter;
pub use config::{CompactConfig, InstanceSpec, Observed, Observer, RuntimeConfig};
use dispatch::*;
use durable::{Durable, Journal, Ready};
use gc::{BlobGc, BlobRootGather};
use model_gate::*;
use pipe::Pipe;
pub use quota::{LocalQuotaCoordinator, QuotaAdmission, QuotaCoordinator, QuotaLease, QuotaOutcome, QuotaStatus};
use start::*;
use status::*;
use worker::*;

/// How an instance started or restored its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayMode {
    /// Started fresh with no prior journal.
    #[default]
    Fresh,
    /// Replayed from `t=0` over the full journal.
    FullT0,
    /// Restored from a gen-0 advisory checkpoint cache in `full` mode (with optional journal tail).
    CheckpointCache,
    /// Restored from an authoritative compacted checkpoint and its generation journal tail.
    CheckpointTail,
    /// Started in `ephemeral` mode (no journal or disk state).
    EphemeralNone,
    /// Failed to start or restore.
    Failed,
}

impl ReplayMode {
    /// Stable snake_case string name used in traces, status, and reports.
    pub fn as_str(self) -> &'static str {
        match self {
            ReplayMode::Fresh => "fresh",
            ReplayMode::FullT0 => "full_t0",
            ReplayMode::CheckpointCache => "checkpoint_cache",
            ReplayMode::CheckpointTail => "checkpoint_tail",
            ReplayMode::EphemeralNone => "ephemeral_none",
            ReplayMode::Failed => "failed",
        }
    }
}

/// The harness contract version a journal is written against (`spec/HARNESS.md`).
pub const CONTRACT_VERSION: u32 = 10;
static NEXT_INCARNATION: AtomicU64 = AtomicU64::new(1);

fn fresh_incarnation() -> u64 {
    (now_ms().max(0) as u64).saturating_mul(1_000_000) + NEXT_INCARNATION.fetch_add(1, Ordering::Relaxed)
}

/// One agent at the end of a run.
#[derive(Debug, Clone, Serialize)]
pub struct InstanceReport {
    /// The agent's id.
    pub id: String,
    /// The render worker it ran on.
    pub worker: usize,
    /// The first turn whose journaled prompt this app no longer renders (restore under changed code).
    pub diverged_at: Option<u64>,
    /// Its counters (turns, tokens, appends, errors), as replay recomputes them.
    pub metrics: Metrics,
    /// Render work done in this process, including replay.
    pub render_stats: super::instance::RenderStats,
    /// The value it stopped with (`harness.stop`), if it stopped.
    pub stopped: Option<J>,
    /// Its final state.
    pub state: J,
    /// Inputs in its journal.
    pub journal_len: usize,
    /// Persistence mode (`full`, `compact`, or `ephemeral`).
    pub persistence: Persistence,
    /// Inputs folded into the active compacted checkpoint (0 unless compacted).
    pub compacted_before_input: usize,
    /// How this instance started or restored (`fresh`, `full_t0`, `checkpoint_tail`, `ephemeral_none`).
    pub replay_mode: String,
    /// Why it failed, if it did.
    pub error: Option<String>,
}

/// The end of a run.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// Every instance, in the order they were added.
    pub instances: Vec<InstanceReport>,
    /// Wall-clock seconds the run took.
    pub wall_s: f64,
    /// Every agent stopped.
    pub complete: bool,
    /// How the run ended.
    pub ended: Ended,
    /// Model calls whose prompt the server counted differently from the tokens laid out (should
    /// be zero; `model::Diagnostics::token_mismatches`).
    pub token_mismatches: u64,
    /// Model captures that could not be written.
    pub capture_errors: u64,
}

/// How a run ended. Every way but `Stopped` leaves outstanding work in the journals, which a
/// restore continues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// Every agent stopped.
    Stopped,
    /// A batch run (not kept running) had nothing left to do.
    Idle,
    /// The embedder closed it (`Control::close`).
    Closed,
    /// It ran for `max_wall`.
    MaxWall,
    /// A render worker died outside its instances' own code; its instances are reported failed.
    WorkerLost,
}

enum Msg {
    /// An input for an instance, and when it was queued (how long it waited is reported, never
    /// journaled).
    Input(String, InputKind, Instant),
    /// Copy these instances (on this worker) for an `inspect` call.
    Inspect(Arc<Gather>, Vec<String>),
    /// A journal commit: these instances' held effects may be released.
    Durable(Vec<String>),
    /// Collect live blob hashes held by this worker's instances and queues for online GC.
    CollectBlobRoots(Arc<BlobRootGather>),
    Shutdown,
}

/// An `inspect` call being answered: each worker adds its instances' copies, and the last one
/// answers the caller.
struct Gather {
    caller: String,
    incarnation: u64,
    worker: usize,
    task: u64,
    select: Vec<super::inspect::Sel>,
    since: J,
    text: bool,
    /// `"*"`: an instance that is not inspectable is left out (named, it is an error entry).
    star: bool,
    pending: AtomicUsize,
    parts: Mutex<BTreeMap<String, (J, Option<J>)>>,
}

/// Copy the instances `ids` of this worker into `g`; the last worker to add its copies answers.
fn inspect_here(shared: &Shared, slots: &BTreeMap<String, Slot>, g: &Gather, ids: &[String]) {
    // Only the instances asked for, copied out: not the whole map, on every worker, per request.
    let status: HashMap<String, Status> = {
        let all = lock(&shared.status);
        ids.iter()
            .filter_map(|id| all.get(id).map(|s| (id.clone(), *s)))
            .collect()
    };
    let mut parts = vec![];
    for id in ids {
        let entry = match slots.get(id) {
            None => (json!({"error": format!("no instance {id}")}), None),
            Some(slot) if !slot.spec.inspectable => {
                if g.star {
                    continue;
                } else {
                    (json!({"error": format!("{id} is not inspectable")}), None)
                }
            }
            Some(slot) => {
                let supplied = &g.since[id.as_str()];
                let previous = if supplied["incarnation"].as_u64() == Some(slot.incarnation) {
                    supplied
                } else {
                    &J::Null
                };
                let (mut part, mut cursor) = super::inspect::part(&slot.agent, &g.select, previous, g.text);
                cursor["incarnation"] = json!(slot.incarnation);
                part["status"] = serde_json::to_value(status.get(id).copied().unwrap_or_default()).unwrap_or_default();
                (part, Some(cursor))
            }
        };
        parts.push((id.clone(), entry));
    }
    lock(&g.parts).extend(parts);
    if g.pending.fetch_sub(1, Ordering::SeqCst) == 1 {
        answer_inspect(shared, g)
    }
}

fn answer_inspect(shared: &Shared, g: &Gather) {
    let parts = std::mem::take(&mut *lock(&g.parts));
    let since: serde_json::Map<String, J> = parts
        .iter()
        .filter_map(|(id, (_, c))| c.clone().map(|c| (id.clone(), c)))
        .collect();
    let value = if g.text {
        let mut text = String::new();
        for (id, (part, _)) in parts {
            let mut line = json!({"id": id});
            line.as_object_mut()
                .unwrap()
                .extend(part.as_object().cloned().unwrap_or_default());
            text.push_str(&line.to_string());
            text.push('\n');
        }
        json!({"since": since, "text": text})
    } else {
        json!({"since": since, "instances": parts.into_iter().map(|(id, (p, _))| (id, p)).collect::<serde_json::Map<_, _>>()})
    };
    shared.post(
        g.worker,
        Msg::Input(
            g.caller.clone(),
            InputKind::Completion {
                incarnation: g.incarnation,
                input: Box::new(InputKind::Result {
                    task: g.task,
                    outcome: Outcome::Ok(value),
                }),
            },
            Instant::now(),
        ),
    );
}

/// An input before the worker stamps it with the agent's clock.
enum InputKind {
    Completion {
        incarnation: u64,
        input: Box<InputKind>,
    },
    Reply {
        task: u64,
        ids: Vec<u32>,
        cut_off: bool,
        stats: J,
        prompt: String,
        aborted: bool,
        in_think: Option<bool>,
        publisher: Option<Box<J>>,
    },
    ModelError {
        task: u64,
        error: String,
        kind: super::model::FailureKind,
        retry_after_ms: Option<u64>,
    },
    Result {
        task: u64,
        outcome: Outcome,
    },
    /// An event; `ack`: a `send` or a post waiting until this is journaled; `id`: its delivery id.
    Event {
        name: String,
        payload: J,
        ack: Option<Box<delivery::Ack>>,
        id: Option<String>,
        urgent: bool,
        coalesce: Option<String>,
    },
    /// Start a child instance. Only recovery of its parent may restore the current incarnation.
    Mount {
        app: String,
        entry: String,
        props: J,
        model: Option<String>,
        machines: Vec<String>,
        restore: bool,
        /// True for children reconstructed during boot so ephemeral children also mount before
        /// parked parent commands are released.
        boot: bool,
        /// Which mount of its key this is (`Command::Mount::mount`).
        mount: u64,
        /// Requested persistence mode (monotonically bounded by the parent's persistence).
        persistence: Persistence,
    },
    /// Stop an instance and its descendants (their journals stay).
    Unmount,
    Props {
        props: J,
    },
    Tick,
}

/// A fixed pool of threads running boxed jobs.
struct Pool {
    tx: Mutex<Sender<Box<dyn FnOnce() + Send>>>,
    /// Jobs running now.
    running: Arc<AtomicUsize>,
}

impl Pool {
    fn new(n: usize, name: &str) -> Pool {
        let (tx, rx) = channel::<Box<dyn FnOnce() + Send>>();
        let rx = Arc::new(Mutex::new(rx));
        let running = Arc::new(AtomicUsize::new(0));
        for i in 0..n.max(1) {
            let (rx, running) = (rx.clone(), running.clone());
            std::thread::Builder::new()
                .name(format!("{name}-{i}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let r = lock(&rx);
                            r.recv()
                        };
                        // A job that panics loses its own work only: the thread serves the next one.
                        match job {
                            Ok(job) => {
                                running.fetch_add(1, Ordering::SeqCst);
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                                running.fetch_sub(1, Ordering::SeqCst);
                            }
                            Err(_) => return,
                        }
                    }
                })
                .expect("spawn pool thread");
        }
        Pool {
            tx: Mutex::new(tx),
            running,
        }
    }
    /// Wait until no job is running, at most `limit`.
    fn settle(&self, limit: Duration) {
        let until = Instant::now() + limit;
        while self.running.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn submit(&self, job: Box<dyn FnOnce() + Send>) {
        let _ = lock(&self.tx).send(job);
    }
}

#[derive(Default, Clone, Copy, Serialize)]
struct Status {
    stopped: bool,
    outstanding: usize,
    turns: u64,
    generated_tokens: u64,
    handler_errors: u64,
    last_activity_ms: i64,
    failed: bool,
    phase: &'static str,
    retrying: Option<(u32, &'static str)>,
    persistence: Persistence,
    compacted_before_input: usize,
    compaction_blocked: Option<&'static str>,
    replay_mode: ReplayMode,
}

/// What a worker is doing, read by the run's status while it runs: a turn that stalls shows here
/// while it lasts (its `long_input` record is written only when it ends). Never journaled.
#[derive(Default)]
struct Gauge {
    /// When the current turn began (Unix milliseconds), or 0 while the worker waits for input.
    busy_since_ms: AtomicI64,
    /// The instance the current turn is for.
    current: Mutex<String>,
    /// Inputs sent to this worker and not yet started.
    queued: AtomicI64,
    /// How long the latest turn's first input waited to start, in milliseconds.
    last_wait_ms: AtomicU64,
    /// Turns longer than `long_input_ms`, counted from when their first input was queued.
    long_turns: AtomicU64,
}

/// A model binding: the tokenizer its prompts are rendered with and the server that runs them.
type ModelBinding = (Arc<Encoder>, Arc<dyn Model>);

struct Shared {
    cfg: RuntimeConfig,
    /// Workers still starting their agents (the last one reports how long the boot took).
    booting: std::sync::atomic::AtomicUsize,
    /// Every worker has rebuilt its agents and the clock runs: the work they started with may go.
    released: AtomicBool,
    /// A worker failed to boot (it panicked, or could not be started): the work the others hold
    /// from the boot is dropped (it stays outstanding in the journals), and the run ends.
    boot_failed: AtomicBool,
    /// Model bindings by name; "default" is the one the runtime was created with.
    models: BTreeMap<String, ModelBinding>,
    /// Resolved `quota_group` per model binding name (explicit `Runtime::set_quota_group` or `Model::quota_group`).
    quota_groups: BTreeMap<String, String>,
    /// Shared provider cooldown coordinator for grouped bindings.
    quota: Arc<dyn QuotaCoordinator>,
    machines: BTreeMap<String, Arc<dyn Executor>>,
    store: Store,
    /// The worker each instance lives on (children live with their parent).
    route: std::sync::RwLock<HashMap<String, usize>>,
    workers: Vec<Sender<Msg>>,
    /// Jobs submitted plus messages not yet processed.
    inflight: AtomicI64,
    status: Mutex<HashMap<String, Status>>,
    /// What each worker is doing now, for the run's status (`Gauge`).
    gauges: Vec<Gauge>,
    /// With `AFFORDANCE_TSX_PROFILE` set, each worker's TSX profile, merged as workers finish.
    tsx_profile: Mutex<HashMap<String, crate::profile::FunctionProfile>>,
    /// Instances whose start the recovered commit log names (`Cut::registered`): restored.
    registered: HashSet<String>,
    /// Active journal generation per restored instance from `Cut::journals`.
    generations: HashMap<String, u64>,
    /// Active store generation per restored instance from `Cut::stores`.
    store_generations: HashMap<String, u64>,
    /// Active pool jobs and the blob epoch recorded before each job started, pinning any blobs
    /// they may create until their completion message is posted to a worker.
    active_jobs: Mutex<BTreeMap<u64, u64>>,
    next_job_id: AtomicU64,
    /// Coordinates online blob GC passes and owns background sweep threads.
    gc: BlobGc,
    /// Live work, by (agent, incarnation, task): one record a call (`Live`), listed when the call
    /// is issued and removed when it is answered (`done`). "Nothing is live" is this map empty.
    cancels: Mutex<HashMap<(String, u64, u64), Live>>,
    model_pool: Pool,
    exec_pool: Pool,
    model_gate: ModelGate,
    /// The run is closing: no new model or machine call starts, and queued deliveries are left
    /// for a restore (`batching::unless_reissued`).
    closing: AtomicBool,
    /// When the runtime started (the boot's own time is reported from it).
    started: Instant,
    /// The journals' clock: logical time, which passes only while the run is running.
    clock: Clock,
    /// What this run notes about its model calls, and where it captures them.
    diagnostics: super::model::Diagnostics,
    /// Instances whose committed files recovery found short (`durable::Cut::damaged`).
    damaged: BTreeMap<String, String>,
    /// Roots recovery found committed without a readable `instance.json` (`Cut::lost`).
    lost: BTreeSet<String>,
    /// Instances no worker holds: unmounted ones as they were when they left, and lost ones
    /// (`lost`). The run's report includes them.
    retired: Mutex<BTreeMap<String, InstanceReport>>,
    /// Group commit of the journals.
    durable: Arc<Durable>,
    /// Restores in progress, at most `restore_concurrency`.
    restoring: Permits,
}

/// A counting semaphore.
#[derive(Default)]
struct Permits {
    free: Mutex<usize>,
    wake: std::sync::Condvar,
}
struct Permit<'a>(&'a Permits);
impl Permits {
    fn new(n: usize) -> Permits {
        Permits {
            free: Mutex::new(n.max(1)),
            wake: Default::default(),
        }
    }
    fn take(&self) -> Permit<'_> {
        let mut free = lock(&self.free);
        while *free == 0 {
            free = wait(&self.wake, free);
        }
        *free -= 1;
        Permit(self)
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *lock(&self.0.free) += 1;
        self.0.wake.notify_one();
    }
}

/// The journals' clock. It stands still while the agents restore (it starts when the last worker
/// has booted) and from the moment the run begins closing: work finishing then sees that moment
/// and no later, so a timer neither fires nor loses time while the run boots or drains, and a
/// restore continues every timer with what it had left.
struct Clock(Mutex<ClockState>);
struct ClockState {
    at: i64,
    since: Option<Instant>,
    stopped: bool,
}
impl Clock {
    fn new(at: i64) -> Clock {
        Clock(Mutex::new(ClockState {
            at,
            since: None,
            stopped: false,
        }))
    }
    fn now(&self) -> i64 {
        let c = lock(&self.0);
        c.at + c.since.map_or(0, |t| t.elapsed().as_millis() as i64)
    }
    /// Let time pass (once the agents are running), unless the run is already closing.
    fn start(&self) {
        let mut c = lock(&self.0);
        if !c.stopped && c.since.is_none() {
            c.since = Some(Instant::now());
        }
    }
    /// Stop it for good at this moment.
    fn stop(&self) {
        let mut c = lock(&self.0);
        if let Some(t) = c.since.take() {
            c.at += t.elapsed().as_millis() as i64;
        }
        c.stopped = true;
    }
}

impl Shared {
    /// `j` with blob references replaced by their text (reports and snapshots leave the runtime).
    fn expand(&self, j: &J) -> J {
        self.store.blobs().map_or_else(
            || j.clone(),
            |b| b.expand(j).unwrap_or_else(|e| json!({"blob_error": e})),
        )
    }
    /// A state for `snapshot.json`: references to blobs over 64 KiB stay references (the text is
    /// in `blobs/`), so writing a snapshot never copies an agent's large outputs.
    fn expand_snapshot(&self, j: &J) -> J {
        self.store.blobs().map_or_else(
            || j.clone(),
            |b| b.expand_up_to(j, 64 << 10).unwrap_or_else(|e| json!({"blob_error": e})),
        )
    }
    fn clock_ms(&self) -> i64 {
        self.clock.now()
    }
    /// An existing instance's own directory (`layout.rs`), with a run directory.
    fn instance_dir(&self, id: &str) -> Option<PathBuf> {
        self.store.layout()?.dir(id)
    }
    /// An instance's id in the run (its directory's name), for a machine's per-instance place;
    /// empty without a run directory (`CallContext.instance`).
    fn instance_key(&self, id: &str) -> String {
        self.instance_dir(id)
            .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default()
    }
    /// Begin closing: the clock stops at this moment, no new call starts, and calls still queued
    /// for a model are left outstanding for a restore.
    fn begin_closing(&self) {
        self.clock.stop();
        self.closing.store(true, Ordering::SeqCst);
        suspend_queued_models(self);
    }
    /// List a machine call as live; cancelling its token stops it.
    fn token(&self, agent: &str, incarnation: u64, task: u64) -> CancelToken {
        let token = CancelToken::new();
        lock(&self.cancels).insert(
            (agent.to_string(), incarnation, task),
            Live {
                token: token.clone(),
                abort: None,
            },
        );
        token
    }
    /// List a model call as live: its token, and the flag the app's abort signal sets.
    fn model_token(&self, agent: &str, incarnation: u64, task: u64) -> (CancelToken, Arc<AtomicBool>) {
        let (token, abort) = (CancelToken::new(), Arc::new(AtomicBool::new(false)));
        lock(&self.cancels).insert(
            (agent.to_string(), incarnation, task),
            Live {
                token: token.clone(),
                abort: Some(abort.clone()),
            },
        );
        (token, abort)
    }
    /// The model gate's lane for `rank` of `binding`: bindings take consecutive ranges of lanes,
    /// in name order, each as wide as its ranks.
    fn lane_of(&self, binding: &str, rank: usize) -> usize {
        let mut base = 0;
        for (name, (_, model)) in &self.models {
            let ranks = model.ranks().max(1);
            if name == binding {
                return base + rank.min(ranks - 1);
            }
            base += ranks;
        }
        0
    }
    fn done(&self, agent: &str, incarnation: u64, task: u64) {
        lock(&self.cancels).remove(&(agent.to_string(), incarnation, task));
    }
    /// Record an active pool job's blob epoch before submitting work so online GC will not sweep
    /// blobs written by the job before its completion message reaches the target worker.
    fn begin_blob_job(&self) -> Option<u64> {
        let blobs = self.store.blobs()?;
        let id = self.next_job_id.fetch_add(1, Ordering::Relaxed);
        let epoch = blobs.current_epoch();
        lock(&self.active_jobs).insert(id, epoch);
        Some(id)
    }
    fn end_blob_job(&self, id: Option<u64>) {
        if let Some(id) = id {
            lock(&self.active_jobs).remove(&id);
        }
    }
    fn post(&self, worker: usize, msg: Msg) {
        self.inflight.fetch_add(1, Ordering::SeqCst);
        self.answer(worker, msg);
    }
    /// Send a job's reply: the job's unit in flight becomes the message's, or is released if the
    /// worker is gone (nothing would consume it).
    fn answer(&self, worker: usize, msg: Msg) {
        let input = matches!(msg, Msg::Input(..));
        if self.workers[worker].send(msg).is_err() {
            self.inflight.fetch_sub(1, Ordering::SeqCst);
        } else if input {
            self.gauges[worker].queued.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn post_to(&self, agent: &str, kind: InputKind) -> bool {
        let w = read_lock(&self.route).get(agent).copied();
        match w {
            Some(w) => {
                self.post(w, Msg::Input(agent.into(), kind, Instant::now()));
                true
            }
            None => false,
        }
    }
}

/// The multi-agent runtime: agents on render workers, model and machine calls on pools, a
/// journal per agent. Configure it, add agents, then `run`.
pub struct Runtime {
    cfg: RuntimeConfig,
    models: BTreeMap<String, ModelBinding>,
    quota_groups: BTreeMap<String, String>,
    machines: BTreeMap<String, Arc<dyn Executor>>,
    specs: Vec<InstanceSpec>,
    /// The agents `restore` found journals for, with each journal's last clock (journals are
    /// streamed from disk when the agents start, never held here).
    journals: HashMap<String, Option<i64>>,
    /// Where the logical clock stood at least, by what restore found committed: each agent's start
    /// (children too) and its journal's last clock. Time while the run was stopped is not counted.
    clock_floor: Option<i64>,
    /// The journals' committed cut, recovered by `restore` (`run` recovers it otherwise).
    cut: Option<durable::Cut>,
    /// The lock on the run directory, taken by `restore` (`run` takes it otherwise).
    owner: Option<durable::Owner>,
    /// The embedder's handle and the operations it sends (`control`); `run` drains the receiver.
    control: Option<(Control, Receiver<Op>)>,
}

/// An embedder's handle on a run, as a browser's embedder holds a page: post events into it,
/// read its status, set its model limit, close it. Take it with `Runtime::control` before `run`;
/// it is cheap to clone and usable from any thread, before the run starts and while it runs.
#[derive(Clone)]
pub struct Control {
    ops: Sender<Op>,
    status: Arc<Mutex<J>>,
}

/// Delivery options for [`Control::post_with`].
#[derive(Debug, Clone, Default)]
pub struct PostOptions {
    /// Deduplication key: a repeated post with the same key is taken once.
    pub key: Option<String>,
    /// Jump ahead of non-urgent queued inputs on the target worker.
    pub urgent: bool,
    /// Replace any older undelivered event queued for the same target with this key.
    pub coalesce: Option<String>,
}

enum Op {
    Post {
        target: String,
        event: String,
        payload: J,
        key: Option<String>,
        urgent: bool,
        coalesce: Option<String>,
        reply: Sender<Result<(), String>>,
    },
    Close(Duration),
    ModelLimit(usize),
    GcBlobs(Sender<Result<GcStats, String>>),
}

/// A post's answer: `wait` returns once the event's journal line is committed (`Ok`), or with why
/// it was not delivered. Dropping it does not withdraw the post.
pub struct Delivery(Receiver<Result<(), String>>);

impl Delivery {
    /// Wait for the answer.
    pub fn wait(self) -> Result<(), String> {
        self.0
            .recv()
            .unwrap_or_else(|_| Err("the run ended before the post was delivered".into()))
    }
}

impl Control {
    /// Deliver `payload` to instance `target` as the event `event` (`useEvent(event)`), as
    /// `postMessage` does. With a `key`, a post the instance has already taken (posted again after
    /// a lost answer, or after a restore) is journaled but not taken a second time.
    pub fn post(&self, target: &str, event: &str, payload: J, key: Option<&str>) -> Delivery {
        self.post_with(
            target,
            event,
            payload,
            PostOptions {
                key: key.map(str::to_owned),
                ..PostOptions::default()
            },
        )
    }

    /// Deliver `payload` to instance `target` as the event `event` with priority and coalescing
    /// options (`PostOptions`).
    pub fn post_with(&self, target: &str, event: &str, payload: J, options: PostOptions) -> Delivery {
        let (reply, answer) = channel();
        let op = Op::Post {
            target: target.into(),
            event: event.into(),
            payload,
            key: options.key,
            urgent: options.urgent,
            coalesce: options.coalesce,
            reply: reply.clone(),
        };
        if self.ops.send(op).is_err() {
            let _ = reply.send(Err("the run has ended".into()));
        }
        Delivery(answer)
    }

    /// Close the run: the clock stops and no new call starts; calls still running get `timeout`
    /// to finish, then are cancelled (nothing is lost: they stay outstanding in the journals, and a
    /// restore issues them again). `run` returns once everything is committed. A second close may
    /// shorten the time left; it never lengthens it.
    pub fn close(&self, timeout: Duration) {
        let _ = self.ops.send(Op::Close(timeout));
    }

    /// How many model calls may run at once (0 holds every model call while the rest of the run
    /// goes on).
    pub fn set_model_limit(&self, limit: usize) {
        let _ = self.ops.send(Op::ModelLimit(limit));
    }

    /// Run an online mark-and-sweep garbage collection pass over the run's blob store and return
    /// how many blobs were kept, removed, and freed.
    pub fn gc_blobs(&self) -> Result<GcStats, String> {
        let (tx, rx) = channel();
        if self.ops.send(Op::GcBlobs(tx)).is_err() {
            return Err("the run has ended".into());
        }
        rx.recv()
            .unwrap_or_else(|_| Err("the run ended before blob gc finished".into()))
    }

    /// The run's status: `state` (`starting`, `running`, `closing`, `closed`), `clock_ms`, each
    /// agent's state, the model bindings' windows and the model queue. Refreshed about every
    /// 100 ms while the run runs.
    pub fn status(&self) -> J {
        lock(&self.status).clone()
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn stable_hash(s: &str) -> u64 {
    s.bytes().fold(1469598103934665603u64, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    })
}

impl Runtime {
    /// A runtime for `cfg` whose agents render with `enc` and call `model` by default.
    pub fn new(cfg: RuntimeConfig, enc: Arc<Encoder>, model: Arc<dyn Model>) -> Self {
        Runtime {
            cfg,
            models: BTreeMap::from([("default".to_string(), (enc, model))]),
            quota_groups: BTreeMap::new(),
            machines: BTreeMap::new(),
            specs: vec![],
            journals: HashMap::new(),
            clock_floor: None,
            cut: None,
            owner: None,
            control: None,
        }
    }

    /// The encoder of the model binding `name` (`default`: the deployment's model), if bound.
    pub fn encoder(&self, name: &str) -> Option<Arc<Encoder>> {
        self.models.get(name).map(|(enc, _)| enc.clone())
    }

    /// Watch what every call produces as it arrives (`RuntimeConfig.observer`), set before `run`.
    pub fn observe(&mut self, observer: Observer) -> &mut Self {
        self.cfg.observer = Some(observer);
        self.cfg.observe_deltas = true;
        self
    }

    /// Watch the instances' trace records and command output without changing how model calls
    /// are made: a console that reports, where `observe` is a live view that needs each reply as
    /// it is generated and so streams every call.
    pub fn observe_traces(&mut self, observer: Observer) -> &mut Self {
        self.cfg.observer = Some(observer);
        self.cfg.observe_deltas = false;
        self
    }

    /// The embedder's handle on this run (`Control`). Every call returns a handle on the same run.
    pub fn control(&mut self) -> Control {
        self.control
            .get_or_insert_with(|| {
                let (ops, rx) = channel();
                let status = Arc::new(Mutex::new(json!({"state": "starting"})));
                (Control { ops, status }, rx)
            })
            .0
            .clone()
    }

    /// Bind another model by name: an instance (`InstanceSpec.model`, `<Mount model>`) or a render
    /// names the model it runs on; its prompts are rendered with `enc`.
    pub fn bind_model(&mut self, name: &str, enc: Arc<Encoder>, model: Arc<dyn Model>) -> &mut Self {
        self.models.insert(name.into(), (enc, model));
        self
    }

    /// Assign model binding `binding` to a shared rate-limit `quota_group` (`"default"` for the
    /// primary binding). Overrides any group reported by [`Model::quota_group`], so wrappers that
    /// do not forward `quota_group()` still share provider cooldowns.
    pub fn set_quota_group(&mut self, binding: &str, group: impl Into<String>) -> &mut Self {
        self.quota_groups.insert(binding.into(), group.into());
        self
    }

    /// Serve primitive `name` with `executor` (`exec`, `summarize`, `http`, ...).
    /// Bind a machine to this deployment under `role`: agents reach it as `harness.machine` (or
    /// `harness.machine.get(role)`), unless their spec binds other roles.
    pub fn bind_machine(&mut self, role: &str, machine: Arc<dyn Executor>) -> &mut Self {
        self.machines.insert(role.into(), machine);
        self
    }

    /// Add a root agent; ids are unique.
    pub fn add_instance(&mut self, spec: InstanceSpec) -> Result<&mut Self, String> {
        if self.specs.iter().any(|s| s.id == spec.id) {
            return Err(format!("duplicate agent {}", spec.id));
        }
        if !super::instance::valid_instance_name(&spec.id) {
            return Err(format!("bad agent id {:?}", spec.id));
        }
        self.specs.push(spec);
        Ok(self)
    }

    /// The agents to run (after `add_instance`, or as read back by `restore`).
    pub fn specs(&self) -> &[InstanceSpec] {
        &self.specs
    }

    /// Membership supplied by the controller on restart. Existing journals retain their
    /// original app props for deterministic replay; only fresh identities use new props.
    pub fn set_instances(&mut self, wanted: Vec<InstanceSpec>) -> Result<(), String> {
        let ids: BTreeSet<_> = wanted.iter().map(|s| s.id.clone()).collect();
        self.specs.retain(|s| ids.contains(&s.id));
        self.journals.retain(|id, _| ids.contains(id));
        for spec in wanted {
            if let Some(old) = self.specs.iter_mut().find(|old| old.id == spec.id) {
                // Secret values are never saved (`instance.json` leaves them out): they come from the
                // deployment again, as the deployment-wide ones do.
                for (k, v) in &spec.env {
                    if self.cfg.secrets.contains(k) {
                        old.env.insert(k.clone(), v.clone());
                    }
                }
                old.machines = spec.machines;
                old.capabilities = spec.capabilities;
                old.inspect = spec.inspect;
                old.inspectable = spec.inspectable;
                old.rank = spec.rank;
                old.persistence = spec.persistence;
                old.compact = spec.compact;
            } else {
                self.add_instance(spec)?;
            }
        }
        Ok(())
    }

    /// Continue the agents journaled under `cfg.dir`: each is rebuilt from its journal and its
    /// outstanding work is submitted again. Secret env values come from `cfg.env` again.
    pub fn restore(cfg: RuntimeConfig, enc: Arc<Encoder>, model: Arc<dyn Model>) -> Result<Self, String> {
        let dir = cfg.dir.clone().ok_or("restore needs a run directory")?;
        // Nothing is created in a directory that holds no run: a lock without a stamp would read
        // as an earlier version's run to the next start.
        if super::layout::holds(&dir, CONTRACT_VERSION)? == super::layout::Holds::Nothing {
            return Err(format!("{}: there is no run here to restore", dir.display()));
        }
        let mut rt = Runtime::new(cfg, enc, model);
        rt.owner = Some(durable::own(&dir)?);
        // Asked again under the lock: a run set aside (`--fresh`) in between is not restored.
        if super::layout::holds(&dir, CONTRACT_VERSION)? == super::layout::Holds::Nothing {
            return Err(format!("{}: there is no run here to restore", dir.display()));
        }
        // A crash leaves the journals as the last commit made them, before anything reads them.
        rt.cut = Some(durable::recover(&dir)?);
        // Every instance's directory (`instances/<id>/`); the roots among them are restored here,
        // and each restores its children.
        let mut entries: Vec<_> = std::fs::read_dir(dir.join(super::layout::INSTANCES))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("instance.json").exists())
            .collect();
        entries.sort();
        for path in entries {
            // One agent's damage is its own: an unreadable spec leaves it not restored (its files as
            // they are), and an unreadable journal fails its own restore.
            let spec = std::fs::read(path.join("instance.json"))
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<InstanceSpec>(&b).map_err(|e| e.to_string()));
            let spec = match spec {
                Ok(spec) => spec,
                Err(e) => {
                    eprintln!("{}: not restored: instance.json: {e}", path.display());
                    continue;
                }
            };
            let active_gen = rt
                .cut
                .as_ref()
                .and_then(|c| c.journals.get(&spec.id))
                .map_or(0, |&(_, g, _)| g);
            let journal_path = path.join(durable::journal_filename(active_gen));
            // Every committed agent's start and last clock bound the logical clock from below.
            if rt.cut.as_ref().is_some_and(|c| c.registered.contains(&spec.id)) {
                let start = std::fs::read(path.join("instance.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice::<J>(&b).ok())
                    .and_then(|v| v["start_ms"].as_i64());
                let last = journal_last_clock(&journal_path)
                    .ok()
                    .flatten()
                    .or_else(|| super::checkpoint::read_clock_ms(&path, active_gen));
                // Its journal's last clock, or with none yet its start: an input comes after the
                // start, so a start later than the journal is damage. A time later than the
                // present is damage too: the logical clock never runs ahead of the wall clock.
                if let Some(at) = last.or(start).filter(|&t| (0..=now_ms()).contains(&t)) {
                    rt.clock_floor = Some(rt.clock_floor.map_or(at, |f| f.max(at)));
                }
            }
            // A child (`parent/key`) is restored by its parent.
            if spec.id.contains('/') {
                continue;
            }
            if !super::instance::valid_instance_name(&spec.id) {
                return Err(format!(
                    "{}: saved agent id {:?} is not a name",
                    path.display(),
                    spec.id
                ));
            }
            let last_clock = journal_last_clock(&journal_path)
                .unwrap_or_else(|e| {
                    eprintln!("{}: journal clock unreadable: {e}", spec.id);
                    None
                })
                .or_else(|| super::checkpoint::read_clock_ms(&path, active_gen));
            // Restored if its start was committed (a committed journal that is missing is then
            // damage, which fails its restore). Otherwise nothing it did left the process and
            // its record may not be what it was started with: it is not restored, and a
            // deployment that names it starts it anew (`affordance run` adds missing roots).
            if !rt.cut.as_ref().is_some_and(|c| c.registered.contains(&spec.id)) {
                eprintln!("{}: its start was never committed; not restored", spec.id);
                continue;
            }
            rt.journals.insert(spec.id.clone(), last_clock);
            rt.specs.push(spec);
        }
        Ok(rt)
    }

    /// Run every agent until all have stopped, nothing can make progress, or `max_wall` passes.
    pub fn run(mut self) -> Result<Report, String> {
        if !(1..=super::instance::MAX_INPUT_BATCH).contains(&self.cfg.input_batch) {
            return Err("input_batch must be an integer from 1 to 64".into());
        }
        for (binding, group) in &self.quota_groups {
            if group.is_empty() {
                return Err(format!("model binding {binding:?}: quota_group must be nonempty"));
            }
            if !self.models.contains_key(binding) {
                return Err(format!("quota_group references unknown model binding {binding:?}"));
            }
        }
        for (name, (_, model)) in &self.models {
            model.validate().map_err(|e| format!("model binding {name:?}: {e}"))?;
        }
        let mut resolved_quota_groups = BTreeMap::new();
        for (name, (_, model)) in &self.models {
            if let Some(group) = self
                .quota_groups
                .get(name)
                .map(String::as_str)
                .or_else(|| model.quota_group())
            {
                if group.is_empty() {
                    return Err(format!("model binding {name:?}: quota_group must be nonempty"));
                }
                resolved_quota_groups.insert(name.clone(), group.to_string());
            }
        }
        // Each binding's window, as validating established it: logged once, and in the status.
        let windows: serde_json::Map<String, J> = self
            .models
            .iter()
            .map(|(name, (_, model))| {
                let (context, source) = (model.context(), model.window_source());
                if let (Some(n), Some(s)) = (context, &source) {
                    eprintln!(
                        "{}model binding {name:?}: window {n} tokens ({s})",
                        if s.contains("reported none") { "warning: " } else { "" }
                    );
                }
                (name.clone(), json!({"context": context, "source": source}))
            })
            .collect();
        let started = Instant::now();
        let saved_clock = self
            .cfg
            .dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("clock.json")).ok())
            .and_then(|s| serde_json::from_str::<J>(&s).ok())
            .and_then(|v| v["clock_ms"].as_i64());
        // The logical clock continues from where it stood: the saved clock, or what was committed
        // (an agent's start, its journal's last clock), whichever is later. A run with nothing
        // committed starts at the present.
        // A time later than the present is damage and is not one of them.
        let journal_clock = self.journals.values().flatten().copied().max();
        let now = now_ms();
        let clock_base = saved_clock
            .into_iter()
            .chain(journal_clock)
            .chain(self.clock_floor)
            .filter(|&t| (0..=now).contains(&t))
            .max()
            .unwrap_or(now);
        let dedicated = self.specs.iter().filter(|spec| spec.dedicated_worker).count();
        let shared_workers = self.cfg.workers.max(1).min(self.specs.len() - dedicated);
        let n_workers = (shared_workers + dedicated).max(1);
        let mut route = HashMap::new();
        let mut per_worker: Vec<Vec<InstanceSpec>> = vec![vec![]; n_workers];
        let (mut shared_next, mut dedicated_next) = (0, shared_workers);
        for spec in &self.specs {
            let worker = if spec.dedicated_worker {
                let worker = dedicated_next;
                dedicated_next += 1;
                worker
            } else {
                let worker = shared_next % shared_workers;
                shared_next += 1;
                worker
            };
            route.insert(spec.id.clone(), worker);
            per_worker[worker].push(spec.clone());
        }
        let (txs, rxs): (Vec<Sender<Msg>>, Vec<Receiver<Msg>>) = (0..n_workers).map(|_| channel()).unzip();
        // Blob and store files are synced by the journal commits, with the lines that refer to them.
        let unsynced = Arc::new(super::blobs::Unsynced::default());
        if let Some(dir) = &self.cfg.dir {
            // A journal holds everything an agent was told: prompts, tool output, and a served
            // request's headers. A directory this run makes is its user's alone (an existing one
            // keeps the mode its owner gave it).
            if !dir.exists() {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)
                    .map_err(|e| e.to_string())?;
            }
        }
        // The run directory belongs to the version that wrote it: one of another version is never
        // read (`layout::holds`). A new one is stamped with this version, by the runtime that holds
        // its lock (decided before the lock is taken, which a stamp-less lock would change).
        // Held until the run returns, after its last commit (`committing` drops first). Whether the
        // directory holds a run is asked again by the runtime that holds its lock: of two runs
        // started at once on one directory, the second finds the first's stamp.
        let empty = |dir: &std::path::Path| {
            super::layout::holds(dir, CONTRACT_VERSION).map(|h| h == super::layout::Holds::Nothing)
        };
        let found_empty = match &self.cfg.dir {
            Some(dir) => empty(dir)?,
            None => false,
        };
        let _owner = match (&self.cfg.dir, self.owner.take()) {
            (Some(dir), None) => Some(durable::own(dir)?),
            (_, owner) => owner,
        };
        if let Some(dir) = &self.cfg.dir {
            if empty(dir)? {
                // Empty under the lock (also when a run was set aside in between): stamped.
                atomic_value(&dir.join(super::layout::RUN), &json!({"contract": CONTRACT_VERSION}))?;
            } else if found_empty || self.cfg.new_run {
                // Another run took the directory between the look and the lock: this one is not
                // the run its caller found empty, and does not run over it.
                return Err(format!(
                    "{}: another run started in this directory; continue it with --restore, or start over with --fresh",
                    dir.display()
                ));
            }
        }
        let blobs = match &self.cfg.dir {
            Some(d) => Some(Arc::new(
                Blobs::new(d.join("blobs"), self.cfg.spill_bytes)?.deferring(unsynced.clone()),
            )),
            None => None,
        };
        let store = Store::with_blobs(self.cfg.dir.clone(), blobs).deferring();
        let cut = match (&self.cfg.dir, &self.cut) {
            (Some(_), Some(cut)) => Some(cut.clone()),
            (Some(dir), None) => Some(durable::recover(dir)?),
            _ => None,
        };
        let durable = Arc::new(Durable::new());
        let quota: Arc<dyn QuotaCoordinator> = self.cfg.quota.clone().unwrap_or_else(|| match &self.cfg.dir {
            Some(dir) => Arc::new(LocalQuotaCoordinator::with_dir(dir, Instant::now())),
            None => Arc::new(LocalQuotaCoordinator::new()),
        });
        let shared = Arc::new(Shared {
            model_pool: Pool::new(self.cfg.model_threads, "model"),
            exec_pool: Pool::new(self.cfg.exec_threads, "exec"),
            cfg: self.cfg.clone(),
            models: self.models.clone(),
            quota_groups: resolved_quota_groups,
            quota,
            machines: self.machines.clone(),
            store,
            route: std::sync::RwLock::new(route),
            workers: txs,
            inflight: AtomicI64::new(0),
            status: Mutex::new(HashMap::new()),
            gauges: (0..n_workers).map(|_| Gauge::default()).collect(),
            tsx_profile: Mutex::new(HashMap::new()),
            registered: cut
                .as_ref()
                .map(|c| c.registered.iter().cloned().collect())
                .unwrap_or_default(),
            generations: cut
                .as_ref()
                .map(|c| c.journals.iter().map(|(id, &(_, g, _))| (id.clone(), g)).collect())
                .unwrap_or_default(),
            store_generations: cut
                .as_ref()
                .map(|c| c.stores.iter().map(|(id, &(_, g, _))| (id.clone(), g)).collect())
                .unwrap_or_default(),
            active_jobs: Mutex::new(BTreeMap::new()),
            next_job_id: AtomicU64::new(1),
            gc: BlobGc::default(),
            cancels: Mutex::new(HashMap::new()),
            // One lane a rank of every binding, each binding's lanes after the previous one's
            // (`lane_of`): two bindings never share a lane.
            model_gate: ModelGate::new(
                self.models.values().map(|(_, m)| m.ranks().max(1)).sum(),
                self.cfg.model_inflight.unwrap_or(self.cfg.model_threads),
            ),
            closing: AtomicBool::new(false),
            started,
            clock: Clock::new(clock_base),
            diagnostics: super::model::Diagnostics::new(self.cfg.capture_dir.clone()),
            damaged: cut
                .as_ref()
                .map(|c| c.damaged.clone().into_iter().chain(c.lost.clone()).collect())
                .unwrap_or_default(),
            lost: cut
                .as_ref()
                .map(|c| c.lost.keys().cloned().collect())
                .unwrap_or_default(),
            retired: Default::default(),
            booting: Default::default(),
            released: Default::default(),
            boot_failed: Default::default(),
            durable: durable.clone(),
            restoring: Permits::new(
                self.cfg
                    .restore_concurrency
                    .unwrap_or_else(|| std::thread::available_parallelism().map_or(8, |n| n.get())),
            ),
        });
        // However the run ends (a start that fails after the barrier thread started too), what
        // was written is committed and the barrier thread stops.
        struct Committing(Arc<Durable>, bool);
        impl Drop for Committing {
            fn drop(&mut self) {
                let _ = self.0.finish(self.1);
            }
        }
        let mut committing = Committing(durable.clone(), false);
        if let (Some(dir), Some(cut)) = (&self.cfg.dir, cut) {
            durable.start(
                dir,
                cut,
                unsynced.clone(),
                Arc::downgrade(&shared),
                self.cfg.syncfs,
                self.cfg.fsync,
            )?;
            // Instances whose start no commit named start anew: their old files go aside now, at
            // once, not one by one as each starts.
            if let Some(layout) = shared.store.layout() {
                // A lost instance (committed, its record damaged) keeps its files where they are.
                let keep: HashSet<String> = shared.registered.iter().chain(&shared.lost).cloned().collect();
                let gone = layout.retire_unregistered(&keep)?;
                if gone > 0 {
                    eprintln!(
                        "affordance: {gone} instances whose start was never committed start anew (their files are under retired/)"
                    );
                }
            }
            // Sweep blobs orphaned by a previous compaction or crash before workers start,
            // only when compaction is active or prior compacted generations exist so `full`
            // deployments pay zero boot-time scan cost.
            let needs_startup_gc = self.cfg.persistence == Persistence::Compact
                || self.specs.iter().any(|s| s.persistence == Some(Persistence::Compact))
                || shared.generations.values().any(|&g| g > 0)
                || shared.store_generations.values().any(|&g| g > 0);
            if needs_startup_gc && let Some(blobs) = shared.store.blobs() {
                let mut roots = BTreeSet::new();
                if let Err(e) = gc::collect_disk_blob_roots(dir, &mut roots) {
                    eprintln!("affordance: startup blob GC skipped: {e}");
                } else if let Err(e) = blobs.sweep(&roots, u64::MAX) {
                    eprintln!("affordance: startup blob GC sweep failed: {e}");
                }
            }
        }
        shared.booting.store(n_workers, Ordering::SeqCst);
        let spawn_shared = shared.clone();
        let mut handles = vec![];
        for (w, (rx, specs)) in rxs.into_iter().zip(per_worker).enumerate() {
            let shared = shared.clone();
            let restored: HashSet<String> = specs
                .iter()
                .filter(|s| self.journals.contains_key(&s.id))
                .map(|s| s.id.clone())
                .collect();
            {
                let mut status = lock(&shared.status);
                for s in &specs {
                    status.insert(
                        s.id.clone(),
                        Status {
                            stopped: false,
                            outstanding: 1,
                            ..Status::default()
                        },
                    );
                }
            }
            let spawned = std::thread::Builder::new()
                .name(format!("render-{w}"))
                .spawn(move || worker(w, shared, specs, restored, rx));
            match spawned {
                Ok(handle) => handles.push(handle),
                // The workers already started are released from the boot, stopped and joined: none
                // is left waiting for one that never came, or running after `run` returns.
                Err(e) => {
                    fail_boot(&spawn_shared);
                    for (i, _) in handles.iter().enumerate() {
                        let _ = spawn_shared.workers[i].send(Msg::Shutdown);
                    }
                    // Joined while they stop; one still waiting (for a commit the same shortage of
                    // threads stopped) after ten seconds is left to end with the process.
                    let until = Instant::now() + Duration::from_secs(10);
                    while handles.iter().any(|h| !h.is_finished()) && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    for handle in handles.into_iter().filter(|h| h.is_finished()) {
                        let _ = handle.join();
                    }
                    return Err(format!("a render worker could not be started: {e}"));
                }
            }
        }
        // Run until every agent stopped, a batch has nothing left to do, `max_wall` passes, a
        // worker is lost, or the embedder closes the run. Every end goes through closing: the
        // clock stops, no new call starts, and calls still running get the close's time to finish.
        let (control, mut ops) = match self.control.take() {
            Some((control, ops)) => (Some(control), Some(ops)),
            None => (None, None),
        };
        let mut last_status = Instant::now() - Duration::from_secs(1);
        let mut was_booted = false;
        let mut last_trim = Instant::now();
        let status_writer = StatusWriter::start(self.cfg.dir.clone(), durable.clone());
        // Closing: when running calls are cancelled, and why the run ends. A later close may bring
        // that moment forward, never put it back.
        let mut closing: Option<(Instant, Ended)> = None;
        let close = |closing: &mut Option<(Instant, Ended)>, timeout: Duration, why: Ended| {
            let deadline = Instant::now() + timeout;
            match closing {
                Some((at, _)) => *at = (*at).min(deadline),
                None => {
                    shared.begin_closing();
                    *closing = Some((deadline, why));
                }
            }
        };
        let ended = loop {
            let mut next_op = None;
            if let Some(rx) = &ops {
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(op) => next_op = Some(op),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        ops = None;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut ops_drained = 0usize;
            while ops_drained < 256
                && let Some(op) = next_op
                    .take()
                    .or_else(|| ops.as_ref().and_then(|rx| rx.try_recv().ok()))
            {
                ops_drained += 1;
                match op {
                    Op::Post { reply, .. } if closing.is_some() => {
                        let _ = reply.send(Err(delivery::CLOSING.into()));
                    }
                    Op::Post {
                        target,
                        event,
                        payload,
                        key,
                        urgent,
                        coalesce,
                        reply,
                    } => delivery::post(&shared, &target, event, payload, key, urgent, coalesce, reply),
                    Op::Close(timeout) => close(&mut closing, timeout, Ended::Closed),
                    Op::ModelLimit(limit) => {
                        if shared.model_gate.set_limit(limit) {
                            pump_model(&shared);
                        }
                    }
                    Op::GcBlobs(reply) => {
                        if closing.is_some() {
                            let _ = reply.send(Err(delivery::CLOSING.into()));
                        } else {
                            gc::start_blob_gc(&shared, Some(reply));
                        }
                    }
                }
            }
            if last_trim.elapsed() >= Duration::from_secs(10) {
                last_trim = Instant::now();
                trim_heap();
            }
            if shared.model_gate.has_queued() {
                let now = Instant::now();
                if shared.quota.next_wake(now).is_some_and(|at| at <= now) {
                    pump_model(&shared);
                }
            }
            // A failed boot never counts as booted: the run ends as a lost worker, not as stopped.
            let booted = shared.released.load(Ordering::SeqCst) && !shared.boot_failed.load(Ordering::SeqCst);
            if last_status.elapsed() >= Duration::from_millis(100) || (booted && !was_booted) {
                last_status = Instant::now();
                was_booted = booted;
                let state = match (&closing, booted) {
                    (Some(_), _) => "closing",
                    (None, false) => "starting",
                    (None, true) => "running",
                };
                let value = status_value(&shared, state, &windows);
                status_writer.put(json!({"clock_ms": value["clock_ms"]}));
                if let Some(control) = &control {
                    *lock(&control.status) = value;
                }
            }
            if let Some((deadline, why)) = closing {
                if Instant::now() >= deadline {
                    // Taken out first: a cancel runs callbacks, which must not run under the lock
                    // every call takes.
                    let tokens: Vec<CancelToken> = lock(&shared.cancels).values().map(|l| l.token.clone()).collect();
                    for token in tokens {
                        token.cancel_by_host("the run is closing");
                    }
                }
                // A lost worker's messages are never consumed: the drain cannot finish, and need not.
                // A run closing while it boots ends once the boot has: its work is then held.
                if (booted && shared.inflight.load(Ordering::SeqCst) == 0 && lock(&shared.cancels).is_empty())
                    || handles.iter().any(|h| h.is_finished())
                {
                    break if handles.iter().any(|h| h.is_finished()) {
                        Ended::WorkerLost
                    } else {
                        why
                    };
                }
                continue;
            }
            let status = lock(&shared.status);
            // Stopped only once every worker has started its agents (a stopped parent's children
            // may not be in the status yet).
            let all_stopped = booted && status.values().all(|s| s.stopped);
            // Idle only after every worker has started its agents (before that the status is partial).
            let idle = booted
                && shared.inflight.load(Ordering::SeqCst) == 0
                && status.values().all(|s| s.stopped || s.outstanding == 0);
            drop(status);
            if all_stopped {
                break Ended::Stopped;
            }
            if idle && !self.cfg.serve {
                break Ended::Idle;
            }
            // A worker only ends when told to: one that ended died outside its instances' own
            // code, and the work it owed is lost with it. Its agents are reported failed, the rest
            // can be restored.
            if handles.iter().any(|h| h.is_finished()) {
                close(&mut closing, Duration::ZERO, Ended::WorkerLost);
            } else if durable.is_failed() {
                close(&mut closing, Duration::ZERO, Ended::Closed);
            } else if self.cfg.max_wall.is_some_and(|m| started.elapsed() > m) {
                close(&mut closing, Duration::ZERO, Ended::MaxWall);
            }
        };
        // Whatever is still running is stopped (commands are killed, requests closed). No periodic
        // clock lands after this (the final one below must be the last).
        status_writer.finish();
        shared.begin_closing();
        // Taken out first, as above: callbacks do not run under the lock every call takes.
        let live: Vec<Live> = lock(&shared.cancels).drain().map(|(_, l)| l).collect();
        for live in live {
            live.token.cancel_by_host("the run is closing");
        }
        // The commands just cancelled are being stopped on the machine threads (SIGTERM, then
        // SIGKILL after five seconds). The run does not return, and the process does not exit,
        // while one is still being stopped: its children would be left running.
        shared.exec_pool.settle(Duration::from_secs(7));
        for tx in &shared.workers {
            let _ = tx.send(Msg::Shutdown);
        }
        let mut agents = vec![];
        let joined: Vec<_> = handles.into_iter().map(|h| h.join()).collect();
        for (w, joined) in joined.into_iter().enumerate() {
            match joined {
                Ok(reports) => agents.extend(reports?),
                // Its instances are failed (a restore rebuilds them from their journals).
                Err(panic) => {
                    let error = format!("render worker {w} {}", panicked(panic));
                    let held: Vec<String> = read_lock(&shared.route)
                        .iter()
                        .filter(|(_, at)| **at == w)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in held.into_iter().filter(|id| !lock(&shared.retired).contains_key(id)) {
                        lost(&shared, w, &id, error.clone());
                    }
                }
            }
        }
        agents.extend(std::mem::take(&mut *lock(&shared.retired)).into_values());
        // Every worker has stopped: join any in-flight blob GC sweep before closing the commit
        // log and releasing `runtime.lock` (`_owner`).
        shared.gc.shutdown_and_join();
        // No line is written after this commit, which closes the log.
        committing.1 = true;
        drop(committing);
        if let Some(error) = durable.failed() {
            return Err(error);
        }
        if let Some(dir) = &self.cfg.dir {
            atomic_value(&dir.join("clock.json"), &json!({"clock_ms": shared.clock_ms()}))?;
        }
        shared.quota.flush(Instant::now());
        if let Some(control) = &control {
            let mut status = status_value(&shared, "closed", &windows);
            status["ended"] = json!(ended);
            *lock(&control.status) = status;
        }
        agents.sort_by(|a, b| a.id.cmp(&b.id));
        print_tsx_profile(&shared);
        Ok(Report {
            instances: agents,
            wall_s: started.elapsed().as_secs_f64(),
            complete: ended == Ended::Stopped,
            ended,
            token_mismatches: shared.diagnostics.token_mismatches(),
            capture_errors: shared.diagnostics.capture_errors(),
        })
    }
}

/// The run's status for `Control::status`: its state, its clock, each agent, the model bindings'
/// windows and the model queue.
fn status_value(shared: &Shared, state: &str, windows: &serde_json::Map<String, J>) -> J {
    // Copied out under the lock (every worker takes it after every input); the JSON is built after
    // it is released. A model call retrying a failure is shown as such; the agent is still healthy
    // (an outage is retried for as long as it lasts).
    let statuses: Vec<(String, Status)> = lock(&shared.status).iter().map(|(id, s)| (id.clone(), *s)).collect();
    let agents: Vec<J> = statuses.iter().map(|(id,s)| json!({"id":id,"state":if s.failed {"failed"} else if s.stopped {"stopped"} else if s.last_activity_ms == 0 {"starting"} else if s.retrying.is_some() {"retrying"} else {s.phase}, "healthy":!s.failed && !s.stopped && s.last_activity_ms > 0,
        "retrying":s.retrying.map(|(failures, error)| json!({"failures":failures,"error":error})),"turns":s.turns,"generated_tokens":s.generated_tokens,"handler_errors":s.handler_errors,"last_activity_ms":s.last_activity_ms,"outstanding":s.outstanding,
        "persistence":s.persistence.as_str(),"compacted_before_input":s.compacted_before_input,"compaction_blocked":s.compaction_blocked,"replay_mode":s.replay_mode.as_str()})).collect();
    let (model_active, model_queued) = shared.model_gate.counts();
    // Each worker now: how long its current turn has run (0: waiting for input), which instance it
    // is for, the inputs queued behind it, how long the latest turn waited to start, and its turns
    // over `long_input_ms`. A stall shows here while it lasts.
    let now = now_ms();
    let workers: Vec<J> = shared
        .gauges
        .iter()
        .enumerate()
        .map(|(w, g)| {
            let since = g.busy_since_ms.load(Ordering::Relaxed);
            let busy = if since == 0 { 0 } else { (now - since).max(0) };
            json!({"worker": w, "busy_ms": busy, "current": if busy > 0 { J::String(lock(&g.current).clone()) } else { J::Null },
                "queued": g.queued.load(Ordering::Relaxed).max(0), "last_wait_ms": g.last_wait_ms.load(Ordering::Relaxed),
                "long_turns": g.long_turns.load(Ordering::Relaxed)})
        })
        .collect();
    json!({"state": state, "clock_ms": shared.clock_ms(), "wall_ms": now, "instances": agents, "models": windows,
        "model_active": model_active, "model_queued": model_queued, "cooldowns": shared.quota.status(Instant::now()),
        "capture_errors": shared.diagnostics.capture_errors(),
        "workers": workers, "commits": shared.durable.commit_times()})
}

pub(super) fn atomic_value(path: &std::path::Path, value: &J) -> Result<(), String> {
    atomic_bytes(path, value.to_string().as_bytes())
}
/// With `AFFORDANCE_TSX_PROFILE` set, the run's TSX profile on stderr when it ends: each
/// function's calls, its own time and the time with what it called, and how many renders of a
/// component had the same props as its last render at the same place (what `React.memo` would
/// skip), the most own time first.
fn print_tsx_profile(shared: &Shared) {
    let merged = std::mem::take(&mut *lock(&shared.tsx_profile));
    if merged.is_empty() {
        return;
    }
    let total: u64 = merged.values().map(|p| p.self_ns).sum::<u64>().max(1);
    let mut rows: Vec<_> = merged.into_iter().collect();
    rows.sort_by(|a, b| b.1.self_ns.cmp(&a.1.self_ns));
    eprintln!("affordance: TSX profile (all workers)\n  self %    self ms    incl ms      calls  same props  function");
    for (name, p) in rows.iter().take(40) {
        eprintln!(
            "  {:5.1}% {:10.1} {:10.1} {:10} {:11}  {name}",
            100.0 * p.self_ns as f64 / total as f64,
            p.self_ns as f64 / 1e6,
            p.inclusive_ns as f64 / 1e6,
            p.calls,
            p.same_props
        );
    }
}

/// Replace a file's contents through a temporary file and a rename, without syncing. Returns the
/// descriptor that wrote it, for the caller to sync through.
fn write_unsynced(path: &std::path::Path, bytes: &[u8]) -> Result<std::fs::File, String> {
    let temp = path.with_extension("tmp");
    let write = || -> std::io::Result<std::fs::File> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        std::fs::rename(&temp, path)?;
        Ok(file)
    };
    write().map_err(|e| format!("{}: {e}", path.display()))
}
pub(super) fn atomic_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    atomic_bytes_mode(path, bytes, None)
}
pub(super) fn atomic_bytes_mode(path: &std::path::Path, bytes: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Some(m) = mode {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(m);
    }
    let mut file = opts.open(&temp).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if let Some(m) = mode {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(m))
            .map_err(|e| e.to_string())?;
    }
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(temp, path).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)
            .and_then(|file| file.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Replace secret values with `[secret:KEY]` in a serialized trace or config line.
/// The secrets' values replaced in every string and key of `value`, before it is serialized: a
/// value is matched as itself, so a secret holding a newline, a quote or a backslash (a PEM key,
/// a service account's JSON) is found too, and no replacement can break the JSON around it.
fn redact(mut value: J, secrets: &[(String, String)]) -> J {
    if secrets.is_empty() {
        return value;
    }
    let clean = |text: String| {
        secrets.iter().fold(text, |t, (k, v)| {
            if t.contains(v.as_str()) {
                t.replace(v.as_str(), &format!("[secret:{k}]"))
            } else {
                t
            }
        })
    };
    let mut work = vec![&mut value];
    while let Some(value) = work.pop() {
        match value {
            J::String(text) => *text = clean(std::mem::take(text)),
            J::Array(items) => work.extend(items.iter_mut()),
            J::Object(items) => {
                *items = std::mem::take(items)
                    .into_iter()
                    .map(|(key, value)| (clean(key), value))
                    .collect();
                work.extend(items.values_mut());
            }
            _ => {}
        }
    }
    value
}

/// The shortest secret the runtime redacts: a shorter one would also replace ordinary text.
const MIN_SECRET: usize = 4;

struct Slot {
    incarnation: u64,
    persistence: Persistence,
    compacted_before_input: usize,
    replay_mode: ReplayMode,
    agent: Instance,
    spec: InstanceSpec,
    app: PathBuf,
    secrets: Vec<(String, String)>,
    journal: Option<Journal>,
    checkpoint: Option<super::checkpoint::Checkpoint>,
    trace: Option<TraceWriter>,
    error: Option<String>,
    /// The commit epoch of this instance's latest input: its effects wait for it.
    epoch: u64,
    /// Effects waiting for their epoch's commit, in the order they were issued.
    held: VecDeque<(u64, Held)>,
    /// Work an agent started or restored with while the run boots: sent once every worker has
    /// rebuilt its agents and their children, so a send finds its recipient and no work runs
    /// before the clock does. Each counts as in flight until it is sent.
    parked: Vec<Command>,
}

/// An effect that leaves the process, held until the input that caused it is committed.
// A held command is moved as it was sent: a slot holds a few, so its size is not boxed away.
#[allow(clippy::large_enum_variant)]
enum Held {
    Command(Command),
    /// An embedder's post, answered once its event is committed.
    Answer(delivery::Ack),
}

/// A worker's loaded apps, by (file, entry, model binding): a view is bound to its model's tokenizer.
struct Views {
    loaded: HashMap<(PathBuf, String, String), Rc<View>>,
}

impl RuntimeConfig {
    /// Where apps may import from besides their own directory (see `library`).
    pub fn library_roots(&self) -> Vec<PathBuf> {
        if let Some(l) = &self.library {
            return vec![l.clone()];
        }
        let view = self.view.canonicalize().unwrap_or_else(|_| self.view.clone());
        view.ancestors()
            .skip(1)
            .find(|d| d.join("index.json").is_file())
            .map(|d| vec![d.to_path_buf()])
            .unwrap_or_default()
    }
}

impl Views {
    fn get(
        &mut self,
        shared: &Shared,
        app: &std::path::Path,
        entry: &str,
        model: Option<&str>,
    ) -> Result<(Rc<View>, Arc<Encoder>), String> {
        // An instance without a model still renders (its mounts, its handlers): with the default tokenizer.
        let name = model.unwrap_or("default");
        let enc = shared
            .models
            .get(name)
            .ok_or_else(|| format!("no model binding {name:?}"))?
            .0
            .clone();
        let key = (app.to_path_buf(), entry.to_string(), name.to_string());
        if !self.loaded.contains_key(&key) {
            // A view is loaded for one binding: its template is the one the app renders for.
            let templates: Vec<String> = shared.models[name].1.template().map(|t| t.name).into_iter().collect();
            let view = contained(|| View::load_for(app, entry, &enc, &shared.cfg.library_roots(), &templates))?;
            self.loaded.insert(key.clone(), Rc::new(view));
        }
        Ok((self.loaded[&key].clone(), enc))
    }
}

/// Thread-time spent in each phase of restoring agents (printed with the boot line under
/// `AFFORDANCE_RESTORE_TIMING`): a diagnostic for restore cost.
static PHASES: [std::sync::atomic::AtomicU64; 8] = [const { std::sync::atomic::AtomicU64::new(0) }; 8];
const PHASE_NAMES: [&str; 8] = [
    "store_load",
    "image_load",
    "image_restore",
    "boundary_pass",
    "validate",
    "suffix",
    "full_replay",
    "start_rest",
];
fn timed<R>(phase: usize, f: impl FnOnce() -> R) -> R {
    let t = Instant::now();
    let r = f();
    PHASES[phase].fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    r
}
pub(crate) fn restore_timing() -> String {
    PHASE_NAMES
        .iter()
        .zip(&PHASES)
        .map(|(n, p)| format!("{n}={:.1}s", p.load(Ordering::Relaxed) as f64 / 1e6))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lock a host mutex or rwlock, recovering the inner value and clearing poison if a contained
/// panic poisoned it so one failing instance cannot cascade-panic healthy instances on the host.
pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| {
        m.clear_poison();
        e.into_inner()
    })
}

pub(super) fn read_lock<T>(m: &std::sync::RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(|e| {
        m.clear_poison();
        e.into_inner()
    })
}

pub(super) fn write_lock<T>(m: &std::sync::RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(|e| {
        m.clear_poison();
        e.into_inner()
    })
}

pub(super) fn wait<'a, T>(cv: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    cv.wait(guard).unwrap_or_else(|e| e.into_inner())
}

pub(super) fn wait_timeout<'a, T>(
    cv: &Condvar,
    guard: MutexGuard<'a, T>,
    dur: Duration,
) -> (MutexGuard<'a, T>, std::sync::WaitTimeoutResult) {
    cv.wait_timeout(guard, dur).unwrap_or_else(|e| e.into_inner())
}

/// Run an instance's own code (loading its app, starting it, replaying its journal, handling an
/// input) with a panic in it as its error. Like a crashed tab, the instance fails and nothing
/// else does: an error stops it for good, so the state a panic left half-updated is never run
/// again or saved as an image, and its worker goes on serving the other instances.
fn contained<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    crate::console::scoped(|| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|panic| Err(panicked(panic)))
    })
}

fn panicked(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned());
    format!("panicked: {}", text.as_deref().unwrap_or("(no message)"))
}

/// An instance whose agent never was (its start failed) or is gone (its worker died): failed,
/// its report the error.
fn lost(shared: &Shared, w: usize, id: &str, error: String) {
    eprintln!("{id}: {error}");
    lock(&shared.status).insert(
        id.to_string(),
        Status {
            stopped: true,
            failed: true,
            last_activity_ms: now_ms(),
            ..Status::default()
        },
    );
    lock(&shared.retired).insert(
        id.to_string(),
        InstanceReport {
            id: id.to_string(),
            worker: w,
            diverged_at: None,
            metrics: Metrics::default(),
            render_stats: Default::default(),
            stopped: None,
            state: J::Null,
            journal_len: 0,
            persistence: Persistence::Full,
            compacted_before_input: 0,
            replay_mode: ReplayMode::Failed.as_str().into(),
            error: Some(error),
        },
    );
}

#[cfg(test)]
mod containment_tests {
    use super::super::model::{FnModel, GenReply};
    use super::*;

    /// `panics`: "start" panics in the first render; true panics in the render after a 20 ms
    /// wait, as a timer's input; otherwise the agent stops after the wait.
    const APP: &str = r#"
export default function Main({panics}) {
  const [n, setN] = useState(0, "n");
  useEffect(() => { harness.wait({ms: 20}).then(() => { if (panics) setN(1); else harness.stop({n: 1}); }); }, []);
  if (panics === "start" || n == 1) __testPanic("render failed");
  return "n=" + n;
}"#;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            affordance_vm::internal::interp::define_test_panic();
            let d = std::env::temp_dir().join(format!("aff-containment-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("app.tsx"), APP).unwrap();
            Scratch(d)
        }
        fn config(&self, workers: usize) -> RuntimeConfig {
            let mut cfg = RuntimeConfig::new(self.0.join("app.tsx"));
            (cfg.workers, cfg.model_threads, cfg.exec_threads) = (workers, 1, 1);
            cfg.max_wall = Some(Duration::from_secs(60));
            cfg.dir = Some(self.0.join("run"));
            cfg
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn encoder() -> Arc<Encoder> {
        Arc::new(Encoder::from_file(affordance_test_support::tokenizer().to_str().unwrap()).unwrap())
    }
    fn model() -> Arc<dyn Model> {
        Arc::new(FnModel(|_: &GenRequest| Ok(GenReply::default())))
    }
    fn spec(id: &str, props: J) -> InstanceSpec {
        let mut s = InstanceSpec::new(id, props);
        s.model = None;
        s
    }
    fn agent<'a>(report: &'a Report, id: &str) -> &'a InstanceReport {
        report.instances.iter().find(|a| a.id == id).unwrap()
    }

    /// A render that panics on a timer's input fails its agent alone: the worker it shares with
    /// a healthy agent goes on, and the run completes at once rather than at `max_wall` (a reply
    /// parser's panic once stalled a whole run until its stop deadline). The
    /// panicking input is journaled, so a restore replays it and fails the agent again, and
    /// nothing else.
    #[test]
    fn a_panicking_agent_fails_alone_and_again_on_restore() {
        let scratch = Scratch::new("handle");
        let cfg = scratch.config(1);
        let mut rt = Runtime::new(cfg.clone(), encoder(), model());
        rt.add_instance(spec("crash", json!({"panics": true})))
            .unwrap()
            .add_instance(spec("healthy", json!({"panics": false})))
            .unwrap();
        let started = Instant::now();
        let report = rt.run().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
        assert!(report.complete);
        assert_eq!(
            agent(&report, "crash").error.as_deref(),
            Some("panicked: render failed")
        );
        assert_eq!(
            (
                agent(&report, "healthy").error.as_deref(),
                agent(&report, "healthy").stopped.clone()
            ),
            (None, Some(json!({"n": 1})))
        );
        let report = Runtime::restore(cfg, encoder(), model()).unwrap().run().unwrap();
        assert_eq!(
            agent(&report, "crash").error.as_deref(),
            Some("restore failed: panicked: render failed")
        );
        assert_eq!(agent(&report, "healthy").error, None);
    }

    /// An agent that cannot start, by an error (props that are not an object) or a panic in its
    /// first render, fails alone; its worker starts and runs the others.
    #[test]
    fn an_agent_that_cannot_start_fails_alone() {
        let scratch = Scratch::new("boot");
        let mut rt = Runtime::new(scratch.config(1), encoder(), model());
        rt.add_instance(spec("bad", json!("not an object")))
            .unwrap()
            .add_instance(spec("crash", json!({"panics": "start"})))
            .unwrap()
            .add_instance(spec("healthy", json!({"panics": false})))
            .unwrap();
        let started = Instant::now();
        let report = rt.run().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
        assert!(
            agent(&report, "bad")
                .error
                .as_deref()
                .unwrap()
                .contains("props must be an object"),
            "{:?}",
            agent(&report, "bad").error
        );
        assert_eq!(
            agent(&report, "crash").error.as_deref(),
            Some("panicked: render failed")
        );
        assert_eq!(
            (
                agent(&report, "healthy").error.as_deref(),
                agent(&report, "healthy").stopped.clone()
            ),
            (None, Some(json!({"n": 1})))
        );
        assert_eq!(report.instances.len(), 3);
    }

    /// A worker that dies outside its agents' code (here a model binding that panics while an
    /// agent starts) ends the run at once: its agents are failed, the other worker's reported.
    #[test]
    fn a_dead_worker_ends_the_run_with_every_report() {
        struct Broken;
        impl Model for Broken {
            fn template(&self) -> Option<super::super::model_config::ModelTemplate> {
                panic!("a broken binding")
            }
            fn generate(&self, _: &GenRequest) -> Result<GenReply, super::super::model::ModelError> {
                unreachable!()
            }
        }
        let scratch = Scratch::new("worker");
        let mut rt = Runtime::new(scratch.config(2), encoder(), model());
        rt.bind_model("broken", encoder(), Arc::new(Broken));
        let mut dies = spec("dies", json!({"panics": false}));
        dies.model = Some("broken".into());
        rt.add_instance(dies)
            .unwrap()
            .add_instance(spec("healthy", json!({"panics": false})))
            .unwrap();
        let started = Instant::now();
        let report = rt.run().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
        assert!(!report.complete);
        assert_eq!(
            agent(&report, "dies").error.as_deref(),
            Some("render worker 0 panicked: a broken binding")
        );
        assert_eq!(agent(&report, "healthy").error, None);
    }

    /// A `harness.send` that a newer one with the same `coalesce` key replaces before it is taken
    /// completes with `delivered: false`: its sender does not wait for it forever.
    #[test]
    fn a_superseded_send_completes_undelivered() {
        let scratch = Scratch::new("superseded");
        let app = r#"export default function Main() {
  const [got, setGot] = useState([], "got");
  useEvent("message", ({n}) => { setGot(g => [...g, n]); harness.stop({got: [...got, n]}); });
  useEffect(() => { if (harness.instance === "a") (async () => {
    const sent = await Promise.all([1, 2, 3].map(n => harness.send("b", {n}, {coalesce: "latest"})));
    harness.stop({delivered: sent.map(s => s.delivered)});
  })(); }, []);
  return "waiting";
}"#;
        std::fs::write(scratch.0.join("app.tsx"), app).unwrap();
        let mut cfg = scratch.config(1);
        cfg.serve = true;
        let mut rt = Runtime::new(cfg, encoder(), model());
        rt.add_instance(spec("a", json!({})))
            .unwrap()
            .add_instance(spec("b", json!({})))
            .unwrap();
        let report = rt.run().unwrap();
        assert!(report.complete);
        assert_eq!(
            agent(&report, "a").stopped,
            Some(json!({"delivered": [false, false, true]}))
        );
        assert_eq!(agent(&report, "b").stopped, Some(json!({"got": [3]})));
    }
}
