//! Past replies checked against one render of the conversation (`views/template_apps/input.tsx`,
//! `publisherTurns`; design: the per-turn formats note).
//!
//! A registered model's chat app writes a past reply the way the model's publisher writes one,
//! unless the publisher writes it exactly as the model generated it: then the reply's own tokens
//! are kept, and the prompt extends the last one. When the app renders a prompt it records the
//! publisher prompt's length and digest (`digest`); a later render checks every reply at once
//! (`replies`): the publisher's writing of the conversation now must start, at each reply, with the
//! very prompt that reply answered, and continue with the reply's text and its stop token.
//!
//! A prompt is a list of parts: text, and held content (an app's screen, a picture), which counts
//! as one unit and is hashed by what it holds, so how the app marked it in the format's text does
//! not matter. Lengths count code points, as the language's strings do.

use crate::value::{Map, Value};
use sha2::{Digest, Sha256};
use std::rc::Rc;

/// What a held part contributes to the digest: a byte no UTF-8 text holds, then the digest of
/// what it holds (its JSON as the host reads it).
fn held_bytes(v: &Value) -> Vec<u8> {
    let mut out = vec![0xFF, 0x00];
    out.extend_from_slice(&Sha256::digest(v.to_wire().to_string().as_bytes()));
    out
}

fn hex(hasher: &Sha256) -> String {
    hasher.clone().finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The length (code points, a held part one) and digest of a publisher prompt's parts.
pub(crate) fn digest(parts: &[Value]) -> (usize, String) {
    let mut hasher = Sha256::new();
    let mut len = 0;
    for p in parts {
        match p {
            Value::Str(s) => {
                hasher.update(s.as_bytes());
                len += s.chars().count();
            }
            other => {
                hasher.update(held_bytes(other));
                len += 1;
            }
        }
    }
    (len, hex(&hasher))
}

/// A reply to check: where its prompt ended (`len`, `digest`, from `digest`), its text, and the
/// text of the stop token that ended it.
struct Reply {
    len: usize,
    digest: String,
    text: String,
    stop: String,
}

fn reply_of(v: &Value) -> Result<Reply, String> {
    let Value::Map(m) = v else {
        return Err("publisherReplies: each reply is {len, digest, text, stop}".into());
    };
    let m = m.read();
    let text = |k: &str| match m.get(k) {
        Some(Value::Str(s)) => Ok(s.to_string()),
        _ => Err(format!("publisherReplies: a reply's {k} is a string")),
    };
    let len = match m.get("len") {
        Some(Value::Int(n)) if *n >= 0 => *n as usize,
        Some(Value::Float(f)) if *f >= 0.0 && f.fract() == 0.0 => *f as usize,
        _ => return Err("publisherReplies: a reply's len is a count".into()),
    };
    Ok(Reply {
        len,
        digest: text("digest")?,
        text: text("text")?,
        stop: text("stop")?,
    })
}

/// `{kept, at, parts}`: `kept` when every reply is written as generated, else `at`, the first that
/// is not; with `kept`, `parts` are the parts with each reply's span (its text and stop token)
/// replaced by `{reply: i}`. One pass over the parts, whatever the number of replies.
pub(crate) fn replies(parts: &[Value], replies: &[Value]) -> Result<Value, String> {
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    let refused = |at: usize| {
        let mut m = Map::default();
        m.insert(Rc::from("kept"), Value::Bool(false));
        m.insert(Rc::from("at"), Value::Int(at as i64));
        Ok(Value::map(m))
    };
    let mut hasher = Sha256::new();
    let mut out: Vec<Value> = vec![];
    // Where the walk stands: the part, the byte within it, and the units passed.
    let (mut part, mut byte, mut pos) = (0usize, 0usize, 0usize);
    // Text of the current part not yet put in `out`, from this byte.
    let mut pending_from = 0usize;
    let flush = |out: &mut Vec<Value>, p: &Value, from: usize, to: usize| {
        if let Value::Str(s) = p
            && to > from
        {
            out.push(Value::str(&s[from..to]));
        }
    };
    // Walk forward `n` units, hashing them; held parts are copied to `out` as they are passed.
    let advance = |n: usize,
                   part: &mut usize,
                   byte: &mut usize,
                   pos: &mut usize,
                   pending_from: &mut usize,
                   out: &mut Vec<Value>,
                   hasher: &mut Sha256|
     -> bool {
        let mut left = n;
        while left > 0 {
            let Some(p) = parts.get(*part) else { return false };
            match p {
                Value::Str(s) => {
                    let rest = &s[*byte..];
                    let mut taken = 0;
                    let mut end = rest.len();
                    for (i, _) in rest.char_indices() {
                        if taken == left {
                            end = i;
                            break;
                        }
                        taken += 1;
                    }
                    hasher.update(&rest.as_bytes()[..end]);
                    *byte += end;
                    *pos += taken;
                    left -= taken;
                    if *byte >= s.len() {
                        flush(out, p, *pending_from, s.len());
                        *part += 1;
                        *byte = 0;
                        *pending_from = 0;
                    }
                }
                held => {
                    hasher.update(held_bytes(held));
                    out.push(held.clone());
                    *pos += 1;
                    left -= 1;
                    *part += 1;
                    *byte = 0;
                    *pending_from = 0;
                }
            }
        }
        true
    };
    for (i, r) in replies.iter().enumerate() {
        // Replies in order, each after the span of the one before.
        if r.len < pos {
            return refused(i);
        }
        if !advance(
            r.len - pos,
            &mut part,
            &mut byte,
            &mut pos,
            &mut pending_from,
            &mut out,
            &mut hasher,
        ) || hex(&hasher) != r.digest
        {
            return refused(i);
        }
        // The reply's text and its stop token, in one text part, from here.
        let span = format!("{}{}", r.text, r.stop);
        let Some(Value::Str(s)) = parts.get(part) else {
            return refused(i);
        };
        if !s[byte..].starts_with(span.as_str()) {
            return refused(i);
        }
        flush(&mut out, &parts[part], pending_from, byte);
        let mut m = Map::default();
        m.insert(Rc::from("reply"), Value::Int(i as i64));
        out.push(Value::map(m));
        hasher.update(span.as_bytes());
        pos += span.chars().count();
        byte += span.len();
        pending_from = byte;
        if byte >= s.len() {
            part += 1;
            byte = 0;
            pending_from = 0;
        }
    }
    // The rest, as it is.
    if let Some(p) = parts.get(part) {
        flush(
            &mut out,
            p,
            pending_from,
            match p {
                Value::Str(s) => s.len(),
                _ => 0,
            },
        );
        if !matches!(p, Value::Str(_)) {
            out.push(p.clone());
        }
    }
    out.extend(parts.iter().skip(part + 1).cloned());
    let mut m = Map::default();
    m.insert(Rc::from("kept"), Value::Bool(true));
    m.insert(Rc::from("parts"), Value::list(out));
    Ok(Value::map(m))
}
