//! The deployment: what a run is configured with, and each agent's spec.
use super::*;

use super::super::instance::Persistence;

/// Thresholds controlling when a `Persistence::Compact` instance rotates into a new generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactConfig {
    /// Compact after this many inputs since the last generation (default: 256).
    #[serde(default = "default_compact_every_inputs")]
    pub every_inputs: usize,
    /// Compact once the active journal segment reaches this size in bytes (default: 4 MiB).
    #[serde(default = "default_compact_max_journal_bytes")]
    pub max_journal_bytes: u64,
}

fn default_compact_every_inputs() -> usize {
    256
}
fn default_compact_max_journal_bytes() -> u64 {
    4 << 20
}

impl Default for CompactConfig {
    fn default() -> Self {
        Self {
            every_inputs: default_compact_every_inputs(),
            max_journal_bytes: default_compact_max_journal_bytes(),
        }
    }
}

/// How a run is configured: the app, its threads and limits, and where its files go.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// The app: one view file (and its imports) with its root component.
    pub view: PathBuf,
    /// The root component's name (the file's default export when it has no such function).
    pub entry: String,
    /// Render worker threads; each owns a fixed set of agents.
    pub workers: usize,
    /// Maximum event/result members in a committed input frame (1..64); 1 disables grouping.
    pub input_batch: usize,
    /// A turn (one or more inputs to one instance) longer than this, counted from when its first
    /// input was queued, writes a `long_input` trace record saying where the time went, as a
    /// browser reports a long task. `None`: never.
    pub long_input_ms: Option<u64>,
    /// A commit of many files syncs the run's file system at once (`syncfs`), where that is
    /// known to make them durable and report their errors (Linux 5.17+, ext4, btrfs, f2fs).
    /// It also writes out everything else waiting on that file system; on a disk shared with
    /// other busy programs, `false` syncs each file instead.
    pub syncfs: bool,
    /// Call `fdatasync`/`fsync` on journal, blob and commit writes during the run (`true` by
    /// default). Setting `false` keeps writing full replayable journals and blobs to disk while
    /// skipping per-commit disk syncs for low-latency real-time loops; clean shutdown still syncs.
    pub fsync: bool,
    /// Default durability mode for instances that do not override `persistence` (`Full` by default).
    pub persistence: Persistence,
    /// Default compaction thresholds for `Persistence::Compact` instances.
    pub compact: CompactConfig,
    /// Rotate each instance's `trace.jsonl` to `trace.1.jsonl` when it reaches this many bytes.
    /// `None` disables trace rotation.
    pub max_trace_bytes: Option<u64>,
    /// The most threads that make model calls. Each is started when a call finds none free.
    pub model_threads: usize,
    /// The most threads that run machine commands and other host calls, started the same way.
    pub exec_threads: usize,
    /// Model calls in flight at once (the rest wait in arrival order); `None`: `model_threads`.
    /// `Control::set_model_limit` changes it while running, so a controller outside the runtime
    /// can steer it from the model server's own metrics.
    pub model_inflight: Option<usize>,
    /// Where every model request and response is written, by agent (diagnostics, like a browser's
    /// network log; the command sets it from `AFFORDANCE_CAPTURE_DIR`).
    pub capture_dir: Option<PathBuf>,
    /// Instances restoring at once (replaying a journal or loading an image); the others wait
    /// their turn. Each restore holds its whole journal's working set for a moment, so the boot
    /// peak is the steady heap plus this many of them. `None`: the CPUs this process may use.
    pub restore_concurrency: Option<usize>,
    /// The library apps may import from (the installed views), besides their own directory.
    /// `None`: the views tree `view` is installed in (the nearest directory above it with an
    /// `index.json`). Every app the runtime loads, mounted ones included, is confined to the two.
    pub library: Option<PathBuf>,
    /// Journals, traces and storage; `None` keeps everything in memory.
    pub dir: Option<PathBuf>,
    /// A new run: refused if `dir` holds a run when the runtime takes it (another runtime started
    /// one there after the caller looked). `affordance run` sets it unless it restores.
    pub new_run: bool,
    /// With `dir`, strings of at least this many bytes live in `<dir>/blobs`, mapped from disk
    /// instead of held on the heap (`blobs.rs`).
    pub spill_bytes: usize,
    /// Put each agent's state (its hooks, its log included) in the run's `Report`. A fleet runner
    /// that does not read it turns this off, so a shutdown does not materialize every log at once
    /// (each agent's `snapshot.json` has it).
    pub report_state: bool,
    /// On restore, refuse an agent whose journal no longer replays to the same prompts (instead of
    /// recording `diverged_at` and continuing).
    pub strict_replay: bool,
    /// The deployment layer of every agent's environ.
    pub env: BTreeMap<String, String>,
    /// Environ keys whose values are redacted in traces and in `instance.json`.
    pub secrets: BTreeSet<String>,
    /// Give up after this long (agents keep their journals; `restore` continues them).
    pub max_wall: Option<Duration>,
    /// Keep running while instances are idle (a chat waiting for its user, a server waiting for
    /// requests), until every instance stops, `max_wall`, or `Control::close`. Without it (batch),
    /// the run returns once nothing is in flight and no instance waits on anything.
    pub serve: bool,
    /// Bound on a single executor call.
    pub call_timeout: Duration,
    /// Sees what every instance's calls produce as it arrives: a model's new ids or text, a
    /// command's output. For live views (a frontend, a dashboard); never journaled, so what it
    /// sees changes nothing. Runs on model and machine threads; keep it fast.
    pub observer: Option<Observer>,
    /// The observer wants a model's reply as it is generated. With it, every model call is
    /// streamed; without (`Runtime::observe_traces`), the observer sees trace records and command
    /// output only, and a call goes out as its binding says.
    pub observe_deltas: bool,
    /// Shared provider cooldown coordinator for bindings that declare a `quota_group`.
    /// `None` uses an in-process [`LocalQuotaCoordinator`] (persisting advisory deadlines under
    /// `dir` when set).
    pub quota: Option<Arc<dyn QuotaCoordinator>>,
}

