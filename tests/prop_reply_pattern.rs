//! What holds for tool calls read in a format measured from a model's own template
//! (`crates/vm/src/reply_pattern.rs`), tried on generated formats, calls and replies: those a
//! format writes, those cut or damaged, and text that only looks like either.
use affordance::reply_pattern::Pattern;
use affordance_test_support::tape::{Tape, check};
use serde_json::{Value as J, json};

/// How a format writes a turn's calls: `head`, then each call (`open`, its name, `named`, its
/// arguments, `close`) with `between` them, then `tail`.
#[derive(Clone, Debug)]
struct Format {
    head: String,
    open: String,
    named: String,
    args: Args,
    close: String,
    between: String,
    tail: String,
    think: Option<[String; 2]>,
    /// The text before and after the tool's name in a call id, for a format that writes the id alone.
    id: Option<[String; 2]>,
}

#[derive(Clone, Debug)]
enum Args {
    /// One JSON object.
    Json,
    /// `before` key `value` `quote` value `quote` `after`, with `between` them.
    Pairs {
        before: String,
        value: String,
        quote: String,
        after: String,
        between: String,
    },
}

#[derive(Clone, Debug)]
struct Call {
    name: String,
    id: String,
    args: serde_json::Map<String, J>,
}

impl Format {
    fn write(&self, calls: &[Call]) -> String {
        let written: Vec<String> = calls
            .iter()
            .map(|call| {
                let args = match &self.args {
                    Args::Json => J::from(call.args.clone()).to_string(),
                    Args::Pairs {
                        before,
                        value,
                        quote,
                        after,
                        between,
                    } => {
                        let pair = |(key, arg): (&String, &J)| match arg {
                            J::String(text) => format!("{before}{key}{value}{quote}{text}{quote}{after}"),
                            arg => format!("{before}{key}{value}{arg}{after}"),
                        };
                        call.args.iter().map(pair).collect::<Vec<_>>().join(between)
                    }
                };
                let name = if self.id.is_some() { &call.id } else { &call.name };
                format!("{}{name}{}{args}{}", self.open, self.named, self.close)
            })
            .collect();
        format!("{}{}{}", self.head, written.join(&self.between), self.tail)
    }

    /// The texts it writes around calls and arguments.
    fn marks(&self) -> Vec<&str> {
        let mut marks = vec![
            &self.head,
            &self.open,
            &self.named,
            &self.close,
            &self.between,
            &self.tail,
        ];
        if let Args::Pairs {
            before,
            value,
            quote,
            after,
            between,
        } = &self.args
        {
            marks.extend([before, value, quote, after, between]);
        }
        let marks = marks.into_iter().map(String::as_str);
        marks.filter(|mark| !mark.trim().is_empty()).collect()
    }

    /// Where each call of a reply is over, in bytes: when all of it is written, and when the text that closes it
    /// is but for the control token at its end. A model's server stops the reply at that token and leaves it out.
    /// (Nothing in the format's text says that `。` after a call is not of the text between two: such a call is
    /// closed where its JSON is.)
    fn ends(&self, calls: &[Call]) -> Vec<(usize, usize)> {
        let token = |close: &str| match close.chars().next_back() {
            Some('>') => close.rfind('<'),
            Some(']') => close.rfind('['),
            _ => None,
        };
        let brackets = self.close.ends_with(['>', ']', '}', ')']);
        let before_token = match self.args {
            Args::Json if !brackets => 0,
            _ => token(&self.close).unwrap_or(self.close.len()),
        };
        let end = |n: usize| {
            let end = self.write(&calls[..n]).len() - self.tail.len();
            let closed = end - self.close.len() + self.close[..before_token].trim_end().len();
            (end, closed)
        };
        (1..=calls.len()).map(end).collect()
    }

