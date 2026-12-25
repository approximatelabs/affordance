//! The added tokens: the ids they get and how they are found in a text, before the model sees it.

use super::EncodeError;
use super::bpe::Bits;
use super::config::Normalizer;
use super::json::Value;
use super::strings::Strings;
use super::unicode::is_word;
use super::vocab::{NONE, Vocab};
use std::collections::{HashMap, HashSet};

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

/// The added tokens that are looked for in one pass.
#[derive(Clone, Debug)]
pub struct Finder {
    strings: Strings,
    rules: Vec<Rule>,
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

impl Rule {
    fn new(t: &Added, control: bool) -> Rule {
        Rule {
            id: t.id,
            control,
            single_word: t.single_word,
            lstrip: t.lstrip,
            rstrip: t.rstrip,
        }
    }
}

impl Finder {
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// Call `f` with each added token in a text and each stretch between them. A `safe` text has no
    /// control tokens: those are stepped over.
    pub fn split(
        &self,
        text: &str,
        safe: bool,
        mut f: impl FnMut(Part) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
        // Where the text since the last token starts, and where the search goes on.
        let (mut from, mut at) = (0, 0);
        while let Some(found) = self.strings.find(text, at..text.len()) {
            let rule = &self.rules[found.number];
            let (mut start, mut end) = (found.start, found.end);
            at = end;
            if safe && rule.control {
                continue;
            }
            let (before, after) = (&text[..start], &text[end..]);
            let in_word =
                || before.chars().next_back().is_some_and(is_word) || after.chars().next().is_some_and(is_word);
            if rule.single_word && in_word() {
                continue;
            }
            if rule.lstrip {
                // The token before may have taken some of it.
                start = before.trim_end().len().max(from);
            }
            if rule.rstrip {
                end = text.len() - after.trim_start().len();
            }
            if start >= end {
                // The token before took all of it.
                continue;
            }
            if from < start {
                f(Part {
                    id: NONE,
                    start: from,
                    end: start,
                })?;
            }
            f(Part {
                id: rule.id,
                start,
                end,
            })?;
            from = end;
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
    /// Those to look for in a text as it is, and in normalized text.
    pub raw: Finder,
    pub normalized: Finder,
}

impl Table {
    /// Give the tokens their ids. Those in the file do not count: a token that the model has keeps the
    /// model's id, and any other gets the next number after the model's.
    pub fn new(tokens: Vec<Added>, vocab: &Vocab, normalizer: Option<&Normalizer>) -> Result<Table, EncodeError> {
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
            let tokens = listed.iter().filter(move |t| t.normalized == normalized);
            let form = |t: &Added| if normalized { forms.get(&t.id) } else { None };
            Finder {
                strings: Strings::new(tokens.clone().map(|t| form(t).unwrap_or(&t.content).as_str())),
                rules: tokens.map(|t| Rule::new(t, special.contains(&t.content))).collect(),
            }
        };
        let (raw, normalized) = (finder(false), finder(true));
        let mut ids = Bits::new(listed.last().map_or(0, |t| t.id as usize));
        listed.iter().for_each(|t| ids.add(t.id));
        Ok(Table {
            ids,
            raw,
            normalized,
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
        let rules = self.raw.rules.iter().chain(&self.normalized.rules);
        rules.filter(|rule| rule.control).map(|rule| rule.id).collect()
    }

    /// Have safe text read the tokens with these ids as text too, not only special ones.
    pub fn set_controls(&mut self, ids: &[u32]) {
        let ids: HashSet<u32> = ids.iter().copied().collect();
        for rule in self.raw.rules.iter_mut().chain(&mut self.normalized.rules) {
            rule.control |= ids.contains(&rule.id);
        }
    }
}
