//! What can be read off a pattern before it is compiled: a simpler form that matches the same, how
//! many characters its parts take, and what has to come next for each of them to match.

use super::ast::{Anchor, Mode, NO_LIMIT, Node};
use super::set::Set;

/// What has to come next for the rest of a pattern to match: a guess that never leaves out a
/// character that could lead to a match.
#[derive(Clone, Debug)]
pub struct Need {
    pub set: Set,
    /// Whether the rest can match at the end of the text.
    pub end: bool,
    /// Whether the rest matches whatever comes.
    pub sure: bool,
}

impl Need {
    /// Nothing is asked of what follows.
    pub fn any() -> Need {
        Need {
            set: Set::all(),
            end: true,
            sure: true,
        }
    }

    pub fn none() -> Need {
        Need {
            set: Set::default(),
            end: false,
            sure: false,
        }
    }

    /// What either of the two allows. `sure` stays as it is.
    pub fn or(&mut self, other: &Need) {
        self.set.add_all(&other.set);
        self.set.tidy();
        self.end |= other.end;
    }

    /// The same, when only characters of `set` or the end may come.
    fn only(&self, set: &Set, end: bool) -> Need {
        Need {
            set: self.set.meet(set),
            end: self.end && end,
            sure: false,
        }
    }
}

/// Whether a node can match without consuming.
pub fn nullable(node: &Node) -> bool {
    match node {
        Node::Fail | Node::Class(_) => false,
        Node::Look { .. } | Node::At(_) | Node::Back { .. } | Node::Keep | Node::Within => true,
        Node::Cat(nodes) => nodes.iter().all(nullable),
        Node::Alt(nodes) => nodes.iter().any(nullable),
        Node::Rep { x, lo, .. } => *lo == 0 || nullable(x),
        Node::Group { x, .. } | Node::Atomic(x) => nullable(x),
    }
}

/// The fewest and the most characters a node consumes; [`NO_LIMIT`] when there is no most.
pub fn width(node: &Node) -> (u32, u32) {
    match node {
        Node::Class(_) => (1, 1),
        Node::Fail | Node::Look { .. } | Node::At(_) | Node::Keep | Node::Within => (0, 0),
        Node::Back { .. } => (0, NO_LIMIT),
        Node::Cat(nodes) => nodes.iter().map(width).fold((0, 0), |all, one| {
            // `NO_LIMIT` is the greatest number, so it stays when something is added.
            (u32::saturating_add(all.0, one.0), u32::saturating_add(all.1, one.1))
        }),
        Node::Alt(nodes) => nodes
            .iter()
            .map(width)
            .fold((NO_LIMIT, 0), |all, one| (all.0.min(one.0), all.1.max(one.1))),
        Node::Rep { x, lo, hi, .. } => {
            let one = width(x);
            (one.0.saturating_mul(*lo), one.1.saturating_mul(*hi))
        }
        Node::Group { x, .. } | Node::Atomic(x) => width(x),
    }
}

/// Whether a node always matches, whatever the text.
fn sure(node: &Node) -> bool {
    match node {
        Node::Keep => true,
        Node::Cat(nodes) => nodes.iter().all(sure),
        Node::Alt(nodes) => nodes.iter().any(sure),
        Node::Rep { x, lo, .. } => *lo == 0 || sure(x),
        Node::Group { x, .. } | Node::Atomic(x) => sure(x),
        _ => false,
    }
}

/// What has to come next for the node and then the rest, which needs `rest`, to match.
pub fn before(node: &Node, rest: &Need) -> Need {
    Need {
        sure: rest.sure && sure(node),
        ..first(node, rest)
    }
}

