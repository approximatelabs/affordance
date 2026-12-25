//! How Unicode 9.0 decomposes, orders and composes characters, and the older lists of marks, punctuation
//! and control characters. Published tokenizers are defined with these, whatever Unicode says today.

use super::unicode_data as data;
use crate::onig::property;
use crate::onig::set::{Set, number};
use std::sync::LazyLock;

/// What the normal forms need to know of a character: its combining class in the low byte, and flags.
type Info = u16;
/// It may be the second of a pair that composes.
const SECOND: Info = 1 << 8;
/// NFC and NFKC can change it, or what is before it, whatever its class.
const NFC: Info = 1 << 9;
const NFKC: Info = 1 << 10;
/// It has a canonical or a compatibility decomposition.
const CANONICAL: Info = 1 << 11;
const COMPATIBLE: Info = 1 << 12;

/// A character of a normalized text, and how it relates to those of the text before: 0 when it takes the
/// place of the next one, 1 when it is new, and -n when it takes the place of the next one and n more after
/// that are gone.
pub type Change = (char, i32);

static FORMS: LazyLock<Forms> = LazyLock::new(Forms::read);
static MARKS: LazyLock<Set> = LazyLock::new(|| list(data::MARKS));
static NONSPACING: LazyLock<Set> = LazyLock::new(|| list(data::NONSPACING));
static PUNCTUATION: LazyLock<Set> = LazyLock::new(|| list(data::PUNCTUATION));
static OTHER: LazyLock<Set> = LazyLock::new(|| list(data::OTHER));

fn list(table: &str) -> Set {
    Set::read(table.as_bytes(), &mut 0)
}

/// A combining mark, for `StripAccents`.
pub fn is_mark(c: char) -> bool {
    MARKS.has(c.into())
}

/// A nonspacing mark, for `BertNormalizer`.
pub fn is_nonspacing(c: char) -> bool {
    NONSPACING.has(c.into())
}

pub fn is_punctuation(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_punctuation()
    } else {
        PUNCTUATION.has(c.into())
    }
}

/// A control, format or private use character.
pub fn is_other(c: char) -> bool {
    OTHER.has(c.into())
}

/// `\w` of the `regex` crate, in the Unicode version of the split patterns.
pub fn is_word(c: char) -> bool {
    static WORD: LazyLock<Set> = LazyLock::new(|| {
        let mut set = Set::span(0x200C, 0x200D);
        for name in ["Alphabetic", "M", "Nd", "Pc"] {
            set.add_all(&property(name).expect("a property that patterns know"));
        }
        set.tidy();
        set
    });
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        WORD.has(c.into())
    }
}

/// The tables of the normal forms.
struct Forms {
    /// The page of each 256 characters; page 0 is for those with nothing to say.
    page: Vec<u8>,
    pages: Vec<[Info; 256]>,
    canonical: Mapping,
    compatible: Mapping,
    /// The pairs that compose, in order, and what they make.
    pairs: Vec<(char, char, char)>,
}

/// Characters, in order, and the full decomposition of each.
struct Mapping {
    from: Vec<char>,
    start: Vec<u32>,
    to: Vec<char>,
}

fn character(code: u32) -> char {
    char::from_u32(code).expect("the tables hold characters")
}

impl Mapping {
    fn read(table: &str) -> Mapping {
        let (table, mut at) = (table.as_bytes(), 0);
        let mut m = Mapping {
            from: Vec::new(),
            start: vec![0],
            to: Vec::new(),
        };
        let mut code = 0;
        for _ in 0..number(table, &mut at) {
            code += number(table, &mut at);
            m.from.push(character(code));
            for _ in 0..number(table, &mut at) {
                m.to.push(character(number(table, &mut at)));
            }
            m.start.push(m.to.len() as u32);
        }
        m
    }

    fn get(&self, c: char) -> &[char] {
        let i = self.from.partition_point(|&x| x < c);
        &self.to[self.start[i] as usize..self.start[i + 1] as usize]
    }
}

const HANGUL: std::ops::RangeInclusive<char> = '\u{AC00}'..='\u{D7A3}';
/// The first syllable, and the numbers before the first leading, vowel and trailing part.
const S: u32 = 0xAC00;
const L: u32 = 0x1100;
const V: u32 = 0x1161;
const T: u32 = 0x11A7;

