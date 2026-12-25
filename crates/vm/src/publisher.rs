//! Past replies checked against one render of the conversation (`views/template_apps/input.tsx`,
//! `publisherState`; design: the per-turn formats note).
//!
//! A registered model's chat app writes a past reply the way the model's publisher writes one,
//! unless the publisher writes it exactly as the model generated it: then the reply's own tokens
//! are kept, and the prompt extends the last one. One walk over the publisher's prompt (`check`)
//! gives its length and digest, which a reply records, and checks every past reply: the prompt
//! now must start, at each reply, with the very prompt that reply answered, and continue with the
//! reply's text, its control tokens where the publisher writes them, and its stop token.
//!
//! A prompt is a list of parts: text, and held content (an app's screen, a picture), which counts
//! as one unit and is hashed by what the model reads of it (`write_value`), so how the app marked it
//! in the format's text does not matter. Lengths count code points, as the language's strings do.

use crate::emit::{Encoder, Item, SpanKind};
use crate::value::{Map, Value, char_start, count_chars};
use affordance_library::sha256::Sha256;
use affordance_tok::{Added, Pattern, Strings, Tokenizer};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

/// What hashing a held value needs: the tokenizer, its control tokens by id, and whether the
/// program has `"use safe_text"` (without it, text holding a control token's text is that token).
pub(crate) struct Cx<'a> {
    enc: &'a Encoder,
    names: std::sync::Arc<Controls>,
    safe: bool,
    /// The layout window, which a held box's layout depends on.
    window: Option<usize>,
    /// How a picture, sound or video the chat app places is laid out, for each kind and whether it
    /// is the newest of its kind (`last`): its style as the program's rules give it where the app
    /// lays it out (an ancestor's props count), as the bytes a digest takes.
    media: HashMap<(&'static str, bool), Vec<u8>>,
}

impl<'a> Cx<'a> {
    pub(crate) fn new(
        enc: &'a Encoder,
        safe: bool,
        window: Option<usize>,
        rules: &[crate::style::Rule],
        ancestry: &crate::style::Ancestry,
    ) -> Self {
        let mut media = HashMap::new();
        for (kind, tag) in [("image", "img"), ("audio", "audio"), ("video", "video")] {
            for last in [false, true] {
                let props = [(Rc::from("last"), Value::Bool(last))];
                let mut b = vec![];
                if let Ok(style) = crate::style::compute(rules, tag, &props, true, ancestry) {
                    kind_bytes(&crate::interp::document::box_kind(&style, None, None), &mut b);
                    opt_u64(&mut b, style.min_tokens.map(|n| n as u64));
                    b.push(match style.object_fit {
                        crate::media::ObjectFit::ScaleDown => 0,
                        crate::media::ObjectFit::Contain => 1,
                        crate::media::ObjectFit::None => 2,
                    });
                    b.push(style.hidden as u8);
                }
                opt_u64(&mut b, window.map(|w| w as u64));
                media.insert((kind, last), b);
            }
        }
        Cx {
            enc,
            names: controls_of(enc),
            safe,
            window,
            media,
        }
    }
}

fn tag(out: &mut Vec<u8>, t: u8, body: &[u8]) {
    out.push(t);
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(body);
}

/// Text as the model reads it: its control tokens (where they are tokens) apart from its text.
fn write_text(s: &str, cx: &Cx, out: &mut Vec<u8>) {
    if cx.safe {
        return tag(out, b't', s.as_bytes());
    }
    let mut byte = 0;
    for (at, len, id) in cx.names.matches(s, None) {
        tag(out, b't', &s.as_bytes()[byte..at]);
        tag(out, b'k', &id.to_le_bytes());
        byte = at + len;
    }
    tag(out, b't', &s.as_bytes()[byte..]);
}

/// Exact ids as the model reads them: control tokens as themselves, the rest as text.
fn write_ids(ids: &[u32], cx: &Cx, out: &mut Vec<u8>) {
    // Each run decoded as it reads in place: after the control token before it, or (the first)
    // after ordinary text, so a SentencePiece word's leading space is kept.
    let piece = |after: Option<u32>, run: &[u32]| match after {
        Some(_) => decode_after(cx.enc, after, run),
        None => reply_piece(cx.enc, run).unwrap_or_default(),
    };
    let (mut from, mut after) = (0, None);
    for (at, id) in ids.iter().enumerate() {
        if cx.names.contains(id) {
            tag(out, b't', piece(after, &ids[from..at]).as_bytes());
            tag(out, b'k', &id.to_le_bytes());
            (from, after) = (at + 1, Some(*id));
        }
    }
    tag(out, b't', piece(after, &ids[from..]).as_bytes());
}

/// `ids` decoded as they read after `before` (a control token; none at the start of text): a
/// tokenizer that drops a word's leading space at the start of text (SentencePiece) keeps it.
pub(crate) fn decode_after(enc: &Encoder, before: Option<u32>, ids: &[u32]) -> String {
    let Some(c) = before.filter(|_| !ids.is_empty()) else {
        return enc.decode(ids).unwrap_or_default();
    };
    let alone = enc.decode(&[c]).unwrap_or_default();
    let both = enc.decode(&[&[c], ids].concat()).unwrap_or_default();
    both.strip_prefix(alone.as_str()).map(str::to_string).unwrap_or(both)
}

/// Laid-out ids, each picture's (sound's, video's) file where it starts (a span that lays out
/// media, not any span with a `src`).
fn write_laid(ids: &[u32], spans: &[crate::emit::Span], cx: &Cx, out: &mut Vec<u8>) {
    let mut media: Vec<&crate::emit::Span> = spans.iter().filter(|s| s.meta.get("img").is_some()).collect();
    media.sort_by_key(|s| s.start);
    let mut at = 0;
    for sp in media {
        let start = sp.start.clamp(at, ids.len());
        write_ids(&ids[at..start], cx, out);
        write_media(&sp.meta, out);
        at = start;
    }
    write_ids(&ids[at..], cx, out);
}

/// A picture's (sound's, video's) file, and how it was laid out: its kind, its size, how it was
/// cut (its tokens are in the ids around it).
fn write_media(meta: &serde_json::Value, out: &mut Vec<u8>) {
    let Some(src) = meta
        .get("src")
        .and_then(serde_json::Value::as_str)
        .filter(|_| meta.get("img").is_some())
    else {
        return;
    };
    tag(out, b'm', src.as_bytes());
    for key in ["media", "size", "clip"] {
        if let Some(v) = meta.get(key).filter(|v| !v.is_null()) {
            tag(out, b'm', canonical(v).as_bytes());
        }
    }
}

