//! Sets of code points.

/// The last code point there is.
pub const LAST: u32 = 0x10FFFF;

/// A set of code points: ranges in order, both ends included, none touching the next. `add` and
/// `add_all` may break that; `tidy` puts it right again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Set {
    pub ranges: Vec<(u32, u32)>,
}

impl Set {
    pub fn span(lo: u32, hi: u32) -> Set {
        Set { ranges: vec![(lo, hi)] }
    }

    pub fn one(c: u32) -> Set {
        Set::span(c, c)
    }

    /// Every code point.
    pub fn all() -> Set {
        Set::span(0, LAST)
    }

    /// Add `lo..=hi`. Call [`Set::tidy`] after the last one.
    pub fn add(&mut self, lo: u32, hi: u32) {
        match self.ranges.last_mut() {
            Some(last) if lo >= last.0 && lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
            _ => self.ranges.push((lo, hi)),
        }
    }

    /// Add every code point of `more`. Call [`Set::tidy`] after the last one.
    pub fn add_all(&mut self, more: &Set) {
        self.ranges.extend_from_slice(&more.ranges);
    }

    /// Put the ranges in order and join those that touch or overlap.
    pub fn tidy(&mut self) {
        if self.ranges.windows(2).all(|w| w[1].0 > w[0].1.saturating_add(1)) {
            return;
        }
        self.ranges.sort_unstable();
        self.ranges.dedup_by(|next, last| {
            let joined = next.0 <= last.1.saturating_add(1);
            if joined {
                last.1 = last.1.max(next.1);
            }
            joined
        });
    }

    /// Every code point not in the set.
    pub fn negate(&self) -> Set {
        self.negate_below(LAST + 1)
    }

    /// Every number below `end` that is not in the set.
    pub fn negate_below(&self, end: u32) -> Set {
        let mut out = Set {
            ranges: Vec::with_capacity(self.ranges.len() + 1),
        };
        let mut at = 0;
        for &(lo, hi) in self.ranges.iter().take_while(|r| r.0 < end) {
            if lo > at {
                out.ranges.push((at, lo - 1));
            }
            at = hi + 1;
        }
        if at < end {
            out.ranges.push((at, end - 1));
        }
        out
    }

    /// The code points in both.
    pub fn meet(&self, other: &Set) -> Set {
        let mut out = Set::default();
        self.overlaps(other, |lo, hi| {
            out.ranges.push((lo, hi));
            true
        });
        out
    }

    /// The code points in either.
    pub fn join(&self, other: &Set) -> Set {
        let mut out = self.clone();
        out.add_all(other);
        out.tidy();
        out
    }

    /// Whether no code point is in both.
    pub fn apart(&self, other: &Set) -> bool {
        let mut apart = true;
        self.overlaps(other, |_, _| {
            apart = false;
            false
        });
        apart
    }

    /// Whether every code point of the set is in `other`.
    pub fn within(&self, other: &Set) -> bool {
        self.meet(other) == *self
    }

    /// Call `f` with each range the two sets share, until it says to stop.
    fn overlaps(&self, other: &Set, mut f: impl FnMut(u32, u32) -> bool) {
        let (mut i, mut j) = (0, 0);
        while let (Some(a), Some(b)) = (self.ranges.get(i), other.ranges.get(j)) {
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            if lo <= hi && !f(lo, hi) {
                return;
            }
            if a.1 < b.1 {
                i += 1;
            } else {
                j += 1;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn has(&self, c: u32) -> bool {
        let i = self.ranges.partition_point(|r| r.1 < c);
        self.ranges.get(i).is_some_and(|r| r.0 <= c)
    }

    /// The one code point of a set that has just one.
    pub fn single(&self) -> Option<u32> {
        match self.ranges[..] {
            [(lo, hi)] if lo == hi => Some(lo),
            _ => None,
        }
    }

    /// Read a list of ranges of a generated table: how many, then the gap before each and its length less one.
    pub fn read(table: &[u8], at: &mut usize) -> Set {
        let count = number(table, at);
        let mut next = 0;
        let ranges = (0..count).map(|_| {
            let lo = next + number(table, at);
            let hi = lo + number(table, at);
            next = hi + 1;
            (lo, hi)
        });
        Set {
            ranges: ranges.collect(),
        }
    }
}

/// Read one number of a generated table, which `tools/unicode_tables.py` describes.
pub fn number(table: &[u8], at: &mut usize) -> u32 {
    let (mut n, mut shift) = (0, 0);
    loop {
        let digit = u32::from(table[*at]) - 48;
        *at += 1;
        n |= (digit & 31) << shift;
        if digit < 32 {
            return n;
        }
        shift += 5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_negate_meet_and_join_as_ranges() {
        let mut s = Set::default();
        for (lo, hi) in [(10, 20), (5, 7), (8, 9), (30, 30)] {
            s.add(lo, hi);
        }
        s.tidy();
        assert_eq!(s.ranges, [(5, 20), (30, 30)]);
        let n = s.negate();
        assert_eq!(n.ranges, [(0, 4), (21, 29), (31, LAST)]);
        assert_eq!(n.negate(), s);
        assert!(s.apart(&n) && !s.apart(&Set::one(20)));
        assert_eq!(s.join(&n), Set::all());
        assert_eq!(s.meet(&Set::span(20, 30)).ranges, [(20, 20), (30, 30)]);
        assert!(s.within(&Set::span(5, 30)) && !s.within(&Set::span(5, 29)));
        for (c, has) in [(4, false), (5, true), (20, true), (21, false), (30, true), (31, false)] {
            assert_eq!(s.has(c), has, "{c}");
        }
        assert_eq!((Set::one(7).single(), s.single()), (Some(7), None));
    }
}
