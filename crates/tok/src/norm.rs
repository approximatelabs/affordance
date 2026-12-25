//! Normalizers, and the text they work on. It remembers which range of the original each of its bytes
//! stands for, in the way of `NormalizedString` in the `tokenizers` crate.

use super::EncodeError;
use super::config::Normalizer;
use super::model::byte_char;
use super::split::Find;
use super::unicode::{self, Change};
use crate::onig::Scratch;
use std::ops::Range;

/// A range of the original text.
pub type Origin = (u32, u32);

/// A part of the original text, normalized.
#[derive(Debug, Default)]
pub struct Text {
    pub text: String,
    /// What each byte stands for.
    pub origin: Vec<Origin>,
    /// What all of it stands for.
    whole: Origin,
}

impl Text {
    /// A part of a normalized text.
    pub fn part(text: &str, origin: &[Origin]) -> Text {
        Text {
            text: text.into(),
            origin: origin.to_vec(),
            whole: (origin[0].0, origin[origin.len() - 1].1),
        }
    }

    /// The part `range` of a text, not changed yet.
    pub fn set(&mut self, original: &str, range: Range<usize>) {
        self.text.clear();
        self.text.push_str(&original[range.clone()]);
        self.origin.clear();
        self.whole = (range.start as u32, range.end as u32);
        let mut at = range.start as u32;
        for c in self.text.chars() {
            let next = at + c.len_utf8() as u32;
            self.origin.extend((at..next).map(|_| (at, next)));
            at = next;
        }
    }

    /// Put other characters in the place of those in `range`, whose first `skip` are gone.
    fn change(&mut self, range: Range<usize>, skip: usize, new: &[Change]) {
        let mut text = String::with_capacity(new.len());
        let mut origin = Vec::with_capacity(new.len());
        let mut old = self.text[range.clone()].chars();
        // Where the next character is that has not been replaced or removed.
        let mut at = range.start + old.by_ref().take(skip).map(char::len_utf8).sum::<usize>();
        for &(c, by) in new {
            let stands_for = if by <= 0 {
                self.origin.get(at)
            } else {
                at.checked_sub(1).map(|i| &self.origin[i])
            };
            let stands_for = *stands_for.unwrap_or(&(self.whole.0, self.whole.0));
            text.push(c);
            origin.resize(text.len(), stands_for);
            let gone = if by <= 0 { 1 + by.unsigned_abs() as usize } else { 0 };
            at += old.by_ref().take(gone).map(char::len_utf8).sum::<usize>();
        }
        self.text.replace_range(range.clone(), &text);
        self.origin.splice(range, origin);
    }

    /// Change the whole text. Bytes at its start that stand for nothing stay, because the `tokenizers` crate
    /// says what to change as a range of the original.
    fn change_all(&mut self, skip: usize, new: &[Change]) {
        let len = self.text.len();
        if self.whole.0 == self.whole.1 {
            self.change(0..0, skip, new);
        } else if len > 0 {
            let from = self.origin.iter().take_while(|o| o.0 == o.1).count();
            self.change(from..len, skip, new);
        }
    }

    fn map(&mut self, f: impl Fn(char) -> char) {
        let new: Vec<Change> = self.text.chars().map(|c| (f(c), 0)).collect();
        self.change_all(0, &new);
    }

    /// Drop the characters that are not to be kept.
    fn filter(&mut self, keep: impl Fn(char) -> bool) {
        let mut new: Vec<Change> = Vec::with_capacity(self.text.len());
        let mut skip = 0;
        for c in self.text.chars() {
            if keep(c) {
                new.push((c, 0));
            } else if let Some(last) = new.last_mut() {
                last.1 -= 1;
            } else {
                skip += 1;
            }
        }
        self.change_all(skip, &new);
    }

    /// Put a text before one that is not empty.
    pub fn prepend(&mut self, start: &str) {
        if let Some(first) = self.text.chars().next() {
            let new = start.chars().enumerate().map(|(i, c)| (c, i32::from(i > 0)));
            let new: Vec<Change> = new.chain([(first, 1)]).collect();
            self.change(0..first.len_utf8(), 0, &new);
        }
    }

