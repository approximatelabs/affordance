//! The ids of pieces met before, by their bytes. What the model makes of a piece depends on the piece
//! alone, and most pieces of a text are words that have been there already.

use super::vocab::{K0, K1, hash, mix};

/// The most bytes and the most ids of a piece that goes into a slot.
pub const SHORT_BYTES: usize = 15;
pub const SHORT_IDS: usize = 4;
/// A piece of more bytes or more ids than this is not kept.
const LONG_BYTES: usize = 512;
/// Pairs of slots at first and at most, and places for longer pieces.
const LEAST: usize = 512;
const MOST: usize = 32768;
const LONG: usize = 4096;
/// The most bytes and ids of longer pieces that are kept before those start over.
const TEXT_ROOM: usize = 1 << 20;
const IDS_ROOM: usize = 1 << 18;

const COUNT_SHIFT: u32 = 60;
const COUNT: u64 = 7 << COUNT_SHIFT;

/// A piece of up to [`SHORT_BYTES`] as two words: its bytes, and in the last one its length in the low 4 bits,
/// room for the number of its ids in 3 more and, on top, whether it is from restricted text, where the model
/// may make something else of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key(u64, u64);

/// The bytes that a piece of each length has of the first sixteen.
static BYTES: [[u64; 2]; 16] = {
    let mut table = [[0; 2]; 16];
    let mut len = 1;
    while len < 16 {
        let bits = 8 * len;
        table[len] = if bits <= 64 {
            [u64::MAX >> (64 - bits), 0]
        } else {
            [u64::MAX, u64::MAX >> (128 - bits)]
        };
        len += 1;
    }
    table
};

impl Key {
    /// The key of the first `len` bytes of `text`, one at least.
    #[inline(always)]
    pub fn of(text: &[u8], len: usize, restricted: bool) -> Key {
        let words = |b: &[u8; 16]| {
            let both = u128::from_le_bytes(*b);
            [both as u64, (both >> 64) as u64]
        };
        let [a, b] = match text.first_chunk() {
            Some(b) => words(b),
            None => {
                let mut near = [0; 16];
                near[..text.len()].copy_from_slice(text);
                words(&near)
            }
        };
        let mask = BYTES[len & 15];
        Key(
            a & mask[0],
            b & mask[1] | (len as u64) << 56 | u64::from(restricted) << 63,
        )
    }

    #[inline(always)]
    fn pair(self, shift: u32) -> usize {
        (mix(self.0 ^ K1, self.1 ^ K0) >> shift) as usize
    }
}

/// Two slots next to each other. A piece is in one of them, the later one first.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(64))]
struct Pair {
    keys: [Key; 2],
    ids: [[u32; SHORT_IDS]; 2],
}

/// A longer piece, or one of more ids.
#[derive(Clone, Copy, Debug, Default)]
struct Long {
    hash: u64,
    text: u32,
    ids: u32,
    len: u16,
    count: u16,
}

#[derive(Debug, Default)]
pub struct Cache {
    /// Whose pieces these are.
    owner: u64,
    pairs: Vec<Pair>,
    /// How far to shift a hash to get a pair.
    shift: u32,
    /// How many pieces have been put in since the slots were made.
    puts: usize,
    long: Vec<Long>,
    text: Vec<u8>,
    ids: Vec<u32>,
}

impl Cache {
    /// Serve this tokenizer from now on.
    pub fn serve(&mut self, owner: u64) {
        if self.owner == owner {
            return;
        }
        if self.pairs.len() == LEAST {
            self.pairs.fill(Pair::default());
            self.puts = 0;
        } else {
            // Few slots, so that a thread that serves many tokenizers in turn does not clear many each time.
            self.make(LEAST);
        }
        self.forget_long();
        self.owner = owner;
    }

    fn make(&mut self, pairs: usize) {
        self.pairs = vec![Pair::default(); pairs];
        self.shift = 64 - pairs.trailing_zeros();
        self.puts = 0;
    }

    fn forget_long(&mut self) {
        if !self.text.is_empty() {
            self.long.fill(Long::default());
            self.text.clear();
            self.ids.clear();
        }
    }

    /// The ids of a piece, the first so many of these.
    #[inline(always)]
    pub fn find(&self, key: Key) -> Option<(&[u32; SHORT_IDS], usize)> {
        let pair = &self.pairs[key.pair(self.shift)];
        let is = |k: Key| (k.0 ^ key.0) | (k.1 & !COUNT ^ key.1) == 0;
        let (first, second) = (is(pair.keys[0]), is(pair.keys[1]));
        if !(first | second) {
            return None;
        }
        let i = usize::from(!first);
        Some((&pair.ids[i], (pair.keys[i].1 >> COUNT_SHIFT & 7) as usize))
    }

    /// Keep the ids of a piece that was not found, up to [`SHORT_IDS`].
    pub fn put(&mut self, key: Key, ids: &[u32]) {
        if self.puts > self.pairs.len() && self.pairs.len() < MOST {
            let old = std::mem::take(&mut self.pairs);
            self.make(4 * old.len());
            for pair in &old {
                // The later one goes in last.
                for i in [1, 0] {
                    if pair.keys[i] != Key::default() {
                        self.insert(pair.keys[i], pair.ids[i]);
                    }
                }
            }
        }
        let mut four = [0; SHORT_IDS];
        four[..ids.len()].copy_from_slice(ids);
        self.insert(Key(key.0, key.1 | (ids.len() as u64) << COUNT_SHIFT), four);
    }

