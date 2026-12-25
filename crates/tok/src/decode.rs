//! Decoders: from the texts of tokens back to a text.

use super::config::{Decoder, Scheme};
use super::model::char_byte;
use super::{EncodeError, Tokenizer};
use crate::onig::Scratch;

/// How many bytes of a token are copied at once, whatever its length.
const ROOM: usize = 16;

/// The bytes that each id stands for in a byte-level vocabulary, one id after another. It is made when the
/// first ids are decoded.
#[derive(Clone, Debug)]
pub struct Bytes {
    bytes: Vec<u8>,
    /// Where the bytes of each id start and those of the last one end. An id without a token has none.
    start: Vec<u32>,
}

impl Bytes {
    /// Nothing when the tokens have more bytes than a place here can say.
    pub fn of(tok: &Tokenizer) -> Option<Bytes> {
        let ids = tok.pieces().map(|(id, _)| id).chain(tok.added().iter().map(|t| t.id));
        let count = ids.max().map_or(0, |id| id + 1);
        let (mut bytes, mut start) = (Vec::new(), Vec::with_capacity(count as usize + 1));
        for id in 0..count {
            start.push(bytes.len().try_into().ok()?);
            push_bytes(tok.token(id).unwrap_or_default(), &mut bytes);
        }
        start.push(bytes.len().try_into().ok()?);
        bytes.extend([0; ROOM]);
        Some(Bytes { bytes, start })
    }

    /// Where the bytes of an id are.
    #[inline(always)]
    fn span(&self, id: u32) -> Option<(usize, usize)> {
        let &[from, to] = self.start.get(id as usize..)?.first_chunk()?;
        Some((from as usize, to as usize))
    }

    /// The bytes of an id that has any.
    pub fn of_id(&self, id: u32) -> Option<&[u8]> {
        self.span(id)
            .map(|(from, to)| &self.bytes[from..to])
            .filter(|b| !b.is_empty())
    }

    pub fn decode(&self, ids: &[u32]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(5 * ids.len() + ROOM);
        for &id in ids {
            let Some((from, to)) = self.span(id) else { continue };
            let (bytes, len) = (&self.bytes[from..], to - from);
            // Most tokens are short, and a copy of a fixed length is quicker than one of the right length.
            match bytes.first_chunk::<ROOM>() {
                Some(room) if len <= ROOM => {
                    let end = out.len() + len;
                    out.extend_from_slice(room);
                    out.truncate(end);
                }
                _ => out.extend_from_slice(&bytes[..len]),
            }
        }
        out
    }
}

/// Append the bytes that a token's text stands for in a byte-level vocabulary, or the text itself when one of
/// its characters stands for no byte.
pub fn push_bytes(text: &str, out: &mut Vec<u8>) {
    let start = out.len();
    for c in text.chars() {
        match char_byte(c) {
            Some(b) => out.push(b),
            None => {
                out.truncate(start);
                return out.extend_from_slice(text.as_bytes());
            }
        }
    }
}

/// The bytes as text, with U+FFFD for what is not UTF-8.
pub fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

impl Decoder {
    /// Decode the texts of some tokens.
    pub fn run(&self, texts: Vec<String>) -> Result<Vec<String>, EncodeError> {
        let last = texts.len().wrapping_sub(1);
        let all = texts.into_iter();
        Ok(match self {
            Decoder::Sequence { decoders } => decoders.iter().try_fold(all.collect(), |t, d| d.run(t))?,
            Decoder::Fuse => vec![all.collect()],
            Decoder::ByteLevel => {
                let mut bytes = Vec::new();
                all.for_each(|text| push_bytes(&text, &mut bytes));
                vec![text_of(bytes)]
            }
            Decoder::ByteFallback => {
                let (mut out, mut bytes) = (Vec::new(), Vec::new());
                for text in all {
                    match byte_of(&text) {
                        Some(b) => bytes.push(b),
                        None => {
                            flush(&mut bytes, &mut out);
                            out.push(text);
                        }
                    }
                }
                flush(&mut bytes, &mut out);
                out
            }
            Decoder::Replace { pattern, content } => {
                let mut scratch = Scratch::default();
                let replace = |text: String| {
                    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
                    pattern.each(&mut scratch, &text, |start, end| {
                        out += &text[at..start];
                        out += content;
                        at = end;
                    })?;
                    Ok(out + &text[at..])
                };
                all.map(replace).collect::<Result<_, EncodeError>>()?
            }
            Decoder::Strip { content, start, stop } => {
                let strip = |text: String| {
                    let mut left = text.as_str();
                    (0..*start).for_each(|_| left = left.strip_prefix(*content).unwrap_or(left));
                    (0..*stop).for_each(|_| left = left.strip_suffix(*content).unwrap_or(left));
                    left.to_string()
                };
                all.map(strip).collect()
            }
            Decoder::Metaspace(m) => {
                // The mark that was put before the text goes.
                let space = |i: usize| if i == 0 && m.scheme != Scheme::Never { "" } else { " " };
                all.enumerate()
                    .map(|(i, text)| text.replace(m.mark, space(i)))
                    .collect()
            }
            Decoder::Bpe { suffix } => all
                .enumerate()
                .map(|(i, text)| text.replace(suffix, if i == last { "" } else { " " }))
                .collect(),
            Decoder::WordPiece { prefix, cleanup } => {
                let word = |(i, text): (usize, String)| {
                    let text = match text.strip_prefix(prefix) {
                        _ if i == 0 => text,
                        Some(rest) => rest.to_string(),
                        None => format!(" {text}"),
                    };
                    if *cleanup { clean(&text) } else { text }
                };
                all.enumerate().map(word).collect()
            }
            Decoder::Ctc {
                pad_token,
                word_delimiter_token,
                cleanup,
            } => {
                let mut texts: Vec<String> = all.collect();
                texts.dedup();
                let word = |text: String| {
                    let text = text.replace(pad_token, "");
                    if *cleanup {
                        clean(&text).replace(word_delimiter_token, " ")
                    } else {
                        text
                    }
                };
                texts.into_iter().map(word).filter(|text| !text.is_empty()).collect()
            }
        })
    }
}

