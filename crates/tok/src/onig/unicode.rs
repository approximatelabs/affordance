//! Character types, properties and case folding as Oniguruma has them, read from the tables in
//! [`super::data`].

use super::data;
use super::set::{Set, number};
use std::sync::OnceLock;

/// Which option of a pattern limits a character type to ASCII.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Limit {
    Never,
    Word,
    Digit,
    Space,
    /// Only the option for all POSIX brackets.
    Posix,
}

/// A character type or a property.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Kind {
    /// Where its ranges start in the table.
    at: usize,
    limit: Limit,
}

/// The options that keep character types to ASCII.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Ascii {
    pub word: bool,
    pub digit: bool,
    pub space: bool,
    pub posix: bool,
}

impl Kind {
    pub const WORD: Kind = Kind {
        at: data::WORD,
        limit: Limit::Word,
    };
    pub const DIGIT: Kind = Kind {
        at: data::DIGIT,
        limit: Limit::Digit,
    };
    pub const SPACE: Kind = Kind {
        at: data::SPACE,
        limit: Limit::Space,
    };
    pub const XDIGIT: Kind = Kind {
        at: data::XDIGIT,
        limit: Limit::Posix,
    };

    /// The type `[[:name:]]` stands for.
    pub fn posix(name: &str) -> Option<Kind> {
        let at = match name {
            "word" => return Some(Kind::WORD),
            "digit" => return Some(Kind::DIGIT),
            "space" => return Some(Kind::SPACE),
            "xdigit" => return Some(Kind::XDIGIT),
            "ascii" => {
                return Some(Kind {
                    at: data::ASCII,
                    limit: Limit::Never,
                });
            }
            "alnum" => data::ALNUM,
            "alpha" => data::ALPHA,
            "blank" => data::BLANK,
            "cntrl" => data::CNTRL,
            "graph" => data::GRAPH,
            "lower" => data::LOWER,
            "print" => data::PRINT,
            "punct" => data::PUNCT,
            "upper" => data::UPPER,
            _ => return None,
        };
        Some(Kind {
            at,
            limit: Limit::Posix,
        })
    }

    /// The property `\p{name}` stands for. Case, blanks, hyphens and underscores do not matter.
    pub fn property(name: &str) -> Option<Kind> {
        let mut key = String::from("|");
        for c in name.chars().filter(|c| !matches!(c, ' ' | '-' | '_')) {
            if !c.is_ascii_alphanumeric() {
                return None;
            }
            key.push(c.to_ascii_lowercase());
        }
        let limit = match &key[1..] {
            "" => return None,
            "word" => Limit::Word,
            "digit" => Limit::Digit,
            "space" => Limit::Space,
            "alnum" | "alpha" | "blank" | "cntrl" | "graph" | "lower" | "newline" | "posixpunct" | "print"
            | "upper" | "xdigit" => Limit::Posix,
            _ => Limit::Never,
        };
        key.push('=');
        let rest = &data::NAMES[data::NAMES.find(&key)? + key.len()..];
        let at = rest[..rest.find('|')?].parse().ok()?;
        Some(Kind { at, limit })
    }

    /// The code points of the type, under the options `ascii`.
    pub fn set(self, ascii: Ascii) -> Set {
        self.limited(Set::read(data::RANGES.as_bytes(), &mut { self.at }), ascii)
    }

    fn limited(self, set: Set, ascii: Ascii) -> Set {
        let limited = match self.limit {
            Limit::Never => false,
            Limit::Word => ascii.word || ascii.posix,
            Limit::Digit => ascii.digit || ascii.posix,
            Limit::Space => ascii.space || ascii.posix,
            Limit::Posix => ascii.posix,
        };
        if limited { set.meet(&Set::span(0, 127)) } else { set }
    }

    /// The code points of the type where it stands outside a class. Oniguruma then asks a table of
    /// its own whether a code point below 256 is a word character, which has superscripts and
    /// fractions as well.
    pub fn set_outside_class(self, ascii: Ascii) -> Set {
        if self != Kind::WORD {
            return self.set(ascii);
        }
        self.limited(word_characters(), ascii)
    }
}