fn first(node: &Node, rest: &Need) -> Need {
    match node {
        Node::Keep => rest.clone(),
        Node::Fail => Need::none(),
        Node::Class(set) => Need {
            set: set.clone(),
            end: false,
            sure: false,
        },
        Node::Cat(nodes) => {
            // Only the nodes up to the first one that always consumes matter.
            let count = nodes.iter().take_while(|x| nullable(x)).count();
            let last = nodes.get(count).map_or_else(|| rest.clone(), |x| first(x, rest));
            nodes[..count].iter().rev().fold(last, |rest, x| first(x, &rest))
        }
        Node::Alt(nodes) => {
            let mut all = Need::none();
            for x in nodes {
                let one = first(x, rest);
                all.set.add_all(&one.set);
                all.end |= one.end;
            }
            all.set.tidy();
            all
        }
        Node::Rep { hi: 0, .. } => rest.clone(),
        Node::Rep { x, lo, .. } => {
            let mut one = first(x, rest);
            if *lo == 0 {
                one.or(rest);
            }
            one
        }
        Node::Group { x, .. } | Node::Atomic(x) => first(x, rest),
        Node::Look {
            x,
            behind: false,
            not: false,
            ..
        } => {
            let ahead = first(x, &Need::any());
            rest.only(&ahead.set, ahead.end)
        }
        Node::Look {
            x,
            behind: false,
            not: true,
            ..
        } => match &**x {
            Node::Class(set) => rest.only(&set.negate(), true),
            _ => Need {
                sure: false,
                ..rest.clone()
            },
        },
        Node::At(Anchor::TextEnd) => rest.only(&Set::default(), true),
        Node::At(Anchor::TextEndNewline | Anchor::LineEnd) => rest.only(&Set::one('\n'.into()), true),
        Node::At(_) | Node::Look { .. } => Need {
            sure: false,
            ..rest.clone()
        },
        // A run before `Within` may have to give some back, whatever comes after it.
        Node::Back { .. } | Node::Within => Need {
            sure: false,
            ..Need::any()
        },
    }
}

/// Which bytes begin the UTF-8 form of a member of the set: bit `b % 64` of word `b / 64`.
pub fn lead_bytes(set: &Set) -> [u64; 4] {
    let lead = |c: u32| match c {
        0..0x80 => c,
        0x80..0x800 => 0xC0 | c >> 6,
        0x800..0x1_0000 => 0xE0 | c >> 12,
        _ => 0xF0 | c >> 18,
    };
    let mut out = [0; 4];
    for &(lo, hi) in &set.ranges {
        for b in lead(lo)..=lead(hi) {
            out[b as usize / 64] |= 1 << (b % 64);
        }
    }
    // A range may cross these, but no character begins with one.
    out[2] = 0;
    out
}

/// The items of a node taken as a sequence.
fn items(node: Node) -> Vec<Node> {
    match node {
        Node::Cat(nodes) => nodes,
        _ => vec![node],
    }
}

/// A node that matches the same text in the same way with less work: nested sequences and
/// alternatives made flat, characters next to each other as alternatives made a class, common
/// beginnings of alternatives matched once.
pub fn simplify(node: Node) -> Node {
    let inside = |x: Box<Node>| Box::new(simplify(*x));
    match node {
        Node::Cat(nodes) => {
            let nodes: Vec<Node> = nodes.into_iter().flat_map(|x| items(simplify(x))).collect();
            if nodes.contains(&Node::Fail) {
                Node::Fail
            } else {
                Node::cat(nodes)
            }
        }
        Node::Alt(nodes) => {
            let flat = |x| match simplify(x) {
                Node::Fail => Vec::new(),
                Node::Alt(nodes) => nodes,
                x => vec![x],
            };
            choose(nodes.into_iter().flat_map(flat).collect())
        }
        Node::Rep { hi: 0, .. } => Node::empty(),
        Node::Rep { x, lo, hi, mode } => match simplify(*x) {
            x if x == Node::empty() => x,
            Node::Fail if lo == 0 => Node::empty(),
            Node::Fail => Node::Fail,
            x if (lo, hi) == (1, 1) => {
                if mode == Mode::Possessive {
                    atomic(x)
                } else {
                    x
                }
            }
            x => Node::Rep {
                x: Box::new(x),
                lo,
                hi,
                mode,
            },
        },
        Node::Group { x, index } => Node::Group { x: inside(x), index },
        Node::Atomic(x) => atomic(simplify(*x)),
        Node::Look {
            x,
            behind,
            not,
            varying,
        } => match simplify(*x) {
            x if x == Node::empty() || x == Node::Fail => {
                if (x == Node::Fail) == not {
                    Node::empty()
                } else {
                    Node::Fail
                }
            }
            x => Node::Look {
                x: Box::new(x),
                behind,
                not,
                varying,
            },
        },
        _ => node,
    }
}

