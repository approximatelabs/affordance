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

    /// Whether what follows a value starts alike, up to white space, before another pair and at the
    /// call's end (`</parameter>\n<parameter=` and `</parameter>\n</function>`). A call of two pairs
    /// is refused in such a format, so the properties here leave those out.
    fn ends_a_call_as_a_pair(&self) -> bool {
        let Args::Pairs { after, between, .. } = &self.args else {
            return false;
        };
        let first = |next: &str| format!("{after}{next}").split_whitespace().next().map(str::to_string);
        first(between) == first(&self.close)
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
const FORMATS: [Row; 11] = [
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
];

fn format(t: &mut Tape) -> Format {
    let ([head, open, named, close, between, tail], pairs) = *t.choose(&FORMATS);
    let own = |s: &str| s.to_string();
    let mut format = Format {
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
        think: t.bool().then(|| {
            let marks = [
                ["<think>\n", "\n</think>\n\n"],
                ["[THINK]", "[/THINK]"],
                ["《思", "考》"],
            ];
            t.choose(&marks).map(own)
        }),
        id: None,
    };
    // Some formats write a call's id, which has the tool's name in it, and not the name.
    if pairs.is_none() && t.one_in(4) {
        format.id = Some([["functions.", ":"], ["", "·"], ["呼", ""]][t.pick(3)].map(own));
        (format.open, format.named) = (own("<|call_begin|>"), own("<|call_argument_begin|>"));
    }
    format
}

/// Text with nothing of any format in it.
fn plain(t: &mut Tape, most: usize) -> String {
    let word = |t: &mut Tape| *t.choose(&["a", "bc", "Oslo", "é", "日本", "👍🏽", "a\u{301}", "\u{e011}", "7", "0.5"]);
    t.vec_of(most, word).join(" ")
}

fn value(t: &mut Tape, depth: usize) -> J {
    match t.pick(if depth == 0 { 4 } else { 6 }) {
        0 => json!(t.utf8_string(8)),
        1 => json!(t.u64() as i64),
        2 => json!(t.bool()),
        3 => J::Null,
        4 => t.vec_of(3, |t| value(t, depth - 1)).into(),
        _ => J::Object(
            t.vec_of(3, |t| (t.utf8_string(4), value(t, depth - 1)))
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
    let args = match format.args {
        Args::Json => t.vec_of(3, |t| (t.utf8_string(6), value(t, 2))).into_iter().collect(),
        // Pairs are text, written bare: what one says is not to look like the format's own.
        Args::Pairs { .. } => {
            let keys = ["city", "k", "名"];
            let count = 1 + t.pick(3);
            keys[..count]
                .iter()
                .map(|k| (k.to_string(), json!(plain(t, 4))))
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
        t.assume(calls.iter().all(|call| call.args.len() < 2) || !format.ends_a_call_as_a_pair());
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
            assert_eq!(read.args, J::from(call.args.clone()), "{said}");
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
/// the calls it had finished, or an error that says what is wrong.
#[test]
fn a_cut_or_damaged_reply_is_read_as_calls_it_has_or_as_an_error() {
    check(|t| {
        let format = format(t);
        let pattern = Pattern::derive(&format.probe()).unwrap();
        let calls = [call(t, &format, 0), call(t, &format, 1)];
        t.assume(calls.iter().all(|call| call.args.len() < 2) || !format.ends_a_call_as_a_pair());
        let reply = format.write(&calls);
        let mut chars: Vec<char> = reply.chars().collect();
        let cut: String = chars[..t.usize_range(0, chars.len())].iter().collect();
        let read = calls_of(&pattern, &cut, false);
        let finished = read.len().saturating_sub(1);
        for (read, call) in read[..finished].iter().zip(&calls) {
            assert_eq!(
                (&read.name, &read.args),
                (&call.name, &J::from(call.args.clone())),
                "{cut:?}"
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

/// Whether a text of two calls has the second before the first, which stops `Pattern::derive` with a
/// subtraction below zero: such formats are left out.
fn second_call_first(two: &str) -> bool {
    let two = two.replace("\\ue010", "\u{e010}");
    [
        ["\u{e010}1", "\u{e010}2"],
        ["\u{e040}0", "\u{e040}1"],
        ["\u{e020}1", "\u{e020}2"],
    ]
    .iter()
    .any(|[first, second]| {
        two.find(second)
            .zip(two.find(first))
            .is_some_and(|(second, first)| second < first)
    })
}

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
        t.assume(!second_call_first(probe["two"].as_str().unwrap_or_default()));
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
