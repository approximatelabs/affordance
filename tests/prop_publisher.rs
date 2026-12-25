//! What holds for every conversation checked against a publisher's template (`publisherCheck`,
//! `crates/vm/src/publisher.rs`), tried on generated ones that grow, fold and change.
use crate::tokenizer;
use affordance::View;
use affordance::emit::{Encoder, RunCache};
use affordance_test_support::tape::{Tape, check};
use serde_json::{Value as J, json};
use std::collections::HashMap;
use std::sync::OnceLock;

/// What a prompt holds beside text: an app's constants, the same values on every render. A part that
/// is a number is one of them, and is answered as that number.
const HELD: [&str; 5] = [
    r#"{"held":"a screen","raw":3}"#,
    r#"{"media":"image","src":"a.png"}"#,
    r#"{"media":"image","src":"a.png","last":true}"#,
    "7",
    "null",
];

const APP: &str = r#"
const shown = x => isFragment(x) ? {token: textContent(x)} : Array.isArray(x) ? x.map(shown) : HELD.includes(x) ? HELD.indexOf(x) : x;
export default function Main({parts, controls, replies, splice}) {
  const said = publisherCheck(parts.map(p => typeof p === "number" ? HELD[p] : p), controls, replies, splice);
  return <span label="said" said={{...said, parts: said.parts?.map(shown) ?? null}}>.</span>;
}"#;

const CONTROLS: [&str; 4] = ["<|user|>", "<|im_end|>", "<think>", "</think>"];
const TEXTS: [&str; 13] = [
    "x",
    "hello",
    " world",
    "\n",
    "é日本",
    "👍🏽",
    "",
    "<|user|>",
    "ab<think>",
    "a",
    "aa",
    "é",
    "0123456789012345678901234567890123456789",
];

/// The app in a program with `"use safe_text"` or without, once more for each case: what a view
/// keeps between renders is then this case's own.
fn view(enc: &Encoder, safe: bool) -> View {
    let name = format!(
        "aff-prop-publisher-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    let pragma = if safe { "\"use safe_text\";\n" } else { "" };
    std::fs::write(&app, format!("{pragma}const HELD = [{}];{APP}", HELD.join(","))).unwrap();
    let view = View::load(&app, "Main", enc).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    view
}

/// What `publisherCheck` answers in a render of its own.
fn answer(view: &View, enc: &Encoder, cache: &mut RunCache, call: &J) -> J {
    let now = "2026-10-23T00:00:00".parse().unwrap();
    let render = view.render(enc, affordance::value::state(call), cache, now).unwrap();
    render.spans[0].meta["said"].clone()
}

/// A piece of a prompt.
#[derive(Clone, Debug, PartialEq)]
enum Unit {
    /// Text; `own`: it is one of the format's own control tokens; `on`: it always stands in one
    /// part with the text before it.
    Text { text: String, own: bool, on: bool },
    /// Something held: a media part, a value.
    Held(J),
}

fn text(text: &str) -> Unit {
    Unit::Text {
        text: text.into(),
        own: false,
        on: false,
    }
}

fn own(text: &str) -> Unit {
    Unit::Text {
        text: text.into(),
        own: true,
        on: false,
    }
}

fn some_text(t: &mut Tape) -> String {
    t.vec_of(3, |t| *t.choose(&TEXTS)).concat()
}

fn some_held(t: &mut Tape) -> Unit {
    Unit::Held(match t.pick(3) {
        0 => json!(t.pick(5)),
        1 => json!({"media": "image", "src": t.choose(&["", "a.png", "b.png"]), "last": t.bool()}),
        _ => json!({"held": some_text(t), "raw": 1 + t.pick(3)}),
    })
}

fn message(t: &mut Tape, units: &mut Vec<Unit>) {
    units.push(own("<|user|>"));
    units.push(text(&some_text(t)));
    if t.one_in(4) {
        units.push(some_held(t));
    }
    units.push(text(&some_text(t)));
}

