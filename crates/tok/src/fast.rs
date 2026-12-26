//! The quick ways through the two kinds of pipeline that nearly every tokenizer has, for ids only. They work
//! on the text as it is: a byte or a character stands for the symbol that the pipeline would write for it,
//! and the pieces met before are in a cache.

use super::bpe::{Bits, Symbol};
use super::cache::{Cache, Key, SHORT_BYTES, SHORT_IDS};
use super::config::{Normalizer, Pattern, Scheme};
use super::flow::Stage;
use super::model::{self, Bpe, Kind, Less, Model, byte_char, char_len};
use super::split::{BLOCK, Cut, DROPPED, Find, last_end};
use super::unicode;
use super::vocab::{NONE, mix};
use super::{EncodeError, Tokenizer};
use crate::onig::Scratch;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The way a tokenizer goes, and what it needs on it.
#[derive(Clone, Debug)]
pub struct Plan {
    way: Way,
    /// How many stages cut the text. They come before all others.
    cuts: usize,
    /// Names the tokenizer's pieces in a cache that serves several.
    owner: u64,
}

#[derive(Clone, Debug)]
enum Way {
    /// None of the quick ones: [`super::flow`].
    Steps,
    Bytes(Bytes),
    Marks(Box<Marks>),
}

/// Stages that cut and then `ByteLevel`: a symbol for each byte.
#[derive(Clone, Debug)]
struct Bytes {
    entries: Box<[u32; 256]>,
    /// A piece that does not start with a space gets one.
    space: bool,
    /// The normalizer composes characters, compatible ones too when this is true. Text that has nothing to
    /// compose is used as it is.
    composes: Option<bool>,
}

/// The style of SentencePiece: spaces are written as a mark, and there is a symbol for each character.
#[derive(Clone, Debug)]
struct Marks {
    mark: String,
    lead: Lead,
    /// Whether the normalizer writes the marks, before added tokens are looked for and stages cut.
    early: bool,
    /// The entry of each ASCII character, where a space has the mark's.
    ascii: [u32; 128],
    /// How many bytes the longest token has.
    longest: usize,
    /// A character without a token becomes the tokens of its bytes, and those join nothing.
    whole: bool,
    /// Text may be cut before a mark that no token joins to the character before it. The characters that
    /// some token has right before a mark: a bit for each ASCII one, and for the hash of each other one.
    joined: Option<(Bits, Bits)>,
}

/// When a mark is put before a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lead {
    Never,
    /// Before any piece.
    Always,
    /// Before a piece that does not start with one.
    Missing,
    /// The same, for the piece that starts the text.
    MissingAtStart,
}

/// Memory for one text at a time, and the cache.
#[derive(Debug, Default)]
struct Work {
    cache: Cache,
    model: model::Work,
    scratch: Scratch,
    /// Ends of the pieces of the stage at work and of the one before it, and of one block of pieces of the last
    /// stage that cuts and of those between marks.
    ends: Vec<u32>,
    outer: Vec<u32>,
    block: Vec<u32>,
    between: Vec<u32>,
    /// Normalized text, the first piece with its mark, and a piece as the model reads it.
    formed: String,
    head: Vec<u8>,
    piece: Vec<u8>,
}

/// Buffers that have grown larger than this are not kept from one text to the next.
const KEPT: usize = 1 << 20;

thread_local! {
    static WORK: RefCell<Work> = RefCell::default();
}

/// One text on its way.
struct Run<'a> {
    t: &'a Tokenizer,
    bpe: &'a Bpe,
    w: &'a mut Work,
    safe: bool,
    /// Whether the model may not use all of its tokens and merges.
    restricted: bool,
    ids: Vec<u32>,
    /// With `counting`, `ids` holds a block of them at a time, and `count` how many came before.
    counting: bool,
    count: usize,
}

