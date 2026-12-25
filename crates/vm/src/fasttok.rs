//! The tokenizer as an `Encoder` holds it: an `affordance_tok::Tokenizer`, shared by the fields that read
//! control tokens as such and as text, with the methods of the `tokenizers` crate's `Tokenizer` that programs
//! call on those fields.

use affordance_tok::{Added, EncodeError, Tokenizer, normalizers::utils::Lowercase};
use std::collections::HashMap;
use std::sync::Arc;

/// A loaded `tokenizer.json`. A clone shares its tables.
#[derive(Clone, Debug)]
pub struct FastTokenizer {
    tok: Arc<Tokenizer>,
    /// Control tokens in a text are text.
    safe: bool,
}

/// The ids of a text, each with the range of the text it covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Encoding {
    ids: Vec<u32>,
    offsets: Vec<(usize, usize)>,
}

impl Encoding {
    /// The ids.
    pub fn get_ids(&self) -> &[u32] {
        &self.ids
    }

    /// The range of the text that each id covers, in bytes. `encode_fast` finds none.
    pub fn get_offsets(&self) -> &[(usize, usize)] {
        &self.offsets
    }
}

impl FastTokenizer {
    pub(crate) fn new(tok: Arc<Tokenizer>, safe: bool) -> FastTokenizer {
        FastTokenizer { tok, safe }
    }

    /// The tokenizer itself.
    pub(crate) fn inner(&self) -> &Tokenizer {
        &self.tok
    }

    /// The ids of a text that starts the prompt, with their ranges. A tokenizer whose post-processor adds
    /// tokens to a text cannot be asked for them (`add_special_tokens`): a prompt has what its app writes.
    pub fn encode(&self, text: impl AsRef<str>, add_special_tokens: bool) -> Result<Encoding, EncodeFailed> {
        self.adds(add_special_tokens)?;
        let (ids, offsets) = self.tok.encode_offsets(text.as_ref(), true, self.safe)?;
        Ok(Encoding { ids, offsets })
    }

    /// `encode` without the ranges.
    pub fn encode_fast(&self, text: impl AsRef<str>, add_special_tokens: bool) -> Result<Encoding, EncodeFailed> {
        self.adds(add_special_tokens)?;
        Ok(Encoding {
            ids: self.tok.encode(text.as_ref(), true, self.safe)?,
            offsets: vec![],
        })
    }

    fn adds(&self, wanted: bool) -> Result<(), EncodeFailed> {
        if wanted && self.tok.adds_tokens() {
            return Err(EncodeFailed::AddsTokens);
        }
        Ok(())
    }

    /// The text that ids stand for, without the special tokens among them when `skip_special_tokens`.
    pub fn decode(&self, ids: &[u32], skip_special_tokens: bool) -> Result<String, EncodeFailed> {
        if !skip_special_tokens {
            return Ok(self.tok.decode(ids)?);
        }
        let added = self.tok.added();
        let is_special = |id: u32| {
            let at = added.binary_search_by_key(&id, |t| t.id);
            at.is_ok_and(|at| added[at].special)
        };
        let ids: Vec<u32> = ids.iter().copied().filter(|&id| !is_special(id)).collect();
        Ok(self.tok.decode(&ids)?)
    }

    /// The text of a token.
    pub fn id_to_token(&self, id: u32) -> Option<String> {
        self.tok.token(id).map(str::to_string)
    }

    /// The id of the token with this text.
    pub fn token_to_id(&self, token: &str) -> Option<u32> {
        self.tok.token_id(token)
    }

    /// The model's tokens, and the added ones too when `with_added_tokens`, with their ids.
    pub fn get_vocab(&self, with_added_tokens: bool) -> HashMap<String, u32> {
        let mut all: HashMap<_, _> = self.tok.pieces().map(|(id, text)| (text.to_string(), id)).collect();
        if with_added_tokens {
            all.extend(self.tok.added().iter().map(|t| (t.content.clone(), t.id)));
        }
        all
    }

    /// The added tokens by id.
    pub fn get_added_tokens_decoder(&self) -> HashMap<u32, Added> {
        self.tok.added().iter().map(|t| (t.id, t.clone())).collect()
    }

    /// Change what is done to a text before it is cut into pieces: made lower case, or nothing.
    pub fn with_normalizer(&mut self, normalizer: Option<Lowercase>) -> Result<&mut Self, EncodeFailed> {
        self.tok = Arc::new(self.tok.with_lowercase(normalizer.is_some())?);
        Ok(self)
    }
}

/// Why a tokenizer gave no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeFailed {
    /// The text cannot be encoded, or a token's text cannot be decoded.
    Text(EncodeError),
    /// The post-processor's tokens were asked for.
    AddsTokens,
}

impl From<EncodeError> for EncodeFailed {
    fn from(e: EncodeError) -> EncodeFailed {
        EncodeFailed::Text(e)
    }
}

impl std::fmt::Display for EncodeFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EncodeFailed::Text(e) => e.fmt(f),
            EncodeFailed::AddsTokens => f.write_str(
                "the special tokens that this tokenizer's post-processor adds to a text are not added here: \
                 encode with `add_special_tokens: false` and write them in the text",
            ),
        }
    }
}

impl std::error::Error for EncodeFailed {}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokenizer(post_processor: &str) -> FastTokenizer {
        let file = format!(
            r#"{{"added_tokens": [{{"id": 0, "content": "<s>", "special": true, "single_word": false,
                "lstrip": false, "rstrip": false, "normalized": false}}],
            "post_processor": {post_processor}, "decoder": {{"type": "Fuse"}},
            "model": {{"type": "BPE", "vocab": {{"<s>": 0, "a": 1, "b": 2, "ab": 3}}, "merges": ["a b"]}}}}"#
        );
        FastTokenizer::new(Arc::new(Tokenizer::from_json(&file).unwrap()), false)
    }

    #[test]
    fn a_text_and_its_ids_stand_for_each_other() {
        let tok = tokenizer("null");
        let encoding = tok.encode("ab<s>a", true).unwrap();
        assert_eq!(encoding.get_ids(), [3, 0, 1]);
        assert_eq!(encoding.get_offsets(), [(0, 2), (2, 5), (5, 6)]);
        assert_eq!(tok.encode_fast("ab<s>a", false).unwrap().get_ids(), [3, 0, 1]);
        assert_eq!(tok.decode(&[3, 0, 1], false).unwrap(), "ab<s>a");
        assert_eq!(tok.decode(&[3, 0, 1], true).unwrap(), "aba");
        assert_eq!(
            (tok.token_to_id("<s>"), tok.id_to_token(3)),
            (Some(0), Some("ab".into()))
        );
        assert_eq!(tok.get_vocab(true).len(), 4);
    }

    #[test]
    fn tokens_that_a_post_processor_would_add_are_refused() {
        let adds = tokenizer(r#"{"type": "TemplateProcessing", "single": [], "pair": [], "special_tokens": {}}"#);
        assert_eq!(adds.encode("a", true), Err(EncodeFailed::AddsTokens));
        assert_eq!(adds.encode_fast("a", true), Err(EncodeFailed::AddsTokens));
        assert_eq!(adds.encode("a", false).unwrap().get_ids(), [1]);
    }
}
