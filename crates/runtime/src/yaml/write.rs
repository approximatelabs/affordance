//! Writing YAML: block style with two spaces, and a sequence under its key at the same column.

use serde_json::{Map, Number, Value};
use std::fmt::Write;

/// The most characters a line of folded text has.
const WRAP: usize = 80;
/// The longest key that stands in front of its colon without a question mark, as far as a reader looks for one.
const LONGEST_KEY: usize = 1024;

/// Where a value stands. A collection it is starts `depth` or `depth + 1` levels in.
#[derive(Clone, Copy)]
enum Place {
    Top,
    /// After `key:`, the key standing `depth` levels in.
    Key(usize),
    /// After the `:` of a key with a question mark.
    LongKey(usize),
    /// After `- `, the dash standing `depth` levels in.
    Dash(usize),
}

/// The value as one document.
pub(super) fn document(value: &Value) -> String {
    let mut out = String::new();
    write(value, Place::Top, &mut out);
    out
}

fn write(value: &Value, place: Place, out: &mut String) {
    match value {
        Value::Array(items) if !items.is_empty() => return sequence(items, place, out),
        Value::Object(map) if !map.is_empty() => return mapping(map, place, out),
        _ => {}
    }
    if matches!(place, Place::Key(_) | Place::LongKey(_)) {
        out.push(' ');
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => number(n, out),
        Value::String(s) => return text(s, place, out),
        Value::Array(_) => out.push_str("[]"),
        Value::Object(_) => out.push_str("{}"),
    }
    out.push('\n');
}

fn indent(depth: usize, out: &mut String) {
    out.extend(std::iter::repeat_n("  ", depth));
}

fn sequence(items: &[Value], place: Place, out: &mut String) {
    let depth = match place {
        Place::Top => 0,
        Place::Key(depth) | Place::LongKey(depth) => {
            out.push('\n');
            depth
        }
        Place::Dash(depth) => depth + 1,
    };
    for (i, item) in items.iter().enumerate() {
        // The first entry of a sequence that is an entry stands on the line of its dash.
        if i > 0 || !matches!(place, Place::Dash(_)) {
            indent(depth, out);
        }
        out.push_str("- ");
        write(item, Place::Dash(depth), out);
    }
}

fn mapping(map: &Map<String, Value>, place: Place, out: &mut String) {
    let depth = match place {
        Place::Top => 0,
        Place::Key(depth) => {
            out.push('\n');
            depth + 1
        }
        Place::LongKey(depth) => {
            out.push(' ');
            depth + 1
        }
        Place::Dash(depth) => depth + 1,
    };
    for (i, (key, value)) in map.iter().enumerate() {
        if i > 0 || !matches!(place, Place::Dash(_) | Place::LongKey(_)) {
            indent(depth, out);
        }
        let from = out.len();
        write_key(key, out);
        let is_long = out.len() - from > LONGEST_KEY && out[from..].chars().count() > LONGEST_KEY;
        if is_long {
            out.insert_str(from, "? ");
            out.push('\n');
            indent(depth, out);
        }
        out.push(':');
        write(
            value,
            if is_long {
                Place::LongKey(depth)
            } else {
                Place::Key(depth)
            },
            out,
        );
    }
}

/// A key without quotes only where that is safe between braces too.
fn write_key(key: &str, out: &mut String) {
    if is_plain(key, true) && !looks_typed(key, true) && key != "<<" && !key.contains(':') {
        out.push_str(key);
    } else {
        quoted(key, out);
    }
}

/// A number: the digits JSON has, with `.0` in front of an exponent that follows a whole number.
fn number(n: &Number, out: &mut String) {
    let digits = n.to_string();
    match digits.split_once('e') {
        Some((size, exponent)) if !size.contains('.') => write!(out, "{size}.0e{exponent}").expect("a string takes it"),
        _ => out.push_str(&digits),
    }
}

fn text(s: &str, place: Place, out: &mut String) {
    let is_block = s.contains('\n') && s.chars().all(|c| c == '\n' || c == '\t' || !needs_escape(c));
    let is_folded = !s.contains('\n') && s.chars().count() > WRAP && is_plain(s.trim_end_matches(' '), false);
    if !is_block && !is_folded {
        if matches!(s, "." | "#" | "-") {
            write!(out, "'{s}'").expect("a string takes it");
        } else if is_plain(s, false) {
            out.push_str(s);
        } else {
            quoted(s, out);
        }
        out.push('\n');
        return;
    }
    let depth = match place {
        Place::Top => 1,
        Place::Key(depth) | Place::LongKey(depth) | Place::Dash(depth) => depth + 1,
    };
    out.push(if is_block { '|' } else { '>' });
    let body = s.trim_end_matches('\n');
    // A reader takes the indentation from the first line, so a line that starts with spaces needs it said.
    if body.trim_start_matches('\n').starts_with(' ') {
        out.push('2');
    }
    let breaks = s.len() - body.len();
    match breaks {
        0 => out.push('-'),
        1 if !body.is_empty() => {}
        _ => out.push('+'),
    }
    out.push('\n');
    if is_folded {
        return folded(s, depth, out);
    }
    if !body.is_empty() {
        for line in body.split('\n') {
            if !line.is_empty() {
                indent(depth, out);
                out.push_str(line);
            }
            out.push('\n');
        }
    }
    let written = if body.is_empty() { 0 } else { 1 };
    out.extend(std::iter::repeat_n('\n', breaks.saturating_sub(written)));
}