/// The ids of a text, or how many there are when `counting`. Nothing when the tokenizer has no quick way.
pub fn run(
    t: &Tokenizer,
    text: &str,
    first: bool,
    safe: bool,
    counting: bool,
) -> Result<Option<(Vec<u32>, usize)>, EncodeError> {
    let Kind::Bpe(bpe) = &t.model.kind else { return Ok(None) };
    match t.plan.way {
        Way::Steps => return Ok(None),
        // Characters next to one that is left out may join.
        Way::Marks(_) if safe && bpe.less.chars => return Ok(None),
        _ => (),
    }
    WORK.with_borrow_mut(|w| {
        w.cache.serve(t.plan.owner);
        w.block.resize(BLOCK, 0);
        w.between.resize(BLOCK, 0);
        let restricted = safe && bpe.less.any;
        let mut run = Run {
            t,
            bpe,
            w,
            safe,
            restricted,
            ids: Vec::new(),
            counting,
            count: 0,
        };
        t.added.search.raw.split(text, safe, |part| {
            if part.id == NONE {
                return run.segment(&text[part.start..part.end], first && part.start == 0);
            }
            run.add(part.id);
            Ok(())
        })?;
        let Run { ids, count, w, .. } = run;
        if w.formed.capacity() > KEPT {
            w.formed = String::new();
        }
        for buffer in [&mut w.ends, &mut w.outer] {
            if buffer.capacity() > KEPT {
                *buffer = Vec::new();
            }
        }
        Ok(Some((ids, count)))
    })
}

