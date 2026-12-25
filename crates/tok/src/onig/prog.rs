//! A pattern as a program for the matcher in [`super::vm`].

use super::ast::{Anchor, Mode, NO_LIMIT, Node};
use super::class::{Builder, Class, Classes, Wide};
use super::set::Set;
use super::shape::{Need, before, each, lead_bytes, nullable, width};
use super::unicode::word_characters;
use std::collections::HashMap;

/// One step of the matcher. A step that fails sends the matcher back to the last choice left open.
/// `class` is an index into `Classes::classes`, and `peek` names a set of bytes, see `Prog::peeks`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Inst {
    Match,
    Fail,
    /// The bytes `Prog::literals[at..at + n]`.
    Text {
        at: u32,
        n: u32,
    },
    /// As many characters of a class as there are, `lo` to `hi`, never given back.
    Run {
        class: u32,
        lo: u32,
        hi: u32,
    },
    /// The longest run first, then one shorter at a time, wherever a byte of `peek` comes next.
    Greedy {
        class: u32,
        lo: u32,
        hi: u32,
        peek: u32,
    },
    /// The shortest run first, then one longer at a time, wherever a byte of `peek` comes next.
    Lazy {
        class: u32,
        lo: u32,
        hi: u32,
        peek: u32,
    },
    Jump(u32),
    /// Try the targets from `Prog::targets[at]` on in order, those only that the next byte allows by
    /// the table at `Prog::masks[table]`.
    Alt {
        at: u32,
        table: u32,
    },
    Save(u32),
    /// Whether an anchor holds; `varying` says that it stands in a look-behind of varying length.
    At {
        anchor: Anchor,
        varying: bool,
    },
    /// Whether the next character is one of a class, without taking it.
    Next {
        class: u32,
        not: bool,
    },
    /// Whether the character before is one of a class.
    Prev {
        class: u32,
        not: bool,
    },
    /// Open an atomic group or a look-around: a barrier on the stack.
    Open,
    /// Forget every other way through the group.
    CloseAtomic,
    /// The same, and go back to where the look-around began.
    CloseLook,
    /// Open a negative look-around, whose failure goes on at the address.
    OpenNot(u32),
    /// The body matched, so the look-around fails.
    CloseNot,
    /// Step back `lo` to `hi` characters, the nearest first; the body that follows has to end where
    /// the look-behind began.
    StepBack {
        lo: u32,
        hi: u32,
        varying: bool,
    },
    EndsHere,
    /// The start of a loop body that may match nothing: remember the place in a register.
    Enter(u32),
    /// The end of that body: leave the loop for the address when nothing was consumed.
    Leave {
        reg: u32,
        out: u32,
    },
    /// The text of the last of the groups `Prog::groups[at..at + n]` that has one, again.
    Back {
        at: u32,
        n: u32,
        fold: bool,
    },
    Keep,
    /// Whether the match is not past the place where the innermost look-behind of varying length began.
    Within,
}

/// Entries of a row of `Prog::masks` or `Prog::peeks`: one for every byte and one for the end of the text.
pub const ROW: usize = 257;

/// An alternative of the whole pattern that is made of runs, the shape of the words, numbers and marks of a
/// tokenizer's pattern: one character of a class, then a run of another, then perhaps a run of a third.
/// Such alternatives match without the stack.
#[derive(Clone, Copy, Debug)]
pub struct Lane {
    pub skip: Class,
    /// Whether it cannot go without the character to skip, and whether it gives back one that it took.
    pub must: bool,
    pub back: bool,
    pub run: Class,
    /// The most characters the run takes.
    pub most: u32,
    /// The run as a look at many bytes takes it. A run of so many characters is then counted in
    /// bytes, and has to stop at the first character of several.
    pub quick: Class,
    /// Two alternatives as one lane: a run of `run` and one of `small` after it, which is not empty in the
    /// first alternative, while in the second `run` is not.
    pub small: Option<Class>,
    pub tail: Class,
    /// The bytes that something after all this may take, a bit each. Only the matcher can tell then.
    pub more: [u64; 4],
}

impl Lane {
    #[inline(always)]
    pub fn goes_on(&self, b: u8) -> bool {
        self.more[usize::from(b / 64)] >> (b % 64) & 1 != 0
    }
}

