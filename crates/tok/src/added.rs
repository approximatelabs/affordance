//! The added tokens: the ids they get and how they are found in a text, before the model sees it.

use super::EncodeError;
use super::bpe::Bits;
use super::config::Normalizer;
use super::json::Value;
use super::norm::{Origin, Text};
use super::strings::Strings;
use super::unicode::is_word;
use super::vocab::{NONE, Vocab};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

/// A token that is looked for in a text as it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: u32,
    pub content: String,
    pub special: bool,
    /// Only where no word character touches it.
    pub single_word: bool,
    /// It takes the white space before it, or after it.
    pub lstrip: bool,
    pub rstrip: bool,
    /// It is looked for in normalized text, in its own normalized form.
    pub normalized: bool,
}

impl Added {
    pub(crate) fn read(v: &Value) -> Result<Added, String> {
        Ok(Added {
            id: v
                .need("id", Value::count)?
                .try_into()
                .map_err(|_| "`id` is out of range")?,
            content: v.need("content", Value::text)?,
            special: v.need("special", Value::flag)?,
            single_word: v.need("single_word", Value::flag)?,
            lstrip: v.need("lstrip", Value::flag)?,
            rstrip: v.need("rstrip", Value::flag)?,
            normalized: v.need("normalized", Value::flag)?,
        })
    }
}

/// A stretch of a text: an added token, or what lies between two when `id` is `NONE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub id: u32,
    pub start: usize,
    pub end: usize,
}

/// An added token that a search comes upon in a text. All its places are in the text as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddedMatch {
    pub id: u32,
    /// Where its own text is.
    pub start: usize,
    pub end: usize,
    /// Where all that it takes is: its text, and the white space beside it that it strips.
    pub from: usize,
    pub to: usize,
    /// Whether it is read. One that is part of a word, that is a control token in safe text, or whose text the
    /// token before it took is stepped past: it stays text, and no token is looked for inside it.
    pub read: bool,
    /// Whether it takes the white space after it.
    pub rstrip: bool,
    single_word: bool,
}

/// Which tokens a search reads.
#[derive(Clone, Copy, Debug)]
pub enum Reading<'a> {
    /// All of them.
    All,
    /// None that is a control token ([`Tokenizer::set_controls`]): one is stepped past.
    ///
    /// [`Tokenizer::set_controls`]: super::Tokenizer::set_controls
    Safe,
    /// Control tokens inside these ranges only, which are in order. Anywhere else the text is read as if the
    /// tokenizer had none.
    Own(&'a [Range<usize>]),
}

impl Reading<'_> {
    /// Whether there is no control token at a place at all.
    fn lacks(&self, place: Range<usize>) -> bool {
        let Reading::Own(own) = self else { return false };
        let before = own.partition_point(|range| range.start <= place.start);
        before == 0 || own[before - 1].end < place.end
    }
}

/// Where a search goes on from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resume {
    /// Nothing before this is looked at again.
    pub at: usize,
    /// Where what was taken last ends, by the tokens of each pass ([`AddedSearch`]). White space before that is no
    /// other token's to strip.
    pub taken: [usize; 2],
}

/// All that a search came upon in each pass, in order.
pub type Upon = [Vec<AddedMatch>; 2];

/// A stretch of a text, which is searched as a text of its own.
struct Stretch<'a> {
    text: &'a str,
    range: Range<usize>,
    /// What each byte of a normalized text stands for in the text as written.
    origin: Option<&'a [Origin]>,
}

impl Stretch<'_> {
    /// A range of it, in the text as written.
    fn written(&self, range: Range<usize>) -> Range<usize> {
        match self.origin.map(|origin| &origin[range.clone()]) {
            None => range,
            Some([first, .., last]) => first.0 as usize..last.1 as usize,
            Some([only]) => only.0 as usize..only.1 as usize,
            Some([]) => 0..0,
        }
    }
}

