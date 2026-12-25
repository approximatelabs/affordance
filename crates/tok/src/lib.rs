//! Tokenizers. A `tokenizer.json` is read, and texts are encoded and tokens decoded with it exactly as the
//! `tokenizers` crate does.
//!
//! ```
//! let file = r#"{"model": {"type": "BPE", "vocab": {"a": 0, "b": 1, "ab": 2}, "merges": [["a", "b"]]}}"#;
//! let tokenizer = affordance_tok::Tokenizer::from_json(file).unwrap();
//! assert_eq!(tokenizer.encode("aab", true, false).unwrap(), [0, 2]);
//! ```
//!
//! A tokenizer and a text may come from anyone. What cannot be read or encoded is an error ([`EncodeError`]),
//! and only the vector instructions that [`onig`] searches with need `unsafe` code.
#![deny(unsafe_code)]

mod added;
mod bpe;
mod cache;
mod charsmap;
mod clusters;
mod config;
mod decode;
mod fast;
mod file;
mod flow;
mod json;
mod model;
mod norm;
pub mod onig;
mod split;
mod strings;
mod unicode;
mod unicode_data;
mod vocab;

pub use added::{Added, AddedMatch, AddedSearch, Reading, Resume, Upon};
pub use config::Pattern;
use config::{Decoder, Normalizer, PostProcessor, Scheme};
use flow::Stage;
pub use model::byte_char;
use model::{Kind, Model};
use onig::MatchError;
use split::Cut;
use std::sync::{Arc, OnceLock};
pub use strings::{Found, Strings};
pub use unicode::is_word;

/// Why a text has no ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// It has 2 GiB or more, or becomes that long on its way to the model.
    TextTooLong { len: usize },
    /// A pattern of the tokenizer has more ways to match a place of it than are tried.
    BacktrackLimit(MatchError),
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            EncodeError::TextTooLong { len } => {
                write!(
                    f,
                    "a text of {len} bytes is too long to encode: it has to be shorter than 2 GiB"
                )
            }
            EncodeError::BacktrackLimit(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for EncodeError {}

impl From<MatchError> for EncodeError {
    fn from(e: MatchError) -> EncodeError {
        EncodeError::BacktrackLimit(e)
    }
}

impl From<EncodeError> for String {
    fn from(e: EncodeError) -> String {
        e.to_string()
    }
}

/// What a BPE model says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BpeInfo {
    /// A piece that is a token is that token, whether or not merges make it.
    pub ignore_merges: bool,
    /// An unknown character becomes the tokens of its bytes.
    pub byte_fallback: bool,
}

/// A loaded `tokenizer.json`.
#[derive(Clone, Debug)]
pub struct Tokenizer {
    added: added::Table,
    normalizer: Option<Arc<Normalizer>>,
    stages: Vec<Stage>,
    /// Whether the pre-tokenizer cuts ASCII punctuation from words.
    cuts_punctuation: bool,
    model: Model,
    /// For each post-processor that takes white space off the ranges of tokens, whether a space was put
    /// before the text.
    trims: Vec<bool>,
    adds_tokens: bool,
    decoder: Option<Decoder>,
    /// How to encode without going step by step.
    plan: fast::Plan,
    /// The bytes of each id, for a byte-level decoder.
    bytes: OnceLock<Option<decode::Bytes>>,
}

/// Ids, and the range of the text that each covers.
pub type Offsets = (Vec<u32>, Vec<(usize, usize)>);

fn offsets(tokens: model::Tokens) -> Offsets {
    let ranges = tokens.ranges.iter().map(|r| (r.0 as usize, r.1 as usize));
    (tokens.ids, ranges.collect())
}

