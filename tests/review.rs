//! Adversarial checks of the engine, written independently of the conformance sets.
use affordance::emit::{Encoder, RunCache};
use affordance::{View, state_from_json};
use serde_json::json;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn now() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap()
}
fn enc() -> Encoder {
    Encoder::from_file(root().join("ref/tokenizers/Qwen__Qwen3-8B.json").to_str().unwrap()).unwrap()
}

#[test]
#[cfg_attr(not(feature = "test-tokenizers"), ignore = "needs tools/fetch-test-tokenizers.sh")]
fn overflow_marker_never_exceeds_budget() {
    let enc = enc();
    let dir = std::env::temp_dir().join(format!("afr_review_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for mode in ["drop-start", "drop-end", "clip-start", "clip-end"] {
        let path = dir.join(format!("marker-{mode}.tsx"));
        std::fs::write(&path, format!("export default function Main({{ limit }}) {{ return <box max_tokens={{limit}} overflow=\"{mode}\" more=\"[this marker is much too long]\">{{\"many words here and more here\"}}</box>; }}")).unwrap();
        let view = View::load(&path, "Main", &enc).unwrap();
        for budget in [0, 1, 2] {
            let mut cache = RunCache::new(false);
            let r = view
                .render(
                    &enc,
                    state_from_json(&json!({"messages":[],"kwargs":{"limit":budget}}), &json!({})),
                    &mut cache,
                    now(),
                )
                .unwrap();
            assert!(r.ids.len() <= budget, "{mode} budget {budget}: {} tokens", r.ids.len());
        }
    }
}

#[test]
#[cfg_attr(not(feature = "test-tokenizers"), ignore = "needs tools/fetch-test-tokenizers.sh")]
fn arbitrary_apps_can_have_their_own_tools_state() {
    let enc = enc();
    let dir = std::env::temp_dir().join(format!("afr_review_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tools.tsx");
    std::fs::write(
        &path,
        "export default function Main({ tools }) { return p`${tools.hammer}`; }",
    )
    .unwrap();
    let view = View::load(&path, "Main", &enc).unwrap();
    let state = state_from_json(&json!({"messages":[],"tools":{"hammer":"ready"}}), &json!({}));
    let r = view.render(&enc, state, &mut RunCache::new(false), now()).unwrap();
    assert_eq!(enc.tok.decode(&r.ids, false).unwrap(), "ready");
}

/// The official ids and text of the texts below, as digests by tokenizer: of the ids that
/// `fast_unicode_and_whitespace_match_official_tokenizer` asks for, one more than the largest id, and of the
/// text that `decoding_ids_gives_the_official_tokenizers_text` asks for. The `tokenizers` crate 0.23.2 gave them.
const OFFICIAL: [(&str, &str, u32, &str); 7] = [
    (
        "ref/tokenizers/Qwen__Qwen3-8B.json",
        "7b7822f894b754c6",
        151669,
        "3ccfa174afaac604",
    ),
    (
        "ref/tokenizers/zai-org__GLM-5.3.json",
        "ae40848d969d54a0",
        154856,
        "e8777e02505d0589",
    ),
    (
        "ref/tokenizers/deepseek-ai__DeepSeek-V4.1-Flash.json",
        "51957c8592ef2b49",
        129280,
        "7aaf3a6bf890c96b",
    ),
    (
        "ref/tokenizers/meta-llama__Llama-3.3-70B-Instruct.json",
        "6d439976efbf38a3",
        128256,
        "e2c02cb38d548510",
    ),
    (
        "ref/tokenizers/Aleph-Alpha__Kolibri-1.json",
        "7e1c89b88da8c081",
        127998,
        "9295099afeaf9c34",
    ),
    (
        "ref/tokenizers/openai__gpt-oss-20b.json",
        "2ff5e7e1b5953b28",
        200019,
        "af06eed45618d0c8",
    ),
    // GPT-2's pre-tokenizer is a ByteLevel that splits on its own pattern (the bundled tokenizer hosted
    // bindings count with).
    (
        "assets/gpt2-tokenizer.json",
        "e23fcdd1a77a451d",
        50257,
        "1c3620a20a27e4d9",
    ),
];

/// A digest of some texts, or of lists of ids written as texts.
fn digest(texts: &[String], between: &str) -> String {
    affordance::sha256_hex(texts.join(between).as_bytes())[..16].to_string()
}

/// Ids as a text.
fn written(ids: &[u32]) -> String {
    ids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")
}

/// Random texts of what patterns treat specially give the official ids. Real prompts, every case text of three
/// models' reference outputs, give the same ids the quick way and through the tokenizer's whole pipeline.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn fast_unicode_and_whitespace_match_official_tokenizer() {
    let mut prompts: Vec<String> = vec![];
    for model in ["Qwen__Qwen3-8B", "deepseek-ai__DeepSeek-V4.1-Flash", "zai-org__GLM-5.3"] {
        let out: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root().join(format!("ref/out/dev/{model}.json"))).unwrap())
                .unwrap();
        prompts.extend(
            out.as_object()
                .unwrap()
                .values()
                .filter_map(|c| c["text"].as_str().map(str::to_string)),
        );
    }
    assert!(prompts.len() > 100, "{} prompts", prompts.len());
    for (name, official, ..) in OFFICIAL {
        let enc = Encoder::from_file(root().join(name).to_str().unwrap()).unwrap();
        let alphabet = [
            'a',
            'B',
            ' ',
            '\t',
            '\n',
            '\r',
            '\u{85}',
            '\u{a0}',
            '\u{2003}',
            '\u{2028}',
            '\u{2029}',
            '\u{3000}',
            'é',
            '\u{301}',
            '中',
            '🙂',
            '\u{1c89}',
            '\u{11f02}',
            '\u{1e4d0}',
        ];
        let mut seed = 82191u64;
        let mut got = vec![];
        for _ in 0..128 {
            let mut text = String::new();
            for _ in 0..40 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text.push(alphabet[(seed >> 32) as usize % alphabet.len()]);
            }
            got.push(written(&enc.encode_direct(&text).expect("no added token in the text")));
        }
        assert_eq!(digest(&got, "\n"), official, "{name}");
        for text in &prompts {
            // With ranges, the text goes through every step.
            let want = enc.tok.encode(text, false).unwrap().get_ids().to_vec();
            let got = enc.encode_direct(text).unwrap_or_else(|| enc.raw(text));
            assert_eq!(got, want, "{name}: a prompt of {} bytes", text.len());
        }
    }
}

