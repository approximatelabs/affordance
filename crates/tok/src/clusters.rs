//! Extended grapheme clusters of Unicode 17.0: the characters that a reader sees as one.

use super::unicode_data as data;
use crate::onig::set::number;
use std::sync::LazyLock;

/// What a character does to the cluster it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Other,
    Return,
    Newline,
    Control,
    /// It goes on with the cluster before it. A linker joins the consonant before it to the next one, and the
    /// zero width non-joiner keeps two apart.
    Extend,
    Linker,
    Nonjoiner,
    Consonant,
    Prepend,
    Spacing,
    /// Hangul: a leading, vowel or trailing part, and syllables without and with a trailing part.
    Lead,
    Vowel,
    Trail,
    Open,
    Closed,
    Regional,
    Joiner,
    Picture,
}

/// In the order of the table's numbers.
const KINDS: [Kind; 13] = [
    Kind::Control,
    Kind::Extend,
    Kind::Linker,
    Kind::Nonjoiner,
    Kind::Consonant,
    Kind::Prepend,
    Kind::Spacing,
    Kind::Lead,
    Kind::Vowel,
    Kind::Trail,
    Kind::Regional,
    Kind::Joiner,
    Kind::Picture,
];

/// The last character of each range in the table, the first, and their kind.
static RANGES: LazyLock<Vec<(u32, u32, Kind)>> = LazyLock::new(|| {
    let (table, mut at) = (data::CLUSTERS.as_bytes(), 0);
    let mut next = 0;
    let ranges = (0..number(table, &mut at)).map(|_| {
        let first = next + number(table, &mut at);
        let last = first + number(table, &mut at);
        next = last + 1;
        (last, first, KINDS[number(table, &mut at) as usize])
    });
    ranges.collect()
});

fn kind_of(c: char) -> Kind {
    match c {
        '\r' => Kind::Return,
        '\n' => Kind::Newline,
        '\0'..='\x1F' => Kind::Control,
        ' '..='~' => Kind::Other,
        '\u{AC00}'..='\u{D7A3}' if (u32::from(c) - 0xAC00).is_multiple_of(28) => Kind::Open,
        '\u{AC00}'..='\u{D7A3}' => Kind::Closed,
        _ => {
            let c = u32::from(c);
            let range = RANGES.get(RANGES.partition_point(|r| r.0 < c));
            range.filter(|r| r.1 <= c).map_or(Kind::Other, |r| r.2)
        }
    }
}

/// Where the cluster that starts a text ends.
pub fn first_end(text: &str) -> usize {
    use Kind::*;
    let mut chars = text.char_indices();
    let Some((_, first)) = chars.next() else { return 0 };
    let mut last = kind_of(first);
    // What the cluster ends in so far: how many regional indicators, a pictograph with nothing but extending
    // characters after it, one with a joiner after that, and a consonant, which may be linked to the next one.
    let mut regional = usize::from(last == Regional);
    let mut picture = last == Picture;
    let mut joined = false;
    let mut consonant = (last == Consonant).then_some(false);
    for (at, c) in chars {
        let next = kind_of(c);
        let goes_on = match (last, next) {
            (Return, Newline) => true,
            (Return | Newline | Control, _) | (_, Return | Newline | Control) => false,
            (Lead, Lead | Vowel | Open | Closed) | (Vowel | Open, Vowel | Trail) | (Trail | Closed, Trail) => true,
            (_, Extend | Linker | Nonjoiner | Joiner | Spacing) | (Prepend, _) => true,
            (_, Consonant) => consonant == Some(true),
            (Joiner, Picture) => joined,
            (Regional, Regional) => regional % 2 == 1,
            _ => false,
        };
        if !goes_on {
            return at;
        }
        regional = if next == Regional { regional + 1 } else { 0 };
        joined = picture && next == Joiner;
        picture = next == Picture || picture && matches!(next, Extend | Linker | Nonjoiner);
        consonant = match next {
            Consonant => Some(false),
            Linker => consonant.map(|_| true),
            Extend | Joiner => consonant,
            _ => None,
        };
        last = next;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cluster_ends_where_unicode_says() {
        let ends = |text: &str| {
            let mut at = 0;
            let mut parts = Vec::new();
            while at < text.len() {
                let end = at + first_end(&text[at..]);
                parts.push(text[at..end].to_string());
                at = end;
            }
            parts.join("|")
        };
        for (text, expected) in [
            ("ab", "a|b"),
            ("\r\n\n\r", "\r\n|\n|\r"),
            ("e\u{301}\u{323}x", "e\u{301}\u{323}|x"),
            ("\u{301}a\n\u{301}", "\u{301}|a|\n|\u{301}"),
            // Hangul as parts and as syllables.
            (
                "\u{1100}\u{1161}\u{11A8}\u{1100}가\u{11A8}각\u{1161}",
                "\u{1100}\u{1161}\u{11A8}|\u{1100}가\u{11A8}|각|\u{1161}",
            ),
            // Flags are pairs.
            ("🇩🇪🇫🇷🇮a", "🇩🇪|🇫🇷|🇮|a"),
            // Pictographs with a joiner between them, and without.
            (
                "👩\u{200D}🔬👩🔬a\u{200D}🔬👩\u{FE0F}\u{200D}🔬",
                "👩\u{200D}🔬|👩|🔬|a\u{200D}|🔬|👩\u{FE0F}\u{200D}🔬",
            ),
            // Consonants with a virama between them, and one that a non-joiner keeps apart.
            ("क्षि", "क्षि"),
            ("क\u{94D}\u{200D}षकष", "क\u{94D}\u{200D}ष|क|ष"),
            ("क\u{94D}\u{200C}ष", "क\u{94D}\u{200C}|ष"),
            ("\u{600}5\u{600}\n", "\u{600}5|\u{600}|\n"),
        ] {
            assert_eq!(ends(text), expected, "{text:?}");
        }
    }
}
