//! The small byte tokenizer the library's unit tests use too.
#![allow(dead_code)] // Each integration-test binary uses a different subset of the fixture.
use affordance::emit::Encoder;
pub use affordance_test_support::tokenizer as path;

pub fn encoder() -> Encoder {
    Encoder::from_file(path().to_str().unwrap()).unwrap()
}