    /// A call's arguments as they are read: where strings are written bare, every value is its text.
    fn reads(&self, call: &Call) -> J {
        let bare = matches!(&self.args, Args::Pairs { quote, .. } if quote.is_empty());
        let read = |arg: &J| match arg {
            J::String(_) => arg.clone(),
            arg if bare => J::String(arg.to_string()),
            arg => arg.clone(),
        };
        J::Object(call.args.iter().map(|(k, v)| (k.clone(), read(v))).collect())
    }

    /// What a template app measures of the format (`callProbe` in `views/template_apps/chat.tsx`).
    fn probe(&self) -> J {
        let mark = |kind: char, i: usize| format!("{kind}{i}");
        let call = |i: usize, args: &[usize], number: bool| Call {
            name: mark('\u{e010}', i),
            id: mark('\u{e040}', i - 1),
            args: args
                .iter()
                .map(|k| {
                    let value = if number { json!(7) } else { json!(mark('\u{e030}', *k)) };
                    (mark('\u{e020}', *k), value)
                })
                .collect(),
        };
        json!({
            "one": self.write(&[call(1, &[1], false)]),
            "pair": self.write(&[call(1, &[1, 2], false)]),
            "number": self.write(&[call(1, &[1], true)]),
            "none": self.write(&[call(1, &[], false)]),
            "two": self.write(&[call(1, &[1], false), call(2, &[2], false)]),
            "think": self.think,
            "id_name": self.id,
        })
    }
}

/// Formats as models' templates write them: head, before the name, after it, after the arguments,
/// between calls, tail; and for one that writes pairs, what is before a key, between it and its
/// value, around a string, after it, and between pairs.
type Row = ([&'static str; 6], Option<[&'static str; 5]>);
const FORMATS: [Row; 12] = [
    (
        [
            "",
            "<tool_call>\n{\"name\": \"",
            "\", \"arguments\": ",
            "}\n</tool_call>",
            "\n",
            "",
        ],
        None,
    ),
    (["", "[TOOL_CALLS]", "[ARGS]", "", "", ""], None),
    (
        ["[TOOL_CALLS] [", "{\"name\": \"", "\", \"arguments\": ", "}", ", ", "]"],
        None,
    ),
    (
        [
            "<｜tool▁calls▁begin｜>",
            "<｜tool▁call▁begin｜>function<｜tool▁sep｜>",
            "\n```json\n",
            "\n```<｜tool▁call▁end｜>",
            "\n",
            "<｜tool▁calls▁end｜>",
        ],
        None,
    ),
    (["✿", "工具:", "，参数：", "。", "👍🏽", "✿"], None),
    (
        [
            "",
            "<tool_call>\n<function=",
            ">\n",
            "\n</function>\n</tool_call>",
            "\n",
            "",
        ],
        Some(["<parameter=", ">\n", "", "\n</parameter>", "\n"]),
    ),
    (
        ["", "<tool_call>", "\n", "\n</tool_call>", "\n", ""],
        Some(["<arg_key>", "</arg_key>\n<arg_value>", "", "</arg_value>", "\n"]),
    ),
    (
        ["", "<start_function_call>call:", "{", "}<end_function_call>", "", ""],
        Some(["", ":", "<escape>", "", ","]),
    ),
    (["[", "", "(", ")", ", ", "]"], Some(["", "=", "\"", "", ", "])),
    (
        [
            "<｜DSML｜calls>\n",
            "<｜DSML｜invoke name=\"",
            "\">\n",
            "\n</｜DSML｜invoke>",
            "\n",
            "\n</｜DSML｜calls>",
        ],
        Some(["<｜DSML｜parameter name=\"", "\">", "", "</｜DSML｜parameter>", "\n"]),
    ),
    (
        ["呼", "び:", "《", "》", "、", "終"],
        Some(["〈", "＝", "", "〉", "・"]),
    ),
    (
        ["", "<call name=\"", "\" ", "/>", "\n", ""],
        Some(["", "=", "\"", "", " "]),
    ),
];

