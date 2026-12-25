//! Random documents for tests: conversations of nested spans and boxes that change as an agent's
//! do, mostly at their end.

use super::{Clip, Drop, Encoder, Graded, Item, Scroll, Size, Span, SpanKind, SpanSpec, Step};
use serde_json::json;
use std::rc::Rc;

/// The tokenizer that a `tokenizer.json` with this content is.
pub(crate) fn encoder_of(file: &serde_json::Value) -> Encoder {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("aff-test-tokenizer-{}-{n}.json", std::process::id()));
    std::fs::write(&path, file.to_string()).unwrap();
    let encoder = Encoder::from_file(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    encoder
}

/// The test tokenizer with merges, so that text encoded in two pieces is not the ids of the whole,
/// and control tokens that take the spaces beside them.
pub(crate) fn merging_encoder() -> Encoder {
    let base = std::fs::read_to_string(affordance_test_support::tokenizer()).unwrap();
    let mut tokenizer: serde_json::Value = serde_json::from_str(&base).unwrap();
    let merges = [
        "a a", "aa a", "Ċ Ċ", "Ġ w", "o r", "or d", "Ġw ord", "l i", "n e", "li ne", "a Ġw", "e x",
    ];
    let vocab = tokenizer["model"]["vocab"].as_object_mut().unwrap();
    for (i, merge) in merges.iter().enumerate() {
        vocab.insert(merge.replace(' ', ""), json!(300 + i));
    }
    tokenizer["model"]["merges"] = json!(merges);
    for token in tokenizer["added_tokens"].as_array_mut().unwrap() {
        match token["id"].as_u64() {
            Some(273) => token["rstrip"] = json!(true),
            Some(274) => token["lstrip"] = json!(true),
            _ => {}
        }
    }
    encoder_of(&tokenizer)
}

/// A deterministic generator (xorshift), so a failure names its seed.
pub(crate) struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn of<T: Clone>(&mut self, options: &[T]) -> T {
        options[self.next(options.len())].clone()
    }
}

/// Text that a tokenizer reads in several ways: control tokens' text, characters of several
/// bytes, spaces at either end.
pub(crate) fn text(r: &mut Rng) -> Rc<str> {
    let mut out = String::new();
    for _ in 0..r.next(6) {
        out.push_str(r.of(&[
            "a",
            "aa",
            "ord",
            " word",
            "line\n",
            "\n",
            "é",
            "日本語",
            " ",
            "<|im_end|>",
            "<think>",
            "<|im_",
            "end|>",
            "some text ",
        ]));
    }
    out.into()
}

fn spec(label: &str, kind: SpanKind, meta: serde_json::Value) -> Rc<SpanSpec> {
    Rc::new(SpanSpec {
        label: label.into(),
        kind,
        meta,
    })
}

fn box_kind(r: &mut Rng, plain: bool) -> SpanKind {
    let action = spec("scroll", SpanKind::Affordance, json!({"handler": 3}));
    let offset = r.next(30);
    SpanKind::Box {
        max_tokens: match r.next(4) {
            0 => None,
            1 => Some(Size::Window(r.next(10_000) as u32)),
            _ => Some(Size::Tokens(r.next(200))),
        },
        tok_size: (r.next(6) == 0).then(|| r.next(80)),
        clip: r.of(&[Clip::Start, Clip::End, Clip::Middle, Clip::Elide]),
        pad: (r.next(3) == 0).then_some(65),
        more: (r.next(3) == 0).then(|| Rc::from("[{hidden} more of {id}]")),
        drop: r.of(&[Drop::None, Drop::Start, Drop::Start, Drop::End, Drop::Children]),
        drop_step: match r.next(3) {
            0 => None,
            1 => Some(Step::Tokens(r.next(30))),
            _ => Some(Step::Percent(r.next(5_000) as u32)),
        },
        scroll: (r.next(8) == 0).then_some(Scroll { offset, action }),
        graded: (!plain && r.next(5) == 0).then(|| {
            Rc::new(Graded {
                k: 1 + r.next(4),
                s: 1 + r.next(3),
                kind: box_kind(r, true),
            })
        }),
    }
}