/// A node that keeps the first way it finds.
fn atomic(node: Node) -> Node {
    match node {
        Node::Class(_) | Node::Fail | Node::At(_) | Node::Look { .. } | Node::Atomic(_) => node,
        Node::Cat(ref nodes) if nodes.is_empty() => node,
        Node::Rep {
            mode: Mode::Possessive, ..
        } => node,
        Node::Rep {
            x,
            lo,
            hi,
            mode: Mode::Greedy,
        } if matches!(*x, Node::Class(_)) => Node::Rep {
            x,
            lo,
            hi,
            mode: Mode::Possessive,
        },
        _ => Node::Atomic(Box::new(node)),
    }
}

/// Whether a node matches in one way only, so that alternatives beginning with it may share it.
fn single_way(node: &Node) -> bool {
    match node {
        Node::Class(_) => true,
        Node::Rep {
            x,
            mode: Mode::Possessive,
            ..
        } => matches!(**x, Node::Class(_)),
        _ => false,
    }
}

/// Alternatives as one node: characters side by side become a class, and a beginning that
/// neighbours share is matched once.
fn choose(nodes: Vec<Node>) -> Node {
    let mut out = Vec::new();
    let mut nodes = nodes.into_iter().peekable();
    while let Some(node) = nodes.next() {
        if let Node::Class(mut set) = node {
            while let Some(Node::Class(more)) = nodes.next_if(|x| matches!(x, Node::Class(_))) {
                set.add_all(&more);
            }
            set.tidy();
            out.push(Node::Class(set));
            continue;
        }
        let mut group = vec![items(node)];
        let begins = |x: &Node, first: Option<&Node>| match x {
            Node::Cat(nodes) => nodes.first() == first,
            x => Some(x) == first,
        };
        if group[0].first().is_some_and(single_way) {
            while let Some(x) = nodes.next_if(|x| begins(x, group[0].first())) {
                group.push(items(x));
            }
        }
        if group.len() == 1 {
            out.extend(group.pop().map(Node::cat));
            continue;
        }
        // All that the whole group has in common goes in front.
        let shortest = group.iter().map(Vec::len).min().unwrap_or(0);
        let same = |i: &usize| single_way(&group[0][*i]) && group.iter().all(|x| x[*i] == group[0][*i]);
        let count = (0..shortest).take_while(same).count();
        let tails = group.iter_mut().map(|x| Node::cat(x.split_off(count))).collect();
        let mut both = group.swap_remove(0);
        both.extend(items(choose(tails)));
        out.push(Node::Cat(both));
    }
    match out.len() {
        0 => Node::Fail,
        1 => out.remove(0),
        _ => Node::Alt(out),
    }
}

/// What in a pattern Oniguruma matches in ways that follow from how it compiles it, if anything.
pub fn oddity(node: &Node) -> Option<&'static str> {
    // For the sake of the `.*` it tries only the start of the text or of each line, where the test may fail.
    let mut tested = false;
    if leads_with_dots(node, &mut tested) == Some(true) && tested {
        return Some("`.*` right after a test like `(?=..)` or `\\b` that begins the pattern");
    }
    // It leaves some of these loops when a turn takes nothing, and lets others go on.
    let (mut counted, mut sets) = (false, false);
    each(node, &mut |x| {
        if let Node::Rep { x, lo, hi, .. } = x
            && *hi > 1
            && nullable(x)
        {
            counted |= (*lo > 1 || *hi != NO_LIMIT) && !empty_at_last(x);
            each(x, &mut |y| sets |= matches!(y, Node::Group { .. }));
        }
    });
    if sets {
        return Some("a back-reference to a group inside a repeat of what may match nothing, as in `(?:(a)|b?)*\\1`,");
    }
    counted.then_some("a counted repeat like `(..){2,3}` of what may match nothing before it has tried all else")
}

/// Whether the node can match nothing anywhere, and only does when nothing else led to a match.
fn empty_at_last(node: &Node) -> bool {
    match node {
        Node::Rep { x, lo, mode, .. } => *mode == Mode::Greedy && (*lo == 0 && !nullable(x) || empty_at_last(x)),
        Node::Cat(nodes) => nodes.iter().all(empty_at_last),
        Node::Alt(nodes) => nodes
            .split_last()
            .is_some_and(|(last, more)| empty_at_last(last) && !more.iter().any(nullable)),
        Node::Group { x, .. } => empty_at_last(x),
        _ => false,
    }
}