/// One long line, broken at runs of spaces. The first space of a run becomes the line break.
fn folded(s: &str, depth: usize, out: &mut String) {
    let mut start = 0;
    let mut width = 0;
    // The last run of spaces that a break can take the place of, and the start of the one being read.
    let mut gap = None;
    let mut run = None;
    for (i, c) in s.char_indices() {
        if c == ' ' {
            run.get_or_insert(i);
        } else if let Some(from) = run.take()
            && c != '\t'
        {
            gap = Some((from, i));
        }
        width += 1;
        if width > WRAP {
            let Some((from, to)) = gap.take() else { break };
            indent(depth, out);
            out.push_str(&s[start..from]);
            out.push_str(&s[from + 1..to]);
            out.push('\n');
            start = to;
            width = 0;
        }
    }
    indent(depth, out);
    out.push_str(&s[start..]);
    out.push('\n');
}

fn quoted(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        let escape = match c {
            '\\' => '\\',
            '"' => '"',
            '\0' => '0',
            '\x07' => 'a',
            '\x08' => 'b',
            '\t' => 't',
            '\n' => 'n',
            '\x0b' => 'v',
            '\x0c' => 'f',
            '\r' => 'r',
            '\x1b' => 'e',
            '\u{85}' => 'N',
            '\u{2028}' => 'L',
            '\u{2029}' => 'P',
            _ if needs_escape(c) => {
                let code = c as u32;
                let hex = if code > 0xff {
                    format!("\\u{code:04X}")
                } else {
                    format!("\\x{code:02X}")
                };
                out.push_str(&hex);
                continue;
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push('\\');
        out.push(escape);
    }
    out.push('"');
}

/// A character that only double quotes can hold.
fn needs_escape(c: char) -> bool {
    matches!(c, '\0'..='\x1f' | '\x7f'..='\u{9f}' | '\u{feff}' | '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}')
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r')
}

/// Whether a reader takes this text without quotes for the same text. `in_flow` is for text between brackets or
/// braces.
fn is_plain(s: &str, in_flow: bool) -> bool {
    if looks_typed(s, false) || s.starts_with(is_blank) || s.ends_with(is_blank) || s.trim_end().ends_with(':') {
        return false;
    }
    let ends_after = |marker: &str| {
        s.strip_prefix(marker)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(is_blank))
    };
    if ["---", "...", "-", "?"].into_iter().any(ends_after) || s.starts_with(|c| ",:[]{}#&*!|>'\"%@`".contains(c)) {
        return false;
    }
    let mut before = ' ';
    for (i, c) in s.char_indices() {
        if needs_escape(c)
            || c == '#' && before.is_whitespace()
            || c == ':' && s[i + 1..].starts_with(' ')
            || in_flow && matches!(c, ',' | '[' | ']' | '{' | '}')
        {
            return false;
        }
        before = c;
    }
    true
}

/// Whether some reader takes this text for something other than text. `core` asks about the types of YAML 1.2 alone,
/// and otherwise those of YAML 1.1 count too.
fn looks_typed(s: &str, core: bool) -> bool {
    let is_one_of = |s: &str, words: &[&str]| words.iter().any(|w| s.eq_ignore_ascii_case(w));
    if s.is_empty() || is_one_of(s, &["~", "null", "true", "false", "nan", "inf", "+inf", "-inf"]) || is_number(s, core)
    {
        return true;
    }
    let inner = s.trim_matches([' ', '\t', '\r', '\n']);
    !core
        && (is_one_of(inner, &["yes", "y", "on", "no", "n", "off", "true", "false"])
            || matches!(s, "<<" | "=")
            || is_time(s))
}

/// Without the sign it may start with.
fn unsigned(s: &str) -> &str {
    s.strip_prefix(['+', '-']).unwrap_or(s)
}

