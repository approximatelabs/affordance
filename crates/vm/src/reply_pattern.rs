//! Reading tool calls in a format no parser was written for, from how the format itself writes
//! one.
//!
//! A model's chat format writes an assistant turn's tool calls into the prompt, and a model
//! trained on it writes its own calls the same way. So the format is asked to write calls whose
//! every piece is a string that occurs nowhere else (`views/template_apps/chat.tsx`,
//! `callProbe`): one call with one argument, one with two, one with a number, one with none,
//! and two calls. Where the pieces land is known, and what lies between them is the format's
//! own writing. `Pattern::derive` turns those texts into a pattern; `Pattern::read` matches a
//! reply against it.
//!
//! Two ways of writing arguments are recognized: as one JSON object (`{"city": "Oslo"}`), or as
//! key and value pairs in the format's own markup (`<parameter=city>Oslo</parameter>`,
//! `city="Oslo"`). Pair values are text, typed by the tool's schema as XML-style values are.
use crate::reply::Call;
use crate::reply_formats::Parts;
use serde_json::{Value as J, json};

/// The marks the probe's pieces begin with (private-use characters), each followed by a digit.
const NAME: char = '\u{E010}';
const KEY: char = '\u{E020}';
const VALUE: char = '\u{E030}';
const ID: char = '\u{E040}';
fn mark(kind: char, i: u8) -> String {
    format!("{kind}{i}")
}

#[derive(Debug, Clone, PartialEq)]
enum Piece {
    /// The format's own text. Matched ignoring differences in white space.
    Lit(String),
    Name,
    Id,
    /// The arguments as one JSON object.
    Json,
    /// The arguments as pairs: `key` `open` value, then `between` before the next pair.
    Pairs(Pairs),
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Pairs {
    /// Between a key and its value.
    open: String,
    /// Between one value and the next key.
    between: String,
    /// Around a string value (empty: a string is written bare, like any value).
    quote: (String, String),
}

/// How a format writes an assistant turn's tool calls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pattern {
    head: String,
    call: Vec<Piece>,
    /// A call without arguments, where the format writes it differently.
    bare: Option<Vec<Piece>>,
    between: String,
    tail: String,
    /// The marks around thinking, if the format writes thinking.
    think: Option<(String, String)>,
    /// Where the tool's name is in a call id, for a format that writes ids and no names
    /// (Kimi: `functions.{name}:{index}`).
    id_name: Option<(String, String)>,
}

/// The call text with its marks renumbered from call 1's to call 2's.
fn second(text: &str) -> String {
    text.replace(&mark(NAME, 1), &mark(NAME, 2))
        .replace(&mark(KEY, 1), &mark(KEY, 2))
        .replace(&mark(VALUE, 1), &mark(VALUE, 2))
        .replace(&mark(ID, 0), &mark(ID, 1))
}

fn common_suffix(a: &str, b: &str) -> usize {
    let n: usize = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    n
}

/// Split `text` at the marks into literal pieces and holes. `args` is the byte range of the
/// arguments (already located) and the piece that stands for them.
fn pieces(text: &str, args: Option<(std::ops::Range<usize>, Piece)>) -> Vec<Piece> {
    let mut out = vec![];
    let mut lit = String::new();
    let mut i = 0;
    while i < text.len() {
        if let Some((range, piece)) = &args
            && i == range.start
        {
            out.push(Piece::Lit(std::mem::take(&mut lit)));
            out.push(piece.clone());
            i = range.end;
            continue;
        }
        let c = text[i..].chars().next().unwrap();
        let hole = match c {
            NAME => Some(Piece::Name),
            ID => Some(Piece::Id),
            _ => None,
        };
        match hole {
            Some(piece) => {
                out.push(Piece::Lit(std::mem::take(&mut lit)));
                out.push(piece);
                // The mark and its digit (a mark with no digit after it is just the mark).
                i += c.len_utf8();
                if text[i..].starts_with(|d: char| d.is_ascii_digit()) {
                    i += 1;
                }
            }
            None => {
                lit.push(c);
                i += c.len_utf8();
            }
        }
    }
    out.push(Piece::Lit(lit));
    out.retain(|p| !matches!(p, Piece::Lit(s) if s.is_empty()));
    out
}