impl Forms {
    fn read() -> Forms {
        let (table, mut at) = (data::PAIRS.as_bytes(), 0);
        let mut first = 0;
        let pairs = (0..number(table, &mut at)).map(|_| {
            first += number(table, &mut at);
            let mut next = || character(number(table, &mut at));
            (character(first), next(), next())
        });
        let pairs = pairs.collect();
        let (canonical, compatible) = (Mapping::read(data::CANONICAL), Mapping::read(data::COMPATIBLE));
        let mut f = Forms {
            page: vec![0; 0x1100],
            pages: vec![[0; 256]],
            canonical,
            compatible,
            pairs,
        };

        let (table, mut at) = (data::CLASSES.as_bytes(), 0);
        let mut next = 0;
        for _ in 0..number(table, &mut at) {
            let lo = next + number(table, &mut at);
            next = lo + number(table, &mut at) + 1;
            let class = number(table, &mut at) as Info;
            (lo..next).for_each(|c| f.mark(c, class));
        }
        for i in 0..f.pairs.len() {
            f.mark(f.pairs[i].1.into(), SECOND | NFC | NFKC);
        }
        for c in (V..V + 21).chain(T + 1..T + 28) {
            f.mark(c, SECOND | NFC | NFKC);
        }
        for i in 0..f.canonical.from.len() {
            let c = f.canonical.from[i];
            f.mark(c.into(), CANONICAL);
            let mut parts = f.canonical.get(c).iter().map(|&x| (x, 1)).collect();
            f.compose(&mut parts);
            if !matches!(parts[..], [(made, _)] if made == c) {
                f.mark(c.into(), NFC | NFKC);
            }
        }
        for i in 0..f.compatible.from.len() {
            f.mark(f.compatible.from[i].into(), COMPATIBLE | NFKC);
        }
        f
    }

    fn mark(&mut self, code: u32, info: Info) {
        let page = &mut self.page[code as usize >> 8];
        if *page == 0 {
            *page = u8::try_from(self.pages.len()).expect("fewer pages than a byte counts");
            self.pages.push([0; 256]);
        }
        self.pages[usize::from(*page)][code as usize & 0xFF] |= info;
    }

    #[inline]
    fn info(&self, c: char) -> Info {
        let code = c as usize;
        self.pages[usize::from(self.page[code >> 8])][code & 0xFF]
    }

    fn class(&self, c: char) -> u8 {
        self.info(c) as u8
    }

    /// The character that two make together.
    fn pair(&self, a: char, b: char) -> Option<char> {
        if self.info(b) & SECOND == 0 {
            return None;
        }
        let (x, y) = (u32::from(a), u32::from(b));
        if (L..L + 19).contains(&x) && (V..V + 21).contains(&y) {
            return Some(character(S + ((x - L) * 21 + (y - V)) * 28));
        }
        if HANGUL.contains(&a) && (x - S).is_multiple_of(28) && (T + 1..T + 28).contains(&y) {
            return Some(character(x + (y - T)));
        }
        let i = self.pairs.binary_search_by(|p| (p.0, p.1).cmp(&(a, b))).ok()?;
        Some(self.pairs[i].2)
    }

    fn decompose(&self, text: &str, compatible: bool) -> Vec<Change> {
        let mut out = Vec::with_capacity(text.len());
        // Where the characters with a combining class start that have not been put in order.
        let mut marks = 0;
        let mut push = |c: char, by: i32| {
            if self.class(c) == 0 {
                self.order(&mut out[marks..]);
                out.push((c, by));
                marks = out.len();
            } else {
                out.push((c, by));
            }
        };
        for c in text.chars() {
            let info = self.info(c);
            let parts = match () {
                _ if compatible && info & COMPATIBLE != 0 => self.compatible.get(c),
                _ if info & CANONICAL != 0 => self.canonical.get(c),
                _ if HANGUL.contains(&c) => {
                    let s = u32::from(c) - S;
                    push(character(L + s / 588), 0);
                    push(character(V + s % 588 / 28), 1);
                    if !s.is_multiple_of(28) {
                        push(character(T + s % 28), 1);
                    }
                    continue;
                }
                _ => {
                    push(c, 0);
                    continue;
                }
            };
            for (i, &c) in parts.iter().enumerate() {
                push(c, i32::from(i > 0));
            }
        }
        self.order(&mut out[marks..]);
        out
    }

    /// Put characters with a combining class in the order of their classes.
    fn order(&self, marks: &mut [Change]) {
        if marks.len() > 1 {
            marks.sort_by_key(|&(c, _)| self.class(c));
        }
    }

    /// Compose decomposed characters.
    fn compose(&self, parts: &mut Vec<Change>) {
        let mut len = 0;
        // The last character without a class, and the class of the one before the next after it.
        let mut base: Option<usize> = None;
        let mut last = None;
        for i in 0..parts.len() {
            let (c, by) = parts[i];
            let class = self.class(c);
            if let Some(base) = base
                && last.is_none_or(|l| l < class)
                && let Some(made) = self.pair(parts[base].0, c)
            {
                parts[base] = (made, parts[base].1 + by - 1);
                continue;
            }
            parts[len] = (c, by);
            if class == 0 {
                (base, last) = (Some(len), None);
            } else {
                last = Some(class);
            }
            len += 1;
        }
        parts.truncate(len);
    }
}