/// The characters that `\b` and `\w` outside a class count as word characters.
pub fn word_characters() -> Set {
    let mut set = Kind::WORD.set(Ascii::default());
    for (lo, hi) in [(0xB2, 0xB3), (0xB9, 0xB9), (0xBC, 0xBE)] {
        set.add(lo, hi);
    }
    set.tidy();
    set
}

/// Characters that count as one, two or three others when case does not matter.
pub struct Fold {
    /// What they fold to; 0 past the end.
    pub to: [u32; 3],
    pub from: Vec<u32>,
}

impl Fold {
    /// How many characters they fold to.
    pub fn len(&self) -> usize {
        self.to.iter().take_while(|&&c| c != 0).count()
    }

    fn members(&self) -> Set {
        let mut set = Set::default();
        for &c in &self.from {
            set.add(c, c);
        }
        set.tidy();
        set
    }
}

/// Oniguruma's case folding.
pub struct Folds {
    pub entries: Vec<Fold>,
    /// The entry each character folds by, in order of the characters.
    of: Vec<(u32, u32)>,
    /// The entry for what is folded to, in order.
    to: Vec<([u32; 3], u32)>,
}

/// What stands for one or more characters of a pattern when case does not matter.
pub struct Way {
    /// How many characters of the pattern it stands for.
    pub take: usize,
    /// Any one of these.
    pub one: Set,
    /// Or the characters this entry folds to, each in any spelling.
    pub long: Option<usize>,
}

pub fn folds() -> &'static Folds {
    static FOLDS: OnceLock<Folds> = OnceLock::new();
    FOLDS.get_or_init(|| {
        let (table, mut at) = (data::FOLDS.as_bytes(), 0);
        let (mut entries, mut of, mut keys) = (Vec::new(), Vec::new(), Vec::new());
        for n in 1..=3 {
            for _ in 0..number(table, &mut at) {
                let mut to = [0; 3];
                to[..n].fill_with(|| number(table, &mut at));
                let count = number(table, &mut at);
                let from: Vec<u32> = (0..count).map(|_| number(table, &mut at)).collect();
                let i = entries.len() as u32;
                of.extend(from.iter().map(|&c| (c, i)));
                keys.push((to, i));
                entries.push(Fold { to, from });
            }
        }
        of.sort_unstable();
        keys.sort_unstable();
        Folds { entries, of, to: keys }
    })
}

impl Folds {
    fn entry_of(&self, c: u32) -> Option<usize> {
        self.of
            .binary_search_by_key(&c, |e| e.0)
            .ok()
            .map(|i| self.of[i].1 as usize)
    }

    fn entry_to(&self, to: [u32; 3]) -> Option<usize> {
        self.to
            .binary_search_by_key(&to, |e| e.0)
            .ok()
            .map(|i| self.to[i].1 as usize)
    }

    /// The one character `c` folds to, or itself.
    fn simple(&self, c: u32) -> u32 {
        self.entry_of(c)
            .map(|i| &self.entries[i])
            .filter(|e| e.len() == 1)
            .map_or(c, |e| e.to[0])
    }

    /// Whether a character folds to another one.
    pub fn changes(&self, c: u32) -> bool {
        self.entry_of(c).is_some()
    }

    /// Whether two characters are the same but for case.
    pub fn same(&self, a: u32, b: u32) -> bool {
        let entry = |c| self.entry_of(c).or_else(|| self.entry_to([c, 0, 0]));
        a == b || entry(a).is_some() && entry(a) == entry(b)
    }

    /// `c`, which others may fold to, and those others.
    pub fn spellings(&self, c: u32) -> Set {
        let mut set = self
            .entry_to([c, 0, 0])
            .map(|i| self.entries[i].members())
            .unwrap_or_default();
        set.add(c, c);
        set.tidy();
        set
    }

