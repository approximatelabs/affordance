//! The four models a `tokenizer.json` can hold, and how each cuts one piece of text into tokens.

use super::bpe::{self, Bits, Merges, Symbol};
use super::vocab::{NONE, Vocab, mix};

/// How far below the lowest score an unknown character scores in a Unigram model.
const UNKNOWN_PENALTY: f64 = 10.0;

/// The most bytes of token text a Unigram vocabulary may have.
const MOST_TRIE_TEXT: usize = 1 << 24;

#[derive(Clone, Debug)]
pub enum Kind {
    Bpe(Bpe),
    Unigram(Unigram),
    /// The longest token from the left, again and again. A word of more characters is unknown.
    WordPiece {
        prefix: String,
        most_chars: usize,
    },
    WordLevel,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub kind: Kind,
    pub vocab: Vocab,
    pub unk_token: Option<String>,
    /// The entry of the unknown token: of `unk_token`, or by its number in a Unigram model.
    unk: u32,
    /// The entries of `<0x00>` to `<0xFF>`.
    byte_tokens: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Bpe {
    pub merges: Merges,
    /// What is put before every symbol of a piece but the first, and after its last one.
    pub prefix: String,
    pub suffix: String,
    /// Unknown characters next to each other are one token.
    pub fuse_unk: bool,
    /// An unknown character becomes the tokens of its bytes.
    pub byte_fallback: bool,
    /// A piece that is a token is that token, whatever the merges say.
    pub ignore_merges: bool,
    pub less: Less,
}

/// What safe text may not use of a BPE model.
#[derive(Clone, Debug, Default)]
pub struct Less {
    /// Entries that are not found, and merges that do not apply.
    pub entries: Bits,
    pub merges: Bits,
    /// Whether there are any.
    pub any: bool,
    /// Whether one of the entries is a single character. The model leaves such a character out, and what
    /// is around it then merges.
    pub chars: bool,
}

/// A Unigram model's scores and the trie of its tokens.
#[derive(Clone, Debug, Default)]
pub struct Unigram {
    scores: Scores,
    /// Those in safe text, when they differ.
    safe_scores: Option<Scores>,
    pub byte_fallback: bool,
    /// The trie: the child of a node for a byte is found by hashing the two. A slot holds the node, the byte
    /// and the child; 0 is free, and node 0 is the root.
    edges: Vec<u64>,
    /// The entry that ends at each node, or `NONE`.
    ends: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
struct Scores {
    of: Vec<f64>,
    /// What an unknown character scores.
    unknown: f64,
}

impl Scores {
    fn new(of: Vec<f64>) -> Scores {
        let unknown = of.iter().copied().fold(f64::INFINITY, f64::min) - UNKNOWN_PENALTY;
        Scores { of, unknown }
    }
}

/// The tokens of a text: ids, and with `offsets` the range of the piece that each covers.
#[derive(Debug, Default)]
pub struct Tokens {
    pub ids: Vec<u32>,
    pub ranges: Vec<(u32, u32)>,
    pub offsets: bool,
    /// The model met a text that it has no token for: the whole text has no ids then.
    pub failed: bool,
}

impl Tokens {
    #[inline]
    pub fn add(&mut self, id: u32, from: usize, to: usize) {
        self.ids.push(id);
        if self.offsets {
            self.ranges.push((from as u32, to as u32));
        }
    }
}

/// Memory for cutting pieces, used again from one to the next.
#[derive(Debug, Default)]
pub struct Work {
    pub bpe: bpe::Work,
    /// A symbol being put together.
    text: Vec<u8>,
    /// Unigram: for each place the best score up to it, where its last token starts, and the token.
    best: Vec<(f64, u32, u32)>,
    path: Vec<(usize, usize)>,
}

/// How many bytes the character has that starts with this one.
#[inline(always)]
pub fn char_len(lead: u8) -> usize {
    match lead {
        0..0x80 => 1,
        0x80..0xE0 => 2,
        0xE0..0xF0 => 3,
        _ => 4,
    }
}

/// The character that stands for a byte in a byte-level vocabulary: printable Latin-1 stands for itself,
/// the others are written as characters from U+0100 on.
pub const fn byte_char(b: u8) -> char {
    let c = b as u32;
    let c = match c {
        0x21..=0x7E | 0xA1..=0xAC | 0xAE.. => c,
        0..=0x20 => 0x100 + c,
        0x7F..=0xA0 => 0x121 + (c - 0x7F),
        _ => 0x143,
    };
    char::from_u32(c).expect("no surrogate")
}

/// The byte that a character of a byte-level vocabulary stands for.
#[inline]
pub fn char_byte(c: char) -> Option<u8> {
    /// For each character up to the last one that stands for a byte.
    const BYTES: [Option<u8>; 0x144] = {
        let mut bytes = [None; 0x144];
        let mut b = 0;
        while b < 256 {
            bytes[byte_char(b as u8) as usize] = Some(b as u8);
            b += 1;
        }
        bytes
    };
    *BYTES.get(c as usize)?
}

impl Default for Merges {
    fn default() -> Merges {
        Merges::new(&[], Vec::new())
    }
}

impl Model {
    /// `unk_id` is the entry of the unknown token of a Unigram model.
    pub fn new(kind: Kind, vocab: Vocab, unk_token: Option<String>, unk_id: Option<u32>) -> Model {
        let byte_tokens = (0..=255u8)
            .map(|b| vocab.entry(format!("<0x{b:02X}>").as_bytes()))
            .collect();
        let named = unk_token.as_ref().map_or(NONE, |t| vocab.entry(t.as_bytes()));
        let unk = if matches!(kind, Kind::Unigram(_)) {
            unk_id.unwrap_or(NONE)
        } else {
            named
        };
        Model {
            kind,
            vocab,
            unk_token,
            unk,
            byte_tokens,
        }
    }

