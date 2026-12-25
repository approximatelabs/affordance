//! A text has the ids and the added tokens that its tokenizer reads in it, whichever part of the engine reads
//! it: the tokenizer (`crates/tok`), a layout at the start of a prompt and after it (`emit::Live`), a layout of a
//! text whose tokens were counted before (`countTokens`), and the publisher check (`publisherCheck`,
//! `pieceControls` and `laidText`), however often its text grows. Tried on generated tokenizers whose added tokens
//! overlap, are part of words, take the white space beside them and are looked for in normalized text.
use affordance::View;
use affordance::emit::{Encoder, RunCache};
use affordance_test_support::tape::{Tape, check};
use affordance_tok::{Added, Tokenizer};
use serde_json::{Value as J, json};

/// `Read` lays texts out: with `after` after the start of a prompt, once the tokens of `counted` were counted. In
/// `texts` a list of one text is the added token with that text. `Marks` says which control tokens are in them, and
/// `Tokens` writes those as tokens. `Again` writes a layout that was read as text and control tokens.
const APP: &str = r#"
const written = texts => <>{texts.map(x => Array.isArray(x) ? textOrToken(x[0]) : x)}</>;
export function Read({texts, counted, after}) {
  const counts = counted.map(text => countTokens(text));
  const body = <span label="counts" counts={counts}>{written(texts)}</span>;
  return after ? <>{asChatTools(body).tree}</> : body;
}
export function Marks({texts}) {
  const text = texts.join("");
  const {text: laid, controls} = laidText(written(texts));
  return <span label="marks" pieces={pieceControls(texts.map(text => [text, false]))} laid={laid} controls={controls}>.</span>;
}
export function Check({text, controls}) {
  return <span label="check" said={publisherCheck([text], controls, [], false)}>.</span>;
}
export function Tokens({texts}) {
  const controls = pieceControls(texts.map(text => [text, false]));
  return <>{publisherCheck([texts.join("")], controls, [], true).parts}</>;
}
export function Again({texts}) {
  const {text, controls} = laidText(written(texts));
  return <>{publisherCheck([text], controls, [], true).parts}</>;
}"#;

/// The texts that added tokens are drawn from. They overlap: one is inside another, or goes on where another
/// ends. Some are found only in normalized text, and one is white space.
const ADDED: [&str; 17] = [
    "<a>", "abc", "bc", "<a>b", "ab", "c<", "<A>", "\n", "\n\n", "é", "<", ">x", "cab", "x ", "a b", "[ab]", "<a▁b>",
];
/// What texts are made of: the same, and what changes how they are read.
const TEXTS: [&str; 18] = [
    "a",
    "b",
    "c",
    "x",
    " ",
    "\n",
    "<",
    ">",
    "A",
    "B",
    ".",
    "  ",
    "\u{301}",
    "e",
    "\u{ff1c}a>",
    "\u{ff41}",
    "é",
    "[",
];

/// A tokenizer, with what it is made of for the message of a failure.
struct Case {
    file: J,
    enc: Encoder,
    tok: Tokenizer,
}

/// `marks`: normalized text has a mark for each space.
fn added(t: &mut Tape, marks: bool) -> Vec<J> {
    let mut texts: Vec<&str> = vec![];
    let contents = t.vec_of(7, |t| *t.choose(&ADDED));
    for content in contents {
        if !texts.contains(&content) {
            texts.push(content);
        }
    }
    let tokens = texts.iter().map(|content| {
        let blank = content.trim().is_empty();
        let normalized = t.one_in(3);
        // (Such a token takes no space beside it, since there is a mark in its place.)
        let strips = !(normalized && marks);
        let [lstrip, rstrip] = [strips && t.one_in(4), strips && t.one_in(4)];
        json!({"id": 0, "content": content, "special": t.bool(), "single_word": t.one_in(3),
            // (Of a token that is white space and takes more on both sides, no range says which part is its own.)
            "lstrip": lstrip && !blank, "rstrip": rstrip, "normalized": normalized})
    });
    tokens.collect()
}

