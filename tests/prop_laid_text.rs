//! What holds for all content read as text (`laidText`, `textContent`: `crates/vm/src/turns.rs`),
//! tried on generated trees of text, token ids, spans, boxes and pictures that change from one
//! render to the next.
use crate::tokenizer;
use affordance::emit::{Encoder, RunCache};
use affordance::{Rendered, View};
use affordance_test_support::tape::{Tape, check};
use serde_json::{Value as J, json};

/// Content from its description, read as `read` says: `laid`, `text`, or `out` for laid out.
const APP: &str = r#"
const put = n => {
  if (typeof n === "string") return n;
  if (n.ids) return tokens(n.ids);
  if (n.img) return <img t="[gMASK]" src={n.img} style={{"tok-size": n.size}}/>;
  const kids = n.kids.map(put);
  if (n.tool) return asChatTools(<span label="look" onPress={() => 0}>{kids}</span>).tree;
  if (n.action) return <aff label={n.label}>{kids}</aff>;
  if (n.box) return <box style={n.box}>{kids}</box>;
  return <span label={n.label} think={n.think}>{kids}</span>;
};
export default function Main({nodes, read}) {
  const content = <>{nodes.map(put)}</>;
  if (read === "out") return content;
  const said = read === "laid" ? laidText(content) : {text: textContent(content)};
  return <span label="said" said={said}>.</span>;
}"#;

const WORDS: [&str; 16] = [
    "one",
    " two ",
    "\n",
    "é",
    "日本",
    "👍🏽",
    "a\u{301}",
    "",
    "<|user|>",
    "x<think>y",
    "a",
    "b",
    "ab",
    "][",
    "\u{fffc}",
    "<|us",
];
/// The first id of an added token; those under it are bytes.
const ADDED: usize = 256;

/// The app in a program with `"use safe_text"` or without. A view keeps text between its renders:
/// a case has one of its own.
fn view(enc: &Encoder, safe: bool) -> View {
    let name = format!("aff-prop-laid-{}-{:?}", std::process::id(), std::thread::current().id());
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    let pragma = if safe { "\"use safe_text\";\n" } else { "" };
    std::fs::write(&app, format!("{pragma}{APP}")).unwrap();
    let view = View::load(&app, "Main", enc).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    view
}

fn render(view: &View, enc: &Encoder, cache: &mut RunCache, nodes: &[J], read: &str) -> Result<Rendered, String> {
    let state = affordance::value::state(&json!({"nodes": nodes, "read": read}));
    view.render(enc, state, cache, "2026-10-23T00:00:00".parse().unwrap())
}

/// What the content reads as, or why it does not.
fn read(view: &View, enc: &Encoder, cache: &mut RunCache, nodes: &[J], read: &str) -> Result<J, String> {
    Ok(render(view, enc, cache, nodes, read)?.spans[0].meta["said"].clone())
}

/// Ids of a few tokens: some whole characters, some a part of one, some added tokens.
fn ids(t: &mut Tape, enc: &Encoder) -> Vec<u32> {
    t.vec_of(4, |t| match t.pick(4) {
        0 => vec![(ADDED + t.pick(19)) as u32],
        1 => vec![t.pick(ADDED) as u32],
        _ => enc.encode_run(WORDS[t.pick(WORDS.len())], false, true),
    })
    .concat()
}

fn node(t: &mut Tape, enc: &Encoder, depth: usize) -> J {
    let text = |t: &mut Tape| json!(t.vec_of(3, |t| *t.choose(&WORDS)).concat());
    let kind = t.pick(if depth == 0 { 8 } else { 24 });
    if kind < 6 {
        return text(t);
    }
    if kind < 9 {
        return json!({"ids": ids(t, enc)});
    }
    if kind == 23 {
        return json!({"img": t.choose(&["a.png", "b.png"]), "size": t.pick(4)});
    }
    let kids = t.vec_of(4, |t| node(t, enc, depth - 1));
    let label = t.choose(&["a", "b"]);
    match kind {
        9..=13 => json!({"label": label, "kids": kids}),
        14..=15 => json!({"action": true, "label": label, "kids": kids}),
        16..=20 => json!({"box": style(t), "kids": kids}),
        21 => json!({"tool": true, "kids": kids}),
        _ => json!({"label": "generation", "think": t.bool(), "kids": kids}),
    }
}

fn style(t: &mut Tape) -> J {
    let overflow = [
        "clip-end",
        "clip-start",
        "clip-middle",
        "elide",
        "drop-start",
        "drop-end",
    ];
    let mut style = json!({"max-tokens": t.pick(12), "overflow": t.choose(&overflow)});
    if t.one_in(3) {
        style["more"] = json!(t.choose(&["…", "[{hidden} hidden]", ""]));
    }
    if t.one_in(8) {
        style = json!({"display": "none"});
    }
    style
}

/// The next render's content: a little more of the same, or one thing in it changed.
fn change(t: &mut Tape, enc: &Encoder, nodes: &mut Vec<J>) {
    match t.pick(10) {
        5.. if !nodes.is_empty() => {
            let at = t.pick(nodes.len());
            match t.pick(5) {
                0 => nodes[at] = node(t, enc, 2),
                1 => nodes.truncate(at),
                _ => tweak(t, enc, &mut nodes[at]),
            }
        }
        _ => {
            if t.bool() {
                nodes.pop();
            }
            nodes.extend(t.vec_of(3, |t| node(t, enc, 2)));
        }
    }
}

