//! A parsed pattern, and the steps Oniguruma takes from there: it joins texts, drops groups that do
//! not capture, spells out texts whose case does not matter and settles what look-behinds do.

use super::ast::{self, Anchor, Mode, NO_LIMIT};
use super::set::{LAST, Set};
use super::shape::each;
use super::unicode::folds;

/// Added to a character whose bytes never stand in well-formed text.
pub const NEVER: u32 = 0x8000_0000;
/// The place of a group whose end has not been read yet.
pub const OPEN: usize = usize::MAX;
/// The longest text, in bytes, that takes the place of a repeat of a shorter one.
const MAX_COPIED: u32 = 100;
/// The most characters a look-behind may step back, when there is a most.
const MAX_BEHIND: u32 = 65_535;

type Res<T> = Result<T, String>;

/// One node of a pattern, as Oniguruma builds it. Children are indices into [`Tree::nodes`]. Two
/// nodes never share a child, so a pass over the tree may put another node in the place of one.
#[derive(Clone, Debug)]
pub enum Node {
    /// These characters, whatever their case with `fold`.
    Text {
        text: Vec<u32>,
        fold: bool,
    },
    Class(Set),
    List(Vec<usize>),
    /// The first that leads to a match wins.
    Alt(Vec<usize>),
    Repeat {
        x: usize,
        lo: u32,
        hi: u32,
        lazy: bool,
    },
    Atomic(usize),
    /// A part under options of its own.
    Under(usize),
    Group {
        x: usize,
        index: u32,
        named: bool,
    },
    At(Anchor),
    /// `varying` marks a look-behind of varying length once it is known.
    Look {
        x: usize,
        behind: bool,
        not: bool,
        varying: bool,
    },
    /// The text of one of the groups again. `inside` says one of them was still open.
    Back {
        groups: Vec<u32>,
        fold: bool,
        named: bool,
        inside: bool,
    },
    /// `\R`
    Newline,
    Keep,
    Fail,
}

impl Node {
    pub fn empty() -> Node {
        Node::Text {
            text: Vec::new(),
            fold: false,
        }
    }
}

/// How many characters a node takes. `sure` says it can take the fewest wherever it stands.
#[derive(Clone, Copy)]
struct Span {
    lo: u32,
    hi: u32,
    sure: bool,
}

impl Span {
    fn exactly(n: u32, sure: bool) -> Span {
        Span { lo: n, hi: n, sure }
    }

    fn either(self, other: Span) -> Span {
        let sure = match self.lo.cmp(&other.lo) {
            std::cmp::Ordering::Less => self.sure,
            std::cmp::Ordering::Equal => self.sure || other.sure,
            std::cmp::Ordering::Greater => other.sure,
        };
        Span {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            sure,
        }
    }
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Where each group is, by its number; group 0 is nowhere.
    pub groups: Vec<usize>,
    /// Names and the groups they name.
    pub names: Vec<(String, u32)>,
    /// Which groups back-references read.
    read: Vec<bool>,
    /// The spans of groups found so far, and which are being looked at.
    spans: Vec<Option<Span>>,
    busy: Vec<bool>,
    /// While the tree is tuned: which groups the place is in.
    held: Vec<bool>,
}

fn is_word_edge(node: &ast::Node) -> bool {
    use Anchor::{NotWordEdge, NotWordEdgeAscii, WordEdge, WordEdgeAscii};
    matches!(
        node,
        ast::Node::At(WordEdge | NotWordEdge | WordEdgeAscii | NotWordEdgeAscii)
    )
}

/// Which of `?`, `*`, `+`, `??`, `*?` and `+?` a repeat is.
fn kind(lo: u32, hi: u32, lazy: bool) -> Option<usize> {
    let kind = match (lo, hi) {
        (0, 1) => 0,
        (0, NO_LIMIT) => 1,
        (1, NO_LIMIT) => 2,
        _ => return None,
    };
    Some(if lazy { kind + 3 } else { kind })
}

/// What a repeat of a repeat becomes, a row for each inner kind and a column for each outer one:
/// `=` the inner one, `*` and `+` a greedy and `l` a lazy loop, `?` a lazy option, `o` a lazy
/// option of a greedy `+`, `.` what it is.
const NESTED: [&[u8; 6]; 6] = [b"=**?l.", b"===oo=", b"**=.o=", b"=ll=ll", b"======", b".*+ll="];

