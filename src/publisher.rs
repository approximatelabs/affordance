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
use crate::value::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::rc::Rc;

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
    for (at, len, id) in cx.names.matches(s) {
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
fn write_value(v: &Value, cx: &Cx, out: &mut Vec<u8>) {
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
                write_value(x, cx, out);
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
                return tag(out, b'p', &b);
            }
            // A content part: its text, or its picture's (sound's, video's) source, and how it was
            // laid out (`laid`, from `laidText`).
            if let Some(laid) = m.get("laid") {
                tag(out, b'l', canonical(&laid.to_wire()).as_bytes());
            }
            for key in ["text", "held", "content"] {
                if let Some(x) = m.get(key) {
                    write_value(x, cx, out);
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

/// What a held part contributes to the digest: a byte no UTF-8 text holds, then the digest of
/// what it reads as.
fn held_bytes(v: &Value, cx: &Cx) -> Vec<u8> {
    let mut body = vec![];
    write_value(v, cx, &mut body);
    let mut out = vec![0xFF, 0x00];
    out.extend_from_slice(&Sha256::digest(&body));
    out
}

fn hex(hasher: &Sha256) -> String {
    hasher.clone().finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A tokenizer's control tokens: its added tokens that are `special`, or delimited (`<...>`,
/// `[...]`, `｜...｜`). Other added tokens (a run of newlines, a normalized word) are text. The
/// same set is found in ids and in text.
pub(crate) struct Controls {
    names: HashMap<u32, String>,
    /// Their texts (leftmost-longest), and the id of each.
    ac: Option<aho_corasick::AhoCorasick>,
    ids: Vec<u32>,
}

impl Controls {
    /// The text of control token `id`, if it is one.
    pub(crate) fn get(&self, id: &u32) -> Option<&String> {
        self.names.get(id)
    }
    pub(crate) fn contains(&self, id: &u32) -> bool {
        self.names.contains_key(id)
    }
    /// The control tokens `text` spells (where text that spells one is that token, without
    /// `"use safe_text"`, as the tokenizer matches its added tokens): byte offset, byte length
    /// and id of each.
    fn matches(&self, text: &str) -> Vec<(usize, usize, u32)> {
        let Some(ac) = &self.ac else { return vec![] };
        ac.find_iter(text)
            .map(|m| (m.start(), m.len(), self.ids[m.pattern().as_usize()]))
            .collect()
    }
    /// The control tokens `text` spells, at their offsets in code points, with their text.
    pub(crate) fn in_text(&self, text: &str) -> Vec<(usize, String)> {
        let (mut byte, mut at, mut out) = (0usize, 0usize, vec![]);
        for (start, len, id) in self.matches(text) {
            at += text[byte..start].chars().count();
            out.push((at, self.names[&id].clone()));
            at += text[start..start + len].chars().count();
            byte = start + len;
        }
        out
    }
}

/// The control tokens of `enc`'s tokenizer, found once.
pub(crate) fn controls_of(enc: &Encoder) -> std::sync::Arc<Controls> {
    enc.controls
        .get_or_init(|| {
            let delimited = |s: &str| {
                let wrapped = |a: &str, b: &str| s.len() > a.len() + b.len() && s.starts_with(a) && s.ends_with(b);
                wrapped("<", ">") || wrapped("[", "]") || wrapped("｜", "｜")
            };
            let names: HashMap<u32, String> = enc
                .tok
                .get_added_tokens_decoder()
                .into_iter()
                .filter(|(_, t)| t.special || delimited(&t.content))
                .map(|(id, t)| (id, t.content))
                .collect();
            let mut sorted: Vec<(u32, &String)> = names.iter().map(|(id, t)| (*id, t)).collect();
            sorted.sort();
            let (ids, texts): (Vec<u32>, Vec<&String>) = sorted.into_iter().unzip();
            let ac = aho_corasick::AhoCorasick::builder()
                .match_kind(aho_corasick::MatchKind::LeftmostLongest)
                .build(&texts)
                .ok()
                .filter(|_| !texts.is_empty());
            std::sync::Arc::new(Controls { names, ac, ids })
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
) -> Result<Option<(String, Vec<(usize, String)>)>, String> {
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
                found.push((n, name.clone()));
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
            found.push((n, name.clone()));
            text.push_str(name);
        }
        None => text.push_str(&enc.decode(&[*stop])?),
    }
    Ok(Some((text, found)))
}

/// Offsets in the format's text (where a held part is its marker, `raw` code points, one when it
/// says none) as offsets in the parts (a held part one unit).
fn to_units(parts: &[Value], raw: Vec<(usize, String)>) -> Vec<(usize, String)> {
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
struct Reply {
    at: Option<(usize, String)>,
    ids: Vec<u32>,
    stops: Vec<u32>,
    /// Tokens a kept reply may not hold (the model's media placeholders: a kept one would reach
    /// the model with no file).
    refuse: Vec<u32>,
}

fn ids_of(v: Option<&Value>) -> Vec<u32> {
    let Some(v) = v else { return vec![] };
    if let Some(run) = crate::interp::token_run(v) {
        return run.to_vec();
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
        _ => vec![],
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
        Some(Value::Str(s)) => Some(s.to_string()),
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
    marks: &'a [(usize, String)],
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
    fn new(cx: &'a Cx<'a>, parts: &'a [Value], marks: &'a [(usize, String)]) -> Self {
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
    fn advance(&mut self, n: usize) -> bool {
        let mut left = n;
        while left > 0 {
            let Some(p) = self.parts.get(self.part) else {
                return false;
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
                        (until, rest.char_indices().nth(until).map_or(rest.len(), |(i, _)| i))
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
                    self.hasher.update(held_bytes(held, self.cx));
                    self.pos += 1;
                    left -= 1;
                    self.part += 1;
                    self.byte = 0;
                }
            }
        }
        true
    }
}

/// The publisher's control tokens in `parts` (offsets in units): `controls`, the format's own
/// tokens in its text (`laidText`'s `controls`, offsets in its text), or, when it gives none, those its text
/// reads as.
fn marks_of(parts: &[Value], controls: &Value, cx: &Cx) -> Vec<(usize, String)> {
    match controls {
        Value::List(l) => to_units(
            parts,
            l.read()
                .iter()
                .filter_map(|p| match p {
                    Value::List(pair) => {
                        let pair = pair.read();
                        match (pair.first(), pair.get(1)) {
                            (Some(Value::Int(at)), Some(Value::Str(s))) => Some((*at as usize, s.to_string())),
                            _ => None,
                        }
                    }
                    _ => None,
                })
                .collect(),
        ),
        _ => {
            let text: String = parts
                .iter()
                .map(|p| match p {
                    Value::Str(s) => s.to_string(),
                    _ => "\u{FFFC}".to_string(),
                })
                .collect();
            cx.names.in_text(&text)
        }
    }
}

/// The publisher's prompt checked against its past replies, in one walk over its parts:
/// `{len, digest}`, the prompt's length (code points, a held part one) and digest, with its
/// control tokens where they are (`controls`, the format's own tokens in its text from
/// `laidText`, or `null` for those its text reads as), which a reply records; `kept`, the replies
/// written as generated; and, with `splice`, `parts`: the parts with each kept reply's span as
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
) -> Result<Value, String> {
    let enc = cx.enc;
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    // A format that gives only its text, in a program with `"use safe_text"`: which control tokens
    // its text reads as the format's own and which a message's text spelled is not known, so a
    // kept reply may hold none but its stop token.
    let unsure = cx.safe && !matches!(controls, Value::List(_));
    let publisher = marks_of(parts, controls, cx);
    // The walk: the digest and where it stands at each length a reply recorded, then at the end.
    let mut lens: Vec<usize> = replies
        .iter()
        .filter_map(|r| r.at.as_ref().map(|(len, _)| *len))
        .collect();
    lens.sort_unstable();
    lens.dedup();
    let mut at: HashMap<usize, (String, usize, usize)> = HashMap::new();
    let mut walk = Walk::new(cx, parts, &publisher);
    for len in lens {
        if !walk.advance(len - walk.pos) {
            break;
        }
        at.insert(len, (hex(&walk.hasher), walk.part, walk.byte));
    }
    let total: usize = parts
        .iter()
        .map(|p| match p {
            Value::Str(s) => s.chars().count(),
            _ => 1,
        })
        .sum();
    if total >= walk.pos {
        walk.advance(total - walk.pos);
    }
    // Each reply: where its span is (its part, and the bytes it takes from where its prompt ends).
    let mut spans: Vec<Option<(usize, usize, usize, usize)>> = vec![];
    for r in &replies {
        let span = (|| -> Result<Option<(usize, usize, usize, usize)>, String> {
            let Some((len, digest)) = &r.at else { return Ok(None) };
            if r.ids.iter().any(|id| r.refuse.contains(id)) {
                return Ok(None);
            }
            let Some((found, part, byte)) = at.get(len) else {
                return Ok(None);
            };
            if found != digest {
                return Ok(None);
            }
            let Some((text, own)) = reply_text(enc, &cx.names, &r.ids, &r.stops)? else {
                return Ok(None);
            };
            let here = match parts.get(*part) {
                Some(Value::Str(s)) => &s[*byte..],
                _ => "",
            };
            if !here.starts_with(text.as_str()) {
                return Ok(None);
            }
            // Under `unsure`, no control token but the last (its stop).
            if unsure && r.ids[..r.ids.len() - 1].iter().any(|id| cx.names.contains(id)) {
                return Ok(None);
            }
            let n = text.chars().count();
            let from = publisher.partition_point(|(at, _)| *at < *len);
            let to = publisher.partition_point(|(at, _)| *at < len + n);
            let theirs: Vec<(usize, String)> = publisher[from..to]
                .iter()
                .map(|(at, s)| (at - len, s.clone()))
                .collect();
            if theirs != own {
                return Ok(None);
            }
            Ok(Some((*len, n, *part, *byte + text.len())))
        })()?;
        spans.push(span);
    }
    // The kept replies: those after the last that is not, each after the one before.
    let mut first = spans.iter().rposition(Option::is_none).map_or(0, |i| i + 1);
    let mut end = 0usize;
    for (i, span) in spans.iter().enumerate().skip(first) {
        let (len, n, ..) = span.unwrap();
        if len < end {
            first = i;
        }
        end = len + n;
    }
    let kept: Vec<usize> = (first..spans.len()).collect();
    let mut m = Map::default();
    m.insert(Rc::from("len"), Value::Int(total as i64));
    m.insert(Rc::from("digest"), Value::str(&hex(&walk.hasher)));
    m.insert(
        Rc::from("kept"),
        Value::list(kept.iter().map(|i| Value::Int(*i as i64)).collect()),
    );
    if splice {
        // The parts cut around each kept reply's span (its text is in one text part).
        let (mut out, mut part, mut byte) = (vec![], 0usize, 0usize);
        for i in &kept {
            let (len, _, at_part, end) = spans[*i].unwrap();
            let start = at[&len].2;
            out.extend(parts[part..at_part].iter().enumerate().filter_map(|(k, p)| match p {
                Value::Str(s) if k == 0 && byte > 0 => (byte < s.len()).then(|| Value::str(&s[byte..])),
                p => Some(p.clone()),
            }));
            let Value::Str(s) = &parts[at_part] else { unreachable!() };
            let from = if at_part == part { byte } else { 0 };
            if start > from {
                out.push(Value::str(&s[from..start]));
            }
            let mut r = Map::default();
            r.insert(Rc::from("reply"), Value::Int(*i as i64));
            out.push(Value::map(r));
            (part, byte) = (at_part, end);
        }
        out.extend(parts[part..].iter().enumerate().filter_map(|(k, p)| match p {
            Value::Str(s) if k == 0 && byte > 0 => (byte < s.len()).then(|| Value::str(&s[byte..])),
            p => Some(p.clone()),
        }));
        m.insert(Rc::from("parts"), Value::list(out));
    }
    Ok(Value::map(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::{Graded, Size, Step};
    use crate::fit::{Clip, Drop};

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
            meta: serde_json::Value::Null,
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
