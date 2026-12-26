//! YAML as a deployment file is written in it: read into a JSON value, and written from one.
//!
//! What is accepted, and the value it has, is that of the serde-saphyr crate with strict booleans:
//! YAML 1.2, in which only `true` and `false` are booleans, with anchors, aliases, merge keys (`<<`)
//! and the core tags. A key has to be text that no other key of its mapping has, and there is one
//! document. The scanner is a port of the one in granit-parser, that crate's parser; NOTICE.md in
//! `yaml/` has the licence of both.

mod parse;
mod scan;
#[cfg(test)]
mod tests;
mod write;

use crate::media::{base64_decode, base64_encode};
use parse::{Body, Node, Tag};
use serde_json::{Map, Number, Value};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

/// The value of a YAML document. An empty text is null.
pub fn from_str(text: &str) -> Result<Value, Error> {
    let root = parse::document(text).and_then(|root| root.map_or(Ok(Value::Null), |root| value(&root)));
    root.map_err(|e| Error::new(text, e))
}

/// The value as a YAML document in block style. A text is quoted where some reader could take it for
/// something else, one of several lines is a literal block, and a long one is folded.
pub fn to_string(value: &Value) -> String {
    write::document(value)
}

/// Why a text is not a YAML document that has a value: where, what, and the lines around the place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The line, from 1.
    pub line: usize,
    /// The character in the line, from 1.
    pub column: usize,
    /// What is wrong there. It may name a key, and never repeats a value, which may be a secret.
    pub message: String,
    /// The lines around the place, with their numbers and a mark under it. They are the text as it
    /// is written: a caller whose text may hold a secret leaves them out.
    pub excerpt: String,
}

impl Error {
    fn new(text: &str, Bad { message, at }: Bad) -> Error {
        Error {
            line: at.line,
            column: at.column + 1,
            message,
            excerpt: excerpt(text, at),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "line {} column {}: {}\n{}",
            self.line, self.column, self.message, self.excerpt
        )
    }
}

impl std::error::Error for Error {}

/// A place in the text: the character counted from 0, its line from 1 and its column from 0.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mark {
    index: usize,
    line: usize,
    column: usize,
}

/// What is wrong and where.
#[derive(Debug)]
struct Bad {
    message: String,
    at: Mark,
}

fn bad(message: impl Into<String>, at: Mark) -> Bad {
    Bad {
        message: message.into(),
        at,
    }
}

/// The line of `at` with one on each side of it, and a mark under the place.
fn excerpt(text: &str, at: Mark) -> String {
    /// The characters shown of a line, and how many of them stand before the marked one if it is a long one.
    const SHOWN: usize = 100;
    const BEFORE: usize = 60;
    let text = text.replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.split(['\n', '\r']).take(at.line + 1).collect();
    // A line break at the end of the text starts no line that is worth showing.
    if lines.len() > at.line && lines[at.line].is_empty() {
        lines.pop();
    }
    let from = if at.column < SHOWN { 0 } else { at.column - BEFORE };
    let digits = lines.len().to_string().len();
    let mut out = format!("{:digits$} |", "");
    for (i, line) in lines.iter().enumerate().skip(at.line.saturating_sub(2)) {
        let number = i + 1;
        let shown: String = line.chars().skip(from).take(SHOWN).collect();
        let shown = shown.replace(char::is_control, " ");
        out += format!("\n{number:digits$} | {shown}").trim_end();
        if number == at.line {
            out += &format!("\n{:digits$} | {:column$}^", "", "", column = at.column - from);
        }
    }
    out
}

// Values.

fn value(node: &Node) -> Result<Value, Bad> {
    match &node.data.body {
        Body::Scalar(text, plain) => scalar(text, *plain, &node.data.tag, node.at),
        Body::Seq(items) => items.iter().map(value).collect::<Result<_, _>>().map(Value::Array),
        Body::Map(entries) => mapping(entries),
        Body::Recursive => Err(bad("this alias stands inside the value it names", node.at)),
    }
}