/// A JSON value written with each object's keys in order, so the same value digests alike however
/// it was built.
fn canonical(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .iter()
                .map(|k| format!("{}:{}", serde_json::Value::from(k.as_str()), canonical(&m[*k])))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        serde_json::Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// What a held value reads as, written for hashing: its text, its control tokens as themselves,
/// and the source of each picture, sound or video in it. A screen laid out live and the same
/// screen logged as the ids the model saw read the same; two screens a model reads differently
/// (a control token and the same text, a picture with and without its file) do not.
///
/// A value that nests past `MAX_CHILD_NESTING` levels, as one that contains itself does, or that
/// reads as more than the longest string is an error, and so is one with more than `left` values in
/// it (`held_bytes`). `depth`: the levels around it.
fn write_value(v: &Value, cx: &Cx, depth: usize, left: &mut usize, out: &mut Vec<u8>) -> Result<(), String> {
    use crate::interp::MAX_CHILD_NESTING;
    let deep = || format!("RangeError: a part of the prompt nests more than {MAX_CHILD_NESTING} levels");
    if depth > MAX_CHILD_NESTING {
        return Err(deep());
    }
    *left = left.checked_sub(1).ok_or_else(crate::value::too_large)?;
    if out.len() > crate::jsvalue::MAX_STRING_LENGTH {
        return Err(crate::jsvalue::INVALID_STRING_LENGTH.into());
    }
    match v {
        Value::Str(s) => write_text(s, cx, out),
        // A fragment: its text, ids and pictures, and each box (something laid out other than as
        // its text: a limit, something hidden, a picture) with what its layout depends on: its
        // kind as resolved for it, the window and safe text.
        Value::Frag(items) => {
            let mut head = vec![cx.safe as u8];
            opt_u64(&mut head, cx.window.map(|w| w as u64));
            tag(out, b'w', &head);
            let mut boxes = vec![];
            for item in items.iter() {
                match item {
                    Item::Text(s) => write_text(s, cx, out),
                    Item::Tok(id) => write_ids(&[*id], cx, out),
                    Item::Tokens(ids, spans) => write_laid(ids, spans, cx, out),
                    Item::Open(spec) => {
                        let laid_apart = !matches!(spec.kind, SpanKind::Label | SpanKind::Affordance)
                            || spec.meta.get("img").is_some();
                        boxes.push(laid_apart);
                        if laid_apart {
                            tag(out, b'b', spec.label.as_bytes());
                            let mut b = vec![];
                            kind_bytes(&spec.kind, &mut b);
                            tag(out, b'k', &b);
                        }
                        write_media(&spec.meta, out);
                    }
                    Item::Close => {
                        if boxes.pop() == Some(true) {
                            tag(out, b'c', &[]);
                        }
                    }
                    Item::Segment => tag(out, b's', &[]),
                    Item::Turns(_) => {}
                }
            }
        }
        Value::List(l) => {
            for x in l.read().iter() {
                write_value(x, cx, depth + 1, left, out)?;
            }
        }
        Value::Map(m) => {
            let m = m.read();
            // A picture, sound or video the chat app placed: which, its file, and how it is laid out
            // (its style, newest of its kind or not, and the window).
            if let Some(Value::Str(kind)) = m.get("media") {
                let last = matches!(m.get("last"), Some(Value::Bool(true)));
                let kind = match &**kind {
                    "audio" => "audio",
                    "video" => "video",
                    _ => "image",
                };
                let mut b = kind.as_bytes().to_vec();
                // With no file it is its placeholder token, whatever sizes pictures.
                if let Some(Value::Str(src)) = m.get("src").filter(|s| !matches!(s, Value::Str(s) if s.is_empty())) {
                    tag(&mut b, b'm', src.as_bytes());
                    b.extend(cx.media.get(&(kind, last)).cloned().unwrap_or_default());
                }
                tag(out, b'p', &b);
                return Ok(());
            }
            // A content part: its text, or its picture's (sound's, video's) source, and how it was
            // laid out (`laid`, from `laidText`).
            if let Some(laid) = m.get("laid") {
                crate::value::check_graph(laid, MAX_CHILD_NESTING).map_err(|fault| match fault {
                    crate::value::GraphFault::Large => crate::value::too_large(),
                    _ => deep(),
                })?;
                tag(out, b'l', canonical(&laid.to_wire()).as_bytes());
            }
            for key in ["text", "held", "content"] {
                if let Some(x) = m.get(key) {
                    write_value(x, cx, depth + 1, left, out)?;
                }
            }
            for (k, x) in m.iter() {
                if let Value::Map(inner) = x
                    && let Some(Value::Str(u)) = inner.read().get("url")
                {
                    tag(out, b'm', k.as_bytes());
                    tag(out, b'm', u.as_bytes());
                } else if let Value::Map(inner) = x
                    && let Some(Value::Str(d)) = inner.read().get("data")
                {
                    // A sound given as its bytes and format (`input_audio`).
                    tag(out, b'm', k.as_bytes());
                    tag(out, b'm', d.as_bytes());
                    if let Some(Value::Str(f)) = inner.read().get("format") {
                        tag(out, b'm', f.as_bytes());
                    }
                } else if let Value::Str(u) = x
                    && (k.ends_with("_url") || &**k == "src")
                {
                    tag(out, b'm', u.as_bytes());
                }
            }
        }
        other => tag(out, b'v', other.to_wire().to_string().as_bytes()),
    }
    Ok(())
}

fn opt_u64(out: &mut Vec<u8>, v: Option<u64>) {
    match v {
        None => out.push(0),
        Some(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
    }
}

/// A span's kind, as the bytes a digest takes: what its layout depends on, written field by
/// field (each variant a fixed byte), so the digest a reply records does not change with how the
/// type prints. `tests: kind_bytes_are_fixed` pins each branch.
fn kind_bytes(kind: &SpanKind, out: &mut Vec<u8>) {
    use crate::emit::{Size, Step};
    use crate::fit::{Clip, Drop};
    match kind {
        SpanKind::Hidden => out.push(1),
        SpanKind::Label => out.push(2),
        SpanKind::Affordance => out.push(3),
        SpanKind::Box {
            max_tokens,
            tok_size,
            clip,
            pad,
            more,
            drop,
            drop_step,
            scroll,
            graded,
        } => {
            out.push(4);
            match max_tokens {
                None => out.push(0),
                Some(Size::Tokens(n)) => out.extend([1].into_iter().chain((*n as u64).to_le_bytes())),
                Some(Size::Window(w)) => out.extend([2].into_iter().chain((*w as u64).to_le_bytes())),
            }
            opt_u64(out, tok_size.map(|n| n as u64));
            out.push(match clip {
                Clip::End => 0,
                Clip::Start => 1,
                Clip::Middle => 2,
                Clip::Elide => 3,
            });
            opt_u64(out, pad.map(u64::from));
            match more {
                None => out.push(0),
                Some(m) => tag(out, 1, m.as_bytes()),
            }
            out.push(match drop {
                Drop::None => 0,
                Drop::Start => 1,
                Drop::End => 2,
                Drop::Children => 3,
            });
            match drop_step {
                None => out.push(0),
                Some(Step::Tokens(n)) => out.extend([1].into_iter().chain((*n as u64).to_le_bytes())),
                Some(Step::Percent(p)) => out.extend([2].into_iter().chain((*p as u64).to_le_bytes())),
            }
            opt_u64(out, scroll.as_ref().map(|s| s.offset as u64));
            match graded {
                None => out.push(0),
                Some(g) => {
                    out.push(1);
                    out.extend_from_slice(&(g.k as u64).to_le_bytes());
                    out.extend_from_slice(&(g.s as u64).to_le_bytes());
                    kind_bytes(&g.kind, out);
                }
            }
        }
    }
}

/// The values gone through in a held part that is too large, contains itself or nests too deep.
const UNSIZED_VALUES: usize = 1 << 20;

/// What a held part contributes to the digest: a byte no UTF-8 text holds, then the digest of
/// what it reads as.
fn held_bytes(v: &Value, cx: &Cx) -> Result<Vec<u8>, String> {
    // Lists that share lists can come to more than there is time to go through. A value that does,
    // or whose size is not known, may still be written: what is not content is not gone through.
    let mut left = match crate::value::check_graph(v, crate::interp::MAX_CHILD_NESTING) {
        Ok(()) => usize::MAX,
        Err(_) => UNSIZED_VALUES,
    };
    let mut body = vec![];
    write_value(v, cx, 1, &mut left, &mut body)?;
    let mut out = vec![0xFF, 0x00];
    out.extend_from_slice(&Sha256::digest(&body));
    Ok(out)
}

fn hex(hasher: &Sha256) -> String {
    affordance_library::sha256::hex(&hasher.finalize())
}

/// A control token in text: where it starts, in code points (or units of a prompt's parts), and
/// its text.
pub(crate) type Mark = (usize, Arc<str>);

/// A tokenizer's control tokens: its added tokens that are `special`, or delimited (`<...>`,
/// `[...]`, `｜...｜`). Other added tokens (a run of newlines, a normalized word) are text. The
/// same set is found in ids and in text.
pub(crate) struct Controls {
    names: crate::hash::HashMap<u32, Arc<str>>,
    /// A bit for each id, set for theirs: a prompt's ids are asked about one by one, and nearly
    /// all of them are text.
    is_control: Vec<u64>,
    /// Their ids, by text.
    by_text: crate::hash::HashMap<Arc<str>, u32>,
    /// The tokenizer's added tokens as it finds them in text: those read before normalizing, then
    /// in what is left those read after (each leftmost-longest). An added token that is not a
    /// control can take a control's text (Surya's `.<` takes the `<` of `<|im_end|>` after a full
    /// stop).
    passes: Vec<Pass>,
}

/// One of the tokenizer's passes over text for its added tokens: all of them, and those that are
/// not control tokens (what safe text still reads in data), each with its tokens' ids and whether
/// each is `single_word` (found only between non-word characters).
struct Pass {
    all: Patterns,
    words: Option<Patterns>,
}

struct Patterns {
    strings: Strings,
    tokens: Vec<(u32, bool)>,
    /// The bytes of the longest.
    longest: usize,
}

impl Patterns {
    fn new<'a>(tokens: impl Iterator<Item = &'a Added> + Clone) -> Option<Patterns> {
        let strings = Strings::new(tokens.clone().map(|t| t.content.as_str()));
        let longest = tokens.clone().map(|t| t.content.len()).max().unwrap_or(0);
        let tokens = tokens.map(|t| (t.id, t.single_word)).collect();
        (!strings.is_empty()).then_some(Patterns {
            strings,
            tokens,
            longest,
        })
    }
    /// The first token in a span of the text, the longest there, or with `anchored` the longest at its start.
    fn find(&self, text: &str, span: std::ops::Range<usize>, anchored: bool) -> Option<(usize, usize, u32, bool)> {
        let found = if anchored {
            self.strings.find_here(text, span)
        } else {
            self.strings.find(text, span)
        }?;
        let (id, single) = self.tokens[found.number];
        Some((found.start, found.end, id, single))
    }
}

/// The ids that `Controls` has a bit for. A tokenizer numbers its tokens from 0, but nothing keeps
/// its file from giving one a number of any size.
const BITS: u32 = 1 << 22;

impl Controls {
    fn new(names: impl IntoIterator<Item = (u32, String)>, passes: Vec<Pass>) -> Self {
        let names: crate::hash::HashMap<u32, Arc<str>> =
            names.into_iter().map(|(id, name)| (id, name.into())).collect();
        let last = names.keys().copied().filter(|id| *id < BITS).max();
        let mut is_control = vec![0u64; last.map_or(0, |id| id as usize / 64 + 1)];
        for id in names.keys().filter(|id| **id < BITS) {
            is_control[*id as usize / 64] |= 1 << (id % 64);
        }
        Controls {
            by_text: names.iter().map(|(id, t)| (t.clone(), *id)).collect(),
            is_control,
            names,
            passes,
        }
    }
    /// The text of control token `id`, if it is one.
    #[inline]
    pub(crate) fn get(&self, id: &u32) -> Option<&str> {
        if !self.contains(id) {
            return None;
        }
        self.names.get(id).map(|name| &**name)
    }
    /// The same, shared: a conversation writes the same few tokens many times.
    pub(crate) fn name(&self, id: u32) -> Option<Arc<str>> {
        if !self.contains(&id) {
            return None;
        }
        self.names.get(&id).cloned()
    }
    /// The text itself, shared when it is one of theirs.
    fn shared(&self, text: &str) -> Arc<str> {
        let own = self.by_text.get_key_value(text);
        own.map_or_else(|| text.into(), |(name, _)| name.clone())
    }
    #[inline]
    pub(crate) fn contains(&self, id: &u32) -> bool {
        match self.is_control.get(*id as usize / 64) {
            Some(bits) => bits >> (id % 64) & 1 != 0,
            None => *id >= BITS && self.names.contains_key(id),
        }
    }
    /// Their ids, in order.
    pub(crate) fn ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.names.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// The control tokens the tokenizer reads in `text`: byte offset, byte length and id of each.
    /// With `own` (byte ranges, in order), the text outside them is data, which safe text reads
    /// with no control token: one there is not read, and the tokenizer reads the longest other
    /// added token at its place instead (a shorter control token that ends in the format's text, or
    /// a token that is not one).
    fn matches(&self, text: &str, own: Option<&[std::ops::Range<usize>]>) -> Vec<(usize, usize, u32)> {
        let mut found = self.added(text, own, Scanned::default()).tokens;
        found.retain(|(_, _, id)| self.names.contains_key(id));
        found
    }

    /// Every added token the tokenizer reads in `text`, as `matches` has them, from `start` on: the
    /// start of the text, or a place a scan goes on from (`settled`).
    fn added(&self, text: &str, own: Option<&[std::ops::Range<usize>]>, start: Scanned) -> Found {
        // A `single_word` token touches no word character. The tokenizer reads each stretch between
        // two tokens of an earlier pass as a text of its own, so what is past its ends is none.
        let stands_alone = |m: &(usize, usize, u32, bool), stretch: &std::ops::Range<usize>| {
            let word = |c: Option<char>| c.is_some_and(affordance_tok::is_word);
            let before = m.0 > stretch.start && word(text[..m.0].chars().next_back());
            let after = m.1 < stretch.end && word(text[m.1..].chars().next());
            let single_word = m.3;
            !(single_word && (before || after))
        };
        let in_data = |m: &(usize, usize, u32, bool)| {
            self.names.contains_key(&m.2)
                && own.is_some_and(|own| {
                    let k = own.partition_point(|r| r.start <= m.0);
                    k == 0 || own[k - 1].end < m.1
                })
        };
        // When every pass contains only control tokens and `own` is given, no match outside an
        // `own` range can ever be accepted or affect a later pass, so scan only `own` ranges.
        let own_only = own.filter(|_| self.passes.iter().all(|p| p.words.is_none()));
        // Each pass finds tokens in the stretches the passes before it left.
        let mut found: Vec<(usize, usize, u32)> = vec![];
        let mut tried = vec![];
        for (i, pass) in self.passes.iter().enumerate() {
            let (mut more, mut stood, mut from) = (vec![], vec![], start.byte);
            // (The stretch that a scan goes on in began before it, unless a token ended there.)
            let mut left = if i > 0 && start.after_raw { start.byte } else { 0 };
            for &(at, len, _) in found.iter().chain([&(text.len(), 0, 0)]) {
                let stretch = left..at;
                // Read a match, or step past the whole of one that is part of a word.
                let mut read = |m: (usize, usize, u32, bool)| {
                    let alone = stands_alone(&m, &stretch);
                    stood.push((m.0, m.1, alone));
                    if alone {
                        more.push((m.0, m.1 - m.0, m.2));
                    }
                    m.1
                };
                if let Some(own) = own_only {
                    let mut ri = own.partition_point(|r| r.end <= from);
                    while ri < own.len() && own[ri].start < at {
                        let seg_end = own[ri].end.min(at);
                        let mut pos = from.max(own[ri].start);
                        while pos < seg_end
                            && let Some(m) = pass.all.find(text, pos..seg_end, false)
                        {
                            pos = read(m);
                        }
                        ri += 1;
                    }
                } else {
                    let mut pos = from;
                    while let Some(m) = pass.all.find(text, pos..at, false) {
                        if !in_data(&m) {
                            pos = read(m);
                            continue;
                        }
                        // (One that is not read in data falls back to the longest at its place that is.)
                        let own_end = own.and_then(|own| {
                            let k = own.partition_point(|r| r.start <= m.0);
                            (k > 0 && m.0 < own[k - 1].end).then(|| own[k - 1].end.min(at))
                        });
                        let shorter = own_end.and_then(|end| pass.all.find(text, m.0..end, true));
                        let instead = [shorter, pass.words.as_ref().and_then(|w| w.find(text, m.0..at, true))]
                            .into_iter()
                            .flatten()
                            .filter(|m| !in_data(m) && stands_alone(m, &stretch))
                            .max_by_key(|m| m.1);
                        pos = match instead {
                            Some(m) => read(m),
                            None => m.0 + text[m.0..].chars().next().map_or(1, char::len_utf8),
                        };
                    }
                }
                (from, left) = (at + len, at + len);
            }
            tried.push(stood);
            found.extend(more);
            found.sort_unstable();
        }
        Found { tokens: found, tried }
    }

    /// Where the scan of a longer text that begins with `text` goes on from, given what `added`
    /// found in `text` from `start` on. What is read before that place is the same in both, and
    /// nothing that was read or stepped past goes over it.
    fn settled(&self, text: &str, found: &Found, start: Scanned) -> Scanned {
        // A token is read by its own text and the character after it, and by what the passes before
        // read where it stands: each looks no further ahead than its longest token.
        let ahead: usize = self.passes.iter().map(|pass| pass.all.longest).sum();
        let mut at = text.len().saturating_sub(ahead).max(start.byte);
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        let last_before = |tried: &[(usize, usize, bool)], at: usize| {
            let before = tried.partition_point(|(start, _, _)| *start < at);
            before.checked_sub(1).map(|last| tried[last])
        };
        // (Two passes can each find a text that goes over the other's start.)
        while let Some(over) = found
            .tried
            .iter()
            .find_map(|tried| last_before(tried, at).filter(|(_, end, _)| *end > at))
        {
            at = over.0;
        }
        let ends_here = |(_, end, read): (usize, usize, bool)| read && end == at;
        Scanned {
            byte: at,
            unit: start.unit + count_chars(&text[start.byte..at]),
            after_raw: if at == start.byte {
                start.after_raw
            } else {
                found
                    .tried
                    .first()
                    .and_then(|raw| last_before(raw, at))
                    .is_some_and(ends_here)
            },
        }
    }

    /// The control tokens the tokenizer reads in `text` (`own`: as `matches`), at their offsets in
    /// code points, with their text.
    pub(crate) fn in_text(&self, text: &str, own: Option<&[std::ops::Range<usize>]>) -> Vec<Mark> {
        let mut out = vec![];
        self.mark(text, &self.matches(text, own), Scanned::default(), &mut out);
        out
    }

    /// Put the control tokens among `found` in `out`, at their offsets in code points, counting on
    /// from a place before them.
    fn mark(&self, text: &str, found: &[(usize, usize, u32)], from: Scanned, out: &mut Vec<Mark>) {
        let Scanned {
            mut byte, unit: mut at, ..
        } = from;
        for &(start, _, id) in found {
            let Some(name) = self.name(id) else { continue };
            at += count_chars(&text[byte..start]);
            out.push((at, name));
            byte = start;
        }
    }
}

/// Whether a string has the shape of a control or protocol token (excluding bare punctuation like
/// `[]` or `<>`, which appear in ordinary BPE vocabularies such as internlm3).
pub(crate) fn is_control_str(content: &str) -> bool {
    let s = content.trim();
    if s.len() < 2 || !s.chars().any(|c| c.is_alphanumeric()) {
        return false;
    }
    let wrapped = |a: &str, b: &str| s.len() > a.len() + b.len() && s.starts_with(a) && s.ends_with(b);
    if wrapped("<", ">") || wrapped("[", "]") || wrapped("｜", "｜") || wrapped("|", "|") || wrapped("**", "**") {
        return true;
    }
    // Partial/asymmetric protocol tag (`<dsml:`, `</dsml:`, `<function=`, `<parameter=`,
    // `<rfl:parameter name="`, `<｜/table>｜`, `</rfl:parameter>`).
    if let Some(rest) = s.strip_prefix('<')
        && rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '｜' | '|'))
    {
        return true;
    }
    // Inverted bracket/angle delimiter (`]<]minimax[>[`).
    if (s.starts_with(']') || s.starts_with('>')) && (s.ends_with('[') || s.ends_with('<')) {
        return true;
    }
    // Slash mode switch (`/think`, `/no_think`, `/nothink`).
    if let Some(rest) = s.strip_prefix('/')
        && rest.len() >= 2
        && rest.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
    {
        return true;
    }
    false
}

