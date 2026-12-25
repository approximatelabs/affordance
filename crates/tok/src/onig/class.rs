//! Character classes ready to be asked about text.

use super::MatchError;
use super::prog::{Blank, Lane, Prog};
use super::set::Set;
use super::vm::{Place, Scratch};
use std::collections::HashMap;

/// What a class says about the characters that are not ASCII.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wide {
    None,
    All,
    Some,
}

#[derive(Clone, Copy, Debug)]
pub struct Class {
    /// Bit `h` of byte `l` is set when the ASCII character `16 * h + l` is a member, which a byte
    /// shuffle looks up for many characters at once.
    pub nibbles: [u8; 16],
    pub wide: Wide,
    /// Where the class finds its row in `Classes::members`, and its bit there.
    row: u32,
    bit: u64,
    /// Where its 272 entries in `Classes::tops` start.
    top: u32,
}

impl Class {
    /// The class of nothing.
    pub const NONE: Class = Class {
        nibbles: [0; 16],
        wide: Wide::None,
        row: 0,
        bit: 0,
        top: 0,
    };

    /// Whether an ASCII character is a member.
    pub fn has(&self, b: u8) -> bool {
        b < 0x80 && self.nibbles[usize::from(b & 15)] >> (b >> 4) & 1 != 0
    }

    /// Whether the byte alone makes its character a member, by what the class says of characters that are not
    /// ASCII; [`Classes::lone`] goes by what they are.
    #[inline(always)]
    fn probe(&self, b: u8) -> bool {
        self.has(b) || b >= 0x80 && self.wide == Wide::All
    }

    pub fn is_none(&self) -> bool {
        self.wide == Wide::None && self.nibbles == [0; 16]
    }

    /// Whether this is the same class of the same pattern.
    pub fn is(&self, other: &Class) -> bool {
        (self.row, self.bit) == (other.row, other.bit)
    }

    /// Whether an ASCII character is a member of both.
    pub fn meets(&self, other: &Class) -> bool {
        self.nibbles.iter().zip(&other.nibbles).any(|(a, b)| a & b != 0)
    }
}

/// All classes of a pattern. ASCII is answered by one table for up to 64 classes; other characters
/// by three steps that go with the bytes of their UTF-8 form: 4,096 code points, 64 of them, one.
#[derive(Default, Debug)]
pub struct Classes {
    pub classes: Vec<Class>,
    /// 256 entries for every 64 classes: bit `k` says the byte alone makes a character a member.
    members: Vec<u64>,
    /// Which block each 4,096 code points of a class use.
    tops: Vec<u16>,
    /// Which word each 64 code points use, 64 to a block.
    blocks: Vec<u16>,
    words: Vec<u64>,
}

/// Classes while a pattern is compiled.
pub struct Builder {
    pub out: Classes,
    sets: HashMap<Set, u32>,
    blocks: HashMap<[u16; 64], u16>,
    words: HashMap<u64, u16>,
}

fn numbered<K: Eq + std::hash::Hash>(map: &mut HashMap<K, u16>, key: K, add: impl FnOnce(&K)) -> Result<u16, String> {
    let next = map.len();
    Ok(match map.entry(key) {
        std::collections::hash_map::Entry::Occupied(e) => *e.get(),
        std::collections::hash_map::Entry::Vacant(e) => {
            let next = u16::try_from(next).map_err(|_| "the pattern has too many character classes")?;
            add(e.key());
            *e.insert(next)
        }
    })
}

/// The bits of the code points from `from` to `from + 63` that are in the ranges.
fn word_of(ranges: &[(u32, u32)], from: u32) -> u64 {
    let bits = |&(lo, hi): &(u32, u32)| {
        let (lo, hi) = (lo.max(from) - from, hi.min(from + 63) - from);
        u64::MAX << lo & u64::MAX >> (63 - hi)
    };
    ranges
        .iter()
        .filter(|r| r.0 <= from + 63 && r.1 >= from)
        .map(bits)
        .fold(0, |a, b| a | b)
}

impl Builder {
    pub fn new() -> Builder {
        // Word 0 has no code point and word 1 all of them; so have blocks 0 and 1.
        let out = Classes {
            words: vec![0, u64::MAX],
            blocks: [[0; 64], [1; 64]].concat(),
            ..Classes::default()
        };
        Builder {
            out,
            sets: HashMap::new(),
            blocks: HashMap::from([([0; 64], 0), ([1; 64], 1)]),
            words: HashMap::from([(0, 0), (u64::MAX, 1)]),
        }
    }