impl Run<'_> {
    #[inline]
    fn add(&mut self, id: u32) {
        if self.counting {
            self.count += 1;
        } else {
            self.ids.push(id);
        }
    }

    /// Encode text between two added tokens. `start`: it starts the whole text.
    fn segment(&mut self, text: &str, start: bool) -> Result<(), EncodeError> {
        let t = self.t;
        let mut formed = std::mem::take(&mut self.w.formed);
        formed.clear();
        match &t.plan.way {
            Way::Marks(m) if m.early && (t.plan.cuts > 0 || !t.added.search.normalized.is_empty()) => {
                if m.lead == Lead::Always {
                    formed.push_str(&m.mark);
                }
                write_marks(&m.mark, text, &mut formed);
                self.normalized(&formed, false, false)?;
            }
            Way::Bytes(Bytes {
                composes: Some(compatible),
                ..
            }) if !unicode::is_composed(text, *compatible) => {
                formed.extend(unicode::compose(text, *compatible).iter().map(|change| change.0));
                self.normalized(&formed, false, false)?;
            }
            _ => self.normalized(text, start, true)?,
        }
        self.w.formed = formed;
        Ok(())
    }

    /// Encode normalized text, in which the other added tokens are looked for. `lead`: a piece may still get a
    /// mark before it.
    fn normalized(&mut self, text: &str, start: bool, lead: bool) -> Result<(), EncodeError> {
        let t = self.t;
        t.added.search.normalized.split(text, self.safe, |part| {
            let piece = &text[part.start..part.end];
            match &t.plan.way {
                _ if part.id != NONE => {
                    self.add(part.id);
                    Ok(())
                }
                Way::Marks(m) if lead => self.marks(m, piece, start && part.start == 0, true),
                _ => self.pieces(piece),
            }
        })
    }

    /// Cut text and encode the pieces.
    fn pieces(&mut self, text: &str) -> Result<(), EncodeError> {
        let t = self.t;
        let mut cuts = t.stages[..t.plan.cuts].iter().filter_map(|stage| match stage {
            Stage::Cut(cut) => Some(cut),
            _ => None,
        });
        let last = cuts.next_back();
        let (mut outer, mut ends) = (std::mem::take(&mut self.w.outer), std::mem::take(&mut self.w.ends));
        outer.clear();
        outer.push(last_end(text.len())?);
        for cut in cuts {
            ends.clear();
            each(text, 0, &outer, |at, end, piece| {
                if let Some(piece) = piece {
                    return cut.run(&mut self.w.scratch, piece, at, &mut ends);
                }
                ends.push(end);
                Ok(())
            })?;
            std::mem::swap(&mut outer, &mut ends);
        }
        match last {
            None => self.encode(text, 0, &outer)?,
            Some(last) => each(text, 0, &outer, |_, _, piece| match piece {
                Some(piece) => self.cut(last, piece),
                None => Ok(()),
            })?,
        }
        (self.w.outer, self.w.ends) = (outer, ends);
        Ok(())
    }

    /// Cut text with the last stage that cuts, and encode the pieces.
    fn cut(&mut self, cut: &Cut, text: &str) -> Result<(), EncodeError> {
        let mut scratch = std::mem::take(&mut self.w.scratch);
        let mut block = std::mem::take(&mut self.w.block);
        let mut at = 0;
        cut.blocks(&mut scratch, text, &mut block, |ends| {
            self.encode(text, at, ends)?;
            at = ends.last().map_or(at, |end| (end & !DROPPED) as usize);
            Ok(())
        })?;
        (self.w.scratch, self.w.block) = (scratch, block);
        Ok(())
    }

    /// Encode the pieces that end at `ends`, the first of which starts at `at`.
    fn encode(&mut self, text: &str, at: usize, ends: &[u32]) -> Result<(), EncodeError> {
        match &self.t.plan.way {
            Way::Marks(m) => each(text, at, ends, |_, _, piece| match piece {
                Some(piece) => self.marks(m, piece, false, false),
                None => Ok(()),
            }),
            _ => {
                self.look_up(text.as_bytes(), at, ends);
                Ok(())
            }
        }
    }

    /// Encode a piece in the style of SentencePiece. `start`: it starts the whole text. `lead`: it may need a
    /// mark before it.
    fn marks(&mut self, m: &Marks, text: &str, start: bool, lead: bool) -> Result<(), EncodeError> {
        last_end(text.len())?;
        let has = text.starts_with(' ') || text.starts_with(&m.mark);
        let adds = match m.lead {
            _ if !lead => false,
            Lead::Never => false,
            Lead::Always => true,
            Lead::Missing => !has,
            Lead::MissingAtStart => start && !has,
        };
        if self.bpe.ignore_merges && text.len() <= m.longest {
            // The whole piece may be a token.
            let mut whole = String::with_capacity(m.longest);
            whole.push_str(if adds { &m.mark } else { "" });
            write_marks(&m.mark, text, &mut whole);
            let entry = self.t.model.vocab.entry(whole.as_bytes());
            if entry != NONE && !(self.restricted && self.bpe.less.entries.has(entry)) {
                self.add(self.t.model.vocab.id_of(entry));
                return Ok(());
            }
        }
        let bytes = text.as_bytes();
        let mut at = 0;
        let mut block = std::mem::take(&mut self.w.between);
        if adds {
            // The first piece has a space before it, which stands for the mark.
            m.cut(&self.t.model, bytes, 0, &mut block[..1]);
            at = block[0] as usize;
            let mut head = std::mem::take(&mut self.w.head);
            head.clear();
            head.push(b' ');
            head.extend_from_slice(&bytes[..at]);
            self.look_up(&head, 0, &[head.len() as u32]);
            self.w.head = head;
        }
        while at < bytes.len() {
            let count = m.cut(&self.t.model, bytes, at, &mut block);
            self.look_up(bytes, at, &block[..count]);
            at = block[count - 1] as usize;
        }
        self.w.between = block;
        Ok(())
    }

    /// Append the ids of the pieces that end at `ends`, the first of which starts at `at`.
    fn look_up(&mut self, text: &[u8], mut at: usize, ends: &[u32]) {
        let start = self.ids.len();
        // Ids are written into room that is made for them.
        self.ids.resize(start + SHORT_IDS * ends.len(), 0);
        let (mut i, mut n) = (0, start);
        loop {
            (i, at, n) = hits(&self.w.cache, text, self.restricted, ends, (i, at, n), &mut self.ids);
            let Some(end) = ends.get(i) else { break };
            let next = (end & !DROPPED) as usize;
            if end & DROPPED == 0 {
                n = self.other(text, at, next, n);
                let room = n + SHORT_IDS * (ends.len() - i);
                if self.ids.len() < room {
                    self.ids.resize(room, 0);
                }
            }
            at = next;
            i += 1;
        }
        if self.counting {
            self.count += n - start;
            n = start;
        }
        self.ids.truncate(n);
    }

    /// Write the ids of a piece that is not in a slot of the cache from place `n` on. Returns where they end.
    fn other(&mut self, text: &[u8], at: usize, end: usize, n: usize) -> usize {
        let piece = &text[at..end];
        if let Some(found) = self.w.cache.find_long(piece, self.restricted) {
            let to = n + found.len();
            if self.ids.len() < to {
                self.ids.resize(to, 0);
            }
            self.ids[n..to].copy_from_slice(found);
            return to;
        }
        self.miss(piece);
        let symbols = &self.w.model.bpe.symbols;
        let to = n + symbols.len();
        if self.ids.len() < to {
            self.ids.resize(to, 0);
        }
        for (id, symbol) in self.ids[n..to].iter_mut().zip(symbols) {
            *id = self.t.model.vocab.id_of(symbol.entry);
        }
        let ids = &self.ids[n..to];
        if piece.len() <= SHORT_BYTES && ids.len() <= SHORT_IDS {
            self.w
                .cache
                .put(Key::of(&text[at..], piece.len(), self.restricted), ids);
        } else {
            self.w.cache.put_long(piece, self.restricted, ids);
        }
        to
    }

    /// Cut a piece with the model and leave the tokens in `w.model.bpe.symbols`.
    fn miss(&mut self, piece: &[u8]) {
        let (model, bpe) = (&self.t.model, self.bpe);
        let Work {
            model: work,
            piece: written,
            ..
        } = &mut *self.w;
        let none = Less::default();
        let less = if self.restricted { &bpe.less } else { &none };
        written.clear();
        let known = match &self.t.plan.way {
            Way::Steps => false,
            Way::Bytes(b) => {
                if bpe.ignore_merges {
                    b.write(piece, written);
                    let entry = model.vocab.entry(written);
                    if entry != NONE && !less.entries.has(entry) {
                        work.bpe.symbols.clear();
                        work.bpe.symbols.push(Symbol { entry, len: 0 });
                        return;
                    }
                }
                !self.restricted && b.symbols(piece, &mut work.bpe.symbols)
            }
            Way::Marks(m) => !self.restricted && m.symbols(model, piece, &mut work.bpe.symbols),
        };
        if !known {
            // As the model reads it, with whatever that does about characters it does not know.
            if written.is_empty() {
                match &self.t.plan.way {
                    Way::Steps => (),
                    Way::Bytes(b) => b.write(piece, written),
                    Way::Marks(m) => {
                        for &b in piece {
                            written.extend_from_slice(if b == b' ' {
                                m.mark.as_bytes()
                            } else {
                                std::slice::from_ref(&b)
                            });
                        }
                    }
                }
            }
            model.symbols(bpe, less, work, written);
        }
        bpe.merges.apply(&less.merges, &mut work.bpe);
    }
}