/// Whether an added token is a control token: special, or shaped like a control/protocol token
/// (`is_control_str`). Safe text never writes one; an added token that is neither (a word, a digit,
/// punctuation or `\n\n` a tokenizer added) stays text, and data writes it as the publisher's
/// tokenizer does.
pub(crate) fn is_control(t: &Added) -> bool {
    t.special || is_control_str(&t.content)
}

/// Whether `s` is a SentencePiece byte-fallback token (`<0x00>`..`<0xFF>`).
fn is_byte_fallback_token(s: &str) -> bool {
    s.len() == 6 && s.starts_with("<0x") && s.ends_with('>') && s.as_bytes()[3..5].iter().all(|b| b.is_ascii_hexdigit())
}

/// Whether `s` is a wrapped control token (`<...>`, `[...]`, `｜...｜`) containing an ASCII letter
/// or digit, and not a byte-fallback token (`<0xNN>`). Used by `text_only` to find un-listed
/// control pieces inside non-ByteLevel `ignore_merges` BPE vocabularies (such as ERNIE 4.5 VL PT's
/// `<think>`).
pub(crate) fn is_wrapped_vocab_control(s: &str) -> bool {
    if s.len() < 3 || is_byte_fallback_token(s) || !s.chars().any(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    (s.starts_with('<') && s.ends_with('>'))
        || (s.starts_with('[') && s.ends_with(']'))
        || (s.starts_with('｜') && s.ends_with('｜'))
}

/// Split a regex on unescaped `|` and return any alternative that is a plain literal (unescaping
/// backslash-escaped characters like `\<` or `\|`, and skipping alternatives with unescaped regex
/// metacharacters).
fn regex_literal_alternatives(pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut valid = true;
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                // Character classes and anchors are not literals.
                Some('d' | 'D' | 'w' | 'W' | 's' | 'S' | 'b' | 'B' | 'p' | 'P' | 'A' | 'Z' | 'z') => {
                    valid = false;
                }
                Some('n') => cur.push('\n'),
                Some('r') => cur.push('\r'),
                Some('t') => cur.push('\t'),
                Some(e) => cur.push(e),
                None => valid = false,
            }
        } else if c == '|' {
            if valid && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
            valid = true;
        } else if ".^$*+?()[]{}".contains(c) {
            valid = false;
        } else if valid {
            cur.push(c);
        }
    }
    if valid && !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The unknown token of a BPE model that needs it for the characters it does not know. With