/// The byte that a token like `<0x0A>` stands for.
fn byte_of(text: &str) -> Option<u8> {
    let digits = text.strip_prefix("<0x")?.strip_suffix('>')?;
    if digits.len() == 2 {
        u8::from_str_radix(digits, 16).ok()
    } else {
        None
    }
}

/// Bytes in a row are one text, or a U+FFFD each when they are not UTF-8.
fn flush(bytes: &mut Vec<u8>, out: &mut Vec<String>) {
    if !bytes.is_empty() {
        let count = bytes.len();
        match String::from_utf8(std::mem::take(bytes)) {
            Ok(text) => out.push(text),
            Err(_) => out.extend((0..count).map(|_| "\u{FFFD}".to_string())),
        }
    }
}

/// English punctuation and contractions without the spaces before them.
fn clean(text: &str) -> String {
    let pairs = [
        (" .", "."),
        (" ?", "?"),
        (" !", "!"),
        (" ,", ","),
        (" ' ", "'"),
        (" n't", "n't"),
        (" 'm", "'m"),
        (" do not", " don't"),
        (" 's", "'s"),
        (" 've", "'ve"),
        (" 're", "'re"),
    ];
    pairs
        .iter()
        .fold(text.to_string(), |text, (from, to)| text.replace(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_holds_what_each_id_stands_for() {
        let names = [
            "Ġ",
            "Ġthe",
            "é",
            "sixteen_bytes_ok",
            "seventeen_bytes_x",
            "Ġ<｜end｜>",
            "ĠĉĊ",
            "æĹ¥",
        ];
        let vocab: Vec<String> = names
            .iter()
            .zip(1..)
            .map(|(name, id)| format!("{name:?}: {id}"))
            .collect();
        let file = format!(
            r#"{{"decoder": {{"type": "ByteLevel"}}, "model": {{"vocab": {{{}}}, "merges": []}}}}"#,
            vocab.join(", ")
        );
        let tok = Tokenizer::from_json(&file).unwrap();
        let table = Bytes::of(&tok).unwrap();
        for ids in [
            vec![],
            vec![0],
            vec![4],
            vec![5, 4, 5],
            (0..20).collect(),
            vec![u32::MAX, 8, 2],
        ] {
            let mut want = Vec::new();
            for &id in &ids {
                push_bytes(tok.token(id).unwrap_or_default(), &mut want);
            }
            assert_eq!(table.decode(&ids), want, "{ids:?}");
        }
        assert_eq!(tok.decode(&[8, 2]).unwrap(), "日 the");
    }

    #[test]
    fn a_character_that_stands_for_no_byte_leaves_its_token_as_it_is() {
        let mut bytes = Vec::new();
        for text in ["Ġa", "Ġ<｜end｜>", "ĉĊ", "Ġ x"] {
            push_bytes(text, &mut bytes);
        }
        assert_eq!(text_of(bytes), " aĠ<｜end｜>\t\nĠ x");
        assert_eq!(text_of(vec![b'a', 0xE6, 0x97]), "a\u{FFFD}");
    }
}