/// NFD of a text, or NFKD when `compatible`.
pub fn decompose(text: &str, compatible: bool) -> Vec<Change> {
    FORMS.decompose(text, compatible)
}

/// NFC of a text, or NFKC when `compatible`.
pub fn compose(text: &str, compatible: bool) -> Vec<Change> {
    let mut parts = FORMS.decompose(text, compatible);
    FORMS.compose(&mut parts);
    parts
}

/// Whether [`compose`] certainly leaves a text as it is.
pub fn is_composed(text: &str, compatible: bool) -> bool {
    let flag = if compatible { NFKC } else { NFC };
    let bytes = text.as_bytes();
    let Some(mut at) = bytes.iter().position(|b| !b.is_ascii()) else {
        return true;
    };
    let forms = &*FORMS;
    let mut last = 0;
    while at < bytes.len() {
        if bytes[at] < 0x80 {
            // ASCII comes in runs.
            at += bytes[at..]
                .iter()
                .position(|b| !b.is_ascii())
                .unwrap_or(bytes.len() - at);
            last = 0;
            continue;
        }
        let c = text[at..].chars().next().expect("a character starts here");
        let info = forms.info(c);
        let class = info as u8;
        if info & flag != 0 || (class != 0 && class < last) {
            return false;
        }
        last = class;
        at += c.len_utf8();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(changes: &[Change]) -> String {
        changes.iter().map(|c| c.0).collect()
    }

    #[test]
    fn the_normal_forms_of_a_text_are_unicodes() {
        for (c, nfc, nfd, nfkc, nfkd) in [
            // The examples of Unicode's NormalizationTest.txt, part 0 and 1.
            ("\u{1E0A}", "\u{1E0A}", "D\u{307}", "\u{1E0A}", "D\u{307}"),
            (
                "\u{1E0A}\u{323}",
                "\u{1E0C}\u{307}",
                "D\u{323}\u{307}",
                "\u{1E0C}\u{307}",
                "D\u{323}\u{307}",
            ),
            ("\u{212B}", "\u{C5}", "A\u{30A}", "\u{C5}", "A\u{30A}"),
            ("\u{FB01}", "\u{FB01}", "\u{FB01}", "fi", "fi"),
            (
                "\u{D4DB}",
                "\u{D4DB}",
                "\u{1111}\u{1171}\u{11B6}",
                "\u{D4DB}",
                "\u{1111}\u{1171}\u{11B6}",
            ),
            (
                "\u{0958}",
                "\u{0915}\u{093C}",
                "\u{0915}\u{093C}",
                "\u{0915}\u{093C}",
                "\u{0915}\u{093C}",
            ),
            (
                "a\u{5AE}\u{300}\u{0315}b",
                "à\u{5AE}\u{315}b",
                "a\u{5AE}\u{300}\u{315}b",
                "à\u{5AE}\u{315}b",
                "a\u{5AE}\u{300}\u{315}b",
            ),
            ("\u{3392}", "\u{3392}", "\u{3392}", "MHz", "MHz"),
        ] {
            assert_eq!(text(&compose(c, false)), nfc, "NFC of {c:?}");
            assert_eq!(text(&decompose(c, false)), nfd, "NFD of {c:?}");
            assert_eq!(text(&compose(c, true)), nfkc, "NFKC of {c:?}");
            assert_eq!(text(&decompose(c, true)), nfkd, "NFKD of {c:?}");
        }
    }

    #[test]
    fn changes_say_what_became_of_the_characters() {
        assert_eq!(compose("xe\u{301}y", false), [('x', 0), ('é', -1), ('y', 0)]);
        assert_eq!(decompose("é", false), [('e', 0), ('\u{301}', 1)]);
        assert_eq!(compose("é\u{316}", false), [('é', 0), ('\u{316}', 0)]);
        assert_eq!(compose("㎒", true), [('M', 0), ('H', 1), ('z', 1)]);
    }

    #[test]
    fn a_text_known_to_be_composed_stays_as_it_is() {
        // Every character by itself, and with an accent before and after it.
        for c in (0..=0x10FFFF).filter_map(char::from_u32) {
            for text in [format!("{c}"), format!("a\u{316}{c}"), format!("{c}\u{316}")] {
                for compatible in [false, true] {
                    if is_composed(&text, compatible) {
                        let same = compose(&text, compatible).into_iter().eq(text.chars().map(|c| (c, 0)));
                        assert!(same, "{text:?}, compatible: {compatible}");
                    }
                }
            }
        }
        for (text, known) in [
            ("नमस्ते", true),
            ("น้ำ", true),
            ("ệ", true),
            ("e\u{301}", false),
            ("a\u{301}\u{316}", false),
        ] {
            assert_eq!(is_composed(text, false), known, "{text}");
        }
    }
}