/// `byte_fallback` it writes those as bytes.
pub(crate) fn kept_unknown(tok: &Tokenizer) -> Option<&str> {
    tok.bpe().filter(|bpe| !bpe.byte_fallback).and_then(|_| tok.unknown())
}

/// Unlisted wrapped control pieces in an `ignore_merges` BPE vocabulary whose pre-tokenizer leaves
/// them whole (such as ERNIE 4.5 VL PT's `<think>` and `</think>` or Xing 4.0's `<_observation>` /
/// `<reserve*>`).
pub(crate) fn unlisted_ignore_merges_controls(tok: &Tokenizer) -> Vec<(u32, String)> {
    if tok.cuts_punctuation() || !tok.bpe().is_some_and(|bpe| bpe.ignore_merges) {
        return vec![];
    }
    let keep_unk = kept_unknown(tok);
    tok.pieces()
        .filter(|(_, piece)| keep_unk != Some(piece) && is_wrapped_vocab_control(piece))
        .map(|(id, piece)| (id, piece.to_string()))
        .collect()
}

/// A tokenizer's added tokens by id, together with control pieces its pre-tokenizer cuts out by
/// name (ERNIE 4.5 VL Thinking's `<think>` and `<tool_call>`).
pub(crate) fn added_with_named(tok: &Tokenizer) -> BTreeMap<u32, Added> {
    let mut added: BTreeMap<u32, Added> = tok.added().iter().map(|t| (t.id, t.clone())).collect();
    let named = tok.cut_patterns().flat_map(|pattern| match pattern {
        Pattern::String(text) => vec![text.clone()],
        Pattern::Regex(source) => regex_literal_alternatives(source),
    });
    for content in named.filter(|piece| is_control_str(piece)) {
        if let Some(id) = tok.model_token_id(&content) {
            added.entry(id).or_insert(Added {
                id,
                content,
                special: true,
                single_word: false,
                lstrip: false,
                rstrip: false,
                normalized: false,
            });
        }
    }
    added
}

/// The control tokens of `enc`'s tokenizer, found once.
pub(crate) fn controls_of(enc: &Encoder) -> std::sync::Arc<Controls> {
    enc.controls
        .get_or_init(|| {
            let added = added_with_named(enc.tok.inner());
            let controls = added.values().filter(|t| is_control(t));
            let mut names: HashMap<u32, String> = controls.map(|t| (t.id, t.content.clone())).collect();
            for (id, piece) in unlisted_ignore_merges_controls(enc.tok.inner()) {
                names.entry(id).or_insert(piece);
            }
            let passes = [false, true]
                .into_iter()
                .filter_map(|normalized| {
                    let of = move |t: &&Added| t.normalized == normalized;
                    Some(Pass {
                        all: Patterns::new(added.values().filter(of))?,
                        words: Patterns::new(added.values().filter(of).filter(|t| !is_control(t))),
                    })
                })
                .collect();
            std::sync::Arc::new(Controls::new(names, passes))
        })
        .clone()
}

/// A reply's `ids` decoded as text that follows other text (after its prompt): decoded after an
/// ordinary token, so a leading space a tokenizer drops at the start of text is kept.
fn reply_piece(enc: &Encoder, ids: &[u32]) -> Result<String, String> {
    Ok(match ["a", "x", "."].iter().find_map(|s| enc.token_id(s)) {
        Some(ctx) => decode_after(enc, Some(ctx), ids),
        None => enc.decode(ids)?,
    })
}

/// A reply's text and where its control tokens are in it (code points from its start, and their
/// text), its stop token last; none when its last id is not one of `stops`.
fn reply_text(
    enc: &Encoder,
    controls: &Controls,
    ids: &[u32],
    stops: &[u32],
) -> Result<Option<(String, Vec<Mark>)>, String> {
    let Some((stop, body)) = ids.split_last().filter(|(id, _)| stops.contains(id)) else {
        return Ok(None);
    };
    // The text, its length in code points, the controls found, and the ids since the last.
    let (mut text, mut n, mut found, mut run) = (String::new(), 0usize, vec![], vec![]);
    let flush = |text: &mut String, n: &mut usize, run: &mut Vec<u32>| -> Result<(), String> {
        let piece = reply_piece(enc, run)?;
        *n += piece.chars().count();
        text.push_str(&piece);
        run.clear();
        Ok(())
    };
    for id in body {
        match controls.get(id) {
            Some(name) => {
                flush(&mut text, &mut n, &mut run)?;
                found.push((n, controls.name(*id).expect("it has a text")));
                text.push_str(name);
                n += name.chars().count();
            }
            None => run.push(*id),
        }
    }
    flush(&mut text, &mut n, &mut run)?;
    // Its stop token, the publisher's own where it writes the turn's end.
    match controls.get(stop) {
        Some(name) => {
            found.push((n, controls.name(*stop).expect("it has a text")));
            text.push_str(name);
        }
        None => text.push_str(&enc.decode(&[*stop])?),
    }
    Ok(Some((text, found)))
}

/// Offsets in the format's text (where a held part is its marker, `raw` code points, one when it
/// says none) as offsets in the parts (a held part one unit).
fn to_units(parts: &[Value], raw: Vec<Mark>) -> Vec<Mark> {
    if parts.iter().all(|p| matches!(p, Value::Str(_))) {
        return raw;
    }
    // (raw start, raw length) of each held part, in order.
    let mut held = vec![];
    let mut r = 0usize;
    for p in parts {
        match p {
            Value::Str(s) => r += s.chars().count(),
            Value::Map(m) => {
                let n = match m.read().get("raw") {
                    Some(Value::Int(n)) if *n > 0 => *n as usize,
                    _ => 1,
                };
                held.push((r, n));
                r += n;
            }
            _ => {
                held.push((r, 1));
                r += 1;
            }
        }
    }
    // One pass over both, in order: each offset shifted by the held parts before it; one inside a
    // marker (its placeholder) is the held part's, not text.
    let (mut h, mut shift, mut out) = (0usize, 0usize, vec![]);
    for (at, s) in raw {
        while h < held.len() && held[h].0 + held[h].1 <= at {
            shift += held[h].1 - 1;
            h += 1;
        }
        if h < held.len() && held[h].0 <= at {
            continue;
        }
        out.push((at - shift, s));
    }
    out
}

/// A reply to check: where its prompt ended (`len`, `digest`, as `check` gave them; none for a reply
/// that recorded none), its ids, and the stop tokens that may end it.
#[derive(Clone)]
struct Reply {
    at: Option<(usize, Rc<str>)>,
    ids: Rc<[u32]>,
    stops: Rc<[u32]>,
    /// Tokens a kept reply may not hold (the model's media placeholders: a kept one would reach
    /// the model with no file).
    refuse: Rc<[u32]>,
}

impl Reply {
    /// Whether the two say the same but for where their prompts ended.
    fn same_ids(&self, other: &Reply) -> bool {
        let same = |a: &Rc<[u32]>, b: &Rc<[u32]>| Rc::ptr_eq(a, b) || a == b;
        same(&self.ids, &other.ids) && same(&self.stops, &other.stops) && same(&self.refuse, &other.refuse)
    }
}

fn ids_of(v: Option<&Value>) -> Rc<[u32]> {
    let Some(v) = v else { return Rc::from([]) };
    if let Some(run) = crate::interp::token_run(v) {
        return run.clone();
    }
    match v {
        Value::List(l) => l
            .read()
            .iter()
            .filter_map(|x| match x {
                Value::Int(n) if *n >= 0 => Some(*n as u32),
                _ => None,
            })
            .collect(),
        _ => Rc::from([]),
    }
}

fn reply_of(v: &Value) -> Result<Reply, String> {
    let Value::Map(m) = v else {
        return Err("publisherCheck: each reply is {len, digest, ids, stops, refuse} or {}".into());
    };
    let m = m.read();
    let len = match m.get("len") {
        Some(Value::Int(n)) if *n >= 0 => Some(*n as usize),
        Some(Value::Float(f)) if *f >= 0.0 && f.fract() == 0.0 => Some(*f as usize),
        _ => None,
    };
    let digest = match m.get("digest") {
        Some(Value::Str(s)) => Some(s.to_rc()),
        _ => None,
    };
    Ok(Reply {
        at: len.zip(digest),
        ids: ids_of(m.get("ids")),
        stops: ids_of(m.get("stops")),
        refuse: ids_of(m.get("refuse")),
    })
}

/// A walk over a prompt's parts: where it stands, hashing what it passes.
struct Walk<'a> {
    cx: &'a Cx<'a>,
    parts: &'a [Value],
    /// The control tokens, in order, and the next not yet passed.
    marks: &'a [Mark],
    mark: usize,
    /// Code points left in the current text part, once counted.
    left_in_part: Option<usize>,

    part: usize,
    byte: usize,
    pos: usize,
    hasher: Sha256,
}

