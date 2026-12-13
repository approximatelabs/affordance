//! Past replies checked against one render of the conversation (`views/template_apps/input.tsx`,
//! `publisherState`; design: the per-turn formats note).
//!
//! A registered model's chat app writes a past reply the way the model's publisher writes one,
//! unless the publisher writes it exactly as the model generated it: then the reply's own tokens
//! are kept, and the prompt extends the last one. When the app renders a prompt it records the
//! publisher prompt's length and digest (`digest`); a later render checks every reply at once
//! (`replies`): the publisher's writing of the conversation now must start, at each reply, with the
//! very prompt that reply answered, and continue with the reply's text, its control tokens where
//! the publisher writes them, and its stop token.
//!
//! A prompt is a list of parts: text, and held content (an app's screen, a picture), which counts
//! as one unit and is hashed by everything it holds, so how the app marked it in the format's text
//! does not matter. Lengths count code points, as the language's strings do.

use crate::emit::{Encoder, Item};
use crate::value::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::rc::Rc;

/// What hashing a held value needs: the tokenizer, its control tokens by id, and whether the
/// program has `"use safe_text"` (without it, text holding a control token's text is that token).
pub(crate) struct Cx<'a> {
    enc: &'a Encoder,
    names: HashMap<u32, String>,
    safe: bool,
    /// The layout window, which a held box's layout depends on.
    window: Option<usize>,
    /// The program's rules for pictures, sounds and videos (their sizes), and the kinds a rule
    /// sizes the newest of apart (`img[last]`).
    media_rules: String,
    last_kinds: Vec<&'static str>,
    /// The last held picture's (sound's, video's) part, by kind, in the prompt being walked.
    last_media: std::cell::RefCell<HashMap<&'static str, usize>>,
}

