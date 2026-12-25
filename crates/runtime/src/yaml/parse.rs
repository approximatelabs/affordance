//! The parser of `yaml`: tokens to a tree of nodes, whose aliases share what they name.

use super::scan::{Kind, Scanner};
use super::{Bad, Mark, bad};
use std::collections::HashMap;
use std::rc::Rc;

/// A node of a document and where it stands. An alias has the place of the alias.
#[derive(Clone)]
pub(super) struct Node {
    pub at: Mark,
    pub data: Rc<Data>,
}

pub(super) struct Data {
    pub tag: Tag,
    pub body: Body,
    size: Size,
}

pub(super) enum Body {
    /// The content, and whether it stands without quotes and is no block.
    Scalar(String, bool),
    Seq(Vec<Node>),
    Map(Vec<(Node, Node)>),
    /// An alias inside the node it names.
    Recursive,
}

/// What the tag of a node says about its value.
pub(super) enum Tag {
    None,
    /// A tag that is read as if it were not there: `!include` and `!!value`.
    Ignored,
    /// `!!str` or `!`: text, whatever it looks like.
    Text,
    Null,
    Bool,
    Int,
    Float,
    Binary,
    Merge,
    /// A date, a time or an angle, for which JSON has no value.
    Odd,
    /// Any other tag, with its handle resolved.
    Other(String),
}

/// What a node takes up, with what its aliases repeat.
#[derive(Clone, Copy, Default)]
struct Size {
    nodes: usize,
    bytes: usize,
    /// How many collections stand in each other.
    depth: usize,
}

/// The limits that guard against a document made to exhaust the reader.
const MAX_NODES: usize = 250_000;
const MAX_BYTES: usize = 64 << 20;
const MAX_DEPTH: usize = 64;
/// How many aliases a document can have for each of its anchors, once it has as many as `FEW`.
const ALIASES_EACH: usize = 10;
const FEW: usize = 100;

/// What the text of a tag that starts with `!!` stands for.
const CORE: &str = "tag:yaml.org,2002:";

struct Parser<'t> {
    scan: Scanner<'t>,
    /// The number of the node that an anchor names now, and the nodes by number, once they are read.
    anchors: HashMap<&'t str, usize>,
    named: Vec<Option<Rc<Data>>>,
    aliases: usize,
    /// The prefixes that `%TAG` directives give to handles.
    handles: HashMap<&'t str, String>,
    /// What the document has used up so far; the depth is that of the open collections.
    used: Size,
}

/// The node that is the only document of `text`, or nothing if there is none.
pub(super) fn document(text: &str) -> Result<Option<Node>, Bad> {
    let mut p = Parser {
        scan: Scanner::new(text),
        anchors: HashMap::new(),
        named: Vec::new(),
        aliases: 0,
        handles: HashMap::new(),
        used: Size::default(),
    };
    p.document_ends()?;
    if matches!(p.scan.peek()?.kind, Kind::StreamEnd) {
        return Ok(None);
    }
    p.directives()?;
    let explicit = matches!(p.scan.peek()?.kind, Kind::DocStart);
    if explicit {
        p.scan.take();
    }
    let next = p.scan.peek()?;
    let root = match next.kind {
        Kind::Version(_) | Kind::TagRule(..) | Kind::OtherRule | Kind::DocStart | Kind::DocEnd | Kind::StreamEnd
            if explicit =>
        {
            let at = next.at;
            p.missing(at)?
        }
        _ => p.node(true, false)?,
    };
    if p.aliases >= FEW && p.aliases > ALIASES_EACH * p.named.len() {
        let limit = format!("a document can have {ALIASES_EACH} aliases for each anchor, once it has {FEW}");
        return Err(bad(limit, root.at));
    }
    let ended = p.document_ends()?;
    let next = p.scan.peek()?;
    match next.kind {
        Kind::StreamEnd => Ok(Some(root)),
        Kind::Version(_) | Kind::TagRule(..) | Kind::OtherRule if !ended => {
            Err(bad("a directive needs a line with ... before it", next.at))
        }
        Kind::DocStart => Err(bad("this starts a second document, and only one is read", next.at)),
        _ if ended => Err(bad("this starts a second document, and only one is read", next.at)),
        _ => Err(bad("did not find the end of the document", next.at)),
    }
}