/// How to find the ends of many words in one look at ASCII text. A word is one character of `lead` or none
/// and then letters. No other alternative comes before the lanes that say so.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    pub letters: Class,
    pub lead: Class,
    /// The letters that begin another word after one that is not of them.
    pub capitals: Option<Class>,
    /// The bytes after which a word may go on, as in [`Lane::more`].
    pub more: [u64; 4],
}

/// The alternatives a tokenizer's pattern ends with, taken as one: `\s*[\r\n]+` when there are
/// newlines, `\s+(?!\S)`, `\s+`. All of them look at the same run of blanks.
#[derive(Clone, Copy, Debug)]
pub struct Blank {
    pub run: Class,
    /// What may end the first alternative.
    pub stop: Class,
}

/// What an alternative of the whole pattern is.
#[derive(Clone, Copy, Debug)]
pub enum Way {
    Lane(Lane),
    Blank(Blank),
    /// Only the matcher can tell.
    Other,
}

/// A compiled pattern.
#[derive(Default, Debug)]
pub struct Prog {
    /// The pattern as it was written, to name it in an error.
    pub source: Box<str>,
    pub insts: Vec<Inst>,
    pub literals: Vec<u8>,
    pub classes: Classes,
    pub targets: Vec<u32>,
    /// Rows of target sets: bit `i` says target `i` can match before that byte.
    pub masks: Vec<u64>,
    /// Rows of byte sets, 64 to a row: bit `i % 64` of row `i / 64` says the byte is in set `i`.
    pub peeks: Vec<u64>,
    /// Group lists of back-references.
    pub groups: Vec<u32>,
    /// Two for every group, and two for the whole match.
    pub slots: usize,
    pub regs: usize,
    /// The class of word characters, for word edges.
    pub word: u32,
    /// Whether going back has to restore groups or registers.
    pub restores: bool,
    /// Whether a match can only begin at the start of the text.
    pub at_start: bool,
    /// The characters no match begins with, unless a match may begin anywhere.
    pub idle: Option<u32>,
    /// The alternatives of the whole pattern, unless only the matcher can tell for all of them, and
    /// where their row of `Prog::masks` is.
    pub ways: Vec<Way>,
    pub table: usize,
    pub words: Option<Words>,
}

/// Bytes, and the end of the text.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Bytes {
    set: [u64; 4],
    end: bool,
}

impl Bytes {
    fn of(need: &Need) -> Bytes {
        Bytes {
            set: lead_bytes(&need.set),
            end: need.end,
        }
    }

    fn has(&self, i: usize) -> bool {
        if i == 256 {
            self.end
        } else {
            self.set[i / 64] >> (i % 64) & 1 == 1
        }
    }
}

struct Compiler {
    out: Prog,
    classes: Builder,
    peeks: HashMap<Bytes, u32>,
    /// Whether the place is in a look-behind of varying length.
    varying: bool,
    /// Where the rows of `Prog::masks` start.
    rows: HashMap<Vec<u64>, u32>,
}

type Res<T> = Result<T, String>;

const MAX_INSTS: usize = 400_000;

/// The program of a pattern: `node` is what was read from `source`.
pub fn compile(source: &str, node: &Node) -> Res<Prog> {
    let mut c = Compiler {
        out: Prog {
            source: source.into(),
            slots: 2 * (last_group(node) as usize + 1),
            ..Prog::default()
        },
        classes: Builder::new(),
        peeks: HashMap::new(),
        varying: false,
        rows: HashMap::new(),
    };
    if asks_for_words(node) {
        c.out.word = c.classes.add(&word_characters())?;
    }
    c.emit(node, &Need::any())?;
    c.out.insts.push(Inst::Match);
    c.thread();
    c.ways()?;
    c.out.at_start = at_start(node);
    let need = before(node, &Need::any());
    if !need.end && need.set != Set::all() {
        c.out.idle = Some(c.classes.add(&need.set.negate())?);
    }
    c.out.classes = c.classes.out;
    Ok(c.out)
}

fn last_group(node: &Node) -> u32 {
    let mut last = 0;
    each(node, &mut |x| match x {
        Node::Group { index, .. } => last = last.max(*index),
        Node::Back { groups, .. } => last = groups.iter().copied().fold(last, u32::max),
        _ => (),
    });
    last
}

