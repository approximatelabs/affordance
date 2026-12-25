//! Oniguruma's Ruby syntax, which the patterns of a `tokenizer.json` are written in.

use super::ast::{Anchor, Mode, NO_LIMIT};
use super::set::{LAST, Set};
use super::tree::{NEVER, Node, OPEN, Tree};
use super::unicode::{Ascii, Kind, word_characters};

const MAX_REPEAT: u32 = 100_000;
/// How deep groups and classes may nest, with the whole pattern as the first level: what the stack of a
/// thread can take, in a build without optimization too.
const MAX_DEPTH: u32 = 200;
const MAX_BACK: u32 = 1000;
/// The last code point a pattern may name; those above [`LAST`] match nothing.
const LAST_CODE: u32 = 0x1F_FFFF;

type Res<T> = Result<T, String>;

/// The options in force at a point of the pattern.
#[derive(Clone, Copy, Default)]
struct Options {
    fold: bool,
    extend: bool,
    dot_all: bool,
    ascii: Ascii,
}

#[derive(Clone, Copy, PartialEq)]
enum Token {
    End,
    /// A character written as itself.
    Text(u32),
    /// A character written by its number.
    Code(u32),
    /// One byte of a character written by its number, in base 8 or 16.
    Raw {
        byte: u8,
        base: u32,
    },
    Type {
        kind: Kind,
        not: bool,
    },
    /// `\p{` or `\P{`: the name follows.
    Property {
        not: bool,
    },
    Any,
    Repeat {
        lo: u32,
        hi: u32,
        mode: Mode,
    },
    Or,
    Open,
    Close,
    ClassOpen,
    At(Anchor),
    /// A reference to the groups `Parser::refs`.
    Back {
        named: bool,
    },
    Keep,
    Newline,
    NotNewline,
    TrueAny,
}

#[derive(Clone, Copy, PartialEq)]
enum ClassToken {
    End,
    Char(u32),
    /// An escaped character, which is never one of the operators.
    Escaped(u32),
    Code(u32),
    Raw {
        byte: u8,
        base: u32,
    },
    Type {
        kind: Kind,
        not: bool,
    },
    Property {
        not: bool,
    },
    Hyphen,
    Close,
    Open,
    Posix,
    And,
}

/// What an opening parenthesis led to.
enum Opened {
    /// A node of its own.
    Node(usize),
    /// The inside of `(?:..)`, which stands as if it had no parentheses.
    Inside(usize),
    /// Options that hold for the rest of the enclosing group, with that rest.
    Rest(usize),
}

struct Parser {
    src: Vec<char>,
    at: usize,
    tok: Token,
    opt: Options,
    tree: Tree,
    depth: u32,
    refs: Vec<u32>,
    /// The base of the numbers still to come in `\x{41 42}`, or 0.
    more: u32,
}

fn bad<T>(message: &str) -> Res<T> {
    Err(message.to_string())
}

/// What part of the syntax the engine leaves out.
fn missing<T>(what: &str) -> Res<T> {
    Err(format!("{what} is not supported"))
}

/// Parse `pattern` as Oniguruma does with its Ruby syntax, UTF-8 and no options.
pub fn parse(pattern: &str) -> Res<super::ast::Node> {
    let mut p = Parser {
        src: pattern.chars().collect(),
        at: 0,
        tok: Token::End,
        opt: Options::default(),
        tree: Tree::new(),
        depth: 0,
        refs: Vec::new(),
        more: 0,
    };
    p.next()?;
    let root = p.alternatives(false)?;
    p.tree.finish(root)
}

/// How many bytes a character has that begins with byte `b`.
fn lead_len(b: u8) -> usize {
    match b {
        0xC0..0xE0 => 2,
        0xE0..0xF0 => 3,
        0xF0..0xF5 => 4,
        _ => 1,
    }
}

/// The character these bytes are, marked with [`NEVER`] when well-formed text cannot have them.
fn decode(bytes: &[u8]) -> Res<u32> {
    let wrong = "invalid code point value";
    let lead = u32::from(bytes[0]);
    if lead & 0xC0 == 0x80 {
        return bad(wrong);
    }
    if bytes.len() == 1 {
        return Ok(if lead < 0x80 { lead } else { lead | NEVER });
    }
    let mut c = lead & (0x7F >> bytes.len());
    for &b in &bytes[1..] {
        if b & 0xC0 != 0x80 {
            return bad(wrong);
        }
        c = c << 6 | u32::from(b & 0x3F);
    }
    // The shortest form is the only one text may use.
    let least = [0x80, 0x800, 0x1_0000][bytes.len() - 2];
    Ok(if c < least { c | NEVER } else { c })
}

/// Whether `c` divides the numbers of `\x{41 42}`.
fn divides(c: char) -> bool {
    c == ' ' || c == '\n'
}

