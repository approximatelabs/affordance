//! The scanner of `yaml`: characters to tokens.

use super::{Bad, Mark, bad};
use std::collections::VecDeque;

/// What a token is.
#[derive(Debug)]
pub(super) enum Kind<'t> {
    StreamEnd,
    /// `%YAML` with its major version.
    Version(u32),
    /// `%TAG` with a handle and the prefix it stands for.
    TagRule(&'t str, String),
    /// Any other directive.
    OtherRule,
    DocStart,
    DocEnd,
    BlockSeq,
    BlockMap,
    BlockEnd,
    FlowSeq,
    FlowSeqEnd,
    FlowMap,
    FlowMapEnd,
    BlockEntry,
    FlowEntry,
    Key,
    Value,
    Alias(&'t str),
    Anchor(&'t str),
    /// The handle and the suffix of a tag.
    Tag(&'t str, String),
    /// The content of a scalar, and whether it stands without quotes and is no block.
    Scalar(String, bool),
}

/// A token and the place where it starts.
#[derive(Debug)]
pub(super) struct Token<'t> {
    pub kind: Kind<'t>,
    pub at: Mark,
}

/// A place where a key without `?` may have started, with the number its first token has in the stream.
struct SimpleKey {
    required: bool,
    number: usize,
    mark: Mark,
}

/// The block collections, or one flow collection that is open.
struct Level {
    /// The bracket that opened it, and where. The block level has a space.
    bracket: char,
    mark: Mark,
    /// The key that may have started here.
    key: Option<SimpleKey>,
    /// Whether a mapping has started in it, and whether that is the one pair `[a: b]` holds.
    in_map: bool,
    in_pair: bool,
}

/// An indentation to return to; `block_end` when leaving it ends a block collection.
struct Indent {
    indent: i64,
    block_end: bool,
}

/// How far a key may stretch before its colon, in characters.
const KEY_LOOKAHEAD: usize = 1024;
const BOM: char = '\u{feff}';

/// What a block scalar does with the line breaks at its end.
#[derive(Clone, Copy, PartialEq)]
enum Chomp {
    Strip,
    Clip,
    Keep,
}

/// The state of the scanner between tokens.
pub(super) struct Scanner<'t> {
    text: &'t str,
    /// The byte the next character starts at, and its place.
    at: usize,
    mark: Mark,
    tokens: VecDeque<Token<'t>>,
    /// How many tokens have been taken from `tokens`.
    taken: usize,
    /// Whether the first of `tokens` can no longer turn out to be a key.
    ready: bool,
    /// The block level and the open flow collections.
    levels: Vec<Level>,
    /// The column of the innermost block collection, and those around it.
    indent: i64,
    indents: Vec<Indent>,
    key_allowed: bool,
    /// Whether a byte order mark may come next.
    mark_allowed: bool,
    /// The byte at which a `:` right after a quoted key or a collection is a value indicator.
    value_at: Option<usize>,
    /// Whether only white space has been seen on this line.
    line_start: bool,
    /// Where a comment ended a plain scalar, until the next token.
    interrupted: Option<Mark>,
    /// Whether tabs that come next follow a `?`.
    after_key: bool,
}

impl<'t> Scanner<'t> {
    pub fn new(text: &'t str) -> Scanner<'t> {
        let mark = Mark {
            index: 0,
            line: 1,
            column: 0,
        };
        Scanner {
            text,
            at: 0,
            mark,
            tokens: VecDeque::new(),
            taken: 0,
            ready: false,
            levels: vec![Level {
                bracket: ' ',
                mark,
                key: None,
                in_map: false,
                in_pair: false,
            }],
            indent: -1,
            indents: Vec::new(),
            key_allowed: true,
            mark_allowed: true,
            value_at: None,
            line_start: true,
            interrupted: None,
            after_key: false,
        }
    }

    /// The next token, which stays where it is. After the last one it is `StreamEnd` for good.
    pub fn peek(&mut self) -> Result<&Token<'t>, Bad> {
        // A token that may turn out to be a key waits until its colon is found or can no longer come.
        while !self.ready {
            self.ready = match self.tokens.back().map(|last| &last.kind) {
                None => false,
                Some(Kind::DocStart | Kind::DocEnd | Kind::StreamEnd) => true,
                Some(_) => {
                    self.stale_keys()?;
                    let first = Some(self.taken);
                    self.levels.iter().all(|l| l.key.as_ref().map(|k| k.number) != first)
                }
            };
            if !self.ready {
                self.scan()?;
            }
        }
        Ok(&self.tokens[0])
    }

    /// Takes the token that `peek` showed.
    pub fn take(&mut self) -> Kind<'t> {
        self.taken += 1;
        self.ready = false;
        self.tokens.pop_front().map_or(Kind::StreamEnd, |t| t.kind)
    }

    /// Queues the next token and the ones that come with it.
    fn scan(&mut self) -> Result<(), Bad> {
        self.skip_to_token()?;
        self.stale_keys()?;
        self.unroll_indent(self.mark.column as i64);
        if self.at == self.text.len() {
            return self.stream_end();
        }
        self.printable()?;
        let c = self.next();
        if self.mark.column == 0 {
            if c == '%' {
                return self.directive();
            }
            if self.is_marker("---") {
                return self.document_marker(Kind::DocStart);
            }
            if self.is_marker("...") {
                self.document_marker(Kind::DocEnd)?;
                self.skip_to_eol(true)?;
                if !is_breakz(self.next()) {
                    return Err(bad("invalid content after document end marker", self.mark));
                }
                return Ok(());
            }
        }
        self.mark_allowed = false;
        let after = self.after_next();
        let spaced = is_blank_or_breakz(after);
        let in_flow = self.in_flow();
        match c {
            '[' | '{' => self.flow_start(c),
            ']' => self.flow_end('['),
            '}' => self.flow_end('{'),
            ',' => self.flow_entry(),
            '-' if spaced => self.block_entry(),
            '?' if spaced => self.key(),
            ':' if spaced || self.value_at == Some(self.at) && in_flow => self.value(),
            ':' if in_flow && matches!(after, '[' | '{') => {
                Err(bad("':' may not precede any of `[{` in flow mapping", self.mark))
            }
            ':' if in_flow && is_flow(after) => self.value(),
            '*' | '&' => self.anchor(c == '*'),
            '!' => self.tag(),
            '|' | '>' if !in_flow => self.block_scalar(c == '|'),
            '\'' | '"' => self.quoted(c),
            BOM => Err(bad(
                "a byte order mark may only stand at the start of a document",
                self.mark,
            )),
            '|' | '>' | '%' | '@' | '`' => Err(unexpected(c, self.mark)),
            _ => self.plain(),
        }
    }

    // Characters.

    /// The next character, or NUL at the end of the text.
    fn next(&self) -> char {
        char_at(self.text, self.at)
    }

    /// The character after the next one.
    fn after_next(&self) -> char {
        char_at(self.text, self.at + self.next().len_utf8())
    }

    fn printable(&self) -> Result<(), Bad> {
        match self.text[self.at..].chars().next() {
            Some(c) if !is_printable(c) => Err(unexpected(c, self.mark)),
            _ => Ok(()),
        }
    }

    /// Whether `marker` is next, with nothing after it on the line but white space.
    fn is_marker(&self, marker: &str) -> bool {
        self.text.as_bytes()[self.at..].starts_with(marker.as_bytes())
            && is_blank_or_breakz(char_at(self.text, self.at + marker.len()))
    }

    /// Whether `---` or `...` is next at the start of a line.
    fn at_marker(&self) -> bool {
        self.mark.column == 0 && (self.is_marker("---") || self.is_marker("..."))
    }

    /// Whether the next character can be part of a plain scalar.
    fn at_plain(&self) -> bool {
        match self.next() {
            ':' => {
                let after = self.after_next();
                !(is_blank_or_breakz(after) || self.in_flow() && is_flow(after))
            }
            c => !(self.in_flow() && is_flow(c)),
        }
    }

    /// Moves over one character of a line.
    fn skip(&mut self) {
        if self.at < self.text.len() {
            self.at += self.next().len_utf8();
        }
        self.mark.index += 1;
        self.mark.column += 1;
    }

    /// `skip` for `n` characters that are not white space.
    fn skip_solid(&mut self, n: usize) {
        for _ in 0..n {
            self.skip();
        }
        self.line_start = false;
    }

    /// Moves over the printable ASCII characters that come next and are none of `ends`, and gives them.
    fn skip_run(&mut self, ends: &[u8]) -> &'t str {
        let rest = &self.text[self.at..];
        let is_in = |b: &u8| b.is_ascii_graphic() && !ends.contains(b);
        let n = rest.bytes().position(|b| !is_in(&b)).unwrap_or(rest.len());
        self.at += n;
        self.mark.index += n;
        self.mark.column += n;
        self.line_start &= n == 0;
        &rest[..n]
    }

    /// Moves over a line break, if one is next.
    fn skip_break(&mut self) {
        let c = self.next();
        if !is_break(c) {
            return;
        }
        if c == '\r' && self.after_next() == '\n' {
            self.skip();
        }
        self.at += 1;
        self.mark.index += 1;
        self.mark.line += 1;
        self.mark.column = 0;
        self.line_start = true;
    }

    /// Moves over a line break between tokens, after which a key may start.
    fn next_line(&mut self) {
        if is_break(self.next()) {
            self.skip_break();
            if !self.in_flow() {
                self.key_allowed = true;
            }
        }
    }

    /// Moves over spaces, and tabs if `tabs`, and says whether there were spaces and whether there were tabs.
    fn skip_blanks(&mut self, tabs: bool) -> (bool, bool) {
        let mut seen = (false, false);
        loop {
            match self.next() {
                ' ' => seen.0 = true,
                '\t' if tabs => seen.1 = true,
                _ => return seen,
            }
            self.skip();
        }
    }

    fn comment(&mut self) -> Result<(), Bad> {
        while !is_breakz(self.next()) {
            self.printable()?;
            self.skip();
        }
        self.printable()
    }

    /// Moves to the end of the line if only blanks and a comment are left on it, and says whether there was a tab.
    fn skip_to_eol(&mut self, tabs: bool) -> Result<bool, Bad> {
        let (space, tab) = self.skip_blanks(tabs);
        if self.next() == '#' {
            if !space && !tab {
                return Err(bad("a comment needs white space in front of it", self.mark));
            }
            self.comment()?;
        }
        Ok(tab)
    }

    /// Moves over white space, line breaks and comments, and says whether there was a comment.
    fn skip_to_token(&mut self) -> Result<bool, Bad> {
        let mut commented = false;
        loop {
            let c = self.next();
            if self.after_key {
                if c == '\t' {
                    self.tab_after_key()?;
                    continue;
                }
                self.after_key = c == ' ' || is_break(c) || c == '#';
            }
            if c == '\t' && !self.indents.is_empty() && self.line_start && (self.mark.column as i64) < self.indent {
                self.skip_blanks(true);
                if !is_breakz(self.next()) && self.next() != '#' {
                    return Err(bad("a tab cannot indent a block", self.mark));
                }
            } else if is_blank(c) {
                self.skip();
            } else if is_break(c) {
                self.next_line();
            } else if c == BOM && self.mark_allowed && !self.in_flow() && self.mark.column == 0 {
                self.at += c.len_utf8();
                self.mark.index += 1;
            } else if c == '#' {
                self.comment()?;
                self.next_line();
                commented = true;
            } else {
                break;
            }
        }
        if let Some(comment) = self.interrupted.take()
            && !self.in_flow()
            && self.mark.line == comment.line + 1
            && self.mark.column as i64 > self.indent
            && self.at < self.text.len()
            && !self.at_marker()
            && self.at_plain()
        {
            return Err(bad("a comment cannot stand between the lines of a text", comment));
        }
        Ok(commented)
    }

    /// Moves over a tab after `?`, which no block collection may follow.
    fn tab_after_key(&mut self) -> Result<(), Bad> {
        if self.line_start && self.mark.column as i64 <= self.indent {
            let tab = self.mark;
            self.skip_blanks(true);
            let c = self.next();
            if c != '#' && !is_breakz(c) {
                return Err(bad("a tab cannot indent a block", tab));
            }
        } else {
            self.skip();
        }
        self.key_allowed = false;
        Ok(())
    }

    /// Moves over the white space after `?`, up to a comment, and says whether there was one.
    fn space_after_key(&mut self) -> Result<bool, Bad> {
        loop {
            match self.next() {
                ' ' => self.skip(),
                '\t' => self.tab_after_key()?,
                '\n' | '\r' => self.next_line(),
                '#' => return self.comment().map(|()| true),
                _ => return Ok(false),
            }
        }
    }

    // Keys and indentation.

    fn in_flow(&self) -> bool {
        self.levels.len() > 1
    }

    fn level(&mut self) -> &mut Level {
        self.levels.last_mut().expect("the block level is never closed")
    }

    fn push(&mut self, kind: Kind<'t>, at: Mark) {
        self.tokens.push_back(Token { kind, at });
    }

    /// Gives up the keys that are too long or that ended with their line.
    fn stale_keys(&mut self) -> Result<(), Bad> {
        let (now, in_flow) = (self.mark, self.in_flow());
        for level in &mut self.levels {
            if let Some(key) = &level.key
                && (!in_flow && key.mark.line < now.line || now.index > key.mark.index + KEY_LOOKAHEAD)
            {
                remove_key(level)?;
            }
        }
        Ok(())
    }

    /// Notes that a key may start here.
    fn save_key(&mut self) {
        if self.key_allowed {
            let required = !self.in_flow()
                && self.indent == self.mark.column as i64
                && self.indents.last().is_some_and(|i| i.block_end);
            let (number, mark) = (self.taken + self.tokens.len(), self.mark);
            self.level().key = Some(SimpleKey { required, number, mark });
        }
    }

    /// Starts a block collection if `mark` is deeper than the indentation, with its token at `pos` of the queue.
    fn roll_indent(&mut self, mark: Mark, pos: usize, kind: Kind<'t>) {
        if self.in_flow() {
            return;
        }
        let column = mark.column as i64;
        if self.indent <= column
            && let Some(last) = self.indents.pop_if(|i| !i.block_end)
        {
            self.indent = last.indent;
        }
        if self.indent < column {
            self.indents.push(Indent {
                indent: self.indent,
                block_end: true,
            });
            self.indent = column;
            self.tokens.insert(pos, Token { kind, at: mark });
        }
    }

    /// Ends the block collections deeper than `column`.
    fn unroll_indent(&mut self, column: i64) {
        if self.in_flow() {
            return;
        }
        while self.indent > column
            && let Some(last) = self.indents.pop()
        {
            self.indent = last.indent;
            if last.block_end {
                self.push(Kind::BlockEnd, self.mark);
            }
        }
    }

    /// Lets what follows on this line start one column deeper than the block collection it is in.
    fn roll_one_column(&mut self) {
        if !self.in_flow() && self.indents.last().is_some_and(|i| i.block_end) {
            self.indents.push(Indent {
                indent: self.indent,
                block_end: false,
            });
            self.indent += 1;
        }
    }

    /// Undoes `roll_one_column`.
    fn unroll_columns(&mut self) {
        while let Some(last) = self.indents.pop_if(|i| !i.block_end) {
            self.indent = last.indent;
        }
    }

    /// The indentation of the block collection around the open flow collections or the scalar.
    fn block_indent(&self) -> i64 {
        match self.indents.last() {
            Some(last) if !last.block_end => last.indent,
            _ => self.indent,
        }
    }

    // Tokens of the structure.

    fn stream_end(&mut self) -> Result<(), Bad> {
        self.all_closed()?;
        remove_key(self.level())?;
        self.unroll_indent(-1);
        self.push(Kind::StreamEnd, self.mark);
        Ok(())
    }

    /// Refuses the end of the document while a bracket is open.
    fn all_closed(&self) -> Result<(), Bad> {
        match self.levels.last() {
            Some(Level { bracket: '[', mark, .. }) => Err(bad("nothing closes this '['", *mark)),
            Some(Level { bracket: '{', mark, .. }) => Err(bad("nothing closes this '{'", *mark)),
            _ => Ok(()),
        }
    }

    fn document_marker(&mut self, kind: Kind<'t>) -> Result<(), Bad> {
        self.all_closed()?;
        self.unroll_indent(-1);
        remove_key(self.level())?;
        self.key_allowed = false;
        self.mark_allowed = matches!(kind, Kind::DocEnd);
        self.push(kind, self.mark);
        self.skip_solid(3);
        Ok(())
    }

    fn flow_start(&mut self, bracket: char) -> Result<(), Bad> {
        self.save_key();
        self.roll_one_column();
        self.levels.push(Level {
            bracket,
            mark: self.mark,
            key: None,
            in_map: bracket == '{',
            in_pair: false,
        });
        self.key_allowed = true;
        self.push(if bracket == '{' { Kind::FlowMap } else { Kind::FlowSeq }, self.mark);
        self.skip_solid(1);
        self.skip_to_eol(true).map(|_| ())
    }

    /// Ends the flow collection that `bracket` opens.
    fn flow_end(&mut self, bracket: char) -> Result<(), Bad> {
        let at = self.mark;
        match (self.level().bracket, bracket) {
            (' ', _) => return Err(bad("this bracket closes nothing", at)),
            ('{', '[') => return Err(bad("'{' closed by ']'", self.level().mark)),
            ('[', '{') => return Err(bad("'[' closed by '}'", self.level().mark)),
            _ => remove_key(self.level())?,
        }
        self.end_pair();
        self.levels.pop();
        self.key_allowed = false;
        self.push(
            if bracket == '{' {
                Kind::FlowMapEnd
            } else {
                Kind::FlowSeqEnd
            },
            at,
        );
        self.skip_solid(1);
        self.skip_to_eol(true)?;
        if self.in_flow() {
            self.value_at = Some(self.at);
        }
        Ok(())
    }

    /// Ends the mapping of one pair in a flow sequence, if this level is in one.
    fn end_pair(&mut self) {
        let at = self.mark;
        let level = self.level();
        if level.in_pair {
            level.in_pair = false;
            level.in_map = false;
            self.push(Kind::FlowMapEnd, at);
        }
    }

    fn flow_entry(&mut self) -> Result<(), Bad> {
        remove_key(self.level())?;
        self.key_allowed = true;
        self.end_pair();
        let level = self.level();
        level.in_map = level.bracket == '{';
        self.push(Kind::FlowEntry, self.mark);
        self.skip_solid(1);
        self.skip_to_eol(true).map(|_| ())
    }

    fn block_entry(&mut self) -> Result<(), Bad> {
        if self.in_flow() {
            return Err(bad("an entry with '-' cannot stand between brackets", self.mark));
        }
        if !self.key_allowed {
            return Err(bad("an entry with '-' cannot stand here", self.mark));
        }
        let start = self.mark;
        self.skip_solid(1);
        self.roll_indent(start, self.tokens.len(), Kind::BlockSeq);
        let tabs = self.skip_to_eol(true)?;
        if tabs && self.next() == '-' && is_blank_or_breakz(self.after_next()) {
            return Err(bad("a tab cannot indent a block", self.mark));
        }
        let c = self.next();
        if is_break(c) || is_flow(c) {
            self.roll_one_column();
        }
        remove_key(self.level())?;
        self.key_allowed = true;
        self.push(Kind::BlockEntry, start);
        Ok(())
    }

    /// `?` and the space after it.
    fn key(&mut self) -> Result<(), Bad> {
        let start = self.mark;
        let in_flow = self.in_flow();
        if in_flow {
            self.level().in_map = true;
        } else {
            if !self.key_allowed {
                return Err(bad("a key cannot start here", start));
            }
            self.roll_indent(start, self.tokens.len(), Kind::BlockMap);
        }
        remove_key(self.level())?;
        self.key_allowed = !in_flow;
        self.skip_solid(1);
        self.after_key = false;
        if !in_flow {
            self.after_key = self.space_after_key()?;
        }
        self.push(Kind::Key, start);
        Ok(())
    }

    /// `:` and the space after it, with the key tokens it reveals.
    fn value(&mut self) -> Result<(), Bad> {
        let start = self.mark;
        let in_flow = self.in_flow();
        let level = self.level();
        let key = level.key.take();
        let (bracket, opened) = (level.bracket, level.mark.line);
        let starts_pair = bracket == '[' && !level.in_map;
        level.in_pair |= starts_pair;
        self.skip_solid(1);
        let tabs = is_blank(self.next()) && self.skip_to_eol(true)?;
        if let Some(key) = key {
            let pos = key.number - self.taken;
            if in_flow && key.mark.line < start.line {
                let open = format!("the '{bracket}' from line {opened} is still open here");
                if self.is_shallow(&key, pos, start) {
                    return Err(bad(format!("{open}, and what it holds has to be indented more"), start));
                }
                if starts_pair {
                    return Err(bad(
                        format!("{open}, and a ':' in it has to be on the line of its key"),
                        start,
                    ));
                }
            }
            self.tokens.insert(
                pos,
                Token {
                    kind: Kind::Key,
                    at: key.mark,
                },
            );
            if starts_pair {
                self.tokens.insert(
                    pos,
                    Token {
                        kind: Kind::FlowMap,
                        at: key.mark,
                    },
                );
            }
            self.roll_indent(key.mark, pos, Kind::BlockMap);
            self.key_allowed = false;
        } else {
            if starts_pair {
                self.push(Kind::FlowMap, start);
            }
            if !in_flow {
                if !self.key_allowed {
                    return Err(bad("mapping values are not allowed in this context", start));
                }
                self.roll_indent(start, self.tokens.len(), Kind::BlockMap);
            }
            self.key_allowed = !in_flow && !tabs;
        }
        self.roll_one_column();
        self.push(Kind::Value, start);
        Ok(())
    }

    /// Whether a flow key over several lines, or its colon, is not deeper than the block collection around it.
    /// `pos` is where the key's tokens start.
    fn is_shallow(&self, key: &SimpleKey, pos: usize, colon: Mark) -> bool {
        let block = self.block_indent();
        let is_shallow = |at: Mark| at.column as i64 <= block;
        if is_shallow(key.mark) || is_shallow(colon) {
            return true;
        }
        // The key's anchor and tag, and its content behind them.
        for token in self.tokens.iter().skip(pos) {
            if is_shallow(token.at) {
                return true;
            }
            if !matches!(token.kind, Kind::Anchor(_) | Kind::Tag(..)) {
                break;
            }
        }
        false
    }

    // Directives.

    fn directive(&mut self) -> Result<(), Bad> {
        self.unroll_indent(-1);
        remove_key(self.level())?;
        self.key_allowed = false;
        let start = self.mark;
        self.skip_solid(1);
        let name = self.word();
        if name.is_empty() || !is_blank_or_breakz(self.next()) {
            return Err(bad("a directive needs a name after its '%'", start));
        }
        let mut commented = false;
        let kind = match name {
            "YAML" => {
                self.skip_blanks(true);
                let major = self.version_number(start)?;
                if self.next() != '.' {
                    return Err(bad("%YAML needs a version such as 1.2", start));
                }
                self.skip_solid(1);
                self.version_number(start)?;
                Kind::Version(major)
            }
            "TAG" => self.tag_rule(start)?,
            _ => {
                while is_blank(self.next()) && !commented {
                    self.skip_blanks(true);
                    commented = self.next() == '#';
                    if !commented {
                        self.word();
                    }
                }
                Kind::OtherRule
            }
        };
        if commented {
            self.comment()?;
        } else {
            self.skip_to_eol(true)?;
        }
        if !is_breakz(self.next()) {
            return Err(bad("a directive has more on its line than it takes", start));
        }
        self.skip_break();
        self.push(kind, start);
        Ok(())
    }

    /// The characters up to white space.
    fn word(&mut self) -> &'t str {
        let from = self.at;
        while is_solid(self.next()) {
            self.skip_solid(1);
        }
        &self.text[from..self.at]
    }

    fn version_number(&mut self, start: Mark) -> Result<u32, Bad> {
        let from = self.at;
        while self.next().is_ascii_digit() {
            self.skip_solid(1);
        }
        match &self.text[from..self.at] {
            digits if digits.len() <= 9 => digits.parse().ok(),
            _ => None,
        }
        .ok_or_else(|| bad("%YAML needs a version such as 1.2", start))
    }

    /// Moves over `!`, `!!` or `!name!`, the name being letters, digits, `-` and `_`.
    fn handle(&mut self) -> &'t str {
        let from = self.at;
        self.skip_solid(1);
        while is_name(self.next()) {
            self.skip_solid(1);
        }
        if self.next() == '!' {
            self.skip_solid(1);
        }
        &self.text[from..self.at]
    }

    fn tag_rule(&mut self, start: Mark) -> Result<Kind<'t>, Bad> {
        const FORM: &str = "%TAG needs a handle such as !e! and the prefix it stands for";
        self.skip_blanks(true);
        if self.next() != '!' {
            return Err(bad(FORM, start));
        }
        let handle = self.handle();
        self.skip_blanks(true);
        let mut prefix = String::new();
        if self.next() == '!' {
            prefix.push('!');
            self.skip_solid(1);
        } else if !is_tag(self.next()) {
            return Err(bad(FORM, start));
        }
        self.tag_text(&mut prefix, is_uri, start)?;
        if !handle.ends_with('!') || !is_blank_or_breakz(self.next()) {
            return Err(bad(FORM, start));
        }
        Ok(Kind::TagRule(handle, prefix))
    }

    // Tags, anchors and aliases.

    fn tag(&mut self) -> Result<(), Bad> {
        const FORM: &str = "a tag has the form !name, !!name, !handle!name or !<name>";
        self.save_key();
        self.key_allowed = false;
        let start = self.mark;
        let mut handle = "";
        let mut suffix = String::new();
        if self.after_next() == '<' {
            self.skip_solid(2);
            self.tag_text(&mut suffix, is_uri, start)?;
            if suffix.is_empty() || self.next() != '>' {
                return Err(bad(FORM, start));
            }
            self.skip_solid(1);
        } else {
            handle = self.handle();
            let whole = handle.len() > 1 && handle.ends_with('!');
            if !whole {
                // There was no second `!`, so what followed the first belongs to the name.
                suffix.push_str(&handle[1..]);
                handle = "!";
            }
            self.tag_text(&mut suffix, is_tag, start)?;
            if suffix.is_empty() {
                if whole {
                    return Err(bad(FORM, start));
                }
                (handle, suffix) = ("", "!".into());
            }
        }
        let ends = match self.next() {
            ',' | ']' | '}' => self.in_flow(),
            c => is_blank_or_breakz(c),
        };
        if !ends {
            return Err(bad(FORM, start));
        }
        self.push(Kind::Tag(handle, suffix), start);
        Ok(())
    }

    /// Reads the characters that `allowed` allows into `out`, `%` with two hex digits standing for a byte.
    fn tag_text(&mut self, out: &mut String, allowed: fn(char) -> bool, start: Mark) -> Result<(), Bad> {
        while allowed(self.next()) {
            if self.next() == '%' {
                out.push(self.uri_escape(start)?);
            } else {
                out.push(self.next());
                self.skip_solid(1);
            }
        }
        Ok(())
    }

    /// The character written as `%` and two hex digits for each of its bytes.
    fn uri_escape(&mut self, start: Mark) -> Result<char, Bad> {
        let mut bytes = [0; 4];
        for n in 0..4 {
            let digits = self.text.as_bytes()[self.at..].strip_prefix(b"%");
            let Some(byte) = digits.and_then(|d| hex(d, 2)) else {
                break;
            };
            bytes[n] = byte as u8;
            self.skip_solid(3);
            match std::str::from_utf8(&bytes[..=n]) {
                Ok(text) => return Ok(char_at(text, 0)),
                // The rest of the character is still to come.
                Err(e) if e.error_len().is_none() => {}
                Err(_) => break,
            }
        }
        Err(bad(
            "a '%' in a tag needs the two hex digits of each byte of a character",
            start,
        ))
    }

    fn anchor(&mut self, alias: bool) -> Result<(), Bad> {
        self.save_key();
        self.key_allowed = false;
        let start = self.mark;
        self.skip_solid(1);
        let from = self.at;
        while is_solid(self.next()) && !is_flow(self.next()) {
            self.skip_solid(1);
        }
        let name = &self.text[from..self.at];
        if name.is_empty() {
            return Err(bad("a '&' or '*' needs a name after it", start));
        }
        self.push(if alias { Kind::Alias(name) } else { Kind::Anchor(name) }, start);
        Ok(())
    }

    // Block scalars.

    fn block_scalar(&mut self, literal: bool) -> Result<(), Bad> {
        self.save_key();
        self.key_allowed = true;
        let start = self.mark;
        self.skip_solid(1);
        self.unroll_columns();
        let mut chomp = None;
        let mut depth = None;
        for _ in 0..2 {
            match self.next() {
                c @ ('+' | '-') if chomp.is_none() => chomp = Some(if c == '+' { Chomp::Keep } else { Chomp::Strip }),
                c @ '1'..='9' if depth.is_none() => depth = c.to_digit(10),
                '0' if depth.is_none() => return Err(bad("a block of text cannot be indented by 0", start)),
                _ => break,
            }
            self.skip_solid(1);
        }
        let chomp = chomp.unwrap_or(Chomp::Clip);
        self.skip_to_eol(true)?;
        self.printable()?;
        if !is_breakz(self.next()) {
            return Err(bad("the text of a block starts on the line after its header", start));
        }
        let header_break = is_break(self.next());
        self.skip_break();
        self.printable()?;
        if self.next() == '\t' {
            return Err(bad("a tab cannot indent a block of text", start));
        }
        // The line breaks since the last line of text.
        let mut breaks = 0;
        let mut indent;
        if let Some(depth) = depth {
            indent = self.indent.max(0) as usize + depth as usize;
            self.skip_indent(indent, &mut breaks);
        } else {
            indent = 0;
            loop {
                self.skip_blanks(false);
                indent = indent.max(self.mark.column);
                if !is_break(self.next()) {
                    break;
                }
                self.skip_break();
                breaks += 1;
            }
            indent = indent.max((self.indent + 1) as usize);
        }
        self.printable()?;
        let mut out = String::new();
        if self.at == self.text.len() {
            if chomp == Chomp::Keep && self.mark.line != start.line {
                let only_blanks = breaks == 0 && self.mark.column > 0;
                push_breaks(&mut out, if only_blanks { header_break as usize } else { breaks });
            }
            self.push(Kind::Scalar(out, false), start);
            return Ok(());
        }
        let column = self.mark.column;
        if column < indent
            && column as i64 > self.indent
            && (self.indent >= 0 || column != 0 || !(self.at_marker() || self.next() == '#'))
        {
            return Err(bad(
                "this line is not indented as the block of text it is in",
                self.mark,
            ));
        }
        let mut after_blank = false;
        let mut broken = false;
        while self.mark.column == indent && self.at < self.text.len() {
            self.printable()?;
            if self.at_marker() {
                break;
            }
            let blank = is_blank(self.next());
            if !literal && broken && !after_blank && !blank {
                if breaks == 0 {
                    out.push(' ');
                }
            } else if broken {
                out.push('\n');
            }
            push_breaks(&mut out, breaks);
            broken = false;
            breaks = 0;
            after_blank = blank;
            let from = self.at;
            while !is_breakz(self.next()) {
                self.printable()?;
                self.skip();
            }
            out.push_str(&self.text[from..self.at]);
            if self.at == self.text.len() {
                break;
            }
            self.printable()?;
            self.skip_break();
            broken = true;
            self.skip_indent(indent, &mut breaks);
        }
        self.printable()?;
        if chomp != Chomp::Strip {
            let unfinished = self.at == self.text.len() && self.mark.column >= indent.max(1);
            if broken || unfinished {
                out.push('\n');
            }
        }
        if chomp == Chomp::Keep {
            push_breaks(&mut out, breaks);
        }
        self.push(Kind::Scalar(out, false), start);
        Ok(())
    }

    /// Moves over empty lines and the indentation of the next line, and adds the line breaks to `breaks`.
    fn skip_indent(&mut self, indent: usize, breaks: &mut usize) {
        loop {
            while self.mark.column < indent && self.next() == ' ' {
                self.skip();
            }
            if !is_break(self.next()) {
                return;
            }
            self.skip_break();
            *breaks += 1;
        }
    }

    // Quoted scalars.

    fn quoted(&mut self, quote: char) -> Result<(), Bad> {
        self.save_key();
        self.key_allowed = false;
        let start = self.mark;
        let text = self.quoted_text(quote)?;
        self.push(Kind::Scalar(text, false), start);
        self.value_at = match self.skip_to_token()? {
            true => None,
            false => Some(self.at),
        };
        Ok(())
    }

    /// The content of a quoted scalar. The scanner moves on to the end of its line.
    fn quoted_text(&mut self, quote: char) -> Result<String, Bad> {
        let start = self.mark;
        let mut out = String::new();
        self.skip_solid(1);
        loop {
            if self.at_marker() || self.at == self.text.len() {
                return Err(bad("nothing closes this quote", start));
            }
            self.printable()?;
            // Whether white space is at the start of a line, where it does not count.
            let mut folding = false;
            loop {
                out.push_str(self.skip_run(if quote == '"' { b"\"\\" } else { b"'" }));
                let c = self.next();
                if is_blank_or_breakz(c) || !is_printable(c) {
                    break;
                }
                if c == quote {
                    if quote == '"' || self.after_next() != quote {
                        break;
                    }
                    out.push(quote);
                    self.skip_solid(2);
                } else if c == '\\' && quote == '"' {
                    if is_break(self.after_next()) {
                        self.skip_solid(1);
                        self.skip_break();
                        folding = true;
                        break;
                    }
                    out.push(self.escape()?);
                } else {
                    out.push(c);
                    self.skip_solid(1);
                }
            }
            if self.next() == quote && !folding {
                break;
            }
            let from = self.at;
            // Whether the text's line ended here, and how many empty lines follow.
            let mut ended = false;
            let mut breaks = 0;
            loop {
                let c = self.next();
                if is_blank(c) {
                    if folding && c == '\t' && (self.mark.column as i64) < self.indent {
                        return Err(bad("a tab cannot indent a block", self.mark));
                    }
                    self.skip();
                } else if is_break(c) {
                    self.skip_break();
                    if folding {
                        breaks += 1;
                    } else {
                        ended = true;
                    }
                    folding = true;
                } else {
                    break;
                }
            }
            if !folding {
                out.push_str(&self.text[from..self.at]);
                continue;
            }
            let is_shallow = !self.in_flow() && self.mark.column as i64 <= self.block_indent();
            if ended && is_shallow && self.next() != quote && self.at < self.text.len() {
                let open = format!("the quote from line {} is still open here", start.line);
                return Err(bad(format!("{open}, and its text has to be indented more"), self.mark));
            }
            if ended && breaks == 0 {
                out.push(' ');
            }
            push_breaks(&mut out, breaks);
        }
        self.skip_solid(1);
        self.skip_to_eol(true)?;
        self.printable()?;
        let closed = match self.next() {
            c if is_breakz(c) => true,
            ',' | '}' | ']' => self.in_flow(),
            ':' => self.in_flow() || start.line == self.mark.line,
            _ => false,
        };
        if !closed {
            return Err(bad("nothing may follow a quoted text here", self.mark));
        }
        Ok(out)
    }

    /// The character a backslash and what follows it stand for.
    fn escape(&mut self) -> Result<char, Bad> {
        let start = self.mark;
        let digits = match self.after_next() {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            c => {
                let c = match c {
                    '0' => '\0',
                    'a' => '\x07',
                    'b' => '\x08',
                    't' | '\t' => '\t',
                    'n' => '\n',
                    'v' => '\x0b',
                    'f' => '\x0c',
                    'r' => '\r',
                    'e' => '\x1b',
                    ' ' | '"' | '/' | '\\' => c,
                    'N' => '\u{85}',
                    '_' => '\u{a0}',
                    'L' => '\u{2028}',
                    'P' => '\u{2029}',
                    _ => return Err(bad("a backslash in double quotes starts no escape here", start)),
                };
                self.skip_solid(2);
                return Ok(c);
            }
        };
        let mut code = self.hex_digits(digits);
        if digits == 4
            && let Some(high @ 0xd800..=0xdbff) = code
        {
            // A character past 0xFFFF as two UTF-16 units.
            code = match self.next() == '\\' && self.after_next() == 'u' {
                true => self.hex_digits(4).filter(|low| (0xdc00..=0xdfff).contains(low)),
                false => None,
            }
            .map(|low| 0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00));
        }
        code.and_then(char::from_u32)
            .ok_or_else(|| bad("this escape names no character", start))
    }

    /// Moves over a backslash, a letter and `n` hex digits, and gives the number they write.
    fn hex_digits(&mut self, n: usize) -> Option<u32> {
        let value = hex(&self.text.as_bytes()[self.at + 2..], n)?;
        self.skip_solid(2 + n);
        Some(value)
    }

    // Plain scalars.

    fn plain(&mut self) -> Result<(), Bad> {
        self.save_key();
        self.key_allowed = false;
        self.unroll_columns();
        let indent = self.indent + 1;
        let start = self.mark;
        let mut out = String::new();
        // Where the white space since the last word of this line starts.
        let mut gap = None;
        let mut broken = false;
        let mut breaks = 0;
        loop {
            let c = self.next();
            if c == '#' || self.at_marker() {
                if c == '#' && !out.is_empty() && gap.is_some() && !self.in_flow() {
                    self.interrupted = Some(self.mark);
                }
                break;
            }
            if out.is_empty() && self.in_flow() && c == '-' && is_flow(self.after_next()) {
                return Err(bad(
                    "a text without quotes cannot start with '-' and a bracket",
                    self.mark,
                ));
            }
            if !is_blank_or_breakz(c) && self.at_plain() {
                if self.line_start {
                    if broken && breaks == 0 {
                        out.push(' ');
                    }
                    push_breaks(&mut out, breaks);
                    broken = false;
                    breaks = 0;
                } else if let Some(gap) = gap {
                    out.push_str(&self.text[gap..self.at]);
                }
                gap = None;
                let from = self.at;
                while !is_blank_or_breakz(self.next()) && self.at_plain() {
                    self.printable()?;
                    self.skip_solid(1);
                    self.skip_run(b":,[]{}");
                }
                out.push_str(&self.text[from..self.at]);
            }
            if !is_blank(self.next()) && !is_break(self.next()) {
                break;
            }
            loop {
                let c = self.next();
                if is_break(c) {
                    if self.line_start {
                        breaks += 1;
                    } else {
                        broken = true;
                    }
                    gap = None;
                    self.skip_break();
                } else if !is_blank(c) {
                    break;
                } else if !self.line_start {
                    gap.get_or_insert(self.at);
                    self.skip();
                } else if c == '\t' && (self.mark.column as i64) < indent {
                    self.skip_to_eol(true)?;
                    if !is_breakz(self.next()) {
                        return Err(bad("a tab cannot indent a block", self.mark));
                    }
                } else {
                    self.skip();
                }
            }
            if !self.in_flow() && (self.mark.column as i64) < indent {
                break;
            }
        }
        if self.line_start {
            self.key_allowed = true;
        }
        self.printable()?;
        if out.is_empty() {
            return Err(unexpected(self.next(), start));
        }
        self.push(Kind::Scalar(out, true), start);
        Ok(())
    }
}

