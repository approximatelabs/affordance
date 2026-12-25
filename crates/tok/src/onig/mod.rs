//! The regular expressions that published tokenizers split text with: Oniguruma's Ruby syntax,
//! matched as Oniguruma matches it.

mod ast;
mod class;
mod data;
mod parse;
mod prog;
pub mod set;
mod shape;
#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
mod simd;
mod tree;
mod unicode;
mod vm;

use class::Portable;
#[cfg(target_arch = "x86_64")]
use simd::Avx2;
use std::fmt;
use std::sync::Arc;
pub use vm::{Place, Scratch};

/// A pattern has more ways to match a text than are tried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacktrackLimit {
    /// The pattern as it is written.
    pub pattern: String,
    /// How often a match from one place could go back.
    pub limit: u32,
}

/// Why a search ended without an answer. It is one pointer, so that the results of the matcher stay small.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchError(pub Box<BacktrackLimit>);

impl fmt::Display for MatchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let BacktrackLimit { pattern, limit } = &*self.0;
        write!(
            f,
            "the split pattern {pattern:?} has more ways to match a text than can be tried ({limit}): \
             write it so that a text can match in fewer ways, for example without a repeat inside another repeat"
        )
    }
}

impl std::error::Error for MatchError {}

/// The characters that `\p{name}` stands for.
pub fn property(name: &str) -> Option<set::Set> {
    unicode::Kind::property(name).map(|kind| kind.set(unicode::Ascii::default()))
}

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Regex {
    prog: Arc<prog::Prog>,
    /// There when the processor has the instructions.
    #[cfg(target_arch = "x86_64")]
    avx2: Option<Avx2>,
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, String> {
        let node = parse::parse(pattern)?;
        if let Some(what) = shape::oddity(&node) {
            return Err(format!("{what} is not supported"));
        }
        Ok(Regex {
            prog: Arc::new(prog::compile(pattern, &shape::simplify(node))?),
            #[cfg(target_arch = "x86_64")]
            avx2: Avx2::detect(),
        })
    }

    /// The next match: where it starts and ends. `place` starts as [`Place::START`] and moves on. An
    /// empty match where the one before ended does not count. An error when a match from one place goes
    /// back more often than `s` allows.
    pub fn next(&self, s: &mut Scratch, text: &str, place: &mut Place) -> Result<Option<(usize, usize)>, MatchError> {
        #[cfg(target_arch = "x86_64")]
        if let Some(avx2) = self.avx2 {
            return avx2.next(&self.prog, s, text, place);
        }
        self.prog.next(Portable, s, text, place)
    }

    /// Cut a text at both ends of every match, from `place` on. Writes to `ends`, which has room for at least
    /// two, where the pieces end, with `gap` added for what lies between two matches. Returns how many there
    /// are: none after the end of the text, which is no longer than `gap` leaves room for. An error as for
    /// [`Regex::next`].
    pub fn cut(
        &self,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
        gap: u32,
        ends: &mut [u32],
    ) -> Result<usize, MatchError> {
        #[cfg(target_arch = "x86_64")]
        if let Some(avx2) = self.avx2 {
            return avx2.cut(&self.prog, s, text, place, gap, ends);
        }
        self.prog.cut(Portable, s, text, place, gap, ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patterns of GPT-2, Llama 3 and gpt-oss.
    const GPT2: &str = r"'s|'t|'re|'ve|'m|'ll|'d| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+|\s+(?!\S)|\s+";
    const LLAMA3: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";
    const GPT_OSS: &str = r"[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]*[\p{Ll}\p{Lm}\p{Lo}\p{M}]+(?i:'s|'t|'re|'ve|'m|'ll|'d)?|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]+[\p{Ll}\p{Lm}\p{Lo}\p{M}]*(?i:'s|'t|'re|'ve|'m|'ll|'d)?|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n/]*|\s*[\r\n]+|\s+(?!\S)|\s+";

    fn regex(pattern: &str) -> Regex {
        Regex::new(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"))
    }

    fn matches(regex: &Regex, text: &str) -> Vec<(usize, usize)> {
        let (mut s, mut place) = (Scratch::default(), Place::START);
        std::iter::from_fn(|| regex.next(&mut s, text, &mut place).expect("few ways to match")).collect()
    }

    fn found<'a>(pattern: &str, text: &'a str) -> Vec<&'a str> {
        let all = matches(&regex(pattern), text);
        all.into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    /// Texts of up to 300 pieces: words, white space, digits and signs, of ASCII and beyond it.
    fn texts() -> impl Iterator<Item = String> {
        let bits = [
            "a",
            "The",
            "tokenizer",
            "HTTPServer",
            "it's",
            "WE'LL",
            "x'Re",
            "'",
            " ",
            " ",
            " ",
            " ",
            "  ",
            "\t",
            "\n",
            "\r\n",
            "\n\n",
            "\u{a0}",
            "\u{3000}",
            "0",
            "42",
            "123456",
            ".",
            ", ",
            "!?",
            "()",
            "{\"",
            "</",
            "_",
            "/",
            "é",
            "Éa",
            "ß",
            "\u{212a}",
            "\u{17f}",
            "Ж",
            "привет",
            "中文",
            "が",
            "한국",
            "العربية",
            "e\u{301}",
            "\u{94d}",
            "ǅ",
            "ʰ",
            "²",
            "٣",
            "€",
            "—",
            "🙂",
            "\u{200d}",
            "\u{85}",
            "\0",
            "\u{10ffff}",
        ];
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = move |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 20) as usize % n
        };
        (0..400).map(move |i| {
            // Half of them are mostly plain words, which are matched many at a time.
            let bits = if i % 2 == 0 { &bits[..] } else { &bits[..14] };
            (0..below(300)).map(|_| bits[below(bits.len())]).collect()
        })
    }

    #[test]
    fn every_way_to_match_finds_the_same() {
        const GAP: u32 = 1 << 31;
        let others = [
            r"\w+|\s",
            r"\S[a-z]{2}?",
            r"(\w)\1",
            r"(?<=[a-z])[A-Z]",
            r"\p{Han}|\s+$",
            "a*",
            r"(?m:.{1,7})",
        ];
        for pattern in [GPT2, LLAMA3, GPT_OSS].iter().chain(&others) {
            let best = regex(pattern);
            let portable = Regex {
                #[cfg(target_arch = "x86_64")]
                avx2: None,
                ..regex(pattern)
            };
            for text in texts() {
                let want = matches(&portable, &text);
                assert_eq!(matches(&best, &text), want, "{pattern} on {text:?}");
                let (mut ends, mut edge) = (vec![], 0);
                for (a, b) in want {
                    if a > edge {
                        ends.push(a as u32 | GAP);
                    }
                    if b > a {
                        ends.push(b as u32);
                    }
                    edge = b;
                }
                if edge < text.len() {
                    ends.push(text.len() as u32 | GAP);
                }
                for (regex, room) in [(&best, 2), (&best, 64), (&portable, 7)] {
                    let (mut s, mut place, mut some) = (Scratch::default(), Place::START, vec![0; room]);
                    let mut got = vec![];
                    loop {
                        let n = regex
                            .cut(&mut s, &text, &mut place, GAP, &mut some)
                            .expect("few ways to match");
                        if n == 0 {
                            break;
                        }
                        got.extend_from_slice(&some[..n]);
                    }
                    assert_eq!(got, ends, "{pattern} cuts {text:?}, {room} at a time");
                }
            }
        }
    }

    #[test]
    fn the_first_alternative_that_matches_counts() {
        assert_eq!(
            found(GPT2, "it's  42 cafés!\n"),
            ["it", "'s", " ", " 42", " cafés", "!", "\n"]
        );
        assert_eq!(
            found(LLAMA3, "it'S 12345 --\n\n x"),
            ["it", "'S", " ", "123", "45", " --\n\n", " x"]
        );
        assert_eq!(found(GPT_OSS, "We'Re HTTPServer's"), ["We'Re", " HTTPServer's"]);
        assert_eq!(found("a|ab", "ab"), ["a"]);
        assert_eq!(found("(?:a|ab)c", "abc"), ["abc"]);
    }

    /// Most of the time goes to these, and the matcher is several times slower.
    #[test]
    fn published_patterns_match_words_without_the_matcher() {
        for pattern in [GPT2, LLAMA3, GPT_OSS] {
            let ways = &regex(pattern).prog.ways;
            let words = ways.iter().filter(|way| !matches!(way, prog::Way::Other)).count();
            assert!(words >= 5, "{pattern}: {ways:?}");
        }
    }

    #[test]
    fn a_full_run_leaves_the_rest_to_what_follows() {
        assert_eq!(found(r"\S[a-z]{2}?", "abcde"), ["abc", "d", "e"]);
        assert_eq!(found(r"\w.{2}?", "a b"), ["a b"]);
        assert_eq!(found(r"\d{1,3}(?:,\d{3})*", "1234,567,890"), ["123", "4,567,890"]);
    }

    #[test]
    fn an_empty_match_counts_except_where_the_last_one_ended() {
        assert_eq!(matches(&regex("a*"), "baac"), [(0, 0), (1, 3), (4, 4)]);
        assert_eq!(matches(&regex(r"\b"), "a b"), [(0, 0), (1, 1), (2, 2), (3, 3)]);
    }

    #[test]
    fn a_back_reference_without_case_compares_as_many_bytes_as_the_group_has() {
        assert_eq!(found(r"(s)(?i:\1)", "ss sS sſ"), ["ss", "sS"]);
        assert_eq!(found(r"(ſ)(?i:\1)", "ſs ſſ"), ["ſs", "ſſ"]);
        assert_eq!(found(r"(ß)(?i:\1)", "ßß ßẞ ßss"), ["ßß"]);
        // The first two bytes of `ㄅ` are read as an `Ä`.
        assert_eq!(found(r"(Ä)(?i:\1)", "Ää Äㄅ Äㅅ"), ["Ää", "Äㄅ"]);
        // The Kelvin sign has two bytes more than the `k`, so only the first of `中` is compared. It is read as an
        // `ä`, which folds to nothing else.
        assert_eq!(
            found(r"(k中)(?i:\1)", "k中K中 k中\u{212a}中 k中\u{212a}串"),
            ["k中K中", "k中\u{212a}中"]
        );
    }

    #[test]
    fn a_pattern_that_is_nested_too_deeply_is_refused() {
        let nested = |depth: usize| format!("{}a{}", "(?:b|".repeat(depth), ")*".repeat(depth));
        assert_eq!(found(&nested(199), "abc"), ["ab", ""]);
        for depth in [200, 100_000] {
            let refused = Regex::new(&nested(depth)).unwrap_err();
            assert!(refused.contains("nested"), "{refused}");
        }
    }

    #[test]
    fn a_match_with_too_many_ways_is_given_up() {
        let (pattern, limit) = ("(?:ab?|[a-z])*0", 100_000);
        assert_eq!(found(pattern, "aaaa0"), ["aaaa0"]);
        let (regex, text, mut s) = (regex(pattern), "a".repeat(64), Scratch::with_limit(limit));
        let pattern = pattern.to_string();
        let given_up = MatchError(Box::new(BacktrackLimit { pattern, limit }));
        let next = regex.next(&mut s, &text, &mut { Place::START });
        assert_eq!(next, Err(given_up.clone()));
        let cut = regex.cut(&mut s, &text, &mut { Place::START }, 0, &mut [0; 8]);
        assert_eq!(cut, Err(given_up.clone()));
        let message = given_up.to_string();
        assert!(
            message.contains("more ways to match a text than can be tried (100000)"),
            "{message}"
        );
        // The next text is matched as if nothing had happened.
        assert_eq!(regex.next(&mut s, "aa0", &mut { Place::START }), Ok(Some((0, 3))));
    }

    #[test]
    fn a_repeat_may_begin_an_alternative_of_a_look_behind() {
        for (pattern, text, want) in [
            (r"(?<=^|,\s*|\s+-)\w+", "a, bc -d", vec!["a", "bc", "d"]),
            (r"(?<=\s+the\b|x) \w", "the a  the b x c", vec![" b", " c"]),
            (r"\S(?<=a| *b|\w+c|\bd) ", "a b xc c d ", vec!["a ", "b ", "c ", "d "]),
        ] {
            assert_eq!(found(pattern, text), want, "{pattern}");
        }
    }

    #[test]
    fn what_is_not_supported_is_named() {
        for pattern in [
            r"(?!a).*b",
            r"(?:a*?){2,3}?b",
            r"(?:(a)|b?)*\1",
            r"(?<=a| *b|\B)",
            r"(?<=a|(b)| *cd)\1",
            r"(?<=\R)a",
            r"[a[^\w\W]]",
            r"\X",
            r"(?~a)",
        ] {
            match Regex::new(pattern) {
                Err(e) => assert!(e.ends_with("is not supported"), "{pattern}: {e}"),
                Ok(_) => panic!("{pattern} is accepted"),
            }
        }
    }
}