/// Copy the ids of pieces from the cache, up to the first piece that is not there. `from` and the answer: the
/// number of a piece, where it starts, and where its ids go.
#[inline]
fn hits(
    cache: &Cache,
    text: &[u8],
    restricted: bool,
    ends: &[u32],
    from: (usize, usize, usize),
    ids: &mut [u32],
) -> (usize, usize, usize) {
    let (mut i, mut at, mut n) = from;
    while let Some(&end) = ends.get(i) {
        let len = (end as usize).wrapping_sub(at);
        // It is far off for a piece that is dropped, too.
        if len > SHORT_BYTES {
            break;
        }
        let Some((four, count)) = cache.find(Key::of(&text[at..], len, restricted)) else {
            break;
        };
        let Some(to) = ids[n..].first_chunk_mut() else { break };
        *to = *four;
        n += count;
        at = end as usize;
        i += 1;
    }
    (i, at, n)
}

/// Call `f` for the pieces of `text` that end at `ends`, the first of which starts at `at`: with the start, the
/// end as it is written, and the piece unless it is dropped.
fn each(
    text: &str,
    mut at: usize,
    ends: &[u32],
    mut f: impl FnMut(usize, u32, Option<&str>) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    for &end in ends {
        let next = (end & !DROPPED) as usize;
        f(at, end, (end & DROPPED == 0).then(|| &text[at..next]))?;
        at = next;
    }
    Ok(())
}

/// `text` with each space as the mark.
fn write_marks(mark: &str, text: &str, out: &mut String) {
    let mut parts = text.split(' ');
    out.extend(parts.next());
    for part in parts {
        out.push_str(mark);
        out.push_str(part);
    }
}

