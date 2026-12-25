//! A pattern ready to be matched: what [`super::tree`] makes of a parsed one.

use super::set::Set;

/// The upper bound of a repeat without one.
pub const NO_LIMIT: u32 = u32::MAX;

/// How a repeat gives characters back.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Mode {
    Greedy,
    Lazy,
    Possessive,
}

/// A test that consumes nothing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Anchor {
    /// The start of the text.
    TextStart,
    /// The end of the text.
    TextEnd,
    /// The end of the text, or before a newline that ends it.
    TextEndNewline,
    /// The start of the text or after a newline that does not end it.
    LineStart,
    /// The end of the text or before a newline.
    LineEnd,
    /// Where the search began.
    SearchStart,
    /// Between a word character and something else.
    WordEdge,
    NotWordEdge,
    /// As above with ASCII word characters.
    WordEdgeAscii,
    NotWordEdgeAscii,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Node {
    /// Matches nothing at all.
    Fail,
    /// One character of the set.
    Class(Set),
    /// One after another; none at all is the empty text.
    Cat(Vec<Node>),
    /// The first that leads to a match wins.
    Alt(Vec<Node>),
    Rep {
        x: Box<Node>,
        lo: u32,
        hi: u32,
        mode: Mode,
    },
    /// A group that a back-reference reads.
    Group {
        x: Box<Node>,
        index: u32,
    },
    /// Once matched, never tried another way.
    Atomic(Box<Node>),
    Look {
        x: Box<Node>,
        behind: bool,
        not: bool,
        /// Whether it is a look-behind of varying length.
        varying: bool,
    },
    At(Anchor),
    /// The text of a group again: the last of these that is set.
    Back {
        groups: Vec<u32>,
        fold: bool,
    },
    /// The match starts here.
    Keep,
    /// Nothing past the place where the innermost look-behind began was taken.
    Within,
}

impl Node {
    pub fn empty() -> Node {
        Node::Cat(Vec::new())
    }

    pub fn char(c: u32) -> Node {
        Node::Class(Set::one(c))
    }

    /// A sequence, or its only node.
    pub fn cat(mut nodes: Vec<Node>) -> Node {
        if nodes.len() == 1 {
            nodes.remove(0)
        } else {
            Node::Cat(nodes)
        }
    }
}