fn asks_for_words(node: &Node) -> bool {
    let mut asks = false;
    each(node, &mut |x| {
        asks |= matches!(x, Node::At(Anchor::WordEdge | Anchor::NotWordEdge))
    });
    asks
}

/// Whether every match of the pattern begins at the start of the text.
fn at_start(node: &Node) -> bool {
    match node {
        Node::At(a) => *a == Anchor::TextStart,
        Node::Cat(nodes) => nodes.first().is_some_and(at_start),
        Node::Alt(nodes) => nodes.iter().all(at_start),
        Node::Rep { x, lo, .. } => *lo > 0 && at_start(x),
        Node::Group { x, .. } | Node::Atomic(x) => at_start(x),
        _ => false,
    }
}

impl Compiler {
    fn here(&self) -> u32 {
        self.out.insts.len() as u32
    }

    /// The number of a byte set in `Prog::peeks`.
    fn peek_of(&mut self, need: &Need) -> u32 {
        let bytes = Bytes::of(need);
        let k = self.peeks.len();
        *self.peeks.entry(bytes).or_insert_with(|| {
            let row = k / 64 * ROW;
            self.out.peeks.resize(row + ROW, 0);
            for i in (0..ROW).filter(|&i| bytes.has(i)) {
                self.out.peeks[row + i] |= 1 << (k % 64);
            }
            k as u32
        })
    }

    /// Emit an alternation whose targets are filled in later: returns where they are.
    fn fork(&mut self, ways: &[Need]) -> usize {
        let ways: Vec<Bytes> = ways.iter().map(Bytes::of).collect();
        let bits = |i| {
            ways.iter()
                .enumerate()
                .fold(0, |m, (k, way)| m | u64::from(way.has(i)) << k)
        };
        let row: Vec<u64> = (0..ROW).map(bits).collect();
        let table = *self.rows.entry(row).or_insert_with_key(|row| {
            self.out.masks.extend_from_slice(row);
            (self.out.masks.len() - ROW) as u32
        });
        let at = self.out.targets.len();
        self.out.targets.resize(at + ways.len(), 0);
        self.out.insts.push(Inst::Alt { at: at as u32, table });
        at
    }

    fn emit(&mut self, node: &Node, rest: &Need) -> Res<()> {
        if self.out.insts.len() > MAX_INSTS {
            return Err("the pattern is too big".into());
        }
        let inst = match node {
            Node::Fail => Inst::Fail,
            Node::Class(_) => return self.sequence(std::slice::from_ref(node), rest),
            Node::Cat(nodes) => return self.sequence(nodes, rest),
            Node::Alt(nodes) => return self.alternatives(nodes, rest),
            Node::Rep { x, lo, hi, mode } => return self.repeat(x, *lo, *hi, *mode, rest),
            Node::Group { x, index } => {
                self.out.restores = true;
                self.out.insts.push(Inst::Save(2 * index));
                self.emit(x, rest)?;
                Inst::Save(2 * index + 1)
            }
            Node::Atomic(x) => {
                self.out.insts.push(Inst::Open);
                self.emit(x, &Need::any())?;
                Inst::CloseAtomic
            }
            Node::Look {
                x,
                behind,
                not,
                varying,
            } => return self.look(x, *behind, *not, *varying),
            Node::At(anchor) => Inst::At {
                anchor: *anchor,
                varying: self.varying,
            },
            Node::Back { groups, fold } => {
                // The group may be in a part that never matches and was left out.
                self.out.restores = true;
                let at = self.out.groups.len() as u32;
                self.out.groups.extend_from_slice(groups);
                Inst::Back {
                    at,
                    n: groups.len() as u32,
                    fold: *fold,
                }
            }
            Node::Keep => {
                self.out.restores = true;
                Inst::Keep
            }
            Node::Within => Inst::Within,
        };
        self.out.insts.push(inst);
        Ok(())
    }