impl Tokenizer {
    /// Read a `tokenizer.json`. That it asks for texts to be cut or padded to a length does not matter here,
    /// and neither do the special tokens that its post-processor adds.
    pub fn from_json(json: &str) -> Result<Tokenizer, String> {
        let file = file::parse(json)?;
        let (mut stages, mut trims) = (Vec::new(), Vec::new());
        let cuts_punctuation = file.pre_tokenizer.as_ref().is_some_and(|p| p.cuts_punctuation());
        if let Some(p) = file.pre_tokenizer {
            flow::stages(p, &mut stages)?;
        }
        let adds_tokens = file.post_processor.as_ref().is_some_and(PostProcessor::adds_tokens);
        if let Some(p) = file.post_processor {
            p.trims(&mut trims);
        }
        let normalizer = file.normalizer.filter(|n| !n.is_empty()).map(Arc::new);
        let added = added::Table::new(file.added_tokens, &file.model.vocab, normalizer.as_ref())?;
        let plan = fast::Plan::new(&file.model, normalizer.as_deref(), &stages);
        Ok(Tokenizer {
            added,
            normalizer,
            stages,
            cuts_punctuation,
            model: file.model,
            trims,
            adds_tokens,
            decoder: file.decoder,
            plan,
            bytes: OnceLock::new(),
        })
    }

    /// This tokenizer with another normalizer: one that makes text lower case, or none.
    #[doc(hidden)]
    pub fn with_lowercase(&self, lowercase: bool) -> Result<Tokenizer, EncodeError> {
        let normalizer = lowercase.then(|| Arc::new(Normalizer::Lowercase));
        let mut added = added::Table::new(self.added.tokens.clone(), &self.model.vocab, normalizer.as_ref())?;
        added.set_controls(&self.added.controls());
        Ok(Tokenizer {
            plan: fast::Plan::new(&self.model, normalizer.as_deref(), &self.stages),
            added,
            normalizer,
            bytes: OnceLock::new(),
            ..self.clone()
        })
    }

    /// The ids of a text. `first`: it starts the whole text, which matters to a Metaspace that puts its mark
    /// only there. `safe`: no control token is found in it ([`Tokenizer::set_controls`]) or built from its
    /// pieces ([`Tokenizer::restrict`]).
    pub fn encode(&self, text: &str, first: bool, safe: bool) -> Result<Vec<u32>, EncodeError> {
        match fast::run(self, text, first, safe, false)? {
            Some((ids, _)) => Ok(ids),
            None => self.encode_steps(text, first, safe),
        }
    }

    /// How many ids [`Tokenizer::encode`] gives.
    pub fn count(&self, text: &str, first: bool, safe: bool) -> Result<usize, EncodeError> {
        match fast::run(self, text, first, safe, true)? {
            Some((_, count)) => Ok(count),
            None => Ok(self.encode_steps(text, first, safe)?.len()),
        }
    }

    /// [`Tokenizer::encode`], one step of the pipeline after another.
    pub fn encode_steps(&self, text: &str, first: bool, safe: bool) -> Result<Vec<u32>, EncodeError> {
        Ok(flow::run(self, text, first, safe, false, false)?.ids)
    }

    /// Whether the file has a post-processor that adds special tokens to a text. Nothing here adds them.
    pub fn adds_tokens(&self) -> bool {
        self.adds_tokens
    }

    /// Whether texts go one of the quick ways.
    pub fn is_quick(&self) -> bool {
        self.plan.is_quick()
    }

    /// [`Tokenizer::encode`], and the range of the text that each id covers.
    pub fn encode_offsets(&self, text: &str, first: bool, safe: bool) -> Result<Offsets, EncodeError> {
        Ok(offsets(flow::run(self, text, first, safe, false, true)?))
    }

    /// [`Tokenizer::encode_offsets`] for a text that lies between two added tokens of a longer one
    /// ([`AddedSearch::boundaries`]). Alone it can hold a token that is part of a word in the longer text, and
    /// that is not read here.
    pub fn encode_between(&self, text: &str, first: bool, safe: bool) -> Result<Offsets, EncodeError> {
        Ok(offsets(flow::run(self, text, first, safe, true, true)?))
    }