impl Bytes {
    fn new(model: &Model, space: bool, composes: Option<bool>) -> Bytes {
        let entry = |b: usize| {
            model
                .vocab
                .entry(byte_char(b as u8).encode_utf8(&mut [0; 4]).as_bytes())
        };
        Bytes {
            entries: Box::new(std::array::from_fn(entry)),
            space,
            composes,
        }
    }

    fn needs_space(&self, piece: &[u8]) -> bool {
        self.space && piece.first() != Some(&b' ')
    }

    /// A piece as `ByteLevel` writes it.
    fn write(&self, piece: &[u8], out: &mut Vec<u8>) {
        let space = self.needs_space(piece).then_some(&b' ');
        for &b in space.into_iter().chain(piece) {
            out.extend_from_slice(byte_char(b).encode_utf8(&mut [0; 4]).as_bytes());
        }
    }

    /// The symbols of a piece. Returns whether every byte has one.
    fn symbols(&self, piece: &[u8], out: &mut Vec<Symbol>) -> bool {
        let space = self.needs_space(piece).then_some(&b' ');
        out.clear();
        out.extend(space.into_iter().chain(piece).map(|&b| Symbol {
            entry: self.entries[usize::from(b)],
            len: 1,
        }));
        out.iter().all(|s| s.entry != NONE)
    }
}

/// The bit of a character that is not ASCII in `Marks::joined`.
#[inline(always)]
fn wide_bit(c: &[u8]) -> u32 {
    let code = c.iter().fold(0, |code, &b| code << 8 | u64::from(b));
    mix(code, 0x9E37_79B9_7F4A_7C15) as u32 & 0xFFFF
}

impl Marks {
    /// The entry of each ASCII character, whether text may be cut, and where: what the model's vocabulary
    /// says about a mark.
    fn new(model: &Model, bpe: &Bpe, mark: String, lead: Lead, early: bool) -> Marks {
        let vocab = &model.vocab;
        let own = vocab.entry(mark.as_bytes());
        let ascii: [u32; 128] = std::array::from_fn(|c| {
            if c == usize::from(b' ') {
                own
            } else {
                vocab.entry(&[c as u8])
            }
        });
        let whole = model.bytes_stand_alone(bpe);
        let (mut near, mut wide) = (Bits::new(128), Bits::new(0x1_0000));
        // A character that the model leaves out lets its neighbours meet, so it joins like one in a token.
        (0..128)
            .filter(|&c| ascii[c as usize] == NONE && !whole)
            .for_each(|c| near.add(c));
        let mut longest = 0;
        for name in (0..vocab.len() as u32).map(|e| vocab.name(e)) {
            longest = longest.max(name.len());
            for (at, _) in name.match_indices(&mark).filter(|x| x.0 > 0) {
                match last_char(&name.as_bytes()[..at]) {
                    &[c] => near.add(c.into()),
                    c => wide.add(wide_bit(c)),
                }
            }
        }
        Marks {
            mark,
            lead,
            early,
            ascii,
            longest,
            whole,
            joined: (own != NONE).then_some((near, wide)),
        }
    }

    /// Whether a merge may join a mark at `at` to what is before it.
    #[inline]
    fn joins(&self, model: &Model, (near, wide): &(Bits, Bits), text: &[u8], at: usize) -> bool {
        match last_char(&text[..at]) {
            [b' '] => true,
            &[c] => near.has(c.into()),
            c => wide.has(wide_bit(c)) || !self.whole && model.vocab.entry(c) == NONE,
        }
    }

    /// Cut the text from `from` on before spaces and marks that no token joins to what is before them. Writes
    /// the ends of the pieces, as many as there is room for, and returns their number.
    fn cut(&self, model: &Model, text: &[u8], from: usize, ends: &mut [u32]) -> usize {
        let mut n = 0;
        if let Some(joined) = &self.joined {
            let mark = self.mark.as_bytes();
            for at in memchr::memchr2_iter(b' ', mark[0], &text[from + 1..]) {
                let at = from + 1 + at;
                if (text[at] == b' ' || text[at..].starts_with(mark)) && !self.joins(model, joined, text, at) {
                    ends[n] = at as u32;
                    n += 1;
                    if n == ends.len() {
                        return n;
                    }
                }
            }
        }
        ends[n] = text.len() as u32;
        n + 1
    }

