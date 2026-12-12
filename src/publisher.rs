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

/// What a held value reads as, written for hashing: its text (token ids decoded) and the source of
/// each picture, sound or video in it. A screen laid out live and the same screen logged as the ids
/// the model saw read the same; two screens a model reads differently do not.
fn write_value(v: &Value, enc: &Encoder, out: &mut Vec<u8>) {
    let tag = |out: &mut Vec<u8>, t: u8, body: &[u8]| {
        out.push(t);
        out.extend_from_slice(&(body.len() as u64).to_le_bytes());
        out.extend_from_slice(body);
    };
    let src = |out: &mut Vec<u8>, meta: &serde_json::Value| {
        if let Some(s) = meta.get("src").and_then(serde_json::Value::as_str) {
            tag(out, b'm', s.as_bytes());
        }
    };
    match v {
        Value::Str(s) => out.extend_from_slice(s.as_bytes()),
        Value::Frag(items) => {
            for item in items.iter() {
                match item {
                    Item::Text(s) => out.extend_from_slice(s.as_bytes()),
                    Item::Tok(id) => out.extend_from_slice(enc.decode(&[*id]).unwrap_or_default().as_bytes()),
                    Item::Tokens(ids, spans) => {
                        out.extend_from_slice(enc.decode(ids).unwrap_or_default().as_bytes());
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
                write_value(x, enc, out);
            }
        }
        Value::Map(m) => {
            let m = m.read();
            // A content part: its text, or its picture's (sound's, video's) source.
            for key in ["text", "held", "content"] {
                if let Some(x) = m.get(key) {
                    write_value(x, enc, out);
                }
            }
            for (k, x) in m.iter() {
                if let Value::Map(inner) = x
                    && let Some(Value::Str(u)) = inner.read().get("url")
                {
                    tag(out, b'm', k.as_bytes());
                    tag(out, b'm', u.as_bytes());
                } else if let Value::Str(u) = x
                    && k.ends_with("_url")
                {
                    tag(out, b'm', u.as_bytes());
                }
            }
        }
        other => out.extend_from_slice(other.to_wire().to_string().as_bytes()),
    }
}

/// What a held part contributes to the digest: a byte no UTF-8 text holds, then the digest of
/// what it reads as.
fn held_bytes(v: &Value, enc: &Encoder) -> Vec<u8> {
    let mut body = vec![];
    write_value(v, enc, &mut body);
    let mut out = vec![0xFF, 0x00];
    out.extend_from_slice(&Sha256::digest(&body));
    out
}

fn hex(hasher: &Sha256) -> String {
    hasher.clone().finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The length (code points, a held part one) and digest of a publisher prompt's parts.
pub(crate) fn digest(parts: &[Value], enc: &Encoder) -> (usize, String) {
    let mut hasher = Sha256::new();
    let mut len = 0;
    for p in parts {
        match p {
            Value::Str(s) => {
                hasher.update(s.as_bytes());
                len += s.chars().count();
            }
            other => {
                hasher.update(held_bytes(other, enc));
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

/// Where a format's own tokens are in its text (`controlMap`): each token value it writes
/// (`tok.x`, never a message's text), at its offset in code points, with its text.
/// `safe`: the program has `"use safe_text"`. Without it, text a format writes that holds a
/// control token's text is that token too (as dynamic text is laid out), so those count.
pub(crate) fn control_map(v: &Value, enc: &Encoder, safe: bool) -> Result<Vec<(usize, String)>, String> {
    let Value::Frag(_) = v else { return Ok(vec![]) };
    let mut cap = crate::emit::Capture::default();
    crate::interp::emit_child(v, &mut cap)?;
    let (mut at, mut out) = (0usize, vec![]);
    for item in &cap.items {
        match item {
            Item::Text(s) => {
                if !safe {
                    out.extend(controls_in_text(enc, s).into_iter().map(|(o, name)| (at + o, name)));
                }
                at += s.chars().count();
            }
            Item::Tok(id) => {
                let text = enc.decode(&[*id])?;
                out.push((at, text.clone()));
                at += text.chars().count();
            }
            Item::Tokens(ids, _) => at += enc.decode(ids)?.chars().count(),
            _ => {}
        }
    }
    Ok(out)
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
    // (raw start, unit start, raw length) of each held part, in order.
    let mut held = vec![];
    let (mut r, mut u) = (0usize, 0usize);
    for p in parts {
        match p {
            Value::Str(s) => {
                let n = s.chars().count();
                r += n;
                u += n;
            }
            Value::Map(m) => {
                let n = match m.read().get("raw") {
                    Some(Value::Int(n)) if *n > 0 => *n as usize,
                    _ => 1,
                };
                held.push((r, u, n));
                r += n;
                u += 1;
            }
            _ => {
                held.push((r, u, 1));
                r += 1;
                u += 1;
            }
        }
    }
    raw.into_iter()
        .filter_map(|(at, s)| {
            // Shifted by every held part before it; one inside a marker is not text.
            let before = held.iter().take_while(|(start, _, _)| *start <= at).last();
            match before {
                Some((start, unit, n)) if at < start + n => {
                    let _ = unit;
                    None
                }
                _ => {
                    let shift: usize = held
                        .iter()
                        .filter(|(start, _, n)| start + n <= at)
                        .map(|(_, _, n)| n - 1)
                        .sum();
                    Some((at - shift, s))
                }
            }
        })
        .collect()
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
    enc: &'a Encoder,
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
                    self.hasher.update(held_bytes(held, self.enc));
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
pub(crate) fn replies(parts: &[Value], replies: &[Value], controls: &Value, enc: &Encoder) -> Result<Value, String> {
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    let names = controls_of(enc);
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
        enc,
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
            let Some((text, own)) = reply_text(enc, &names, &r.ids, &r.stops)? else {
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
            let theirs: Vec<(usize, String)> = publisher
                .iter()
                .filter(|(at, _)| *at >= *len && *at < len + n)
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
        enc,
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