impl<'a> Walk<'a> {
    /// A walk from the start of `parts`, with their control tokens (`marks`, in order).
    fn new(cx: &'a Cx<'a>, parts: &'a [Value], marks: &'a [Mark]) -> Self {
        Walk {
            cx,
            parts,
            marks,
            mark: 0,
            left_in_part: None,
            part: 0,
            byte: 0,
            pos: 0,
            hasher: Sha256::new(),
        }
    }
    /// Pass `n` units, hashing them; false when the parts end first.
    fn advance(&mut self, n: usize) -> Result<bool, String> {
        let mut left = n;
        while left > 0 {
            let Some(p) = self.parts.get(self.part) else {
                return Ok(false);
            };
            // A control token that starts here: marked before its text.
            while self.mark < self.marks.len() && self.marks[self.mark].0 <= self.pos {
                if self.marks[self.mark].0 == self.pos {
                    self.hasher.update([0xFF, 0x01]);
                    self.hasher.update(self.marks[self.mark].1.as_bytes());
                    self.hasher.update([0xFF]);
                }
                self.mark += 1;
            }
            // Text up to the next control token.
            let until = self
                .marks
                .get(self.mark)
                .map_or(left, |(at, _)| left.min(at - self.pos));
            match p {
                Value::Str(s) => {
                    let rest = &s[self.byte..];
                    // The whole rest of the part when it ends first (counted fast), else up to
                    // the `until`th code point.
                    let all = *self.left_in_part.get_or_insert_with(|| rest.chars().count());
                    let (taken, end) = if all <= until {
                        (all, rest.len())
                    } else {
                        (until, char_start(rest, until))
                    };
                    self.hasher.update(&rest.as_bytes()[..end]);
                    self.byte += end;
                    self.pos += taken;
                    left -= taken;
                    self.left_in_part = Some(all - taken);
                    if self.byte >= s.len() {
                        self.part += 1;
                        self.byte = 0;
                        self.left_in_part = None;
                    }
                }
                held => {
                    self.hasher.update(held_bytes(held, self.cx)?);
                    self.pos += 1;
                    left -= 1;
                    self.part += 1;
                    self.byte = 0;
                }
            }
        }
        Ok(true)
    }
}

/// The publisher's control tokens in `parts` (offsets in units): `controls`, the format's own
/// tokens in its text (`laidText`'s `controls`, offsets in its text), or, when it gives none, those its text
/// reads as.
fn marks_of(parts: &[Value], controls: &Value, cx: &Cx) -> Vec<Mark> {
    match controls {
        Value::List(l) => to_units(
            parts,
            l.read()
                .iter()
                .filter_map(|p| match p {
                    Value::List(pair) => {
                        let pair = pair.read();
                        match (pair.first(), pair.get(1)) {
                            (Some(Value::Int(at)), Some(Value::Str(s))) => Some((*at as usize, cx.names.shared(s))),
                            _ => None,
                        }
                    }
                    _ => None,
                })
                .collect(),
        ),
        // A format's text in a program with `"use safe_text"` that gives no tokens is all text.
        _ if cx.safe => vec![],
        _ => {
            let text: String = parts
                .iter()
                .map(|p| match p {
                    Value::Str(s) => s.to_string(),
                    _ => "\u{FFFC}".to_string(),
                })
                .collect();
            cx.names.in_text(&text, None)
        }
    }
}

/// Control tokens as the language has them: a list of `[offset, text]`, each a new one that the app
/// may write to.
pub(crate) fn mark_pairs(marks: &[Mark]) -> Value {
    // The marks of one token share its text, and so do their pairs.
    let mut texts: crate::hash::HashMap<*const u8, Value> = Default::default();
    let pair = |(at, name): &Mark| {
        let text = texts.entry(name.as_ptr()).or_insert_with(|| Value::str(name));
        Value::list(vec![Value::Int(*at as i64), text.clone()])
    };
    Value::list(marks.iter().map(pair).collect())
}

/// Text whose first code point is unit `start` of the prompt, with the control tokens `marks` puts
/// in it written as tokens: a list of its text and the tokens (each a token value), or the text
/// when there are none.
fn with_tokens(s: &str, start: usize, marks: &[Mark], cx: &Cx) -> Value {
    let from = marks.partition_point(|(at, _)| *at < start);
    let end = start + s.chars().count();
    let to = marks.partition_point(|(at, _)| *at < end);
    if from == to {
        return Value::str(s);
    }
    // One pass over the text: the byte where each mark starts, and where it ends.
    // (Marks are in order: the same unit may be asked twice, where one token ends at the next.)
    let mut chars = s.char_indices().map(|(b, _)| b).chain([s.len()]).enumerate();
    let mut last = (0usize, 0usize);
    let mut byte_at = |unit: usize| {
        if unit != last.0 {
            last = chars.find(|(u, _)| *u == unit).unwrap_or((unit, s.len()));
        }
        last.1
    };
    let (mut items, mut byte) = (vec![], 0usize);
    for (unit, name) in &marks[from..to] {
        let Some(&id) = cx.names.by_text.get(&**name) else {
            continue;
        };
        let (b0, b1) = (byte_at(unit - start), byte_at(unit - start + name.chars().count()));
        if b0 > byte {
            items.push(Value::str(&s[byte..b0]));
        }
        items.push(Value::Frag(Rc::new(vec![Item::Tok(id)])));
        byte = b1;
    }
    if byte < s.len() {
        items.push(Value::str(&s[byte..]));
    }
    Value::list(items)
}

/// A format's pieces (`[text, data]` pairs, `J.join`'s) as the control tokens its own pieces
/// hold: offsets in code points over their text, as `laidText` gives them; a message's text has
/// none.
pub(crate) fn piece_controls(pieces: &[Value], enc: &Encoder) -> Vec<Mark> {
    // The tokenizer reads the whole text (a token may start in data and take a control's text);
    // the control tokens it reads are those wholly in the format's own pieces.
    let mut cap = 0usize;
    for p in pieces {
        if let Value::List(pair) = p
            && let Some(Value::Str(s)) = pair.read().first()
        {
            cap += s.len();
        }
    }
    let (mut text, mut own) = (String::with_capacity(cap), Vec::new());
    for p in pieces {
        let Value::List(pair) = p else { continue };
        let pair = pair.read();
        let Some(Value::Str(s)) = pair.first() else { continue };
        // (A piece is the format's own only when it says so: data may carry a tag.)
        if matches!(pair.get(1), Some(Value::Bool(false))) {
            own.push(text.len()..text.len() + s.len());
        }
        text.push_str(s);
    }
    controls_of(enc).in_text(&text, Some(&own))
}

#[derive(Clone)]
struct WalkCheckpoint {
    pos: usize,
    part: usize,
    byte: usize,
    mark: usize,
    hasher: Sha256,
    hex: Rc<str>,
}

impl WalkCheckpoint {
    fn at(walk: &Walk) -> Self {
        WalkCheckpoint {
            pos: walk.pos,
            part: walk.part,
            byte: walk.byte,
            mark: walk.mark,
            hasher: walk.hasher.clone(),
            hex: hex(&walk.hasher).into(),
        }
    }

    /// Where a walk from the start stands at its place in `parts`: at a text part's end, before
    /// the next part.
    fn stands(&self, parts: &[Value]) -> (usize, usize) {
        let ended = self.byte > 0 && matches!(&parts[self.part], Value::Str(s) if s.len() == self.byte);
        if ended {
            (self.part + 1, 0)
        } else {
            (self.part, self.byte)
        }
    }
}

/// How far a text was scanned for control tokens (`Controls::settled`), in bytes and in code points.
#[derive(Clone, Copy, Debug, Default)]
struct Scanned {
    byte: usize,
    unit: usize,
    /// Whether a token of the first pass ends there.
    after_raw: bool,
}

/// What a scan of a text for added tokens found (`Controls::added`).
struct Found {
    /// The byte offset, byte length and id of each, in order.
    tokens: Vec<(usize, usize, u32)>,
    /// What each pass came upon, in order: where it starts and ends, and whether it was read. One
    /// that was not is part of a word, and nothing inside it is read either.
    tried: Vec<Vec<(usize, usize, bool)>>,
}

/// A part of the last prompt.
enum Kept {
    /// Text, or a held value as it was: nothing can write to it.
    Same(Value),
    /// What a value that may be written to since read as (`held_bytes`).
    Read(Vec<u8>),
}

impl Kept {
    fn of(part: &Value, cx: &Cx) -> Result<Kept, String> {
        use crate::heap::is_frozen_value;
        Ok(match part {
            part if is_frozen_value(part) => Kept::Same(part.clone()),
            // A new object around frozen content: the object may change, a copy of it does not.
            Value::Map(m) if m.read().values().all(is_frozen_value) => Kept::Same(Value::map(m.read().clone())),
            part => Kept::Read(held_bytes(part, cx)?),
        })
    }

    /// Whether a part of the next prompt reads the same as this one did.
    fn holds(&self, part: &Value, cx: &Cx) -> bool {
        match (self, part) {
            (Kept::Same(kept), part) => part_same(kept, part),
            (Kept::Read(_), Value::Str(_)) => false,
            (Kept::Read(bytes), part) => held_bytes(part, cx).is_ok_and(|now| now == *bytes),
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Kept::Same(Value::Str(s)) => Some(s),
            _ => None,
        }
    }
}

/// What `check` found last in an agent's renders. Its next prompt mostly starts as this one did, so
/// the walk goes on where they part and only the replies past that are checked.
pub(crate) struct PublisherCache {
    enc_id: String,
    safe: bool,
    window: Option<usize>,
    media: HashMap<(&'static str, bool), Vec<u8>>,
    parts: Vec<Kept>,
    /// Of a prompt of one text whose control tokens nothing listed: how far it was scanned for them.
    scanned: Option<Scanned>,
    marks: Vec<Mark>,
    checkpoints: Vec<WalkCheckpoint>,
    replies: Vec<Checked>,
}

/// A reply as it was checked.
struct Checked {
    reply: Reply,
    /// What it wrote, once asked (`Wrote::of`).
    text: Option<Option<Rc<Wrote>>>,
    span: Option<ReplySpan>,
}

/// A reply's text, its length in code points, and its control tokens.
struct Wrote {
    text: String,
    chars: usize,
    marks: Vec<Mark>,
}

impl Wrote {
    /// None when a publisher cannot write the reply as generated: it does not end as a reply does,
    /// or holds a token it may not.
    fn of(reply: &Reply, cx: &Cx) -> Result<Option<Rc<Wrote>>, String> {
        if reply.ids.iter().any(|id| reply.refuse.contains(id)) {
            return Ok(None);
        }
        let read = reply_text(cx.enc, &cx.names, &reply.ids, &reply.stops)?;
        Ok(read.map(|(text, marks)| {
            Rc::new(Wrote {
                chars: text.chars().count(),
                text,
                marks,
            })
        }))
    }
}

/// Where the prompt writes a reply as generated: from unit `len`, for `chars` units, in one part
/// from byte `from` to `to`.
#[derive(Clone, Copy)]
struct ReplySpan {
    len: usize,
    chars: usize,
    part: usize,
    from: usize,
    to: usize,
}

/// Whether a part reads the same as one that was kept. (The chat app wraps held content in a new
/// object in every render; the content is the conversation's own, which stays.)
fn part_same(kept: &Value, part: &Value) -> bool {
    let (a, b) = (kept, part);
    match (a, b) {
        (Value::Map(x), Value::Map(y)) if !Rc::ptr_eq(x, y) => {
            let (x, y) = (x.read(), y.read());
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|((name, v), (other, w))| name == other && crate::memo::same(v, w))
        }
        _ => crate::memo::same(a, b),
    }
}