    /// Whether a text can have no tokens because it needs the unknown token and there is none.
    pub fn can_fail(&self) -> bool {
        self.unk_token.is_some() && self.unk == NONE
    }

    /// The entry of the token of a byte, `<0x41>` for an `A`, or `NONE`.
    pub fn byte_token(&self, b: u8) -> u32 {
        self.byte_tokens[usize::from(b)]
    }

    /// Whether any character without a token becomes the tokens of its bytes, and no merge uses one of those.
    pub fn bytes_stand_alone(&self, bpe: &Bpe) -> bool {
        // These are in no UTF-8 text.
        let never = |b: u8| matches!(b, 0xC0 | 0xC1 | 0xF5..);
        let alone = |b: u8| b.is_ascii() && self.vocab.entry(&[b]) != NONE;
        let mut own = Bits::new(self.vocab.len());
        self.byte_tokens
            .iter()
            .filter(|&&e| e != NONE)
            .for_each(|&e| own.add(e));
        bpe.byte_fallback
            && (0..=255).all(|b| self.byte_token(b) != NONE || never(b) || alone(b))
            && bpe.merges.each().all(|(_, a, b, _)| !own.has(a) && !own.has(b))
    }

    /// What the token with this id says when it stands for `part`: its name, but the part itself when it is
    /// the unknown token of a Unigram model.
    pub fn text_of<'a>(&'a self, id: u32, part: &'a str) -> Option<&'a str> {
        let entry = self.vocab.entry_of(id)?;
        let unknown = match &self.kind {
            Kind::Unigram(u) => entry == self.unk && !(u.byte_fallback && self.has_bytes(part.as_bytes())),
            _ => false,
        };
        Some(if unknown { part } else { self.vocab.name(entry) })
    }

    /// Whether every byte has a token of its own.
    fn has_bytes(&self, text: &[u8]) -> bool {
        text.iter().all(|&b| self.byte_tokens[b as usize] != NONE)
    }