impl Pattern {
    /// The pattern from the probe a template app measured (`callProbe`): `one` (one call, one
    /// string argument), `pair` (two arguments), `number` (a number argument), `none` (no
    /// arguments), `two` (two calls), each the text the format wrote or null; `think`, the marks
    /// around thinking; `id_name`, the text before and after a tool's name in a call id.
    pub fn derive(probe: &J) -> Result<Pattern, String> {
        // A format that writes JSON in ASCII writes a mark as its escape (`\\ue010`): read back.
        let unescaped: std::collections::HashMap<&str, String> = ["one", "pair", "number", "none", "two"]
            .into_iter()
            .filter_map(|k| Some((k, unescape_marks(probe[k].as_str()?))))
            .collect();
        // A past turn's thinking, written empty before its calls, is not part of how a call is
        // written: it is cut from every text, and says what the marks around thinking are.
        let thinking = unescaped.get("one").and_then(|one| empty_thinking(one));
        // Or the format opens thinking before the calls and ends it as it ends a turn (a channel
        // of its own): the opener is cut, and a call's own beginning ends the thinking.
        let opener = probe["think"][0]
            .as_str()
            .filter(|open| !open.trim().is_empty() && thinking.is_none())
            .filter(|open| unescaped.get("one").is_some_and(|one| one.starts_with(open)))
            .map_or(0, str::len);
        // The opener is cut by its length, also from a text that begins otherwise: back to where
        // a character begins.
        let cut = |s: &str| {
            (0..=opener.min(s.len()))
                .rev()
                .find(|at| s.is_char_boundary(*at))
                .unwrap_or(0)
        };
        let text = |k: &str| {
            unescaped
                .get(k)
                .map(|s| &s[empty_thinking(s).map_or(cut(s), |(length, _)| length)..])
                .filter(|s| !s.is_empty())
        };
        let one = text("one").ok_or("the format wrote no tool call")?;
        let (k1, v1) = (mark(KEY, 1), mark(VALUE, 1));
        let (at_key, at_value) = (
            one.find(&k1).ok_or("the format did not write an argument's name")?,
            one.find(&v1).ok_or("the format did not write an argument's value")?,
        );
        // The arguments as one JSON object: the braces around the key and the value.
        let object = one[..at_key].rfind('{').and_then(|open| {
            let close = at_value + v1.len() + one[at_value + v1.len()..].find('}')? + 1;
            (serde_json::from_str::<J>(one.get(open..close)?).ok()? == json!({k1.clone(): v1.clone()}))
                .then_some(open..close)
        });
        let args = match object {
            Some(range) => (range, Piece::Json),
            None => {
                let pair = text("pair").ok_or("the format writes arguments as pairs, and did not write two")?;
                let (k2, v2) = (mark(KEY, 2), mark(VALUE, 2));
                let at = |s: &str| pair.find(s).ok_or("the format did not write both arguments");
                let (pk1, pv1, pk2) = (at(&k1)?, at(&v1)?, at(&k2)?);
                at(&v2)?;
                if !(pk1 < pv1 && pv1 < pk2) {
                    return Err("the format wrote two arguments out of order".into());
                }
                let mut pairs = Pairs {
                    open: pair[pk1 + k1.len()..pv1].to_string(),
                    between: pair[pv1 + v1.len()..pk2].to_string(),
                    quote: Default::default(),
                };
                // A number is written without what surrounds a string: that is the quote.
                if let Some(number) = text("number")
                    && let Some(nk) = number.find(&k1)
                    && let Some(n7) = number[nk..].find('7').map(|i| nk + i)
                {
                    let bare_open = &number[nk + k1.len()..n7];
                    let (after_string, after_number) = (&one[at_value + v1.len()..], &number[n7 + 1..]);
                    if pairs.open.starts_with(bare_open) && after_string.ends_with(after_number) {
                        let open = pairs.open[bare_open.len()..].to_string();
                        let close = after_string[..after_string.len() - after_number.len()].to_string();
                        if !open.is_empty() && pairs.between.starts_with(&close) {
                            pairs.open = bare_open.to_string();
                            pairs.between = pairs.between[close.len()..].to_string();
                            pairs.quote = (open, close);
                        }
                    }
                }
                let end = at_value + v1.len() + pairs.quote.1.len();
                (at_key..end, Piece::Pairs(pairs))
            }
        };
        // Two calls are head, call, between, call, tail. The second call is the first with its
        // marks renumbered, so the text repeats with a period: the distance between the two
        // calls' first marks. Where exactly a call begins within that period is a choice (the
        // text before a call and the text after one may share characters); it is put after a
        // character that closes something, so the pieces read as the format's own units.
        let closes = |c: char| c.is_whitespace() || ">]})|".contains(c);
        let (mut head, mut end, mut between) = (0, one.len(), String::new());
        let first_mark = [mark(NAME, 1), mark(ID, 0), k1.clone()]
            .into_iter()
            .filter_map(|m| one.find(&m).map(|at| (at, m)))
            .min();
        if let Some(two) = text("two")
            && let Some((_, m1)) = &first_mark
            && let Some((first, later)) = two.find(m1).zip(two.find(&second(m1)))
            && later < first
        {
            return Err("the format wrote the second of two calls before the first".into());
        }
        if let Some(two) = text("two")
            && let Some((p1, m1)) = first_mark
            && two.find(&m1) == Some(p1)
            && let Some(p2) = two.find(&second(&m1))
        {
            let period = p2 - p1;
            let shared = common_suffix(&second(&two[..p1]), &two[..p2]).min(period).min(p1);
            let leftmost = p1 - shared;
            // The text before the first call may differ from the text before a single one.
            let mut starts = (leftmost..=p1).filter(|at| two.is_char_boundary(*at) && one.is_char_boundary(*at));
            let start = starts
                .clone()
                .find(|at| *at == 0 || two[..*at].chars().next_back().is_some_and(closes))
                .or(starts.next())
                .unwrap_or(p1);
            let same = one[start..]
                .char_indices()
                .zip(two[start..].chars())
                .find(|((_, a), b)| a != b)
                .map_or(one.len() - start, |((n, _), _)| n)
                .min(period);
            let least = args.0.end.saturating_sub(start);
            let length = (least..=same)
                .rev()
                .filter(|n| one.is_char_boundary(start + n))
                .find(|n| *n > 0 && one[..start + n].chars().next_back().is_some_and(closes))
                .unwrap_or(same.max(least));
            if start <= args.0.start && start + length <= one.len() && start + period >= start + length {
                head = start;
                end = start + length;
                between = two.get(end..start + period).unwrap_or_default().to_string();
            }
        }
        let (body, tail) = (&one[head..end], &one[end..]);
        // Splitting the call would never get past arguments that end where they begin, or before.
        if args.0.end <= args.0.start && args.0.start < end {
            return Err("the format wrote an argument's value before its name".into());
        }
        let (start, end) = (args.0.start - head, args.0.end.saturating_sub(head));
        let call = pieces(body, Some((start..end, args.1)));
        let has = |p: &Piece| call.contains(p);
        let id_name = probe["id_name"]
            .as_array()
            .and_then(|a| Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string())));
        let named = has(&Piece::Name) || (has(&Piece::Id) && id_name.is_some());
        if !named {
            return Err("the format did not write the tool's name".into());
        }
        // A call with no arguments, written with the same head and tail.
        let bare = text("none")
            .filter(|none| none.len() >= head + tail.len() && none.starts_with(&one[..head]) && none.ends_with(tail))
            .map(|none| pieces(&none[head..none.len() - tail.len()], None))
            .filter(|bare| *bare != call && !bare.is_empty());
        Ok(Pattern {
            head: one[..head].to_string(),
            call,
            bare,
            between,
            tail: tail.to_string(),
            think: probe["think"]
                .as_array()
                .and_then(|a| Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string())))
                .filter(|(_, close)| !close.trim().is_empty())
                .or(thinking.map(|(_, marks)| marks)),
            id_name,
        })
    }

    /// The parts of a reply written in this pattern.
    pub fn read(&self, text: &str, in_think: bool) -> Parts {
        let mut parts = Parts {
            think_closed: true,
            ..Default::default()
        };
        let mut rest = text;
        if let Some((open, close)) = &self.think {
            let (open, close) = (open.trim(), close.trim());
            let begun = !open.is_empty() && rest.trim_start().starts_with(open);
            if in_think || begun {
                let body = if begun { &rest.trim_start()[open.len()..] } else { rest };
                match body.find(close) {
                    Some(at) => {
                        parts.think = Some(body[..at].trim().to_string());
                        rest = &body[at + close.len()..];
                    }
                    // Thinking that a call ends: it runs up to where the call begins.
                    None => match self.anchor().and_then(|anchor| body.find(anchor)) {
                        Some(at) => {
                            parts.think = Some(body[..at].trim().to_string());
                            rest = &body[at..];
                        }
                        None => {
                            parts.think = Some(body.trim().to_string());
                            parts.think_closed = false;
                            return parts;
                        }
                    },
                }
            }
        }
        // The calls begin at the first text the format writes before one.
        let anchor = self.anchor();
        let begins_with_hole =
            self.head.trim().is_empty() && !matches!(self.call.first(), Some(Piece::Lit(s)) if !s.trim().is_empty());
        let start = match anchor {
            Some(_) if begins_with_hole => Some(0),
            Some(anchor) => rest.find(anchor),
            None => None,
        };
        let Some(start) = start else {
            parts.prose = rest.trim().to_string();
            return parts;
        };
        let mut at = start;
        let matched = (|| -> Result<Vec<Call>, String> {
            at = lit(rest, at, &self.head).ok_or("the calls do not begin as the format writes them")?;
            let mut calls = vec![];
            // (A call names its tool, so each takes some of the text.)
            let (mut call, mut next) = self.call_at(rest, at)?;
            loop {
                calls.push(call);
                at = next;
                // Another call follows where the format's text between calls does or, where that is
                // white space, where one can be read.
                (call, next) = if self.between.trim().is_empty() {
                    let Ok(more) = self.call_at(rest, at) else { break };
                    more
                } else {
                    let Some(after) = lit(rest, at, &self.between) else {
                        break;
                    };
                    self.call_at(rest, after)?
                };
            }
            // The tail may be missing: the reply's stop token is cut off, and often is the tail.
            at = lit(rest, at, &self.tail).unwrap_or(at);
            Ok(calls)
        })();
        match matched {
            Ok(calls) => {
                parts.prose = rest[..start].trim().to_string();
                parts.calls = calls;
                parts.trailing = rest[at..].trim().to_string();
            }
            Err(error) if begins_with_hole => {
                // A reply that is not a call at all.
                let _ = error;
                parts.prose = rest.trim().to_string();
            }
            Err(error) => {
                parts.prose = rest[..start].trim().to_string();
                parts.errors.push(error);
            }
        }
        parts
    }

    /// The first text the format writes before a call.
    fn anchor(&self) -> Option<&str> {
        std::iter::once(self.head.as_str())
            .chain(self.call.iter().filter_map(|p| match p {
                Piece::Lit(s) => Some(s.as_str()),
                _ => None,
            }))
            .map(str::trim)
            .find(|s| !s.is_empty())
    }

    /// One call at `at`, with arguments or as the format writes one without: the call, and where it
    /// ends.
    fn call_at(&self, text: &str, at: usize) -> Result<(Call, usize), String> {
        self.one(text, at, &self.call).or_else(|error| match &self.bare {
            Some(bare) => self.one(text, at, bare).map_err(|_| error),
            None => Err(error),
        })
    }

    /// One call at `at`, written as `call`: the call, and where it ends.
    fn one(&self, text: &str, mut at: usize, call: &[Piece]) -> Result<(Call, usize), String> {
        let (mut name, mut id, mut args) = (None, None, json!({}));
        // A format that writes an argument as an element named after its key writes the key
        // again to close it: text after a pair has the last key where the probe's key was.
        let key_mark = mark(KEY, 1);
        let mut last_key = String::new();
        let keyed = |s: &str, key: &str| s.replace(&key_mark, key);
        for (i, piece) in call.iter().enumerate() {
            // What a hole's text runs up to: the next literal.
            let next = call[i + 1..].iter().find_map(|p| match p {
                Piece::Lit(s) if !s.trim().is_empty() => Some(s.trim()),
                _ => None,
            });
            let until = |from: usize| -> usize {
                let stops = [next, Some(self.between.trim()), Some(self.tail.trim())];
                let stops = stops.into_iter().flatten().filter(|s| !s.is_empty());
                stops.fold(text.len(), |end, s| {
                    find_to(text, from, end, first_run(s)).unwrap_or(end)
                })
            };
            match piece {
                // The token that stopped the reply is cut off, and may be the last of the call's text.
                // What is before it has to say that the arguments are over: JSON does, and text that
                // no further pair goes on from. A call with none is the beginning of one with some.
                Piece::Lit(s) if i + 1 == call.len() => {
                    let s = keyed(s, &last_key);
                    let stop = stop_token(&s);
                    let over = call[..i].iter().any(|p| match p {
                        Piece::Json => true,
                        Piece::Pairs(pairs) => lit(&keyed(&pairs.between, &last_key), 0, &s[..stop]).is_none(),
                        _ => false,
                    });
                    at = lit(text, at, &s)
                        .or_else(|| lit_to_end(text, at, &s, stop).filter(|_| over))
                        .ok_or_else(|| format!("expected {:?} to end the call", s.trim()))?
                }
                Piece::Lit(s) => {
                    let s = keyed(s, &last_key);
                    at = lit(text, at, &s).ok_or_else(|| format!("expected {:?} in the call", s.trim()))?
                }
                Piece::Name => {
                    at += text[at..].len() - text[at..].trim_start().len();
                    let end = at
                        + text[at..]
                            .find(|c: char| !(c.is_alphanumeric() || "_-.:/".contains(c)))
                            .unwrap_or(text.len() - at);
                    if end == at {
                        return Err("the call names no tool".into());
                    }
                    name = Some(text[at..end].to_string());
                    at = end;
                }
                Piece::Id => {
                    let end = until(at);
                    id = Some(text[at..end].trim().to_string());
                    at = end;
                }
                Piece::Json => {
                    let from = at + (text[at..].len() - text[at..].trim_start().len());
                    let mut values = serde_json::Deserializer::from_str(&text[from..]).into_iter::<J>();
                    match values.next() {
                        Some(Ok(value)) if value.is_object() => {
                            args = value;
                            at = from + values.byte_offset();
                        }
                        _ => return Err("the call's arguments are not a JSON object".into()),
                    }
                }
                Piece::Pairs(pairs) => {
                    let mut map = serde_json::Map::new();
                    let open = first_run(&pairs.open);
                    // The text right after the pairs, which ends them.
                    let close = match call.get(i + 1) {
                        Some(Piece::Lit(s)) if !s.trim().is_empty() => Some(s.as_str()),
                        _ => None,
                    };
                    // Where the key at `from` ends: at the text that opens its value, with nothing
                    // before it that ends this call or begins one (a call of no pairs has none of the
                    // next one's).
                    let begins = match self.call.first() {
                        Some(Piece::Lit(s)) if !s.trim().is_empty() => Some(s.as_str()),
                        _ => None,
                    };
                    let key_end_from = |from: usize| {
                        let end = until(from);
                        let end = begins.and_then(|s| find_to(text, from, end, s)).unwrap_or(end);
                        find_to(text, from, end, open)
                    };
                    // Where strings are quoted any other value is JSON; where they are not, one that
                    // starts as a list, an object or a JSON string may be.
                    let quotes = !pairs.quote.0.trim().is_empty();
                    // Where the JSON value at `from` ends, when what ends a value comes next, and otherwise
                    // the least that a value written bare has there: the text that would end one can be
                    // inside a JSON value. White space alone is that text only where another pair follows.
                    let json_end = |from: usize, between: &str, after_pairs: Option<&str>| {
                        if !quotes && !text[from..].trim_start().starts_with(['[', '{', '"']) {
                            return Ok((None, from));
                        }
                        let mut values = serde_json::Deserializer::from_str(&text[from..]).into_iter::<J>();
                        let value = match values.next() {
                            Some(Ok(value)) => value,
                            Some(Err(e)) if quotes && e.is_eof() => return Err("an argument's value is not finished"),
                            _ => return Ok((None, from)),
                        };
                        let end = from + values.byte_offset();
                        let rest = text[end..].trim_start();
                        let next = text.len() - rest.len();
                        let ends = [Some(between), after_pairs, Some(&self.between), Some(&self.tail)];
                        let mut ends = ends.into_iter().flatten().map(first_run).filter(|run| !run.is_empty());
                        // The token that stopped the reply is cut off, and may be the last of what ends the pairs.
                        let stopped = |end: &str| lit_to_end(text, next, end, stop_token(end)).is_some();
                        if ends.any(|run| rest.starts_with(run))
                            || rest.is_empty() && !value.is_number()
                            || !rest.is_empty() && after_pairs.is_some_and(stopped)
                        {
                            return Ok((Some(next), end));
                        }
                        let parted = between.trim().is_empty() && !between.is_empty() && next > end;
                        let key_end = key_end_from(next).filter(|_| parted);
                        let another = key_end.is_some_and(|at| !text[next..at].trim().contains(char::is_whitespace));
                        Ok((another.then_some(end), end))
                    };
                    loop {
                        let key_end = key_end_from(at).ok_or("an argument has no value")?;
                        let key = text[at..key_end].trim().to_string();
                        // The text after this pair, with this pair's key where the format repeats it.
                        let between = keyed(&pairs.between, &key);
                        let after_pairs = next.map(|n| keyed(n, &key));
                        at = lit(text, key_end, &pairs.open).ok_or("an argument has no value")?;
                        // White space the format writes around a value is not part of it.
                        let lead = &pairs.open[pairs.open.trim_end().len()..];
                        if !lead.is_empty() && text[at..].starts_with(lead) {
                            at += lead.len();
                        }
                        let (quote_open, quote_close) = (pairs.quote.0.trim(), pairs.quote.1.trim());
                        let quoted = quotes && text[at..].trim_start().starts_with(quote_open);
                        let (json, least) = match quoted {
                            true => (None, at),
                            false => json_end(at, &between, after_pairs.as_deref())?,
                        };
                        let value = if quoted {
                            let from = at + text[at..].find(quote_open).unwrap() + quote_open.len();
                            let end = text[from..]
                                .find(quote_close)
                                .map(|n| from + n)
                                .ok_or("a string argument is not closed")?;
                            at = end + quote_close.len();
                            J::String(text[from..end].to_string())
                        } else {
                            // Up to the next pair or the end of the pairs, whichever comes first.
                            let more = first_run(&between);
                            let bare_end = || {
                                [
                                    text[least..].find(more).filter(|_| !more.is_empty()).map(|n| least + n),
                                    after_pairs
                                        .as_deref()
                                        .map(first_run)
                                        .filter(|run| !run.is_empty())
                                        .and_then(|run| text[least..].find(run))
                                        .map(|n| least + n),
                                    Some(until(least)),
                                ]
                                .into_iter()
                                .flatten()
                                .min()
                                .unwrap_or(text.len())
                            };
                            let end = json.unwrap_or_else(bare_end);
                            let trail = &between[..between.len() - between.trim_start().len()];
                            let raw = &text[at..end];
                            let raw = match trail.is_empty() {
                                true => raw,
                                false => raw.strip_suffix(trail).unwrap_or(raw),
                            };
                            at = end;
                            // A value written bare where strings are quoted is JSON (a number, a list).
                            match quotes {
                                false => J::String(raw.to_string()),
                                true => serde_json::from_str(raw.trim()).unwrap_or(J::String(raw.trim().to_string())),
                            }
                        };
                        map.insert(key.clone(), value);
                        last_key = key;
                        // Another pair follows where the text between pairs does, with a key and what
                        // opens its value. White space alone parts pairs only after a value that shows
                        // its own end.
                        let after = match between.trim().is_empty() {
                            true => ((quoted || json.is_some()) && !between.is_empty()).then_some(at),
                            false => lit(text, at, &between),
                        };
                        let Some(after) = after else { break };
                        // The text that ends the pairs can begin as the text between them does
                        // (`</parameter>` before `</function>` and before `<parameter=`), and either
                        // can be all of the other's beginning: what is written is the longer.
                        let closed = close.and_then(|close| lit(text, at, &keyed(close, &last_key)));
                        if closed.is_some_and(|end| end > after) || key_end_from(after).is_none() {
                            break;
                        }
                        at = after;
                    }
                    args = J::Object(map);
                }
            }
        }
        let name = match (name, &id, &self.id_name) {
            (Some(name), _, _) => name,
            (None, Some(id), _) if id.is_empty() => return Err("the call names no tool".into()),
            (None, Some(id), Some((before, after))) => id
                .strip_prefix(before.as_str())
                .and_then(|rest| match after.is_empty() {
                    true => Some(rest),
                    false => rest.rfind(after.as_str()).map(|n| &rest[..n]),
                })
                .filter(|name| !name.is_empty())
                .ok_or_else(|| format!("the call id {id:?} does not name a tool"))?
                .to_string(),
            _ => return Err("the call names no tool".into()),
        };
        Ok((Call { name, args, id }, at))
    }
}