/// A reply an agent recorded: the prompt it answered, as the check answered for it, and its ids.
struct Said {
    len: J,
    digest: J,
    ids: Vec<u32>,
    odd: usize,
}

impl Said {
    /// As the app passes it. Now and then a reply recorded no prompt, another one, one longer than
    /// this, or holds a token that may not be kept.
    fn json(&self) -> J {
        match self.odd {
            1 => json!({}),
            _ => json!({
                "len": if self.odd == 2 { json!(100_000) } else { self.len.clone() },
                "digest": if self.odd == 3 { json!("another") } else { self.digest.clone() },
                "ids": self.ids,
                "stops": [STOP],
                "refuse": if self.odd == 4 { vec![STOP] } else { vec![] },
            }),
        }
    }
}

/// The id of `<|im_end|>`.
const STOP: u32 = 274;

/// The app's props for these units. The text between held parts is one part or, with `apart`, one
/// for each unit; `listed`: the format says where its control tokens are.
fn call(units: &[Unit], said: &[Said], apart: bool, listed: bool, splice: bool) -> J {
    let (mut parts, mut controls, mut at, mut open): (Vec<J>, _, _, _) = (vec![], vec![], 0, None::<String>);
    for unit in units {
        match unit {
            Unit::Held(held) => {
                parts.extend(open.take().map(J::from));
                at += match held.as_u64() {
                    Some(constant) => {
                        if constant == 0 {
                            3
                        } else {
                            1
                        }
                    }
                    None => held["raw"].as_u64().unwrap_or(1) as usize,
                };
                parts.push(held.clone());
            }
            Unit::Text { text, own, on } => {
                if *own {
                    controls.push(json!([at, text]));
                }
                if apart && !on {
                    parts.extend(open.take().map(J::from));
                }
                at += text.chars().count();
                open.get_or_insert_default().push_str(text);
            }
        }
    }
    parts.extend(open.map(J::from));
    let replies: Vec<J> = said.iter().map(Said::json).collect();
    json!({"parts": parts, "controls": listed.then_some(controls), "replies": replies, "splice": splice})
}

/// A reply's ids, and how the publisher writes it: in one part (as it must be to be kept) or more.
fn reply(t: &mut Tape, enc: &Encoder, units: &mut Vec<Unit>) -> Vec<u32> {
    let (mut ids, first) = (vec![], units.len());
    for _ in 0..t.pick(4) {
        if t.one_in(4) {
            let name = *t.choose(&CONTROLS);
            ids.push(enc.token_id(name).unwrap());
            units.push(own(name));
        } else {
            let said = t.choose(&TEXTS[..6]);
            ids.extend(enc.encode_run(said, false, true));
            units.push(text(said));
        }
    }
    ids.push(STOP);
    units.push(own("<|im_end|>"));
    if !t.one_in(4) {
        for unit in units.iter_mut().skip(first + 1) {
            if let Unit::Text { on, .. } = unit {
                *on = true;
            }
        }
    }
    ids
}

/// One thing in the history changes: it is folded, a text or a held part becomes another, or a
/// control token becomes data of the same text (or the other way).
fn change(t: &mut Tape, units: &mut Vec<Unit>) {
    if t.one_in(8) {
        units.drain(..t.pick(units.len()));
    }
    if t.one_in(8) {
        let at = t.pick(units.len());
        units[at] = text(&some_text(t));
    }
    if t.one_in(8) {
        let at = t.pick(units.len());
        if let Unit::Text { text, own, .. } = &mut units[at] {
            *own = !*own && CONTROLS.contains(&text.as_str());
        }
    }
    if t.one_in(8) {
        let at = t.pick(units.len());
        if matches!(units[at], Unit::Held(_)) {
            units[at] = some_held(t);
        }
    }
}