/// How much of the last prompt the next one starts with.
struct Shared {
    /// Whole parts, then bytes of the text part after them.
    parts: usize,
    bytes: usize,
    marks: usize,
}

impl Shared {
    fn of(last: &PublisherCache, parts: &[Value], marks: &[Mark], cx: &Cx) -> Self {
        let whole = last
            .parts
            .iter()
            .zip(parts)
            .take_while(|(kept, part)| kept.holds(part, cx))
            .count();
        let bytes = match (last.parts.get(whole).and_then(Kept::text), parts.get(whole)) {
            (Some(a), Some(Value::Str(b))) => crate::emit::shared(a.as_bytes(), b.as_bytes()),
            _ => 0,
        };
        Shared {
            parts: whole,
            bytes,
            marks: last.marks.iter().zip(marks).take_while(|(a, b)| a == b).count(),
        }
    }

    /// Whether the last prompt up to `cp` is in it. (`marks`: the next prompt's.)
    fn holds(&self, cp: &WalkCheckpoint, marks: &[Mark]) -> bool {
        let text = cp.part < self.parts || (cp.part == self.parts && cp.byte <= self.bytes);
        text && cp.mark <= self.marks && marks.get(cp.mark).is_none_or(|(at, _)| *at >= cp.pos)
    }
}

/// The control tokens a prompt's one text reads as, and how far it was scanned for them. A text that
/// begins with the last prompt's is scanned on from where that one was.
fn scan(text: &str, last: Option<&PublisherCache>, cx: &Cx) -> (Vec<Mark>, Scanned) {
    let on = last.and_then(|last| {
        let from = last.scanned?;
        let before = last.parts.first()?.text()?;
        text.as_bytes().starts_with(before.as_bytes()).then(|| {
            let kept = last.marks.partition_point(|(at, _)| *at < from.unit);
            (from, last.marks[..kept].to_vec())
        })
    });
    let (from, mut marks) = on.unwrap_or_default();
    let found = cx.names.added(text, None, from);
    cx.names.mark(text, &found.tokens, from, &mut marks);
    (marks, cx.names.settled(text, &found, from))
}