/// The added tokens that are looked for in one pass over a text, and the one rule for finding them: of those
/// that start first the longest, unless it is part of a word and may not be.
#[derive(Clone, Debug)]
pub struct Finder {
    strings: Strings,
    rules: Vec<Rule>,
    /// The bytes of the longest.
    longest: usize,
}

#[derive(Clone, Debug)]
struct Rule {
    id: u32,
    /// Safe text has it as text.
    control: bool,
    single_word: bool,
    lstrip: bool,
    rstrip: bool,
}

impl Finder {
    /// `tokens`: each with the text that is looked for, and whether safe text has it as text.
    fn new<'a>(tokens: impl Iterator<Item = (&'a Added, &'a str, bool)>) -> Finder {
        let (mut texts, mut rules) = (Vec::new(), Vec::new());
        for (t, text, control) in tokens {
            texts.push(text);
            rules.push(Rule {
                id: t.id,
                control,
                single_word: t.single_word,
                lstrip: t.lstrip,
                rstrip: t.rstrip,
            });
        }
        Finder {
            longest: texts.iter().map(|text| text.len()).max().unwrap_or(0),
            strings: Strings::new(texts),
            rules,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// The next token that a search of a stretch comes upon from `at` on, before `until`. `taken`: where what the
    /// token before it took ends. Both then stand after it.
    #[inline]
    fn next(
        &self,
        stretch: &Stretch,
        until: usize,
        (at, taken): (&mut usize, &mut usize),
        reading: Reading,
    ) -> Option<AddedMatch> {
        let text = stretch.text;
        let mut found = self.strings.find(text, *at..until)?;
        while self.rules[found.number].control && reading.lacks(stretch.written(found.start..found.end)) {
            // A shorter one at the same place, or the next.
            found = match self.strings.find_here(text, found.start..found.end - 1) {
                Some(shorter) => shorter,
                None => self.strings.find(text, found.start + 1..until)?,
            };
        }
        let rule = &self.rules[found.number];
        *at = found.end;
        let (before, after) = (
            &text[stretch.range.start..found.start],
            &text[found.end..stretch.range.end],
        );
        let in_word = || before.chars().next_back().is_some_and(is_word) || after.chars().next().is_some_and(is_word);
        let stays_text = rule.control && matches!(reading, Reading::Safe) || rule.single_word && in_word();
        let (mut from, mut to) = (found.start, found.end);
        if rule.lstrip && !stays_text {
            // The token before may have taken some of it.
            from = (stretch.range.start + before.trim_end().len()).max(*taken);
        }
        if rule.rstrip && !stays_text {
            to = stretch.range.end - after.trim_start().len();
        }
        // (The token before may have taken all of it.)
        let read = !stays_text && from < to;
        if read {
            *taken = to;
        }
        let own = stretch.written(found.start..found.end);
        let all = if from < to {
            stretch.written(from..to)
        } else {
            own.clone()
        };
        Some(AddedMatch {
            id: rule.id,
            start: own.start,
            end: own.end,
            from: all.start,
            to: all.end,
            read,
            rstrip: rule.rstrip,
            single_word: rule.single_word,
        })
    }

    /// Call `f` with each added token in a text and each stretch between them. A `safe` text has no
    /// control tokens: those are stepped over.
    pub fn split(
        &self,
        text: &str,
        safe: bool,
        mut f: impl FnMut(Part) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
        let whole = Stretch {
            text,
            range: 0..text.len(),
            origin: None,
        };
        let reading = if safe { Reading::Safe } else { Reading::All };
        // Where the search goes on, and where the text since the last token starts.
        let (mut at, mut from) = (0, 0);
        loop {
            let before = from;
            let upon = self.next(&whole, text.len(), (&mut at, &mut from), reading);
            let Some(upon) = upon else { break };
            if !upon.read {
                continue;
            }
            if before < upon.from {
                f(Part {
                    id: NONE,
                    start: before,
                    end: upon.from,
                })?;
            }
            f(Part {
                id: upon.id,
                start: upon.from,
                end: upon.to,
            })?;
        }
        if from < text.len() {
            f(Part {
                id: NONE,
                start: from,
                end: text.len(),
            })?;
        }
        Ok(())
    }

    /// Append to `out` all that a search of a stretch comes upon from `at` on.
    fn each(&self, stretch: &Stretch, mut at: usize, mut taken: usize, reading: Reading, out: &mut Vec<AddedMatch>) {
        let end = stretch.range.end;
        let own = match reading {
            // With nothing but control tokens to find, nothing is found in the rest.
            Reading::Own(own) if stretch.origin.is_none() && self.rules.iter().all(|rule| rule.control) => own,
            _ => {
                while let Some(upon) = self.next(stretch, end, (&mut at, &mut taken), reading) {
                    out.push(upon);
                }
                return;
            }
        };
        for range in &own[own.partition_point(|range| range.end <= at)..] {
            if range.start >= end {
                break;
            }
            at = at.max(range.start);
            while at < range.end.min(end)
                && let Some(upon) = self.next(stretch, range.end.min(end), (&mut at, &mut taken), reading)
            {
                out.push(upon);
            }
        }
    }

    /// Whether more text after `text` can change what a search came upon near its end (`upon`), or make it come
    /// upon a token that starts there, from `from` on.
    fn is_open(&self, text: &str, from: usize, upon: &[AddedMatch]) -> bool {
        let len = text.len();
        let near = from.max((len + 1).saturating_sub(self.longest));
        let last = &upon[upon.partition_point(|m| m.end <= near)..];
        let hidden = |at: usize| last.iter().any(|m| m.start < at && at < m.end);
        upon.last().is_some_and(|m| m.end == len && m.single_word)
            || (near..len).any(|at| self.strings.goes_on(&text.as_bytes()[at..]) && !hidden(at))
    }

    /// Whether a text ends in the text of one of the tokens.
    fn ends(&self, text: &str) -> bool {
        let len = text.len();
        (len.saturating_sub(self.longest)..len).any(|at| {
            self.strings
                .find_here(text, at..len)
                .is_some_and(|found| found.end == len)
        })
    }
}

/// The whole search for a tokenizer's added tokens, in two passes: those that are looked for in a text as it is,
/// and then the others in each stretch between two of the first, normalized. What reads added tokens in a text
/// without encoding it finds with this the ones that encoding it does. A clone shares its tables.
#[derive(Clone, Debug)]
pub struct AddedSearch {
    pub(crate) raw: Arc<Finder>,
    pub(crate) normalized: Arc<Finder>,
    normalizer: Option<Arc<Normalizer>>,
}

impl AddedSearch {
    /// What a search of a text comes upon from `from` on.
    pub fn read(&self, text: &str, from: Resume, reading: Reading) -> Upon {
        self.search(text, from, reading, true)
    }

