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

use crate::emit::Out as _;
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
    /// The render's run cache, for held content laid out to be hashed (a styled screen).
    cache: Option<(&'a std::cell::RefCell<crate::emit::RunCache>, bool)>,
}

impl<'a> Cx<'a> {
    pub(crate) fn new(
        enc: &'a Encoder,
        safe: bool,
        cache: Option<(&'a std::cell::RefCell<crate::emit::RunCache>, bool)>,
    ) -> Self {
        Cx {
            enc,
            names: controls_of(enc),
            safe,
            cache,
        }
    }
    /// `items` laid out, as a model reads them.
    fn lay_out(&self, items: &[Item]) -> Result<(Vec<u32>, Vec<crate::emit::Span>), String> {
        let run = |cache: &mut crate::emit::RunCache| {
            let mut live = crate::emit::Live::new(self.enc, cache);
            live.safe = self.safe;
            live.start_in_prompt();
            live.replay(items)?;
            live.finish()
        };
        match self.cache {
            Some((cache, enabled)) => {
                let mut cache = cache.borrow_mut();
                cache.enabled = enabled;
                run(&mut cache)
            }
            None => run(&mut crate::emit::RunCache::new(false)),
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
    if let Some(ac) = &cx.enc.special_ac {
        for m in ac.find_iter(s) {
            tag(out, b't', &s.as_bytes()[byte..m.start()]);
            tag(
                out,
                b'k',
                &cx.enc.special_strings[m.pattern().as_usize()].1.to_le_bytes(),
            );
            byte = m.end();
        }
    }
    tag(out, b't', &s.as_bytes()[byte..]);
}

/// Exact ids as the model reads them: control tokens as themselves, the rest as text.
fn write_ids(ids: &[u32], cx: &Cx, out: &mut Vec<u8>) {
    let mut run = vec![];
    for id in ids {
        if cx.names.contains_key(id) {
            tag(out, b't', cx.enc.decode(&run).unwrap_or_default().as_bytes());
            run.clear();
            tag(out, b'k', &id.to_le_bytes());
        } else {
            run.push(*id);
        }
    }
    tag(out, b't', cx.enc.decode(&run).unwrap_or_default().as_bytes());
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
        // picture): as laid out.
        Value::Frag(items)
            if items.iter().any(|i| {
                matches!(i, Item::Open(s) if !matches!(s.kind, crate::emit::SpanKind::Label | crate::emit::SpanKind::Affordance) || s.meta.get("img").is_some())
            }) =>
        {
            // Each box's rules too (its limit and how it cuts).
            for i in items.iter() {
                if let Item::Open(s) = i {
                    tag(out, b'b', format!("{:?}", s.kind).as_bytes());
                }
            }
            match cx.lay_out(items) {
                Ok((ids, spans)) => {
                    write_ids(&ids, cx, out);
                    for sp in spans.iter() {
                        src(out, &sp.meta);
                    }
                }
                Err(e) => tag(out, b'e', e.as_bytes()),
            }
        }
        Value::Frag(items) => {
            for item in items.iter() {
                match item {
                    Item::Text(s) => write_text(s, cx, out),
                    Item::Tok(id) => write_ids(&[*id], cx, out),
                    Item::Tokens(ids, spans) => {
                        write_ids(ids, cx, out);
                        for sp in spans.iter() {
                            src(out, &sp.meta);
                        }
                    }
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
                    // A sound given as its bytes (`input_audio`).
                    tag(out, b'm', k.as_bytes());
                    tag(out, b'm', d.as_bytes());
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

/// The length (code points, a held part one) and digest of a publisher prompt's parts.
pub(crate) fn digest(parts: &[Value], cx: &Cx) -> (usize, String) {
    let mut hasher = Sha256::new();
    let mut len = 0;
    for p in parts {
        match p {
            Value::Str(s) => {
                hasher.update(s.as_bytes());
                len += s.chars().count();
            }
            other => {
                hasher.update(held_bytes(other, cx));
                len += 1;
            }
        }
    }
    (len, hex(&hasher))
}

/// The control tokens a tokenizer has, by id (its added tokens that dynamic text can match).
fn controls_of(enc: &Encoder) -> HashMap<u32, String> {
    enc.special_strings.iter().map(|(s, id)| (*id, s.clone())).collect()
}

/// `ids` decoded as text that follows other text (a reply after its prompt): a tokenizer that
/// writes a leading space for a word at the start of text (SentencePiece's `▁`) writes it here.
fn decode_after(enc: &Encoder, ids: &[u32]) -> Result<String, String> {
    if ids.is_empty() {
        return Ok(String::new());
    }
    let Some(ctx) = ["a", "x", "."].iter().find_map(|s| enc.token_id(s)) else {
        return enc.decode(ids);
    };
    let alone = enc.decode(&[ctx])?;
    let mut with = vec![ctx];
    with.extend_from_slice(ids);
    let both = enc.decode(&with)?;
    Ok(both.strip_prefix(alone.as_str()).map(str::to_string).unwrap_or(both))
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
    let (mut text, mut found, mut run) = (String::new(), vec![], vec![]);
    let flush = |text: &mut String, run: &mut Vec<u32>| -> Result<(), String> {
        text.push_str(&decode_after(enc, run)?);
        run.clear();
        Ok(())
    };
    for id in body {
        match controls.get(id) {
            Some(name) => {
                flush(&mut text, &mut run)?;
                found.push((text.chars().count(), name.clone()));
                text.push_str(name);
            }
            None => run.push(*id),
        }
    }
    flush(&mut text, &mut run)?;
    // Its stop token, the publisher's own where it writes the turn's end.
    match controls.get(stop) {
        Some(name) => {
            found.push((text.chars().count(), name.clone()));
            text.push_str(name);
        }
        None => text.push_str(&enc.decode(&[*stop])?),
    }
    Ok(Some((text, found)))
}

/// Control tokens counted in text as `textContent` reads it: where each is (code points, a
/// picture one unit) and its text. Ids between pieces of text are decoded together, as
/// `textContent` decodes them; a run is cut at its control tokens and each piece decoded after
/// the token before it, so the offsets are those of the whole run's text.
struct Mapper<'a> {
    enc: &'a Encoder,
    names: &'a HashMap<u32, String>,
    safe: bool,
    at: usize,
    run: Vec<u32>,
    out: Vec<(usize, String)>,
}

impl Mapper<'_> {
    fn text(&mut self, s: &str) -> Result<(), String> {
        self.flush()?;
        if !self.safe {
            let at = self.at;
            self.out.extend(
                controls_in_text(self.enc, s)
                    .into_iter()
                    .map(|(o, name)| (at + o, name)),
            );
        }
        self.at += s.chars().count();
        Ok(())
    }
    fn piece(&mut self, after: Option<u32>, ids: &[u32]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let text = match after {
            None => self.enc.decode(ids)?,
            Some(c) => {
                let alone = self.enc.decode(&[c])?;
                let mut with = vec![c];
                with.extend_from_slice(ids);
                let both = self.enc.decode(&with)?;
                both.strip_prefix(alone.as_str()).map(str::to_string).unwrap_or(both)
            }
        };
        self.at += text.chars().count();
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        let run = std::mem::take(&mut self.run);
        let (mut from, mut after) = (0usize, None);
        for (k, id) in run.iter().enumerate() {
            if let Some(name) = self.names.get(id) {
                self.piece(after, &run[from..k])?;
                self.out.push((self.at, name.clone()));
                self.at += self.enc.decode(&[*id])?.chars().count();
                (from, after) = (k + 1, Some(*id));
            }
        }
        self.piece(after, &run[from..])
    }
}

/// Where a format's own tokens are in its text (`controlMap`), as `textContent` reads the
/// content: each token value it writes (`tok.x`, never a message's text) and each control token
/// in content laid out as ids (a screen), at its offset in code points, with its text. Text as
/// written, a box laid out on its own; or, when something in it is laid out differently from its
/// text (a picture, something hidden), the whole laid out, each picture one unit.
/// `safe`: the program has `"use safe_text"`. Without it, text a format writes that holds a
/// control token's text is that token too (as dynamic text is laid out), so those count.
pub(crate) fn control_map(
    v: &Value,
    enc: &Encoder,
    safe: bool,
    cache: &mut crate::emit::RunCache,
) -> Result<Vec<(usize, String)>, String> {
    use crate::emit::{Live, SpanKind};
    if !matches!(v, Value::Frag(_) | Value::List(_)) {
        return Ok(vec![]);
    }
    let mut cap = crate::emit::Capture::default();
    crate::interp::emit_child(v, &mut cap)?;
    let names = controls_of(enc);
    let mapper = || Mapper {
        enc,
        names: &names,
        safe,
        at: 0,
        run: vec![],
        out: vec![],
    };
    // As written (`turns::written_text`).
    let mut m = mapper();
    let items = &cap.items;
    let mut written = true;
    let mut at = 0;
    while at < items.len() {
        let item = &items[at];
        at += 1;
        match item {
            Item::Text(t) if t.is_empty() => {}
            Item::Text(t) => m.text(t)?,
            Item::Tok(id) => m.run.push(*id),
            Item::Open(spec) if matches!(spec.kind, SpanKind::Box { .. }) && spec.meta.get("img").is_none() => {
                let start = at - 1;
                let mut depth = 1;
                while depth > 0 && at < items.len() {
                    match &items[at] {
                        Item::Open(_) => depth += 1,
                        Item::Close => depth -= 1,
                        _ => {}
                    }
                    at += 1;
                }
                let mut live = Live::new(enc, cache);
                live.safe = safe;
                live.start_in_prompt();
                live.replay(&items[start..at])?;
                let (ids, spans) = live.finish()?;
                if depth > 0 || spans.iter().any(|s| s.meta.get("img").is_some()) {
                    written = false;
                    break;
                }
                m.run.extend(ids);
            }
            Item::Open(spec) => {
                if !matches!(spec.kind, SpanKind::Label | SpanKind::Affordance) || spec.meta.get("img").is_some() {
                    written = false;
                    break;
                }
            }
            Item::Close | Item::Segment => {}
            Item::Tokens(laid, spans) => {
                if spans.iter().any(|s| s.meta.get("img").is_some()) {
                    written = false;
                    break;
                }
                m.run.extend(laid.iter());
            }
            Item::Turns(_) => {
                written = false;
                break;
            }
        }
    }
    if written {
        m.flush()?;
        return Ok(m.out);
    }
    // Laid out whole (`turns::token_content`): the text between pictures, each picture one unit.
    let mut live = Live::new(enc, cache);
    live.safe = safe;
    live.start_in_prompt();
    live.replay(items)?;
    let (ids, spans) = live.finish()?;
    let mut imgs: Vec<_> = spans.iter().filter(|s| s.meta.get("img").is_some()).collect();
    imgs.sort_by_key(|s| s.start);
    let mut m = mapper();
    let mut from = 0;
    for s in imgs {
        m.run
            .extend_from_slice(&ids[from.min(ids.len())..s.start.min(ids.len())]);
        m.flush()?;
        m.at += 1;
        from = s.end;
    }
    m.run.extend_from_slice(&ids[from.min(ids.len())..]);
    m.flush()?;
    Ok(m.out)
}

/// The control tokens dynamic text holds where `"use safe_text"` is off (the tokenizer's added
/// vocabulary), at their offsets in code points.
fn controls_in_text(enc: &Encoder, text: &str) -> Vec<(usize, String)> {
    let Some(ac) = &enc.special_ac else { return vec![] };
    let mut out = vec![];
    let (mut byte, mut at) = (0usize, 0usize);
    for m in ac.find_iter(text) {
        at += text[byte..m.start()].chars().count();
        let name = enc.special_strings[m.pattern().as_usize()].0.clone();
        out.push((at, name.clone()));
        at += name.chars().count();
        byte = m.end();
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
        return Err("publisherReplies: each reply is {len, digest, ids, stops}".into());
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
    part: usize,
    byte: usize,
    pos: usize,
    hasher: Sha256,
}

impl Walk<'_> {
    /// Pass `n` units, hashing them; `out` gets the parts passed (text as it is, held parts).
    fn advance(&mut self, n: usize, out: &mut Option<&mut Vec<Value>>) -> bool {
        let mut left = n;
        while left > 0 {
            let Some(p) = self.parts.get(self.part) else {
                return false;
            };
            match p {
                Value::Str(s) => {
                    let rest = &s[self.byte..];
                    let mut taken = 0;
                    let mut end = rest.len();
                    for (i, _) in rest.char_indices() {
                        if taken == left {
                            end = i;
                            break;
                        }
                        taken += 1;
                    }
                    self.hasher.update(&rest.as_bytes()[..end]);
                    if let Some(out) = out.as_deref_mut()
                        && end > 0
                    {
                        out.push(Value::str(&rest[..end]));
                    }
                    self.byte += end;
                    self.pos += taken;
                    left -= taken;
                    if self.byte >= s.len() {
                        self.part += 1;
                        self.byte = 0;
                    }
                }
                held => {
                    self.hasher.update(held_bytes(held, self.cx));
                    if let Some(out) = out.as_deref_mut() {
                        out.push(held.clone());
                    }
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

/// `{kept: [i], parts}`: the replies kept as their tokens and the parts with each kept reply's
/// span as `{reply: i}`. A reply is written as generated when its prompt is the start of `parts`
/// (by its digest) and `parts` continue there with its text, its control tokens where the
/// publisher writes them (`controls`, the publisher's own tokens in its text: a format's token
/// values, or `null` for those its text reads as) and its stop token. The replies kept are those
/// after the last that is not (a reply with no recorded prompt is not), so a fold that rewrote
/// earlier history, or an older reply, costs only the replies before it. Two passes over the
/// parts, whatever the number of replies.
pub(crate) fn replies(parts: &[Value], replies: &[Value], controls: &Value, cx: &Cx) -> Result<Value, String> {
    let enc = cx.enc;
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    let names = &cx.names;
    // A format that gives only its text, in a program with `"use safe_text"`: which control tokens
    // its text reads as the format's own and which a message's text spelled is not known, so a
    // kept reply may hold none but its stop token.
    let unsure = cx.safe && !matches!(controls, Value::List(_));
    let publisher: Vec<(usize, String)> = match controls {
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
            controls_in_text(enc, &text)
        }
    };
    // Pass 1: the digest of the prompt, and where the walk stands, at each length a reply recorded
    // (each reply is checked on its own: a fold leaves earlier replies whose prompts are gone).
    let mut lens: Vec<usize> = replies
        .iter()
        .filter_map(|r| r.at.as_ref().map(|(len, _)| *len))
        .collect();
    lens.sort_unstable();
    lens.dedup();
    let mut at: HashMap<usize, (String, usize, usize)> = HashMap::new();
    let mut walk = Walk {
        cx,
        parts,
        part: 0,
        byte: 0,
        pos: 0,
        hasher: Sha256::new(),
    };
    for len in lens {
        if !walk.advance(len - walk.pos, &mut None) {
            break;
        }
        at.insert(len, (hex(&walk.hasher), walk.part, walk.byte));
    }
    let mut spans: Vec<Option<(usize, String)>> = vec![];
    for r in &replies {
        let span = (|| -> Result<Option<(usize, String)>, String> {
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
            let Some((text, own)) = reply_text(enc, names, &r.ids, &r.stops)? else {
                return Ok(None);
            };
            let here = match parts.get(*part) {
                Some(Value::Str(s)) => &s[*byte..],
                _ => "",
            };
            if !here.starts_with(text.as_str()) {
                return Ok(None);
            }
            let n = text.chars().count();
            if unsure && own.iter().any(|(at, name)| at + name.chars().count() != n) {
                return Ok(None);
            }
            let from = publisher.partition_point(|(at, _)| *at < *len);
            let to = publisher.partition_point(|(at, _)| *at < len + n);
            let theirs: Vec<(usize, String)> = publisher[from..to]
                .iter()
                .map(|(at, s)| (at - len, s.clone()))
                .collect();
            if theirs != own {
                return Ok(None);
            }
            Ok(Some((*len, text)))
        })()?;
        spans.push(span);
    }
    // The kept replies: those after the last that is not, each after the one before.
    let mut first = spans.iter().rposition(Option::is_none).map_or(0, |i| i + 1);
    let mut end = 0usize;
    for (i, span) in spans.iter().enumerate().skip(first) {
        let (len, text) = span.as_ref().unwrap();
        if *len < end {
            first = i;
        }
        end = len + text.chars().count();
    }
    let mut walk = Walk {
        cx,
        parts,
        part: 0,
        byte: 0,
        pos: 0,
        hasher: Sha256::new(),
    };
    // Pass 2: the parts, with each kept reply's span in place.
    let mut out: Vec<Value> = vec![];
    let mut kept = vec![];
    for (i, span) in spans.iter().enumerate().skip(first) {
        let Some((len, text)) = span else { continue };
        walk.advance(len - walk.pos, &mut Some(&mut out));
        let mut m = Map::default();
        m.insert(Rc::from("reply"), Value::Int(i as i64));
        out.push(Value::map(m));
        walk.advance(text.chars().count(), &mut None);
        kept.push(Value::Int(i as i64));
    }
    // The rest, as it is.
    if let Some(Value::Str(s)) = parts.get(walk.part)
        && walk.byte > 0
    {
        if walk.byte < s.len() {
            out.push(Value::str(&s[walk.byte..]));
        }
        walk.part += 1;
    }
    out.extend(parts.iter().skip(walk.part).cloned());
    let mut m = Map::default();
    m.insert(Rc::from("kept"), Value::list(kept));
    m.insert(Rc::from("parts"), Value::list(out));
    Ok(Value::map(m))
}
