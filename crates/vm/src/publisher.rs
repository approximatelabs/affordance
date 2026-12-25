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
    names: HashMap<u32, String, ahash::RandomState>,
    /// Their ids, by text.
    by_text: HashMap<String, u32, ahash::RandomState>,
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
    ac: aho_corasick::AhoCorasick,
    tokens: Vec<(u32, bool)>,
}

impl Patterns {
    fn new(tokens: Vec<(u32, &tokenizers::AddedToken)>) -> Option<Patterns> {
        let mut builder = aho_corasick::AhoCorasick::builder();
        builder
            .match_kind(aho_corasick::MatchKind::LeftmostLongest)
            .start_kind(aho_corasick::StartKind::Both);
        if tokens.len() <= 2048 {
            builder.kind(Some(aho_corasick::AhoCorasickKind::DFA));
        }
        let ac = builder.build(tokens.iter().map(|(_, t)| t.content.as_str())).ok()?;
        let tokens = tokens
            .into_iter()
            .map(|(id, t)| (id, t.single_word))
            .collect::<Vec<_>>();
        (!tokens.is_empty()).then_some(Patterns { ac, tokens })
    }
    fn find(&self, text: &str, span: std::ops::Range<usize>, anchored: bool) -> Option<(usize, usize, u32, bool)> {
        let input = aho_corasick::Input::new(text).span(span).anchored(if anchored {
            aho_corasick::Anchored::Yes
        } else {
            aho_corasick::Anchored::No
        });
        let m = self.ac.find(input)?;
        let (id, single) = self.tokens[m.pattern().as_usize()];
        Some((m.start(), m.end(), id, single))
    }
}