/// Call `f` for the node and every node in it.
pub fn each(node: &Node, f: &mut impl FnMut(&Node)) {
    f(node);
    match node {
        Node::Cat(nodes) | Node::Alt(nodes) => nodes.iter().for_each(|x| each(x, f)),
        Node::Rep { x, .. } | Node::Group { x, .. } | Node::Atomic(x) | Node::Look { x, .. } => each(x, f),
        _ => (),
    }
}

/// Whether what the node takes first is as many characters as there are, whatever they are; `None`
/// when it takes nothing. `tested` is set when a test comes before it.
fn leads_with_dots(node: &Node, tested: &mut bool) -> Option<bool> {
    match node {
        _ if width(node) == (0, 0) => {
            each(node, &mut |x| {
                *tested |= match x {
                    Node::At(a) => !matches!(a, Anchor::TextStart | Anchor::LineStart | Anchor::SearchStart),
                    _ => matches!(x, Node::Look { .. }),
                }
            });
            None
        }
        Node::Rep {
            x, hi: NO_LIMIT, mode, ..
        } => {
            let any = |set: &Set| set.join(&Set::one('\n'.into())) == Set::all();
            Some(*mode != Mode::Lazy && matches!(&**x, Node::Class(set) if any(set)))
        }
        Node::Cat(nodes) => nodes.iter().find_map(|x| leads_with_dots(x, tested)),
        Node::Alt(nodes) => nodes.iter().filter_map(|x| leads_with_dots(x, tested)).max(),
        Node::Group { x, .. } | Node::Atomic(x) => leads_with_dots(x, tested),
        _ => Some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::parse;
    use super::*;

    fn simple(pattern: &str) -> Node {
        simplify(parse(pattern).expect(pattern))
    }

    #[test]
    fn patterns_that_say_the_same_become_the_same() {
        for (a, b) in [
            ("a|b|[c-e]", "[a-e]"),
            ("(?:(?:ab))c", "abc"),
            ("'s|'t|'re|'ve", "'(?:[st]|re|ve)"),
            ("abc|abd|ab", "ab(?:[cd]|)"),
            ("(?>a+)b", "a++b"),
            ("a{0}b|(?!)", "b"),
            ("(?:a|(?:b|cd))", "[ab]|cd"),
        ] {
            assert_eq!(simple(a), simple(b), "{a}");
        }
    }

    #[test]
    fn patterns_that_depend_on_how_they_are_compiled_are_odd() {
        for (pattern, want) in [
            ("(?=a).*b", true),
            (r"\b(?>.*)b", true),
            ("(?!a)(?m:.)+b|c", true),
            (r"(?:)*?\B.+", true),
            (".*b", false),
            ("^.*b", false),
            ("(?=a).*?b", false),
            ("(?=a)b.*", false),
            ("(?=a).{2}", false),
            (r"(?:\Ba?){2}", true),
            ("(?:|a){1,2}", true),
            ("(?:a??b?){2,}", true),
            ("(?:a?b*){2}", false),
            ("(?:a|b|)*{3}", false),
            ("(?:|a)+", false),
            (r"(?:(a)|b?)*\1", true),
            (r"(?:(a)|b)*\1", false),
            ("(?:(a)|b?)*", false),
        ] {
            assert_eq!(oddity(&parse(pattern).expect(pattern)).is_some(), want, "{pattern}");
        }
    }

    #[test]
    fn widths_count_characters() {
        for (pattern, want) in [
            ("aé", (2, 2)),
            ("a|bcd", (1, 3)),
            ("a*", (0, NO_LIMIT)),
            ("(?:ab){2,3}", (4, 6)),
            ("(?=a)", (0, 0)),
        ] {
            assert_eq!(width(&simple(pattern)), want, "{pattern}");
        }
    }

    #[test]
    fn what_comes_next_is_never_left_out() {
        let need = |pattern: &str| before(&simple(pattern), &Need::any());
        let a = need("a?b");
        assert_eq!((a.set.ranges, a.end), (vec![(0x61, 0x62)], false));
        assert!(need("a*").end && need("a*").sure && !need("a+").sure);
        assert_eq!(need(r"\s+(?!\S)").set, need(r"\s").set);
        assert_eq!(need("(?![a-y])[a-z]").set, Set::one('z'.into()));
        assert!(need(r"(a)\1").set.has('a'.into()) && !need(r"$a").set.has('a'.into()));
    }
}
