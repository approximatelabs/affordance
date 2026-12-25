//! The matcher: a search that goes back to the last choice left open when it is stuck. The
//! alternatives most tokenizer patterns are made of match without it, see [`Way`].

use super::ast::{Anchor, NO_LIMIT};
use super::class::{Class, Probe, before, char_len};
use super::prog::{Blank, Inst, Lane, Prog, ROW, Way, Words};
use super::unicode::folds;
use super::{BacktrackLimit, MatchError};

/// No place: a group that has not matched, and no match before.
pub const NONE: usize = usize::MAX;
/// Whether an alternative matches is for the matcher to say.
const UNSURE: usize = usize::MAX;
/// How often a match from one place may go back before it is given up, unless [`Scratch::with_limit`]
/// says otherwise. In `(?:ab?|[a-z])*0`, for one, every
/// character can double the ways to match, and a text without the `0` would take forever. Oniguruma
/// gives up after 10,000,000.
pub const DEFAULT_BACKTRACK_LIMIT: u32 = 100_000_000;

/// What to do when the matcher runs out of ways forward and comes back to an entry.
#[derive(Clone, Copy, Debug)]
enum Frame {
    /// Try the targets still in `rest`, counted from `Prog::targets[at]`, from `p`.
    Alts {
        p: usize,
        rest: u64,
        at: u32,
    },
    /// Shorten a greedy run that ends at `p` and may not end before `least`.
    Shorter {
        p: usize,
        least: usize,
        pc: u32,
    },
    /// Lengthen a lazy run that ends at `p` and may take `left` more characters.
    Longer {
        p: usize,
        left: u32,
        pc: u32,
    },
    /// Put a value back into a slot or a register.
    Slot {
        value: usize,
        i: u32,
    },
    Reg {
        value: usize,
        i: u32,
    },
    /// The start of an atomic group or a look-around that began at `p`; `varying` marks a look-behind
    /// of varying length. When it is a negative one and its body fails, the match goes on at `out`.
    Barrier {
        p: usize,
        out: Option<u32>,
        varying: bool,
    },
    /// Step a look-behind back one more character from `p`, `left` times at most.
    Further {
        p: usize,
        left: u32,
        pc: u32,
    },
}

/// One matcher's memory, which searches one after another use again.
#[derive(Debug)]
pub struct Scratch {
    stack: Vec<Frame>,
    slots: Vec<usize>,
    regs: Vec<usize>,
    /// How often a match from one place may go back.
    limit: u32,
}

impl Default for Scratch {
    fn default() -> Scratch {
        Scratch::with_limit(DEFAULT_BACKTRACK_LIMIT)
    }
}

impl Scratch {
    /// A matcher that gives up after going back this often from one place.
    pub fn with_limit(limit: u32) -> Scratch {
        Scratch {
            stack: Vec::new(),
            slots: Vec::new(),
            regs: Vec::new(),
            limit,
        }
    }
}

/// Where a search for one match after another stands.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// The next place where a match may start, which is also where `\G` holds.
    at: usize,
    /// The end of the match before.
    last: usize,
}

impl Place {
    pub const START: Place = Place { at: 0, last: NONE };
}

/// The next place in the text after `p` where a character starts.
fn step(text: &[u8], p: usize) -> usize {
    p + text.get(p).map_or(1, |&b| char_len(b))
}

/// The code point that Oniguruma reads from the bytes of a character. From its first ones alone it reads
/// another one.
fn code_point(bytes: &[u8]) -> u32 {
    let (first, rest) = (u32::from(bytes[0]), &bytes[1..]);
    if rest.is_empty() {
        return first;
    }
    let first = first & ((1 << (6 - rest.len())) - 1);
    rest.iter().fold(first, |code, &b| code << 6 | u32::from(b & 0x3F))
}