    /// The same without the tokens that only normalized text has. Those that are left part the text: what lies
    /// between two of them has the ids that it has alone ([`Tokenizer::encode_between`]).
    ///
    /// [`Tokenizer::encode_between`]: super::Tokenizer::encode_between
    pub fn boundaries(&self, text: &str, from: Resume, reading: Reading) -> Upon {
        self.search(text, from, reading, self.normalizer.is_none())
    }

    /// Whether a text ends in the text of a token that can part it ([`AddedSearch::boundaries`]).
    pub fn may_end(&self, text: &str) -> bool {
        self.raw.ends(text) || self.normalizer.is_none() && self.normalized.ends(text)
    }

    /// Whether a text ends where one of its `boundaries` does, whatever more text comes after it: that text can
    /// then be encoded on its own.
    pub fn ends_at_boundary(&self, text: &str, boundaries: &Upon) -> bool {
        let [raw, normalized] = boundaries;
        let last = |of: &[AddedMatch]| of.iter().rev().find(|m| m.read).copied();
        let after_raw = last(raw).map_or(0, |m| m.to);
        let by_raw = last(raw).is_some_and(|m| m.end == text.len());
        let by_normalized = !by_raw && last(normalized).is_some_and(|m| m.end == text.len());
        let any = |is: fn(&Rule) -> bool| self.raw.rules.iter().chain(&self.normalized.rules).any(is);
        // (The next token may be one that this text's last character makes part of a word, or one of the first pass
        // that takes the white space here from the second.)
        (by_raw || by_normalized)
            && !(text.chars().next_back().is_some_and(is_word) && any(|rule| rule.single_word))
            && !(by_normalized && text.ends_with(char::is_whitespace) && any(|rule| rule.lstrip))
            && !self.raw.is_open(text, 0, raw)
            && (by_raw || !self.normalized.is_open(text, after_raw, normalized))
    }

