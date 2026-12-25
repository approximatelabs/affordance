//! Byte pair encoding: the table of merges, and applying them to the symbols of one piece of text.

use super::vocab::NONE;

/// A slot of the table holds two entries of 21 bits and, in the low 22, one more than the rank.
const RANK_BITS: u32 = 22;
const RANKS: u64 = (1 << RANK_BITS) - 1;
/// The most entries of a vocabulary with merges, and the most merges.
pub const MAX_ENTRIES: usize = (1 << 21) - 1;
pub const MAX_MERGES: usize = RANKS as usize - 1;

/// Up to this many symbols, the best pair is looked for among all pairs.
const SHORT: usize = 40;

/// The merges by pair. The first in the file has rank 0 and is applied first.
#[derive(Clone, Debug)]
pub struct Merges {
    /// There are a power of two of them; 0 is free.
    slots: Vec<u64>,
    /// How far a hash is shifted to give a slot.
    shift: u32,
    /// The entry each rank makes.
    made: Vec<u32>,
}

/// A set of numbers, a bit each.
#[derive(Clone, Debug, Default)]
pub struct Bits(Vec<u64>);

impl Bits {
    pub fn new(numbers: usize) -> Bits {
        Bits(vec![0; numbers / 64 + 1])
    }

    pub fn add(&mut self, n: u32) {
        self.0[n as usize / 64] |= 1 << (n % 64);
    }

    /// Whether `n` is in the set, where a set never filled has nothing in it.
    #[inline(always)]
    pub fn has(&self, n: u32) -> bool {
        self.0.get(n as usize / 64).is_some_and(|w| w >> (n % 64) & 1 != 0)
    }
}

/// A symbol of a piece: a token, and how many bytes of the piece it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub entry: u32,
    pub len: u32,
}

/// One piece while its symbols are merged.
#[derive(Debug, Default)]
pub struct Work {
    pub symbols: Vec<Symbol>,
    /// The rank of each symbol with the next, or `NONE`.
    ranks: Vec<u32>,
    /// For long pieces: the next symbol and the one before.
    next: Vec<u32>,
    prev: Vec<u32>,
    /// For long pieces: a heap of rank and place, smallest first. One whose symbol has changed since is
    /// left out when it comes up.
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u32, u32)>>,
}

#[inline(always)]
fn key_of(a: u32, b: u32) -> u64 {
    u64::from(a) << 43 | u64::from(b) << RANK_BITS
}

impl Merges {
    /// The table of these merges: pairs of entries and what they make, in order. Of two merges of one pair
    /// the later counts, as in a map filled in order.
    pub fn new(pairs: &[(u32, u32)], made: Vec<u32>) -> Merges {
        let size = (pairs.len() + pairs.len() / 2).next_power_of_two().max(16);
        let mut m = Merges {
            slots: vec![0; size],
            shift: 64 - size.trailing_zeros(),
            made,
        };
        for (r, &(a, b)) in pairs.iter().enumerate() {
            let key = key_of(a, b);
            let mut i = m.slot_of(key);
            while m.slots[i] != 0 && m.slots[i] ^ key > RANKS {
                i = (i + 1) & (size - 1);
            }
            m.slots[i] = key | (r as u64 + 1);
        }
        m
    }