/// Gives up the key that may have started at this level.
fn remove_key(level: &mut Level) -> Result<(), Bad> {
    match level.key.take() {
        Some(key) if key.required => Err(bad("a key needs a ':' after it on its line", key.mark)),
        _ => Ok(()),
    }
}

fn push_breaks(out: &mut String, n: usize) {
    out.extend(std::iter::repeat_n('\n', n));
}

/// The number that the first `n` of `digits` write in hex.
fn hex(digits: &[u8], n: usize) -> Option<u32> {
    let digits = digits.get(..n)?;
    digits
        .iter()
        .try_fold(0u32, |value, d| Some(value << 4 | (*d as char).to_digit(16)?))
}

fn char_at(text: &str, at: usize) -> char {
    match text.as_bytes().get(at) {
        Some(b) if b.is_ascii() => *b as char,
        Some(_) => text[at..].chars().next().unwrap_or('\0'),
        None => '\0',
    }
}

fn is_break(c: char) -> bool {
    c == '\n' || c == '\r'
}

fn is_breakz(c: char) -> bool {
    is_break(c) || c == '\0'
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn is_blank_or_breakz(c: char) -> bool {
    is_blank(c) || is_breakz(c)
}

fn is_flow(c: char) -> bool {
    matches!(c, ',' | '[' | ']' | '{' | '}')
}

/// Whether YAML allows `c` in a text at all.
fn is_printable(c: char) -> bool {
    matches!(c, ' '..='~' | '\t' | '\n' | '\r' | '\u{85}' | '\u{a0}'..='\u{fffd}' | '\u{10000}'..)
}

/// Printable, and no white space or byte order mark.
fn is_solid(c: char) -> bool {
    is_printable(c) && !is_blank(c) && !is_break(c) && c != BOM
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_uri(c: char) -> bool {
    is_name(c) || c.is_ascii() && b"#;/?:@&=+$,.!~*'()[]%".contains(&(c as u8))
}

fn is_tag(c: char) -> bool {
    is_uri(c) && !is_flow(c) && c != '!'
}

/// The error for a character that may not stand where it does.
fn unexpected(c: char, at: Mark) -> Bad {
    match c {
        ' '..='~' => bad(format!("a text cannot start with `{c}` unless it is quoted"), at),
        _ => bad(format!("the character U+{:04X} is not allowed", c as u32), at),
    }
}
