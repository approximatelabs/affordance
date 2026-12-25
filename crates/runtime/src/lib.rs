//! Affordance's agent runtime: many TSX apps run as agents in one process ([`runtime`]), the hosts'
//! integrations ([`connectors`]) and scripted tests of an app ([`scenario`]).
//!
//! Use it through the `affordance` crate, whose API this is a part of.

pub mod connectors;
pub mod runtime;
pub mod scenario;

// For the `affordance` command, which is another package; no part of the API.
#[cfg(feature = "http")]
#[doc(hidden)]
pub mod hyper_io;
#[cfg(feature = "http")]
mod url;
#[doc(hidden)]
pub mod yaml;

// The engine's modules under the names the runtime's own files use (`crate::value`, ..).
use affordance_vm::internal::{heap, interp, jsvalue, microtasks, observe};
use affordance_vm::{
    Prepared, Rendered, View, console, effects, emit, error_message, is_harness_callback, media, profile, reply,
    sha256_hex, value,
};

// The crate's own tests allocate with mimalloc (a test-only dependency: Cargo.toml says why).
// The crate sets no allocator.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