impl<'a> Cx<'a> {
    pub(crate) fn new(enc: &'a Encoder, safe: bool, window: Option<usize>, rules: &[crate::style::Rule]) -> Self {
        let media: Vec<&crate::style::Rule> = rules
            .iter()
            .filter(|r| matches!(r.sel.name.as_deref(), Some("img" | "audio" | "video") | None))
            .collect();
        Cx {
            enc,
            names: controls_of(enc),
            safe,
            window,
            media_rules: format!("{media:?}"),
            last_kinds: media
                .iter()
                .filter(|r| r.sel.attrs.iter().any(|(a, _)| a == "last"))
                .flat_map(|r| match r.sel.name.as_deref() {
                    Some("img") => vec!["image"],
                    Some("audio") => vec!["audio"],
                    Some("video") => vec!["video"],
                    _ => vec!["image", "audio", "video"],
                })
                .collect(),
            last_media: Default::default(),
        }
    }
    /// Whether a rule sizes the newest of `kind` apart.
    fn last_matters(&self, kind: Option<&str>) -> bool {
        kind.is_some_and(|k| self.last_kinds.contains(&k))
    }
    /// Before a walk over `parts`: find their last picture of each kind.
    fn begin(&self, parts: &[Value]) {
        let mut last = HashMap::new();
        for (at, p) in parts.iter().enumerate() {
            if let Some(kind) = media_kind(p) {
                last.insert(kind, at);
            }
        }
        *self.last_media.borrow_mut() = last;
    }
    /// A digest's start: what sizes the prompt's pictures.
    fn hasher(&self) -> Sha256 {
        let mut h = Sha256::new();
        h.update(self.media_rules.as_bytes());
        h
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
    for (at, len, id) in control_matches(cx.enc, &cx.names, s) {
        tag(out, b't', &s.as_bytes()[byte..at]);
        tag(out, b'k', &id.to_le_bytes());
        byte = at + len;
    }
    tag(out, b't', &s.as_bytes()[byte..]);
}

/// The control tokens text holds where `"use safe_text"` is off (dynamic text that spells one is
/// that token): byte offset, byte length and id of each.
fn control_matches(enc: &Encoder, names: &HashMap<u32, String>, text: &str) -> Vec<(usize, usize, u32)> {
    let Some(ac) = &enc.special_ac else { return vec![] };
    ac.find_iter(text)
        .map(|m| (m.start(), m.len(), enc.special_strings[m.pattern().as_usize()].1))
        .filter(|(_, _, id)| names.contains_key(id))
        .collect()
}

/// Exact ids as the model reads them: control tokens as themselves, the rest as text.
fn write_ids(ids: &[u32], cx: &Cx, out: &mut Vec<u8>) {
    let (mut from, mut after) = (0, None);
    for (at, id) in ids.iter().enumerate() {
        if cx.names.contains_key(id) {
            tag(out, b't', decode_after(cx.enc, after, &ids[from..at]).as_bytes());
            tag(out, b'k', &id.to_le_bytes());
            (from, after) = (at + 1, Some(*id));
        }
    }
    tag(out, b't', decode_after(cx.enc, after, &ids[from..]).as_bytes());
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

/// Laid-out ids, each picture's (sound's, video's) file where it starts.
fn write_laid(ids: &[u32], spans: &[crate::emit::Span], cx: &Cx, out: &mut Vec<u8>) {
    let mut media: Vec<&crate::emit::Span> = spans.iter().filter(|s| s.meta.get("src").is_some()).collect();
    media.sort_by_key(|s| s.start);
    let mut at = 0;
    for sp in media {
        let start = sp.start.clamp(at, ids.len());
        write_ids(&ids[at..start], cx, out);
        if let Some(s) = sp.meta.get("src").and_then(serde_json::Value::as_str) {
            tag(out, b'm', s.as_bytes());
        }
        at = start;
    }
    write_ids(&ids[at..], cx, out);
}

/// A held media part's kind (picture, sound, video), as rules size each kind apart.
fn media_kind(v: &Value) -> Option<&'static str> {
    let Value::Map(m) = v else { return None };
    let m = m.read();
    if let Some(Value::Str(k)) = m.get("media") {
        return Some(match &**k {
            "audio" => "audio",
            "video" => "video",
            _ => "image",
        });
    }
    m.keys().find_map(|k| match &**k {
        "input_audio" | "audio_url" | "audio" => Some("audio"),
        "video_url" | "video" => Some("video"),
        "image_url" | "image" => Some("image"),
        _ => None,
    })
}

/// What a held value reads as, written for hashing: its text, its control tokens as themselves,
/// and the source of each picture, sound or video in it. A screen laid out live and the same
/// screen logged as the ids the model saw read the same; two screens a model reads differently
/// (a control token and the same text, a picture with and without its file) do not.
fn write_value(v: &Value, cx: &Cx, out: &mut Vec<u8>) {
    let src = |out: &mut Vec<u8>, meta: &serde_json::Value| {
        if let Some(s) = meta.get("src").and_then(serde_json::Value::as_str) {
            tag(out, b'm', s.as_bytes());
        }
    };
    match v {
        Value::Str(s) => write_text(s, cx, out),
        // Laid out differently from its text (a box with a limit, something hidden, a
        // picture): its items with each box's rules (resolved in its spec), and what else its
        // layout depends on (the window, safe text), which fix how it is laid out.
        Value::Frag(items)
            if items.iter().any(|i| {
                matches!(i, Item::Open(s) if !matches!(s.kind, crate::emit::SpanKind::Label | crate::emit::SpanKind::Affordance) || s.meta.get("img").is_some())
            }) =>
        {
            tag(out, b'w', format!("{:?} {}", cx.window, cx.safe).as_bytes());
            for item in items.iter() {
                match item {
                    Item::Text(s) => write_text(s, cx, out),
                    Item::Tok(id) => write_ids(&[*id], cx, out),
                    Item::Tokens(ids, spans) => write_laid(ids, spans, cx, out),
                    Item::Open(spec) => {
                        tag(out, b'b', format!("{:?} {}", spec.kind, spec.label).as_bytes());
                        src(out, &spec.meta);
                        let kind = match spec.meta.get("media").and_then(serde_json::Value::as_str) {
                            Some("audio") => "audio",
                            Some("video") => "video",
                            _ => "image",
                        };
                        if cx.last_matters(Some(kind)) && spec.meta.get("last").is_some() {
                            tag(out, b'l', spec.meta["last"].to_string().as_bytes());
                        }
                    }
                    Item::Close => tag(out, b'c', &[]),
                    Item::Segment => tag(out, b's', &[]),
                    _ => {}
                }
            }
        }
        Value::Frag(items) => {
            for item in items.iter() {
                match item {
                    Item::Text(s) => write_text(s, cx, out),
                    Item::Tok(id) => write_ids(&[*id], cx, out),
                    Item::Tokens(ids, spans) => write_laid(ids, spans, cx, out),
                    Item::Open(spec) => src(out, &spec.meta),
                    _ => {}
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
            // A picture, sound or video the chat app placed: which, its file, and its size rule.
            if m.contains_key("media") {
                let mut part = v.to_wire();
                if !cx.last_matters(media_kind(v))
                    && let Some(o) = part.as_object_mut()
                {
                    o.remove("last");
                }
                return tag(out, b'p', part.to_string().as_bytes());
            }
            // A content part: its text, or its picture's (sound's, video's) source.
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

/// What a held part contributes to the digest: a byte no UTF-8 text holds, then the digest of
/// what it reads as.
fn held_bytes(v: &Value, cx: &Cx, part: usize) -> Vec<u8> {
    let mut body = vec![];
    write_value(v, cx, &mut body);
    // The newest picture, where a rule sizes it apart.
    if cx.last_matters(media_kind(v)) {
        let last = media_kind(v).and_then(|k| cx.last_media.borrow().get(k).copied());
        tag(&mut body, b'l', &[(last == Some(part)) as u8]);
    }
    let mut out = vec![0xFF, 0x00];
    out.extend_from_slice(&Sha256::digest(&body));
    out
}

fn hex(hasher: &Sha256) -> String {
    hasher.clone().finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A tokenizer's control tokens, by id, with their text: its added tokens that are `special`, or
/// whose text is delimited (`<...>`, `[...]`, `<｜...｜>`, or holding `|` or `｜`). Other added
/// tokens (a run of newlines, a normalized word) are text.
pub(crate) fn controls_of(enc: &Encoder) -> HashMap<u32, String> {
    let delimited = |s: &str| {
        (s.starts_with('<') || s.starts_with('[')) && (s.ends_with('>') || s.ends_with(']'))
            || s.contains('|')
            || s.contains('｜')
    };
    enc.tok
        .get_added_tokens_decoder()
        .into_iter()
        .filter(|(_, t)| t.special || delimited(&t.content))
        .map(|(id, t)| (id, t.content))
        .collect()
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
    controls: &HashMap<u32, String>,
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

/// The control tokens text holds where `"use safe_text"` is off, at their offsets in code points,
/// with their text.
pub(crate) fn controls_in_text(enc: &Encoder, names: &HashMap<u32, String>, text: &str) -> Vec<(usize, String)> {
    let (mut byte, mut at, mut out) = (0usize, 0usize, vec![]);
    for (start, len, id) in control_matches(enc, names, text) {
        at += text[byte..start].chars().count();
        out.push((at, names[&id].clone()));
        at += text[start..start + len].chars().count();
        byte = start + len;
    }
    out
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
    // marker is not text.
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

/// A reply to check: where its prompt ended (`len`, `digest`, from `digest`; none for a reply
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
        cx.begin(parts);
        Walk {
            cx,
            parts,
            marks,
            mark: 0,
            left_in_part: None,
            part: 0,
            byte: 0,
            pos: 0,
            hasher: cx.hasher(),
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
                    self.hasher.update(held_bytes(held, self.cx, self.part));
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
/// tokens in its text (`controlMap`, offsets in its text), or, when it gives none, those its text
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
            controls_in_text(cx.enc, &cx.names, &text)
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
            if unsure && r.ids[..r.ids.len() - 1].iter().any(|id| cx.names.contains_key(id)) {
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
