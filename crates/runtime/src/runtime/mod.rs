//! The runtime: the "browser" that runs apps (views) as tabs, each running copy an instance.
//!
//! - [`instance`]: one instance as a deterministic state machine with no I/O (journaled inputs in,
//!   commands out). Replaying its journal reproduces it exactly.
//! - [`host`]: the runtime of many instances: a shared tokenizer, render workers, the model client,
//!   primitives (`exec`, `send`, `wait`, `store.*`), the app-scoped environ, journals and traces.
//!
//! See `docs/RUNTIME.md` for the app contract and the primitives.
pub mod blobs;
pub mod cancel;
pub mod instance;

pub use instance::{Command, GenOptions, Input, Instance, InstanceConfig, Metrics, Persistence};
pub mod exec;
pub mod host;
pub mod http;
pub mod inspect;
pub mod layout;
pub mod model;
mod model_config;
pub mod store;

pub use blobs::GcStats;
pub use cancel::CancelToken;
pub use exec::{CallContext, Client, CommandMachine, Exec, Executor, Output, PersistentCommandMachine, Target};
pub use host::{
    CompactConfig, Control, Delivery, Ended, InstanceReport, InstanceSpec, LocalQuotaCoordinator, Observed, Observer,
    PostOptions, QuotaAdmission, QuotaCoordinator, QuotaLease, QuotaOutcome, QuotaStatus, Report, Runtime,
    RuntimeConfig,
};
pub use model::{
    Api, AttemptHook, AttemptMeta, AttemptPhase, CallId, Chat, Completions, Credentials, Delta, FailureCode, FnModel,
    GenReply, GenRequest, LimitField, Model, ModelErrorEvidence, Sessions, Sglang, Window,
};

mod checkpoint;
mod jsonl;
mod pool;