fn mapping(entries: &[(Node, Node)]) -> Result<Value, Bad> {
    let mut out = Map::new();
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for (key, node) in entries {
        if is_merge(key) {
            merge(node, &mut merged)?;
            continue;
        }
        let (name, same) = name(key)?;
        // Two keys can also differ in YAML and be one key in JSON: `1` and `"1"`.
        if !seen.insert(same) || out.contains_key(&*name) {
            return Err(duplicate(&name, key.at));
        }
        out.insert(name.into_owned(), value(node)?);
    }
    // What `<<` brings in comes after the mapping's own entries, and never replaces one.
    for (key, node) in merged {
        let (name, same) = name(key)?;
        if seen.insert(same) && !out.contains_key(&*name) {
            out.insert(name.into_owned(), value(node)?);
        }
    }
    Ok(Value::Object(out))
}

/// Whether this key asks for the entries of other mappings.
fn is_merge(key: &Node) -> bool {
    match (&key.data.body, &key.data.tag) {
        (Body::Scalar(text, plain), Tag::None) => *plain && text == "<<",
        (Body::Scalar(text, _), Tag::Merge) => text == "<<",
        _ => false,
    }
}

/// Adds the entries that the value of `<<` brings in: those of a mapping, or of each mapping in a sequence.
fn merge<'n>(node: &'n Node, out: &mut Vec<(&'n Node, &'n Node)>) -> Result<(), Bad> {
    match &node.data.body {
        Body::Scalar(text, plain) if is_null(text, *plain, &node.data.tag) => Ok(()),
        Body::Seq(items) => items.iter().try_for_each(|item| merge(item, out)),
        Body::Map(entries) => {
            let (mut seen, mut names) = (HashSet::new(), HashSet::new());
            let mut deeper = Vec::new();
            for (key, node) in entries {
                if is_merge(key) {
                    merge(node, &mut deeper)?;
                    continue;
                }
                let (name, same) = name(key)?;
                if !seen.insert(same) || !names.insert(name.clone()) {
                    return Err(duplicate(&name, key.at));
                }
                out.push((key, node));
            }
            out.append(&mut deeper);
            Ok(())
        }
        _ => Err(bad(
            "the value of << has to be a mapping or a sequence of mappings",
            node.at,
        )),
    }
}

fn duplicate(name: &str, at: Mark) -> Bad {
    bad(format!("duplicate mapping key: {name}"), at)
}

/// What two keys share exactly if they are the same key: the value of an integer, and otherwise the tag and the text.
#[derive(PartialEq, Eq, Hash)]
enum Same<'n> {
    Whole(bool, u128),
    Text(&'n str),
    Binary(&'n str),
    Tagged(&'n str, &'n str),
}

/// The text of a key, and what makes it that key.
fn name(key: &Node) -> Result<(Cow<'_, str>, Same<'_>), Bad> {
    let Body::Scalar(text, plain) = &key.data.body else {
        return Err(bad("a key has to be text", key.at));
    };
    let tag = &key.data.tag;
    if matches!(tag, Tag::Null) || *plain && looks_null(text) && !matches!(tag, Tag::Text) {
        return Err(bad("a key cannot be null; quote it if it is text", key.at));
    }
    let same = match tag {
        Tag::None if *plain => match whole(text) {
            Some((negative, size)) => Same::Whole(negative, size),
            None => Same::Text(text),
        },
        Tag::None | Tag::Ignored | Tag::Text | Tag::Merge => Same::Text(text),
        Tag::Other(tag) => Same::Tagged(tag, text),
        Tag::Binary => return Ok((binary(text, key.at)?.into(), Same::Binary(text))),
        _ => return Err(bad("a key has to be text, and its tag says it is not", key.at)),
    };
    Ok((text.into(), same))
}

// Scalars.

fn scalar(text: &str, plain: bool, tag: &Tag, at: Mark) -> Result<Value, Bad> {
    if is_null(text, plain, tag) {
        return Ok(Value::Null);
    }
    let finite = |x: f64| match Number::from_f64(x) {
        Some(n) => Ok(Value::Number(n)),
        None => Err(bad("JSON has no number for this value; quote it if it is text", at)),
    };
    match tag {
        Tag::Bool => boolean(text)
            .map(Value::Bool)
            .ok_or_else(|| bad("a boolean is `true` or `false`", at)),
        Tag::Int => integer(text)
            .map(Value::Number)
            .ok_or_else(|| bad("this is not an integer of 64 bits", at)),
        Tag::Float => finite(float(text).ok_or_else(|| bad("this is not a number", at))?),
        Tag::Odd => Err(bad(
            "JSON has no value for a date, a time or an angle; leave out the tag to have text",
            at,
        )),
        Tag::Binary => binary(text, at).map(Value::String),
        Tag::Text => Ok(Value::String(text.into())),
        _ if !plain => Ok(Value::String(text.into())),
        _ => match (boolean(text), integer(text), float(text)) {
            (Some(b), _, _) => Ok(Value::Bool(b)),
            (_, Some(n), _) => Ok(Value::Number(n)),
            (_, _, Some(x)) => finite(x),
            _ => Ok(Value::String(text.into())),
        },
    }
}

/// Whether a scalar is null: by its tag, or by what it says without quotes.
fn is_null(text: &str, plain: bool, tag: &Tag) -> bool {
    match tag {
        Tag::Null => true,
        Tag::None | Tag::Ignored | Tag::Merge | Tag::Other(_) => plain && looks_null(text),
        _ => false,
    }
}

fn looks_null(text: &str) -> bool {
    matches!(text, "" | "~" | "null" | "Null" | "NULL")
}

/// Without the white space of YAML at both ends.
fn trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\r', '\n'])
}