/// The most digits a number of `\x{41}` or `\o{101}` may have.
fn most_digits(base: u32) -> u32 {
    if base == 16 { 8 } else { 11 }
}

/// The character type a letter after a backslash stands for, and whether for its opposite.
fn type_of(c: char) -> Option<(Kind, bool)> {
    let kind = match c.to_ascii_lowercase() {
        'w' => Kind::WORD,
        's' => Kind::SPACE,
        'd' => Kind::DIGIT,
        'h' => Kind::XDIGIT,
        _ => return None,
    };
    Some((kind, c.is_ascii_uppercase()))
}

impl Parser {
    fn done(&self) -> bool {
        self.at >= self.src.len()
    }

    fn peek(&self) -> Option<char> {
        self.src.get(self.at).copied()
    }

    fn peek_is(&self, c: char) -> bool {
        self.peek() == Some(c)
    }

    fn next_are(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, c)| self.src.get(self.at + i) == Some(&c))
    }

    /// The next character, or the error `message` at the end.
    fn take(&mut self, message: &str) -> Res<char> {
        let c = self.peek().ok_or(message)?;
        self.at += 1;
        Ok(c)
    }

    /// Take `c` if it comes next.
    fn skip(&mut self, c: char) -> bool {
        let there = self.peek_is(c);
        self.at += usize::from(there);
        there
    }

    fn deeper(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            bad("groups are nested too deep")
        } else {
            Ok(())
        }
    }

    fn text(&self, from: usize, to: usize) -> String {
        self.src[from..to].iter().collect()
    }

    /// Up to `most` digits; `None` when the number is above `top`.
    fn number(&mut self, base: u32, most: u32, top: u32) -> Option<u32> {
        let mut n = 0u64;
        for _ in 0..most {
            let Some(d) = self.peek().and_then(|c| c.to_digit(base)) else {
                break;
            };
            n = n * u64::from(base) + u64::from(d);
            if n > u64::from(top) {
                return None;
            }
            self.at += 1;
        }
        Some(n as u32)
    }

    /// A decimal number of any length.
    fn decimal(&mut self) -> Option<u32> {
        self.number(10, u32::MAX, i32::MAX as u32)
    }

    fn repeat_bound(&mut self) -> Res<u32> {
        match self.decimal() {
            Some(n) if n <= MAX_REPEAT => Ok(n),
            _ => bad("too big number for repeat range"),
        }
    }

    /// Read `{lo,hi}` after its brace. `None` when it is no interval and the brace is plain text.
    fn interval(&mut self) -> Res<Option<Token>> {
        let start = self.at;
        let lo = self.repeat_bound()?;
        let no_low = self.at == start;
        let mut hi = lo;
        let fixed = !self.skip(',');
        if !fixed {
            let before = self.at;
            let n = self.repeat_bound()?;
            hi = if self.at == before { NO_LIMIT } else { n };
        }
        if no_low && (fixed || hi == NO_LIMIT) || !self.skip('}') {
            self.at = start;
            return Ok(None);
        }
        // The bounds the wrong way round are a possessive repeat.
        if lo > hi {
            return Ok(Some(Token::Repeat {
                lo: hi,
                hi: lo,
                mode: Mode::Possessive,
            }));
        }
        // `{n}?` is an optional `{n}`: only a range takes the lazy mark.
        let mode = if !fixed && self.skip('?') {
            Mode::Lazy
        } else {
            Mode::Greedy
        };
        Ok(Some(Token::Repeat { lo, hi, mode }))
    }

    fn repeat(&mut self, lo: u32, hi: u32) -> Token {
        let mode = if self.skip('?') {
            Mode::Lazy
        } else if self.skip('+') {
            Mode::Possessive
        } else {
            Mode::Greedy
        };
        Token::Repeat { lo, hi, mode }
    }

    /// `{41}` or `{41 42 ..}` after `\x` or `\o`, whose further numbers `more` announces. `None`
    /// when no number follows and the letter is plain text. `ranges` allows `41-5A`, and `inside`
    /// says that this number ends one already.
    fn braced(&mut self, base: u32, ranges: bool, inside: bool) -> Res<Option<u32>> {
        let start = self.at;
        self.at += 1;
        let n = self.number(base, most_digits(base), u32::MAX).ok_or("too big number")?;
        if self.peek().is_some_and(|c| c.is_digit(base.max(10))) {
            return bad("too long wide-char value");
        }
        if self.at == start + 1 {
            self.at = start;
            return Ok(None);
        }
        if !self.skip('}') {
            self.check_numbers(base, ranges, inside)?;
            self.more = base;
        }
        Ok(Some(n))
    }

    /// Check the numbers of `\x{41 42}` that are still to come, up to the closing brace.
    fn check_numbers(&self, base: u32, ranges: bool, inside: bool) -> Res<()> {
        let wrong = || bad("invalid code point value");
        let mut at = self.at;
        let (mut some, mut digits) = (false, false);
        // Whether a number stands before the place, and whether a hyphen does.
        let (mut starts, mut open) = (!inside, false);
        while let Some(&first) = self.src.get(at) {
            let mut c = first;
            if divides(c) {
                while self.src.get(at).is_some_and(|&c| divides(c)) {
                    at += 1;
                }
                let Some(&next) = self.src.get(at) else { return wrong() };
                c = next;
            } else if digits && c != '}' && !(c == '-' && ranges) {
                return if c.is_digit(base) {
                    bad("too long wide-char value")
                } else {
                    wrong()
                };
            }
            if c == '}' {
                return if open || !some { wrong() } else { Ok(()) };
            }
            if c == '-' && ranges {
                at += 1;
                if !starts || open || at == self.src.len() {
                    return wrong();
                }
                (digits, starts, open) = (false, false, true);
                continue;
            }
            let count = self.src[at..]
                .iter()
                .take(most_digits(base) as usize)
                .take_while(|c| c.is_digit(base))
                .count();
            if count == 0 {
                return wrong();
            }
            if u32::from_str_radix(&self.text(at, at + count), base).is_err() {
                return bad("too big number");
            }
            at += count;
            (some, digits, starts, open) = (true, true, !open, false);
        }
        wrong()
    }

    /// The next number of `\x{41 42}`; `None` at a hyphen or the closing brace, which ends them.
    fn next_number(&mut self) -> Option<u32> {
        while self.peek().is_some_and(divides) {
            self.at += 1;
        }
        if self.skip('}') {
            self.more = 0;
            return None;
        }
        if self.peek_is('-') {
            return None;
        }
        self.number(self.more, most_digits(self.more), u32::MAX)
    }

    /// `\M-x`, `\C-x`, `\cx` and the letters that stand for a control character.
    fn escaped_value(&mut self) -> Res<u32> {
        let c = self.take("end pattern at escape")?;
        if c == 'M' {
            let end = "end pattern at meta";
            if self.take(end)? != '-' {
                return bad("invalid meta-code syntax");
            }
            let d = match self.take(end)? {
                '\\' => self.escaped_value()?,
                d => d.into(),
            };
            return Ok(d & 0xFF | 0x80);
        }
        if c == 'C' || c == 'c' {
            let end = "end pattern at control";
            if c == 'C' && self.take(end)? != '-' {
                return bad("invalid control-code syntax");
            }
            let d = match self.take(end)? {
                '?' => return Ok(0x7F),
                '\\' => self.escaped_value()?,
                d => d.into(),
            };
            return Ok(d & 0x9F);
        }
        Ok(match c {
            'n' => 0x0A,
            't' => 0x09,
            'r' => 0x0D,
            'f' => 0x0C,
            'a' => 0x07,
            'b' => 0x08,
            'e' => 0x1B,
            'v' => 0x0B,
            _ => c.into(),
        })
    }

    /// Read the next token outside a class into `self.tok`.
    fn next(&mut self) -> Res<()> {
        self.tok = self.read_token()?;
        Ok(())
    }

    fn read_token(&mut self) -> Res<Token> {
        if self.more != 0
            && let Some(n) = self.next_number()
        {
            return Ok(Token::Code(n));
        }
        while let Some(c) = self.peek() {
            self.at += 1;
            if self.opt.extend {
                if c == '#' {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                    continue;
                }
                if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C') {
                    continue;
                }
            }
            return Ok(match c {
                '\\' => return self.read_escape(),
                '.' => Token::Any,
                '*' => self.repeat(0, NO_LIMIT),
                '+' => self.repeat(1, NO_LIMIT),
                '?' => self.repeat(0, 1),
                '{' => self.interval()?.unwrap_or(Token::Text(c.into())),
                '|' => Token::Or,
                '(' if self.next_are("?#") => {
                    // A comment, up to a parenthesis that is not escaped.
                    while self.take("end pattern in group")? != ')' {
                        self.at += usize::from(self.src[self.at - 1] == '\\');
                    }
                    continue;
                }
                '(' => Token::Open,
                ')' => Token::Close,
                '^' => Token::At(Anchor::LineStart),
                '$' => Token::At(Anchor::LineEnd),
                '[' => Token::ClassOpen,
                _ => Token::Text(c.into()),
            });
        }
        Ok(Token::End)
    }

    fn read_escape(&mut self) -> Res<Token> {
        let c = self.take("end pattern at escape")?;
        if let Some((kind, not)) = type_of(c) {
            return Ok(Token::Type { kind, not });
        }
        let ascii = self.opt.ascii.word || self.opt.ascii.posix;
        Ok(match c {
            'b' => Token::At(if ascii { Anchor::WordEdgeAscii } else { Anchor::WordEdge }),
            'B' => Token::At(if ascii {
                Anchor::NotWordEdgeAscii
            } else {
                Anchor::NotWordEdge
            }),
            'A' => Token::At(Anchor::TextStart),
            'Z' => Token::At(Anchor::TextEndNewline),
            'z' => Token::At(Anchor::TextEnd),
            'G' => Token::At(Anchor::SearchStart),
            'K' => Token::Keep,
            'R' => Token::Newline,
            'N' => Token::NotNewline,
            'O' => Token::TrueAny,
            'X' | 'y' | 'Y' => return missing(&format!("text segmentation (`\\{c}`)")),
            'x' | 'o' if self.peek_is('{') => match self.braced(if c == 'x' { 16 } else { 8 }, false, false)? {
                Some(n) => Token::Code(n),
                None => Token::Text(c.into()),
            },
            'x' if !self.done() => Token::Raw {
                byte: self.byte(16, 2)?,
                base: 16,
            },
            'u' if !self.done() => Token::Code(self.four_hex()?),
            '1'..='9' => {
                self.at -= 1;
                let start = self.at;
                if let Some(n) = self.decimal().filter(|&n| n <= MAX_BACK)
                    && (n <= 9 || (n as usize) < self.tree.groups.len())
                {
                    self.refs = vec![n];
                    return Ok(Token::Back { named: false });
                }
                self.at = start;
                if c >= '8' {
                    self.at += 1;
                    return Ok(Token::Text(c.into()));
                }
                Token::Raw {
                    byte: self.byte(8, 3)?,
                    base: 8,
                }
            }
            '0' => Token::Raw {
                byte: self.byte(8, 2)?,
                base: 8,
            },
            'k' if self.peek_is('<') || self.peek_is('\'') => self.named_back()?,
            'g' if self.peek_is('<') || self.peek_is('\'') => return missing("calling a group (`\\g`)"),
            'p' | 'P' if self.skip('{') => Token::Property {
                not: self.skip('^') != (c == 'P'),
            },
            _ => {
                self.at -= 1;
                let n = self.escaped_value()?;
                if n == u32::from(c) {
                    Token::Text(n)
                } else {
                    Token::Code(n)
                }
            }
        })
    }

    /// A byte written with up to `most` digits.
    fn byte(&mut self, base: u32, most: u32) -> Res<u8> {
        Ok(self.number(base, most, 0xFF).ok_or("too big number")? as u8)
    }

    fn four_hex(&mut self) -> Res<u32> {
        let from = self.at;
        let n = self.number(16, 4, 0xFFFF).unwrap_or(0);
        if self.at - from == 4 {
            Ok(n)
        } else {
            bad("invalid code point value")
        }
    }

    /// The name of a group, up to `close`.
    fn name(&mut self, close: char) -> Res<String> {
        let from = self.at;
        loop {
            match self.take("group name is not closed")? {
                ')' => return bad("group name is not closed"),
                c if c == close => break,
                _ => (),
            }
        }
        let name = self.text(from, self.at - 1);
        if name.is_empty() {
            bad("group name is empty")
        } else {
            Ok(name)
        }
    }

    /// `\k<name>`, `\k<1>` and `\k<-1>` after the `k`.
    fn named_back(&mut self) -> Res<Token> {
        let close = if self.take("")? == '<' { '>' } else { '\'' };
        let name = self.name(close)?;
        let digits = name.trim_start_matches(['-', '+']);
        let signed = name.len() - digits.len();
        if signed <= 1 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            let wrong = || format!("invalid group name <{name}>");
            let n: i64 = digits
                .parse()
                .ok()
                .filter(|&n| n <= i64::from(i32::MAX))
                .ok_or("too big number")?;
            let last = self.tree.groups.len() as i64 - 1;
            let n = match name.as_bytes()[0] {
                b'-' | b'+' if n == 0 => return Err(wrong()),
                b'-' => last + 1 - n,
                b'+' => last + n,
                _ => n,
            };
            if n <= 0 {
                return bad("invalid backref number/name");
            }
            self.refs = vec![n as u32];
            return Ok(Token::Back { named: false });
        }
        let level = name
            .rfind(['-', '+'])
            .filter(|&i| i > 0 && name[i + 1..].bytes().all(|b| b.is_ascii_digit()));
        if level.is_some_and(|i| i + 1 < name.len()) {
            return missing("a back-reference with a nesting level");
        }
        self.check_name(&name, usize::MAX)?;
        self.refs = self.tree.names.iter().filter(|n| n.0 == name).map(|n| n.1).collect();
        if self.refs.is_empty() {
            return Err(format!("undefined name <{name}> reference"));
        }
        Ok(Token::Back { named: true })
    }

    /// A name does not begin with a digit, and its first `count` characters are word characters.
    fn check_name(&self, name: &str, count: usize) -> Res<()> {
        let words = word_characters();
        if name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().take(count).all(|c| words.has(c.into())) {
            return Err(format!("invalid group name <{name}>"));
        }
        Ok(())
    }

    /// The property named up to the closing brace.
    fn property(&mut self) -> Res<Kind> {
        let from = self.at;
        loop {
            match self.take("end pattern with unmatched parenthesis")? {
                '}' => break,
                '(' | ')' | '{' | '|' => return bad("end pattern with unmatched parenthesis"),
                _ => (),
            }
        }
        let name = self.text(from, self.at - 1);
        Kind::property(&name).ok_or_else(|| format!("invalid character property name {{{name}}}"))
    }

    fn kind_set(&self, kind: Kind, not: bool) -> Set {
        let mut set = kind.set(self.opt.ascii);
        if not {
            set = set.negate();
            set.add(BEYOND, BEYOND);
        }
        set
    }

    /// Read the next token inside a class. `inside` says that a range is waiting for its end.
    fn class_token(&mut self, inside: bool) -> Res<ClassToken> {
        if self.more != 0 {
            if let Some(n) = self.next_number() {
                return Ok(ClassToken::Code(n));
            }
            if self.more != 0 {
                self.at += 1;
                return Ok(ClassToken::Hyphen);
            }
        }
        let Some(c) = self.peek() else {
            return Ok(ClassToken::End);
        };
        self.at += 1;
        match c {
            ']' => return Ok(ClassToken::Close),
            '-' => return Ok(ClassToken::Hyphen),
            '[' if self.posix_follows() => {
                self.at += 1;
                return Ok(ClassToken::Posix);
            }
            '[' => return Ok(ClassToken::Open),
            '&' if self.skip('&') => return Ok(ClassToken::And),
            '\\' => (),
            _ => return Ok(ClassToken::Char(c.into())),
        }
        let e = self.take("end pattern at escape")?;
        if let Some((kind, not)) = type_of(e) {
            return Ok(ClassToken::Type { kind, not });
        }
        Ok(match e {
            'p' | 'P' if self.skip('{') => ClassToken::Property {
                not: self.skip('^') != (e == 'P'),
            },
            'x' | 'o' if self.peek_is('{') => match self.braced(if e == 'x' { 16 } else { 8 }, true, inside)? {
                Some(n) => ClassToken::Code(n),
                None => ClassToken::Escaped(e.into()),
            },
            'x' if !self.done() => ClassToken::Raw {
                byte: self.byte(16, 2)?,
                base: 16,
            },
            'u' if !self.done() => ClassToken::Code(self.four_hex()?),
            '0'..='7' => {
                self.at -= 1;
                ClassToken::Raw {
                    byte: self.byte(8, 3)?,
                    base: 8,
                }
            }
            _ => {
                self.at -= 1;
                let n = self.escaped_value()?;
                if n == u32::from(e) {
                    ClassToken::Escaped(n)
                } else {
                    ClassToken::Code(n)
                }
            }
        })
    }

    /// Whether `:name:]` follows a bracket.
    fn posix_follows(&self) -> bool {
        let Some(rest) = self.src[self.at..].strip_prefix(&[':']) else {
            return false;
        };
        let in_name = |&(i, c): &(usize, &char)| c.is_alphabetic() || i == 0 && *c == '^';
        let name = rest.iter().enumerate().take_while(in_name).count();
        name > 0 && rest[name..].starts_with(&[':', ']'])
    }

    fn posix(&mut self) -> Res<Set> {
        let not = self.skip('^');
        let from = self.at;
        while self.take("invalid POSIX bracket type")? != ':' {}
        let kind = Kind::posix(&self.text(from, self.at - 1)).ok_or("invalid POSIX bracket type")?;
        self.at += 1;
        Ok(self.kind_set(kind, not))
    }

    /// Read a class after its opening bracket: its set, and whether it is the opposite that is meant.
    fn class(&mut self) -> Res<(Set, bool)> {
        self.deeper()?;
        let mut t = self.class_token(false)?;
        let not = t == ClassToken::Char('^'.into());
        if not {
            t = self.class_token(false)?;
        }
        if t == ClassToken::Close {
            // A bracket that comes first is a character, when there is another one anywhere after it.
            if !self.src[self.at..].contains(&']') {
                return bad("empty char-class");
            }
            t = ClassToken::Char(']'.into());
        }
        let mut class = Class {
            set: Set::default(),
            state: State::Start,
            form: Form::Byte,
            from: 0,
        };
        let mut left: Option<Set> = None;
        let meet = |left: &Option<Set>, mut right: Set| {
            right.tidy();
            left.as_ref().map(|l| l.meet(&right)).unwrap_or(right)
        };
        while t != ClassToken::Close {
            // The token after this one, when it had to be read already.
            let mut ahead = None;
            match t {
                ClassToken::Close => (),
                ClassToken::End => return bad("premature end of char-class"),
                ClassToken::Char(c) | ClassToken::Escaped(c) => class.put(c, Form::of(c))?,
                ClassToken::Code(c) => {
                    if c > LAST_CODE && class.state != State::Range {
                        return bad("invalid code point value");
                    }
                    class.put(c, Form::of(c))?;
                }
                ClassToken::Raw { byte, base } => {
                    let mut bytes = vec![byte];
                    while bytes.len() < lead_len(byte) {
                        match self.class_token(false)? {
                            ClassToken::Raw { byte: more, base: same } if same == base => bytes.push(more),
                            _ => return bad("too short multibyte code string"),
                        }
                    }
                    if bytes.len() == 1 {
                        class.put(byte.into(), Form::Byte)?;
                    } else {
                        class.put(decode(&bytes)? & LAST_CODE, Form::Wide)?;
                    }
                }
                ClassToken::Type { kind, not } => class.put_all(&self.kind_set(kind, not))?,
                ClassToken::Property { not } => {
                    let kind = self.property()?;
                    class.put_all(&self.kind_set(kind, not))?;
                }
                ClassToken::Posix => class.put_all(&self.posix()?)?,
                ClassToken::Hyphen if class.state == State::Range => class.put('-'.into(), Form::Byte)?,
                ClassToken::Hyphen => {
                    let next = self.class_token(class.state == State::Value)?;
                    ahead = Some(next);
                    if class.state != State::Value || matches!(next, ClassToken::Close | ClassToken::And) {
                        class.put('-'.into(), Form::Byte)?;
                    } else if class.form == Form::Kind {
                        return bad("unmatched range specifier in char-class");
                    } else {
                        class.state = State::Range;
                    }
                }
                ClassToken::Open => {
                    class.flush();
                    class.state = State::Complete;
                    let (inner, not) = self.class()?;
                    class.set.add_all(&if not { opposite(&inner) } else { inner });
                }
                ClassToken::And => {
                    class.flush();
                    class.state = State::Start;
                    left = Some(meet(&left, std::mem::take(&mut class.set)));
                }
            }
            t = match ahead {
                Some(next) => next,
                None => self.class_token(class.state == State::Range)?,
            };
        }
        class.flush();
        self.depth -= 1;
        Ok((meet(&left, class.set), not))
    }

    /// Alternatives up to the end of the group or the pattern; `self.tok` is their first token and
    /// then the one that ends them.
    fn alternatives(&mut self, inner: bool) -> Res<usize> {
        self.deeper()?;
        let keep = self.opt;
        let mut x = self.branch(inner)?;
        if self.tok == Token::Or {
            let mut nodes = vec![x];
            while self.tok == Token::Or {
                self.next()?;
                nodes.push(self.branch(inner)?);
            }
            x = self.tree.add(Node::Alt(nodes));
        }
        if inner && self.tok != Token::Close {
            return bad("end pattern with unmatched parenthesis");
        }
        self.opt = keep;
        self.depth -= 1;
        Ok(x)
    }

    /// Whether the token ends a sequence.
    fn ends(&self, inner: bool) -> bool {
        matches!(self.tok, Token::End | Token::Or) || inner && self.tok == Token::Close
    }

    fn branch(&mut self, inner: bool) -> Res<usize> {
        let first = self.item(inner)?;
        if self.ends(inner) {
            return Ok(first);
        }
        let mut nodes = vec![first];
        while !self.ends(inner) {
            let y = self.item(inner)?;
            // A sequence becomes part of this one, unless it comes first.
            match &self.tree.nodes[y] {
                Node::List(more) => nodes.extend_from_slice(more),
                _ => nodes.push(y),
            }
        }
        Ok(self.tree.add(Node::List(nodes)))
    }

    fn literal(&mut self, text: Vec<u32>) -> usize {
        let fold = self.opt.fold;
        self.tree.add(Node::Text { text, fold })
    }

    /// One item with the repeats after it; `self.tok` is the token after them.
    fn item(&mut self, inner: bool) -> Res<usize> {
        if self.ends(inner) {
            return Ok(self.tree.add(Node::empty()));
        }
        // Whether the item stood in `(?:..)`, whose text a repeat takes as a whole.
        let mut grouped = false;
        let mut ahead = false;
        let mut x = match self.tok {
            Token::Close | Token::End | Token::Or => return bad("unmatched close parenthesis"),
            Token::Repeat { .. } => return bad("target of repeat operator is not specified"),
            Token::Text(first) => {
                let mut text = vec![first];
                let fold = self.opt.fold;
                self.next()?;
                while let Token::Text(c) = self.tok {
                    text.push(c);
                    self.next()?;
                }
                ahead = true;
                self.tree.add(Node::Text { text, fold })
            }
            Token::Code(c) if c > LAST_CODE => return bad("invalid code point value"),
            Token::Code(c) => self.literal(vec![c]),
            Token::Raw { byte, .. } => {
                let mut bytes = vec![byte];
                let fold = self.opt.fold;
                while bytes.len() < lead_len(byte) {
                    self.next()?;
                    let Token::Raw { byte: more, .. } = self.tok else {
                        return bad("too short multibyte code string");
                    };
                    bytes.push(more);
                }
                self.next()?;
                ahead = true;
                self.tree.add(Node::Text {
                    text: vec![decode(&bytes)?],
                    fold,
                })
            }
            Token::Type { kind, not } => self.tree.class(kind.set_outside_class(self.opt.ascii), not, false),
            Token::Property { not } => {
                let set = self.property()?.set_outside_class(self.opt.ascii);
                self.tree.class(set, not, false)
            }
            Token::ClassOpen => {
                let (set, not) = self.class()?;
                self.tree.class(settle(&set)?, not, self.opt.fold)
            }
            Token::Any if self.opt.dot_all => self.tree.class(Set::all(), false, false),
            Token::TrueAny => self.tree.class(Set::all(), false, false),
            Token::Any | Token::NotNewline => self.tree.class(Set::one('\n'.into()), true, false),
            Token::At(a) => self.tree.add(Node::At(a)),
            Token::Back { named } => {
                let groups = std::mem::take(&mut self.refs);
                let inside = groups.iter().any(|&g| self.tree.groups.get(g as usize) == Some(&OPEN));
                let fold = self.opt.fold;
                self.tree.add(Node::Back {
                    groups,
                    fold,
                    named,
                    inside,
                })
            }
            Token::Keep => self.tree.add(Node::Keep),
            Token::Newline => self.tree.add(Node::Newline),
            Token::Open => match self.open(inner)? {
                Opened::Node(y) => y,
                Opened::Inside(y) => {
                    grouped = true;
                    y
                }
                Opened::Rest(y) => return Ok(y),
            },
        };
        if !ahead {
            self.next()?;
        }
        // The text before the character that the repeats are for, once a text was split.
        let mut before = None;
        let depth = self.depth;
        while let Token::Repeat { lo, hi, mode } = self.tok {
            if self.tree.unrepeatable(x) {
                return bad("target of repeat operator is invalid");
            }
            self.deeper()?;
            if (lo, hi) != (1, 1) {
                if !grouped && let Some(last) = self.tree.split(x) {
                    before = Some(x);
                    x = last;
                }
                x = self.tree.repeat(x, lo, hi, mode == Mode::Lazy)?;
                if mode == Mode::Possessive {
                    x = self.tree.add(Node::Atomic(x));
                }
            }
            grouped = false;
            self.next()?;
        }
        self.depth = depth;
        Ok(match before {
            Some(text) => self.tree.add(Node::List(vec![text, x])),
            None => x,
        })
    }

    /// The alternatives inside a group, whose closing parenthesis is `self.tok` afterwards.
    fn body(&mut self) -> Res<usize> {
        self.next()?;
        self.alternatives(true)
    }

    /// A group after its opening parenthesis.
    fn open(&mut self, inner: bool) -> Res<Opened> {
        let end = "end pattern in group";
        if self.done() {
            return bad("end pattern with unmatched parenthesis");
        }
        if self.peek_is('*') {
            return missing("a callout (`(*NAME)`)");
        }
        if !self.skip('?') {
            return Ok(Opened::Node(self.capture(false)?));
        }
        let c = self.take(end)?;
        let node = match c {
            ':' => return Ok(Opened::Inside(self.body()?)),
            '=' | '!' => self.look(false, c == '!')?,
            '>' => {
                let x = self.body()?;
                self.tree.add(Node::Atomic(x))
            }
            '\'' => self.named_group('\'')?,
            '<' if self.skip('=') => self.look(true, false)?,
            '<' if self.skip('!') => self.look(true, true)?,
            '<' => self.named_group('>')?,
            '~' => return missing("an absent group (`(?~..)`)"),
            '{' => return missing("a callout (`(?{..})`)"),
            '(' => return missing("a condition (`(?(..)..)`)"),
            ')' => return bad("undefined group option"),
            _ => return self.options(c, inner),
        };
        Ok(Opened::Node(node))
    }

    /// `(?im-x)` and `(?im-x:..)` from their first letter, `c`, on.
    fn options(&mut self, mut c: char, inner: bool) -> Res<Opened> {
        let mut opt = self.opt;
        let mut on = true;
        loop {
            match c {
                '-' => on = false,
                'x' => opt.extend = on,
                'i' => opt.fold = on,
                'm' => opt.dot_all = on,
                'W' => opt.ascii.word = on,
                'D' => opt.ascii.digit = on,
                'S' => opt.ascii.space = on,
                'P' => opt.ascii.posix = on,
                // How `\X` and `\y` divide text, which are left out.
                'y' if on && (self.next_are("{g}") || self.next_are("{w}")) => self.at += 3,
                'C' | 'I' | 'L' if on => {
                    return missing("an option for the whole pattern (`(?C)`, `(?I)`, `(?L)`)");
                }
                ')' | ':' => {
                    let keep = std::mem::replace(&mut self.opt, opt);
                    self.next()?;
                    // After `)` the options hold for the rest of the enclosing group, its later
                    // alternatives too.
                    let x = self.alternatives(inner || c == ':')?;
                    self.opt = keep;
                    let y = self.tree.add(Node::Under(x));
                    return Ok(if c == ':' { Opened::Node(y) } else { Opened::Rest(y) });
                }
                _ => return bad("undefined group option"),
            }
            c = self.take("end pattern in group")?;
        }
    }

    fn look(&mut self, behind: bool, not: bool) -> Res<usize> {
        let x = self.body()?;
        Ok(self.tree.add(Node::Look {
            x,
            behind,
            not,
            varying: false,
        }))
    }

    fn capture(&mut self, named: bool) -> Res<usize> {
        let index = self.tree.groups.len();
        self.tree.groups.push(OPEN);
        let x = self.body()?;
        let y = self.tree.add(Node::Group {
            x,
            index: index as u32,
            named,
        });
        self.tree.groups[index] = y;
        Ok(y)
    }

    /// A group with a name, after the mark that opens the name.
    fn named_group(&mut self, close: char) -> Res<usize> {
        let name = self.name(close)?;
        self.check_name(&name, 1)?;
        let group = self.tree.groups.len() as u32;
        self.tree.names.push((name, group));
        self.capture(true)
    }
}