/// `{n}` of `{m}` is one repeat.
fn times(x: usize, outer: (u32, u32, bool), inner: (u32, u32)) -> Res<Option<Node>> {
    let (lo, hi, lazy) = outer;
    if lo != hi || inner.0 != inner.1 {
        return Ok(None);
    }
    let n = u64::from(lo) * u64::from(inner.0);
    if n > 0 && n >= i32::MAX as u64 {
        return Err("too big number for repeat range".into());
    }
    Ok(Some(Node::Repeat {
        x,
        lo: n as u32,
        hi: n as u32,
        lazy,
    }))
}

impl Tree {
    pub fn new() -> Tree {
        Tree {
            groups: vec![OPEN],
            ..Tree::default()
        }
    }

    pub fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// One character of a class, in any case with `fold`; `not` turns the class around at the end.
    pub fn class(&mut self, mut set: Set, not: bool, fold: bool) -> usize {
        let long = if fold { folds().close(&mut set) } else { Vec::new() };
        let first = self.add(Node::Class(if not { set.negate() } else { set }));
        if not || long.is_empty() {
            return first;
        }
        let ways = std::iter::once(first)
            .chain(long.into_iter().map(|k| self.spelled(k)))
            .collect();
        self.add(Node::Alt(ways))
    }

    /// The characters folding entry `k` folds to, each in any spelling.
    fn spelled(&mut self, k: usize) -> usize {
        let entry = &folds().entries[k];
        let one = |&c: &u32| self.add(Node::Class(folds().spellings(c)));
        let nodes = entry.to[..entry.len()].iter().map(one).collect();
        self.add(Node::List(nodes))
    }

    /// Repeat node `y`. A repeat that says more than it needs to is made simpler, as Oniguruma does.
    pub fn repeat(&mut self, y: usize, lo: u32, mut hi: u32, lazy: bool) -> Res<usize> {
        if let Node::Repeat {
            lo: lo2,
            hi: hi2,
            lazy: lazy2,
            ..
        } = self.nodes[y]
        {
            match (kind(lo2, hi2, lazy2), kind(lo, hi, lazy)) {
                // One round of `*` or `+` takes all there is.
                (Some(1 | 2), None) if hi != NO_LIMIT && hi > 1 && !lazy => hi = lo.max(1),
                (Some(_), None) => (),
                _ => {
                    let node = self.again(y, lo, hi, lazy)?;
                    return Ok(self.add(node));
                }
            }
        }
        Ok(self.add(Node::Repeat { x: y, lo, hi, lazy }))
    }

    /// A repeat of the repeat `y`, as one where that says the same.
    fn again(&mut self, y: usize, lo: u32, hi: u32, lazy: bool) -> Res<Node> {
        let as_is = Node::Repeat { x: y, lo, hi, lazy };
        let Node::Repeat {
            x,
            lo: lo2,
            hi: hi2,
            lazy: lazy2,
        } = self.nodes[y]
        else {
            return Ok(as_is);
        };
        let (Some(outer), Some(inner)) = (kind(lo, hi, lazy), kind(lo2, hi2, lazy2)) else {
            return Ok(times(x, (lo, hi, lazy), (lo2, hi2))?.unwrap_or(as_is));
        };
        Ok(match NESTED[inner][outer] {
            b'=' => self.nodes[y].clone(),
            b'*' => Node::Repeat {
                x,
                lo: 0,
                hi: NO_LIMIT,
                lazy: false,
            },
            b'+' => Node::Repeat {
                x,
                lo: 1,
                hi: NO_LIMIT,
                lazy: false,
            },
            b'l' => Node::Repeat {
                x,
                lo: 0,
                hi: NO_LIMIT,
                lazy: true,
            },
            b'?' => Node::Repeat {
                x,
                lo: 0,
                hi: 1,
                lazy: true,
            },
            b'o' => {
                let x = self.add(Node::Repeat {
                    x,
                    lo: 1,
                    hi: NO_LIMIT,
                    lazy: false,
                });
                Node::Repeat {
                    x,
                    lo: 0,
                    hi: 1,
                    lazy: true,
                }
            }
            _ => as_is,
        })
    }

    /// Whether a repeat may not follow node `x`.
    pub fn unrepeatable(&self, x: usize) -> bool {
        match &self.nodes[x] {
            Node::At(_) | Node::Look { .. } | Node::Keep => true,
            Node::Alt(nodes) => nodes.iter().any(|&y| self.unrepeatable(y)),
            _ => false,
        }
    }