    fn sequence(&mut self, nodes: &[Node], rest: &Need) -> Res<()> {
        // What has to come after each node, last node first.
        let mut after = vec![rest.clone()];
        for node in nodes.iter().skip(1).rev() {
            let next = before(node, &after[after.len() - 1]);
            after.push(next);
        }
        let single = |node: &Node| match node {
            Node::Class(set) => set.single().and_then(char::from_u32),
            _ => None,
        };
        let mut nodes = nodes;
        while let Some(node) = nodes.first() {
            let text: String = nodes.iter().map_while(single).collect();
            let taken = text.chars().count().max(1);
            if !text.is_empty() {
                let at = self.out.literals.len() as u32;
                self.out.literals.extend_from_slice(text.as_bytes());
                self.out.insts.push(Inst::Text {
                    at,
                    n: text.len() as u32,
                });
            } else if let Node::Class(set) = node {
                let class = self.classes.add(set)?;
                self.out.insts.push(Inst::Run { class, lo: 1, hi: 1 });
            } else {
                self.emit(node, &after[after.len() - 1])?;
            }
            nodes = &nodes[taken..];
            after.truncate(nodes.len().max(1));
        }
        Ok(())
    }

    fn alternatives(&mut self, nodes: &[Node], rest: &Need) -> Res<()> {
        // One byte table serves 64 alternatives, so more of them go in groups of groups.
        let mut size = 1;
        while size * 64 < nodes.len() {
            size *= 64;
        }
        let need = |some: &[Node]| {
            let mut need = Need::none();
            for x in some {
                let one = before(x, rest);
                need.set.add_all(&one.set);
                need.end |= one.end;
            }
            need.set.tidy();
            need
        };
        let ways: Vec<Need> = nodes.chunks(size).map(need).collect();
        let at = self.fork(&ways);
        let mut ends = Vec::new();
        for (k, some) in nodes.chunks(size).enumerate() {
            self.out.targets[at + k] = self.here();
            match some {
                [node] => self.emit(node, rest)?,
                _ => self.alternatives(some, rest)?,
            }
            if k + 1 < ways.len() {
                ends.push(self.out.insts.len());
                self.out.insts.push(Inst::Fail);
            }
        }
        let end = self.here();
        for i in ends {
            self.out.insts[i] = Inst::Jump(end);
        }
        Ok(())
    }

    fn look(&mut self, x: &Node, behind: bool, not: bool, varying: bool) -> Res<()> {
        if let Node::Class(set) = x {
            let class = self.classes.add(set)?;
            self.out.insts.push(if behind {
                Inst::Prev { class, not }
            } else {
                Inst::Next { class, not }
            });
            return Ok(());
        }
        let open = self.out.insts.len();
        self.out.insts.push(Inst::Open);
        let mut rest = Need::any();
        if behind {
            let (lo, hi) = width(x);
            self.out.insts.push(Inst::StepBack { lo, hi, varying });
            // The body has to end at one place, so it may not settle for its first way.
            rest.sure = false;
            let outer = self.varying;
            self.varying |= varying;
            self.emit(x, &rest)?;
            self.varying = outer;
            self.out.insts.push(Inst::EndsHere);
        } else {
            self.emit(x, &rest)?;
        }
        self.out.insts.push(if not { Inst::CloseNot } else { Inst::CloseLook });
        if not {
            self.out.insts[open] = Inst::OpenNot(self.here());
        }
        Ok(())
    }