    /// Append the tokens of one piece. A `safe` one goes without what [`Model::restrict`] took away.
    pub fn cut(&self, w: &mut Work, piece: &[u8], safe: bool, out: &mut Tokens) {
        if piece.is_empty() {
            return;
        }
        let known = match &self.kind {
            Kind::Bpe(bpe) => self.cut_bpe(bpe, w, piece, safe, out),
            Kind::Unigram(unigram) => self.cut_unigram(unigram, w, piece, safe, out),
            Kind::WordPiece { prefix, most_chars } => self.cut_word(prefix, *most_chars, w, piece, out),
            Kind::WordLevel => {
                let entry = self.vocab.entry(piece);
                self.whole(if entry == NONE { self.unk } else { entry }, piece, out)
            }
        };
        out.failed |= !known;
    }

    /// The piece as one token. Returns whether there is one.
    fn whole(&self, entry: u32, piece: &[u8], out: &mut Tokens) -> bool {
        if entry != NONE {
            out.add(self.vocab.id_of(entry), 0, piece.len());
        }
        entry != NONE
    }

    fn cut_bpe(&self, bpe: &Bpe, w: &mut Work, piece: &[u8], safe: bool, out: &mut Tokens) -> bool {
        let none = Less::default();
        let less = if safe { &bpe.less } else { &none };
        if bpe.ignore_merges {
            let entry = self.vocab.entry(piece);
            if entry != NONE && !less.entries.has(entry) {
                return self.whole(entry, piece, out);
            }
        }
        if !self.symbols(bpe, less, w, piece) {
            return false;
        }
        bpe.merges.apply(&less.merges, &mut w.bpe);
        let mut at = 0;
        for s in &w.bpe.symbols {
            let end = at + s.len as usize;
            out.add(self.vocab.id_of(s.entry), at, end);
            at = end;
        }
        true
    }

    /// The characters of a piece as symbols. Returns whether the model knows what to make of them all.
    pub fn symbols(&self, bpe: &Bpe, less: &Less, w: &mut Work, piece: &[u8]) -> bool {
        let Work {
            bpe: bpe::Work { symbols, .. },
            text,
            ..
        } = w;
        symbols.clear();
        let plain = bpe.prefix.is_empty() && bpe.suffix.is_empty();
        let find = |text: &[u8]| Some(self.vocab.entry(text)).filter(|&e| e != NONE && !less.entries.has(e));
        // The unknown token waits, and grows with `fuse_unk`, until something else comes.
        let mut unknown: Option<Symbol> = None;
        let mut at = 0;
        while at < piece.len() {
            let next = at + char_len(piece[at]);
            let len = (next - at) as u32;
            let mut name = &piece[at..next];
            if !plain {
                text.clear();
                text.extend_from_slice(if at > 0 { bpe.prefix.as_bytes() } else { b"" });
                text.extend_from_slice(name);
                text.extend_from_slice(if next == piece.len() {
                    bpe.suffix.as_bytes()
                } else {
                    b""
                });
                name = text;
            }
            let byte = |b: &u8| Some(self.byte_tokens[*b as usize]).filter(|&e| e != NONE && !less.entries.has(e));
            if let Some(entry) = find(name) {
                symbols.extend(unknown.take());
                symbols.push(Symbol { entry, len });
            } else if bpe.byte_fallback && name.iter().all(|b| byte(b).is_some()) {
                // An unknown token still waits, and comes after these.
                symbols.extend(name.iter().filter_map(byte).map(|entry| Symbol { entry, len: 1 }));
            } else if self.unk_token.is_some() {
                match &mut unknown {
                    Some(one) if bpe.fuse_unk => one.len += len,
                    _ => {
                        symbols.extend(unknown.take());
                        if self.unk == NONE {
                            return false;
                        }
                        unknown = (!less.entries.has(self.unk)).then_some(Symbol { entry: self.unk, len });
                    }
                }
            }
            at = next;
        }
        symbols.extend(unknown);
        true
    }