impl Parser<'_> {
    /// Moves over `...` markers and says whether there was one.
    fn document_ends(&mut self) -> Result<bool, Bad> {
        let mut any = false;
        while matches!(self.scan.peek()?.kind, Kind::DocEnd) {
            self.scan.take();
            any = true;
        }
        Ok(any)
    }

    /// Reads the directives in front of a document, which `---` has to follow.
    fn directives(&mut self) -> Result<(), Bad> {
        let mut version = false;
        let mut any = false;
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            match token.kind {
                Kind::Version(_) | Kind::TagRule(..) | Kind::OtherRule => any = true,
                Kind::DocStart => return Ok(()),
                _ if any => return Err(bad("a line with --- has to follow a directive", at)),
                _ => return Ok(()),
            }
            match self.scan.take() {
                Kind::Version(_) if version => return Err(bad("a document has one %YAML directive", at)),
                Kind::Version(1) => version = true,
                Kind::Version(_) => return Err(bad("only YAML 1 is read", at)),
                Kind::TagRule(handle, prefix) => {
                    if self.handles.insert(handle, prefix).is_some() {
                        return Err(bad("a document has one %TAG directive for a handle", at));
                    }
                }
                _ => {}
            }
        }
    }

    /// Reads a node. `block` lets it be a block collection, and `indentless` a sequence at the column of its key.
    fn node(&mut self, block: bool, indentless: bool) -> Result<Node, Bad> {
        let mut anchor = None;
        let mut tag = None;
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            match token.kind {
                Kind::Alias(name) if anchor.is_none() && tag.is_none() => {
                    self.scan.take();
                    return self.alias(name, at);
                }
                Kind::Anchor(name) if anchor.is_none() => {
                    self.scan.take();
                    self.anchors.insert(name, self.named.len());
                    anchor = Some(self.named.len());
                    self.named.push(None);
                }
                Kind::Tag(..) if tag.is_none() => {
                    let Kind::Tag(handle, suffix) = self.scan.take() else {
                        unreachable!("the token is a tag")
                    };
                    tag = Some((self.resolve(handle, &suffix, at)?, at));
                }
                _ => break,
            }
        }
        let token = self.scan.peek()?;
        let at = token.at;
        let shape = match token.kind {
            Kind::BlockEntry if indentless => Shape::Seq,
            Kind::BlockSeq if block => Shape::Seq,
            Kind::BlockMap if block => Shape::Map,
            Kind::FlowSeq => Shape::Seq,
            Kind::FlowMap => Shape::Map,
            Kind::Scalar(..) => Shape::Scalar,
            _ if anchor.is_some() || tag.is_some() => Shape::Missing,
            _ => return Err(bad("a value is missing here", at)),
        };
        let tag = match tag {
            None => Tag::None,
            Some((name, at)) => {
                let refused = || {
                    bad(
                        format!("the tag `{}` does not fit this value", name.replace(CORE, "!!")),
                        at,
                    )
                };
                meaning(&name, shape).ok_or_else(refused)?
            }
        };
        let node = match shape {
            Shape::Scalar => {
                let Kind::Scalar(text, plain) = self.scan.take() else {
                    unreachable!("the token is a scalar")
                };
                self.scalar(tag, text, plain, at)?
            }
            Shape::Missing => self.scalar(tag, String::new(), true, at)?,
            Shape::Seq | Shape::Map => {
                self.used.depth += 1;
                self.spend(
                    Size {
                        nodes: 1,
                        bytes: 0,
                        depth: 0,
                    },
                    at,
                )?;
                let body = self.collection()?;
                self.used.depth -= 1;
                Node {
                    at,
                    data: Rc::new(Data::new(tag, body)),
                }
            }
        };
        if let Some(id) = anchor {
            self.named[id] = Some(node.data.clone());
        }
        Ok(node)
    }

    /// Reads the collection that the next token starts.
    fn collection(&mut self) -> Result<Body, Bad> {
        // The first entry of a sequence at the column of its key is that token.
        if matches!(self.scan.peek()?.kind, Kind::BlockEntry) {
            return self.indentless_sequence();
        }
        match self.scan.take() {
            Kind::BlockSeq => self.block_sequence(),
            Kind::BlockMap => self.block_mapping(),
            Kind::FlowSeq => self.flow_sequence(),
            _ => self.flow_mapping(),
        }
    }

    fn scalar(&mut self, tag: Tag, text: String, plain: bool, at: Mark) -> Result<Node, Bad> {
        let data = Data::new(tag, Body::Scalar(text, plain));
        self.spend(data.size, at)?;
        Ok(Node {
            at,
            data: Rc::new(data),
        })
    }

    /// The null that stands for a key, a value or an entry that is not written.
    fn missing(&mut self, at: Mark) -> Result<Node, Bad> {
        self.scalar(Tag::None, String::new(), true, at)
    }

    /// `missing` if one of `ends` is next, and otherwise the node that comes.
    fn node_or(&mut self, ends: fn(&Kind) -> bool, block: bool, indentless: bool) -> Result<Node, Bad> {
        let token = self.scan.peek()?;
        let at = token.at;
        match ends(&token.kind) {
            true => self.missing(at),
            false => self.node(block, indentless),
        }
    }

    fn alias(&mut self, name: &str, at: Mark) -> Result<Node, Bad> {
        let Some(&id) = self.anchors.get(name) else {
            return Err(bad(
                "nothing before this alias has its anchor; quote it if it is text",
                at,
            ));
        };
        let data = match &self.named[id] {
            Some(data) => data.clone(),
            None => Rc::new(Data::new(Tag::None, Body::Recursive)),
        };
        self.spend(data.size, at)?;
        self.aliases += 1;
        Ok(Node { at, data })
    }

    /// Adds what a node takes up to what the document has used, and checks the limits.
    fn spend(&mut self, size: Size, at: Mark) -> Result<(), Bad> {
        self.used.nodes = self.used.nodes.saturating_add(size.nodes);
        self.used.bytes = self.used.bytes.saturating_add(size.bytes);
        let limit = if self.used.nodes > MAX_NODES {
            format!("{MAX_NODES} values, with those that aliases repeat")
        } else if self.used.bytes > MAX_BYTES {
            format!("{} MiB of text, with what aliases repeat", MAX_BYTES >> 20)
        } else if self.used.depth + size.depth > MAX_DEPTH {
            format!("{MAX_DEPTH} collections in each other")
        } else {
            return Ok(());
        };
        Err(bad(format!("a document can have {limit}"), at))
    }

    /// The whole text of a tag, given its handle and its suffix.
    fn resolve(&self, handle: &str, suffix: &str, at: Mark) -> Result<String, Bad> {
        let prefix = match self.handles.get(handle) {
            Some(prefix) => prefix,
            None if handle == "!!" => CORE,
            None if handle.len() > 1 => {
                return Err(bad(
                    "no %TAG directive gives the handle of this tag; quote it if it is text",
                    at,
                ));
            }
            None => handle,
        };
        Ok(format!("{prefix}{suffix}"))
    }

    // Collections in block style.

    fn block_mapping(&mut self) -> Result<Body, Bad> {
        let ends = |k: &Kind| matches!(k, Kind::Key | Kind::Value | Kind::BlockEnd);
        let mut entries = Vec::new();
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            let key = match token.kind {
                Kind::BlockEnd => {
                    self.scan.take();
                    return Ok(Body::Map(entries));
                }
                Kind::Key => {
                    self.scan.take();
                    self.node_or(ends, true, true)?
                }
                Kind::Value => self.missing(at)?,
                _ => return Err(bad("did not find the next key or the end of the mapping", at)),
            };
            let value = self.value(ends, true)?;
            entries.push((key, value));
        }
    }

    /// The value of a key, if there is one.
    fn value(&mut self, ends: fn(&Kind) -> bool, block: bool) -> Result<Node, Bad> {
        let token = self.scan.peek()?;
        let at = token.at;
        if !matches!(token.kind, Kind::Value) {
            return self.missing(at);
        }
        self.scan.take();
        self.node_or(ends, block, block)
    }

    fn block_sequence(&mut self) -> Result<Body, Bad> {
        let mut items = Vec::new();
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            match self.scan.take() {
                Kind::BlockEnd => return Ok(Body::Seq(items)),
                Kind::BlockEntry => {
                    let ends = |k: &Kind| matches!(k, Kind::BlockEntry | Kind::BlockEnd);
                    items.push(self.node_or(ends, true, false)?);
                }
                _ => return Err(bad("did not find the next '-' or the end of the sequence", at)),
            }
        }
    }

    /// A sequence whose entries stand at the column of the key they belong to.
    fn indentless_sequence(&mut self) -> Result<Body, Bad> {
        let mut items = Vec::new();
        while matches!(self.scan.peek()?.kind, Kind::BlockEntry) {
            self.scan.take();
            let ends = |k: &Kind| matches!(k, Kind::BlockEntry | Kind::Key | Kind::Value | Kind::BlockEnd);
            items.push(self.node_or(ends, true, false)?);
        }
        Ok(Body::Seq(items))
    }

    // Collections in brackets.

    fn flow_sequence(&mut self) -> Result<Body, Bad> {
        let mut items = Vec::new();
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            match token.kind {
                Kind::FlowSeqEnd => {
                    self.scan.take();
                    return Ok(Body::Seq(items));
                }
                Kind::Key => {
                    // A mapping of one pair without braces.
                    self.scan.take();
                    self.used.depth += 1;
                    self.spend(
                        Size {
                            nodes: 1,
                            bytes: 0,
                            depth: 0,
                        },
                        at,
                    )?;
                    let ends = |k: &Kind| matches!(k, Kind::Value | Kind::FlowEntry | Kind::FlowSeqEnd);
                    let key = self.node_or(ends, false, false)?;
                    let value = self.value(ends, false)?;
                    self.used.depth -= 1;
                    items.push(Node {
                        at,
                        data: Rc::new(Data::new(Tag::None, Body::Map(vec![(key, value)]))),
                    });
                }
                _ => items.push(self.node(false, false)?),
            }
            self.entry_end(|k| matches!(k, Kind::FlowSeqEnd), ']')?;
        }
    }

    fn flow_mapping(&mut self) -> Result<Body, Bad> {
        let ends = |k: &Kind| matches!(k, Kind::Value | Kind::FlowEntry | Kind::FlowMapEnd);
        let mut entries = Vec::new();
        loop {
            let token = self.scan.peek()?;
            let at = token.at;
            let entry = match token.kind {
                Kind::FlowMapEnd => {
                    self.scan.take();
                    return Ok(Body::Map(entries));
                }
                Kind::Key => {
                    self.scan.take();
                    (self.node_or(ends, false, false)?, self.value(ends, false)?)
                }
                Kind::Value => (self.missing(at)?, self.value(ends, false)?),
                // A key without a colon.
                _ => (self.node(false, false)?, self.missing(at)?),
            };
            entries.push(entry);
            self.entry_end(|k| matches!(k, Kind::FlowMapEnd), '}')?;
        }
    }

    /// Moves over the comma after an entry, unless the collection ends there.
    fn entry_end(&mut self, end: fn(&Kind) -> bool, bracket: char) -> Result<(), Bad> {
        let token = self.scan.peek()?;
        if matches!(token.kind, Kind::FlowEntry) {
            self.scan.take();
        } else if !end(&token.kind) {
            return Err(bad(format!("did not find the next ',' or '{bracket}'"), token.at));
        }
        Ok(())
    }
}

