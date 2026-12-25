//! Cutting a text into pieces: `Split` and the pre-tokenizers like it. A cut text is a list of the ends of
//! its pieces in order; one that is thrown away has [`DROPPED`] in its end.

use super::EncodeError;
use super::config::{Behavior, Pattern};
use crate::onig::{Place, Regex, Scratch};

/// Set in the end of a piece that is not part of the output.
pub const DROPPED: u32 = 1 << 31;
/// How many ends are handed over at a time.
pub const BLOCK: usize = 256;

/// The end of a text of `len` bytes, as an end of its last piece. An error when there is no room for it beside
/// [`DROPPED`].
pub fn last_end(len: usize) -> Result<u32, EncodeError> {
    let end = u32::try_from(len).ok().filter(|end| end & DROPPED == 0);
    end.ok_or(EncodeError::TextTooLong { len })
}

/// A text or a regular expression to look for.
#[derive(Clone, Debug)]
pub struct Find {
    pub pattern: Pattern,
    /// For a regular expression, and for the empty text, which is everywhere.
    pub regex: Option<Regex>,
}

impl TryFrom<Pattern> for Find {
    type Error = String;
    fn try_from(pattern: Pattern) -> Result<Find, String> {
        let source = match &pattern {
            Pattern::Regex(source) => Some(source.as_str()),
            Pattern::String(text) => text.is_empty().then_some(""),
        };
        let compile = |s| Regex::new(s).map_err(|e| format!("the pattern {s:?} cannot be used: {e}"));
        Ok(Find {
            regex: source.map(compile).transpose()?,
            pattern,
        })
    }
}

impl Find {
    pub fn text(text: &str) -> Find {
        Find {
            pattern: Pattern::String(text.into()),
            regex: None,
        }
    }

    /// Whether it is one character.
    pub fn is_character(&self) -> bool {
        self.regex.is_none() && matches!(&self.pattern, Pattern::String(text) if text.chars().count() == 1)
    }

    /// Whether it is somewhere in a text. For a regular expression that takes looking for it.
    pub fn is_in(&self, text: &str) -> Option<bool> {
        match &self.pattern {
            Pattern::String(what) if self.regex.is_none() => Some(text.contains(what.as_str())),
            _ => None,
        }
    }

    /// Call `found` with the start and the end of each match. An empty text has none.
    pub fn each(&self, s: &mut Scratch, text: &str, mut found: impl FnMut(usize, usize)) -> Result<(), EncodeError> {
        match (&self.regex, &self.pattern) {
            (Some(regex), _) => {
                let mut place = Place::START;
                while !text.is_empty()
                    && let Some((start, end)) = regex.next(s, text, &mut place)?
                {
                    found(start, end);
                }
            }
            (None, Pattern::String(what) | Pattern::Regex(what)) => {
                text.match_indices(what.as_str())
                    .for_each(|(at, _)| found(at, at + what.len()));
            }
        }
        Ok(())
    }
}

/// How one pre-tokenizer cuts.
#[derive(Clone, Debug)]
pub enum Cut {
    /// With `invert`, what lies between the matches counts as the matches.
    Pattern {
        find: Find,
        behavior: Behavior,
        invert: bool,
    },
    /// At characters of one kind, each a match.
    Chars { are: fn(char) -> bool, behavior: Behavior },
    /// After every so many characters.
    Length(usize),
}

impl Cut {
    /// The regular expression, when each match is a piece, and what to add to the end of what lies between two.
    fn quick(&self) -> Option<(&Regex, u32)> {
        let Cut::Pattern { find, behavior, invert } = self else {
            return None;
        };
        let gap = match (behavior, invert) {
            (Behavior::Isolated, _) => 0,
            (Behavior::Removed, true) => DROPPED,
            _ => return None,
        };
        find.regex.as_ref().map(|regex| (regex, gap))
    }

    /// Cut `text` and hand over the ends of its pieces, up to [`BLOCK`] at a time in `block` when that is quick.
    pub fn blocks(
        &self,
        s: &mut Scratch,
        text: &str,
        block: &mut [u32],
        mut f: impl FnMut(&[u32]) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
        last_end(text.len())?;
        if let Some((regex, gap)) = self.quick() {
            let mut place = Place::START;
            while let count @ 1.. = regex.cut(s, text, &mut place, gap, block)? {
                f(&block[..count])?;
            }
            Ok(())
        } else {
            let mut ends = Vec::new();
            self.run(s, text, 0, &mut ends)?;
            f(&ends)
        }
    }

    /// Cut `text`, which starts at `base`, and append the ends of its pieces.
    pub fn run(&self, s: &mut Scratch, text: &str, base: usize, ends: &mut Vec<u32>) -> Result<(), EncodeError> {
        last_end(base + text.len())?;
        if let Some((regex, gap)) = self.quick() {
            let mut place = Place::START;
            loop {
                let from = ends.len();
                // There are no more pieces than bytes.
                ends.resize(from + BLOCK.min(text.len() + 1), 0);
                let count = regex.cut(s, text, &mut place, gap, &mut ends[from..])?;
                ends.truncate(from + count);
                if count == 0 {
                    return Ok(());
                }
                ends[from..].iter_mut().for_each(|end| *end += base as u32);
            }
        }
        match self {
            Cut::Pattern { find, behavior, invert } => {
                let mut pieces = Pieces {
                    ends,
                    behavior: *behavior,
                    invert: *invert,
                    base,
                    at: 0,
                    last: None,
                };
                find.each(s, text, |start, end| pieces.found(start, end))?;
                pieces.finish(text.len());
            }
            Cut::Chars { are, behavior } => {
                let mut pieces = Pieces {
                    ends,
                    behavior: *behavior,
                    invert: false,
                    base,
                    at: 0,
                    last: None,
                };
                for (at, c) in text.char_indices().filter(|x| are(x.1)) {
                    pieces.found(at, at + c.len_utf8());
                }
                pieces.finish(text.len());
            }
            Cut::Length(most) => {
                let mut chars = text.char_indices().skip(*most).step_by((*most).max(1));
                ends.extend(std::iter::from_fn(|| chars.next().map(|(at, _)| (base + at) as u32)));
                ends.push((base + text.len()) as u32);
            }
        }
        Ok(())
    }
}