/// A small tokenizer: single characters, some merges, and added tokens. `apart`: the model has none of the added
/// tokens' texts, so an id says whether a text was read as one.
fn case(t: &mut Tape, apart: bool) -> Case {
    let normalizer = match t.pick(8) {
        0..=2 => J::Null,
        3 => json!({"type": "Lowercase"}),
        4 => json!({"type": "NFKC"}),
        5 => json!({"type": "Sequence", "normalizers": [{"type": "NFKC"}, {"type": "Lowercase"}]}),
        6 => json!({"type": "NFC"}),
        _ => json!({"type": "Sequence", "normalizers": [{"type": "Prepend", "prepend": "▁"},
            {"type": "Replace", "pattern": {"String": " "}, "content": "▁"}]}),
    };
    let added = added(t, normalizer["normalizers"][0]["type"] == "Prepend");
    let metaspace = |scheme: &str, split| json!({"type": "Metaspace", "replacement": "▁", "prepend_scheme": scheme, "split": split});
    let pre_tokenizer = match t.pick(6) {
        0 => J::Null,
        1 => json!({"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": true, "use_regex": t.bool()}),
        2 | 3 => metaspace("first", t.bool()),
        4 => metaspace("always", t.bool()),
        _ => metaspace("never", t.bool()),
    };
    let byte_level = pre_tokenizer["type"] == "ByteLevel";
    let mut vocab = serde_json::Map::new();
    let add = |vocab: &mut serde_json::Map<String, J>, piece: String| {
        let id = vocab.len();
        if !apart || added.iter().all(|token| token["content"] != piece) {
            vocab.entry(piece).or_insert(json!(id));
        }
        vocab.len() > id
    };
    add(&mut vocab, "<unk>".into());
    if byte_level {
        for b in 0..=255 {
            add(&mut vocab, affordance_tok::byte_char(b).to_string());
        }
    } else {
        // (With no `▁` the vocabulary says nothing of where a mark was put.)
        let marks = if t.one_in(4) { "" } else { "▁" };
        for c in " abcxe\n<>.é[]AB".chars().chain(marks.chars()) {
            add(&mut vocab, c.to_string());
        }
    }
    let space = if byte_level { "Ġ" } else { "▁" };
    let mut merges = vec![];
    for (a, b) in [
        ("a", "b"),
        ("ab", "c"),
        ("<", "a"),
        (space, "a"),
        ("b", "c"),
        (space, space),
    ] {
        if t.bool() && vocab.contains_key(a) && vocab.contains_key(b) && add(&mut vocab, format!("{a}{b}")) {
            merges.push(format!("{a} {b}"));
        }
    }
    let decoder = match byte_level {
        true => json!({"type": "ByteLevel"}),
        // (One that writes a mark as a space gives a token whose name has a mark another text than its name.)
        false if pre_tokenizer["type"] == "Metaspace" && t.bool() => pre_tokenizer.clone(),
        false => json!({"type": "Fuse"}),
    };
    let file = json!({
        "added_tokens": added,
        "normalizer": normalizer,
        "pre_tokenizer": pre_tokenizer,
        "decoder": decoder,
        "model": {"type": "BPE", "unk_token": "<unk>", "vocab": vocab, "merges": merges},
    });
    let name = format!(
        "aff-seams-{}-{:?}.json",
        std::process::id(),
        std::thread::current().id()
    );
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, file.to_string()).unwrap();
    let enc = Encoder::from_file(path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    Case {
        enc: enc.unwrap(),
        tok: Tokenizer::from_json(&file.to_string()).unwrap(),
        file,
    }
}

impl Case {
    fn describe(&self) -> String {
        let part = |name: &str| format!("{name}: {}", self.file[name]);
        let parts = ["added_tokens", "normalizer", "pre_tokenizer", "decoder"].map(part);
        format!("{}, merges: {}", parts.join(", "), self.file["model"]["merges"])
    }

    fn view(&self, entry: &str, safe: bool) -> View {
        let name = format!("aff-seams-{}-{:?}", std::process::id(), std::thread::current().id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("app.tsx");
        let pragma = if safe { "\"use safe_text\";\n" } else { "" };
        std::fs::write(&app, format!("{pragma}{APP}")).unwrap();
        let view = View::load(&app, entry, &self.enc).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        view
    }

    /// The control tokens that the tokenizer reads in a text: the offset in code points of each one's own text,
    /// and that text.
    fn marks(&self, text: &str) -> J {
        let controls = affordance::publisher_controls(&self.enc);
        let (ids, ranges) = self.tok.encode_offsets(text, true, false).unwrap();
        let mark = |(id, (from, _)): (&u32, &(usize, usize))| {
            let token = self.tok.added().iter().find(|token| token.id == *id)?;
            let taken = &text[*from..];
            let blanks = if token.lstrip {
                taken.len() - taken.trim_start().len()
            } else {
                0
            };
            let start = text[..from + blanks].chars().count();
            controls.contains(id).then(|| json!([start, token.content]))
        };
        ids.iter().zip(&ranges).filter_map(mark).collect()
    }

    /// An added token that the tokenizer reads in the text and that an app can write as a token there, with the
    /// text before it and after it.
    fn token_in<'a>(&self, t: &mut Tape, text: &'a str) -> Option<(&'a str, &Added, &'a str)> {
        let single_words = self.tok.added().iter().any(|token| token.single_word);
        let (ids, ranges) = self.tok.encode_offsets(text, true, false).unwrap();
        let read = ids.iter().zip(&ranges).filter_map(|(id, (from, to))| {
            let token = self.tok.added().iter().find(|token| token.id == *id)?;
            let at = from + text[*from..*to].find(&token.content)?;
            // (A word beside a token ends where the app writes the token itself.)
            let is_word = |c: Option<char>| c.is_some_and(affordance_tok::is_word);
            let in_word = is_word(token.content.chars().next()) || is_word(token.content.chars().next_back());
            let writes = self.enc.added.contains_key(&token.content) && !(single_words && in_word);
            writes.then_some((&text[..at], token, &text[at + token.content.len()..]))
        });
        let read: Vec<_> = read.collect();
        (!read.is_empty()).then(|| *t.choose(&read))
    }
}