/// A piece of a document, spans and boxes nested `depth` deep at most.
fn piece(r: &mut Rng, depth: usize, out: &mut Vec<Item>) {
    let inside = |r: &mut Rng, segments: bool, out: &mut Vec<Item>| {
        for _ in 0..r.next(4) {
            piece(r, depth - 1, out);
            if segments {
                out.push(Item::Segment);
            }
        }
        out.push(Item::Close);
    };
    match r.next(if depth > 0 { 9 } else { 5 }) {
        0..=2 => out.push(Item::Text(text(r))),
        3 => out.push(Item::Tok(256 + r.next(19) as u32)),
        4 => {
            let ids: Vec<u32> = (0..r.next(20)).map(|_| r.next(275) as u32).collect();
            let spans: Vec<Span> = (0..r.next(3))
                .map(|i| {
                    let start = r.next(ids.len() + 1);
                    Span {
                        label: format!("laid{i}"),
                        kind: r.of(&["label", "affordance"]).into(),
                        start,
                        end: start + r.next(ids.len() + 1 - start),
                        straddle: false,
                        meta: json!({"i": i}),
                    }
                })
                .collect();
            out.push(Item::Tokens(ids.into(), spans.into()));
        }
        5 => {
            out.push(Item::Open(spec("label", SpanKind::Label, json!({"n": r.next(3)}))));
            inside(r, false, out);
        }
        6 => {
            let meta = json!({"handler": r.next(3)});
            out.push(Item::Open(spec("action", SpanKind::Affordance, meta)));
            inside(r, false, out);
        }
        7 if r.next(3) == 0 => {
            out.push(Item::Open(spec("hidden", SpanKind::Hidden, json!({}))));
            inside(r, false, out);
        }
        _ => {
            out.push(Item::Open(spec(
                r.of(&["box", "result"]),
                box_kind(r, false),
                json!({}),
            )));
            inside(r, true, out);
        }
    }
}

fn pieces(r: &mut Rng, n: usize) -> Vec<Item> {
    let mut out = vec![];
    for _ in 0..n {
        piece(r, 2, &mut out);
    }
    out
}

/// What follows a history: at times a generation prompt, marked as one.
fn after(r: &mut Rng) -> Vec<Item> {
    let mut out = pieces(r, 1);
    if r.next(2) == 0 {
        let meta = json!({"think": r.next(2) == 0});
        out.push(Item::Open(spec("generation", SpanKind::Label, meta)));
        out.extend([Item::Tok(273), Item::Text(text(r)), Item::Close]);
    }
    out
}

/// A conversation: what comes before its history, the history's turns and the spans around them,
/// and what follows.
pub(crate) struct Document {
    head: Vec<Item>,
    around: Vec<Rc<SpanSpec>>,
    turns: Vec<Vec<Item>>,
    after: Vec<Item>,
}

impl Document {
    pub fn new(r: &mut Rng) -> Self {
        let n = 1 + r.next(6);
        Document {
            head: pieces(r, 2),
            around: (0..r.next(3))
                .map(|_| match r.next(5) {
                    0 => spec("history", SpanKind::Label, json!({"graded": true})),
                    1 => spec("history", SpanKind::Label, json!({})),
                    _ => spec("history", box_kind(r, true), json!({})),
                })
                .collect(),
            turns: (0..n).map(|_| pieces(r, 2)).collect(),
            after: after(r),
        }
    }

    /// What an agent's next prompt changes: a turn more, mostly; else something before the end.
    pub fn change(&mut self, r: &mut Rng) {
        match r.next(12) {
            0 => self.head = pieces(r, 2),
            1 => {
                let at = r.next(self.turns.len());
                self.turns[at] = pieces(r, 2);
            }
            2 => {
                self.turns.remove(0);
            }
            3 => {
                self.turns.pop();
            }
            4 => {}
            5 | 6 => {
                // Something deep inside a turn.
                let at = r.next(self.turns.len());
                let turn = &mut self.turns[at];
                let texts: Vec<usize> = (0..turn.len())
                    .filter(|i| matches!(turn[*i], Item::Text(_) | Item::Tok(_)))
                    .collect();
                if !texts.is_empty() {
                    turn[r.of(&texts)] = Item::Text(text(r));
                }
            }
            _ => {
                for _ in 0..1 + r.next(3) {
                    self.turns.push(pieces(r, 2));
                }
            }
        }
        if self.turns.is_empty() {
            self.turns.push(pieces(r, 1));
        }
        self.after = after(r);
    }

    pub fn items(&self) -> Rc<Vec<Item>> {
        let mut out = self.head.clone();
        out.extend(self.around.iter().cloned().map(Item::Open));
        for turn in &self.turns {
            out.extend_from_slice(turn);
            out.push(Item::Segment);
        }
        out.extend(self.around.iter().map(|_| Item::Close));
        out.extend_from_slice(&self.after);
        Rc::new(out)
    }

    /// Empty spans after the items, as listeners are.
    pub fn tail(r: &mut Rng) -> Vec<Rc<SpanSpec>> {
        (0..r.next(3))
            .map(|i| spec("callback", SpanKind::Affordance, json!({"handler": i})))
            .collect()
    }
}