    fn insert(&mut self, key: Key, ids: [u32; SHORT_IDS]) {
        let pair = &mut self.pairs[Key(key.0, key.1 & !COUNT).pair(self.shift)];
        *pair = Pair {
            keys: [key, pair.keys[0]],
            ids: [ids, pair.ids[0]],
        };
        self.puts += 1;
    }

    /// The ids of a piece that [`Cache::put_long`] kept.
    pub fn find_long(&self, piece: &[u8], restricted: bool) -> Option<&[u32]> {
        if self.long.is_empty() || piece.len() > LONG_BYTES {
            return None;
        }
        let (at, hash) = long_place(piece, restricted);
        let found = self.long[at];
        let text = found.text as usize..found.text as usize + usize::from(found.len);
        let ids = found.ids as usize..found.ids as usize + usize::from(found.count);
        (found.hash == hash && self.text[text] == *piece).then(|| &self.ids[ids])
    }

    /// Keep the ids of a piece that is not for [`Cache::put`].
    pub fn put_long(&mut self, piece: &[u8], restricted: bool, ids: &[u32]) {
        if piece.len() > LONG_BYTES || ids.len() > LONG_BYTES {
            return;
        }
        if self.long.is_empty() {
            self.long = vec![Long::default(); LONG];
        }
        if self.text.len() + piece.len() > TEXT_ROOM || self.ids.len() + ids.len() > IDS_ROOM {
            self.forget_long();
        }
        let (at, hash) = long_place(piece, restricted);
        self.long[at] = Long {
            hash,
            text: self.text.len() as u32,
            ids: self.ids.len() as u32,
            len: piece.len() as u16,
            count: ids.len() as u16,
        };
        self.text.extend_from_slice(piece);
        self.ids.extend_from_slice(ids);
    }
}

/// Where a longer piece goes, and its hash, which is never 0.
fn long_place(piece: &[u8], restricted: bool) -> (usize, u64) {
    let hash = hash(piece) ^ u64::from(restricted) << 63 | 1;
    ((hash >> 20) as usize % LONG, hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(c: &Cache, piece: &str, restricted: bool) -> Option<Vec<u32>> {
        c.find(Key::of(piece.as_bytes(), piece.len(), restricted))
            .map(|(ids, count)| ids[..count].to_vec())
    }

    #[test]
    fn a_piece_is_known_by_its_bytes_its_length_and_the_kind_of_text() {
        let mut c = Cache::default();
        c.serve(1);
        for (i, piece) in ["a", "a\0", "ab", "12345678", "123456789", "123456789012345"]
            .iter()
            .enumerate()
        {
            assert_eq!(found(&c, piece, false), None);
            c.put(Key::of(piece.as_bytes(), piece.len(), false), &vec![i as u32; i % 5]);
            assert_eq!(
                (found(&c, piece, false), found(&c, piece, true)),
                (Some(vec![i as u32; i % 5]), None)
            );
        }
        let text = b"a word and what follows it";
        assert_eq!(Key::of(text, 6, true), Key::of(b"a word", 6, true));
        c.serve(1);
        assert_eq!(found(&c, "a", false), Some(vec![]));
        c.serve(2);
        assert_eq!(found(&c, "a", false), None, "another tokenizer has other ids");
    }

    #[test]
    fn a_cache_that_grows_keeps_its_pieces() {
        let mut c = Cache::default();
        c.serve(1);
        let mut kept = 0;
        for i in 0..160_000u32 {
            let piece = format!("piece {i}");
            c.put(Key::of(piece.as_bytes(), piece.len(), false), &[i, i + 1]);
            assert_eq!(found(&c, &piece, false), Some(vec![i, i + 1]));
            if i % 8000 == 7999 {
                let there = (0..=i)
                    .filter(|i| found(&c, &format!("piece {i}"), false) == Some(vec![*i, i + 1]))
                    .count();
                assert!(there >= kept || c.pairs.len() == MOST, "{there} pieces after {kept}");
                kept = there;
            }
        }
        assert_eq!(c.pairs.len(), MOST);
        assert!(kept > MOST, "{kept} pieces are kept");
    }

    #[test]
    fn longer_pieces_are_kept_until_their_room_is_full() {
        let mut c = Cache::default();
        c.serve(1);
        let piece = |i: usize| format!("{i} {}", "x".repeat(i % 600)).into_bytes();
        assert_eq!(c.find_long(&piece(20), false), None);
        for i in 0..10_000 {
            let ids: Vec<u32> = (0..i as u32 % 600).collect();
            c.put_long(&piece(i), i % 2 == 0, &ids);
            let there = c.find_long(&piece(i), i % 2 == 0);
            let small = piece(i).len() <= LONG_BYTES && ids.len() <= LONG_BYTES;
            assert_eq!(there, small.then_some(&ids[..]), "piece {i}");
            assert_eq!(c.find_long(&piece(i), i % 2 != 0), None);
        }
        assert!(c.text.len() <= TEXT_ROOM && c.ids.len() <= IDS_ROOM);
    }
}