    fn search(&self, text: &str, from: Resume, reading: Reading, normalized: bool) -> Upon {
        let mut upon = Upon::default();
        let whole = Stretch {
            text,
            range: 0..text.len(),
            origin: None,
        };
        self.raw.each(&whole, from.at, from.taken[0], reading, &mut upon[0]);
        if self.normalized.is_empty() || !normalized {
            return upon;
        }
        let [raw, late] = &mut upon;
        let (mut left, mut at, mut taken) = (from.taken[0], from.at, from.taken[1]);
        let read = raw.iter().filter(|m| m.read).map(|m| (m.from, m.to));
        for (start, end) in read.chain([(text.len(), text.len())]) {
            let at_least = at.max(left);
            if at_least < start {
                self.late(text, left..start, at_least, taken.clamp(left, start), reading, late);
            }
            (left, at, taken) = (end, end, end);
        }
        upon
    }

    /// The second pass over a stretch of a text, from `at` on.
    fn late(
        &self,
        text: &str,
        range: Range<usize>,
        at: usize,
        taken: usize,
        reading: Reading,
        out: &mut Vec<AddedMatch>,
    ) {
        // A search that goes on inside a stretch does so between two ASCII characters (`place_before`), of which the
        // first says whether a word comes before the second.
        let whole = at == range.start;
        let from = if whole { at } else { at - 1 };
        let changed = |n: &&Arc<Normalizer>| !n.keeps(&text[from..range.end], whole);
        let Some(normalizer) = self.normalizer.as_ref().filter(changed) else {
            let stretch = Stretch {
                text,
                range,
                origin: None,
            };
            return self.normalized.each(&stretch, at, taken, reading, out);
        };
        let mut t = Text::default();
        t.set(text, from..range.end);
        // (A text that cannot be normalized has no ids: encoding it says why.)
        if normalizer.run_on(&mut t, whole).is_err() {
            return;
        }
        let place = |at: usize| t.origin.partition_point(|origin| (origin.0 as usize) < at);
        let stretch = Stretch {
            text: &t.text,
            range: 0..t.text.len(),
            origin: Some(&t.origin),
        };
        let start = if whole { 0 } else { place(at) };
        let taken = if taken > from { place(taken) } else { 0 };
        self.normalized.each(&stretch, start, taken, reading, out);
    }

    /// How far past a place in a text the search looks to read a token that starts before it: past the token, and
    /// past one of the first pass that starts in it.
    pub fn ahead(&self) -> usize {
        // Normalizing makes at most four bytes one, and joins the marks after a character to it.
        let normalized = match self.normalizer {
            Some(_) if !self.normalized.is_empty() => 4 * (self.normalized.longest + 2),
            _ => self.normalized.longest,
        };
        self.raw.longest + normalized
    }