fn format(t: &mut Tape) -> Format {
    let row = *t.choose(&FORMATS);
    let own = |s: &str| s.to_string();
    let mut format = Format {
        think: t.bool().then(|| {
            let marks = [
                ["<think>\n", "\n</think>\n\n"],
                ["[THINK]", "[/THINK]"],
                ["《思", "考》"],
            ];
            t.choose(&marks).map(own)
        }),
        ..written(row)
    };
    // Some formats write a call's id, which has the tool's name in it, and not the name.
    if row.1.is_none() && t.one_in(4) {
        format.id = Some([["functions.", ":"], ["", "·"], ["呼", ""]][t.pick(3)].map(own));
        (format.open, format.named) = (own("<|call_begin|>"), own("<|call_argument_begin|>"));
    }
    format
}

/// The format of a row, with no thinking.
fn written(([head, open, named, close, between, tail], pairs): Row) -> Format {
    let own = |s: &str| s.to_string();
    Format {
        head: own(head),
        open: own(open),
        named: own(named),
        args: pairs.map_or(Args::Json, |[before, value, quote, after, between]| Args::Pairs {
            before: own(before),
            value: own(value),
            quote: own(quote),
            after: own(after),
            between: own(between),
        }),
        close: own(close),
        between: own(between),
        tail: own(tail),
        think: None,
        id: None,
    }
}

/// Text with nothing of any format in it.
fn plain(t: &mut Tape, most: usize) -> String {
    let word = |t: &mut Tape| *t.choose(&["a", "bc", "Oslo", "é", "日本", "👍🏽", "a\u{301}", "\u{e011}", "7", "0.5"]);
    t.vec_of(most, word).join(" ")
}

/// Text in JSON, which can say anything: also `marks`, what the format itself writes around it.
fn quoted(t: &mut Tape, most: usize, marks: &[&str]) -> String {
    if t.bool() {
        return t.utf8_string(most);
    }
    let piece = |t: &mut Tape| match t.bool() {
        true if !marks.is_empty() => *t.choose(marks),
        _ => *t.choose(&[
            "a", ",", "}", "]", "{", "[", ":", "\"", "\\", " ", "\n", "},{", "\"}", "é",
        ]),
    };
    t.vec_of(most.div_ceil(2), piece).concat()
}

fn value(t: &mut Tape, depth: usize, marks: &[&str]) -> J {
    match t.pick(if depth == 0 { 4 } else { 6 }) {
        0 => json!(quoted(t, 8, marks)),
        1 => json!(t.u64() as i64),
        2 => json!(t.bool()),
        3 => J::Null,
        4 => t.vec_of(3, |t| value(t, depth - 1, marks)).into(),
        _ => J::Object(
            t.vec_of(3, |t| (quoted(t, 4, marks), value(t, depth - 1, marks)))
                .into_iter()
                .collect(),
        ),
    }
}

fn call(t: &mut Tape, format: &Format, at: usize) -> Call {
    let name = t
        .choose(&["go", "get_weather", "a.b-c", "été", "天気", "x"])
        .to_string();
    let [before, after] = format.id.clone().unwrap_or_default();
    // An id ends with a count where its format has something before one.
    let count = if after.is_empty() {
        String::new()
    } else {
        at.to_string()
    };
    let marks = format.marks();
    let args = match format.args {
        Args::Json => t
            .vec_of(3, |t| (quoted(t, 6, &marks), value(t, 2, &marks)))
            .into_iter()
            .collect(),
        // Text is written as it is: what it says is not to look like the format's own. Any other value
        // is JSON, and a text in it can say anything.
        Args::Pairs { .. } => {
            let keys = ["city", "k", "名"];
            let count = 1 + t.pick(3);
            let count = if t.one_in(5) { 0 } else { count };
            keys[..count]
                .iter()
                .map(|k| {
                    let other = t.one_in(3).then(|| value(t, 2, &marks)).filter(|v| !v.is_string());
                    (k.to_string(), other.unwrap_or_else(|| json!(plain(t, 4))))
                })
                .collect()
        }
    };
    Call {
        id: format!("{before}{name}{after}{count}"),
        name,
        args,
    }
}