static VERIFY_PUBLISHER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// The publisher's prompt checked against its past replies, in one walk over its parts:
/// `{len, digest}`, the prompt's length (code points, a held part one) and digest, with its
/// control tokens where they are (`controls`, the format's own tokens in its text from
/// `laidText` or `pieceControls`, or `null` for those its text reads as: none in a safe program),
/// which a reply records; `kept`, the replies written as generated; and, with `splice`, `parts`: the parts with each kept reply's span as
/// `{reply: i}`. A reply is written as generated when its recorded prompt is the start of the
/// prompt now (by its digest) and the prompt continues there with its text, its control tokens
/// where the publisher writes them, and its stop token. The replies kept are those after the last
/// that is not (a reply with no recorded prompt is not), so a fold that rewrote earlier history,
/// or an older reply, costs only the replies before it.
pub(crate) fn check(
    parts: &[Value],
    controls: &Value,
    replies: &[Value],
    splice: bool,
    cx: &Cx,
    cache_slot: Option<&mut Option<PublisherCache>>,
) -> Result<Value, String> {
    let enc = cx.enc;
    let given = replies;
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    let keep = cache_slot.is_some();
    let mut none = None;
    let slot = cache_slot.unwrap_or(&mut none);
    let last = slot
        .take()
        .filter(|last| last.enc_id == enc.identity && last.safe == cx.safe && !last.checkpoints.is_empty());
    let (publisher, scanned) = match parts {
        [Value::Str(text)] if !cx.safe && !matches!(controls, Value::List(_)) => {
            let (marks, scanned) = scan(text, last.as_ref(), cx);
            (marks, Some(scanned))
        }
        _ => (marks_of(parts, controls, cx), None),
    };
    // The walk: the digest and where it stands at each length a reply recorded, then at the end.
    // It goes on from the last place in the last prompt that this one starts with, too.
    let mut lens: Vec<usize> = replies
        .iter()
        .filter_map(|r| r.at.as_ref().map(|(len, _)| *len))
        .collect();
    lens.sort_unstable();
    lens.dedup();
    let (mut checkpoints, mut checked) = match last {
        Some(last) if last.window == cx.window && last.media == cx.media => {
            let shared = Shared::of(&last, parts, &publisher, cx);
            let mut checkpoints = last.checkpoints;
            checkpoints.truncate(checkpoints.partition_point(|cp| shared.holds(cp, &publisher)));
            // A length asked for before that must have been stopped at: the walk goes on before the
            // first that was not.
            let end = checkpoints.last().map_or(0, |cp| cp.pos);
            let missed = lens
                .iter()
                .take_while(|len| **len <= end)
                .find(|len| checkpoints.binary_search_by_key(*len, |cp| cp.pos).is_err());
            if let Some(len) = missed {
                checkpoints.truncate(checkpoints.partition_point(|cp| cp.pos < *len));
            }
            (checkpoints, last.replies)
        }
        // What a reply wrote does not depend on the window or the media.
        Some(last) => (vec![], last.replies),
        None => (vec![], vec![]),
    };
    let mut walk = Walk::new(cx, parts, &publisher);
    if let Some(cp) = checkpoints.last() {
        (walk.pos, walk.part, walk.byte, walk.mark) = (cp.pos, cp.part, cp.byte, cp.mark);
        walk.hasher = cp.hasher.clone();
    }
    // Every length asked for up to here has been stopped at.
    let resumed = checkpoints.last().map(|cp| cp.pos);
    for &len in lens.iter().skip_while(|len| resumed.is_some_and(|pos| **len <= pos)) {
        if !walk.advance(len - walk.pos)? {
            break;
        }
        checkpoints.push(WalkCheckpoint::at(&walk));
    }
    let total: usize = if walk.part < parts.len() {
        let mut tail = 0usize;
        if let Value::Str(s) = &parts[walk.part] {
            tail += s[walk.byte..].chars().count();
        } else {
            tail += 1;
        }
        for p in &parts[walk.part + 1..] {
            tail += match p {
                Value::Str(s) => s.chars().count(),
                _ => 1,
            };
        }
        walk.pos + tail
    } else {
        walk.pos
    };
    if total > walk.pos {
        walk.advance(total - walk.pos)?;
    }
    let mut end = WalkCheckpoint::at(&walk);
    let digest = end.hex.clone();
    if checkpoints.last().is_none_or(|c| c.pos < walk.pos) {
        // When the walk ended right at the end of a trailing string part, normalize `(part = len, byte = 0)`
        // to `(part = len - 1, byte = last_str.len())` so an append to that string matches on the next turn!
        // Empty texts at the end hold nothing of it: the prompt ends where its last unit does.
        if end.byte == 0 && end.part == parts.len() {
            while end.part > 0 && matches!(&parts[end.part - 1], Value::Str(s) if s.is_empty()) {
                end.part -= 1;
            }
            if end.part > 0
                && let Value::Str(last) = &parts[end.part - 1]
            {
                (end.part, end.byte) = (end.part - 1, last.len());
            }
        }
        checkpoints.push(end);
    }
    // Each reply, where its span is. The replies checked last come in the same order (a fold drops
    // the first of them), and one before the place the walk went on from stands where it did.
    let mut from = 0;
    let mut results: Vec<Checked> = Vec::with_capacity(replies.len());
    for reply in replies {
        let before = checked[from..].iter().position(|c| c.reply.same_ids(&reply)).map(|i| {
            from += i + 1;
            &mut checked[from - 1]
        });
        let mut text = before.as_ref().and_then(|before| before.text.clone());
        let stands = before
            .filter(|before| before.reply.at == reply.at)
            .and_then(|before| before.span)
            .filter(|span| resumed.is_some_and(|pos| span.len + span.chars <= pos));
        // The place its prompt ended at, if this prompt starts with that one.
        let place = reply
            .at
            .as_ref()
            .filter(|_| stands.is_none())
            .and_then(|(len, digest)| {
                let cp = &checkpoints[checkpoints.binary_search_by_key(len, |cp| cp.pos).ok()?];
                (cp.hex == *digest).then_some(cp)
            });
        let span = match place {
            None => stands,
            Some(cp) => {
                let wrote = match &text {
                    Some(wrote) => wrote.clone(),
                    None => text.insert(Wrote::of(&reply, cx)?).clone(),
                };
                wrote.and_then(|wrote| {
                    let (part, byte) = cp.stands(parts);
                    let here = match parts.get(part) {
                        Some(Value::Str(s)) => &s[byte..],
                        _ => "",
                    };
                    let first = publisher.partition_point(|(at, _)| *at < cp.pos);
                    let theirs = publisher[first..]
                        .iter()
                        .take_while(|(at, _)| *at < cp.pos + wrote.chars)
                        .map(|(at, s)| (at - cp.pos, s));
                    (here.starts_with(wrote.text.as_str()) && theirs.eq(wrote.marks.iter().map(|(at, s)| (*at, s))))
                        .then_some(ReplySpan {
                            len: cp.pos,
                            chars: wrote.chars,
                            part,
                            from: byte,
                            to: byte + wrote.text.len(),
                        })
                })
            }
        };
        results.push(Checked { reply, text, span });
    }
    // The kept replies: those after the last that is not, each after the one before.
    let mut first = results.iter().rposition(|r| r.span.is_none()).map_or(0, |i| i + 1);
    let mut end = 0usize;
    for (i, span) in results
        .iter()
        .enumerate()
        .skip(first)
        .filter_map(|(i, r)| Some((i, r.span?)))
    {
        if span.len < end {
            first = i;
        }
        end = span.len + span.chars;
    }
    let mut m = Map::default();
    m.insert(Rc::from("len"), Value::Int(total as i64));
    m.insert(Rc::from("digest"), Value::Str(digest.into()));
    m.insert(
        Rc::from("kept"),
        Value::list((first..results.len()).map(|i| Value::Int(i as i64)).collect()),
    );
    if splice {
        // The parts cut around each kept reply's span (its text is in one text part). In a safe
        // program given the format's control tokens, each piece of text is written with them as
        // token values (`with_tokens`), the rest as text.
        let tokens = cx.safe && matches!(controls, Value::List(_));
        // The unit each part starts at.
        let mut starts = vec![0usize; parts.len()];
        for k in 1..parts.len() {
            starts[k] = starts[k - 1]
                + match &parts[k - 1] {
                    Value::Str(s) => s.chars().count(),
                    _ => 1,
                };
        }
        // Part `k` from byte `from`, which is unit `unit`, to byte `to`.
        let text = |k: usize, (unit, from): (usize, usize), to: usize| -> Option<Value> {
            let Value::Str(s) = &parts[k] else { return None };
            debug_assert_eq!(
                unit,
                starts[k] + s[..from].chars().count(),
                "a piece starts at another unit"
            );
            (to > from).then(|| {
                if tokens {
                    with_tokens(&s[from..to], unit, &publisher, cx)
                } else {
                    Value::str(&s[from..to])
                }
            })
        };
        // (A part left whole keeps its place, empty or not: a caller indexes the parts.)
        let whole = |k: usize, (unit, from): (usize, usize)| match &parts[k] {
            Value::Str(s) if from == 0 && s.is_empty() => Some(parts[k].clone()),
            Value::Str(s) => text(k, (unit, from), s.len()),
            p => Some(p.clone()),
        };
        let (mut out, mut part, mut at) = (vec![], 0usize, (0usize, 0usize));
        for (i, span) in results
            .iter()
            .enumerate()
            .skip(first)
            .filter_map(|(i, r)| Some((i, r.span?)))
        {
            if span.part > part {
                out.extend(whole(part, at));
                out.extend((part + 1..span.part).filter_map(|k| whole(k, (starts[k], 0))));
                at = (starts[span.part], 0);
            }
            out.extend(text(span.part, at, span.from));
            let mut r = Map::default();
            r.insert(Rc::from("reply"), Value::Int(i as i64));
            out.push(Value::map(r));
            (part, at) = (span.part, (span.len + span.chars, span.to));
        }
        if part < parts.len() {
            out.extend(whole(part, at));
            out.extend((part + 1..parts.len()).filter_map(|k| whole(k, (starts[k], 0))));
        }
        m.insert(Rc::from("parts"), Value::list(out));
    }
    if keep {
        *slot = Some(PublisherCache {
            enc_id: enc.identity.clone(),
            safe: cx.safe,
            window: cx.window,
            media: cx.media.clone(),
            parts: parts.iter().map(|part| Kept::of(part, cx)).collect::<Result<_, _>>()?,
            scanned,
            marks: publisher,
            checkpoints,
            replies: results,
        });
    }
    let found = Value::map(m);
    let verify = || std::env::var_os("AFFORDANCE_RENDER_VERIFY").is_some();
    if keep && *VERIFY_PUBLISHER.get_or_init(verify) {
        let whole = check(parts, controls, given, splice, cx, None)?;
        assert_eq!(
            found.to_wire(),
            whole.to_wire(),
            "a publisher check that went on from the last one differs from the whole one"
        );
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::random::{Rng, encoder_of, merging_encoder, text};
    use crate::emit::{Graded, Size, Step};
    use crate::fit::{Clip, Drop};

    /// A turn of a conversation: what its publisher writes before the reply, and the reply.
    struct Turn {
        before: Vec<Value>,
        ids: Rc<[u32]>,
        /// The prompt it answered, as `check` gave it.
        prompt: Option<(Value, Value)>,
        /// The publisher writes something else for it.
        rewritten: bool,
    }

    /// A prompt's parts: text joined to the text before it, a held value a part of its own.
    fn join(parts: &mut Vec<Value>, more: &[Value]) {
        for part in more {
            match (parts.last_mut(), part) {
                (Some(Value::Str(last)), Value::Str(s)) => *last = format!("{}{}", &**last, &**s).as_str().into(),
                _ => parts.push(part.clone()),
            }
        }
    }

    /// A part that is no text: a picture, or content that was held back from the format's text.
    fn held(r: &mut Rng) -> Value {
        let (raw, text) = (1 + r.next(3), text(r));
        let content = match r.next(4) {
            0 => return Value::from_json(&serde_json::json!({"type": "image", "raw": raw, "src": r.next(3)})),
            1 => Value::Frag(Rc::new(vec![Item::Text(text), Item::Tok(274)])),
            kind => {
                let parts = Value::from_json(&serde_json::json!([{"type": "text", "text": &*text}]));
                if kind == 2 {
                    crate::value::freeze(&parts);
                }
                parts
            }
        };
        let fields = [("held", content), ("raw", Value::Int(raw as i64))];
        Value::map(fields.into_iter().map(|(name, v)| (name.into(), v)).collect())
    }

    /// Every part that is no text in an object of its own, as each render makes them.
    fn wrap_again(parts: &mut [Value]) {
        for part in parts {
            if let Value::Map(m) = part {
                let again = Value::map(m.read().clone());
                *part = again;
            }
        }
    }

    /// Adds to the held content that can still change, as a program may between two renders.
    fn change_held(parts: &[Value]) {
        for part in parts {
            if let Value::Map(m) = part
                && let Some(Value::List(content)) = m.read().get("held")
                && let Ok(mut content) = content.write()
            {
                content.push(Value::Int(1));
            }
        }
    }

    fn before(r: &mut Rng) -> Vec<Value> {
        let mut parts = vec![Value::str("<|im_start|>user\n"), Value::str(&text(r))];
        if r.next(4) == 0 {
            parts.extend([held(r), Value::str(&text(r))]);
        }
        parts
    }

    /// A tokenizer of single characters whose added tokens hold one another's text: `abc` and `cd`
    /// are found only between characters that are part of no word, and `bc` and `d ` anywhere.
    /// Those `after` normalizing are looked for in what the others leave.
    fn overlapping(after: &[&str]) -> Encoder {
        let vocab: serde_json::Map<_, _> = "abcdx .".chars().map(|c| (c.to_string(), 0.into())).collect();
        let vocab: serde_json::Map<_, _> = vocab
            .into_iter()
            .zip(0..)
            .map(|((c, _), id)| (c, serde_json::json!(id)))
            .collect();
        let added = [("abc", true), ("bc", false), ("cd", true), ("d ", false)];
        let added: Vec<_> = added
            .iter()
            .zip(7..)
            .map(|((content, single_word), id)| {
                serde_json::json!({"id": id, "content": content, "single_word": single_word, "lstrip": false,
                    "rstrip": false, "normalized": after.contains(content), "special": true})
            })
            .collect();
        encoder_of(&serde_json::json!({
            "added_tokens": added,
            "normalizer": {"type": "NFC"},
            "model": {"type": "BPE", "vocab": vocab, "merges": []},
        }))
    }

    /// The control tokens the tokenizer itself reads in a text, and where.
    fn read_by_tokenizer(enc: &Encoder, text: &str) -> Vec<(usize, String)> {
        let (ids, places) = enc.encode_run_offsets_safe(text, true, false);
        let controls = controls_of(enc);
        let read = ids.iter().zip(places);
        read.filter_map(|(id, (start, _))| Some((start, controls.get(id)?.to_string())))
            .collect()
    }

    #[test]
    fn a_token_inside_a_word_hides_the_tokens_inside_it() {
        let enc = overlapping(&[]);
        for (text, tokens) in [
            ("abc", vec![(0, "abc")]),
            ("x abc", vec![(2, "abc")]),
            ("xabc", vec![]),
            ("xabcbc", vec![(4, "bc")]),
            ("xbc", vec![(1, "bc")]),
            ("abcd ", vec![(3, "d ")]),
        ] {
            let tokens: Vec<_> = tokens.into_iter().map(|(at, token)| (at, token.to_string())).collect();
            assert_eq!(read_by_tokenizer(&enc, text), tokens, "the tokenizer, {text:?}");
            let marks = controls_of(&enc).in_text(text, None);
            let marks: Vec<_> = marks.into_iter().map(|(at, token)| (at, token.to_string())).collect();
            assert_eq!(marks, tokens, "the publisher check, {text:?}");
        }
    }

    #[test]
    fn a_text_has_the_tokens_the_tokenizer_reads_in_it_however_often_it_grows() {
        let mut read = 0;
        for after in [
            &[][..],
            &["abc"],
            &["bc", "d "],
            &["abc", "cd"],
            &["abc", "bc", "cd", "d "],
        ] {
            let enc = overlapping(after);
            let controls = controls_of(&enc);
            for seed in 1..4000 {
                let mut r = Rng::new(seed);
                let (mut text, mut from) = (String::new(), Scanned::default());
                let mut kept: Vec<Mark> = vec![];
                for _ in 0..6 {
                    let more = |r: &mut Rng| r.of(&["a", "b", "c", "d", "abc", "bc", "cd", "d ", " ", "x", "."]);
                    (0..r.next(8)).for_each(|_| text.push_str(more(&mut r)));
                    let tokens = read_by_tokenizer(&enc, &text);
                    let said = |marks: &[Mark]| -> Vec<(usize, String)> {
                        marks.iter().map(|(at, token)| (*at, token.to_string())).collect()
                    };
                    let case = format!("seed {seed}, {after:?} after normalizing, {text:?}");
                    assert_eq!(said(&controls.in_text(&text, None)), tokens, "whole: {case}");
                    // What the last scan settled is not read again.
                    kept.retain(|(at, _)| *at < from.unit);
                    let found = controls.added(&text, None, from);
                    controls.mark(&text, &found.tokens, from, &mut kept);
                    assert_eq!(said(&kept), tokens, "from {from:?}: {case}");
                    from = controls.settled(&text, &found, from);
                    // An agent's prompt has them too.
                    let mut cache = crate::emit::RunCache::new(true);
                    let mut live = crate::emit::Live::new(&enc, &mut cache);
                    crate::emit::Out::text(&mut live, &text);
                    assert_eq!(
                        live.finish().unwrap().0,
                        enc.encode_run(&text, true, false),
                        "laid out: {case}"
                    );
                    read += tokens.len();
                }
            }
        }
        assert!(read > 100_000, "{read} tokens were read");
    }

    #[test]
    fn a_check_that_goes_on_from_the_last_finds_what_the_whole_one_does() {
        let enc = merging_encoder();
        let (mut kept, mut not_kept) = (0, 0);
        for seed in 1..600 {
            let mut r = Rng::new(seed);
            let (safe, splice, given) = (r.next(2) == 0, r.next(2) == 0, r.next(2) == 0);
            let mut last = None;
            let mut turns: Vec<Turn> = vec![];
            for step in 0..14 {
                let cx = Cx::new(&enc, safe, (r.next(20) == 0).then_some(500), &[], &[]);
                let mut parts = vec![Value::str("<|im_start|>system")];
                for turn in &turns {
                    join(&mut parts, &turn.before);
                    let (wrote, _) = reply_text(&enc, &cx.names, &turn.ids, &[274]).unwrap().unwrap();
                    join(
                        &mut parts,
                        &[Value::str(if turn.rewritten { "rewritten" } else { &wrote })],
                    );
                }
                let next = before(&mut r);
                join(&mut parts, &next);
                wrap_again(&mut parts);
                // The format's own tokens, when it gives them: here all that its text reads as. (A
                // held part is its marker there, `raw` code points long.)
                let controls = if given {
                    let raw = |p: &Value| match p {
                        Value::Str(s) => s.to_string(),
                        Value::Map(held) => match held.read()["raw"] {
                            Value::Int(raw) => "\u{FFFC}".repeat(raw as usize),
                            _ => unreachable!("it is a number"),
                        },
                        _ => unreachable!("a part is text or an object"),
                    };
                    let whole: String = parts.iter().map(raw).collect();
                    let found = cx.names.in_text(&whole, None).into_iter();
                    // (Now and then one of them is a message's text, not the format's.)
                    let own = found.filter(|_| r.next(200) > 0);
                    Value::list(
                        own.map(|(at, s)| Value::list(vec![Value::Int(at as i64), Value::str(&s)]))
                            .collect(),
                    )
                } else {
                    Value::None
                };
                let replies: Vec<Value> = turns
                    .iter()
                    .map(|turn| {
                        let mut reply = Map::default();
                        // (A reply may say what it answered in one render and not in another.)
                        if let Some((len, digest)) = turn.prompt.as_ref().filter(|_| r.next(8) > 0) {
                            reply.insert("len".into(), len.clone());
                            reply.insert("digest".into(), digest.clone());
                        }
                        let ids = Item::Tokens(turn.ids.clone(), Rc::from([]));
                        reply.insert("ids".into(), Value::Frag(Rc::new(vec![ids])));
                        reply.insert("stops".into(), Value::list(vec![Value::Int(274)]));
                        reply.insert("refuse".into(), Value::list(vec![Value::Int(265)]));
                        Value::map(reply)
                    })
                    .collect();
                let find = |last| {
                    let found = check(&parts, &controls, &replies, splice, &cx, last);
                    found.unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"))
                };
                let (found, whole) = (find(Some(&mut last)), find(None));
                assert_eq!(found.to_wire(), whole.to_wire(), "seed {seed} step {step}");
                let found = found.to_json();
                let these = found["kept"].as_array().unwrap().len();
                (kept, not_kept) = (kept + these, not_kept + replies.len() - these);
                // The model answers; now and then the conversation changes behind the next prompt.
                let mut ids = enc.encode_run(&text(&mut r), false, r.next(2) == 0);
                ids.push(274);
                turns.push(Turn {
                    before: next,
                    ids: ids.into(),
                    prompt: (r.next(12) > 0)
                        .then(|| (Value::from_json(&found["len"]), Value::from_json(&found["digest"]))),
                    rewritten: false,
                });
                let at = r.next(turns.len());
                match r.next(19) {
                    0 => {
                        turns.drain(..at);
                    }
                    1 => turns[at].before = before(&mut r),
                    2 => turns[at].rewritten = !turns[at].rewritten,
                    3 => turns.truncate(at),
                    4 => turns[at].ids = turns[at].ids.to_vec().into(),
                    5 | 6 => last = None,
                    7 => turns.iter().for_each(|turn| change_held(&turn.before)),
                    _ => {}
                }
            }
        }
        assert!(kept > 1000 && not_kept > 1000, "{kept} replies kept, {not_kept} not");
    }

    #[test]
    fn a_control_token_is_found_by_its_id_whatever_the_ids_size() {
        let ids = [0, 63, 64, 1000, BITS - 1, BITS, BITS + 64, u32::MAX];
        for held in [&ids[..], &ids[..4], &ids[5..], &[]] {
            let controls = Controls::new(held.iter().map(|id| (*id, format!("<|{id}|>"))), vec![]);
            let near = ids
                .iter()
                .flat_map(|id| [id.saturating_sub(1), *id, id.saturating_add(1)]);
            for id in near.chain([65, 999, 1 << 20]) {
                let text = held.contains(&id).then(|| format!("<|{id}|>"));
                assert_eq!(controls.contains(&id), text.is_some(), "{id} in {held:?}");
                assert_eq!(controls.get(&id), text.as_deref(), "{id} in {held:?}");
            }
        }
    }

    /// "The same clip digests alike however its fields were written."
    #[test]
    fn a_media_value_is_written_with_its_keys_in_order() {
        let a = serde_json::json!({"ms": 320, "from_end": false});
        let b: serde_json::Value = serde_json::from_str(r#"{"from_end": false, "ms": 320}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        assert_eq!(canonical(&a), r#"{"from_end":false,"ms":320}"#);
    }

    /// "A digest a reply recorded stays the digest of the same prompt": the bytes a span's kind
    /// contributes are fixed, field by field, so a change to them is deliberate.
    #[test]
    fn kind_bytes_are_fixed() {
        let bytes = |k: &SpanKind| {
            let mut out = vec![];
            kind_bytes(k, &mut out);
            out
        };
        assert_eq!(bytes(&SpanKind::Hidden), [1]);
        assert_eq!(bytes(&SpanKind::Label), [2]);
        assert_eq!(bytes(&SpanKind::Affordance), [3]);
        let plain = SpanKind::Box {
            max_tokens: None,
            tok_size: None,
            clip: Clip::End,
            pad: None,
            more: None,
            drop: Drop::None,
            drop_step: None,
            scroll: None,
            graded: None,
        };
        assert_eq!(bytes(&plain), [4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let n = |x: u64| x.to_le_bytes().to_vec();
        let full = SpanKind::Box {
            max_tokens: Some(Size::Tokens(64)),
            tok_size: Some(5),
            clip: Clip::Middle,
            pad: Some(7),
            more: Some(Rc::from("…")),
            drop: Drop::Children,
            drop_step: Some(Step::Percent(2500)),
            scroll: None,
            graded: Some(Rc::new(Graded {
                k: 3,
                s: 1,
                kind: SpanKind::Hidden,
            })),
        };
        let mut want = vec![4, 1];
        want.extend(n(64));
        want.push(1);
        want.extend(n(5));
        want.push(2);
        want.push(1);
        want.extend(n(7));
        want.push(1);
        want.extend(n("…".len() as u64));
        want.extend("…".as_bytes());
        want.push(3);
        want.push(2);
        want.extend(n(2500));
        want.push(0);
        want.push(1);
        want.extend(n(3));
        want.extend(n(1));
        want.push(1);
        assert_eq!(bytes(&full), want);
        // Every other variant of each field, and a scroll offset.
        let action = Rc::new(crate::emit::SpanSpec {
            label: Rc::from("scroll"),
            kind: SpanKind::Affordance,
            meta: Default::default(),
        });
        let rest = |clip, drop, step| {
            bytes(&SpanKind::Box {
                max_tokens: None,
                tok_size: None,
                clip,
                pad: None,
                more: None,
                drop,
                drop_step: Some(step),
                scroll: Some(crate::emit::Scroll {
                    offset: 12,
                    action: action.clone(),
                }),
                graded: None,
            })
        };
        let tail = |clip: u8, drop: u8, step: [u8; 9]| {
            let mut want = vec![4, 0, 0, clip, 0, 0, drop];
            want.extend(step);
            want.push(1);
            want.extend(n(12));
            want.push(0);
            want
        };
        let tokens = |k: u64| {
            let mut s = [1u8; 9];
            s[1..].copy_from_slice(&k.to_le_bytes());
            s
        };
        assert_eq!(rest(Clip::Start, Drop::Start, Step::Tokens(8)), tail(1, 1, tokens(8)));
        assert_eq!(rest(Clip::Elide, Drop::End, Step::Tokens(0)), tail(3, 2, tokens(0)));
        let window = SpanKind::Box {
            max_tokens: Some(Size::Window(5000)),
            tok_size: None,
            clip: Clip::End,
            pad: None,
            more: None,
            drop: Drop::None,
            drop_step: None,
            scroll: None,
            graded: None,
        };
        let mut want = vec![4, 2];
        want.extend(n(5000));
        want.extend([0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bytes(&window), want);
    }
}