/// Puts matches and what lies between them together to pieces.
struct Pieces<'a> {
    ends: &'a mut Vec<u32>,
    behavior: Behavior,
    invert: bool,
    base: usize,
    /// Where the last match ends.
    at: usize,
    /// The end of the last match or of what lies before the next, and whether it counts as a match. Whether
    /// a piece ends there depends on what comes next.
    last: Option<(usize, bool)>,
}

impl Pieces<'_> {
    fn found(&mut self, start: usize, end: usize) {
        if start > self.at {
            self.turn(start, self.invert);
        }
        self.turn(end, !self.invert);
        self.at = end;
    }

    fn finish(mut self, len: usize) {
        if len > self.at {
            self.turn(len, self.invert);
        }
        if let Some((end, is_match)) = self.last {
            self.close(end, is_match);
        }
    }

    #[inline]
    fn turn(&mut self, end: usize, is_match: bool) {
        if let Some((at, before)) = self.last.replace((end, is_match)) {
            let apart = match self.behavior {
                Behavior::Removed | Behavior::Isolated => true,
                Behavior::Contiguous => is_match != before,
                // A match belongs to what comes before it, unless that is a match too.
                Behavior::MergedWithPrevious => !is_match || before,
                Behavior::MergedWithNext => !before || is_match,
            };
            if apart {
                self.close(at, before);
            }
        }
    }

    /// A piece ends here, unless it is empty.
    #[inline]
    fn close(&mut self, end: usize, is_match: bool) {
        let end = (self.base + end) as u32;
        if self.ends.last().map_or(self.base as u32, |e| e & !DROPPED) != end {
            let gone = is_match && self.behavior == Behavior::Removed;
            self.ends.push(end | if gone { DROPPED } else { 0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(cut: &Cut, text: &str) -> Vec<String> {
        let mut ends = Vec::new();
        cut.run(&mut Scratch::default(), text, 0, &mut ends)
            .expect("few ways to match");
        let mut at = 0;
        let pieces = ends.iter().map(|&e| {
            let piece = &text[at..(e & !DROPPED) as usize];
            at += piece.len();
            if e & DROPPED != 0 {
                format!("({piece})")
            } else {
                piece.to_string()
            }
        });
        pieces.collect()
    }

    fn by(pattern: Pattern, behavior: Behavior, invert: bool) -> Cut {
        Cut::Pattern {
            find: pattern.try_into().expect("a pattern"),
            behavior,
            invert,
        }
    }

    #[test]
    fn each_behavior_says_where_a_match_goes() {
        let dashes = Cut::Chars {
            are: |c| c == '-',
            behavior: Behavior::Removed,
        };
        assert_eq!(cut(&dashes, "a-b"), ["a", "(-)", "b"]);
        for (behavior, pieces, inverted) in [
            (
                Behavior::Removed,
                "the (-) final (-) (-) countdown",
                "the (-) final (--) countdown",
            ),
            (
                Behavior::Isolated,
                "the - final - - countdown",
                "the - final -- countdown",
            ),
            (
                Behavior::MergedWithPrevious,
                "the- final- - countdown",
                "the- final-- countdown",
            ),
            (
                Behavior::MergedWithNext,
                "the -final - -countdown",
                "the -final --countdown",
            ),
            (
                Behavior::Contiguous,
                "the - final -- countdown",
                "the - final -- countdown",
            ),
        ] {
            let text = "the-final--countdown";
            for pattern in [Pattern::String("-".into()), Pattern::Regex("-".into())] {
                assert_eq!(cut(&by(pattern, behavior, false), text).join(" "), pieces);
            }
            // What lies between the words comes in one stretch.
            let words = by(Pattern::Regex("[^-]+".into()), behavior, true);
            assert_eq!(cut(&words, text).join(" "), inverted, "{behavior:?}, inverted");
        }
    }

    #[test]
    fn empty_matches_cut_without_making_a_piece() {
        assert_eq!(
            cut(&by(Pattern::Regex("(?=b)".into()), Behavior::Isolated, false), "abab"),
            ["a", "ba", "b"]
        );
        assert_eq!(
            cut(&by(Pattern::String(String::new()), Behavior::Isolated, false), "aé"),
            ["a", "é"]
        );
    }

    #[test]
    fn a_length_counts_characters() {
        assert_eq!(cut(&Cut::Length(2), "aébcd"), ["aé", "bc", "d"]);
        assert_eq!(cut(&Cut::Length(5), "aébcd"), ["aébcd"]);
    }

    #[test]
    fn a_pattern_that_cannot_be_used_is_named() {
        let error = Find::try_from(Pattern::Regex("(a".into())).unwrap_err();
        assert!(error.contains(r#"the pattern "(a" cannot be used"#), "{error}");
    }

    #[test]
    fn a_text_that_has_no_room_for_its_ends_is_refused() {
        assert_eq!(last_end(DROPPED as usize - 1), Ok(DROPPED - 1));
        for len in [DROPPED as usize, usize::MAX] {
            let error = last_end(len).unwrap_err();
            assert_eq!(error, EncodeError::TextTooLong { len });
            assert!(error.to_string().contains("shorter than 2 GiB"), "{error}");
        }
    }
}