/// What a model writes the way its template does is read as what it wrote: its thinking, its text,
/// and each call with its name, id and arguments.
#[test]
fn a_reply_written_as_the_format_writes_one_is_read_as_what_it_says() {
    check(|t| {
        let format = format(t);
        let pattern = Pattern::derive(&format.probe()).unwrap_or_else(|e| panic!("{e}: {format:?}"));
        let mut at = 0;
        let mut calls = t.vec_of(3, |t| {
            at += 1;
            call(t, &format, at)
        });
        if calls.is_empty() {
            calls.push(call(t, &format, 0));
        }
        let thought = format.think.is_some().then(|| plain(t, 4));
        // (A format whose calls begin with a name, `[go(..)]`, has nothing to tell them from text by.)
        let prose = if format.head.len() + format.open.len() > 1 {
            plain(t, 4)
        } else {
            String::new()
        };
        let thinking = thought.as_ref().zip(format.think.as_ref());
        let thinking = thinking.map_or(String::new(), |(thought, [open, close])| {
            format!("{open}{thought}{close}")
        });
        let reply = format!("{thinking}{prose}{}", format.write(&calls));
        let read = pattern.read(&reply, false);
        let said = format!("{reply:?} is read as {read:?} with {pattern:?}");
        assert!(
            read.errors.is_empty() && read.think_closed && read.trailing.is_empty(),
            "{said}"
        );
        assert_eq!((&read.think, &read.prose), (&thought, &prose), "{said}");
        assert_eq!(read.calls.len(), calls.len(), "{said}");
        for (read, call) in read.calls.iter().zip(&calls) {
            assert_eq!(read.name, call.name, "{said}");
            assert_eq!(read.id, format.id.as_ref().map(|_| call.id.clone()), "{said}");
            assert_eq!(read.args, format.reads(call), "{said}");
        }
    });
}

/// The calls `pattern` reads in any text. What is read is in the text: no part of it is made up, and
/// there are no more calls than it has places for.
fn calls_of(pattern: &Pattern, reply: &str, in_think: bool) -> Vec<affordance::reply::Call> {
    let read = pattern.read(reply, in_think);
    let said = format!("{reply:?} is read as {read:?}");
    let parts = [Some(&read.prose), Some(&read.trailing), read.think.as_ref()];
    let named = read.calls.iter().flat_map(|c| [Some(&c.name), c.id.as_ref()]);
    assert!(
        parts
            .into_iter()
            .chain(named)
            .flatten()
            .all(|part| reply.contains(part.as_str())),
        "{said}"
    );
    assert!(read.calls.iter().all(|c| c.args.is_object()), "{said}");
    assert!(read.calls.len() <= reply.chars().count() + 1, "{said}");
    assert!(read.errors.iter().all(|e| !e.is_empty()), "{said}");
    read.calls
}

/// A reply stops anywhere (its token limit), and a model makes mistakes: what is read of it then is
/// the calls it had finished, or an error that says what is wrong. A call it had only begun is none:
/// what is read of it would run with a name cut short, or without the rest of its arguments.
#[test]
fn a_cut_or_damaged_reply_is_read_as_calls_it_has_or_as_an_error() {
    check(|t| {
        let format = format(t);
        let pattern = Pattern::derive(&format.probe()).unwrap();
        let calls = [call(t, &format, 0), call(t, &format, 1)];
        let reply = format.write(&calls);
        let mut chars: Vec<char> = reply.chars().collect();
        let cut: String = chars[..t.usize_range(0, chars.len())].iter().collect();
        let read = calls_of(&pattern, &cut, false);
        assert!(read.len() <= calls.len(), "{cut:?} is read as {read:?}");
        for (read, call) in read.iter().zip(&calls) {
            assert_eq!(
                (&read.name, &read.args),
                (&call.name, &format.reads(call)),
                "{cut:?} with {pattern:?}"
            );
        }
        for _ in 0..1 + t.pick(4) {
            let at = t.usize_range(0, chars.len());
            let to = t.usize_range(at, chars.len().min(at + 6));
            chars.splice(at..to, t.utf8_string(3).chars());
        }
        let damaged: String = chars.into_iter().collect();
        calls_of(&pattern, &damaged, t.bool());
    });
}

