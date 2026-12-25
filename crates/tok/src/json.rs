//! JSON, read in one pass. The large parts of a `tokenizer.json` go from here straight into their tables; the
//! small ones become a [`Value`] first.

use std::fmt::Display;

/// How deep lists and objects may lie in each other.
const MOST_DEPTH: u32 = 128;

/// A place in a JSON text. A copy goes on from the same place.
#[derive(Clone, Copy, Debug)]
pub struct Reader<'a> {
    text: &'a str,
    at: usize,
    depth: u32,
}

/// A list or an object whose entries are being read.
#[derive(Debug)]
pub struct Open {
    close: u8,
    first: bool,
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Reader<'a> {
        Reader { text, at: 0, depth: 0 }
    }

    /// An error at this place.
    pub fn error(&self, what: impl Display) -> String {
        let before = &self.text.as_bytes()[..self.at.min(self.text.len())];
        let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
        let column = before.iter().rev().take_while(|&&b| b != b'\n').count() + 1;
        format!("{what} at line {line} column {column}")
    }

    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// The first byte of what comes next.
    pub fn peek(&mut self) -> Option<u8> {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.byte() {
            self.at += 1;
        }
        self.byte()
    }

    fn take(&mut self, b: u8, what: &str) -> Result<(), String> {
        if self.peek() != Some(b) {
            return Err(self.error(format_args!("expected {what}")));
        }
        self.at += 1;
        Ok(())
    }

    fn open(&mut self, open: u8, close: u8, what: &str) -> Result<Open, String> {
        self.take(open, what)?;
        self.depth += 1;
        if self.depth > MOST_DEPTH {
            return Err(self.error("lists and objects are nested too deeply"));
        }
        Ok(Open { close, first: true })
    }

    /// Enter an object. For each [`Reader::more`], its [`Reader::key`] and then a value follow.
    pub fn object(&mut self) -> Result<Open, String> {
        self.open(b'{', b'}', "an object")
    }

    /// Enter a list. For each [`Reader::more`], a value follows.
    pub fn list(&mut self) -> Result<Open, String> {
        self.open(b'[', b']', "a list")
    }

    /// Whether another entry follows; the list or object is left when none does.
    pub fn more(&mut self, open: &mut Open) -> Result<bool, String> {
        if self.peek() == Some(open.close) {
            self.at += 1;
            self.depth -= 1;
            return Ok(false);
        }
        if !std::mem::take(&mut open.first) {
            self.take(b',', "a comma or the end of the list or object")?;
        }
        Ok(true)
    }

    /// Append the key of an entry to `out`.
    pub fn key(&mut self, out: &mut String) -> Result<(), String> {
        self.push(out)?;
        self.take(b':', "a colon")
    }

    /// Append a string to `out`.
    pub fn push(&mut self, out: &mut String) -> Result<(), String> {
        self.take(b'"', "a string")?;
        loop {
            let from = self.at;
            while self.byte().is_some_and(|b| b != b'"' && b != b'\\' && b >= b' ') {
                self.at += 1;
            }
            out.push_str(&self.text[from..self.at]);
            match self.byte() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(b'\\') => out.push(self.escape()?),
                Some(_) => return Err(self.error("a control character in a string")),
                None => return Err(self.error("a string without an end")),
            }
        }
    }

    fn escape(&mut self) -> Result<char, String> {
        self.at += 2;
        Ok(match self.text.as_bytes().get(self.at - 1) {
            Some(&b @ (b'"' | b'\\' | b'/')) => b.into(),
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{C}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                let mut code = self.unit()?;
                // Two halves write a character beyond U+FFFF.
                if (0xD800..0xDC00).contains(&code) && self.text.as_bytes()[self.at..].starts_with(b"\\u") {
                    self.at += 2;
                    let low = self.unit()?.wrapping_sub(0xDC00);
                    code = if low < 0x400 {
                        0x1_0000 + ((code - 0xD800) << 10 | low)
                    } else {
                        code
                    };
                }
                char::from_u32(code).ok_or_else(|| self.error("half of a character in a string"))?
            }
            _ => return Err(self.error("an unknown escape in a string")),
        })
    }

    fn unit(&mut self) -> Result<u32, String> {
        let digits = self.text.as_bytes()[self.at..].first_chunk::<4>();
        let digit = |code: u32, &b: &u8| Some(code << 4 | char::from(b).to_digit(16)?);
        let code = digits.and_then(|d| d.iter().try_fold(0, digit));
        self.at += 4;
        code.ok_or_else(|| self.error("expected four hexadecimal digits"))
    }

    /// A number as it is written.
    fn number(&mut self) -> Result<&'a str, String> {
        self.peek();
        let from = self.at;
        let digits = |r: &mut Self| {
            let from = r.at;
            while r.byte().is_some_and(|b| b.is_ascii_digit()) {
                r.at += 1;
            }
            r.at - from
        };
        self.at += usize::from(self.byte() == Some(b'-'));
        let zero = self.byte() == Some(b'0');
        let whole = digits(self);
        let mut good = whole == 1 || whole > 1 && !zero;
        if self.byte() == Some(b'.') {
            self.at += 1;
            good &= digits(self) > 0;
        }
        if let Some(b'e' | b'E') = self.byte() {
            self.at += 1;
            self.at += usize::from(matches!(self.byte(), Some(b'+' | b'-')));
            good &= digits(self) > 0;
        }
        if good {
            Ok(&self.text[from..self.at])
        } else {
            Err(self.error("expected a number"))
        }
    }

    pub fn whole<T: std::str::FromStr>(&mut self) -> Result<T, String> {
        let number = self.number()?;
        number
            .parse()
            .map_err(|_| self.error(format_args!("{number} is not a whole number in range")))
    }

    pub fn real(&mut self) -> Result<f64, String> {
        let number = self.number()?;
        let value = number.parse().ok().filter(|x: &f64| x.is_finite());
        value.ok_or_else(|| self.error(format_args!("{number} is out of range")))
    }

    fn word(&mut self, word: &str) -> bool {
        self.peek();
        let there = self.text.as_bytes()[self.at..].starts_with(word.as_bytes());
        self.at += if there { word.len() } else { 0 };
        there
    }

    pub fn flag(&mut self) -> Result<bool, String> {
        if self.word("true") {
            return Ok(true);
        }
        if self.word("false") {
            Ok(false)
        } else {
            Err(self.error("expected true or false"))
        }
    }

    /// Nothing for `null`, else what `read` reads.
    pub fn optional<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<Option<T>, String> {
        if self.word("null") {
            Ok(None)
        } else {
            read(self).map(Some)
        }
    }

    pub fn string(&mut self) -> Result<String, String> {
        let mut out = String::new();
        self.push(&mut out)?;
        Ok(out)
    }

    pub fn value(&mut self) -> Result<Value<'a>, String> {
        Ok(match self.peek() {
            Some(b'"') => Value::String(self.string()?),
            Some(b'[') => {
                let (mut open, mut all) = (self.list()?, Vec::new());
                while self.more(&mut open)? {
                    all.push(self.value()?);
                }
                Value::List(all)
            }
            Some(b'{') => {
                let (mut open, mut all) = (self.object()?, Vec::new());
                while self.more(&mut open)? {
                    let mut key = String::new();
                    self.key(&mut key)?;
                    all.push((key, self.value()?));
                }
                Value::Object(all)
            }
            Some(b't' | b'f') => Value::Flag(self.flag()?),
            Some(b'n') if self.word("null") => Value::Null,
            _ => Value::Number(self.number()?),
        })
    }

    /// The end of the whole text.
    pub fn end(&mut self) -> Result<(), String> {
        if self.peek().is_some() {
            Err(self.error("more text after the end"))
        } else {
            Ok(())
        }
    }
}