/// `\uE0xx` escapes of the probe's marks, as the marks.
fn unescape_marks(text: &str) -> String {
    static ESCAPE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\\u(e0[1-4][0-9a-f])").unwrap());
    ESCAPE
        .replace_all(text, |c: &regex::Captures| {
            char::from_u32(u32::from_str_radix(&c[1], 16).unwrap())
                .unwrap()
                .to_string()
        })
        .into_owned()
}

/// An empty thinking block at the start of a turn's text (`<think>\n\n</think>`, or its close
/// alone when the prompt opened it): its length, and the marks that open and close thinking.
fn empty_thinking(text: &str) -> Option<(usize, (String, String))> {
    static EMPTY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^\s*(?:<([\w:|]*think[\w:|]*)>\s*)?(</[\w:|]*think[\w:|]*>)\s*").unwrap()
    });
    let found = EMPTY.captures(text)?;
    let close = found[2].to_string();
    let open = found
        .get(1)
        .map_or_else(|| close.replacen("</", "<", 1), |name| format!("<{}>", name.as_str()));
    Some((found[0].len(), (open, close)))
}

/// The first run of non-space text in a literal: what marks where it begins in a reply.
fn first_run(s: &str) -> &str {
    let s = s.trim_start();
    &s[..s.find(char::is_whitespace).unwrap_or(s.len())]
}