fn ascii_word(b: Option<&u8>) -> bool {
    b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

impl Prog {
    fn class(&self, i: u32) -> &Class {
        &self.classes.classes[i as usize]
    }

    fn one_len(&self, class: u32, text: &[u8], p: usize) -> usize {
        self.classes.one_len(self.class(class), text, p)
    }

    fn one_before(&self, class: u32, text: &[u8], p: usize) -> bool {
        p > 0 && self.one_len(class, text, before(text, p)) != 0
    }

    /// Whether the bytes of `peek` allow what comes at `p`.
    fn allows(&self, text: &[u8], peek: u32, p: usize) -> bool {
        let i = text.get(p).map_or(256, |&b| usize::from(b));
        self.peeks[peek as usize / 64 * ROW + i] >> (peek % 64) & 1 == 1
    }

    /// Whether the anchor holds at `p`, in a search that began at `from`.
    fn holds(&self, text: &[u8], anchor: Anchor, p: usize, from: usize) -> bool {
        let edge = || self.one_before(self.word, text, p) != (self.one_len(self.word, text, p) != 0);
        let ascii_edge = || (p > 0 && ascii_word(text.get(p - 1))) != ascii_word(text.get(p));
        let newline_ahead = text.get(p) == Some(&b'\n');
        match anchor {
            Anchor::TextStart => p == 0,
            Anchor::TextEnd => p == text.len(),
            Anchor::TextEndNewline => p == text.len() || p + 1 == text.len() && newline_ahead,
            Anchor::LineStart => p == 0 || text[p - 1] == b'\n' && p != text.len(),
            Anchor::LineEnd => p == text.len() || newline_ahead,
            Anchor::SearchStart => p == from,
            Anchor::WordEdge => edge(),
            Anchor::NotWordEdge => !edge(),
            Anchor::WordEdgeAscii => ascii_edge(),
            Anchor::NotWordEdgeAscii => !ascii_edge(),
        }
    }

    /// The last place in `least..end` that `peek` allows.
    fn shrink(&self, text: &[u8], peek: u32, end: usize, least: usize) -> Option<usize> {
        (least..end).rev().find(|&p| self.allows(text, peek, p))
    }

    /// Lengthen a run that ends at `p` by at least one and at most `left` characters, up to the first
    /// place `peek` allows. Returns that place and how many more characters it may take.
    fn extend(&self, text: &[u8], class: u32, peek: u32, mut p: usize, left: u32) -> Option<(usize, u32)> {
        for left in (0..left).rev() {
            match self.one_len(class, text, p) {
                0 => return None,
                len => p += len,
            }
            if self.allows(text, peek, p) {
                return Some((p, left));
            }
        }
        None
    }

    /// Where the text of `a..b` ends that comes again at `p`, whatever its case. Oniguruma compares as many
    /// bytes as `a..b` has, which may cut the last character short. It then takes what the first bytes alone
    /// read as, when that has another case, and otherwise the character as it is written. The match takes
    /// in the whole character.
    fn again(&self, text: &str, a: usize, b: usize, p: usize) -> Option<usize> {
        let (bytes, end) = (text.as_bytes(), p + (b - a));
        let mut r = p;
        for x in text[a..b].chars() {
            if r >= end {
                return None;
            }
            let after = r + char_len(bytes[r]);
            let mut y = code_point(&bytes[r..after]);
            if after > end {
                let cut = code_point(&bytes[r..end]);
                if folds().changes(cut) {
                    y = cut;
                } else if folds().changes(y) {
                    return None;
                }
            }
            if !folds().same(x.into(), y) {
                return None;
            }
            r = after;
        }
        Some(r)
    }

    /// As many characters of a class as there are, `lo` to `hi`: where they end.
    #[inline(always)]
    fn take<P: Probe>(&self, probe: P, text: &[u8], class: u32, lo: u32, hi: u32, p: usize) -> Option<usize> {
        if hi == 1 {
            let len = self.one_len(class, text, p);
            return (len > 0 || lo == 0).then_some(p + len);
        }
        let (mut end, count) = match hi {
            NO_LIMIT => self.classes.run_some(self.class(class), text, p, lo as usize),
            _ => self.classes.run_some(self.class(class), text, p, hi as usize),
        };
        if count < lo as usize {
            return None;
        }
        if hi == NO_LIMIT {
            end = self.classes.run_end(probe, self.class(class), text, end);
        }
        Some(end)
    }

    #[cold]
    fn give_up(&self, limit: u32) -> MatchError {
        MatchError(Box::new(BacktrackLimit {
            pattern: self.source.to_string(),
            limit,
        }))
    }

    /// Look for a match that starts the search at `start`; `from` is where `\G` holds. An error when it goes
    /// back more often than `s` allows.
    #[inline(always)]
    pub fn attempt<P: Probe>(
        &self,
        probe: P,
        s: &mut Scratch,
        whole: &str,
        start: usize,
        from: usize,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        let text = whole.as_bytes();
        let (mut p, mut pc) = (start, 0);
        let mut first = start;
        let mut tries = 0;
        s.stack.clear();
        if self.restores {
            s.slots.clear();
            s.slots.resize(self.slots, NONE);
            s.regs.clear();
            s.regs.resize(self.regs, NONE);
        }
        let barrier = |stack: &[Frame]| {
            stack
                .iter()
                .rposition(|f| matches!(f, Frame::Barrier { .. }))
                .unwrap_or(0)
        };
        // Where the innermost look-behind of varying length began.
        let limit = |stack: &[Frame]| {
            let began = |f: &Frame| match f {
                Frame::Barrier { p, varying: true, .. } => Some(*p),
                _ => None,
            };
            stack.iter().rev().find_map(began).unwrap_or(text.len())
        };
        loop {
            let ok = match self.insts[pc as usize] {
                // `\K` in a look-ahead may be past the end of the match.
                Inst::Match => return Ok(Some((first.min(p), p))),
                Inst::Fail => false,
                Inst::Text { at, n } => {
                    let there = text[p..].starts_with(&self.literals[at as usize..(at + n) as usize]);
                    p += if there { n as usize } else { 0 };
                    there
                }
                Inst::Run { class, lo, hi } => match self.take(probe, text, class, lo, hi, p) {
                    Some(end) => {
                        p = end;
                        true
                    }
                    None => false,
                },
                Inst::Greedy { class, lo, hi, peek } => match self.take(probe, text, class, lo, hi, p) {
                    Some(end) => {
                        let least = self.classes.run_some(self.class(class), text, p, lo as usize).0;
                        let q = if self.allows(text, peek, end) {
                            Some(end)
                        } else {
                            self.shrink(text, peek, end, least)
                        };
                        if let Some(q) = q {
                            if q > least {
                                s.stack.push(Frame::Shorter { p: q, least, pc });
                            }
                            p = q;
                        }
                        q.is_some()
                    }
                    None => false,
                },
                Inst::Lazy { class, lo, hi, peek } => {
                    let (least, count) = self.classes.run_some(self.class(class), text, p, lo as usize);
                    let left = if hi == NO_LIMIT { hi } else { hi - lo };
                    let found = if count < lo as usize {
                        None
                    } else if self.allows(text, peek, least) {
                        Some((least, left))
                    } else {
                        self.extend(text, class, peek, least, left)
                    };
                    if let Some((q, left)) = found {
                        if left > 0 {
                            s.stack.push(Frame::Longer { p: q, left, pc });
                        }
                        p = q;
                    }
                    found.is_some()
                }
                Inst::Jump(to) => {
                    pc = to;
                    continue;
                }
                Inst::Alt { at, table } => {
                    let ways = self.masks[table as usize + text.get(p).map_or(256, |&b| usize::from(b))];
                    if ways != 0 {
                        let rest = ways & (ways - 1);
                        if rest != 0 {
                            s.stack.push(Frame::Alts { p, rest, at });
                        }
                        pc = self.targets[(at + ways.trailing_zeros()) as usize];
                        continue;
                    }
                    false
                }
                Inst::Save(i) => {
                    s.stack.push(Frame::Slot {
                        value: s.slots[i as usize],
                        i,
                    });
                    s.slots[i as usize] = p;
                    true
                }
                Inst::At { anchor, varying } => match anchor {
                    // A look-behind of varying length reads nothing past the place where it began, and
                    // at the start of the text Oniguruma finds no word edge without what follows.
                    Anchor::WordEdge | Anchor::WordEdgeAscii if varying && limit(&s.stack) == 0 => false,
                    Anchor::NotWordEdge | Anchor::NotWordEdgeAscii if varying && limit(&s.stack) == 0 => true,
                    _ => self.holds(text, anchor, p, from),
                },
                Inst::Next { class, not } => (self.one_len(class, text, p) != 0) != not,
                Inst::Prev { class, not } => self.one_before(class, text, p) != not,
                Inst::Open => {
                    s.stack.push(Frame::Barrier {
                        p,
                        out: None,
                        varying: false,
                    });
                    true
                }
                Inst::OpenNot(out) => {
                    s.stack.push(Frame::Barrier {
                        p,
                        out: Some(out),
                        varying: false,
                    });
                    true
                }
                Inst::CloseAtomic | Inst::CloseLook | Inst::CloseNot => {
                    let at = barrier(&s.stack);
                    if let Frame::Barrier { p: began, .. } = s.stack[at]
                        && self.insts[pc as usize] == Inst::CloseLook
                    {
                        p = began;
                    }
                    // What restores groups and registers stays.
                    let mut i = 0;
                    s.stack.retain(|f| {
                        i += 1;
                        i <= at || matches!(f, Frame::Slot { .. } | Frame::Reg { .. })
                    });
                    self.insts[pc as usize] != Inst::CloseNot
                }
                Inst::StepBack { lo, hi, varying } => {
                    if let Some(Frame::Barrier { varying: mark, .. }) = s.stack.last_mut() {
                        *mark = varying;
                    }
                    let mut left = lo;
                    while left > 0 && p > 0 {
                        p = before(text, p);
                        left -= 1;
                    }
                    if left == 0 && hi > lo {
                        let left = if hi == NO_LIMIT { hi } else { hi - lo };
                        s.stack.push(Frame::Further { p, left, pc });
                    }
                    left == 0
                }
                Inst::EndsHere => matches!(s.stack[barrier(&s.stack)], Frame::Barrier { p: began, .. } if began == p),
                Inst::Enter(i) => {
                    s.stack.push(Frame::Reg {
                        value: s.regs[i as usize],
                        i,
                    });
                    s.regs[i as usize] = p;
                    true
                }
                Inst::Leave { reg, out } => {
                    if s.regs[reg as usize] == p {
                        pc = out;
                        continue;
                    }
                    true
                }
                Inst::Back { at, n, fold } => {
                    let groups = &self.groups[at as usize..(at + n) as usize];
                    let end = groups.iter().rev().find_map(|&g| {
                        let (a, b) = (s.slots[2 * g as usize], s.slots[2 * g as usize + 1]);
                        if a == NONE || b == NONE || b - a > text.len() - p {
                            None
                        } else if fold {
                            self.again(whole, a, b, p)
                        } else {
                            text[p..].starts_with(&text[a..b]).then_some(p + b - a)
                        }
                    });
                    p = end.unwrap_or(p);
                    end.is_some()
                }
                Inst::Keep => {
                    s.stack.push(Frame::Slot { value: first, i: 0 });
                    first = p;
                    true
                }
                Inst::Within => p <= limit(&s.stack),
            };
            if ok {
                pc += 1;
                continue;
            }
            // Back to the last entry that still offers a way.
            if tries >= s.limit {
                return Err(self.give_up(s.limit));
            }
            tries += 1;
            loop {
                let Some(frame) = s.stack.pop() else { return Ok(None) };
                match frame {
                    Frame::Alts { p: at_p, rest, at } => {
                        let less = rest & (rest - 1);
                        if less != 0 {
                            s.stack.push(Frame::Alts {
                                p: at_p,
                                rest: less,
                                at,
                            });
                        }
                        p = at_p;
                        pc = self.targets[(at + rest.trailing_zeros()) as usize];
                        break;
                    }
                    Frame::Shorter { p: end, least, pc: at } => {
                        let Inst::Greedy { peek, .. } = self.insts[at as usize] else {
                            continue;
                        };
                        let Some(q) = self.shrink(text, peek, end, least) else {
                            continue;
                        };
                        if q > least {
                            s.stack.push(Frame::Shorter { p: q, least, pc: at });
                        }
                        p = q;
                        pc = at + 1;
                        break;
                    }
                    Frame::Longer { p: end, left, pc: at } => {
                        let Inst::Lazy { class, peek, .. } = self.insts[at as usize] else {
                            continue;
                        };
                        let Some((q, left)) = self.extend(text, class, peek, end, left) else {
                            continue;
                        };
                        if left > 0 {
                            s.stack.push(Frame::Longer { p: q, left, pc: at });
                        }
                        p = q;
                        pc = at + 1;
                        break;
                    }
                    Frame::Slot { value, i: 0 } => first = value,
                    Frame::Slot { value, i } => s.slots[i as usize] = value,
                    Frame::Reg { value, i } => s.regs[i as usize] = value,
                    Frame::Barrier {
                        p: began,
                        out: Some(out),
                        ..
                    } => {
                        p = began;
                        pc = out;
                        break;
                    }
                    Frame::Barrier { .. } => (),
                    Frame::Further { p: began, left, pc: at } => {
                        if began == 0 {
                            continue;
                        }
                        p = before(text, began);
                        if left > 1 {
                            s.stack.push(Frame::Further {
                                p,
                                left: left - 1,
                                pc: at,
                            });
                        }
                        pc = at + 1;
                        break;
                    }
                }
            }
        }
    }

    /// The next match, and `place` moved past it.
    #[inline(always)]
    pub fn next<P: Probe>(
        &self,
        probe: P,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        let start = place.at;
        match self.quick(probe, text.as_bytes(), start) {
            end if end > start => {
                *place = Place { at: end, last: end };
                Ok(Some((start, end)))
            }
            _ => probe.search(self, s, text, place),
        }
    }

    /// [`Prog::next`] where [`Prog::quick`] finds nothing.
    #[inline(always)]
    pub fn search<P: Probe>(
        &self,
        probe: P,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
    ) -> Result<Option<(usize, usize)>, MatchError> {
        let bytes = text.as_bytes();
        loop {
            let from = place.at;
            let mut at = from;
            let (start, end) = loop {
                if let Some(idle) = self.idle {
                    at = self
                        .classes
                        .run_end(probe, self.class(idle), bytes, at.min(bytes.len()));
                }
                if at > bytes.len() || self.at_start && at > 0 || self.idle.is_some() && at == bytes.len() {
                    place.at = bytes.len() + 1;
                    return Ok(None);
                }
                match self.attempt(probe, s, text, at, from)? {
                    Some(found) => break found,
                    None => at = step(bytes, at),
                }
            };
            // An empty match where the last one ended is none.
            if end <= start && end == place.last {
                place.at = step(bytes, end);
                continue;
            }
            *place = Place {
                at: end.max(from),
                last: end,
            };
            return Ok(Some((start, end)));
        }
    }

    /// Cut a text at both ends of every match, from `place` on. Writes where the pieces end, with `gap` added
    /// for what lies between two matches, and returns how many there are: none after the end of the text.
    #[inline(always)]
    pub fn cut<P: Probe>(
        &self,
        probe: P,
        s: &mut Scratch,
        text: &str,
        place: &mut Place,
        gap: u32,
        ends: &mut [u32],
    ) -> Result<usize, MatchError> {
        let bytes = text.as_bytes();
        let mut n = 0;
        // Where the last piece ends.
        let mut edge = if place.last == NONE { 0 } else { place.last };
        while n + 1 < ends.len() {
            let from = place.at;
            if P::MANY
                && from == edge
                && let Some(words) = &self.words
                && let Some(look) = bytes.get(from..).and_then(|rest| rest.first_chunk())
            {
                let count = self.many(probe, words, look, from as u32, &mut ends[n..]);
                if count > 0 {
                    n += count;
                    edge = ends[n - 1] as usize;
                    *place = Place { at: edge, last: edge };
                    continue;
                }
            }
            let Some((start, end)) = self.next(probe, s, text, place)? else {
                if edge < bytes.len() {
                    ends[n] = bytes.len() as u32 | gap;
                    n += 1;
                }
                place.last = bytes.len();
                break;
            };
            if start > edge {
                ends[n] = start as u32 | gap;
                n += 1;
            }
            if end > start {
                ends[n] = end as u32;
                n += 1;
            }
            edge = end;
        }
        Ok(n)
    }

    /// The ends of the words in 64 bytes of text that start at `at`, up to the first that is not all here:
    /// writes them and returns how many there are.
    #[inline(always)]
    fn many<P: Probe>(&self, probe: P, words: &Words, text: &[u8; 64], at: u32, ends: &mut [u32]) -> usize {
        let look = |class| probe.probe_many(class, text);
        let (letters, lead) = (look(&words.letters), look(&words.lead));
        if letters & 1 == 0 && (lead & 1 == 0 || letters & 2 == 0) {
            return 0;
        }
        let mut starts = lead & letters << 1 & letters >> 1;
        if let Some(capitals) = &words.capitals {
            let capitals = look(capitals);
            starts |= capitals & (letters & !capitals) << 1;
        }
        // The first byte that is neither a letter nor starts a word: the last word may end there.
        let stop = !(letters | starts | 1);
        let mut edges = starts & stop.wrapping_sub(1) & !stop;
        if stop != 0 {
            let b = text[stop.trailing_zeros() as usize];
            if b < 0x80 && words.more[usize::from(b / 64)] >> (b % 64) & 1 == 0 {
                edges |= stop & stop.wrapping_neg();
            }
        }
        let mut n = 0;
        while edges != 0 && n < ends.len() {
            ends[n] = at + edges.trailing_zeros();
            n += 1;
            edges &= edges - 1;
        }
        n
    }

    /// The end of the match at `p` when an alternative that needs no stack finds it, else `p`.
    #[inline(always)]
    fn quick<P: Probe>(&self, probe: P, text: &[u8], p: usize) -> usize {
        if self.ways.is_empty() || p >= text.len() {
            return p;
        }
        let mut ways = self.masks[self.table + usize::from(text[p])];
        while ways != 0 {
            let end = match &self.ways[ways.trailing_zeros() as usize] {
                Way::Lane(lane) => self.glide(probe, lane, text, p),
                Way::Blank(blank) => self.blank(probe, blank, text, p),
                Way::Other => UNSURE,
            };
            if end == UNSURE {
                return p;
            }
            if end > p {
                return end;
            }
            ways &= ways - 1;
        }
        p
    }

    /// Where the match of a lane from `p` on ends, `p` when it does not match there, or `UNSURE`.
    #[inline(always)]
    fn glide<P: Probe>(&self, probe: P, lane: &Lane, text: &[u8], p: usize) -> usize {
        // The usual case: the bytes of one look hold all of it, and what ends the run is ASCII.
        if text.len() - p > P::WIDTH
            && text[p] < 0x80
            && let Some(chunk) = probe.chunk(&text[p..])
        {
            let look = |class| probe.probe(class, chunk);
            let skip = usize::from(self.classes.lone(&lane.skip, text[p]));
            let mut len = (!(look(&lane.quick) >> skip)).trailing_zeros();
            if let Some(small) = &lane.small {
                len += (!(look(small) >> skip >> len)).trailing_zeros();
            }
            let end = p + skip + len.min(lane.most) as usize;
            let after = |end: usize| if lane.goes_on(text[end]) { UNSURE } else { end };
            if len >= lane.most {
                if lane.tail.is_none() && (skip > 0 || !lane.must) {
                    return after(end);
                }
            } else if end < p + P::WIDTH && text[end] < 0x80 {
                if len == 0 || lane.must && skip == 0 {
                    return p;
                }
                if !self.classes.lone(&lane.tail, text[end]) {
                    return after(end);
                }
            }
        }
        probe.glide_on(self, lane, text, p)
    }

    /// As [`Prog::glide`], for any text.
    #[inline(always)]
    pub fn glide_on<P: Probe>(&self, probe: P, lane: &Lane, text: &[u8], p: usize) -> usize {
        let run_end = |class: &Class, from| self.classes.run_end(probe, class, text, from);
        let run = |from| match lane.most {
            NO_LIMIT => run_end(&lane.run, from),
            most => self.classes.run_some(&lane.run, text, from, most as usize).0,
        };
        let from = p + self.classes.one_len(&lane.skip, text, p);
        if lane.must && from == p {
            return p;
        }
        // Without the character to skip when the rest does not match after it.
        let starts = [Some(from), (from > p && lane.back).then_some(p)];
        let starts = || starts.into_iter().flatten();
        let ends = |from| Some(run(from)).filter(|&end| end > from);
        let found = match &lane.small {
            None => starts().find_map(ends),
            Some(small) => {
                // The run gives back what `small` has to have one of.
                let both = |from| {
                    let end = run(from);
                    let after = run_end(small, end);
                    if after > end {
                        return Some(after);
                    }
                    let (mut at, mut last) = (from, None);
                    while at < end {
                        let next = at + char_len(text[at]);
                        last = if self.classes.one_len(small, text, at) > 0 {
                            Some(next)
                        } else {
                            last
                        };
                        at = next;
                    }
                    last
                };
                starts().find_map(both).or_else(|| starts().find_map(ends))
            }
        };
        let Some(end) = found else { return p };
        let end = if lane.tail.is_none() {
            end
        } else {
            run_end(&lane.tail, end)
        };
        match text.get(end) {
            Some(&b) if lane.goes_on(b) => UNSURE,
            _ => end,
        }
    }

    /// Where the match of the blank alternatives from `p` on ends, or `p` when there is none.
    #[inline(always)]
    fn blank<P: Probe>(&self, probe: P, blank: &Blank, text: &[u8], p: usize) -> usize {
        if text.len() - p > P::WIDTH
            && text[p] < 0x80
            && let Some(chunk) = probe.chunk(&text[p..])
        {
            let run = probe.probe(&blank.run, chunk);
            let len = (!run).trailing_zeros() as usize;
            if len < P::WIDTH && text[p + len] < 0x80 {
                let stops = probe.probe(&blank.stop, chunk) & ((1 << len) - 1);
                if stops != 0 {
                    return p + 32 - stops.leading_zeros() as usize;
                }
                return p + if len > 1 { len - 1 } else { len };
            }
        }
        probe.blank_on(self, blank, text, p)
    }

    /// As [`Prog::blank`], for any text.
    #[inline(always)]
    pub fn blank_on<P: Probe>(&self, probe: P, blank: &Blank, text: &[u8], p: usize) -> usize {
        let end = self.classes.run_end(probe, &blank.run, text, p);
        if let Some(stop) = text[p..end].iter().rposition(|&b| self.classes.lone(&blank.stop, b)) {
            return p + stop + 1;
        }
        if end == p || end == text.len() {
            return end;
        }
        let less = before(text, end);
        if less > p { less } else { end }
    }
}