/// Where the class parser stands: before a value, after one that may start a range, between the
/// ends of a range, or after a range or an inner class.
#[derive(Clone, Copy, PartialEq)]
enum State {
    Start,
    Value,
    Range,
    Complete,
}

/// How a value is written in UTF-8. Oniguruma keeps characters of one byte apart from longer ones.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Byte,
    Wide,
    /// It was a type or a property, which cannot start a range.
    Kind,
}

impl Form {
    fn of(c: u32) -> Form {
        if c < 0x80 { Form::Byte } else { Form::Wide }
    }
}

/// A class being read, with the value held back until it is known whether it starts a range.
struct Class {
    set: Set,
    state: State,
    form: Form,
    from: u32,
}

/// Oniguruma keeps a class as a bit for each byte and a list of ranges beyond ASCII. While a class is
/// read, `BYTE + b` past the last code point stands for the bit of a byte `b` above 127, which counts
/// when the list is empty.
const BYTE: u32 = LAST + 1;
/// The list has a range that goes on past the last code point.
const BEYOND: u32 = BYTE + 0x100;
/// The list has a range that starts at U+0000.
const ZERO: u32 = BEYOND + 1;

/// The opposite of a class inside another, computed as Oniguruma does.
fn opposite(set: &Set) -> Set {
    let mut out = set.negate_below(ZERO);
    if set.has(ZERO) {
        // It takes one from the start of that range, and goes past zero.
        out.add(0x80, LAST);
        out.add(BEYOND, BEYOND);
        out.tidy();
    }
    out
}