    #[inline(always)]
    fn slot_of(&self, key: u64) -> usize {
        (super::vocab::mix(key, 0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// The rank of the merge of `a` with `b`, or `NONE`, which it is for those in `dead` too.
    #[inline(always)]
    fn rank(&self, dead: &Bits, a: u32, b: u32) -> u32 {
        let key = key_of(a, b);
        let mask = self.slots.len() - 1;
        let mut i = self.slot_of(key);
        loop {
            let s = self.slots[i & mask];
            if s == 0 {
                return NONE;
            }
            if s ^ key <= RANKS {
                let rank = (s & RANKS) as u32 - 1;
                return if dead.has(rank) { NONE } else { rank };
            }
            i += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.made.len()
    }

    /// The merges in the table: rank, the two entries, and the one they make.
    pub fn each(&self) -> impl Iterator<Item = (u32, u32, u32, u32)> {
        self.slots.iter().filter(|&&s| s != 0).map(|s| {
            let rank = (s & RANKS) as u32 - 1;
            (
                rank,
                (s >> 43) as u32,
                (s >> RANK_BITS) as u32 & MAX_ENTRIES as u32,
                self.made[rank as usize],
            )
        })
    }

    /// Apply the merges to the symbols in `w`, the lowest rank first and the leftmost of equals, until
    /// none is left that applies. Those in `dead` do not.
    pub fn apply(&self, dead: &Bits, w: &mut Work) {
        match w.symbols.len() {
            0 | 1 => (),
            2..=SHORT => self.apply_short(dead, w),
            _ => self.apply_long(dead, w),
        }
    }

    fn apply_short(&self, dead: &Bits, w: &mut Work) {
        let Work { symbols, ranks, .. } = w;
        ranks.clear();
        ranks.extend(
            symbols
                .windows(2)
                .map(|two| self.rank(dead, two[0].entry, two[1].entry)),
        );
        while !ranks.is_empty() {
            let (mut best, mut at) = (NONE, 0);
            for (i, &r) in ranks.iter().enumerate() {
                if r < best {
                    (best, at) = (r, i);
                }
            }
            if best == NONE {
                return;
            }
            let entry = self.made[best as usize];
            symbols[at] = Symbol {
                entry,
                len: symbols[at].len + symbols[at + 1].len,
            };
            symbols.remove(at + 1);
            ranks.remove(at);
            if at > 0 {
                ranks[at - 1] = self.rank(dead, symbols[at - 1].entry, entry);
            }
            if at < ranks.len() {
                ranks[at] = self.rank(dead, entry, symbols[at + 1].entry);
            }
        }
    }

    fn apply_long(&self, dead: &Bits, w: &mut Work) {
        use std::cmp::Reverse;
        let Work {
            symbols,
            ranks,
            next,
            prev,
            heap,
        } = w;
        let n = symbols.len() as u32;
        ranks.clear();
        ranks.extend(
            symbols
                .windows(2)
                .map(|two| self.rank(dead, two[0].entry, two[1].entry)),
        );
        ranks.push(NONE);
        next.clear();
        next.extend(1..=n);
        prev.clear();
        prev.push(NONE);
        prev.extend(0..n - 1);
        heap.clear();
        heap.extend(
            ranks
                .iter()
                .zip(0..)
                .filter(|(r, _)| **r != NONE)
                .map(|(&r, i)| Reverse((r, i))),
        );
        while let Some(Reverse((rank, place))) = heap.pop() {
            let at = place as usize;
            if ranks[at] != rank {
                continue;
            }
            let entry = self.made[rank as usize];
            let right = next[at] as usize;
            symbols[at] = Symbol {
                entry,
                len: symbols[at].len + symbols[right].len,
            };
            // The right symbol is gone: no pair starts there any more.
            ranks[right] = NONE;
            next[at] = next[right];
            ranks[at] = NONE;
            if next[at] < n {
                prev[next[at] as usize] = place;
                ranks[at] = self.rank(dead, entry, symbols[next[at] as usize].entry);
            }
            if ranks[at] != NONE {
                heap.push(Reverse((ranks[at], place)));
            }
            if prev[at] != NONE {
                let left = prev[at] as usize;
                ranks[left] = self.rank(dead, symbols[left].entry, entry);
                if ranks[left] != NONE {
                    heap.push(Reverse((ranks[left], prev[at])));
                }
            }
        }
        let (mut i, mut count) = (0, 0);
        while i < n {
            symbols[count] = symbols[i as usize];
            count += 1;
            i = next[i as usize];
        }
        symbols.truncate(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Merges of the pairs of `text` with single bytes as entries 0 to 25.
    fn merges(pairs: &[(u32, u32, u32)]) -> Merges {
        Merges::new(
            &pairs.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(),
            pairs.iter().map(|p| p.2).collect(),
        )
    }

    fn applied(m: &Merges, dead: &Bits, entries: &[u32]) -> Vec<(u32, u32)> {
        let mut w = Work {
            symbols: entries.iter().map(|&entry| Symbol { entry, len: 1 }).collect(),
            ..Work::default()
        };
        m.apply(dead, &mut w);
        w.symbols.iter().map(|s| (s.entry, s.len)).collect()
    }

    #[test]
    fn the_lowest_rank_is_merged_first_and_then_the_leftmost() {
        let m = merges(&[(1, 2, 3), (0, 1, 4), (0, 0, 5)]);
        let none = Bits::default();
        assert_eq!(applied(&m, &none, &[0, 1, 2]), [(0, 1), (3, 2)]);
        assert_eq!(applied(&m, &none, &[0, 0, 0]), [(5, 2), (0, 1)]);
        assert_eq!(applied(&m, &none, &[2]), [(2, 1)]);
        assert_eq!(applied(&m, &none, &[]), []);
    }

    #[test]
    fn a_dead_merge_does_not_apply() {
        let m = merges(&[(1, 2, 3), (0, 1, 4)]);
        let mut dead = Bits::new(m.len());
        dead.add(0);
        assert_eq!(applied(&m, &dead, &[0, 1, 2]), [(4, 2), (2, 1)]);
    }

    #[test]
    fn the_later_merge_of_a_pair_counts() {
        let m = merges(&[(0, 1, 2), (0, 1, 3)]);
        assert_eq!(applied(&m, &Bits::default(), &[0, 1]), [(3, 2)]);
        assert_eq!(m.each().collect::<Vec<_>>(), [(1, 0, 1, 3)]);
    }

    #[test]
    fn long_pieces_merge_as_short_ones_do() {
        // Doubling merges with others in between, over a text that repeats with a long period.
        let m = merges(&[
            (3, 4, 6),
            (0, 1, 3),
            (2, 0, 4),
            (3, 3, 5),
            (1, 2, 7),
            (6, 6, 8),
            (5, 5, 9),
            (0, 0, 10),
        ]);
        let none = Bits::default();
        for seed in 0..200u32 {
            let mut x = seed.wrapping_mul(2_654_435_761) | 1;
            let entries: Vec<u32> = (0..SHORT * 3)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    x % 3
                })
                .collect();
            let work = || Work {
                symbols: entries.iter().map(|&entry| Symbol { entry, len: 1 }).collect(),
                ..Work::default()
            };
            let (mut short, mut long) = (work(), work());
            m.apply_short(&none, &mut short);
            m.apply_long(&none, &mut long);
            assert_eq!(short.symbols, long.symbols, "seed {seed}");
        }
    }
}