/// A reply that stops anywhere, with nothing to say that it was cut off (`cut_off` is false), has the calls whose
/// closing text it reached, and no other: a call that is not closed would run without the rest of what it says.
#[test]
fn every_beginning_of_a_reply_has_only_the_calls_that_are_closed_in_it() {
    check(|t| {
        let format = format(t);
        let pattern = Pattern::derive(&format.probe()).unwrap();
        let calls = [call(t, &format, 0), call(t, &format, 1), call(t, &format, 2)];
        let calls = &calls[..2 + t.pick(2)];
        let (reply, ends) = (format.write(calls), format.ends(calls));
        for (cut, _) in reply.char_indices().chain([(reply.len(), ' ')]) {
            let begun = &reply[..cut];
            let read = pattern.read(begun, false);
            let said = || format!("{begun:?} is read as {read:?} with {pattern:?}");
            let closed = ends.iter().take_while(|(_, closed)| *closed <= cut).count();
            assert!(read.calls.len() <= closed, "{closed} calls are closed: {}", said());
            // None is left out, unless what follows them is an error.
            let whole = ends.iter().take_while(|(end, _)| *end <= cut).count();
            let refused = !read.errors.is_empty() || !read.prose.is_empty();
            assert!(
                read.calls.len() >= whole || refused,
                "{whole} calls are whole: {}",
                said()
            );
            for (read, call) in read.calls.iter().zip(calls) {
                let call = (&call.name, &format.reads(call));
                assert_eq!((&read.name, &read.args), call, "{}", said());
            }
        }
    });
}

/// The formats of `FORMATS` that write calls as Qwen3-Coder and as FunctionGemma do.
fn known(open: &str) -> Pattern {
    let row = FORMATS.iter().find(|row| row.0[1] == open).unwrap();
    Pattern::derive(&written(*row).probe()).unwrap()
}

#[test]
fn a_second_call_that_only_begins_is_not_read_as_one_without_arguments() {
    let format = known("<tool_call>\n<function=");
    let first = "<tool_call>\n<function=go>\n<parameter=city>\nOslo\n</parameter>\n</function>\n</tool_call>";
    let second = "\n<tool_call>\n<function=stop>\n</function>\n</tool_call>";
    let go = ("go".to_string(), json!({"city": "Oslo"}));
    for (at, _) in second.char_indices() {
        let read = calls_of(&format, &format!("{first}{}", &second[..at]), false);
        let read: Vec<_> = read.into_iter().map(|c| (c.name, c.args)).collect();
        assert_eq!(read, std::slice::from_ref(&go), "{:?}", &second[..at]);
    }
    let read = calls_of(&format, &format!("{first}{second}"), false);
    let read: Vec<_> = read.into_iter().map(|c| (c.name, c.args)).collect();
    assert_eq!(read, [go, ("stop".into(), json!({}))]);
}

#[test]
fn a_comma_in_a_list_is_not_the_one_between_two_arguments() {
    let format = known("<start_function_call>call:");
    let read = calls_of(
        &format,
        "<start_function_call>call:go{a:[1,2],b:3}<end_function_call>",
        false,
    );
    let read: Vec<_> = read.into_iter().map(|c| (c.name, c.args)).collect();
    assert_eq!(read, [("go".into(), json!({"a": [1, 2], "b": 3}))]);
}

