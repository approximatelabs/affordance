//! The whole pipeline step by step, as the `tokenizers` crate runs it, with what each byte stands for in
//! the text. The quicker ways in [`super::fast`] give the same ids for the tokenizers they cover.

use super::added::Part;
use super::config::{Behavior, Pattern, PreTokenizer, Scheme};
use super::model::{self, Tokens, byte_char};
use super::norm::{Origin, Text};
use super::split::{Cut, DROPPED, Find, last_end};
use super::unicode;
use super::vocab::NONE;
use super::{EncodeError, Tokenizer};
use crate::onig::Scratch;

/// The pattern `ByteLevel` cuts with.
pub const GPT2: &str = r"'s|'t|'re|'ve|'m|'ll|'d| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+|\s+(?!\S)|\s+";
/// `\w+|[^\w\s]+` of the `regex` crate, whose `\w` is not Oniguruma's.
const WORDS: &str =
    r"[\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\x{200C}\x{200D}]+|[^\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\x{200C}\x{200D}\s]+";

/// One step of a pre-tokenizer.
#[derive(Clone, Debug)]
pub enum Stage {
    Cut(Cut),
    /// A space before a piece that does not start with one.
    Space,
    /// Each byte as the character that stands for it.
    Bytes,
    /// Spaces as this mark, and one before a piece that does not start with it.
    Marks {
        mark: String,
        scheme: Scheme,
    },
}

/// Append the steps of a pre-tokenizer.
pub fn stages(p: PreTokenizer, out: &mut Vec<Stage>) -> Result<(), String> {
    let regex = |source: &str, behavior, invert| -> Result<Stage, String> {
        Ok(Stage::Cut(Cut::Pattern {
            find: Pattern::Regex(source.into()).try_into()?,
            behavior,
            invert,
        }))
    };
    let chars = |are, behavior| Stage::Cut(Cut::Chars { are, behavior });
    match p {
        PreTokenizer::Sequence { pretokenizers } => {
            for p in pretokenizers {
                stages(p, out)?;
            }
        }
        PreTokenizer::Split {
            pattern: find,
            behavior,
            invert,
        } => {
            out.push(Stage::Cut(Cut::Pattern { find, behavior, invert }));
        }
        PreTokenizer::ByteLevel {
            add_prefix_space,
            use_regex,
        } => {
            out.extend(add_prefix_space.then_some(Stage::Space));
            if use_regex {
                out.push(regex(GPT2, Behavior::Isolated, false)?);
            }
            out.push(Stage::Bytes);
        }
        PreTokenizer::Metaspace(m) => {
            let mark = m.mark.to_string();
            let find = Find::text(&mark);
            out.push(Stage::Marks { mark, scheme: m.scheme });
            if m.split {
                out.push(Stage::Cut(Cut::Pattern {
                    find,
                    behavior: Behavior::MergedWithNext,
                    invert: false,
                }));
            }
        }
        PreTokenizer::Digits {
            individual_digits: true,
        } => out.push(chars(char::is_numeric, Behavior::Isolated)),
        PreTokenizer::Digits { .. } => out.push(chars(char::is_numeric, Behavior::Contiguous)),
        PreTokenizer::Punctuation { behavior } => out.push(chars(unicode::is_punctuation, behavior)),
        PreTokenizer::Whitespace => out.push(regex(WORDS, Behavior::Removed, true)?),
        PreTokenizer::WhitespaceSplit => out.push(chars(char::is_whitespace, Behavior::Removed)),
        PreTokenizer::Bert => {
            out.push(chars(char::is_whitespace, Behavior::Removed));
            out.push(chars(unicode::is_punctuation, Behavior::Isolated));
        }
        PreTokenizer::CharDelimiterSplit { delimiter } => {
            let find = Find::text(&delimiter.to_string());
            out.push(Stage::Cut(Cut::Pattern {
                find,
                behavior: Behavior::Removed,
                invert: false,
            }));
        }
        PreTokenizer::FixedLength { length: 0 } => return Err("FixedLength: the length has to be 1 or more".into()),
        PreTokenizer::FixedLength { length } => out.push(Stage::Cut(Cut::Length(length))),
    }
    Ok(())
}