fn some_text(t: &mut Tape, most: usize) -> String {
    let piece = |t: &mut Tape| if t.bool() { *t.choose(&ADDED) } else { *t.choose(&TEXTS) };
    t.vec_of(most, piece).concat()
}

fn now() -> chrono::NaiveDateTime {
    "2026-10-23T00:00:00".parse().unwrap()
}

/// The first span of a render with this label.
fn said(view: &View, enc: &Encoder, cache: &mut RunCache, state: &J, label: &str) -> J {
    let render = view.render(enc, affordance::value::state(state), cache, now()).unwrap();
    let span = render.spans.iter().find(|span| span.label == label).unwrap();
    span.meta.clone()
}

#[test]
fn a_layout_has_the_ids_the_tokenizer_gives_the_whole_text() {
    check(|t| {
        let case = case(t, false);
        let (enc, tok) = (&case.enc, &case.tok);
        for safe in [false, true] {
            let view = case.view("Read", safe);
            let mut cache = RunCache::new(true);
            for _ in 0..3 {
                let mut texts = t.vec_of(6, |t| some_text(t, 3));
                if t.one_in(3) {
                    // Long enough for the ids of a count to be kept.
                    let long = some_text(t, 4) + "a <a> b.";
                    texts.push(long.repeat(128usize.div_ceil(long.len())));
                }
                let whole = texts.concat();
                let what = |of: &str| format!("{of} of {texts:?}, safe: {safe}, {}", case.describe());
                let mut counted = texts.clone();
                counted.push(whole.clone());
                // Once with nothing counted before, and then again with what the first render kept.
                for (counted, texts) in [(&vec![], &texts), (&counted, &texts), (&counted, &vec![whole.clone()])] {
                    for after in [false, true] {
                        let cold = enc.encode_run(&whole, !after, safe);
                        if !safe {
                            assert_eq!(cold, tok.encode(&whole, !after, false).unwrap(), "{}", what("the ids"));
                        }
                        let steps = enc.encode_run_offsets_safe(&whole, !after, safe).0;
                        assert_eq!(cold, steps, "{}", what("the ids step by step"));
                        let state = json!({"texts": texts, "counted": counted, "after": after});
                        let render = view
                            .render(enc, affordance::value::state(&state), &mut cache, now())
                            .unwrap();
                        let place = if after { "after the start" } else { "at the start" };
                        let counts = if counted.is_empty() { "" } else { ", counted" };
                        assert_eq!(render.ids, cold, "{}", what(&format!("the layout {place}{counts}")));
                        let of_counts = |text: &String| enc.encode_run(text, true, true).len();
                        let counts: Vec<usize> = counted.iter().map(of_counts).collect();
                        assert_eq!(render.spans[0].meta["counts"], json!(counts), "{}", what("the counts"));
                    }
                }
            }
        }
    });
}

#[test]
fn a_token_an_app_writes_beside_text_is_the_one_the_tokenizer_reads_there() {
    check(|t| {
        let case = case(t, true);
        let view = case.view("Read", false);
        let mut cache = RunCache::new(true);
        for _ in 0..6 {
            let text = some_text(t, 8);
            let Some((before, token, after)) = case.token_in(t, &text) else {
                continue;
            };
            let state = json!({"texts": [before, [token.content], after], "counted": [], "after": false});
            let render = view
                .render(&case.enc, affordance::value::state(&state), &mut cache, now())
                .unwrap();
            let cold = case.tok.encode(&text, true, false).unwrap();
            let what = (before, &token.content, after);
            assert_eq!(render.ids, cold, "the layout of {what:?}, {}", case.describe());
        }
    });
}