    /// Take the last character of a text of more than one off, as a node of its own: a repeat after
    /// a text is for that character.
    pub fn split(&mut self, x: usize) -> Option<usize> {
        match &mut self.nodes[x] {
            Node::Text { text, fold } if text.len() > 1 => {
                let last = Node::Text {
                    fold: *fold,
                    text: vec![text.pop()?],
                };
                Some(self.add(last))
            }
            _ => None,
        }
    }

    /// Make a parsed pattern ready to be matched, in the order Oniguruma does it, which decides
    /// which error is reported.
    pub fn finish(mut self, root: usize) -> Res<ast::Node> {
        self.join(root);
        let mut count = self.groups.len() - 1;
        if !self.names.is_empty() {
            // Once a group has a name, those without one do not capture, and only a name may refer
            // to a group.
            let mut numbers = vec![0; count + 1];
            count = 0;
            self.only_named(root, &mut numbers, &mut count)?;
            self.groups.truncate(count + 1);
            for node in &mut self.nodes {
                if let Node::Back { groups, named, .. } = node {
                    if !*named {
                        return Err("numbered backref/call is not allowed. (use name)".into());
                    }
                    groups.iter_mut().for_each(|g| *g = numbers[*g as usize]);
                }
            }
        }
        self.read = vec![false; count + 1];
        for node in &self.nodes {
            if let Node::Back { groups, .. } = node {
                for &g in groups {
                    *self.read.get_mut(g as usize).ok_or("invalid backref number/name")? = true;
                }
            }
        }
        self.spans = vec![None; count + 1];
        self.busy = vec![false; count + 1];
        self.held = vec![false; count + 1];
        self.tune(root, false)?;
        Ok(self.lower(root, false))
    }

    /// Join texts next to each other in a sequence, when case matters in both or in neither.
    fn join(&mut self, x: usize) {
        match &mut self.nodes[x] {
            Node::List(nodes) => {
                let mut out: Vec<usize> = Vec::with_capacity(nodes.len());
                for y in std::mem::take(nodes) {
                    self.join(y);
                    if let Some(&last) = out.last()
                        && last != y
                        && let Ok([Node::Text { text, fold }, Node::Text { text: more, fold: same }]) =
                            self.nodes.get_disjoint_mut([last, y])
                        && fold == same
                    {
                        text.append(more);
                        continue;
                    }
                    out.push(y);
                }
                self.nodes[x] = Node::List(out);
            }
            Node::Alt(nodes) => {
                for y in nodes.clone() {
                    self.join(y);
                }
            }
            &mut (Node::Repeat { x: y, .. }
            | Node::Atomic(y)
            | Node::Under(y)
            | Node::Group { x: y, .. }
            | Node::Look { x: y, .. }) => self.join(y),
            _ => (),
        }
    }

    /// Take groups without a name away and count the others anew. Returns whether `x` was such a group.
    fn only_named(&mut self, x: usize, numbers: &mut [u32], last: &mut usize) -> Res<bool> {
        match self.nodes[x] {
            Node::List(ref nodes) | Node::Alt(ref nodes) => {
                for y in nodes.clone() {
                    self.only_named(y, numbers, last)?;
                }
            }
            Node::Repeat { x: y, lo, hi, lazy } => {
                if self.only_named(y, numbers, last)? && matches!(self.nodes[y], Node::Repeat { .. }) {
                    self.nodes[x] = self.again(y, lo, hi, lazy)?;
                }
            }
            Node::Group { x: y, named: false, .. } => {
                self.nodes[x] = std::mem::replace(&mut self.nodes[y], Node::Fail);
                self.only_named(x, numbers, last)?;
                return Ok(true);
            }
            Node::Group { x: y, index, named } => {
                *last += 1;
                numbers[index as usize] = *last as u32;
                self.groups[*last] = x;
                self.nodes[x] = Node::Group {
                    x: y,
                    index: *last as u32,
                    named,
                };
                self.only_named(y, numbers, last)?;
            }
            Node::Atomic(y) | Node::Under(y) | Node::Look { x: y, .. } => {
                self.only_named(y, numbers, last)?;
            }
            _ => (),
        }
        Ok(false)
    }