    /// Write `content` for each match, standing for what the last byte of the match stood for.
    fn replace(&mut self, find: &Find, content: &str) -> Result<(), EncodeError> {
        let Text {
            text: old,
            origin: from,
            whole,
        } = self;
        let (mut text, mut origin) = (String::with_capacity(old.len()), Vec::with_capacity(from.len()));
        let mut at = 0;
        find.each(&mut Scratch::default(), old, |start, end| {
            text.push_str(&old[at..start]);
            origin.extend_from_slice(&from[at..start]);
            text.push_str(content);
            origin.resize(text.len(), if end > 0 { from[end - 1] } else { (whole.0, whole.0) });
            at = end;
        })?;
        text.push_str(&old[at..]);
        origin.extend_from_slice(&from[at..]);
        (*old, *from) = (text, origin);
        Ok(())
    }

    fn lowercase(&mut self) {
        let mut new: Vec<Change> = Vec::with_capacity(self.text.len());
        for c in self.text.chars() {
            new.extend(c.to_lowercase().enumerate().map(|(i, c)| (c, i32::from(i > 0))));
        }
        self.change_all(0, &new);
    }

    /// Drop the white space at the ends.
    fn strip(&mut self, left: bool, right: bool) {
        let count = self.text.chars().count();
        let blanks = |some: bool, n: usize| if some { n } else { 0 };
        let leading = blanks(left, self.text.chars().take_while(|c| c.is_whitespace()).count());
        let trailing = blanks(right, self.text.chars().rev().take_while(|c| c.is_whitespace()).count());
        if leading + trailing == 0 {
            return;
        }
        let kept = leading..count.saturating_sub(trailing);
        // The last character kept says how many after it are gone. The crate knows it by comparing the number
        // of a character with a count of bytes, so only in ASCII text.
        let last = (self.text.len() - 1).checked_sub(trailing);
        let new = self.text.chars().enumerate().filter(|(i, _)| kept.contains(i));
        let new: Vec<Change> = new
            .map(|(i, c)| (c, if Some(i) == last { -(trailing as i32) } else { 0 }))
            .collect();
        self.change_all(leading, &new);
    }

    fn compose(&mut self, compatible: bool) {
        if self.origin.first().is_none_or(|o| o.0 == o.1) || !unicode::is_composed(&self.text, compatible) {
            self.change_all(0, &unicode::compose(&self.text, compatible));
        }
    }

    /// Each byte as the character that stands for it in a byte-level vocabulary.
    pub fn byte_level(&mut self) {
        // The first byte of a character takes its place and the others are new.
        let new: Vec<Change> = self
            .text
            .bytes()
            .map(|b| (byte_char(b), i32::from(b & 0xC0 == 0x80)))
            .collect();
        self.change_all(0, &new);
    }
}

fn is_chinese(c: char) -> bool {
    matches!(
        u32::from(c),
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B920..=0x2CEAF
            | 0xF900..=0xFAFF
            | 0x2F800..=0x2FA1F
    )
}

impl Normalizer {
    /// Whether it leaves every text as it is.
    pub fn is_empty(&self) -> bool {
        matches!(self, Normalizer::Sequence { normalizers } if normalizers.iter().all(Normalizer::is_empty))
    }

