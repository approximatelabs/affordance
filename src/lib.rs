//! Affordance renders state into exact token ids for a model, as a web browser renders a page
//! into pixels for a person.
//!
//! An app is a TSX view of its state ([`View`]). Rendering lays it out against a token budget
//! and produces the prompt's token ids and spans ([`Rendered`]): which ids are text, which are
//! the actions (`<aff>`) still visible after layout, and which handler each action runs. A reply
//! names an action; [`View::act`] runs its handler and returns the next state.
//!
//! The [`runtime`] runs many apps as agents: an event loop per instance, model and machine
//! bindings, a journal per agent that replays it exactly, and recovery images.
//!
//! ```no_run
//! use affordance::{View, emit::{Encoder, RunCache}, value::state};
//! use serde_json::json;
//!
//! let encoder = Encoder::from_file("tokenizer.json")?;
//! let view = View::load("views/demo/hello.tsx".as_ref(), "Hello", &encoder)?;
//! let now = chrono::Utc::now().naive_utc();
//! let rendered = view.render(&encoder, state(&json!({"name": "world"})), &mut RunCache::new(true), now)?;
//! println!("{:?}", rendered.ids);
//! # Ok::<(), String>(())
//! ```
//!
//! The language is specified in `spec/LANGUAGE.md`, the runtime in `spec/HARNESS.md`.
//!
//! # What this crate is
//!
//! Affordance is first a command, `affordance`, that runs apps written in TSX: most users never
//! write Rust. This library is for embedding the engine in another program. The supported
//! surface is small: [`View`] and [`emit::Encoder`] to render, and [`runtime`] ([`runtime::Runtime`],
//! [`runtime::RuntimeConfig`], [`runtime::Model`], [`runtime::Executor`]) to run agents with your
//! own model servers and machines. Benchmarks also use [`profile`]; [`scenario`] and [`lint`] are
//! the engines of `affordance test` and `affordance lint`. Before 1.0 the Rust API is not stable.
//! What is: the language and runtime specs, and the journal contract a run pins.
//!
//! Depend on this crate alone. It re-exports its API from `affordance-vm`, `affordance-runtime` and
//! `affordance-library`, whose own paths may change in any release.

#[doc(inline)]
pub use affordance_runtime::{connectors, runtime, scenario};
#[doc(inline)]
pub use affordance_vm::{
    Acted, ActedBatch, EMPTY_CONVERSATION_ERROR, EffectAction, Evaluated, Prepared, PreparedHandler, Rendered,
    TOOLS_SCHEMA_ERROR, View, chat_render, console, effects, emit, error_message, is_harness_callback, lint, media,
    media_kinds, profile, publisher_controls, reply, reply_pattern, sha256_hex, state_from_json, state_from_json_exact,
    value,
};

/// The TSX library bundled into the crate (`views/`): template apps, hooks and strategies.
pub mod library {
    #[doc(inline)]
    pub use affordance_library::{bundled, default_tokenizer, for_app, model_module};
}
