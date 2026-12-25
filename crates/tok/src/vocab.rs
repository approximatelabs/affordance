//! A model's vocabulary: the text of every token one after another, in the file's order, and a hash
//! table over it. A token is known by its entry, its place in that order; its id is [`Vocab::id_of`].

/// No entry.
pub const NONE: u32 = u32::MAX;

pub const K0: u64 = 0x9E37_79B9_7F4A_7C15;
pub const K1: u64 = 0xA076_1D64_78BD_642F;

/// The largest id that is read: a table has a place for every number up to the largest one.
const MOST_ID: u32 = (1 << 27) - 1;

#[derive(Clone, Debug)]
pub struct Vocab {
    text: String,
    /// Where the text of each entry starts, and where the last one ends.
    start: Vec<u32>,
    /// The id of each entry and the entry of each id; empty when entry `i` has id `i`.
    ids: Vec<u32>,
    by_id: Vec<u32>,
    /// One more than an entry in the low bits, and bits of its hash above them; 0 is free. There are
    /// a power of two of them.
    slots: Vec<u32>,
    /// The low bits.
    low: u32,
}

/// The two halves of the product of two words, in one.
#[inline(always)]
pub fn mix(a: u64, b: u64) -> u64 {
    let both = u128::from(a) * u128::from(b);
    both as u64 ^ (both >> 64) as u64
}

/// The first bytes of a text, up to eight.
#[inline(always)]
pub fn word(d: &[u8]) -> u64 {
    if let Some(eight) = d.first_chunk() {
        return u64::from_le_bytes(*eight);
    }
    // The parts overlap when there are not twice as many bytes.
    if let (Some(first), Some(last)) = (d.first_chunk(), d.last_chunk()) {
        return u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << (8 * (d.len() - 4));
    }
    let byte = |i: usize| d.get(i).map_or(0, |&b| u64::from(b) << (8 * i));
    byte(0) | byte(1) | byte(2)
}

#[inline]
pub fn hash(d: &[u8]) -> u64 {
    let mut h = (d.len() as u64).wrapping_mul(K1);
    let mut rest = d;
    while rest.len() > 8 {
        h = mix(h ^ word(rest), K0);
        rest = &rest[8..];
    }
    mix(h ^ word(rest), K0)
}

impl Vocab {
    /// Index a text cut at `start`, whose entries have these ids, or none when they count from 0. Of two
    /// entries with one text the later is the token, as in a map filled in order.
    pub fn new(text: String, start: Vec<u32>, ids: Vec<u32>) -> Result<Vocab, String> {
        let n = start.len() - 1;
        let low = (n as u32 + 1).next_power_of_two() * 2 - 1;
        let mut v = Vocab {
            text,
            start,
            ids,
            by_id: Vec::new(),
            slots: vec![0; (2 * n).next_power_of_two().max(16)],
            low,
        };
        if v.index() > 0 {
            return v.without_repeated();
        }
        if let Some(&top) = v.ids.iter().max() {
            if top > MOST_ID {
                return Err(format!("token id {top} is too large; ids up to {MOST_ID} are read"));
            }
            v.by_id = vec![NONE; top as usize + 1];
            for (e, &id) in v.ids.iter().enumerate() {
                v.by_id[id as usize] = e as u32;
            }
        }
        Ok(v)
    }

    /// Fill the slots. Returns how many texts were there already.
    fn index(&mut self) -> usize {
        let mut twice = 0;
        for e in 0..self.len() as u32 {
            let (i, there) = self.slot(self.bytes(e));
            twice += usize::from(there != NONE);
            let tag = (hash(self.bytes(e)) >> 32) as u32 & !self.low;
            self.slots[i] = tag | (e + 1);
        }
        twice
    }

    #[cold]
    fn without_repeated(self) -> Result<Vocab, String> {
        let (mut text, mut start, mut ids) = (String::new(), vec![0], Vec::new());
        for e in 0..self.len() as u32 {
            if self.find(self.name(e)) == Some(e) {
                text.push_str(self.name(e));
                start.push(text.len() as u32);
                ids.push(self.id_of(e));
            }
        }
        Vocab::new(text, start, ids)
    }

