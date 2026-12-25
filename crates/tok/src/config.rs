//! The parts of a `tokenizer.json` around the model, as the file writes them.

use super::charsmap::Charsmap;
use super::json::Value;
use super::split::Find;

/// What to look for: a text, or a regular expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    String(String),
    Regex(String),
}

impl Pattern {
    fn read(v: &Value) -> Result<Pattern, String> {
        match v {
            Value::Object(all) if all.len() == 1 => match &*all[0].0 {
                "String" => all[0].1.text().map(Pattern::String),
                "Regex" => all[0].1.text().map(Pattern::Regex),
                other => Err(format!("unknown kind of pattern {other:?}")),
            },
            _ => Err("expected a String or a Regex".into()),
        }
    }
}

fn find(v: &Value) -> Result<Find, String> {
    Pattern::read(v)?.try_into()
}

/// The kind of a step.
fn kind(v: &Value) -> Result<String, String> {
    v.need("type", Value::text)
}

fn unknown<T>(kind: &str) -> Result<T, String> {
    Err(format!("the type {kind:?} is not supported"))
}

#[derive(Clone, Debug)]
pub enum Normalizer {
    Sequence {
        normalizers: Vec<Normalizer>,
    },
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
    Lowercase,
    StripAccents,
    Nmt,
    ByteLevel,
    Strip {
        strip_left: bool,
        strip_right: bool,
    },
    Prepend {
        prepend: String,
    },
    Replace {
        pattern: Find,
        content: String,
    },
    Bert {
        clean_text: bool,
        handle_chinese_chars: bool,
        strip_accents: Option<bool>,
        lowercase: bool,
    },
    Precompiled(Charsmap),
}

impl Normalizer {
    pub fn read(v: &Value) -> Result<Normalizer, String> {
        let kind = kind(v)?;
        Ok(match &*kind {
            "Sequence" => Normalizer::Sequence {
                normalizers: v.need("normalizers", |v| v.list(Normalizer::read))?,
            },
            "NFC" => Normalizer::Nfc,
            "NFD" => Normalizer::Nfd,
            "NFKC" => Normalizer::Nfkc,
            "NFKD" => Normalizer::Nfkd,
            "Lowercase" => Normalizer::Lowercase,
            "StripAccents" => Normalizer::StripAccents,
            "Nmt" => Normalizer::Nmt,
            "ByteLevel" => Normalizer::ByteLevel,
            "Strip" => Normalizer::Strip {
                strip_left: v.need("strip_left", Value::flag)?,
                strip_right: v.need("strip_right", Value::flag)?,
            },
            "Prepend" => Normalizer::Prepend {
                prepend: v.need("prepend", Value::text)?,
            },
            "Replace" => Normalizer::Replace {
                pattern: v.need("pattern", find)?,
                content: v.need("content", Value::text)?,
            },
            "BertNormalizer" => Normalizer::Bert {
                clean_text: v.need("clean_text", Value::flag)?,
                handle_chinese_chars: v.need("handle_chinese_chars", Value::flag)?,
                strip_accents: v.may("strip_accents", Value::flag)?,
                lowercase: v.need("lowercase", Value::flag)?,
            },
            "Precompiled" => Normalizer::Precompiled(Charsmap::read(&v.need("precompiled_charsmap", Value::text)?)?),
            _ => return unknown(&kind),
        })
    }
}

/// What happens to the text a split found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Behavior {
    Removed,
    #[default]
    Isolated,
    MergedWithPrevious,
    MergedWithNext,
    Contiguous,
}

impl Behavior {
    fn read(v: &Value) -> Result<Behavior, String> {
        Ok(match &*v.text()? {
            "Removed" => Behavior::Removed,
            "Isolated" => Behavior::Isolated,
            "MergedWithPrevious" => Behavior::MergedWithPrevious,
            "MergedWithNext" => Behavior::MergedWithNext,
            "Contiguous" => Behavior::Contiguous,
            other => return Err(format!("unknown behavior {other:?}")),
        })
    }
}

/// When Metaspace puts its mark before a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scheme {
    #[default]
    Always,
    /// Only before what starts the whole text.
    First,
    Never,
}

/// Metaspace, the pre-tokenizer and the decoder.
#[derive(Clone, Debug)]
pub struct Metaspace {
    pub mark: char,
    pub scheme: Scheme,
    /// Whether the text is cut before each mark.
    pub split: bool,
}