    fn repeat(&mut self, x: &Node, lo: u32, hi: u32, mode: Mode, rest: &Need) -> Res<()> {
        if let Node::Class(set) = x {
            return self.run_of(set, lo, hi, mode, rest);
        }
        if mode == Mode::Possessive {
            self.out.insts.push(Inst::Open);
            self.repeat(x, lo, hi, Mode::Greedy, &Need::any())?;
            self.out.insts.push(Inst::CloseAtomic);
            return Ok(());
        }
        // Every copy of the body is followed by another one or by the rest.
        let body = before(x, rest);
        let mut next = body.clone();
        next.or(rest);
        next.sure = rest.sure;
        for i in 0..lo {
            if i + 1 < lo {
                self.emit(x, &before(x, &next))?;
            } else {
                self.emit(x, if hi > lo { &next } else { rest })?;
            }
        }
        if hi == lo {
            return Ok(());
        }
        let lazy = mode == Mode::Lazy;
        let ways = if lazy {
            [rest.clone(), body]
        } else {
            [body, rest.clone()]
        };
        // Fill in the two targets of a fork: the body, and what comes after the loop.
        let aim = |targets: &mut Vec<u32>, at: usize, first: u32, out: u32| {
            targets[at + usize::from(lazy)] = first;
            targets[at + usize::from(!lazy)] = out;
        };
        if hi != NO_LIMIT {
            let mut forks = Vec::new();
            for _ in lo..hi {
                let at = self.fork(&ways);
                forks.push((at, self.here()));
                self.emit(x, &next)?;
            }
            let out = self.here();
            for (at, first) in forks {
                aim(&mut self.out.targets, at, first, out);
            }
            return Ok(());
        }
        let head = self.here();
        let at = self.fork(&ways);
        let first = self.here();
        if nullable(x) {
            let reg = self.out.regs as u32;
            self.out.regs += 1;
            self.out.restores = true;
            self.out.insts.push(Inst::Enter(reg));
            self.emit(x, &next)?;
            let out = self.here() + 2;
            self.out.insts.push(Inst::Leave { reg, out });
        } else {
            self.emit(x, &next)?;
        }
        self.out.insts.push(Inst::Jump(head));
        let out = self.here();
        aim(&mut self.out.targets, at, first, out);
        Ok(())
    }

    /// A run of one class.
    fn run_of(&mut self, set: &Set, lo: u32, mut hi: u32, mode: Mode, rest: &Need) -> Res<()> {
        let class = self.classes.add(set)?;
        // Giving back is no use when the rest always matches or cannot begin with what was taken.
        let apart = mode == Mode::Possessive || lo == hi || set.apart(&rest.set);
        if rest.sure && !apart && mode == Mode::Lazy {
            hi = lo;
        }
        let inst = if apart || rest.sure {
            Inst::Run { class, lo, hi }
        } else {
            let peek = self.peek_of(rest);
            if mode == Mode::Lazy {
                Inst::Lazy { class, lo, hi, peek }
            } else {
                Inst::Greedy { class, lo, hi, peek }
            }
        };
        self.out.insts.push(inst);
        Ok(())
    }

    /// Send jumps that lead to jumps, or to the end, straight there.
    fn thread(&mut self) {
        let stop = |insts: &[Inst], mut to: u32| {
            for _ in 0..100 {
                let Inst::Jump(next) = insts[to as usize] else { break };
                to = next;
            }
            to
        };
        for i in 0..self.out.insts.len() {
            if let Inst::Jump(to) = self.out.insts[i] {
                let to = stop(&self.out.insts, to);
                self.out.insts[i] = if self.out.insts[to as usize] == Inst::Match {
                    Inst::Match
                } else {
                    Inst::Jump(to)
                };
            }
        }
        for to in &mut self.out.targets {
            *to = stop(&self.out.insts, *to);
        }
    }

    /// Find out what the alternatives of the whole pattern are.
    fn ways(&mut self) -> Res<()> {
        let mut row = vec![1; ROW];
        let mut ways = Vec::new();
        if let Inst::Alt { at, table } = self.out.insts[0] {
            row.copy_from_slice(&self.out.masks[table as usize..table as usize + ROW]);
            let count = 64 - row.iter().fold(0, |all, m| all | m).leading_zeros() as usize;
            let code = |i: usize| &self.out.insts[self.out.targets[at as usize + i] as usize..];
            for i in 0..count {
                let one = self.lane(code(i));
                let two = (i + 1 < count).then(|| self.cased(code(i), code(i + 1))).flatten();
                if let Some(lane) = two {
                    // The second alternative is part of this one, wherever this one is tried.
                    row.iter_mut()
                        .filter(|m| **m >> i & 1 != 0)
                        .for_each(|m| *m &= !(2 << i));
                    ways.push(Way::Lane(lane));
                } else {
                    ways.push(one.map_or(Way::Other, Way::Lane));
                }
            }
            if count >= 2
                && let Some(blank) = self.blank(code(count - 2), code(count - 1))
            {
                ways[count - 2] = Way::Blank(blank);
                if count >= 3
                    && let Some(stop) = self.stop(code(count - 3), code(count - 1))
                {
                    ways[count - 3] = Way::Blank(Blank { stop, ..blank });
                }
            }
        } else {
            ways.push(self.lane(&self.out.insts).map_or(Way::Other, Way::Lane));
        }
        if !ways.iter().all(|w| matches!(w, Way::Other)) {
            self.out.words = self.words(&row, &ways)?;
            self.out.ways = ways;
            self.out.table = self.out.masks.len();
            self.out.masks.extend(row);
        }
        Ok(())
    }