    /// Spell texts out whose case does not matter, and settle what look-behinds do.
    fn tune(&mut self, x: usize, behind: bool) -> Res<()> {
        match &mut self.nodes[x] {
            Node::Text { text, fold: true } => {
                let text = std::mem::take(text);
                self.nodes[x] = self.spell(&text, behind);
            }
            Node::List(nodes) | Node::Alt(nodes) => {
                for y in nodes.clone() {
                    self.tune(y, behind)?;
                }
            }
            &mut Node::Repeat { x: y, lo, hi, .. } => {
                self.tune(y, behind)?;
                if lo == hi && (2..=MAX_COPIED).contains(&lo) {
                    self.copy_out(x, y, lo);
                }
            }
            &mut (Node::Atomic(y) | Node::Under(y)) => self.tune(y, behind)?,
            &mut Node::Group { x: y, index, .. } => {
                self.held[index as usize] = true;
                self.tune(y, behind)?;
                self.held[index as usize] = false;
            }
            // A group has no end from the moment it is opened again: nothing in it can refer to it.
            Node::Back { groups, .. } => groups.retain(|&g| !self.held[g as usize]),
            &mut Node::Look {
                x: y,
                behind: true,
                not,
                ..
            } => self.look_behind(x, y, not, behind)?,
            &mut Node::Look { x: y, .. } => self.tune(y, behind)?,
            // Oniguruma matches it there in a way of its own.
            Node::Newline if behind => return Err("`\\R` in a look-behind is not supported".into()),
            _ => (),
        }
        Ok(())
    }

    /// Make `n` times the short text `y` one text, in the place of node `x`.
    fn copy_out(&mut self, x: usize, y: usize, n: u32) {
        let Node::Text { text, .. } = &self.nodes[y] else {
            return;
        };
        let bytes = |&c: &u32| match c & !NEVER {
            0..0x80 => 1,
            0x80..0x800 => 2,
            0x800..0x1_0000 => 3,
            _ => 4,
        };
        if text.iter().map(bytes).sum::<u32>() * n <= MAX_COPIED {
            self.nodes[x] = Node::Text {
                text: text.repeat(n as usize),
                fold: false,
            };
        }
    }

    /// A text with every way to write it. A look-behind goes character by character.
    fn spell(&mut self, text: &[u32], behind: bool) -> Node {
        let codes: Vec<u32> = text.iter().map(|c| c & !NEVER).collect();
        let (mut out, mut run) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < text.len() {
            let Some(way) = folds().at(&codes, at, behind) else {
                run.push(text[at]);
                at += 1;
                continue;
            };
            if !run.is_empty() {
                out.push(self.add(Node::Text {
                    text: std::mem::take(&mut run),
                    fold: false,
                }));
            }
            at += way.take;
            let mut x = self.add(Node::Class(way.one));
            if let Some(k) = way.long {
                let long = self.spelled(k);
                x = self.add(Node::Alt(vec![x, long]));
            }
            out.push(x);
        }
        if !run.is_empty() || out.is_empty() {
            out.push(self.add(Node::Text { text: run, fold: false }));
        }
        if out.len() == 1 {
            self.nodes[out[0]].clone()
        } else {
            Node::List(out)
        }
    }

    /// Settle look-behind `x` with body `y`; `behind` says it is itself inside one.
    fn look_behind(&mut self, x: usize, y: usize, not: bool, behind: bool) -> Res<()> {
        let bad = || "invalid pattern in look-behind".to_string();
        let mut used = false;
        if !self.may_look_back(y, not, &mut used) {
            return Err(bad());
        }
        self.tune(y, true)?;
        let long = self.runs_into_more(y);
        if self.trim(y) {
            return Err(bad());
        }
        let span = self.span(y)?;
        if span.hi != NO_LIMIT && span.hi > MAX_BEHIND || span.lo > MAX_BEHIND {
            return Err(bad());
        }
        if span.lo == 0 && span.sure && !used {
            // It can always end where it begins.
            self.nodes[x] = if not { Node::Fail } else { Node::empty() };
            return Ok(());
        }
        self.nodes[x] = Node::Look {
            x: y,
            behind: true,
            not,
            varying: span.lo != span.hi,
        };
        let Node::Alt(nodes) = &self.nodes[y] else {
            return Ok(());
        };
        if span.lo == span.hi {
            return Ok(());
        }
        let nodes = nodes.clone();
        for &one in &nodes[1..] {
            let span = self.span(one)?;
            if span.lo != span.hi || span.lo == NO_LIMIT {
                return Ok(());
            }
        }
        // Whether Oniguruma has shortened an alternative like ` *b` depends on how its parts are written. If not,
        // the alternatives stay together, which matters to groups and, at the start of the text, to word edges.
        let mut matters = used;
        for &one in &nodes {
            if self.span(one)?.lo == 0 {
                each(&self.lower(one, true), &mut |x| matters |= is_word_edge(x));
            }
        }
        if long && matters {
            return Err(
                "a look-behind like `(?<=a| *b|\\B)`, with a repeat at the start of an alternative after the first and \
                 a word edge or a group that is read again, is not supported"
                    .into(),
            );
        }
        // Alternatives of different lengths are look-behinds of their own.
        let nodes = nodes
            .into_iter()
            .map(|x| {
                self.add(Node::Look {
                    x,
                    behind: true,
                    not,
                    varying: false,
                })
            })
            .collect();
        self.nodes[x] = if not { Node::List(nodes) } else { Node::Alt(nodes) };
        self.tune(x, behind)
    }

