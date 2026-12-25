//! Hash maps and sets of names, ids and addresses: the standard library's, with a hash that costs
//! less than its own for a short key.
//!
//! Each map starts from numbers that the standard library drew at random and that nothing shows, so
//! that names from outside cannot be chosen to land on one place.
use std::cell::Cell;
use std::hash::{BuildHasher, Hasher};

pub(crate) type HashMap<K, V> = std::collections::HashMap<K, V, RandomState>;
pub(crate) type HashSet<K> = std::collections::HashSet<K, RandomState>;

/// The random numbers that one map's hashes start from.
#[derive(Clone, Copy, Debug)]
pub struct RandomState {
    start: u64,
    pad: u64,
}

/// An odd number with its bits spread evenly.
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

impl Default for RandomState {
    /// Another start than the last map's: entries moved from one map to another in the order they lie
    /// in would otherwise gather in one part of it.
    fn default() -> Self {
        thread_local! {
            static NEXT: Cell<RandomState> = {
                let drawn = std::hash::RandomState::new();
                Cell::new(RandomState { start: drawn.hash_one(0), pad: drawn.hash_one(1) })
            };
        }
        let state = NEXT.get();
        NEXT.set(RandomState {
            start: state.start.wrapping_add(SPREAD),
            ..state
        });
        state
    }
}

impl BuildHasher for RandomState {
    type Hasher = Hash;
    #[inline]
    fn build_hasher(&self) -> Hash {
        Hash {
            state: self.start,
            pad: self.pad,
        }
    }
}

/// A key's hash so far.
pub struct Hash {
    state: u64,
    pad: u64,
}

/// The two halves of a product, one over the other: every bit of it depends on all bits of both.
#[inline(always)]
fn mix(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

/// The number that some first bytes of `bytes` are, and the one that as many last ones are.
#[inline(always)]
fn ends(bytes: &[u8]) -> (u64, u64) {
    let long = |b: &[u8; 8]| u64::from_le_bytes(*b);
    let short = |b: &[u8; 4]| u64::from(u32::from_le_bytes(*b));
    if let (Some(first), Some(last)) = (bytes.first_chunk(), bytes.last_chunk()) {
        (long(first), long(last))
    } else if let (Some(first), Some(last)) = (bytes.first_chunk(), bytes.last_chunk()) {
        (short(first), short(last))
    } else {
        // At most three bytes: the first, the middle one and the last.
        let at = |i: usize| bytes.get(i).copied().map_or(0, u64::from);
        (at(0) << 8 | at(bytes.len() / 2), at(bytes.len().wrapping_sub(1)))
    }
}

impl Hash {
    #[inline(always)]
    fn add(&mut self, a: u64, b: u64) {
        self.state = mix(a ^ self.state, b ^ self.pad);
    }
}

impl Hasher for Hash {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while rest.len() > 16 {
            let (a, b) = ends(&rest[..16]);
            self.add(a, b);
            rest = &rest[16..];
        }
        let (a, b) = ends(rest);
        self.add(a, b);
        self.state = self.state.wrapping_add(bytes.len() as u64);
    }
    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n.into());
    }
    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n.into());
    }
    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.state = mix(n ^ self.state, SPREAD);
    }
    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        mix(self.state, self.pad | 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_keys_have_different_hashes_and_equal_ones_the_same() {
        let state = RandomState::default();
        let mut seen = HashSet::default();
        // Names of every length around the sizes read at once, equal but for one byte.
        for len in 0..70 {
            let name = "a".repeat(len);
            assert_eq!(
                state.hash_one(name.as_str()),
                state.hash_one(std::rc::Rc::<str>::from(name.as_str()))
            );
            assert!(seen.insert(state.hash_one(&name)));
            for at in 0..len {
                let other = format!("{}b{}", &name[..at], &name[at + 1..]);
                assert!(seen.insert(state.hash_one(&other)), "{other}");
            }
        }
        assert!((0..100_000u64).all(|n| seen.insert(state.hash_one(n))));
        // Where a table puts a key is told by the low bits of its hash, and the rest by the top seven.
        for part in [|h: u64| h & 1023, |h: u64| h >> 54] {
            let mut places = [0u32; 1024];
            (0..102_400u32).for_each(|n| places[part(state.hash_one(8 * n)) as usize] += 1);
            assert!(places.iter().all(|&n| (40..190).contains(&n)), "{places:?}");
        }
    }

    #[test]
    fn two_maps_do_not_hash_alike() {
        let [a, b] = [RandomState::default(), RandomState::default()];
        assert_ne!(a.hash_one("name"), b.hash_one("name"));
    }
}