    /// The way through the piece with the best score.
    fn cut_unigram(&self, u: &Unigram, w: &mut Work, piece: &[u8], safe: bool, out: &mut Tokens) -> bool {
        let Scores { of: scores, unknown } = u.safe_scores.as_ref().filter(|_| safe).unwrap_or(&u.scores);
        w.best.clear();
        w.best.resize(piece.len() + 1, (0.0, NONE, NONE));
        let better = |best: &mut (f64, u32, u32), score: f64, from: usize, entry: u32| {
            if best.1 == NONE || score > best.0 {
                *best = (score, from as u32, entry);
            }
        };
        let mut at = 0;
        while at < piece.len() {
            let len = char_len(piece[at]);
            let here = w.best[at].0;
            let (mut single, mut node) = (false, 0);
            for (i, &b) in piece[at..].iter().enumerate() {
                node = u.child(node, b);
                if node == 0 {
                    break;
                }
                let entry = u.ends[node as usize];
                if entry != NONE {
                    better(&mut w.best[at + i + 1], scores[entry as usize] + here, at, entry);
                    single |= i + 1 == len;
                }
            }
            if !single {
                let to = &mut w.best[at + len];
                if self.unk == NONE && (to.1 == NONE || unknown + here > to.0) {
                    return false;
                }
                better(to, unknown + here, at, self.unk);
            }
            at += len;
        }
        // From the end back, where unknown tokens next to each other are one.
        w.path.clear();
        let mut end = piece.len();
        while end > 0 {
            let (_, mut from, entry) = w.best[end];
            while entry == self.unk && from > 0 && w.best[from as usize].2 == self.unk {
                from = w.best[from as usize].1;
            }
            w.path.push((from as usize, end));
            end = from as usize;
        }
        for &(from, to) in w.path.iter().rev() {
            let part = &piece[from..to];
            let entry = self.vocab.entry(part);
            if entry == NONE && u.byte_fallback && self.has_bytes(part) {
                part.iter()
                    .for_each(|&b| out.add(self.vocab.id_of(self.byte_tokens[b as usize]), from, to));
                continue;
            }
            let entry = if entry == NONE { self.unk } else { entry };
            if entry == NONE {
                return false;
            }
            out.add(self.vocab.id_of(entry), from, to);
        }
        true
    }

    fn cut_word(&self, prefix: &str, most: usize, w: &mut Work, piece: &[u8], out: &mut Tokens) -> bool {
        let (ids, ranges) = (out.ids.len(), out.ranges.len());
        let mut known = piece.iter().filter(|&&b| b & 0xC0 != 0x80).count() <= most;
        let mut at = 0;
        while known && at < piece.len() {
            w.text.clear();
            w.text.extend_from_slice(if at > 0 { prefix.as_bytes() } else { b"" });
            let head = w.text.len();
            w.text.extend_from_slice(&piece[at..]);
            let ends = |end: &usize| w.text.get(*end).is_none_or(|b| b & 0xC0 != 0x80);
            let found = (head + 1..=w.text.len()).rev().filter(ends).find_map(|end| {
                let entry = self.vocab.entry(&w.text[..end]);
                (entry != NONE).then_some((entry, end - head))
            });
            match found {
                Some((entry, len)) => {
                    out.add(self.vocab.id_of(entry), at, at + len);
                    at += len;
                }
                None => known = false,
            }
        }
        if known {
            return true;
        }
        out.ids.truncate(ids);
        out.ranges.truncate(ranges);
        self.whole(self.unk, piece, out)
    }