/// A piece of the text on its way to the model, or an added token when `id` is not `NONE`.
#[derive(Clone, Copy, Debug)]
struct Piece {
    start: usize,
    end: usize,
    id: u32,
}

/// The texts of all pieces one after another, and what each byte stands for in the text to encode.
#[derive(Debug, Default)]
struct Flow {
    text: String,
    origin: Vec<Origin>,
    pieces: Vec<Piece>,
}

impl Flow {
    fn add(&mut self, t: &Text, part: Part) {
        let start = self.text.len();
        self.text.push_str(&t.text[part.start..part.end]);
        self.origin.extend_from_slice(&t.origin[part.start..part.end]);
        if self.text.len() > start {
            self.pieces.push(Piece {
                start,
                end: self.text.len(),
                id: part.id,
            });
        }
    }

    /// Append `text`, all of which stands for `origin`.
    fn write(&mut self, text: &str, origin: Origin) {
        self.text.push_str(text);
        self.origin.resize(self.text.len(), origin);
    }

    /// What a stage makes of this.
    fn staged(&self, stage: &Stage, first: bool, s: &mut Scratch) -> Result<Flow, EncodeError> {
        let mut next = Flow::default();
        next.text.reserve(self.text.len());
        next.origin.reserve(self.text.len());
        for &p in &self.pieces {
            let (start, text) = (next.text.len(), &self.text[p.start..p.end]);
            let origin = &self.origin[p.start..p.end];
            match stage {
                _ if p.id != NONE => {
                    next.text.push_str(text);
                    next.origin.extend_from_slice(origin);
                }
                Stage::Cut(cut) => {
                    next.text.push_str(text);
                    next.origin.extend_from_slice(origin);
                    let (mut ends, mut at) = (Vec::new(), start);
                    cut.run(s, text, start, &mut ends)?;
                    for end in ends {
                        let next_at = (end & !DROPPED) as usize;
                        if end & DROPPED == 0 {
                            next.pieces.push(Piece {
                                start: at,
                                end: next_at,
                                id: NONE,
                            });
                        }
                        at = next_at;
                    }
                    continue;
                }
                Stage::Space => {
                    if !text.starts_with(' ') {
                        next.write(" ", origin[0]);
                    }
                    next.text.push_str(text);
                    next.origin.extend_from_slice(origin);
                }
                Stage::Bytes if origin[0].0 == origin[0].1 => {
                    let mut t = Text::part(text, origin);
                    t.byte_level();
                    next.text.push_str(&t.text);
                    next.origin.append(&mut t.origin);
                }
                Stage::Bytes => {
                    for (b, &o) in text.bytes().zip(origin) {
                        next.write(byte_char(b).encode_utf8(&mut [0; 4]), o);
                    }
                }
                Stage::Marks { mark, scheme } => {
                    let wanted = match scheme {
                        Scheme::Always => true,
                        Scheme::First => first && origin[0].0 == 0,
                        Scheme::Never => false,
                    };
                    if wanted && !text.starts_with(' ') && !text.starts_with(mark) {
                        next.write(mark, origin[0]);
                    }
                    for (at, c) in text.char_indices() {
                        if c == ' ' {
                            next.write(mark, origin[at]);
                        } else {
                            next.write(c.encode_utf8(&mut [0; 4]), origin[at]);
                        }
                    }
                }
            }
            next.pieces.push(Piece {
                start,
                end: next.text.len(),
                id: p.id,
            });
        }
        Ok(next)
    }
}