/// Any JSON.
#[derive(Clone, Debug, PartialEq)]
pub enum Value<'a> {
    Null,
    Flag(bool),
    /// As it is written.
    Number(&'a str),
    String(String),
    List(Vec<Value<'a>>),
    Object(Vec<(String, Value<'a>)>),
}

impl Value<'_> {
    /// An entry of an object, the last with this name.
    pub fn get(&self, name: &str) -> Option<&Self> {
        let Value::Object(all) = self else { return None };
        all.iter().rev().find(|(key, _)| key == name).map(|(_, value)| value)
    }

    /// What `read` makes of an entry that has to be there.
    pub fn need<T>(&self, name: &str, read: impl FnOnce(&Self) -> Result<T, String>) -> Result<T, String> {
        let value = self.get(name).ok_or_else(|| format!("missing field `{name}`"))?;
        read(value).map_err(|e| format!("`{name}`: {e}"))
    }

    /// The same for one that may be missing or null.
    pub fn may<T>(&self, name: &str, read: impl FnOnce(&Self) -> Result<T, String>) -> Result<Option<T>, String> {
        let there = self.get(name).is_some_and(|value| *value != Value::Null);
        there.then(|| self.need(name, read)).transpose()
    }

    pub fn text(&self) -> Result<String, String> {
        let Value::String(text) = self else {
            return Err("expected a string".into());
        };
        Ok(text.clone())
    }

    pub fn char(&self) -> Result<char, String> {
        let text = self.text()?;
        let mut chars = text.chars();
        chars
            .next()
            .filter(|_| chars.next().is_none())
            .ok_or_else(|| "expected one character".into())
    }

    pub fn flag(&self) -> Result<bool, String> {
        let Value::Flag(flag) = self else {
            return Err("expected true or false".into());
        };
        Ok(*flag)
    }

    pub fn count(&self) -> Result<usize, String> {
        let count = if let Value::Number(n) = self {
            n.parse().ok()
        } else {
            None
        };
        count.ok_or_else(|| "expected a whole number".into())
    }

    pub fn list<T>(&self, read: impl FnMut(&Self) -> Result<T, String>) -> Result<Vec<T>, String> {
        let Value::List(all) = self else {
            return Err("expected a list".into());
        };
        all.iter().map(read).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Value<'_>, String> {
        let mut r = Reader::new(text);
        let value = r.value()?;
        r.end().map(|()| value)
    }

    #[test]
    fn values_are_read_as_they_are_written() {
        let value = read(" {\"a\" : [1, -2.5e+3,true,false , null], \"b\":{}, \"\":[ ]}\n").unwrap();
        let list = [
            Value::Number("1"),
            Value::Number("-2.5e+3"),
            Value::Flag(true),
            Value::Flag(false),
            Value::Null,
        ];
        assert_eq!(value.get("a"), Some(&Value::List(list.to_vec())));
        assert_eq!(
            (value.get("b"), value.get("")),
            (Some(&Value::Object(vec![])), Some(&Value::List(vec![])))
        );
        assert_eq!(value.need("c", Value::text), Err("missing field `c`".into()));
        assert_eq!(
            value.need("b", Value::count),
            Err("`b`: expected a whole number".into())
        );
        assert_eq!(read(r#"{"a":1,"a":2}"#).unwrap().need("a", Value::count), Ok(2));
    }

    #[test]
    fn strings_may_have_escapes() {
        let text = r#""a\"\\\/\b\f\n\r\té\u00e9\u4E2D\ud83D\uDE42中""#;
        assert_eq!(read(text).unwrap().text().unwrap(), "a\"\\/\u{8}\u{c}\n\r\téé中🙂中");
        for bad in [
            r#""\x""#,
            r#""\u12g4""#,
            r#""\u12"#,
            r#""\ud800""#,
            r#""\ud800\u0041""#,
            r#""\udc00""#,
            "\"\n\"",
            "\"a",
            "\"\\",
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_is_not_json_is_refused_with_its_place() {
        for bad in [
            "",
            "[1,]",
            "[1 2]",
            "{\"a\"}",
            "{\"a\":1,}",
            "{a:1}",
            "01",
            "1.",
            ".5",
            "-",
            "1e",
            "+1",
            "nul",
            "tru",
            "[",
            "{",
            "[1}",
            "1 1",
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
        assert_eq!(read("[1,\n x]").unwrap_err(), "expected a number at line 2 column 2");
        let nested = |depth| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(read(&nested(128)).is_ok());
        assert!(read(&nested(100_000)).unwrap_err().contains("nested too deeply"));
    }

    #[test]
    fn numbers_have_to_fit() {
        assert_eq!(Reader::new(" 4294967295").whole(), Ok(u32::MAX));
        for bad in ["4294967296", "-1", "1.0", "1e3", "x"] {
            assert!(Reader::new(bad).whole::<u32>().is_err(), "{bad}");
        }
        assert_eq!(Reader::new("-10.392480850219727").real(), Ok(-10.392480850219727));
        assert!(Reader::new("1e999").real().is_err());
    }
}