    /// Keep safe text from making tokens out of ordinary pieces. In a BPE model the ids in `no_lookup` are
    /// not found in the vocabulary, no merge uses or makes one, and none makes an id in `no_build`; an
    /// unknown token in `no_lookup` is left out. In a Unigram model those in `no_build` score -1e6. Returns
    /// whether that changes anything.
    pub fn restrict(&mut self, no_lookup: &[u32], no_build: &[u32]) -> bool {
        let Model { kind, vocab, .. } = self;
        let entries = |ids: &[u32]| ids.iter().filter_map(|&id| vocab.entry_of(id)).collect::<Vec<u32>>();
        match kind {
            Kind::Bpe(bpe) => {
                let (lost, unmade) = (entries(no_lookup), entries(no_build));
                let mut less = Less {
                    any: !lost.is_empty(),
                    ..Less::default()
                };
                let (mut found, mut made) = (Bits::new(vocab.len()), Bits::new(vocab.len()));
                for &e in &lost {
                    found.add(e);
                    made.add(e);
                    less.chars |= vocab.name(e).chars().count() == 1;
                }
                unmade.iter().for_each(|&e| made.add(e));
                less.merges = Bits::new(bpe.merges.len());
                for (rank, a, b, makes) in bpe.merges.each() {
                    if found.has(a) || found.has(b) || made.has(makes) {
                        less.merges.add(rank);
                        less.any = true;
                    }
                }
                less.entries = found;
                bpe.less = less;
                bpe.less.any
            }
            Kind::Unigram(unigram) => {
                let lost = entries(no_build);
                let mut scores = unigram.scores.of.clone();
                lost.iter().for_each(|&e| scores[e as usize] = -1e6);
                unigram.safe_scores = (!lost.is_empty()).then(|| Scores::new(scores));
                !lost.is_empty()
            }
            _ => false,
        }
    }

    /// Whether `restrict` changed anything.
    pub fn is_restricted(&self) -> bool {
        match &self.kind {
            Kind::Bpe(bpe) => bpe.less.any,
            Kind::Unigram(unigram) => unigram.safe_scores.is_some(),
            _ => false,
        }
    }
}

impl Unigram {
    /// The trie of a vocabulary with these scores.
    pub fn new(vocab: &Vocab, scores: Vec<f64>, byte_fallback: bool) -> Result<Unigram, String> {
        if vocab.text_len() > MOST_TRIE_TEXT {
            return Err(format!(
                "the Unigram vocabulary is too large; up to {MOST_TRIE_TEXT} bytes of text are read"
            ));
        }
        let size = (2 * vocab.text_len()).next_power_of_two().max(64);
        let scores = Scores::new(scores);
        let mut u = Unigram {
            scores,
            byte_fallback,
            edges: vec![0; size],
            ends: vec![NONE],
            ..Unigram::default()
        };
        for e in 0..vocab.len() as u32 {
            let mut node = 0;
            for &b in vocab.name(e).as_bytes() {
                let mut next = u.child(node, b);
                if next == 0 {
                    next = u.ends.len() as u32;
                    u.ends.push(NONE);
                    let mut i = u.slot_of(node, b);
                    while u.edges[i] != 0 {
                        i = (i + 1) & (size - 1);
                    }
                    u.edges[i] = u64::from(node << 8 | u32::from(b)) << 32 | u64::from(next);
                }
                node = next;
            }
            u.ends[node as usize] = e;
        }
        Ok(u)
    }

    #[inline(always)]
    fn slot_of(&self, node: u32, b: u8) -> usize {
        mix(u64::from(node << 8 | u32::from(b)) + 1, 0x9E37_79B9_7F4A_7C15) as usize & (self.edges.len() - 1)
    }

    /// The child of a node, or 0.
    #[inline]
    fn child(&self, node: u32, b: u8) -> u32 {
        let mut i = self.slot_of(node, b);
        loop {
            match self.edges[i] {
                0 => return 0,
                s if (s >> 32) as u32 == node << 8 | u32::from(b) => return s as u32,
                _ => i = (i + 1) & (self.edges.len() - 1),
            }
        }
    }
}