/// Where `what` first starts at or after `from`, and no later than `to`.
fn find_to(text: &str, from: usize, to: usize, what: &str) -> Option<usize> {
    let mut end = text.len().min(to + what.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let found = from + text.get(from..end)?.find(what)?;
    (found <= to).then_some(found)
}

/// Where the token that ends `s` begins (`</tool_call>`, `[END]`, `<｜end｜>`): its end when the last
/// of it is no such token.
fn stop_token(s: &str) -> usize {
    let s = s.trim_end();
    let open = match s.chars().next_back() {
        Some('>') => '<',
        Some(']') => '[',
        _ => return s.len(),
    };
    let inside = |c: char| c.is_alphanumeric() || "/|｜_▁-.:".contains(c);
    s.rfind(open)
        .filter(|at| {
            let name = &s[at + 1..s.len() - 1];
            name.chars().all(inside) && name.contains(char::is_alphanumeric)
        })
        .unwrap_or(s.len())
}

/// The end of a text that runs out part-way through `want`, once it has all of it up to `least`.
fn lit_to_end(text: &str, at: usize, want: &str, least: usize) -> Option<usize> {
    let from = lit(text, at, &want[..least])?;
    let mut rest = want[least..].chars().filter(|c| !c.is_whitespace());
    let mut have = text[from..].chars().filter(|c| !c.is_whitespace());
    have.all(|c| rest.next() == Some(c)).then_some(text.len())
}

/// Match the format's text `want` at `at`, ignoring differences in white space: where it ends.
fn lit(text: &str, at: usize, want: &str) -> Option<usize> {
    let mut rest = text[at..].char_indices().peekable();
    let mut end = at;
    for w in want.chars().filter(|c| !c.is_whitespace()) {
        loop {
            let (i, c) = rest.next()?;
            if c.is_whitespace() {
                continue;
            }
            if c != w {
                return None;
            }
            end = at + i + c.len_utf8();
            break;
        }
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_width_call_stops_instead_of_looping_forever() {
        let probe = json!({
            "one": "\u{E040}0 \u{E020}1 \u{E030}1!",
            "pair": "\u{E040}0 \u{E020}1 \u{E030}1 ; \u{E020}2 \u{E030}2!",
            "number": "\u{E040}0 \u{E020}1 7!",
            "id_name": ["", ""],
        });
        let pat = Pattern::derive(&probe).unwrap();
        let r = pat.read("hello!", false);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].name, "hello");
        assert!(r.trailing.is_empty());
        // (Without the text that ends a call it is none.)
        let text = pat.read("hello", false);
        assert!(text.calls.is_empty() && text.prose == "hello", "{text:?}");
        let two = pat.read("go a b!stop a b!", false);
        assert_eq!(two.calls.len(), 2);
        let none = pat.read("", false);
        assert!(none.calls.is_empty() && none.prose.is_empty() && none.errors.is_empty());
    }

    #[test]
    fn calls_of_any_number_of_pairs_are_read_whatever_text_ends_them() {
        // Each format: before a call's name, after it, before a key, between it and its value, around
        // a string, after a value, between pairs, and after the pairs.
        let formats = [
            [
                "<tool_call>\n<function=",
                ">\n",
                "<parameter=",
                ">\n",
                "",
                "\n</parameter>",
                "\n",
                "\n</function>\n</tool_call>",
            ],
            [
                "<tool_call>",
                "\n",
                "<arg_key>",
                "</arg_key>\n<arg_value>",
                "",
                "</arg_value>",
                "\n",
                "\n</tool_call>",
            ],
            [
                "<｜DSML｜invoke name=\"",
                "\">\n",
                "<｜DSML｜parameter name=\"",
                "\">",
                "",
                "</｜DSML｜parameter>",
                "\n",
                "\n</｜DSML｜invoke>",
            ],
            [
                "<start_function_call>call:",
                "{",
                "",
                ":",
                "<escape>",
                "",
                ",",
                "}<end_function_call>",
            ],
            ["[", "(", "", "=", "\"", "", ", ", ")]"],
            ["呼び:", "《", "〈", "＝", "", "〉", "・", "》"],
            // The end begins as the text between pairs does, and goes on or stops there.
            ["call ", " ", "", "=", "", "", "|", "||"],
            ["call ", " ", "", "=", "", ";", "\n", ";;"],
            ["call ", " ", "", "=", "", ";", "\n", ""],
            // White space alone between pairs.
            ["<call name=\"", "\" ", "", "=", "\"", "", " ", "/>"],
        ];
        for [open, named, before, value, quote, after, between, close] in formats {
            let write = |name: &str, args: &[(&str, &str)], number: bool| {
                let quote = if number { "" } else { quote };
                let pairs = args
                    .iter()
                    .map(|(k, v)| format!("{before}{k}{value}{quote}{v}{quote}{after}"));
                format!("{open}{name}{named}{}{close}", pairs.collect::<Vec<_>>().join(between))
            };
            let (one, two) = (("\u{E020}1", "\u{E030}1"), ("\u{E020}2", "\u{E030}2"));
            let first = write("\u{E010}1", &[one], false);
            let pattern = Pattern::derive(&json!({
                "one": first,
                "pair": write("\u{E010}1", &[one, two], false),
                "number": write("\u{E010}1", &[("\u{E020}1", "7")], true),
                "none": write("\u{E010}1", &[], false),
                "two": format!("{first}\n{}", write("\u{E010}2", &[two], false)),
            }))
            .unwrap();
            let args = [("city", "Oslo"), ("unit", "C 7"), ("k", "é")];
            // Calls of every number of arguments, each before and after one of every other.
            for (a, b) in (0..=3).flat_map(|a| (0..=3).map(move |b| (a, b))) {
                let text = format!(
                    "{}\n{}",
                    write("go", &args[..a], false),
                    write("stop", &args[..b], false)
                );
                let read = pattern.read(&text, false);
                let said = format!("{text:?} is read as {read:?} with {pattern:?}");
                assert!(read.errors.is_empty() && read.trailing.is_empty(), "{said}");
                let calls: Vec<_> = read.calls.iter().map(|c| (c.name.as_str(), &c.args)).collect();
                let object = |n: usize| J::Object(args[..n].iter().map(|(k, v)| (k.to_string(), json!(v))).collect());
                assert_eq!(calls, [("go", &object(a)), ("stop", &object(b))], "{said}");
            }
        }
    }

    /// The probe of a format that writes calls `open` name `named` pairs `close`, with a line between
    /// them, and a pair as `pair` writes it.
    fn probe(open: &str, named: &str, pair: impl Fn(&str, &str) -> String, between: &str, close: &str) -> J {
        let write = |i: usize, args: &[(&str, &str)]| {
            let args: Vec<String> = args.iter().map(|(k, v)| pair(k, v)).collect();
            format!("{open}\u{E010}{i}{named}{}{close}", args.join(between))
        };
        let (one, two) = (("\u{E020}1", "\u{E030}1"), ("\u{E020}2", "\u{E030}2"));
        json!({
            "one": write(1, &[one]),
            "pair": write(1, &[one, two]),
            "number": write(1, &[("\u{E020}1", "7")]),
            "none": write(1, &[]),
            "two": format!("{}\n{}", write(1, &[one]), write(2, &[two])),
        })
    }

    #[test]
    fn a_call_that_stops_before_its_arguments_are_over_is_not_read() {
        let tag = |k: &str, v: &str| format!("<parameter={k}>\n{v}\n</parameter>");
        let qwen = probe(
            "<tool_call>\n<function=",
            ">\n",
            tag,
            "\n",
            "\n</function>\n</tool_call>",
        );
        let arg = |k: &str, v: &str| format!("<arg_key>{k}</arg_key>\n<arg_value>{v}</arg_value>");
        let glm = probe("<tool_call>", "\n", arg, "\n", "\n</tool_call>");
        let first = "<tool_call>\n<function=go>\n<parameter=city>\nOslo\n</parameter>\n</function>\n</tool_call>\n";
        let first_glm =
            "<tool_call>go\n<arg_key>city</arg_key>\n<arg_value>Oslo</arg_value>\n</tool_call>\n<tool_call>stop";
        let go = || ("go", json!({"city": "Oslo"}));
        for (format, first, rest, calls) in [
            // The end of the name, of the call's first line, of an argument: more may have followed.
            (&qwen, first, "<tool_call>\n<function=stop", vec![go()]),
            (&qwen, first, "<tool_call>\n<function=stop>", vec![go()]),
            (&qwen, first, "<tool_call>\n<function=stop>\n</function>", vec![go()]),
            (
                &qwen,
                first,
                "<tool_call>\n<function=stop>\n<parameter=a>\nb",
                vec![go()],
            ),
            (
                &qwen,
                first,
                "<tool_call>\n<function=stop>\n<parameter=a>\nb\n</parameter>",
                vec![go()],
            ),
            (&glm, first_glm, "", vec![go()]),
            (
                &glm,
                first_glm,
                "\n<arg_key>a</arg_key>\n<arg_value>b</arg_value>",
                vec![go()],
            ),
            // All of a call with no arguments, and one that only its last token is missing from.
            (
                &qwen,
                first,
                "<tool_call>\n<function=stop>\n</function>\n</tool_call>",
                vec![go(), ("stop", json!({}))],
            ),
            (
                &qwen,
                first,
                "<tool_call>\n<function=stop>\n<parameter=a>\nb\n</parameter>\n</function>\n",
                vec![go(), ("stop", json!({"a": "b"}))],
            ),
        ] {
            let read = Pattern::derive(format).unwrap().read(&format!("{first}{rest}"), false);
            let found: Vec<_> = read.calls.iter().map(|c| (c.name.as_str(), c.args.clone())).collect();
            assert_eq!(found, calls, "{rest:?} after a call is read as {read:?}");
        }
        // The first of a reply's calls, and one whose arguments are an object of JSON.
        let read = Pattern::derive(&qwen)
            .unwrap()
            .read("<tool_call>\n<function=stop", false);
        assert!(read.calls.is_empty() && read.errors.len() == 1, "{read:?}");
        let object = Pattern::derive(&json!({
            "one": "<call>{\"name\": \"\u{E010}1\", \"arguments\": {\"\u{E020}1\": \"\u{E030}1\"}}</call>",
            "none": "<call>{\"name\": \"\u{E010}1\", \"arguments\": {}}</call>",
        }))
        .unwrap();
        for (reply, calls) in [
            ("<call>{\"name\": \"stop", 0),
            ("<call>{\"name\": \"stop\", \"arguments\": {}", 0),
            ("<call>{\"name\": \"stop\", \"arguments\": {}}", 1),
            ("<call>{\"name\": \"stop\", \"arguments\": {}}</call>", 1),
        ] {
            assert_eq!(object.read(reply, false).calls.len(), calls, "{reply:?}");
        }
    }

    #[test]
    fn a_structured_argument_ends_where_its_json_does() {
        let escaped = |k: &str, v: &str| match v {
            "7" => format!("{k}:{v}"),
            v => format!("{k}:<escape>{v}<escape>"),
        };
        let gemma = probe("<start_function_call>call:", "{", escaped, ",", "}<end_function_call>");
        let bare = probe("call:", "{", |k, v| format!("{k}:{v}"), ",", "}|");
        let named = |k: &str, v: &str| match v {
            "7" => format!("{k}={v}"),
            v => format!("{k}=\"{v}\""),
        };
        let spaced = probe("<call name=\"", "\" ", named, " ", "/>");
        for (format, reply, args) in [
            (
                &gemma,
                "<start_function_call>call:go{a:[1,2],b:3}<end_function_call>",
                json!({"a": [1, 2], "b": 3}),
            ),
            (
                &gemma,
                "<start_function_call>call:go{a:{\"k,}\":[\"}<end_function_call>\",{}]},b:<escape>x,y:z<escape>,c:null}<end_function_call>",
                json!({"a": {"k,}": ["}<end_function_call>", {}]}, "b": "x,y:z", "c": null}),
            ),
            (
                &gemma,
                "<start_function_call>call:go{a:\"x,b:1\",b:[]}<end_function_call>",
                json!({"a": "x,b:1", "b": []}),
            ),
            // What only starts as JSON ends at the format's own text.
            (
                &gemma,
                "<start_function_call>call:go{a:[1,b:3}<end_function_call>",
                json!({"a": "[1", "b": 3}),
            ),
            (
                &gemma,
                "<start_function_call>call:go{a:[1] or so,b:3}<end_function_call>",
                json!({"a": "[1] or so", "b": 3}),
            ),
            // Where strings are not quoted a value is its text, typed by the tool's schema later.
            (
                &bare,
                "call:go{a:[1,{\"b\":2}],b:3}|",
                json!({"a": "[1,{\"b\":2}]", "b": "3"}),
            ),
            (&bare, "call:go{a:\"x\" and,b:3}|", json!({"a": "\"x\" and", "b": "3"})),
            (
                &spaced,
                "<call name=\"go\" a=[1, 2] b=7 c=\"x y\" d=true/>",
                json!({"a": [1, 2], "b": 7, "c": "x y", "d": true}),
            ),
            (&spaced, "<call name=\"go\" a=7 apples/>", json!({"a": "7 apples"})),
        ] {
            let read = Pattern::derive(format).unwrap().read(reply, false);
            let found: Vec<_> = read.calls.iter().map(|c| (c.name.as_str(), &c.args)).collect();
            assert_eq!(found, [("go", &args)], "{reply:?} is read as {read:?}");
        }
    }

    #[test]
    fn derive_refuses_a_format_that_writes_its_second_call_first() {
        let probe = |two: &str| {
            json!({
                "one": "<\u{E010}1 {\"\u{E020}1\":\"\u{E030}1\"}>",
                "two": two,
            })
        };
        for two in [
            "\u{E010}2<\u{E010}1 {\"\u{E020}1\":\"\u{E030}1\"}>",
            "<\u{E010}2 {\"\u{E020}2\":\"\u{E030}2\"}><\u{E010}1 {\"\u{E020}1\":\"\u{E030}1\"}>",
        ] {
            let error = Pattern::derive(&probe(two)).unwrap_err();
            assert_eq!(error, "the format wrote the second of two calls before the first");
        }
    }

    #[test]
    fn a_call_with_no_name_is_none() {
        // A call id that is all the tool's name, and calls parted by more than white space.
        let probe = json!({
            "one": "\u{E040}0 -> {\"\u{E020}1\":\"\u{E030}1\"}",
            "none": "\u{E040}0",
            "two": "\u{E040}0 -> {\"\u{E020}1\":\"\u{E030}1\"};\u{E040}1 -> {\"\u{E020}2\":\"\u{E030}2\"}",
            "id_name": ["", ""],
        });
        let pattern = Pattern::derive(&probe).unwrap();
        let read = pattern.read("", false);
        assert!(
            read.calls.is_empty() && read.errors.is_empty() && read.prose.is_empty(),
            "{read:?}"
        );
        let named = pattern.read("go;stop -> {\"a\":1}", false);
        let calls: Vec<_> = named.calls.iter().map(|c| (c.name.as_str(), c.args.clone())).collect();
        assert_eq!(calls, [("go", json!({})), ("stop", json!({"a": 1}))]);
        // What stands around the name in an id, with no name between.
        let probe = json!({
            "one": "<\u{E040}0>{\"\u{E020}1\":\"\u{E030}1\"}",
            "id_name": ["functions.", ":"],
        });
        let read = Pattern::derive(&probe).unwrap().read("<functions.:0>{}", false);
        assert!(read.calls.is_empty(), "{read:?}");
        assert_eq!(read.errors, ["the call id \"functions.:0\" does not name a tool"]);
    }

    #[test]
    fn derive_refuses_value_before_name_and_reversed_braces_without_panicking() {
        for one in ["[\u{E010}1 \u{E030}1 \u{E020}1]", "[\u{E010}1 \u{E030}1} {\u{E020}1]"] {
            let probe = json!({
                "one": one,
                "pair": "[\u{E010}1 \u{E020}1 \u{E030}1 \u{E020}2 \u{E030}2]",
            });
            let err = Pattern::derive(&probe).unwrap_err();
            assert_eq!(err, "the format wrote an argument's value before its name");
        }
    }

    #[test]
    fn derive_handles_multibyte_char_boundary_between_single_and_double_call() {
        let probe = json!({
            "one": "<\u{FF5C}call:\u{E010}1{\u{E020}1:\u{E030}1}",
            "pair": "<\u{FF5C}call:\u{E010}1{\u{E020}1:\u{E030}1,\u{E020}2:\u{E030}2}",
            "two": "<a>>call:\u{E010}1{\u{E020}1:\u{E030}1}<b>>call:\u{E010}2{\u{E020}2:\u{E030}2}",
        });
        let pat = Pattern::derive(&probe).unwrap();
        assert_eq!(pat.head, "<\u{FF5C}");
        assert_eq!(pat.between, "<b>>");
    }

    #[test]
    fn what_opens_thinking_is_cut_at_a_character_of_a_text_that_begins_otherwise() {
        let probe = json!({
            "one": "<\u{FF5C}{\u{E010}1 \u{E020}1:\u{E030}1}",
            "pair": "\u{FF5C}{\u{E010}1 \u{E020}1:\u{E030}1,\u{E020}2:\u{E030}2}",
            "think": ["<", ">"],
        });
        let pat = Pattern::derive(&probe).unwrap();
        let r = pat.read("\u{FF5C}{go a:1,b:2}", false);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(
            (r.calls[0].name.as_str(), &r.calls[0].args),
            ("go", &json!({"a": "1", "b": "2"}))
        );
    }
}