    /// The symbols of a piece. Returns whether every character has one, or its bytes have.
    fn symbols(&self, model: &Model, piece: &[u8], out: &mut Vec<Symbol>) -> bool {
        out.clear();
        let mut at = 0;
        while at < piece.len() {
            let b = piece[at];
            let len = char_len(b);
            let c = &piece[at..at + len];
            let entry = if b < 0x80 {
                self.ascii[usize::from(b)]
            } else {
                model.vocab.entry(c)
            };
            if entry != NONE {
                out.push(Symbol { entry, len: len as u32 });
            } else if self.whole {
                let c = if b == b' ' { self.mark.as_bytes() } else { c };
                out.extend(c.iter().map(|&b| Symbol {
                    entry: model.byte_token(b),
                    len: 1,
                }));
            } else {
                return false;
            }
            at += len;
        }
        true
    }
}

/// The bytes of the last character of a text that is not empty.
#[inline(always)]
fn last_char(text: &[u8]) -> &[u8] {
    let mut at = text.len() - 1;
    while text[at] & 0xC0 == 0x80 && at > 0 {
        at -= 1;
    }
    &text[at..]
}

impl Plan {
    pub fn new(model: &Model, normalizer: Option<&Normalizer>, stages: &[Stage]) -> Plan {
        let mut steps = Vec::new();
        normalizer.iter().for_each(|n| n.steps(&mut steps));
        let way = match &model.kind {
            Kind::Bpe(bpe) if bpe.prefix.is_empty() && bpe.suffix.is_empty() && !model.can_fail() => {
                bytes(model, &steps, stages).or_else(|| marks(model, bpe, &steps, stages))
            }
            _ => None,
        };
        let (way, cuts) = way.unwrap_or((Way::Steps, 0));
        Plan {
            way,
            cuts,
            owner: next_owner(),
        }
    }

    /// What a cache has for this tokenizer no longer holds.
    pub fn renew(&mut self) {
        self.owner = next_owner();
    }

    /// Whether texts go one of the quick ways.
    pub fn is_quick(&self) -> bool {
        !matches!(self.way, Way::Steps)
    }
}

fn next_owner() -> u64 {
    static OWNERS: AtomicU64 = AtomicU64::new(1);
    OWNERS.fetch_add(1, Relaxed)
}

fn all_cut(stages: &[Stage]) -> bool {
    stages.iter().all(|stage| matches!(stage, Stage::Cut(_)))
}

fn bytes(model: &Model, steps: &[&Normalizer], stages: &[Stage]) -> Option<(Way, usize)> {
    let composes = match steps {
        [] => None,
        [Normalizer::Nfc] => Some(false),
        [Normalizer::Nfkc] => Some(true),
        _ => return None,
    };
    let (cuts, space) = match stages {
        [cuts @ .., Stage::Space, Stage::Bytes] => (cuts, true),
        [cuts @ .., Stage::Bytes] => (cuts, false),
        _ => return None,
    };
    all_cut(cuts).then(|| (Way::Bytes(Bytes::new(model, space, composes)), cuts.len()))
}