/// The tokens of a text, and with `offsets` the range of the text that each covers. `first`: it starts the
/// whole text. `safe`: it has no control tokens. `between`: it lies between two added tokens that part a text
/// ([`AddedSearch::boundaries`]), and has none that does. When the model has no token for a part of it, there are
/// none.
///
/// [`AddedSearch::boundaries`]: super::AddedSearch::boundaries
pub fn run(
    t: &Tokenizer,
    text: &str,
    first: bool,
    safe: bool,
    between: bool,
    offsets: bool,
) -> Result<Tokens, EncodeError> {
    last_end(text.len())?;
    let (mut flow, mut whole) = (Flow::default(), Text::default());
    let search = &t.added.search;
    let mut stretch = |part: Part| {
        whole.set(text, part.start..part.end);
        let all = |whole: &Text| Part {
            id: part.id,
            start: 0,
            end: whole.text.len(),
        };
        if part.id != NONE {
            flow.add(&whole, all(&whole));
            return Ok(());
        }
        let Some(normalizer) = &t.normalizer else {
            if between {
                flow.add(&whole, all(&whole));
                return Ok(());
            }
            return search.normalized.split(&whole.text, safe, |part| {
                flow.add(&whole, part);
                Ok(())
            });
        };
        normalizer.run(&mut whole)?;
        search.normalized.split(&whole.text, safe, |part| {
            flow.add(&whole, part);
            Ok(())
        })
    };
    if between {
        stretch(Part {
            id: NONE,
            start: 0,
            end: text.len(),
        })?;
    } else {
        search.raw.split(text, safe, stretch)?;
    }
    let mut scratch = Scratch::default();
    for stage in &t.stages {
        flow = flow.staged(stage, first, &mut scratch)?;
    }
    last_end(flow.text.len())?;
    let mut out = Tokens {
        offsets,
        ..Tokens::default()
    };
    let mut work = model::Work::default();
    for &p in &flow.pieces {
        let from = out.ids.len();
        if p.id != NONE {
            out.add(p.id, 0, p.end - p.start);
        } else {
            t.model
                .cut(&mut work, &flow.text.as_bytes()[p.start..p.end], safe, &mut out);
        }
        if out.failed {
            return Ok(Tokens::default());
        }
        if offsets {
            for i in from..out.ids.len() {
                let range = out.ranges[i];
                let blanks = if t.trims.is_empty() {
                    (0, 0)
                } else {
                    blanks(t, &flow, p, out.ids[i], range)
                };
                out.ranges[i] = place(&flow, p, range);
                t.trims
                    .iter()
                    .for_each(|&add_space| trim(&mut out.ranges[i], blanks, i == 0, add_space));
            }
        }
    }
    Ok(out)
}

/// A range of piece `p` as a range of the text to encode. The tokens for the bytes of an unknown character
/// may lie past the end, because they count the model's prefix and suffix; their ranges stay as they are.
fn place(flow: &Flow, p: Piece, (from, to): Origin) -> Origin {
    let origin = &flow.origin[p.start..p.end];
    match origin.get(from as usize..to as usize) {
        Some([]) => (origin[0].0 + from, origin[0].0 + from),
        Some(all) => (all[0].0, all[all.len() - 1].1),
        None => (from, to),
    }
}

/// How many characters of white space a token starts and ends with.
fn blanks(t: &Tokenizer, flow: &Flow, p: Piece, id: u32, (from, to): Origin) -> (u32, u32) {
    let piece = &flow.text[p.start..p.end];
    let part = piece.get(from as usize..to as usize).unwrap_or(piece);
    let text = Some(id)
        .filter(|_| p.id == NONE)
        .and_then(|id| t.model.text_of(id, part))
        .unwrap_or(piece);
    let is_blank = |c: &char| *c == byte_char(b' ') || c.is_whitespace();
    (
        text.chars().take_while(is_blank).count() as u32,
        text.chars().rev().take_while(is_blank).count() as u32,
    )
}

/// White space at the ends of a token is not part of its range. With `add_space`, one space that was put
/// before the text stays.
fn trim(range: &mut Origin, (leading, trailing): (u32, u32), first: bool, add_space: bool) {
    if leading > 1 || leading == 1 && !(add_space && (first || range.0 == 0)) {
        range.0 = range.1.min(range.0 + leading);
    }
    if trailing > 0 && range.1 >= trailing {
        range.1 = range.0.max(range.1 - trailing);
    }
}