    /// What the character at `i` of a text stands for, with the one or two after it when they fold
    /// together and `alone` is not set. `None` when it stands only for itself.
    pub fn at(&self, text: &[u32], i: usize, alone: bool) -> Option<Way> {
        let together = |take, long: usize| Way {
            take,
            one: self.entries[long].members(),
            long: Some(long),
        };
        if !alone && i + 1 < text.len() {
            let (a, b) = (self.simple(text[i]), self.simple(text[i + 1]));
            let three = text.get(i + 2).and_then(|&c| self.entry_to([a, b, self.simple(c)]));
            if let Some(long) = three {
                return Some(together(3, long));
            }
            if let Some(long) = self.entry_to([a, b, 0]) {
                return Some(together(2, long));
            }
        }
        if let Some(k) = self.entry_of(text[i]) {
            let entry = &self.entries[k];
            if entry.len() == 1 {
                return Some(Way {
                    take: 1,
                    one: self.spellings(entry.to[0]),
                    long: None,
                });
            }
            return Some(Way {
                take: 1,
                one: entry.members(),
                long: (!alone).then_some(k),
            });
        }
        self.entry_to([text[i], 0, 0])?;
        Some(Way {
            take: 1,
            one: self.spellings(text[i]),
            long: None,
        })
    }

    /// Add to a class every character that differs from one of its own by case alone. Returns the
    /// entries by which a member folds to more than one character.
    pub fn close(&self, set: &mut Set) -> Vec<usize> {
        let (mut long, mut more) = (Vec::new(), Set::default());
        for (i, entry) in self.entries.iter().enumerate() {
            let one = entry.len() == 1;
            if !one && !more.is_empty() {
                // What folds to one character is complete, and may itself fold to more.
                set.add_all(&std::mem::take(&mut more));
                set.tidy();
            }
            if !(one && set.has(entry.to[0]) || entry.from.iter().any(|&c| set.has(c))) {
                continue;
            }
            if one {
                more.add(entry.to[0], entry.to[0]);
            } else {
                long.push(i);
            }
            for &c in &entry.from {
                more.add(c, c);
            }
        }
        set.add_all(&more);
        set.tidy();
        long
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_is_found_by_any_spelling_of_its_name() {
        let han = Kind::property("Han").expect("Han");
        assert_eq!(Kind::property("H-a_N "), Some(han));
        assert!(han.set(Ascii::default()).has(0x4E2D));
        assert_eq!(
            Kind::property("in greek and coptic"),
            Kind::property("In_Greek_And-Coptic")
        );
        for name in ["", "-", "nosuch", "Hán", "han=", "|han"] {
            assert_eq!(Kind::property(name), None, "{name}");
        }
    }

    #[test]
    fn options_keep_types_to_ascii_but_not_properties() {
        let digits = |name, ascii| Kind::property(name).expect(name).set(ascii).has(0x661);
        assert!(
            digits("digit", Ascii::default())
                && digits(
                    "Nd",
                    Ascii {
                        digit: true,
                        ..Ascii::default()
                    }
                )
        );
        assert!(!digits(
            "digit",
            Ascii {
                digit: true,
                ..Ascii::default()
            }
        ));
        assert!(!digits(
            "digit",
            Ascii {
                posix: true,
                ..Ascii::default()
            }
        ));
    }

    #[test]
    fn superscripts_are_word_characters_only_outside_a_class() {
        let ascii = Ascii::default();
        assert!(!Kind::WORD.set(ascii).has(0xB2) && Kind::WORD.set_outside_class(ascii).has(0xB2));
    }

    #[test]
    fn characters_that_differ_by_case_alone_stand_for_each_other() {
        let code = |s: &str| s.chars().map(u32::from).collect::<Vec<_>>();
        let k = folds().at(&code("k"), 0, false).expect("k");
        assert_eq!((k.take, k.long), (1, None));
        assert!("kK\u{212A}".chars().all(|c| k.one.has(c.into())) && !k.one.has('j'.into()));
        assert!(folds().at(&code("4"), 0, false).is_none());
        // `ss` may be written as one character, except inside a look-behind.
        let s = folds().at(&code("sS"), 0, false).expect("ss");
        assert!(s.take == 2 && s.one.has(0xDF) && s.long.is_some());
        let one = folds().at(&code("sS"), 0, true).expect("s");
        assert!(one.take == 1 && one.one.has('S'.into()) && one.one.has(0x17F) && one.long.is_none());
    }

    #[test]
    fn case_folding_a_class_adds_its_other_spellings() {
        let mut k = Set::one('K'.into());
        assert!(folds().close(&mut k).is_empty());
        assert!(k.has('k'.into()) && k.has(0x212A) && !k.has('j'.into()));
        let mut s = Set::one(0xDF);
        assert_eq!(folds().close(&mut s).len(), 1);
        assert!(s.has(0x1E9E) && !s.has('s'.into()));
    }
}