/// Changes one thing about a node, or about one inside it.
fn tweak(t: &mut Tape, enc: &Encoder, node: &mut J) {
    let word = *t.choose(&WORDS);
    if let J::String(text) = node {
        return text.push_str(word);
    }
    if node["ids"].is_array() {
        return node["ids"] = json!(ids(t, enc));
    }
    if node["img"].is_string() {
        return node["size"] = json!(t.pick(4));
    }
    let kids = node["kids"].as_array_mut().unwrap();
    if !kids.is_empty() && !t.one_in(3) {
        let at = t.pick(kids.len());
        return tweak(t, enc, &mut kids[at]);
    }
    if node["box"].is_object() {
        node["box"] = style(t);
    } else if t.bool() {
        node["label"] = json!(t.choose(&["a", "b", "generation"]));
    } else {
        // A label becomes an action, encoded on its own; an action, a label.
        node["action"] = json!(node["action"] != true);
    }
}

/// An agent's renders keep the text they read and go on from what did not change.
#[test]
fn content_read_on_from_the_last_render_is_what_it_reads_as_from_its_start() {
    let enc = tokenizer::encoder();
    let plain = [view(&enc, false), view(&enc, true)];
    check(|t| {
        let safe = usize::from(t.bool());
        let (agents, mut kept) = (view(&enc, safe == 1), RunCache::new(true));
        let mut nodes = t.vec_of(6, |t| node(t, &enc, 2));
        for _ in 0..1 + t.pick(8) {
            // Now and then the same content is read the other way, in between.
            let how = if t.one_in(6) { "text" } else { "laid" };
            let want = read(&plain[safe], &enc, &mut RunCache::new(false), &nodes, how);
            assert_eq!(read(&agents, &enc, &mut kept, &nodes, how), want, "{nodes:?}");
            change(t, &enc, &mut nodes);
        }
    });
}

/// The text of a read with a picture as one place, `\u{fffc}`.
fn whole(text: &J) -> String {
    match text {
        J::Array(parts) => parts.iter().map(|p| p["text"].as_str().unwrap_or("\u{fffc}")).collect(),
        text => text.as_str().unwrap().to_string(),
    }
}

/// `laidText` reads content as `textContent` does, and says where the control tokens are in it:
/// in order, apart, each where the text has it.
#[test]
fn each_control_token_is_where_the_text_has_it() {
    let enc = tokenizer::encoder();
    let plain = [view(&enc, false), view(&enc, true)];
    check(|t| {
        let safe = t.bool();
        let nodes = t.vec_of(6, |t| node(t, &enc, 2));
        let read = |how| read(&plain[usize::from(safe)], &enc, &mut RunCache::new(false), &nodes, how);
        let (laid, text) = match (read("laid"), read("text")) {
            (Ok(laid), Ok(text)) => (laid, text),
            (laid, text) => return assert_eq!(laid, text, "{nodes:?}"),
        };
        let chars: Vec<char> = whole(&laid["text"]).chars().collect();
        assert_eq!(whole(&laid["text"]), whole(&text["text"]), "{nodes:?}");
        let mut end = 0;
        for control in laid["controls"].as_array().unwrap() {
            let (at, name) = (control[0].as_u64().unwrap() as usize, control[1].as_str().unwrap());
            assert!(at >= end, "{control} starts before {end}: {nodes:?}");
            end = at + name.chars().count();
            let there: Option<String> = chars.get(at..end).map(|c| c.iter().collect());
            assert_eq!(there.as_deref(), Some(name), "at {at} of {laid}: {nodes:?}");
        }
    });
}

/// The text content reads as is the text of the tokens it is laid out as, cut boxes and all.
#[test]
fn content_reads_as_the_text_of_the_tokens_it_is_laid_out_as() {
    let enc = tokenizer::encoder();
    let plain = [view(&enc, false), view(&enc, true)];
    check(|t| {
        let view = &plain[usize::from(t.bool())];
        let nodes = t.vec_of(6, |t| node(t, &enc, 2));
        let laid = render(view, &enc, &mut RunCache::new(false), &nodes, "out");
        let text = read(view, &enc, &mut RunCache::new(false), &nodes, "text");
        let (laid, text) = match (laid, text) {
            (Ok(laid), Ok(text)) => (laid, text),
            // (One error is raised in a call of the app's, which it names; the other, as its result is laid out.)
            (laid, text) => {
                let message = |e: String| affordance::error_message(&e).to_string();
                let (laid, text) = (
                    laid.map(|r| r.ids).map_err(message),
                    text.map(|_| vec![]).map_err(message),
                );
                return assert_eq!(laid, text, "{nodes:?}");
            }
        };
        if text["text"].is_string() {
            let decoded = enc.tok.decode(&laid.ids, false).unwrap();
            assert_eq!(text["text"], decoded, "{nodes:?}");
        }
    });
}