/// A model's server leaves out the token that stopped the reply, which can be the last of what closes a call.
#[test]
fn a_call_without_its_stop_token_has_every_argument_and_an_open_one_is_an_error() {
    let format = known("<start_function_call>call:");
    for (arg, value) in [
        ("7", json!(7)),
        ("[1,{\"b\":2}]", json!([1, {"b": 2}])),
        ("{\"b\":[]}", json!({"b": []})),
        ("<escape>x}<escape>", json!("x}")),
        ("{\"}<end_function_call>\":1}", json!({"}<end_function_call>": 1})),
    ] {
        let open = format!("<start_function_call>call:go{{a:{arg}");
        for stopped in ["}", "}<end_func", "}<end_function_call>"] {
            let read = calls_of(&format, &format!("{open}{stopped}"), false);
            let read: Vec<_> = read.into_iter().map(|c| (c.name, c.args)).collect();
            assert_eq!(read, [("go".into(), json!({"a": value}))], "{open}{stopped}");
        }
        let read = format.read(&open, false);
        assert!(read.calls.is_empty() && !read.errors.is_empty(), "{open}: {read:?}");
    }
}

const PIECES: [&str; 40] = [
    "\u{e010}1",
    "\u{e020}1",
    "\u{e030}1",
    "\u{e040}0",
    "\u{e010}2",
    "\u{e020}2",
    "\u{e030}2",
    "\u{e040}1",
    "\u{e010}",
    "\u{e020}",
    "\\ue0101",
    "\\uE0301",
    "\\ue0",
    "{",
    "}",
    "{\"",
    "\":\"",
    "\"}",
    "[",
    "]",
    "7",
    " ",
    "\n",
    "\u{3000}",
    "<think>",
    "</think>",
    "<|think|>",
    "<",
    ">",
    "｜",
    "é",
    "日本",
    "👍🏽",
    "\u{301}",
    "=",
    ":",
    ",",
    "\"",
    "call",
    "\0",
];

/// A template can write anything, and so can a model that reads one. A format is refused with what
/// is wrong with it, or read; no text in it stops the reader or keeps it going.
#[test]
fn any_text_measured_as_a_format_is_refused_or_reads_any_reply() {
    check(|t| {
        let text = |t: &mut Tape, most| t.vec_of(most, |t| *t.choose(&PIECES)).concat();
        // Half the formats begin as one that is read does, so that more than the first check is reached.
        let given = t.bool().then(|| format(t).probe());
        let mut probe = given.unwrap_or_else(|| {
            let call = "\u{e010}1 \u{e020}1 \u{e030}1";
            json!({"one": call, "pair": format!("{call} \u{e020}2 \u{e030}2"), "number": "\u{e010}1 \u{e020}1 7"})
        });
        for key in ["one", "pair", "number", "none", "two"] {
            if t.one_in(3) {
                let (written, mut chars) = (text(t, 4), vec![]);
                chars.extend(probe[key].as_str().unwrap_or_default().chars());
                let at = t.usize_range(0, chars.len());
                let to = t.usize_range(at, chars.len());
                chars.splice(at..to, written.chars());
                probe[key] = J::String(chars.into_iter().collect());
            } else if t.one_in(8) {
                probe[key] = [J::Null, json!(7), json!([])][t.pick(3)].clone();
            }
        }
        for key in ["think", "id_name"] {
            if t.one_in(3) {
                probe[key] = [json!([text(t, 2), text(t, 2)]), json!([text(t, 2)]), json!("x")][t.pick(3)].clone();
            }
        }
        let pattern = match Pattern::derive(&probe) {
            Ok(pattern) => pattern,
            Err(error) => return assert!(!error.is_empty(), "{probe}"),
        };
        for _ in 0..3 {
            // A reply of its pieces, or of what the format wrote itself.
            let reply = t.vec_of(12, |t| match t.pick(4) {
                0 => probe[*t.choose(&["one", "pair", "two", "none"])]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                1 => plain(t, 2),
                _ => t.choose(&PIECES).to_string(),
            });
            let reply = reply.concat();
            calls_of(&pattern, &reply, t.bool());
        }
    });
}