impl Data {
    fn new(tag: Tag, body: Body) -> Data {
        let mut size = Size {
            nodes: 1,
            ..Size::default()
        };
        let mut add = |node: &Node| {
            let part = node.data.size;
            size.nodes = size.nodes.saturating_add(part.nodes);
            size.bytes = size.bytes.saturating_add(part.bytes);
            size.depth = size.depth.max(part.depth);
        };
        match &body {
            Body::Scalar(text, _) => size.bytes = text.len(),
            Body::Seq(items) => items.iter().for_each(add),
            Body::Map(entries) => entries.iter().for_each(|(key, value)| {
                add(key);
                add(value);
            }),
            Body::Recursive => {}
        }
        if matches!(body, Body::Seq(_) | Body::Map(_)) {
            size.depth += 1;
        }
        Data { tag, body, size }
    }
}

/// What a node is, as its first token shows.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Scalar,
    /// Nothing after an anchor or a tag.
    Missing,
    Seq,
    Map,
}

/// What the tag `full` means on a node of this shape, or nothing if it cannot stand there. `full` has its handle
/// resolved.
fn meaning(full: &str, shape: Shape) -> Option<Tag> {
    let on_scalar = |tag| matches!(shape, Shape::Scalar | Shape::Missing).then_some(tag);
    for include in ["!include", "tag:yaml.org,2002:include", "tag:yaml.org,2002:!include"] {
        if let Some(rest) = full.strip_prefix(include)
            && (rest.is_empty() || rest.starts_with('#'))
        {
            return on_scalar(Tag::Ignored);
        }
    }
    let other = Some(Tag::Other(full.into()));
    let name = match (full.strip_prefix(CORE), full.strip_prefix('!')) {
        (Some("merge"), _) => return on_scalar(Tag::Merge),
        (Some("value"), _) => return on_scalar(Tag::Ignored),
        (Some(name), _) => name.strip_prefix('!').unwrap_or(name),
        (_, Some("" | "!")) => return Some(Tag::Text),
        // `!<!!time>`
        (_, Some("!time" | "!degrees" | "!radians")) => return other,
        (_, Some(name)) => name.strip_prefix('!').unwrap_or(name),
        _ => return other,
    };
    match name {
        "str" => on_scalar(Tag::Text),
        "null" => on_scalar(Tag::Null),
        "bool" => on_scalar(Tag::Bool),
        "int" => on_scalar(Tag::Int),
        "float" => on_scalar(Tag::Float),
        "binary" => on_scalar(Tag::Binary),
        "timestamp" | "time" | "degrees" | "radians" => on_scalar(Tag::Odd),
        "seq" => (shape == Shape::Seq).then_some(Tag::None),
        "map" => (shape == Shape::Map).then_some(Tag::None),
        _ => other,
    }
}
