//! Looking for any of a set of strings in a text.

use memchr::{memchr, memchr2, memchr3};
use std::ops::Range;

/// A set of strings, in order, so that the longest one at a place is found byte by byte.
#[derive(Clone, Debug)]
pub struct Strings {
    /// The strings one after another, and where each starts and the last ends.
    text: Vec<u8>,
    start: Vec<u32>,
    /// The number each had when the set was made.
    number: Vec<u32>,
    /// Those that start with byte `b` are `first[b]..first[b + 1]`.
    first: Vec<u32>,
    /// A bit for each two bytes that one starts with, and all of a byte's when that alone is one.
    pairs: Vec<u64>,
    /// The bytes that they start with, when there are at most three.
    leads: Vec<u8>,
}

/// A string of the set in a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    /// Which of the strings it is, by its number in the list the set was made from.
    pub number: usize,
}

impl Strings {
    /// The set of these strings. Of equal ones the first is found, and an empty one never is.
    pub fn new<'a>(strings: impl IntoIterator<Item = &'a str>) -> Strings {
        let mut order: Vec<(&[u8], u32)> = strings.into_iter().map(str::as_bytes).zip(0..).collect();
        order.sort_unstable();
        order.dedup_by_key(|x| x.0);
        order.retain(|x| !x.0.is_empty());
        let mut s = Strings {
            text: Vec::with_capacity(order.iter().map(|x| x.0.len()).sum()),
            start: vec![0],
            number: order.iter().map(|x| x.1).collect(),
            first: vec![0; 257],
            pairs: vec![0; if order.is_empty() { 0 } else { 1024 }],
            leads: Vec::new(),
        };
        for (string, _) in order {
            s.text.extend_from_slice(string);
            s.start.push(s.text.len() as u32);
            let lead = usize::from(string[0]);
            s.first[lead + 1] += 1;
            if s.leads.last() != Some(&string[0]) {
                s.leads.push(string[0]);
            }
            match string.get(1) {
                Some(&next) => s.pairs[lead * 4 + usize::from(next) / 64] |= 1 << (next % 64),
                None => s.pairs[lead * 4..][..4].fill(u64::MAX),
            }
        }
        for b in 0..256 {
            s.first[b + 1] += s.first[b];
        }
        s
    }

    pub fn is_empty(&self) -> bool {
        self.number.is_empty()
    }

    /// The first string that lies in `range` of a text; of those that start at one place, the longest.
    pub fn find(&self, text: &str, range: Range<usize>) -> Option<Found> {
        let text = &text.as_bytes()[..range.end];
        let mut at = range.start;
        loop {
            let rest = &text[at..];
            at += match self.leads[..] {
                [] => return None,
                [a] => memchr(a, rest)?,
                [a, b] => memchr2(a, b, rest)?,
                [a, b, c] => memchr3(a, b, c, rest)?,
                _ => rest
                    .iter()
                    .position(|&b| self.first[usize::from(b)] != self.first[usize::from(b) + 1])?,
            };
            if let Some(found) = self.at(text, at) {
                return Some(found);
            }
            at += 1;
        }
    }

    /// Whether one of the strings is in a text.
    pub fn is_match(&self, text: &str) -> bool {
        self.find(text, 0..text.len()).is_some()
    }

    /// The longest string that starts at the start of `range` and lies in it.
    pub fn find_here(&self, text: &str, range: Range<usize>) -> Option<Found> {
        self.at(&text.as_bytes()[..range.end], range.start)
    }

    /// Whether one of the strings starts with `start` and goes on after it.
    pub fn goes_on(&self, start: &[u8]) -> bool {
        let Some(&lead) = start.first() else {
            return !self.is_empty();
        };
        let (lo, hi) = (
            self.first[usize::from(lead)] as usize,
            self.first[usize::from(lead) + 1] as usize,
        );
        let string = |i: usize| &self.text[self.start[i] as usize..self.start[i + 1] as usize];
        // The strings are in order, and those that start with `start` come right after it.
        let (mut lo, mut end) = (lo, hi);
        while lo < end {
            let middle = lo + (end - lo) / 2;
            if string(middle) <= start {
                lo = middle + 1;
            } else {
                end = middle;
            }
        }
        lo < hi && string(lo).starts_with(start)
    }

    #[inline]
    fn at(&self, text: &[u8], at: usize) -> Option<Found> {
        let rest = &text[at..];
        let (&lead, next) = (rest.first()?, rest.get(1).copied().unwrap_or(0));
        let pair = self.pairs.get(usize::from(lead) * 4 + usize::from(next) / 64)?;
        if pair >> (next % 64) & 1 == 0 {
            return None;
        }
        self.longest(rest, usize::from(lead)).map(|(len, number)| Found {
            start: at,
            end: at + len,
            number,
        })
    }

    /// The length and the number of the longest string that `text` starts with; `lead` is its first byte.
    fn longest(&self, text: &[u8], lead: usize) -> Option<(usize, usize)> {
        let (mut lo, mut hi) = (self.first[lead] as usize, self.first[lead + 1] as usize);
        let string = |i: usize| &self.text[self.start[i] as usize..self.start[i + 1] as usize];
        let mut best = None;
        // The strings from `lo` to `hi` start with the first `len` bytes of the text.
        let mut len = 1;
        while hi - lo > 1 {
            if string(lo).len() == len {
                best = Some((len, self.number[lo] as usize));
                lo += 1;
            }
            let Some(&next) = text.get(len) else { return best };
            let byte = |start: &u32| self.text[*start as usize + len];
            lo += self.start[lo..hi].partition_point(|s| byte(s) < next);
            hi = lo + self.start[lo..hi].partition_point(|s| byte(s) == next);
            len += 1;
        }
        if lo < hi && text.starts_with(string(lo)) {
            best = Some((string(lo).len(), self.number[lo] as usize));
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same search one place and one string after another.
    fn plain(strings: &[&str], text: &str, range: Range<usize>) -> Option<Found> {
        range.clone().find_map(|start| {
            let here = strings
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.is_empty() && text.as_bytes()[start..range.end].starts_with(s.as_bytes()));
            let (number, s) = here.min_by_key(|(i, s)| (std::cmp::Reverse(s.len()), *i))?;
            Some(Found {
                start,
                end: start + s.len(),
                number,
            })
        })
    }

    #[test]
    fn the_leftmost_and_then_the_longest_string_is_found() {
        let text = "a<b><bc></b><bcd <b>é[é]xb<";
        for strings in [
            &["<b>", "<bc>", "<b", "<bcd", "</b>", "<b>"][..],
            &["é", "[é]", "<", "<b>"],
            &["b", "", "a", "<b", "x", "xb<", "é]xb<1"],
            &["none"],
            &[""],
            &[],
        ] {
            let set = Strings::new(strings.iter().copied());
            for start in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
                for end in start..=text.len() {
                    assert_eq!(
                        set.find(text, start..end),
                        plain(strings, text, start..end),
                        "{strings:?} in {start}..{end}"
                    );
                    let here = plain(strings, text, start..end).filter(|f| f.start == start);
                    assert_eq!(
                        set.find_here(text, start..end),
                        here,
                        "{strings:?} at {start} in ..{end}"
                    );
                    let part = &text.as_bytes()[start..end];
                    let longer = |s: &&str| s.len() > part.len() && s.as_bytes().starts_with(part);
                    assert_eq!(
                        set.goes_on(part),
                        strings.iter().any(longer),
                        "{strings:?} after {start}..{end}"
                    );
                }
            }
        }
    }
}