fn marks(model: &Model, bpe: &Bpe, steps: &[&Normalizer], stages: &[Stage]) -> Option<(Way, usize)> {
    let is_space = |find: &Find| match &find.pattern {
        Pattern::String(text) | Pattern::Regex(text) => text == " ",
    };
    let (mark, lead, cuts) = match (steps, stages) {
        ([], [Stage::Marks { mark, scheme }]) => {
            let lead = match scheme {
                Scheme::Always => Lead::Missing,
                Scheme::First => Lead::MissingAtStart,
                Scheme::Never => Lead::Never,
            };
            (mark, lead, 0)
        }
        ([before @ .., Normalizer::Replace { pattern, content }], cuts) if is_space(pattern) && all_cut(cuts) => {
            let lead = match before {
                [] => Lead::Never,
                [Normalizer::Prepend { prepend }] if prepend == content => Lead::Always,
                _ => return None,
            };
            // The normalizer leaves no space to cut at.
            let idle = matches!(cuts, [Stage::Cut(Cut::Pattern { find, invert: false, .. })] if is_space(find));
            (content, lead, if idle { 0 } else { cuts.len() })
        }
        _ => return None,
    };
    let single = mark.chars().count() == 1 && mark != " ";
    single.then(|| {
        (
            Way::Marks(Box::new(Marks::new(model, bpe, mark.clone(), lead, !steps.is_empty()))),
            cuts,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    /// A `tokenizer.json` in parts.
    struct File {
        normalizer: &'static str,
        pre_tokenizer: String,
        added: &'static str,
        vocab: Vec<(String, usize)>,
        merges: Vec<(&'static str, &'static str)>,
        /// Other entries of the model.
        model: &'static str,
    }

    impl File {
        /// The vocabulary is these characters and the pairs of what comes before, with ids from `from` on.
        fn new(from: usize, chars: impl Iterator<Item = char>, merges: Vec<(&'static str, &'static str)>) -> File {
            let made = merges.iter().map(|(a, b)| format!("{a}{b}"));
            File {
                normalizer: "null",
                pre_tokenizer: "null".into(),
                added: "",
                vocab: chars.map(String::from).chain(made).zip(from..).collect(),
                merges,
                model: "",
            }
        }

        fn json(&self) -> String {
            let quoted = |text: &str| format!("\"{}\"", text.replace('\\', r"\\").replace('"', r#"\""#));
            let (mut vocab, mut merges) = (String::new(), String::new());
            for (i, (token, id)) in self.vocab.iter().enumerate() {
                write!(vocab, "{}{}: {id}", if i > 0 { ", " } else { "" }, quoted(token)).unwrap();
            }
            for (i, (a, b)) in self.merges.iter().enumerate() {
                write!(
                    merges,
                    "{}[{}, {}]",
                    if i > 0 { ", " } else { "" },
                    quoted(a),
                    quoted(b)
                )
                .unwrap();
            }
            format!(
                r#"{{"normalizer": {}, "pre_tokenizer": {}, "added_tokens": [{{"id": 0, "content": "{}", "special": true,
                "single_word": false, "lstrip": false, "rstrip": false, "normalized": false}}],
                "model": {{"type": "BPE", {}"vocab": {{{vocab}}}, "merges": [{merges}]}}}}"#,
                self.normalizer, self.pre_tokenizer, self.added, self.model
            )
        }

        fn load(&self) -> Tokenizer {
            Tokenizer::from_json(&self.json()).unwrap()
        }

        fn quick(&self) -> Tokenizer {
            let tok = self.load();
            assert!(tok.is_quick());
            tok
        }
    }

    const PAIRS: [(&str, &str); 9] = [
        ("t", "h"),
        ("th", "e"),
        ("i", "n"),
        ("in", "g"),
        ("e", "r"),
        ("0", "0"),
        ("l", "l"),
        ("a", "n"),
        ("an", "d"),
    ];

    const SPLIT: &str = r#"{"type": "Split", "behavior": "Isolated", "invert": false, "pattern": {"Regex":
        "'s|'t|'re|'ve|'m|'ll|'d| ?\\p{L}+| ?\\p{N}+| ?[^\\s\\p{L}\\p{N}]+|\\s+(?!\\S)|\\s+"}}"#;
    const BYTES: &str = r#"{"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": true, "use_regex": false}"#;

    fn sequence(steps: [&str; 2]) -> String {
        format!(r#"{{"type": "Sequence", "pretokenizers": [{}]}}"#, steps.join(", "))
    }

    /// In the style of GPT-2.
    fn bytes_file(from: usize) -> File {
        File {
            normalizer: r#"{"type": "NFC"}"#,
            pre_tokenizer: sequence([SPLIT, BYTES]),
            added: "<|end|>",
            ..File::new(from, (0..=255).map(byte_char), PAIRS.to_vec())
        }
    }

    /// In the style of SentencePiece, where bytes stand in for unknown characters.
    fn marks_file(from: usize) -> File {
        let merges = [&PAIRS[..], &[("▁", "the"), ("▁", "▁")]].concat();
        let mut file = File {
            normalizer: r#"{"type": "Sequence", "normalizers": [{"type": "Prepend", "prepend": "▁"},
                {"type": "Replace", "pattern": {"String": " "}, "content": "▁"}]}"#,
            added: "<s>",
            model: r#""byte_fallback": true, "#,
            ..File::new(from, ('!'..='~').chain("▁é中".chars()), merges)
        };
        file.vocab
            .extend((0..=255).map(|b| (format!("<0x{b:02X}>"), from + 200 + b)));
        file
    }

    /// `n` pieces, most of them met before.
    fn text(n: usize, mut x: u64) -> String {
        let bits = [
            "the",
            "thing",
            "and",
            "ran",
            "all",
            "her",
            "0",
            "00",
            "2026",
            " ",
            " ",
            " ",
            " ",
            "  ",
            "\n",
            "\n\n",
            "'s",
            ".",
            ", ",
            "é",
            "e\u{301}",
            "中",
            "🙂",
            "\0",
            "<s>",
            "<|end|>",
            "<|en",
            "▁",
            "Internationalization",
        ];
        let mut below = move |n: usize| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) as usize % n
        };
        let mut out = String::new();
        for _ in 0..n {
            match below(200) {
                0 => out.push(char::from_u32(below(0x3000) as u32).unwrap()),
                // Longer than what has a slot in the cache.
                1 => (0..below(200)).for_each(|_| out.push((b'a' + below(26) as u8) as char)),
                _ => out.push_str(bits[below(bits.len())]),
            }
        }
        out
    }

    #[test]
    fn long_texts_get_the_ids_that_the_steps_give() {
        for mut tok in [bytes_file(1).quick(), marks_file(1).quick()] {
            for restricted in [false, true] {
                if restricted {
                    // Two tokens out, one of them only as what a merge makes.
                    let id = |t: &str| tok.model_token_id(t).unwrap();
                    let (whole, built) = ([id("and")], [id("the")]);
                    assert!(tok.restrict(&whole, &built));
                }
                for (n, first, safe) in [
                    (0, true, false),
                    (1, true, true),
                    (9000, true, false),
                    (9000, false, true),
                ] {
                    let text = text(n, 7);
                    let want = tok.encode_steps(&text, first, safe).unwrap();
                    // The second time, the pieces are in the cache.
                    for _ in 0..2 {
                        assert!(
                            tok.encode(&text, first, safe).unwrap() == want,
                            "{n} pieces, first {first}, safe {safe}"
                        );
                        assert_eq!(tok.count(&text, first, safe), Ok(want.len()));
                    }
                }
            }
        }
    }

    #[test]
    fn tokenizers_in_turn_on_one_thread_keep_their_own_ids() {
        let toks = [
            bytes_file(1).quick(),
            bytes_file(1000).quick(),
            marks_file(1).quick(),
            marks_file(5000).quick(),
        ];
        let text = text(50, 3);
        let want = toks.each_ref().map(|tok| tok.encode_steps(&text, true, false).unwrap());
        assert!(want[0] != want[1] && want[2] != want[3]);
        for _ in 0..3 {
            for (tok, want) in toks.iter().zip(&want) {
                assert_eq!(tok.encode(&text, true, false).as_ref(), Ok(want));
            }
        }
    }

    #[test]
    fn a_mark_that_is_no_token_becomes_the_tokens_of_its_bytes() {
        let mut file = marks_file(1);
        file.vocab.retain(|(token, _)| !token.contains('▁'));
        file.merges.retain(|pair| pair.0 != "▁");
        let tok = file.quick();
        let ids = tok.encode("the thing", true, false).unwrap();
        let tokens: Vec<_> = ids.iter().map(|&id| tok.token(id).unwrap()).collect();
        let mark = ["<0xE2>", "<0x96>", "<0x81>"];
        assert_eq!(tokens, [&mark[..], &["the"], &mark, &["th", "ing"]].concat());
        assert_eq!(Ok(ids), tok.encode_steps("the thing", true, false));
    }

    #[test]
    fn an_unusual_pipeline_goes_step_by_step() {
        let quick = |change: fn(&mut File)| {
            let mut file = bytes_file(1);
            change(&mut file);
            file.load().is_quick()
        };
        assert!(quick(|_| ()));
        assert!(quick(|file| file.normalizer = "null"));
        assert!(!quick(|file| file.normalizer = r#"{"type": "Lowercase"}"#));
        assert!(!quick(|file| file.model = r#""end_of_word_suffix": "</w>", "#));
        assert!(!quick(|file| file.pre_tokenizer = sequence([BYTES, SPLIT])));
    }
}