impl Metaspace {
    fn read(v: &Value) -> Result<Metaspace, String> {
        let scheme = |v: &Value| match &*v.text()? {
            "always" => Ok(Scheme::Always),
            "first" => Ok(Scheme::First),
            "never" => Ok(Scheme::Never),
            other => Err(format!("unknown scheme {other:?}")),
        };
        let scheme = given(v, "prepend_scheme", scheme)?.unwrap_or_default();
        // What older files have in the place of the scheme.
        if v.may("add_prefix_space", Value::flag)? == Some(false) && scheme != Scheme::Never {
            return Err("Metaspace: `add_prefix_space` does not agree with `prepend_scheme`".into());
        }
        Ok(Metaspace {
            mark: v.need("replacement", Value::char)?,
            scheme,
            split: v.may("split", Value::flag)?.unwrap_or(true),
        })
    }
}

/// An entry that may be missing but not null.
fn given<'a, T>(
    v: &Value<'a>,
    name: &str,
    read: impl FnOnce(&Value<'a>) -> Result<T, String>,
) -> Result<Option<T>, String> {
    v.get(name).map(|_| v.need(name, read)).transpose()
}

#[derive(Debug)]
pub enum PreTokenizer {
    Sequence {
        pretokenizers: Vec<PreTokenizer>,
    },
    Split {
        pattern: Find,
        behavior: Behavior,
        invert: bool,
    },
    ByteLevel {
        add_prefix_space: bool,
        use_regex: bool,
    },
    Metaspace(Metaspace),
    Digits {
        individual_digits: bool,
    },
    Punctuation {
        behavior: Behavior,
    },
    Whitespace,
    WhitespaceSplit,
    Bert,
    CharDelimiterSplit {
        delimiter: char,
    },
    FixedLength {
        length: usize,
    },
}

impl PreTokenizer {
    pub fn read(v: &Value) -> Result<PreTokenizer, String> {
        let kind = kind(v)?;
        Ok(match &*kind {
            "Sequence" => PreTokenizer::Sequence {
                pretokenizers: v.need("pretokenizers", |v| v.list(PreTokenizer::read))?,
            },
            "Split" => PreTokenizer::Split {
                pattern: v.need("pattern", find)?,
                behavior: v.need("behavior", Behavior::read)?,
                invert: v.need("invert", Value::flag)?,
            },
            "ByteLevel" => PreTokenizer::ByteLevel {
                add_prefix_space: v.need("add_prefix_space", Value::flag)?,
                use_regex: given(v, "use_regex", Value::flag)?.unwrap_or(true),
            },
            "Metaspace" => PreTokenizer::Metaspace(Metaspace::read(v)?),
            "Digits" => PreTokenizer::Digits {
                individual_digits: v.need("individual_digits", Value::flag)?,
            },
            "Punctuation" => PreTokenizer::Punctuation {
                behavior: given(v, "behavior", Behavior::read)?.unwrap_or_default(),
            },
            "Whitespace" => PreTokenizer::Whitespace,
            "WhitespaceSplit" => PreTokenizer::WhitespaceSplit,
            "BertPreTokenizer" => PreTokenizer::Bert,
            "CharDelimiterSplit" => PreTokenizer::CharDelimiterSplit {
                delimiter: v.need("delimiter", Value::char)?,
            },
            "FixedLength" => PreTokenizer::FixedLength {
                length: given(v, "length", Value::count)?.unwrap_or(5),
            },
            _ => return unknown(&kind),
        })
    }

    /// Whether it cuts ASCII punctuation from words: `ByteLevel` does with its own pattern, and so does a sequence
    /// that has both a `Split` and a `ByteLevel`. A `ByteLevel` alone without the pattern leaves `<think>` whole.
    pub fn cuts_punctuation(&self) -> bool {
        let PreTokenizer::Sequence { pretokenizers } = self else {
            return matches!(self, PreTokenizer::ByteLevel { use_regex: true, .. });
        };
        pretokenizers.iter().any(PreTokenizer::cuts_punctuation)
            || self.any(|p| matches!(p, PreTokenizer::Split { .. }))
                && self.any(|p| matches!(p, PreTokenizer::ByteLevel { .. }))
    }