    /// The last place from `start` to `at` where a search can go on, as far as normalizing the text and stripping its
    /// white space are concerned: `start` is one, and `raw` is what the first pass came upon after it.
    pub fn place_before(&self, text: &str, start: usize, at: usize, raw: &[AddedMatch]) -> usize {
        let mut at = at;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        // The second pass starts anew after a token of the first.
        let after = raw.iter().rev().find(|m| m.read && m.to <= at).map_or(start, |m| m.to);
        if self.normalized.is_empty() || at <= after {
            return at.max(start);
        }
        if self.raw.rules.iter().any(|rule| rule.lstrip) {
            // A later token may take the white space here from the second pass.
            at = after + text[after..at].trim_end().len();
        }
        if let Some(normalizer) = &self.normalizer {
            let bytes = text.as_bytes();
            let parts = |at: usize| bytes[at - 1].is_ascii() && bytes.get(at).is_some_and(u8::is_ascii);
            while at > after && !(normalizer.is_local() && parts(at)) {
                at -= 1;
            }
        }
        at
    }
}

/// The added tokens of a tokenizer.
#[derive(Clone, Debug)]
pub struct Table {
    /// In order of their ids.
    pub tokens: Vec<Added>,
    /// What the decoder reads for those whose normalized form is not their content.
    forms: HashMap<u32, String>,
    /// The ids of those that the model does not have.
    beyond: HashMap<String, u32>,
    /// The ids of the tokens.
    ids: Bits,
    /// How they are found in a text.
    pub search: AddedSearch,
}

impl Table {
    /// Give the tokens their ids. Those in the file do not count: a token that the model has keeps the
    /// model's id, and any other gets the next number after the model's.
    pub fn new(tokens: Vec<Added>, vocab: &Vocab, normalizer: Option<&Arc<Normalizer>>) -> Result<Table, EncodeError> {
        // Once a token is special it stays so in safe text, but otherwise its last description counts.
        let special: HashSet<String> = tokens.iter().filter(|t| t.special).map(|t| t.content.clone()).collect();
        let normalizer = normalizer.filter(|n| !n.is_empty());
        let (mut beyond, mut forms) = (HashMap::new(), HashMap::new());
        let mut listed: Vec<Added> = Vec::with_capacity(tokens.len());
        for mut t in tokens.into_iter().filter(|t| !t.content.is_empty()) {
            let next = (vocab.len() + beyond.len()) as u32;
            t.id = match vocab.find(&t.content) {
                Some(entry) => vocab.id_of(entry),
                None => *beyond.entry(t.content.clone()).or_insert(next),
            };
            let form = normalizer.filter(|_| t.normalized).map(|n| n.apply(&t.content));
            let form = form.transpose()?;
            forms.extend(form.filter(|form| *form != t.content).map(|form| (t.id, form)));
            listed.push(t);
        }
        listed.reverse();
        listed.sort_by_key(|t| t.id);
        listed.dedup_by_key(|t| t.id);

        let finder = |normalized: bool| {
            let tokens = listed.iter().filter(|t| t.normalized == normalized);
            Arc::new(Finder::new(tokens.map(|t| {
                let form = forms.get(&t.id).unwrap_or(&t.content);
                (t, form.as_str(), special.contains(&t.content))
            })))
        };
        let search = AddedSearch {
            raw: finder(false),
            normalized: finder(true),
            normalizer: normalizer.cloned(),
        };
        let mut ids = Bits::new(listed.last().map_or(0, |t| t.id as usize));
        listed.iter().for_each(|t| ids.add(t.id));
        Ok(Table {
            ids,
            search,
            tokens: listed,
            forms,
            beyond,
        })
    }

    #[inline]
    pub fn has(&self, id: u32) -> bool {
        self.ids.has(id)
    }

    pub fn get(&self, id: u32) -> Option<&Added> {
        if !self.has(id) {
            return None;
        }
        self.tokens
            .binary_search_by_key(&id, |t| t.id)
            .ok()
            .map(|i| &self.tokens[i])
    }

    /// What the decoder reads for a token.
    pub fn form(&self, id: u32) -> Option<&str> {
        self.get(id).map(|t| self.forms.get(&id).unwrap_or(&t.content).as_str())
    }

    /// The id of a token that the model does not have.
    pub fn id_beyond(&self, content: &str) -> Option<u32> {
        self.beyond.get(content).copied()
    }