    /// How many entries there are.
    pub fn len(&self) -> usize {
        self.start.len() - 1
    }

    /// The bytes of all the texts together.
    pub fn text_len(&self) -> usize {
        self.text.len()
    }

    #[inline]
    pub fn id_of(&self, entry: u32) -> u32 {
        if self.ids.is_empty() {
            entry
        } else {
            self.ids[entry as usize]
        }
    }

    pub fn entry_of(&self, id: u32) -> Option<u32> {
        if self.ids.is_empty() {
            return ((id as usize) < self.len()).then_some(id);
        }
        self.by_id.get(id as usize).copied().filter(|&e| e != NONE)
    }

    pub fn name(&self, entry: u32) -> &str {
        &self.text[self.start[entry as usize] as usize..self.start[entry as usize + 1] as usize]
    }

    #[inline]
    fn bytes(&self, entry: u32) -> &[u8] {
        &self.text.as_bytes()[self.start[entry as usize] as usize..self.start[entry as usize + 1] as usize]
    }

    /// The slot of a text or the one it would go to, and its entry or `NONE`.
    #[inline]
    fn slot(&self, text: &[u8]) -> (usize, u32) {
        let h = hash(text);
        let mask = self.slots.len() - 1;
        let tag = (h >> 32) as u32 & !self.low;
        let mut i = h as usize & mask;
        loop {
            let s = self.slots[i];
            if s == 0 {
                return (i, NONE);
            }
            if s & !self.low == tag && self.bytes((s & self.low) - 1) == text {
                return (i, (s & self.low) - 1);
            }
            i = (i + 1) & mask;
        }
    }

    /// The entry with this text, or `NONE`.
    #[inline]
    pub fn entry(&self, text: &[u8]) -> u32 {
        self.slot(text).1
    }

    /// The entry with this text.
    pub fn find(&self, text: &str) -> Option<u32> {
        Some(self.entry(text.as_bytes())).filter(|&e| e != NONE)
    }

    /// The bytes held in memory.
    #[cfg(test)]
    fn tables(&self) -> (usize, usize) {
        (self.ids.len(), self.by_id.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocab(entries: &[(&str, u32)]) -> Vocab {
        let (mut text, mut start, mut ids) = (String::new(), vec![0], Vec::new());
        for (name, id) in entries {
            text.push_str(name);
            start.push(text.len() as u32);
            ids.push(*id);
        }
        Vocab::new(text, start, ids).expect("a vocabulary")
    }

    #[test]
    fn a_token_is_found_by_its_text_and_by_its_id() {
        let v = vocab(&[("a", 7), ("", 0), ("a much longer token", 3), ("é", 900)]);
        for (e, name) in ["a", "", "a much longer token", "é"].iter().enumerate() {
            assert_eq!((v.find(name), v.name(e as u32)), (Some(e as u32), *name));
            assert_eq!(v.entry_of(v.id_of(e as u32)), Some(e as u32));
        }
        assert_eq!((v.find("b"), v.entry_of(1), v.entry_of(901)), (None, None, None));
    }

    #[test]
    fn the_later_of_two_tokens_with_one_text_counts() {
        let v = vocab(&[("a", 1), ("b", 2), ("a", 3)]);
        assert_eq!(
            (v.len(), v.find("a").map(|e| v.id_of(e)), v.entry_of(1)),
            (2, Some(3), None)
        );
    }

    #[test]
    fn ids_in_order_need_no_tables() {
        let v = Vocab::new("abc".into(), vec![0, 1, 2, 3], Vec::new()).expect("a vocabulary");
        assert_eq!(
            (v.tables(), v.id_of(2), v.entry_of(2), v.entry_of(3)),
            ((0, 0), 2, Some(2), None)
        );
    }

    #[test]
    fn an_id_too_large_for_a_table_is_refused() {
        let error = Vocab::new("a".into(), vec![0, 1], vec![u32::MAX]).unwrap_err();
        assert!(error.contains("4294967295 is too large"), "{error}");
    }
}