    /// Add a class, or find the same one added before.
    pub fn add(&mut self, set: &Set) -> Result<u32, String> {
        if let Some(&i) = self.sets.get(set) {
            return Ok(i);
        }
        let k = self.out.classes.len();
        let row = k / 64 * 256;
        self.out.members.resize(row + 256, 0);
        let bit = 1 << (k % 64);
        let mut nibbles = [0u8; 16];
        for c in (0..128).filter(|&c| set.has(c)) {
            nibbles[c as usize & 15] |= 1 << (c >> 4);
            self.out.members[row + c as usize] |= bit;
        }
        let mut wide = set.meet(&Set::span(0x80, super::set::LAST));
        // No text has surrogates, so it does not matter whether a class does.
        wide.add(0xD800, 0xDFFF);
        wide.tidy();
        let mut top = 0;
        let wide = if wide.ranges == [(0x80, super::set::LAST)] {
            self.out.members[row + 128..row + 256]
                .iter_mut()
                .for_each(|m| *m |= bit);
            Wide::All
        } else if wide.ranges == [(0xD800, 0xDFFF)] {
            Wide::None
        } else {
            top = self.out.tops.len() as u32;
            self.add_wide(&wide.ranges)?;
            Wide::Some
        };
        self.out.classes.push(Class {
            nibbles,
            wide,
            row: row as u32,
            bit,
            top,
        });
        self.sets.insert(set.clone(), k as u32);
        Ok(k as u32)
    }

    fn set(&self, class: u32) -> Option<&Set> {
        self.sets.iter().find(|(_, i)| **i == class).map(|(set, _)| set)
    }

    /// Whether every code point is in one of two classes and none in both.
    pub fn opposite(&self, a: u32, b: u32) -> bool {
        self.set(a).map(Set::negate).as_ref() == self.set(b)
    }

    /// Whether every member of class `a` is one of `b`.
    pub fn within(&self, a: u32, b: u32) -> bool {
        matches!((self.set(a), self.set(b)), (Some(a), Some(b)) if a.within(b))
    }

    fn add_wide(&mut self, mut ranges: &[(u32, u32)]) -> Result<(), String> {
        for from in (0..=super::set::LAST).step_by(0x1000) {
            let to = from + 0xFFF;
            ranges = &ranges[ranges.iter().take_while(|r| r.1 < from).count()..];
            let here = &ranges[..ranges.iter().take_while(|r| r.0 <= to).count()];
            let block = match here {
                [] => 0,
                [(lo, hi)] if *lo <= from && *hi >= to => 1,
                _ => {
                    let mut block = [0; 64];
                    for (i, slot) in block.iter_mut().enumerate() {
                        let word = word_of(here, from + 64 * i as u32);
                        *slot = numbered(&mut self.words, word, |&w| self.out.words.push(w))?;
                    }
                    numbered(&mut self.blocks, block, |b| self.out.blocks.extend_from_slice(b))?
                }
            };
            self.out.tops.push(block);
        }
        Ok(())
    }
}

/// How many bytes the character that starts with `b` takes.
#[inline(always)]
pub fn char_len(b: u8) -> usize {
    match b {
        0..0x80 => 1,
        0x80..0xE0 => 2,
        0xE0..0xF0 => 3,
        _ => 4,
    }
}

/// Where the character before `at` starts.
#[inline]
pub fn before(text: &[u8], at: usize) -> usize {
    let mut p = at - 1;
    while p > 0 && text[p] & 0xC0 == 0x80 {
        p -= 1;
    }
    p
}

/// How bytes are looked at many at a time. `search`, `glide_on` and `blank_on` are functions of the
/// matcher that are called where they are used, not copied there, compiled for the same processor.
/// A value of the type is what says that the processor has the instructions it needs.
pub trait Probe: Copy {
    /// How many bytes at a time, less than 32.
    const WIDTH: usize;

    /// Whether [`Probe::probe_many`] is quick enough to be of use.
    const MANY: bool;

    /// `WIDTH` bytes.
    type Chunk;

    /// The first `WIDTH` bytes of a text that has as many.
    fn chunk(self, text: &[u8]) -> Option<&Self::Chunk>;