    /// The text that ids stand for. One that the tokenizer does not know is left out.
    pub fn decode(&self, ids: &[u32]) -> Result<String, EncodeError> {
        let texts = ids.iter().filter_map(|&id| self.token(id));
        match &self.decoder {
            None => Ok(texts.collect::<Vec<_>>().join(" ")),
            Some(Decoder::ByteLevel) => {
                let bytes = match self.bytes_table() {
                    Some(table) => table.decode(ids),
                    None => texts.fold(Vec::new(), |mut bytes, text| {
                        decode::push_bytes(text, &mut bytes);
                        bytes
                    }),
                };
                Ok(decode::text_of(bytes))
            }
            Some(decoder) => Ok(decoder.run(texts.map(str::to_string).collect())?.concat()),
        }
    }

    /// The bytes that an id stands for wherever it is, when every id has such bytes ([`Tokenizer::decode`]). An
    /// id that the tokenizer does not know has none.
    pub fn token_bytes(&self, id: u32) -> Option<&[u8]> {
        self.bytes_table()?.of_id(id)
    }

    fn bytes_table(&self) -> Option<&decode::Bytes> {
        match self.decoder {
            Some(Decoder::ByteLevel) => self.bytes.get_or_init(|| decode::Bytes::of(self)).as_ref(),
            _ => None,
        }
    }

    /// Whether each token stands for the same bytes wherever it is ([`Tokenizer::decode`]).
    pub fn decodes_bytes(&self) -> bool {
        matches!(self.decoder, Some(Decoder::ByteLevel))
    }

    /// The text of a token, as the decoder reads it.
    pub fn token(&self, id: u32) -> Option<&str> {
        self.added
            .form(id)
            .or_else(|| self.model.vocab.entry_of(id).map(|e| self.model.vocab.name(e)))
    }

    /// The id of the token with this text, added or of the model.
    pub fn token_id(&self, text: &str) -> Option<u32> {
        self.model_token_id(text).or_else(|| self.added.id_beyond(text))
    }

    /// The id of the model's token with this text.
    pub fn model_token_id(&self, text: &str) -> Option<u32> {
        self.model.vocab.find(text).map(|e| self.model.vocab.id_of(e))
    }

    /// The added tokens in order of their ids.
    pub fn added(&self) -> &[Added] {
        &self.added.tokens
    }

    /// How the added tokens are found in a text, together with `more`: control tokens that it is to find in a text as
    /// it is, like those that are not `normalized`.
    pub fn added_search(&self, more: &[Added]) -> AddedSearch {
        self.added.search_with(more)
    }

    /// Whether a text can get other ids at the start of the whole text than after it: a mark is put before it only
    /// there.
    pub fn marks_start(&self) -> bool {
        let first = |stage: &Stage| {
            matches!(
                stage,
                Stage::Marks {
                    scheme: Scheme::First,
                    ..
                }
            )
        };
        self.stages.iter().any(first)
    }

    /// Whether a text is changed before it is cut into pieces. Without that, the added tokens that are looked for
    /// in normalized text are found in a text as it is, like the others.
    pub fn normalizes(&self) -> bool {
        self.normalizer.is_some()
    }

    /// The tokens of the model, with their ids.
    pub fn pieces(&self) -> impl Iterator<Item = (u32, &str)> {
        let vocab = &self.model.vocab;
        (0..vocab.len() as u32).map(|e| (vocab.id_of(e), vocab.name(e)))
    }

    /// Nothing when the model is not a BPE.
    pub fn bpe(&self) -> Option<BpeInfo> {
        match &self.model.kind {
            Kind::Bpe(bpe) => Some(BpeInfo {
                ignore_merges: bpe.ignore_merges,
                byte_fallback: bpe.byte_fallback,
            }),
            _ => None,
        }
    }

    /// The model's token for what it does not know.
    pub fn unknown(&self) -> Option<&str> {
        self.model.unk_token.as_deref()
    }

    /// What the pre-tokenizer cuts at.
    pub fn cut_patterns(&self) -> impl Iterator<Item = &Pattern> {
        self.stages.iter().filter_map(|stage| match stage {
            Stage::Cut(Cut::Pattern { find, .. }) => Some(&find.pattern),
            _ => None,
        })
    }