#[test]
#[cfg_attr(not(feature = "test-tokenizers"), ignore = "needs tools/fetch-test-tokenizers.sh")]
fn dropping_items_removes_hidden_actions_and_rebases_visible_spans() {
    let enc = enc();
    let dir = std::env::temp_dir().join(format!("afr_review_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("actions.tsx");
    std::fs::write(&path, r#"
const Rows = ({ items }) => items.map(item => <aff label={item.id} onClick={() => ({ selected: item.id })}>{p`${item.text}\n`}</aff>);
export default function Main({ items, budget }) {
  return <>{"prefix\n"}<Rows items={items} style={{ maxTokens: budget, overflow: "drop-start", more: "..." }}/>{"suffix"}</>;
}"#).unwrap();
    let items =
        json!([{"id":"old", "text":"old row with several words"}, {"id":"last", "text":"last row with several words"}]);
    let budget =
        enc.encode_run("last row with several words\n", false, false).len() + enc.encode_run("...", false, false).len();
    let state = state_from_json(
        &json!({"messages":[],"kwargs":{"items":items,"budget":budget}}),
        &json!({}),
    );
    let view = View::load(&path, "Main", &enc).unwrap();
    let r = view
        .render(&enc, state.clone(), &mut RunCache::new(false), now())
        .unwrap();
    let clicks: Vec<_> = r.spans.iter().filter(|s| s.label == "click").collect();
    assert_eq!(clicks.len(), 1, "hidden rows must not expose handlers");
    assert_eq!(
        enc.tok.decode(&r.ids[clicks[0].start..clicks[0].end], false).unwrap(),
        "last row with several words\n"
    );
    assert!(r.spans.iter().all(|s| s.start <= s.end && s.end <= r.ids.len()));
    let next = view.act(&enc, state, now(), "click", 0, &json!({})).unwrap();
    assert_eq!(next.state["selected"], "last");
}

#[test]
#[cfg_attr(not(feature = "test-tokenizers"), ignore = "needs tools/fetch-test-tokenizers.sh")]
fn drop_children_never_clips_chat_control_tokens() {
    let enc = enc();
    let dir = std::env::temp_dir().join(format!("afr_review_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("children.tsx");
    std::fs::write(
        &path,
        r#"
"use strict_tokens";
const Turns = ({ messages }) => messages.map(m => p`${tok.im_start}user\n${m}${tok.im_end}\n`);
export default function Main({ messages, budget }) {
  return <Turns messages={messages} style={{ maxTokens: budget, overflow: "drop-children" }}/>;
}"#,
    )
    .unwrap();
    let view = View::load(&path, "Main", &enc).unwrap();
    for budget in [0, 1, 8, 32, 128] {
        let state = state_from_json(
            &json!({"messages":["small", "very long content ".repeat(100)], "kwargs":{"budget":budget}}),
            &json!({}),
        );
        let r = view.render(&enc, state, &mut RunCache::new(false), now()).unwrap();
        assert!(r.ids.len() <= budget);
        // The last item is larger than every tested budget, so all items disappear.
        assert!(r.ids.is_empty(), "whole children, no partial turn at budget {budget}");
        assert_eq!(r.spans[0].meta["dropped_items"], 2);
    }
}

/// GPT-2's tokenizer (bundled; hosted bindings count prompts with it) encodes the quick way, exactly as
/// the official tokenizer does: random ASCII built from what its pattern treats specially (every ASCII
/// whitespace, runs of it before letters, digits and punctuation, contractions, JSON).
#[test]
fn gpt2_encodes_ascii_on_the_fast_path_as_the_official_tokenizer_does() {
    let path = root().join("assets/gpt2-tokenizer.json");
    let enc = Encoder::from_file(path.to_str().unwrap()).unwrap();
    let pieces = [
        " ", "  ", "\t", "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\n\n", " \n", "\t ", "a", "B", "word", "Hello", "7",
        "42", "'s", "'t", "'re", "'ve", "'m", "'ll", "'d", "'S", "'", "\"", "{", "}", ":", ",", ".", "-", "!!", "()",
        "[1,2]", "\\n", "_x", "#", "$9.99", "e.g.",
    ];
    let mut seed = 41u64;
    let mut got = vec![];
    for _ in 0..20_000 {
        let mut text = String::new();
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let n = 1 + (seed >> 59) as usize;
        for _ in 0..n {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        let ids = enc.encode_direct(&text).unwrap();
        assert_eq!(enc.count_run(&text), ids.len(), "{text:?}");
        got.push(written(&ids));
    }
    // What the `tokenizers` crate 0.23.2 gave.
    assert_eq!(digest(&got, "\n"), "de007a0d4b8b1026");
}

/// Decoding ids to text gives what the official tokenizer's decode gives (special tokens kept):
/// every id alone, and random runs of ids (a character's bytes split across ids, added tokens,
/// ids the tokenizer does not know) on byte-level models and on one with another decoder.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn decoding_ids_gives_the_official_tokenizers_text() {
    for (name, _, top, official) in OFFICIAL {
        let enc = Encoder::from_file(root().join(name).to_str().unwrap()).unwrap();
        let mut got: Vec<String> = (0..top + 3).map(|id| enc.decode(&[id]).unwrap()).collect();
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..20_000 {
            let n = (next() % 48) as usize + 1;
            let ids: Vec<u32> = (0..n).map(|_| (next() % (top as u64 + 2)) as u32).collect();
            got.push(enc.decode(&ids).unwrap());
        }
        assert_eq!(digest(&got, "\0"), official, "{name}");
    }
}