/// What an observer sees of one call (`RuntimeConfig.observer`), as it arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Observed<'a> {
    /// A native model's new ids.
    Ids(&'a [u32]),
    /// A hosted model's new reply text.
    Text(&'a str),
    /// A hosted model's new reasoning text.
    Reasoning(&'a str),
    /// More of a hosted model's tool call (`Delta::Call`): its place in the reply, its id and name
    /// when they arrive, and more of its arguments' JSON text.
    Call {
        /// The call's place among the reply's calls, from 0.
        index: usize,
        /// The call's id, on the piece that carries it.
        id: Option<&'a str>,
        /// The tool's name, on the piece that carries it.
        name: Option<&'a str>,
        /// More of the arguments' JSON text (may be empty).
        arguments: &'a str,
    },
    /// A machine call's new output bytes (a command's stdout and stderr, as it writes them).
    Output(&'a [u8]),
    /// A record of the instance's trace (a render, a reply, a model call's statistics, a finished tool, a handler error), as
    /// written to its `trace.jsonl`, secrets hidden. Its task is 0.
    Trace(&'a J),
}

impl<'a> From<crate::runtime::Delta<'a>> for Observed<'a> {
    fn from(delta: crate::runtime::Delta<'a>) -> Self {
        match delta {
            crate::runtime::Delta::Ids(ids) => Observed::Ids(ids),
            crate::runtime::Delta::Text(text) => Observed::Text(text),
            crate::runtime::Delta::Reasoning(text) => Observed::Reasoning(text),
            crate::runtime::Delta::Call {
                index,
                id,
                name,
                arguments,
            } => Observed::Call {
                index,
                id,
                name,
                arguments,
            },
        }
    }
}

/// A live view of calls: `(instance, task, what arrived)`.
#[derive(Clone)]
pub struct Observer(pub Arc<dyn Fn(&str, u64, Observed<'_>) + Send + Sync>);

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Observer")
    }
}

impl RuntimeConfig {
    /// A run of the app at `view` (entry `Main`) with default threads and limits.
    pub fn new(view: impl Into<PathBuf>) -> Self {
        RuntimeConfig {
            new_run: false,
            view: view.into(),
            entry: "Main".into(),
            workers: 4,
            input_batch: 1,
            long_input_ms: Some(50),
            syncfs: true,
            fsync: true,
            persistence: Persistence::Full,
            compact: CompactConfig::default(),
            max_trace_bytes: Some(16 << 20),
            model_threads: 64,
            exec_threads: 64,
            model_inflight: None,
            capture_dir: None,
            restore_concurrency: None,
            library: None,
            dir: None,
            spill_bytes: super::super::blobs::DEFAULT_MIN_BYTES,
            report_state: true,
            strict_replay: false,
            env: BTreeMap::new(),
            secrets: BTreeSet::new(),
            max_wall: None,
            serve: false,
            call_timeout: Duration::from_secs(3600),
            observer: None,
            observe_deltas: true,
            quota: None,
        }
    }
}

/// One agent to run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceSpec {
    /// The agent's id: its directory name, and how other agents address it.
    pub id: String,
    /// A private render worker for this startup root and its descendants.
    #[serde(default, skip_serializing_if = "is_no")]
    pub dedicated_worker: bool,
    /// The root component's props.
    pub props: J,
    /// The per-agent layer of the environ (over the deployment layer).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The most tokens a reply may generate.
    pub max_new: usize,
    /// Page model calls before the agent stops (`max_turns`); `None`: no limit.
    #[serde(default)]
    pub max_turns: Option<u64>,
    /// The deployment's machines bound to this agent, by role; `None`: all of them.
    #[serde(default)]
    pub machines: Option<Vec<String>>,
    /// The platform APIs this agent may call (`send`, `store.*`; a trailing `*` matches a prefix);
    /// `None`: all. Machines are bound by `machines`, not here. Children inherit their parent's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    /// The instances this agent may `harness.inspect`, by id prefix (`"*"` or `""`: any). None by
    /// default, never implied by `capabilities`, and not inherited by children: a copy of another
    /// instance's state holds its secrets too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inspect: Vec<String>,
    /// `false`: no instance may inspect this one (nor its children).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub inspectable: bool,
    /// The hard prompt ceiling (see `InstanceConfig::max_prompt`); children inherit it.
    #[serde(default)]
    pub max_prompt: Option<usize>,
    /// Data-parallel rank to pin to; `None`: a stable hash of the id.
    #[serde(default)]
    pub rank: Option<usize>,
    /// The seed of `Math.random` and `harness.random`.
    #[serde(default)]
    pub seed: u64,
    /// Its app (a .tsx file); `None`: the runtime's `view`.
    #[serde(default)]
    pub app: Option<String>,
    /// The app's entry component; `None`: the runtime's `entry`.
    #[serde(default)]
    pub entry: Option<String>,
    /// A child's mount under its key (`Command::Mount::mount`), recorded in its `instance.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<u64>,
    /// The model binding it takes turns on; `null`: none (it only reacts, e.g. a root app).
    #[serde(default = "default_model")]
    pub model: Option<String>,
    /// Durability mode override for this instance (`None` inherits the runtime default or parent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistence: Option<Persistence>,
    /// Compaction thresholds override for `Persistence::Compact` instances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact: Option<CompactConfig>,
}

pub(super) fn default_model() -> Option<String> {
    Some("default".into())
}
pub(super) fn yes() -> bool {
    true
}
pub(super) fn is_yes(b: &bool) -> bool {
    *b
}
pub(super) fn is_no(b: &bool) -> bool {
    !*b
}

impl InstanceSpec {
    /// An agent `id` with root props `props` and default limits.
    pub fn new(id: &str, props: J) -> Self {
        InstanceSpec {
            id: id.into(),
            dedicated_worker: false,
            props,
            env: BTreeMap::new(),
            max_new: 2048,
            max_turns: None,
            max_prompt: None,
            machines: None,
            capabilities: None,
            inspect: vec![],
            inspectable: true,
            rank: None,
            seed: 1,
            app: None,
            entry: None,
            mount: None,
            model: default_model(),
            persistence: None,
            compact: None,
        }
    }

    /// Whether this agent may call the platform API `name` (`send`, `store.put`, ...).
    pub fn allows(&self, name: &str) -> bool {
        self.capabilities.as_ref().is_none_or(|caps| {
            caps.iter()
                .any(|c| c == name || c.strip_suffix('*').is_some_and(|p| name.starts_with(p)))
        })
    }

    /// Whether this agent may inspect instance `target`.
    pub fn may_inspect(&self, target: &str) -> bool {
        self.inspect.iter().any(|p| target.starts_with(p.trim_end_matches('*')))
    }
}