    /// Whether a look-behind may have `x` in it. `used` is set when more depends on `x` than
    /// whether it matches.
    fn may_look_back(&self, x: usize, not: bool, used: &mut bool) -> bool {
        match self.nodes[x] {
            Node::List(ref nodes) | Node::Alt(ref nodes) => nodes.iter().all(|&y| self.may_look_back(y, not, used)),
            Node::Repeat { x: y, .. } | Node::Atomic(y) | Node::Under(y) => self.may_look_back(y, not, used),
            Node::Group { x: y, index, .. } => {
                let may = !not && self.may_look_back(y, not, used);
                *used |= may && self.read[index as usize];
                may
            }
            Node::At(a) => a != Anchor::TextEnd && a != Anchor::TextEndNewline,
            Node::Look {
                x: y,
                behind,
                not: never,
                ..
            } => behind && (not || !never) && self.may_look_back(y, not, used),
            Node::Keep => {
                *used = true;
                true
            }
            _ => true,
        }
    }

    /// Whether an alternative after the first has a greedy repeat without a limit that something follows.
    fn runs_into_more(&self, x: usize) -> bool {
        let endless = |&y: &usize| {
            matches!(
                self.nodes[y],
                Node::Repeat {
                    hi: NO_LIMIT,
                    lazy: false,
                    ..
                }
            )
        };
        let runs = |&y: &usize| match &self.nodes[y] {
            Node::List(nodes) => nodes.iter().rev().skip(1).any(endless),
            _ => false,
        };
        matches!(&self.nodes[x], Node::Alt(nodes) if nodes[1..].iter().any(runs))
    }

    /// Make repeats at the start of a look-behind take no more than they must. Returns whether
    /// nothing was left of an alternative.
    fn trim(&mut self, x: usize) -> bool {
        match &self.nodes[x] {
            Node::Alt(nodes) => nodes.clone().into_iter().any(|y| self.trim_one(y)),
            _ => self.trim_one(x),
        }
    }

    fn trim_one(&mut self, x: usize) -> bool {
        match &self.nodes[x] {
            Node::Repeat { .. } => {
                self.shorten(x);
                false
            }
            Node::List(nodes) => nodes.clone().into_iter().all(|y| self.shorten(y)),
            _ => false,
        }
    }

    /// Returns whether node `x` is a repeat that now takes nothing.
    fn shorten(&mut self, x: usize) -> bool {
        let Node::Repeat { x: y, lo, lazy, .. } = self.nodes[x] else {
            return false;
        };
        let plain = matches!(self.nodes[y], Node::Text { .. } | Node::Class(_) | Node::Back { .. });
        if plain {
            self.nodes[x] = Node::Repeat { x: y, lo, hi: lo, lazy };
        }
        plain && lo == 0
    }