/// The test tokenizer, and one more of its kind whose added tokens overlap: `aa` is one, and `é` is
/// one and the token of the byte E9 too.
fn encoders() -> &'static [Encoder; 2] {
    static ENCODERS: OnceLock<[Encoder; 2]> = OnceLock::new();
    ENCODERS.get_or_init(|| {
        let mut file: J = serde_json::from_slice(&std::fs::read(tokenizer::path()).unwrap()).unwrap();
        let byte = file["model"]["vocab"]["é"].clone();
        let added = file["added_tokens"].as_array_mut().unwrap();
        for (id, content) in [(byte, "é".to_string()), (json!(275), "aa".into())] {
            let mut token = added[0].clone();
            (token["id"], token["content"]) = (id, content.into());
            added.push(token);
        }
        let path = std::env::temp_dir().join(format!("aff-prop-publisher-{}.json", std::process::id()));
        std::fs::write(&path, file.to_string()).unwrap();
        let overlapping = Encoder::from_file(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        [tokenizer::encoder(), overlapping]
    })
}

/// Conversations that grow, fold and change: `each` is given each prompt to check, its units, and
/// what a check that starts anew answers.
fn conversation(t: &mut Tape, enc: &Encoder, plain: &View, safe: bool, mut each: impl FnMut(&J, &[Unit], &J)) {
    let check_anew = |call: &J| answer(plain, enc, &mut RunCache::new(false), call);
    let listed = safe || t.bool();
    let (mut units, mut said) = (vec![], Vec::<Said>::new());
    message(t, &mut units);
    let mut apart = t.bool();
    // Something held at the end changes with every prompt, as an app's screen does.
    let screen = t.one_in(3);
    for _ in 0..1 + t.pick(7) {
        apart ^= t.one_in(6);
        change(t, &mut units);
        if t.one_in(12) && !said.is_empty() {
            said.remove(0);
        }
        if screen {
            units.push(some_held(t));
        }
        let asked = call(&units, &said, apart, listed, t.bool());
        each(&asked, &units, &check_anew(&asked));
        // The model answers; the next prompt has its reply as it was, or in other words, and more.
        if screen && !t.one_in(4) {
            units.pop();
        }
        let prompt = check_anew(&call(&units, &[], false, listed, false));
        let odd = if t.one_in(5) { 1 + t.pick(4) } else { 0 };
        let before = units.len();
        let ids = reply(t, enc, &mut units);
        said.push(Said {
            len: prompt["len"].clone(),
            digest: prompt["digest"].clone(),
            ids,
            odd,
        });
        if t.one_in(8) {
            units[before] = text(&some_text(t));
        }
        if !t.one_in(10) {
            message(t, &mut units);
        }
    }
}

fn parts(asked: &J) -> &[J] {
    asked["parts"].as_array().unwrap()
}

/// The checks of an agent's renders keep what they walked over and decoded; what they answer is
/// what a check that starts anew answers, whatever became of the history in between.
#[test]
fn a_check_that_goes_on_from_the_last_one_answers_what_it_would_from_the_start() {
    let encoders = encoders();
    let plain = encoders.each_ref().map(|enc| [view(enc, false), view(enc, true)]);
    check(|t| {
        let (which, safe) = (t.pick(2), t.bool());
        let enc = &encoders[which];
        let (agents, mut kept) = (view(enc, safe), RunCache::new(true));
        conversation(t, enc, &plain[which][usize::from(safe)], safe, |asked, _, want| {
            let said = answer(&agents, enc, &mut kept, asked);
            assert_eq!(said, *want, "{asked}");
        });
    });
}