    /// Bit `i` is set when byte `i` alone makes its character a member of the class: the ASCII
    /// members, and every other byte as well when all other characters are members.
    fn probe(self, class: &Class, chunk: &Self::Chunk) -> u32;

    /// The same for 64 bytes.
    fn probe_many(self, class: &Class, text: &[u8; 64]) -> u64;

    /// [`Prog::search`].
    fn search(
        self,
        prog: &Prog,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError>;

    /// [`Prog::glide_on`].
    fn glide_on(self, prog: &Prog, lane: &Lane, text: &[u8], p: usize) -> usize;

    /// [`Prog::blank_on`].
    fn blank_on(self, prog: &Prog, blank: &Blank, text: &[u8], p: usize) -> usize;
}

/// Byte by byte through the table, for any processor.
#[derive(Clone, Copy)]
pub struct Portable;

impl Probe for Portable {
    const WIDTH: usize = 8;
    const MANY: bool = false;
    type Chunk = [u8; 8];

    #[inline(always)]
    fn chunk(self, text: &[u8]) -> Option<&[u8; 8]> {
        text.first_chunk()
    }

    #[inline(always)]
    fn probe(self, class: &Class, chunk: &[u8; 8]) -> u32 {
        let one = |(i, &b): (usize, &u8)| u32::from(class.probe(b)) << i;
        chunk.iter().enumerate().map(one).fold(0, |a, b| a | b)
    }

    fn probe_many(self, class: &Class, text: &[u8; 64]) -> u64 {
        let one = |(i, &b): (usize, &u8)| u64::from(class.probe(b)) << i;
        text.iter().enumerate().map(one).fold(0, |a, b| a | b)
    }

    fn search(
        self,
        prog: &Prog,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        prog.search(self, s, text, place)
    }

    fn glide_on(self, prog: &Prog, lane: &Lane, text: &[u8], p: usize) -> usize {
        prog.glide_on(self, lane, text, p)
    }

    fn blank_on(self, prog: &Prog, blank: &Blank, text: &[u8], p: usize) -> usize {
        prog.blank_on(self, blank, text, p)
    }
}

impl Classes {
    /// Whether byte `b` alone makes its character a member.
    #[inline(always)]
    pub fn lone(&self, class: &Class, b: u8) -> bool {
        self.members[class.row as usize + usize::from(b)] & class.bit != 0
    }

    /// The length of the character at `p`, which is not ASCII, when it is a member, else 0.
    #[inline]
    fn wide_len(&self, class: &Class, text: &[u8], p: usize) -> usize {
        let len = char_len(text[p]);
        match class.wide {
            Wide::None => return 0,
            Wide::All => return len,
            Wide::Some => (),
        }
        let low = |i: usize| usize::from(text[p + i] & 63);
        let b = usize::from(text[p]);
        let (top, mid) = match len {
            2 => (0, b & 31),
            3 => (b & 15, low(1)),
            _ => ((b & 7) << 6 | low(1), low(2)),
        };
        let block = usize::from(self.tops[class.top as usize + top]);
        let word = self.words[usize::from(self.blocks[block * 64 + mid])];
        if word >> low(len - 1) & 1 == 1 { len } else { 0 }
    }

    /// The length of the character at `p` when it is a member of the class, else 0; also at the end.
    #[inline(always)]
    pub fn one_len(&self, class: &Class, text: &[u8], p: usize) -> usize {
        match text.get(p) {
            None => 0,
            Some(&b) if b < 0x80 => usize::from(self.lone(class, b)),
            Some(_) => self.wide_len(class, text, p),
        }
    }

    /// Where a run of members that starts at `p` ends, however long it is.
    #[inline(always)]
    pub fn run_end<P: Probe>(&self, probe: P, class: &Class, text: &[u8], mut p: usize) -> usize {
        while let Some(chunk) = probe.chunk(&text[p..]) {
            let outside = !probe.probe(class, chunk) & (u32::MAX >> (32 - P::WIDTH));
            if outside == 0 {
                p += P::WIDTH;
                continue;
            }
            p += outside.trailing_zeros() as usize;
            if text[p] < 0x80 || class.wide != Wide::Some {
                return p;
            }
            let after = self.run_wide(class, text, p);
            if after == p || after < text.len() && text[after] >= 0x80 {
                return after;
            }
            p = after;
        }
        // When all other characters are members, `p` may be inside one.
        while let Some(&b) = text.get(p) {
            let len = if b >= 0x80 && class.wide == Wide::Some {
                self.wide_len(class, text, p)
            } else {
                usize::from(self.lone(class, b))
            };
            if len == 0 {
                break;
            }
            p += len;
        }
        p
    }