    /// How many characters node `x` takes.
    fn span(&mut self, x: usize) -> Res<Span> {
        let nothing = Span::exactly(0, true);
        Ok(match self.nodes[x] {
            // A reference may lead to a group whose text is not spelled out yet.
            Node::Text { fold: true, .. } => return Err("invalid pattern in look-behind".into()),
            Node::Text { ref text, .. } => Span::exactly(text.len() as u32, true),
            Node::Class(_) => Span::exactly(1, true),
            Node::Newline => return Err("`\\R` in a look-behind is not supported".into()),
            Node::Keep | Node::Fail => nothing,
            Node::At(_) | Node::Look { .. } => Span::exactly(0, false),
            Node::List(ref nodes) => {
                let mut all = nothing;
                for y in nodes.clone() {
                    let one = self.span(y)?;
                    all.lo = all.lo.saturating_add(one.lo);
                    all.hi = all.hi.saturating_add(one.hi);
                    all.sure &= one.sure;
                }
                all
            }
            Node::Alt(ref nodes) => self.either(nodes.clone())?,
            Node::Repeat { hi: 0, .. } => nothing,
            Node::Repeat { x: y, lo, hi, .. } => {
                let one = self.span(y)?;
                let most = if hi == NO_LIMIT {
                    NO_LIMIT
                } else {
                    one.hi.saturating_mul(hi)
                };
                Span {
                    lo: one.lo.saturating_mul(lo),
                    hi: most,
                    sure: one.sure,
                }
            }
            Node::Atomic(y) | Node::Under(y) => self.span(y)?,
            Node::Group { x: y, index, .. } => {
                let index = index as usize;
                let mut span = Span {
                    lo: 0,
                    hi: NO_LIMIT,
                    sure: false,
                };
                if let Some(known) = self.spans[index] {
                    span = known;
                } else if !self.busy[index] {
                    self.busy[index] = true;
                    span = self.span(y)?;
                    self.busy[index] = false;
                    self.spans[index] = Some(span);
                }
                Span { sure: false, ..span }
            }
            Node::Back { inside: true, .. } => Span::exactly(0, false),
            Node::Back { ref groups, .. } if groups.is_empty() => Span::exactly(0, false),
            Node::Back { ref groups, .. } => {
                let nodes = groups.iter().map(|&g| self.groups[g as usize]).collect();
                Span {
                    sure: false,
                    ..self.either(nodes)?
                }
            }
        })
    }

    fn either(&mut self, nodes: Vec<usize>) -> Res<Span> {
        let mut all = self.span(nodes[0])?;
        for &y in &nodes[1..] {
            all = all.either(self.span(y)?);
        }
        Ok(all)
    }

    /// Node `x` as the matcher takes it. `behind` says it is in a look-behind, where nothing past its
    /// end can be read: what is taken once and for all has to stop there by itself.
    fn lower(&self, x: usize, behind: bool) -> ast::Node {
        use ast::Node as Out;
        let all = |nodes: &[usize]| nodes.iter().map(|&y| self.lower(y, behind)).collect::<Vec<_>>();
        match self.nodes[x] {
            Node::Text { ref text, .. } => {
                let one = |&c: &u32| {
                    if c > LAST || (0xD800..0xE000).contains(&c) {
                        Out::Fail
                    } else {
                        Out::char(c)
                    }
                };
                Out::cat(text.iter().map(one).collect())
            }
            Node::Class(ref set) if set.is_empty() => Out::Fail,
            Node::Class(ref set) => Out::Class(set.clone()),
            Node::List(ref nodes) => Out::cat(all(nodes)),
            Node::Alt(ref nodes) => Out::Alt(all(nodes)),
            Node::Repeat { x: y, lo, hi, lazy } => {
                let mode = if lazy { Mode::Lazy } else { Mode::Greedy };
                Out::Rep {
                    x: Box::new(self.lower(y, behind)),
                    lo,
                    hi,
                    mode,
                }
            }
            Node::Atomic(y) => {
                let y = self.lower(y, behind);
                Out::Atomic(Box::new(if behind { Out::Cat(vec![y, Out::Within]) } else { y }))
            }
            Node::Under(y) => self.lower(y, behind),
            Node::Group { x: y, index, .. } if self.read[index as usize] => Out::Group {
                x: Box::new(self.lower(y, behind)),
                index,
            },
            Node::Group { x: y, .. } => self.lower(y, behind),
            Node::At(a) => Out::At(a),
            Node::Look {
                x: y,
                behind: back,
                not,
                varying,
            } => Out::Look {
                x: Box::new(self.lower(y, behind || back)),
                behind: back,
                not,
                varying,
            },
            Node::Back { ref groups, .. } if groups.is_empty() => Out::Fail,
            Node::Back { ref groups, fold, .. } => Out::Back {
                groups: groups.clone(),
                fold,
            },
            Node::Newline => {
                // `(?>\r\n|[\n-\r\x85\u2028\u2029])`
                let both = Out::Cat(vec![Out::char('\r'.into()), Out::char('\n'.into())]);
                let one = Out::Class(Set {
                    ranges: vec![(0x0A, 0x0D), (0x85, 0x85), (0x2028, 0x2029)],
                });
                Out::Atomic(Box::new(Out::Alt(vec![both, one])))
            }
            Node::Keep => Out::Keep,
            Node::Fail => Out::Fail,
        }
    }
}