    /// Whether the pre-tokenizer cuts ASCII punctuation from words, so that `<think>` comes to the model in parts.
    pub fn cuts_punctuation(&self) -> bool {
        self.cuts_punctuation
    }

    /// Have safe text read the added tokens with these ids as text. Special ones it always does.
    pub fn set_controls(&mut self, ids: &[u32]) {
        self.added.set_controls(ids);
    }

    /// Keep safe text from building tokens out of its pieces. For BPE the model does not find those in
    /// `no_lookup`, no merge uses one or makes one of either list, and an unknown token in `no_lookup` is left
    /// out. For Unigram those in `no_build` score as low as nothing else does. Returns whether that changes
    /// anything.
    pub fn restrict(&mut self, no_lookup: &[u32], no_build: &[u32]) -> bool {
        self.plan.renew();
        self.model.restrict(no_lookup, no_build)
    }

    /// Whether [`Tokenizer::restrict`] changed anything: safe text may then get other ids than the same text
    /// gets otherwise.
    pub fn is_restricted(&self) -> bool {
        self.model.is_restricted()
    }
}

/// Marker type for `FastTokenizer::with_normalizer`.
#[doc(hidden)]
pub mod normalizers {
    pub mod utils {
        pub struct Lowercase;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters and `<|end|>`, cut with a pattern.
    fn cut_with(pattern: &str, quick: bool) -> Tokenizer {
        let normalizer = if quick { "null" } else { r#"{"type": "Lowercase"}"# };
        let file = format!(
            r#"{{"added_tokens": [{{"id": 5, "content": "<|end|>", "special": true, "single_word": false,
                "lstrip": false, "rstrip": false, "normalized": false}}],
            "normalizer": {normalizer},
            "pre_tokenizer": {{"type": "Sequence", "pretokenizers": [
                {{"type": "Split", "pattern": {{"Regex": "{pattern}"}}, "behavior": "Isolated", "invert": false}},
                {{"type": "ByteLevel", "add_prefix_space": false, "use_regex": false}}]}},
            "decoder": {{"type": "ByteLevel"}},
            "model": {{"vocab": {{"a": 0, "b": 1, "0": 2, "aa": 3, "Ġ": 4}}, "merges": ["a a"]}}}}"#
        );
        let tok = Tokenizer::from_json(&file).unwrap();
        assert_eq!(tok.is_quick(), quick);
        tok
    }

    #[test]
    fn a_text_with_too_many_ways_to_match_is_an_error_and_the_next_text_is_not() {
        for quick in [true, false] {
            let tok = cut_with("(?:ab?|[a-z])*0|[^0]", quick);
            let hard = "a".repeat(64);
            let error = match quick {
                true => tok.encode(&hard, true, false).unwrap_err(),
                false => tok.encode_offsets(&hard, true, false).unwrap_err(),
            };
            assert!(matches!(error, EncodeError::BacktrackLimit(_)), "{error}");
            assert!(error.to_string().contains("(?:ab?|[a-z])*0|[^0]"), "{error}");
            assert_eq!(tok.encode("a0b<|end|>a", true, false).unwrap(), [0, 2, 1, 5, 0]);
            assert_eq!(tok.count("a0b<|end|>a", true, false).unwrap(), 5);
        }
    }

    #[test]
    fn a_tokenizer_with_another_normalizer_keeps_its_controls() {
        let mut tok = cut_with("a+|.", true);
        tok.set_controls(&[1]);
        let lower = tok.with_lowercase(true).unwrap();
        assert!(lower.normalizes() && !lower.with_lowercase(false).unwrap().normalizes());
        assert_eq!(lower.encode("AAB<|end|>", true, false).unwrap(), [3, 1, 5]);
        assert_eq!(lower.decode(&[3, 1, 5]).unwrap(), "aab<|end|>");
        assert!(!lower.encode("AAB<|end|>", true, true).unwrap().contains(&5));
    }
}