/// The characters of a class that is read.
fn settle(set: &Set) -> Res<Set> {
    if set.apart(&Set::span(0x80, LAST)) && !set.has(BEYOND) && !set.apart(&Set::span(BYTE + 0x80, BYTE + 0xFF)) {
        return missing("a class whose classes inside leave nothing beyond ASCII");
    }
    Ok(set.meet(&Set::all()))
}

impl Class {
    /// Add the value held back, if there is one.
    fn flush(&mut self) {
        if self.state == State::Value {
            self.span(self.from, self.form);
        }
    }

    /// Add the range from the value held back to `to`. One byte above 127 is no character, and a
    /// longer form of an ASCII character none either.
    fn span(&mut self, to: u32, form: Form) {
        let lo = if self.form == Form::Wide && form == Form::Wide {
            self.from.max(0x80)
        } else {
            self.from
        };
        let hi = to.min(if self.form == Form::Byte && form == Form::Byte {
            0x7F
        } else {
            LAST
        });
        if self.form == Form::Kind {
            return;
        }
        if self.form == Form::Byte && to > 0x7F {
            self.set.add(BYTE + self.from.max(0x80), BYTE + to.min(0xFF));
            if self.from == 0 && form == Form::Wide {
                self.set.add(ZERO, ZERO);
            }
        }
        if lo <= hi {
            self.set.add(lo, hi);
        }
    }

    /// Take the value `c`, which may end a range.
    fn put(&mut self, c: u32, form: Form) -> Res<()> {
        if self.state == State::Range {
            if self.from > c {
                return bad("empty range in char class");
            }
            self.span(c, form);
            self.state = State::Complete;
        } else {
            self.flush();
            self.state = State::Value;
        }
        self.from = c;
        self.form = form;
        Ok(())
    }

    /// Take a type, a property or a POSIX bracket.
    fn put_all(&mut self, more: &Set) -> Res<()> {
        if self.state == State::Range {
            return bad("char-class value at end of range");
        }
        self.flush();
        self.set.add_all(more);
        self.state = State::Value;
        self.form = Form::Kind;
        Ok(())
    }
}