    /// Where members that are not ASCII end.
    fn run_wide(&self, class: &Class, text: &[u8], mut p: usize) -> usize {
        while p < text.len() && text[p] >= 0x80 {
            match self.wide_len(class, text, p) {
                0 => break,
                len => p += len,
            }
        }
        p
    }

    /// Take up to `most` members from `p` on: where they end and how many there are.
    #[inline]
    pub fn run_some(&self, class: &Class, text: &[u8], mut p: usize, most: usize) -> (usize, usize) {
        for count in 0..most {
            match self.one_len(class, text, p) {
                0 => return (p, count),
                len => p += len,
            }
        }
        (p, most)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_arch = "x86_64")]
    use super::super::simd::Avx2;
    use super::super::unicode::{Ascii, Kind};
    use super::*;

    fn letters() -> Set {
        Kind::property("L").expect("L").set(Ascii::default())
    }

    /// Run `f` with every way to look at bytes that this processor has.
    fn run_ends(classes: &Classes, class: &Class, text: &str, p: usize) -> Vec<usize> {
        let mut ends = vec![classes.run_end(Portable, class, text.as_bytes(), p)];
        #[cfg(target_arch = "x86_64")]
        ends.extend(Avx2::detect().map(|avx2| classes.run_end(avx2, class, text.as_bytes(), p)));
        ends
    }

    #[test]
    fn a_class_answers_for_every_code_point_as_its_set_does() {
        let letters = letters();
        let mut b = Builder::new();
        for set in [
            letters.negate(),
            letters.clone(),
            Set::span(0x41, 0x7FF),
            Set::one('\n'.into()).negate(),
            Set::span(0x2FF00, 0x31234),
            Set::span(0x80, super::super::set::LAST),
            Set::span(0x10_FFFF, 0x10_FFFF),
        ] {
            let i = b.add(&set).expect("fits") as usize;
            let mut buf = [0; 4];
            for c in ('\0'..=char::MAX).filter(|&c| u32::from(c) < 0x3000 || u32::from(c) % 7 == 0 || c == char::MAX) {
                let text = c.encode_utf8(&mut buf);
                let want = if set.has(c.into()) { text.len() } else { 0 };
                assert_eq!(
                    b.out.one_len(&b.out.classes[i], text.as_bytes(), 0),
                    want,
                    "{c:?} in class {i}"
                );
            }
        }
        assert_eq!(b.add(&letters), Ok(1), "the same set is the same class");
    }

    #[test]
    fn more_than_64_classes_keep_apart() {
        let mut b = Builder::new();
        for c in 0..100 {
            assert_eq!(b.add(&Set::one(c)), Ok(c));
        }
        for c in 0..100u32 {
            for text in 0..100u8 {
                let len = b.out.one_len(&b.out.classes[c as usize], &[text], 0);
                assert_eq!(len == 1, c == u32::from(text));
            }
        }
    }

    #[test]
    fn a_run_ends_at_the_first_character_outside_its_class() {
        let mut b = Builder::new();
        let k = b.add(&letters()).expect("fits") as usize;
        let any = b.add(&Set::one('1'.into()).negate()).expect("fits") as usize;
        let text = "abcdefghijklmnopqrstuvwxyzПриветмир中文字符abcdefghijklmnopé1abcdefghijklmnopqr";
        let one = text.find('1').expect("1");
        let (k, any) = (b.out.classes[k], b.out.classes[any]);
        for p in (0..text.len()).filter(|&p| text.is_char_boundary(p)) {
            let want = if p <= one { one } else { text.len() };
            for end in run_ends(&b.out, &k, text, p) {
                assert_eq!(end, want, "letters from {p}");
            }
            for end in run_ends(&b.out, &any, text, p) {
                assert_eq!(end, want, "anything but 1 from {p}");
            }
        }
        assert_eq!(run_ends(&b.out, &k, text, text.len())[0], text.len());
        assert_eq!(b.out.run_some(&k, text.as_bytes(), 0, 30), (34, 30));
    }
}