/// One text that nothing lists the control tokens of is scanned on from the last prompt's. Its
/// tokens are those a scan from its start finds, wherever each prompt ended: inside a token, before
/// what makes one longer, or beside the character that decides whether one is a word of its own.
#[test]
fn a_text_that_grows_has_the_control_tokens_a_scan_from_its_start_finds() {
    let long = format!("<|{}|>", "long".repeat(60));
    // Text, whether it is special, a word of its own, and read after normalizing.
    let tokens = [
        ("aa", true, false, false),
        ("aaaaa", true, false, false),
        ("<|end|>", true, false, false),
        (".<", false, false, false),
        ("|>\n\n", false, false, false),
        ("word", true, true, false),
        ("d<x>", true, false, true),
        ("<x>é", true, false, true),
        (&long, true, false, false),
        ("|>a", true, false, true),
    ];
    let mut file: J = serde_json::from_slice(&std::fs::read(tokenizer::path()).unwrap()).unwrap();
    let added = file["added_tokens"].as_array_mut().unwrap();
    for (id, (content, special, single_word, normalized)) in (275..).zip(tokens) {
        added.push(
            json!({"id": id, "content": content, "special": special, "single_word": single_word,
            "normalized": normalized, "lstrip": false, "rstrip": false}),
        );
    }
    let path = std::env::temp_dir().join(format!("aff-prop-publisher-grows-{}.json", std::process::id()));
    std::fs::write(&path, file.to_string()).unwrap();
    let enc = Encoder::from_file(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    let plain = view(&enc, false);
    check(|t| {
        let (agent, mut kept) = (view(&enc, false), RunCache::new(true));
        let mut text = String::new();
        for _ in 0..1 + t.pick(8) {
            for _ in 0..t.pick(5) {
                // A token, or some of one.
                let from = *t.choose(&[
                    "a", "x ", "é", "word", "<|end|>", ".<", "|>\n\n", "d<x>", "<x>é", "|>a", &long,
                ]);
                let chars: Vec<char> = from.chars().collect();
                let whole = t.bool();
                let start = if whole { 0 } else { t.pick(chars.len()) };
                let end = if whole {
                    chars.len()
                } else {
                    t.usize_range(start, chars.len())
                };
                text.extend(&chars[start..end]);
            }
            let asked = json!({"parts": [text], "controls": null, "replies": [], "splice": false});
            let want = answer(&plain, &enc, &mut RunCache::new(false), &asked);
            assert_eq!(answer(&agent, &enc, &mut kept, &asked), want, "{text:?}");
        }
    });
}

/// A held part may be written to after a check: the next check reads it as it is then.
#[test]
fn a_held_part_that_changes_between_two_checks_is_read_again() {
    let enc = tokenizer::encoder();
    let dir = std::env::temp_dir().join(format!("aff-prop-publisher-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let said = |name: &str, body: &str, cache: &mut RunCache| {
        let app = dir.join(name);
        let source = format!(
            "export default function Main() {{ const said = []; const check = part => said.push(publisherCheck(['x', part, 'y'], [], [], false).digest); {body} return <span label=\"said\" said={{said}}>.</span>; }}"
        );
        std::fs::write(&app, source).unwrap();
        let view = View::load(&app, "Main", &enc).unwrap();
        answer(&view, &enc, cache, &json!({}))
    };
    for (n, (part, change)) in [
        ("{media: 'image', src: 'a.png'}", "held.src = 'b.png'"),
        ("{held: 'a screen', raw: 1}", "held.held = 'another'"),
        ("{held: {text: 'a screen'}}", "held.held.text = 'another'"),
        ("[{type: 'text', text: 'a'}]", "held[0].text = 'b'"),
        ("[{type: 'text', text: 'a'}]", "held.push({type: 'text', text: 'b'})"),
        ("[{type: 'text', text: 'a'}]", "held[0].text = 'b'; Object.freeze(held)"),
    ]
    .into_iter()
    .enumerate()
    {
        // The part itself, a copy that read as it did and one that reads as it does now.
        let body = format!(
            "const held = {part}, was = {part}; check(held); {change}; check(held); check(was); check(held); check(structuredClone(held));"
        );
        let anew = said(&format!("anew-{n}.tsx"), &body, &mut RunCache::new(false));
        let kept = said(&format!("kept-{n}.tsx"), &body, &mut RunCache::new(true));
        assert_eq!(kept, anew, "{part}: {change}");
        assert!(
            anew[0] != anew[1] && anew[2] == anew[0] && anew[4] == anew[1],
            "{part}: {anew}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What an answer says of the prompt it is given: its length, a digest no other prompt has, the
/// last replies in a row, and parts that are the prompt's with those replies cut out of them.
#[test]
fn an_answer_has_the_prompts_length_its_own_digest_and_the_prompts_parts() {
    let encoders = encoders();
    let plain = encoders.each_ref().map(|enc| [view(enc, false), view(enc, true)]);
    check(|t| {
        let (which, safe) = (t.pick(2), t.bool());
        let enc = &encoders[which];
        let (mut digests, mut prompts) = (HashMap::new(), HashMap::new());
        conversation(t, enc, &plain[which][usize::from(safe)], safe, |asked, units, said| {
            let length: usize = units
                .iter()
                .map(|u| match u {
                    Unit::Text { text, .. } => text.chars().count(),
                    Unit::Held(_) => 1,
                })
                .sum();
            assert_eq!(said["len"], length, "{asked}");
            // The prompt, however its text was cut into parts, and its control tokens.
            let mut prompt = joined(parts(asked), &[]);
            prompt.iter_mut().for_each(held);
            let whole = json!([prompt, asked["controls"]]).to_string();
            let digest = said["digest"].to_string();
            assert_eq!(
                *digests.entry(whole.clone()).or_insert(digest.clone()),
                digest,
                "{whole}"
            );
            assert_eq!(*prompts.entry(digest).or_insert(whole.clone()), whole);
            // The replies kept are the last ones in a row, each after the one before it.
            let replies = asked["replies"].as_array().unwrap();
            let kept: Vec<usize> = said["kept"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i.as_u64().unwrap() as usize)
                .collect();
            assert!(
                kept.iter().rev().zip((0..replies.len()).rev()).all(|(a, b)| *a == b),
                "{kept:?}"
            );
            // Each reply written as it was generated is the text of its ids.
            let texts: Vec<String> = replies
                .iter()
                .map(|r| serde_json::from_value(r["ids"].clone()).unwrap_or_default())
                .map(|ids: Vec<u32>| enc.tok.decode(&ids, false).unwrap())
                .collect();
            if let Some(spliced) = said["parts"].as_array() {
                assert_eq!(joined(spliced, &texts), joined(parts(asked), &[]), "{asked}");
                let cut: Vec<usize> = spliced
                    .iter()
                    .filter_map(|p| Some(p["reply"].as_u64()? as usize))
                    .collect();
                assert_eq!(cut, kept, "{asked}");
            }
        });
    });
}

/// A held part as a digest has it: without what only its layout reads (`last` chooses among a view's
/// rules for pictures, and this one has none) or its place in the text (`raw`).
fn held(part: &mut J) {
    if let Some(constant) = part.as_u64() {
        *part = serde_json::from_str(HELD[constant as usize]).unwrap();
    }
    if let Some(fields) = part.as_object_mut() {
        fields.retain(|key, _| key != "last" && key != "raw");
    }
}

/// Parts with the text between held ones joined: a token's text, and that of a reply cut out.
fn joined(parts: &[J], replies: &[String]) -> Vec<J> {
    let mut out: Vec<J> = vec![];
    for piece in parts
        .iter()
        .flat_map(|part| part.as_array().map_or(std::slice::from_ref(part), Vec::as_slice))
    {
        let text = match piece["reply"].as_u64() {
            Some(reply) => Some(replies[reply as usize].as_str()),
            None => piece.as_str().or(piece["token"].as_str()),
        };
        match (text, out.last_mut()) {
            (Some(text), Some(J::String(last))) => last.push_str(text),
            (Some(text), _) => out.push(text.into()),
            (None, _) => out.push(piece.clone()),
        }
    }
    out.retain(|part| part != "");
    out
}