impl Controls {
    /// The text of control token `id`, if it is one.
    #[inline]
    pub(crate) fn get(&self, id: &u32) -> Option<&String> {
        self.names.get(id)
    }
    pub(crate) fn contains(&self, id: &u32) -> bool {
        self.names.contains_key(id)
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
        // (A word character as the tokenizer's `\w` reads one.)
        static WORD: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r"^\w$").unwrap());
        let word = |c: Option<char>| c.is_some_and(|c| WORD.is_match(c.encode_utf8(&mut [0; 4])));
        let allowed = |(start, end, id, single): (usize, usize, u32, bool)| {
            (!single || (!word(text[..start].chars().next_back()) && !word(text[end..].chars().next())))
                && (!self.names.contains_key(&id)
                    || own.is_none_or(|own| {
                        let k = own.partition_point(|r| r.start <= start);
                        k > 0 && end <= own[k - 1].end
                    }))
        };
        // When every pass contains only control tokens and `own` is given, no match outside an
        // `own` range can ever be accepted or affect a later pass, so scan only `own` ranges.
        let own_only = own.filter(|_| self.passes.iter().all(|p| p.words.is_none()));
        // Each pass finds tokens in the stretches the passes before it left.
        let mut found: Vec<(usize, usize, u32)> = vec![];
        for pass in &self.passes {
            let (mut more, mut from) = (vec![], 0usize);
            for &(at, len, _) in found.iter().chain([&(text.len(), 0, 0)]) {
                if let Some(own) = own_only {
                    let mut ri = own.partition_point(|r| r.end <= from);
                    while ri < own.len() && own[ri].start < at {
                        let seg_end = own[ri].end.min(at);
                        let mut pos = from.max(own[ri].start);
                        while pos < seg_end
                            && let Some(m) = pass.all.find(text, pos..seg_end, false)
                        {
                            if allowed(m) {
                                more.push((m.0, m.1 - m.0, m.2));
                                pos = m.1;
                            } else {
                                pos = m.0 + text[m.0..].chars().next().map_or(1, char::len_utf8);
                            }
                        }
                        ri += 1;
                    }
                    from = at + len;
                    continue;
                }
                let mut pos = from;
                while let Some(m) = pass.all.find(text, pos..at, false) {
                    // (A rejected match falls back to the longest allowed one at its place.)
                    let fallback = || {
                        let own_end = own.and_then(|own| {
                            let k = own.partition_point(|r| r.start <= m.0);
                            (k > 0 && m.0 < own[k - 1].end).then(|| own[k - 1].end.min(at))
                        });
                        let shorter = own_end.and_then(|end| pass.all.find(text, m.0..end, true));
                        [shorter, pass.words.as_ref().and_then(|w| w.find(text, m.0..at, true))]
                            .into_iter()
                            .flatten()
                            .filter(|n| allowed(*n))
                            .max_by_key(|n| n.1)
                    };
                    match Some(m).filter(|m| allowed(*m)).or_else(fallback) {
                        Some((start, end, id, _)) => {
                            more.push((start, end - start, id));
                            pos = end;
                        }
                        None => pos = m.0 + text[m.0..].chars().next().map_or(1, char::len_utf8),
                    }
                }
                from = at + len;
            }
            found.extend(more);
            found.sort_unstable();
        }
        found.retain(|(_, _, id)| self.names.contains_key(id));
        found
    }
    /// The control tokens the tokenizer reads in `text` (`own`: as `matches`), at their offsets in
    /// code points, with their text.
    pub(crate) fn in_text(&self, text: &str, own: Option<&[std::ops::Range<usize>]>) -> Vec<(usize, String)> {
        let count_chars = |s: &str| if s.is_ascii() { s.len() } else { s.chars().count() };
        let (mut byte, mut at, mut out) = (0usize, 0usize, vec![]);
        for (start, len, id) in self.matches(text, own) {
            at += count_chars(&text[byte..start]);
            out.push((at, self.names[&id].clone()));
            at += count_chars(&text[start..start + len]);
            byte = start + len;
        }
        out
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
pub(crate) fn is_control(t: &tokenizers::AddedToken) -> bool {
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

/// Collect literal split patterns from a typed `PreTokenizerWrapper`.
fn collect_split_literals(pt: &tokenizers::pre_tokenizers::PreTokenizerWrapper, out: &mut Vec<String>) {
    use tokenizers::pre_tokenizers::{PreTokenizerWrapper, split::SplitPattern};
    match pt {
        PreTokenizerWrapper::Sequence(seq) => {
            for child in seq.as_ref() {
                collect_split_literals(child, out);
            }
        }
        PreTokenizerWrapper::Split(split) => match &split.pattern {
            SplitPattern::String(s) => out.push(s.clone()),
            SplitPattern::Regex(r) => out.extend(regex_literal_alternatives(r)),
        },
        _ => {}
    }
}

/// Whether `pt` splits ASCII punctuation before BPE (`ByteLevel { use_regex: true }`, or a
/// `Sequence` with both a `Split` and a `ByteLevel` stage). A `ByteLevel { use_regex: false }`
/// alone leaves ASCII delimiters intact, so an `ignore_merges` vocabulary could still match raw
/// `<...>` control tokens.
pub(crate) fn splits_ascii_before_bpe(pt: &tokenizers::pre_tokenizers::PreTokenizerWrapper) -> bool {
    use tokenizers::pre_tokenizers::PreTokenizerWrapper;
    fn has_split(p: &PreTokenizerWrapper) -> bool {
        match p {
            PreTokenizerWrapper::Split(_) => true,
            PreTokenizerWrapper::Sequence(seq) => seq.as_ref().iter().any(has_split),
            _ => false,
        }
    }
    fn has_bl(p: &PreTokenizerWrapper) -> bool {
        match p {
            PreTokenizerWrapper::ByteLevel(_) => true,
            PreTokenizerWrapper::Sequence(seq) => seq.as_ref().iter().any(has_bl),
            _ => false,
        }
    }
    match pt {
        PreTokenizerWrapper::ByteLevel(bl) => bl.use_regex,
        PreTokenizerWrapper::Sequence(seq) => {
            seq.as_ref().iter().any(splits_ascii_before_bpe) || (has_split(pt) && has_bl(pt))
        }
        _ => false,
    }
}

/// Unlisted wrapped control pieces in a non-splitting `ignore_merges` BPE vocabulary (such as
/// ERNIE 4.5 VL PT's `<think>` and `</think>` or Xing 4.0's `<_observation>` / `<reserve*>`).
pub(crate) fn unlisted_ignore_merges_controls(tok: &crate::fasttok::FastTokenizer) -> Vec<(u32, String)> {
    if tok
        .get_pre_tokenizer()
        .is_some_and(|pt| splits_ascii_before_bpe(pt.inner()))
    {
        return vec![];
    }
    let tokenizers::ModelWrapper::BPE(bpe) = tok.get_model() else {
        return vec![];
    };
    if !bpe.ignore_merges {
        return vec![];
    }
    let keep_unk = (!bpe.byte_fallback).then_some(bpe.unk_token.as_deref()).flatten();
    tokenizers::Model::get_vocab(bpe)
        .into_iter()
        .filter(|(piece, _)| keep_unk != Some(piece.as_str()) && is_wrapped_vocab_control(piece))
        .map(|(piece, id)| (id, piece))
        .collect()
}

/// A tokenizer's added tokens, together with control pieces its pre-tokenizer cuts out by name
/// (ERNIE 4.5 VL Thinking's `<think>` and `<tool_call>`).
pub(crate) fn added_with_named(tok: &crate::fasttok::FastTokenizer) -> HashMap<u32, tokenizers::AddedToken> {
    let mut added: HashMap<u32, tokenizers::AddedToken> = tok.get_added_tokens_decoder().into_iter().collect();
    let mut pieces = Vec::new();
    if let Some(pt) = tok.get_pre_tokenizer() {
        collect_split_literals(pt.inner(), &mut pieces);
    }
    for piece in pieces {
        if is_control_str(&piece)
            && let Some(id) = tokenizers::Model::token_to_id(tok.get_model(), &piece)
        {
            added
                .entry(id)
                .or_insert_with(|| tokenizers::AddedToken::from(piece, true));
        }
    }
    added
}

/// The control tokens of `enc`'s tokenizer, found once.
pub(crate) fn controls_of(enc: &Encoder) -> std::sync::Arc<Controls> {
    enc.controls
        .get_or_init(|| {
            let added = added_with_named(&enc.tok);
            let mut names: HashMap<u32, String, ahash::RandomState> = added
                .iter()
                .filter(|(_, t)| is_control(t))
                .map(|(id, t)| (*id, t.content.clone()))
                .collect();
            for (id, piece) in unlisted_ignore_merges_controls(&enc.tok) {
                names.entry(id).or_insert(piece);
            }
            let passes = [false, true]
                .into_iter()
                .filter_map(|normalized| {
                    let of = |words: bool| {
                        let mut tokens: Vec<(u32, &tokenizers::AddedToken)> = added
                            .iter()
                            .filter(|(_, t)| t.normalized == normalized && (!words || !is_control(t)))
                            .map(|(id, t)| (*id, t))
                            .collect();
                        tokens.sort_by_key(|(id, _)| *id);
                        Patterns::new(tokens)
                    };
                    Some(Pass {
                        all: of(false)?,
                        words: of(true),
                    })
                })
                .collect();
            let by_text = names.iter().map(|(id, t)| (t.clone(), *id)).collect();
            std::sync::Arc::new(Controls { names, by_text, passes })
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

/// Text whose first code point is unit `start` of the prompt, with the control tokens `marks` puts
/// in it written as tokens: a list of its text and the tokens (each a token value), or the text
/// when there are none.
fn with_tokens(s: &str, start: usize, marks: &[(usize, String)], cx: &Cx) -> Value {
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
        let Some(&id) = cx.names.by_text.get(name) else {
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
pub(crate) fn piece_controls(pieces: &[Value], enc: &Encoder) -> Vec<(usize, String)> {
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
    hex: String,
}

type DecodedReply = Option<(String, Vec<(usize, String)>)>;
type ReplyTextCache = HashMap<(Vec<u32>, Vec<u32>), DecodedReply, ahash::RandomState>;

/// Prefix + decoded-reply cache kept on `RunCache` across turns for `publisher::check`.
pub(crate) struct PublisherCache {
    enc_id: String,
    safe: bool,
    window: Option<usize>,
    media: HashMap<(&'static str, bool), Vec<u8>>,
    parts: Vec<Value>,
    marks: Vec<(usize, String)>,
    checkpoints: Vec<WalkCheckpoint>,
    /// Cached `reply_text` by `(ids, stops)` so past replies are decoded once per agent session.
    reply_texts: ReplyTextCache,
}

fn part_same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => **x == **y,
        (Value::Frag(x), Value::Frag(y)) => Rc::ptr_eq(x, y),
        (Value::Map(x), Value::Map(y)) => Rc::ptr_eq(x, y),
        (Value::List(x), Value::List(y)) => Rc::ptr_eq(x, y),
        _ => crate::memo::same(a, b),
    }
}

fn checkpoint_matches(
    cp: &WalkCheckpoint,
    prev_parts: &[Value],
    cur_parts: &[Value],
    prev_marks: &[(usize, String)],
    cur_marks: &[(usize, String)],
) -> bool {
    if cp.byte == 0 {
        if cp.part > cur_parts.len() || cp.part > prev_parts.len() {
            return false;
        }
    } else if cp.part >= cur_parts.len() || cp.part >= prev_parts.len() {
        return false;
    }
    if cur_marks.len() < cp.mark || prev_marks.len() < cp.mark {
        return false;
    }
    if cur_marks[..cp.mark] != prev_marks[..cp.mark] {
        return false;
    }
    if cp.mark < cur_marks.len() && cur_marks[cp.mark].0 < cp.pos {
        return false;
    }
    for i in 0..cp.part {
        if !part_same(&prev_parts[i], &cur_parts[i]) {
            return false;
        }
    }
    if cp.byte > 0 {
        let (Value::Str(ps), Value::Str(cs)) = (&prev_parts[cp.part], &cur_parts[cp.part]) else {
            return false;
        };
        if cs.len() < cp.byte || ps.len() < cp.byte || cs.as_bytes()[..cp.byte] != ps.as_bytes()[..cp.byte] {
            return false;
        }
    }
    true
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
    mut cache_slot: Option<&mut Option<PublisherCache>>,
) -> Result<Value, String> {
    let enc = cx.enc;
    let replies: Vec<Reply> = replies.iter().map(reply_of).collect::<Result<_, _>>()?;
    let publisher = if matches!(controls, Value::None | Value::Undef)
        && !cx.safe
        && parts.len() == 1
        && let Value::Str(cs) = &parts[0]
        && let Some(Some(prev)) = cache_slot.as_deref()
        && prev.enc_id == enc.identity
        && prev.safe == cx.safe
        && prev.parts.len() == 1
        && let Value::Str(ps) = &prev.parts[0]
        && cs.len() >= ps.len()
        && cs.as_bytes()[..ps.len()] == ps.as_bytes()[..]
        && !prev.checkpoints.is_empty()
    {
        // Incremental Aho-Corasick scan: reuse all marks strictly before the overlap margin at the
        // end of `prev`, and only scan the new suffix (with a 128-byte overlap for any control
        // token that could straddle the boundary).
        let overlap = 128usize;
        let mut resume_byte = ps.len().saturating_sub(overlap);
        while resume_byte > 0 && !cs.is_char_boundary(resume_byte) {
            resume_byte -= 1;
        }
        let prev_total_chars = prev.checkpoints.last().unwrap().pos;
        let tail_chars = ps[resume_byte..].chars().count();
        let resume_char = prev_total_chars - tail_chars;
        let keep_marks = prev.marks.partition_point(|(at, _)| *at < resume_char);
        let mut marks = Vec::with_capacity(keep_marks + 16);
        marks.extend_from_slice(&prev.marks[..keep_marks]);
        for (off, s) in cx.names.in_text(&cs[resume_byte..], None) {
            marks.push((resume_char + off, s));
        }
        marks
    } else {
        marks_of(parts, controls, cx)
    };
    // The walk: the digest and where it stands at each length a reply recorded, then at the end.
    let mut lens: Vec<usize> = replies
        .iter()
        .filter_map(|r| r.at.as_ref().map(|(len, _)| *len))
        .collect();
    lens.sort_unstable();
    lens.dedup();
    let mut at: HashMap<usize, (String, usize, usize)> = HashMap::new();
    let mut new_checkpoints: Vec<WalkCheckpoint> = Vec::with_capacity(lens.len() + 1);
    let mut walk = Walk::new(cx, parts, &publisher);
    let mut resumed_from: usize = 0;
    if let Some(Some(prev)) = cache_slot.as_deref()
        && prev.enc_id == enc.identity
        && prev.safe == cx.safe
        && prev.window == cx.window
        && prev.media == cx.media
        && !prev.checkpoints.is_empty()
    {
        // Fast O(1) check on the last checkpoint first (the 99% append-only case), then binary
        // search if the tail changed (e.g. drop_thinking rewrote the previous turn).
        let last_idx = prev.checkpoints.len() - 1;
        let best_idx = if checkpoint_matches(&prev.checkpoints[last_idx], &prev.parts, parts, &prev.marks, &publisher) {
            Some(last_idx)
        } else {
            let p = prev
                .checkpoints
                .partition_point(|cp| checkpoint_matches(cp, &prev.parts, parts, &prev.marks, &publisher));
            p.checked_sub(1)
        };
        if let Some(best_idx) = best_idx {
            for cp in &prev.checkpoints[..=best_idx] {
                // At a text part's end a walk from the start stands before the next part.
                let ended = cp.byte > 0 && matches!(&parts[cp.part], Value::Str(s) if s.len() == cp.byte);
                let (part, byte) = if ended { (cp.part + 1, 0) } else { (cp.part, cp.byte) };
                at.insert(cp.pos, (cp.hex.clone(), part, byte));
                new_checkpoints.push(cp.clone());
            }
            let best = &prev.checkpoints[best_idx];
            walk.pos = best.pos;
            walk.part = best.part;
            walk.byte = best.byte;
            walk.mark = best.mark;
            walk.hasher = best.hasher.clone();
            resumed_from = best.pos;
        }
    }
    let mut missed_len = false;
    for &len in &lens {
        if len <= resumed_from {
            if at.contains_key(&len) {
                continue;
            }
            // A requested length lies strictly before our resumed checkpoint and wasn't cached:
            // restart the walk from 0 to keep exact semantics.
            missed_len = true;
            break;
        }
        if !walk.advance(len - walk.pos) {
            break;
        }
        let digest = hex(&walk.hasher);
        at.insert(len, (digest.clone(), walk.part, walk.byte));
        new_checkpoints.push(WalkCheckpoint {
            pos: walk.pos,
            part: walk.part,
            byte: walk.byte,
            mark: walk.mark,
            hasher: walk.hasher.clone(),
            hex: digest,
        });
    }
    if missed_len {
        at.clear();
        new_checkpoints.clear();
        walk = Walk::new(cx, parts, &publisher);
        for &len in &lens {
            if !walk.advance(len - walk.pos) {
                break;
            }
            let digest = hex(&walk.hasher);
            at.insert(len, (digest.clone(), walk.part, walk.byte));
            new_checkpoints.push(WalkCheckpoint {
                pos: walk.pos,
                part: walk.part,
                byte: walk.byte,
                mark: walk.mark,
                hasher: walk.hasher.clone(),
                hex: digest,
            });
        }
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
        walk.advance(total - walk.pos);
    }
    let end_hex = hex(&walk.hasher);
    if new_checkpoints.last().is_none_or(|c| c.pos < walk.pos) {
        // When the walk ended right at the end of a trailing string part, normalize `(part = len, byte = 0)`
        // to `(part = len - 1, byte = last_str.len())` so an append to that string matches on the next turn!
        // Empty texts at the end hold nothing of it: the prompt ends where its last unit does.
        let (mut end_part, mut end_byte) = (walk.part, walk.byte);
        if end_byte == 0 && end_part == parts.len() {
            while end_part > 0 && matches!(&parts[end_part - 1], Value::Str(s) if s.is_empty()) {
                end_part -= 1;
            }
            if end_part > 0
                && let Value::Str(last) = &parts[end_part - 1]
            {
                (end_part, end_byte) = (end_part - 1, last.len());
            }
        }
        new_checkpoints.push(WalkCheckpoint {
            pos: walk.pos,
            part: end_part,
            byte: end_byte,
            mark: walk.mark,
            hasher: walk.hasher.clone(),
            hex: end_hex.clone(),
        });
    }
    // Each reply: where its span is (its part, and the bytes it takes from where its prompt ends).
    let mut reply_texts = cache_slot
        .as_deref_mut()
        .and_then(|opt| opt.as_mut())
        .filter(|prev| prev.enc_id == enc.identity)
        .map(|prev| std::mem::take(&mut prev.reply_texts))
        .unwrap_or_default();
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
            let cached_rt = if cache_slot.is_some() {
                let key = (r.ids.clone(), r.stops.clone());
                if let Some(hit) = reply_texts.get(&key) {
                    hit.clone()
                } else {
                    let computed = reply_text(enc, &cx.names, &r.ids, &r.stops)?;
                    if reply_texts.len() < 4096 {
                        reply_texts.insert(key, computed.clone());
                    }
                    computed
                }
            } else {
                reply_text(enc, &cx.names, &r.ids, &r.stops)?
            };
            let Some((text, own)) = cached_rt else {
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
    if let Some(slot) = cache_slot {
        *slot = Some(PublisherCache {
            enc_id: enc.identity.clone(),
            safe: cx.safe,
            window: cx.window,
            media: cx.media.clone(),
            parts: parts.to_vec(),
            marks: publisher.clone(),
            checkpoints: new_checkpoints,
            reply_texts,
        });
    }
    if *VERIFY_PUBLISHER.get_or_init(|| std::env::var_os("AFFORDANCE_RENDER_VERIFY").is_some()) && resumed_from > 0 {
        let mut ref_walk = Walk::new(cx, parts, &publisher);
        let ref_total: usize = parts
            .iter()
            .map(|p| match p {
                Value::Str(s) => s.chars().count(),
                _ => 1,
            })
            .sum();
        ref_walk.advance(ref_total);
        assert_eq!(total, ref_total, "cached publisher::check total differs");
        assert_eq!(end_hex, hex(&ref_walk.hasher), "cached publisher::check digest differs");
    }
    let mut m = Map::default();
    m.insert(Rc::from("len"), Value::Int(total as i64));
    m.insert(Rc::from("digest"), Value::str(&end_hex));
    m.insert(
        Rc::from("kept"),
        Value::list(kept.iter().map(|i| Value::Int(*i as i64)).collect()),
    );
    if splice {
        // The parts cut around each kept reply's span (its text is in one text part). In a safe
        // program given the format's control tokens, each piece of text is written with them as
        // token values (`with_tokens`), the rest as text.
        let tokens = cx.safe && matches!(controls, Value::List(_));
        let mut starts = vec![0usize; parts.len() + 1];
        for (k, p) in parts.iter().enumerate() {
            starts[k + 1] = starts[k]
                + match p {
                    Value::Str(s) => s.chars().count(),
                    _ => 1,
                };
        }
        let text = |k: usize, from: usize, to: usize| -> Option<Value> {
            let Value::Str(s) = &parts[k] else { return None };
            (to > from).then(|| {
                if tokens {
                    with_tokens(&s[from..to], starts[k] + s[..from].chars().count(), &publisher, cx)
                } else {
                    Value::str(&s[from..to])
                }
            })
        };
        // (A part left whole keeps its place, empty or not: a caller indexes the parts.)
        let whole = |k: usize, from: usize| match &parts[k] {
            Value::Str(s) if from == 0 && s.is_empty() => Some(parts[k].clone()),
            Value::Str(s) => text(k, from, s.len()),
            p => Some(p.clone()),
        };
        let (mut out, mut part, mut byte) = (vec![], 0usize, 0usize);
        for i in &kept {
            let (len, _, at_part, end) = spans[*i].unwrap();
            let start = at[&len].2;
            if at_part > part {
                out.extend(whole(part, byte));
                out.extend((part + 1..at_part).filter_map(|k| whole(k, 0)));
                byte = 0;
            }
            out.extend(text(at_part, byte, start));
            let mut r = Map::default();
            r.insert(Rc::from("reply"), Value::Int(*i as i64));
            out.push(Value::map(r));
            (part, byte) = (at_part, end);
        }
        if part < parts.len() {
            out.extend(whole(part, byte));
            out.extend((part + 1..parts.len()).filter_map(|k| whole(k, 0)));
        }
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