    /// The ids of the tokens that safe text reads as text.
    pub fn controls(&self) -> Vec<u32> {
        let rules = self.search.raw.rules.iter().chain(&self.search.normalized.rules);
        rules.filter(|rule| rule.control).map(|rule| rule.id).collect()
    }

    /// Have safe text read the tokens with these ids as text too, not only special ones.
    pub fn set_controls(&mut self, ids: &[u32]) {
        let ids: HashSet<u32> = ids.iter().copied().collect();
        let AddedSearch { raw, normalized, .. } = &mut self.search;
        let (raw, normalized) = (Arc::make_mut(raw), Arc::make_mut(normalized));
        for rule in raw.rules.iter_mut().chain(&mut normalized.rules) {
            rule.control |= ids.contains(&rule.id);
        }
    }

    /// The search for the tokens and for `more`, which are control tokens that are looked for in a text as it is.
    pub fn search_with(&self, more: &[Added]) -> AddedSearch {
        let mut search = self.search.clone();
        if !more.is_empty() {
            let controls: HashSet<u32> = self.controls().into_iter().collect();
            let listed = self.tokens.iter().filter(|t| !t.normalized);
            let listed = listed.map(|t| (t, t.content.as_str(), controls.contains(&t.id)));
            search.raw = Arc::new(Finder::new(
                listed.chain(more.iter().map(|t| (t, t.content.as_str(), true))),
            ));
        }
        search
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tokenizer;

    /// Letters, `▁` and white space, with added tokens that overlap: each its text, and whether it is
    /// `single_word`, `lstrip`, `rstrip`, `normalized` and a control token. Their ids start at 100.
    fn tokenizer(normalizer: &str, tokens: &[(&str, [bool; 5])]) -> Tokenizer {
        // (The model has none of the tokens, so an id says whether a text was read as one.)
        let known = |c: char| tokens.iter().all(|(text, _)| *text != c.to_string());
        let chars = "abcdx<>▁ \n".chars().filter(|c| known(*c));
        let mut vocab: Vec<String> = chars.map(String::from).collect();
        vocab.extend((vocab.len()..100).map(|i| format!("unused {i}")));
        let vocab: Vec<String> = vocab.iter().enumerate().map(|(id, c)| format!("{c:?}: {id}")).collect();
        let added = tokens
            .iter()
            .map(|(text, [single_word, lstrip, rstrip, normalized, special])| {
                format!(
                    r#"{{"id": 0, "content": {text:?}, "single_word": {single_word}, "lstrip": {lstrip},
                    "rstrip": {rstrip}, "normalized": {normalized}, "special": {special}}}"#
                )
            });
        let file = format!(
            r#"{{"added_tokens": [{}], "normalizer": {normalizer},
                "model": {{"type": "BPE", "vocab": {{{}}}, "merges": []}}}}"#,
            added.collect::<Vec<_>>().join(", "),
            vocab.join(", ")
        );
        Tokenizer::from_json(&file).unwrap()
    }

    fn next(seed: &mut u64, n: usize) -> usize {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as usize % n
    }

    /// The added tokens that encoding a text reads, each with all that it takes.
    fn read_by_encoding(tok: &Tokenizer, text: &str, safe: bool) -> Vec<(u32, usize, usize)> {
        let (ids, ranges) = tok.encode_offsets(text, true, safe).unwrap();
        let tokens = ids.iter().zip(ranges).filter(|(id, _)| **id >= 100);
        tokens.map(|(id, (from, to))| (*id, from, to)).collect()
    }

    fn read(upon: &Upon) -> Vec<(u32, usize, usize)> {
        let mut read: Vec<_> = upon.iter().flatten().filter(|m| m.read).collect();
        read.sort_unstable_by_key(|m| m.start);
        read.iter().map(|m| (m.id, m.from, m.to)).collect()
    }

    #[test]
    fn a_search_finds_the_tokens_that_encoding_reads_and_the_text_between_them_has_its_ids_alone() {
        let texts = ["abc", "bc", "<a>", "<a>b", "\n", " ", "cd ", "<", "x a"];
        let (mut found, mut ends) = (0, 0);
        for normalizer in ["null", r#"{"type": "Lowercase"}"#, r#"{"type": "NFKC"}"#] {
            let mut seed = 1;
            for _ in 0..400 {
                let mut tokens = vec![];
                for text in texts {
                    if next(&mut seed, 2) == 0 {
                        tokens.push((text, std::array::from_fn(|_| next(&mut seed, 3) == 0)));
                    }
                }
                let tok = tokenizer(normalizer, &tokens);
                let search = tok.added_search(&[]);
                for _ in 0..20 {
                    let mut some = |most: usize| -> String {
                        let pieces = [
                            "a", "b", "c", "d", "x", " ", "\n", "<", ">", "A", "＜", "abc", "<a>", "cd ",
                        ];
                        let count = next(&mut seed, most);
                        (0..count).map(|_| pieces[next(&mut seed, pieces.len())]).collect()
                    };
                    let (text, more) = (some(9), some(5));
                    let case = || format!("{text:?} with {tokens:?} and the normalizer {normalizer}");
                    for (safe, reading) in [(false, Reading::All), (true, Reading::Safe)] {
                        let all = read_by_encoding(&tok, &text, safe);
                        assert_eq!(
                            read(&search.read(&text, Resume::default(), reading)),
                            all,
                            "safe: {safe}, {}",
                            case()
                        );
                        let boundaries = search.boundaries(&text, Resume::default(), reading);
                        let (mut ids, mut from) = (vec![], 0);
                        let whole = text.len();
                        for (id, start, end) in read(&boundaries).into_iter().chain([(NONE, whole, whole)]) {
                            if from < start {
                                ids.extend(tok.encode_between(&text[from..start], true, safe).unwrap().0);
                            }
                            ids.extend(Some(id).filter(|id| *id != NONE));
                            from = end;
                        }
                        assert_eq!(ids, tok.encode(&text, true, safe).unwrap(), "safe: {safe}, {}", case());
                        found += all.len();
                    }
                    let boundaries = search.boundaries(&text, Resume::default(), Reading::All);
                    if search.ends_at_boundary(&text, &boundaries) {
                        assert!(search.may_end(&text), "{}", case());
                        // A longer text has the same ids up to there.
                        let (ids, longer) = (tok.encode(&text, true, false), format!("{text}{more}"));
                        let longer = tok.encode(&longer, true, false).unwrap();
                        assert!(longer.starts_with(&ids.unwrap()), "{more:?} after {}", case());
                        ends += 1;
                    }
                }
            }
        }
        assert!(found > 20_000 && ends > 1_000, "{found} tokens, {ends} ends");
    }

    #[test]
    fn a_control_token_that_is_not_the_formats_own_leaves_its_place_to_the_next_longest() {
        let plain = [false; 5];
        let control = [false, false, false, false, true];
        let tok = tokenizer(
            "null",
            &[("<a>b", control), ("<a>", control), ("<", plain), ("abc", control)],
        );
        let search = tok.added_search(&[]);
        let read = |text: &str, own: &[(usize, usize)]| {
            let own: Vec<_> = own.iter().map(|(from, to)| *from..*to).collect();
            let upon = search.read(text, Resume::default(), Reading::Own(&own));
            read(&upon).iter().map(|(_, from, to)| (*from, *to)).collect::<Vec<_>>()
        };
        assert_eq!(read("<a>b<a>b", &[(0, 8)]), [(0, 4), (4, 8)]);
        assert_eq!(read("<a>b<a>b", &[(0, 3), (4, 8)]), [(0, 3), (4, 8)]);
        assert_eq!(read("<a>b<a>b", &[]), [(0, 1), (4, 5)]);
        assert_eq!(read("<abc", &[(0, 3)]), [(0, 1)]);
    }
}