#[test]
fn the_publisher_check_reads_the_tokens_the_tokenizer_reads_however_often_a_text_grows() {
    check(|t| {
        let case = case(t, true);
        let (marks, checks) = (case.view("Marks", false), case.view("Check", false));
        for _ in 0..2 {
            // (A token takes any amount of white space, and there can be tokens in it.)
            let texts = if t.one_in(3) {
                let blanks = |t: &mut Tape| t.choose(&["\n", " ", "\n\n", "  "]).repeat(1 + t.pick(4));
                let mut texts = vec![some_text(t, 2)];
                texts.extend(t.vec_of(8, blanks));
                texts.push(some_text(t, 2));
                texts
            } else {
                t.vec_of(8, |t| some_text(t, 3))
            };
            let what = |of: &str| format!("{of} of {texts:?}, {}", case.describe());
            let whole = texts.concat();
            let read = case.marks(&whole);
            let found = said(
                &marks,
                &case.enc,
                &mut RunCache::new(true),
                &json!({"texts": texts}),
                "marks",
            );
            assert_eq!(found["pieces"], read, "{}", what("the control tokens"));
            assert_eq!(found["laid"], json!(whole), "{}", what("the text"));
            assert_eq!(found["controls"], read, "{}", what("the control tokens in a layout"));
            // A check that goes on from the last, one from the start, and one that is told the tokens.
            let (mut text, mut kept) = (String::new(), RunCache::new(true));
            for more in &texts {
                text.push_str(more);
                let check = |cache: &mut RunCache, controls: J| {
                    let state = json!({"text": text, "controls": controls});
                    said(&checks, &case.enc, cache, &state, "check")
                };
                let told = check(&mut RunCache::new(true), case.marks(&text));
                let cold = check(&mut RunCache::new(true), J::Null);
                assert_eq!(
                    cold,
                    told,
                    "{}",
                    what(&format!("the check of {text:?}, all at once, in the growth"))
                );
                assert_eq!(
                    check(&mut kept, J::Null),
                    told,
                    "{}",
                    what(&format!("the check of {text:?} in the growth"))
                );
            }
        }
    });
}

/// A template's text is the format's own, and a safe program writes the control tokens in it as tokens.
#[test]
fn a_formats_own_text_in_a_safe_program_has_the_ids_the_tokenizer_gives_it() {
    check(|t| {
        let case = case(t, true);
        // A word beside a token ends where an app writes the token itself, and so does the text that a normalizer
        // puts something before.
        let prepends = case.file["normalizer"]["normalizers"][0]["type"] == "Prepend";
        let apart = |token: &Added| token.single_word || token.normalized && prepends;
        t.assume(!case.tok.added().iter().any(apart));
        let view = case.view("Tokens", true);
        for _ in 0..4 {
            let texts = t.vec_of(5, |t| some_text(t, 3));
            let state = affordance::value::state(&json!({"texts": texts}));
            let render = view.render(&case.enc, state, &mut RunCache::new(true), now()).unwrap();
            let cold = case.tok.encode(&texts.concat(), true, false).unwrap();
            assert_eq!(render.ids, cold, "the layout of {texts:?}, {}", case.describe());
        }
    });
}

/// A format that writes its control tokens as tokens is read as a text and where they are in it, and a safe
/// program writes them again from that. A token's text there is the one it is decoded to, which need not be its name.
#[test]
fn a_formats_tokens_are_written_again_from_the_text_they_were_read_as() {
    check(|t| {
        let case = case(t, true);
        let controls = affordance::publisher_controls(&case.enc);
        let own = |token: &&Added| controls.contains(&token.id) && case.enc.added.contains_key(&token.content);
        let own: Vec<&Added> = case.tok.added().iter().filter(own).collect();
        t.assume(!own.is_empty());
        let (once, again) = (case.view("Read", true), case.view("Again", true));
        for _ in 0..4 {
            let texts = t.vec_of(6, |t| match t.bool() {
                true => json!([t.choose(&own).content]),
                false => json!(some_text(t, 3)),
            });
            let state = json!({"texts": texts, "counted": [], "after": false});
            let ids = |view: &View| {
                let render = view.render(
                    &case.enc,
                    affordance::value::state(&state),
                    &mut RunCache::new(true),
                    now(),
                );
                render.unwrap().ids
            };
            let laid = ids(&once);
            let tokens = texts.iter().filter(|text| text.is_array()).count();
            assert_eq!(laid.iter().filter(|id| controls.contains(id)).count(), tokens);
            assert_eq!(ids(&again), laid, "the layout of {texts:?}, {}", case.describe());
        }
    });
}