    /// The normalizers that run one after another.
    pub fn steps<'a>(&'a self, out: &mut Vec<&'a Normalizer>) {
        match self {
            Normalizer::Sequence { normalizers } => normalizers.iter().for_each(|n| n.steps(out)),
            _ => out.push(self),
        }
    }

    /// Whether it leaves this text as it is. Says no when finding out takes normalizing it. `starts`: as for
    /// [`Normalizer::run_on`].
    pub fn keeps(&self, text: &str, starts: bool) -> bool {
        match self {
            Normalizer::Sequence { normalizers } => normalizers.iter().all(|n| n.keeps(text, starts)),
            Normalizer::Nfc => unicode::is_composed(text, false),
            Normalizer::Nfkc => unicode::is_composed(text, true),
            Normalizer::Nfd | Normalizer::Nfkd | Normalizer::StripAccents => text.is_ascii(),
            Normalizer::Lowercase => text.is_ascii() && !text.bytes().any(|b| b.is_ascii_uppercase()),
            Normalizer::Prepend { .. } => !starts,
            Normalizer::Replace { pattern, .. } => pattern.is_in(text) == Some(false),
            _ => false,
        }
    }

    /// Whether two ASCII characters next to each other are normalized as they are apart: what is done to a text is
    /// done to each character, with the marks after it. The first character of a text may get something before it.
    pub fn is_local(&self) -> bool {
        match self {
            Normalizer::Sequence { normalizers } => normalizers.iter().all(Normalizer::is_local),
            Normalizer::Replace { pattern, content } => {
                pattern.is_character() && (content == "\u{2581}" || !content.is_empty() && content.is_ascii())
            }
            Normalizer::Nfc
            | Normalizer::Nfkc
            | Normalizer::Nfd
            | Normalizer::Nfkd
            | Normalizer::Lowercase
            | Normalizer::Prepend { .. } => true,
            _ => false,
        }
    }

    /// Normalize `t`, or the rest of a text that it does not start (`starts`), where that can be done
    /// ([`Normalizer::is_local`]).
    pub fn run_on(&self, t: &mut Text, starts: bool) -> Result<(), EncodeError> {
        match self {
            Normalizer::Sequence { normalizers } => normalizers.iter().try_for_each(|n| n.run_on(t, starts)),
            Normalizer::Prepend { .. } if !starts => Ok(()),
            _ => self.run(t),
        }
    }

    /// Normalize `t`.
    pub fn run(&self, t: &mut Text) -> Result<(), EncodeError> {
        match self {
            Normalizer::Sequence { normalizers } => normalizers.iter().try_for_each(|n| n.run(t))?,
            Normalizer::Nfc => t.compose(false),
            Normalizer::Nfkc => t.compose(true),
            Normalizer::Nfd => t.change_all(0, &unicode::decompose(&t.text, false)),
            Normalizer::Nfkd => t.change_all(0, &unicode::decompose(&t.text, true)),
            Normalizer::Lowercase => t.lowercase(),
            Normalizer::StripAccents => t.filter(|c| !unicode::is_mark(c)),
            Normalizer::Strip {
                strip_left,
                strip_right,
            } => t.strip(*strip_left, *strip_right),
            Normalizer::Prepend { prepend } => t.prepend(prepend),
            Normalizer::Replace { pattern, content } => t.replace(pattern, content)?,
            Normalizer::ByteLevel => t.byte_level(),
            Normalizer::Precompiled(map) => {
                if let Some(new) = map.apply(&t.text) {
                    t.change_all(0, &new);
                }
            }
            Normalizer::Nmt => {
                t.filter(
                    |c| !matches!(c, '\u{1}'..='\u{8}' | '\u{B}' | '\u{E}'..='\u{1F}' | '\u{7F}' | '\u{8F}' | '\u{9F}'),
                );
                t.map(|c| match c {
                    '\t' | '\n' | '\u{C}' | '\r' | '\u{1680}' | '\u{200B}'..='\u{200F}' | '\u{2028}' | '\u{2029}' => {
                        ' '
                    }
                    '\u{2581}' | '\u{FEFF}' | '\u{FFFD}' => ' ',
                    _ => c,
                });
            }
            Normalizer::Bert {
                clean_text,
                handle_chinese_chars,
                strip_accents,
                lowercase,
            } => {
                if *clean_text {
                    let is_control = |c| !matches!(c, '\t' | '\n' | '\r') && unicode::is_other(c);
                    t.filter(|c| !(matches!(c, '\0' | '\u{FFFD}') || is_control(c)));
                    t.map(|c| if c.is_whitespace() { ' ' } else { c });
                }
                if *handle_chinese_chars {
                    let mut new = Vec::with_capacity(t.text.len());
                    for c in t.text.chars() {
                        if is_chinese(c) {
                            new.extend([(' ', 0), (c, 1), (' ', 1)]);
                        } else {
                            new.push((c, 0));
                        }
                    }
                    t.change_all(0, &new);
                }
                if strip_accents.unwrap_or(*lowercase) {
                    Normalizer::Nfd.run(t)?;
                    t.filter(|c| !unicode::is_nonspacing(c));
                }
                if *lowercase {
                    t.lowercase();
                }
            }
        }
        Ok(())
    }

    /// What becomes of a text.
    pub fn apply(&self, text: &str) -> Result<String, EncodeError> {
        let mut t = Text::default();
        t.set(text, 0..text.len());
        self.run(&mut t)?;
        Ok(t.text)
    }
}