    fn class(&self, i: u32) -> Class {
        self.classes.out.classes[i as usize]
    }

    /// The bytes that something after a lane may take, when all there is after it is either nothing or
    /// something that may be left out.
    fn more(&self, code: &[Inst]) -> Option<[u64; 4]> {
        let &[Inst::Alt { at, table }, ..] = code else {
            return matches!(code, [Inst::Match, ..]).then_some([0; 4]);
        };
        let row = &self.out.masks[table as usize..table as usize + ROW];
        let last = row.iter().fold(0, |all, m| all | m).checked_ilog2()?;
        let left_out = self.out.insts[self.out.targets[(at + last) as usize] as usize];
        // The bytes that a character begins with.
        let leads = Bytes::of(&Need::any());
        let leads = (0..256).filter(|&b| leads.has(b));
        if left_out != Inst::Match || row[256] != 1 << last || leads.clone().any(|b| row[b] >> last & 1 == 0) {
            return None;
        }
        let mut more = [0; 4];
        for b in leads.filter(|&b| row[b] != 1 << last) {
            more[b / 64] |= 1 << (b % 64);
        }
        Some(more)
    }

    /// A lane with the character it begins with, if any, and what follows that.
    fn skipped<'a>(&self, code: &'a [Inst]) -> (Lane, &'a [Inst]) {
        let mut lane = Lane {
            skip: Class::NONE,
            must: false,
            back: false,
            run: Class::NONE,
            most: NO_LIMIT,
            quick: Class::NONE,
            small: None,
            tail: Class::NONE,
            more: [0; 4],
        };
        let [
            Inst::Run { class, lo, hi: 1 } | Inst::Greedy { class, lo, hi: 1, .. },
            rest @ ..,
        ] = code
        else {
            return (lane, code);
        };
        if !matches!(rest, [Inst::Run { .. } | Inst::Greedy { .. }, ..]) {
            return (lane, code);
        }
        lane.skip = self.class(*class);
        lane.must = *lo == 1;
        lane.back = matches!(code[0], Inst::Greedy { .. });
        (lane, rest)
    }

    fn lane(&self, code: &[Inst]) -> Option<Lane> {
        let (lane, rest) = self.skipped(code);
        let read = |mut lane: Lane, code: &[Inst]| {
            let [Inst::Run { class, lo: 1, hi }, rest @ ..] = code else {
                return None;
            };
            lane.run = self.class(*class);
            lane.quick = lane.run;
            lane.most = *hi;
            if *hi != NO_LIMIT {
                lane.quick.wide = Wide::None;
            }
            // A look at ASCII text takes the character to skip for good.
            if lane.back && lane.run.meets(&lane.skip) {
                return None;
            }
            if let [
                Inst::Run {
                    class,
                    lo: 0,
                    hi: NO_LIMIT,
                },
                rest @ ..,
            ] = rest
            {
                lane.tail = self.class(*class);
                lane.more = self.more(rest)?;
            } else {
                lane.more = self.more(rest)?;
            }
            Some(lane)
        };
        // What looks like a character to skip may be the run itself.
        read(lane, rest).or_else(|| {
            (rest.len() < code.len())
                .then(|| read(self.skipped(&[]).0, code))
                .flatten()
        })
    }

    /// `s?u*l+` and then `s?u+l*`, with the same after both: words that are capitals and then small letters.
    fn cased(&self, one: &[Inst], two: &[Inst]) -> Option<Lane> {
        let ((lane, one), (other, two)) = (self.skipped(one), self.skipped(two));
        let (
            [
                Inst::Run {
                    class: u,
                    lo: 0,
                    hi: NO_LIMIT,
                }
                | Inst::Greedy {
                    class: u,
                    lo: 0,
                    hi: NO_LIMIT,
                    ..
                },
                Inst::Run {
                    class: l,
                    lo: 1,
                    hi: NO_LIMIT,
                },
                one @ ..,
            ],
            [
                Inst::Run {
                    class: v,
                    lo: 1,
                    hi: NO_LIMIT,
                },
                Inst::Run {
                    class: m,
                    lo: 0,
                    hi: NO_LIMIT,
                },
                two @ ..,
            ],
        ) = (one, two)
        else {
            return None;
        };
        let (run, small) = (self.class(*u), self.class(*l));
        let more = self.more(one).filter(|more| self.more(two).as_ref() == Some(more))?;
        let same = lane.skip.is(&other.skip) && (lane.must, lane.back) == (other.must, other.back) && u == v && l == m;
        let apart = !run.meets(&small) && !lane.skip.meets(&run) && !lane.skip.meets(&small);
        (same && apart).then_some(Lane {
            run,
            quick: run,
            small: Some(small),
            more,
            ..lane
        })
    }

    /// How to look for many words at once, when a lane without a limit is the first way that text beginning
    /// with a letter can go.
    fn words(&mut self, row: &[u64], ways: &[Way]) -> Res<Option<Words>> {
        let first = |b: u8| match ways.get(row[usize::from(b)].trailing_zeros() as usize) {
            Some(Way::Lane(lane)) if lane.most == NO_LIMIT && lane.tail.is_none() => Some(lane),
            _ => None,
        };
        let Some(word) = first(b'a').filter(|lane| !lane.must) else {
            return Ok(None);
        };
        let letter = |lane: &Lane, b: u8| lane.run.has(b) || lane.small.is_some_and(|small| small.has(b));
        // The same letters in ASCII, cased or not.
        let alike = |lane: &Lane| {
            let same = |b| letter(lane, b) == letter(word, b) && lane.run.has(b) == word.run.has(b);
            (0..128).all(same) && lane.small.is_some() == word.small.is_some() && lane.more == word.more
        };
        let (mut letters, mut lead, mut capitals) = (Set::default(), Set::default(), Set::default());
        for b in 0..128 {
            let lane = first(b);
            if letter(word, b) {
                if word.goes_on(b) || lane.is_none_or(|lane| lane.must || lane.skip.has(b) || !alike(lane)) {
                    return Ok(None);
                }
                letters.add(b.into(), b.into());
                if word.small.is_some() && word.run.has(b) {
                    capitals.add(b.into(), b.into());
                }
            } else if !word.goes_on(b) && lane.is_some_and(|lane| lane.skip.has(b) && alike(lane)) {
                lead.add(b.into(), b.into());
            }
        }
        let (cased, more) = (word.small.is_some(), word.more);
        let mut class = |mut set: Set| {
            set.tidy();
            let class = self.classes.add(&set)?;
            Ok::<Class, String>(self.classes.out.classes[class as usize])
        };
        Ok(Some(Words {
            letters: class(letters)?,
            lead: class(lead)?,
            capitals: if cased { Some(class(capitals)?) } else { None },
            more,
        }))
    }

    /// `\s+(?!\S)` and then `\s+`.
    fn blank(&self, two: &[Inst], one: &[Inst]) -> Option<Blank> {
        let [
            // One is enough: this alternative only comes to blanks of which the one before can take none.
            Inst::Run { class: run, lo: 1, .. },
            Inst::Match,
            ..,
        ] = *one
        else {
            return None;
        };
        let [
            Inst::Greedy {
                class,
                lo: 1,
                hi: NO_LIMIT,
                ..
            },
            Inst::Next {
                class: other,
                not: true,
            },
            Inst::Match,
            ..,
        ] = *two
        else {
            return None;
        };
        (class == run && self.classes.opposite(run, other)).then(|| Blank {
            run: self.class(run),
            stop: Class::NONE,
        })
    }

    /// `\s*[\r\n]+` before those two: the class it ends with.
    fn stop(&self, three: &[Inst], one: &[Inst]) -> Option<Class> {
        let [Inst::Run { class: run, .. }, ..] = *one else {
            return None;
        };
        let [
            Inst::Greedy {
                class,
                lo: 0,
                hi: NO_LIMIT,
                ..
            },
            Inst::Run { class: stop, lo: 1, .. },
            Inst::Match,
            ..,
        ] = *three
        else {
            return None;
        };
        let stops = self.class(stop);
        (class == run && stops.wide == Wide::None && self.classes.within(stop, run)).then_some(stops)
    }
}