    /// Whether this or one inside it is of a kind.
    fn any(&self, is: fn(&PreTokenizer) -> bool) -> bool {
        match self {
            PreTokenizer::Sequence { pretokenizers } => pretokenizers.iter().any(|p| p.any(is)),
            _ => is(self),
        }
    }
}

/// Post-processors add special tokens, which nothing here asks for, and trim the ranges of tokens.
#[derive(Debug)]
pub enum PostProcessor {
    Sequence {
        processors: Vec<PostProcessor>,
    },
    /// `ByteLevel`, and `RobertaProcessing`, which also adds tokens.
    Bytes {
        roberta: bool,
        add_prefix_space: bool,
        trim_offsets: bool,
    },
    /// `BertProcessing` and `TemplateProcessing`.
    Adds,
}

impl PostProcessor {
    pub fn read(v: &Value) -> Result<PostProcessor, String> {
        let kind = kind(v)?;
        Ok(match &*kind {
            "Sequence" => PostProcessor::Sequence {
                processors: v.need("processors", |v| v.list(PostProcessor::read))?,
            },
            "ByteLevel" | "RobertaProcessing" => PostProcessor::Bytes {
                roberta: kind == "RobertaProcessing",
                add_prefix_space: v.need("add_prefix_space", Value::flag)?,
                trim_offsets: v.need("trim_offsets", Value::flag)?,
            },
            "BertProcessing" | "TemplateProcessing" => PostProcessor::Adds,
            _ => return unknown(&kind),
        })
    }

    /// Whether this or one inside it adds special tokens to a text.
    pub fn adds_tokens(&self) -> bool {
        match self {
            PostProcessor::Sequence { processors } => processors.iter().any(PostProcessor::adds_tokens),
            PostProcessor::Bytes { roberta, .. } => *roberta,
            PostProcessor::Adds => true,
        }
    }

    /// For each one that trims the white space from ranges, whether a space was put before the text.
    pub fn trims(&self, out: &mut Vec<bool>) {
        match self {
            PostProcessor::Sequence { processors } => processors.iter().for_each(|p| p.trims(out)),
            PostProcessor::Bytes {
                add_prefix_space,
                trim_offsets,
                ..
            } => out.extend(trim_offsets.then_some(*add_prefix_space)),
            PostProcessor::Adds => (),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Decoder {
    Sequence {
        decoders: Vec<Decoder>,
    },
    ByteLevel,
    ByteFallback,
    Fuse,
    Replace {
        pattern: Find,
        content: String,
    },
    Strip {
        content: char,
        start: usize,
        stop: usize,
    },
    Metaspace(Metaspace),
    Bpe {
        suffix: String,
    },
    WordPiece {
        prefix: String,
        cleanup: bool,
    },
    Ctc {
        pad_token: String,
        word_delimiter_token: String,
        cleanup: bool,
    },
}

impl Decoder {
    pub fn read(v: &Value) -> Result<Decoder, String> {
        let kind = kind(v)?;
        Ok(match &*kind {
            "Sequence" => Decoder::Sequence {
                decoders: v.need("decoders", |v| v.list(Decoder::read))?,
            },
            "ByteLevel" => Decoder::ByteLevel,
            "ByteFallback" => Decoder::ByteFallback,
            "Fuse" => Decoder::Fuse,
            "Replace" => Decoder::Replace {
                pattern: v.need("pattern", find)?,
                content: v.need("content", Value::text)?,
            },
            "Strip" => Decoder::Strip {
                content: v.need("content", Value::char)?,
                start: v.need("start", Value::count)?,
                stop: v.need("stop", Value::count)?,
            },
            "Metaspace" => Decoder::Metaspace(Metaspace::read(v)?),
            "BPEDecoder" => Decoder::Bpe {
                suffix: v.need("suffix", Value::text)?,
            },
            "WordPiece" => Decoder::WordPiece {
                prefix: v.need("prefix", Value::text)?,
                cleanup: v.need("cleanup", Value::flag)?,
            },
            "CTC" => Decoder::Ctc {
                pad_token: v.need("pad_token", Value::text)?,
                word_delimiter_token: v.need("word_delimiter_token", Value::text)?,
                cleanup: v.need("cleanup", Value::flag)?,
            },
            _ => return unknown(&kind),
        })
    }
}