/// Without the sign it may start with.
fn unsigned(text: &str) -> &str {
    text.strip_prefix(['+', '-']).unwrap_or(text)
}

fn boolean(text: &str) -> Option<bool> {
    match trim(text) {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

/// Whether an integer is negative, and its size. It is decimal without leading zeros, or starts with `0x`, `0o` or
/// `0b`, and one `_` may stand between two digits. A size past 128 bits is nothing.
fn whole(text: &str) -> Option<(bool, u128)> {
    let text = trim(text);
    let digits = unsigned(text);
    let (radix, digits) = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &digits[2..]),
        [b'0', b'o' | b'O', ..] => (8, &digits[2..]),
        [b'0', b'b' | b'B', ..] => (2, &digits[2..]),
        [b'0', _, ..] => return None,
        _ => (10, digits),
    };
    let mut size = 0u128;
    let mut after_digit = false;
    for c in digits.chars() {
        if c == '_' && after_digit {
            after_digit = false;
            continue;
        }
        let digit = c.to_digit(radix)?;
        size = size.checked_mul(radix as u128)?.checked_add(digit as u128)?;
        after_digit = true;
    }
    let negative = text.starts_with('-') && size != 0;
    (after_digit && !(negative && size > 1 << 127)).then_some((negative, size))
}

/// An integer of 64 bits, with a sign if it is written with `-`.
fn integer(text: &str) -> Option<Number> {
    match whole(text)? {
        (false, size) => Some(u64::try_from(size).ok()?.into()),
        (true, size) => Some(i64::try_from(0i128.checked_sub_unsigned(size)?).ok()?.into()),
    }
}

/// A float in decimal, or `.inf` or `.nan`. A decimal that starts with a digit may be past the range of a double.
fn float(text: &str) -> Option<f64> {
    let text = trim(text);
    let body = unsigned(text);
    match body {
        ".nan" | ".NaN" | ".NAN" => Some(f64::NAN),
        ".inf" | ".Inf" | ".INF" => Some(f64::INFINITY),
        _ if is_decimal(body) => {
            let x: f64 = text.parse().ok()?;
            (x.is_finite() || !body.starts_with('.')).then_some(x)
        }
        _ => None,
    }
}

/// Digits with at most one point, and an exponent if there is one.
fn is_decimal(text: &str) -> bool {
    let are_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (size, exponent) = match text.split_once(['e', 'E']) {
        Some((size, exponent)) => (size, unsigned(exponent)),
        None => (text, "0"),
    };
    let (whole, fraction) = size.split_once('.').unwrap_or((size, ""));
    whole.len() + fraction.len() > 0
        && are_digits(whole)
        && are_digits(fraction)
        && !exponent.is_empty()
        && are_digits(exponent)
}

/// The text that a `!!binary` scalar holds in base64.
fn binary(text: &str, at: Mark) -> Result<String, Bad> {
    let packed: String = text.split_ascii_whitespace().collect();
    let data = base64_decode(&packed).ok().filter(|data| base64_encode(data) == packed);
    let data = data.ok_or_else(|| bad("this is not base64", at))?;
    String::from_utf8(data).map_err(|_| bad("the bytes of this !!binary value are not UTF-8 text", at))
}