fn is_number(s: &str, core: bool) -> bool {
    if !s.starts_with(|c: char| c.is_ascii_digit() || "+-._".contains(c)) {
        return false;
    }
    let size = unsigned(s);
    if size.eq_ignore_ascii_case(".inf") || size.eq_ignore_ascii_case(".nan") {
        return true;
    }
    if core {
        return is_number_text(s, true);
    }
    is_base_60(s)
        || radix(size).is_some_and(|radix| are_digits(&size[2..], radix, false))
        || is_number_text(&s.replace('_', ""), false)
}

/// Whether this is a number, of YAML 1.1 (whose underscores are already gone) unless `core`.
fn is_number_text(s: &str, core: bool) -> bool {
    let size = unsigned(s);
    if let Some(radix) = radix(size) {
        let digits = &size[2..];
        // YAML 1.1 has a sign behind `0b` and `0o` too.
        let signed_inside = !core && size.len() == s.len() && (s.starts_with("0b") || s.starts_with("0o"));
        return are_digits(if signed_inside { unsigned(digits) } else { digits }, radix, true);
    }
    let (size, exponent) = size.split_once(['e', 'E']).unwrap_or((size, "0"));
    if !are_digits(unsigned(exponent), 10, true) {
        return false;
    }
    let Some((whole, fraction)) = size.split_once('.') else {
        return are_digits(size, 10, true);
    };
    if !whole.is_empty() && !are_digits(whole, 10, true) {
        return false;
    }
    match core {
        true if fraction.is_empty() => !whole.is_empty(),
        true => are_digits(fraction, 10, true),
        false => fraction.bytes().all(|b| b.is_ascii_digit() || b == b'.'),
    }
}

/// 2, 8 or 16 for text that starts with `0b`, `0o` or `0x`.
fn radix(s: &str) -> Option<u32> {
    match s.as_bytes() {
        [b'0', b'b' | b'B', ..] => Some(2),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'x' | b'X', ..] => Some(16),
        _ => None,
    }
}

/// Whether there are digits and nothing but digits and underscores. `strict` wants a digit on both sides of every
/// underscore.
fn are_digits(s: &str, radix: u32, strict: bool) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c == '_' || c.is_digit(radix))
        && !(strict && (s.starts_with('_') || s.ends_with('_') || s.contains("__")))
}

/// A YAML 1.1 number in base 60, as `1:30`.
fn is_base_60(s: &str) -> bool {
    let size = unsigned(s);
    let (whole, fraction) = match size.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (size, None),
    };
    let mut parts = whole.split(':');
    let first = parts.next().unwrap_or("");
    let is_minutes = |part: &str| match part.as_bytes() {
        [b] => b.is_ascii_digit(),
        [b'0'..=b'5', b] => b.is_ascii_digit(),
        _ => false,
    };
    whole.contains(':')
        && first.starts_with(|c: char| c.is_ascii_digit())
        && !(fraction.is_none() && first.starts_with('0'))
        && are_digits(first, 10, false)
        && parts.all(is_minutes)
        && fraction.is_none_or(|f| f.is_empty() || are_digits(f, 10, false))
}

/// A YAML 1.1 date, or a date and a time.
fn is_time(s: &str) -> bool {
    after_time(s) == Some("")
}

/// What follows the date and the time that `s` starts with, or nothing if it does not start with a date, or a time
/// in it is not whole.
fn after_time(s: &str) -> Option<&str> {
    let rest = digits(s, 4, 4)?.strip_prefix('-')?;
    let rest = digits(digits(rest, 1, 2)?.strip_prefix('-')?, 1, 2)?;
    if rest.is_empty() {
        return Some(rest);
    }
    let clock = rest.trim_start_matches([' ', '\t']);
    let clock = match rest.strip_prefix(['T', 't']) {
        Some(clock) => clock,
        None if clock.len() < rest.len() => clock,
        None => return None,
    };
    let rest = digits(digits(clock, 1, 2)?.strip_prefix(':')?, 1, 2)?;
    let mut rest = digits(rest.strip_prefix(':')?, 1, 2)?;
    if let Some(fraction) = rest.strip_prefix(['.', ',']) {
        rest = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let zone = rest.trim_start_matches([' ', '\t']);
    if zone.is_empty() || zone == "Z" {
        return Some("");
    }
    let rest = digits(zone.strip_prefix(['+', '-'])?, 1, 2)?;
    match rest.strip_prefix(':') {
        Some(minutes) => digits(minutes, 2, 2),
        None => Some(rest),
    }
}

/// What follows the `least` to `most` digits that `s` starts with, or nothing if it starts with fewer or more.
fn digits(s: &str, least: usize, most: usize) -> Option<&str> {
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit());
    (least..=most).contains(&(s.len() - rest.len())).then_some(rest)
}
