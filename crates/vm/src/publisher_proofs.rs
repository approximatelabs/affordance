//! Kani proof for where a scan of a text goes on when the text has grown (`settled_place`; run with `cargo kani`,
//! ordinary builds ignore this module). It covers every text of up to `MAX_LEN` bytes, any distance to stay before its
//! end, any place that an earlier scan went on from, and up to `MAX_TOKENS` tokens from each of the two passes.

use super::{settled_place, token_over};

const MAX_LEN: usize = 8;
const MAX_TOKENS: usize = 2;

type Tokens = [(usize, usize); MAX_TOKENS];

/// Whether a character starts at `at`, or the text ends there.
fn parts(text: &[u8], at: usize) -> bool {
    at == text.len() || text[at] & 0xC0 != 0x80
}

/// What one pass came upon after `start`: tokens in order, none over another, each of whole characters. (Those
/// that are left out of an array of fixed length are empty, at the end of the text.)
fn any_tokens(text: &[u8], start: usize) -> Tokens {
    let tokens: Tokens = kani::any();
    let mut last = start;
    for (from, to) in tokens {
        kani::assume(last <= from && from <= to && to <= text.len());
        kani::assume(from < to || from == text.len());
        kani::assume(parts(text, from) && parts(text, to));
        last = to;
    }
    tokens
}

/// The place is at least `ahead` bytes before the end of the text, unless an earlier scan had come further; it is where
/// a character starts; and it is inside no token of either pass.
#[kani::proof]
#[kani::unwind(10)]
fn a_scan_goes_on_from_between_characters_and_outside_every_token() {
    let bytes: [u8; MAX_LEN] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= MAX_LEN);
    let text = &bytes[..len];
    let (ahead, start): (usize, usize) = (kani::any(), kani::any());
    kani::assume(start <= len && parts(text, start));
    kani::assume(parts(text, 0));
    let passes = [any_tokens(text, start), any_tokens(text, start)];
    let over = |at: usize| passes.iter().find_map(|tokens| token_over(tokens, |token| *token, at));

    let at = settled_place(text, ahead, start, over);

    assert!(start <= at && at <= len);
    assert!(at == start || at <= len.saturating_sub(ahead));
    assert!(parts(text, at));
    for (from, to) in passes.into_iter().flatten() {
        assert!(at <= from || to <= at);
    }
}
