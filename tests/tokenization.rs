//! Tokenizers against what the published `tokenizers` package does with them, which
//! `tools/tokenizer_fixtures.py` recorded: small random tokenizers with every kind of step, split
//! patterns, and digests for the published tokenizers. `AFFORDANCE_TOKENIZATION_CASES` names a directory
//! with other cases that the tool made.
use crate::each;
use affordance_tok::{EncodeError, Tokenizer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn recorded<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let dir = match std::env::var_os("AFFORDANCE_TOKENIZATION_CASES") {
        // The tool records the published tokenizers only among the checked-in cases.
        Some(dir) if name != "published.json" => PathBuf::from(dir),
        _ => root().join("tests/fixtures/tokenization"),
    };
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// Fails with the first of the differences.
fn none(differences: Vec<String>) {
    let shown = differences[..differences.len().min(8)].join("\n\n");
    assert!(differences.is_empty(), "{} differences:\n{shown}", differences.len());
}

#[derive(Deserialize)]
struct Pipelines {
    models: Vec<Value>,
    cases: Vec<Pipeline>,
}

#[derive(Deserialize)]
struct Pipeline {
    model: usize,
    /// A text, its ids, where each id's range starts and ends if that is on record, the ids when special
    /// tokens are text, and the text of the ids.
    texts: Vec<(String, Vec<u32>, Option<Vec<usize>>, Vec<u32>, String)>,
    /// Ids and their text.
    lists: Vec<(Vec<u32>, String)>,
    /// The other parts of the file.
    #[serde(flatten)]
    steps: serde_json::Map<String, Value>,
}

#[test]
fn small_tokenizers_give_the_official_ids_ranges_and_text() {
    let Pipelines { models, cases } = recorded("pipelines.json");
    let differences = each::in_parallel(&cases, |case| {
        let mut file = json!({"version": "1.0", "truncation": null, "padding": null, "model": models[case.model]});
        file.as_object_mut().unwrap().extend(case.steps.clone());
        let steps = Value::Object(case.steps.clone());
        let tok = match Tokenizer::from_json(&file.to_string()) {
            Ok(tok) => tok,
            Err(e) => return Some(format!("{e}, loading {steps} with model {}", case.model)),
        };
        let mut differ = None;
        let mut same = |what: &str, got: String, want: String| {
            if got != want && differ.is_none() {
                differ = Some(format!(
                    "{what}\n  got  {got}\n  want {want}\n  model {}, {steps}",
                    case.model
                ));
            }
        };
        for (text, ids, ranges, plain, back) in &case.texts {
            let (got, at) = tok.encode_offsets(text, true, false).unwrap();
            // The record has whole characters. For the package, an end inside one is where the character
            // starts, and a range that goes on past the text ends two characters after its start.
            let whole = |at: usize| (0..=at).rev().find(|&at| text.is_char_boundary(at)).unwrap();
            let two_after = |at: usize| at + text[at..].chars().take(2).map(char::len_utf8).sum::<usize>();
            let ends = |(a, b)| {
                let a = whole(a);
                [a, if b > text.len() { two_after(a) } else { whole(b) }]
            };
            let at: Vec<usize> = at.into_iter().flat_map(ends).collect();
            let ranges = ranges.as_ref().unwrap_or(&at);
            same(
                &format!("ids and ranges of {text:?}"),
                format!("{got:?} {at:?}"),
                format!("{ids:?} {ranges:?}"),
            );
            for (safe, ids) in [(false, ids), (true, plain)] {
                let say = |what: &str| format!("{what} of {text:?}, special tokens as text: {safe}");
                let got = tok.encode(text, true, safe).unwrap();
                same(&say("ids"), format!("{got:?}"), format!("{ids:?}"));
                let got = tok.encode_steps(text, true, safe).unwrap();
                same(&say("ids step by step"), format!("{got:?}"), format!("{ids:?}"));
                let got = tok.count(text, true, safe).unwrap();
                same(&say("count"), format!("{got}"), format!("{}", ids.len()));
            }
            same(&format!("text of {ids:?}"), tok.decode(ids).unwrap(), back.clone());
        }
        for (ids, back) in &case.lists {
            same(&format!("text of {ids:?}"), tok.decode(ids).unwrap(), back.clone());
        }
        differ
    });
    assert!(cases.len() >= 100, "{} cases", cases.len());
    none(differences.into_iter().flatten().collect());
}

#[test]
fn patterns_cut_where_oniguruma_does() {
    // A pattern, and for each text where its pieces end: negative for a piece between two matches. No texts
    // when Oniguruma refuses the pattern.
    type Pattern = (String, Option<Vec<(String, Vec<i64>)>>);
    let patterns: Vec<Pattern> = recorded("patterns.json");
    let splitter = |pattern: &str, behavior: &str| {
        let split = json!({"type": "Split", "pattern": {"Regex": pattern}, "behavior": behavior, "invert": false});
        let model = json!({"type": "WordLevel", "vocab": {"x": 0}, "unk_token": "x"});
        Tokenizer::from_json(&json!({"pre_tokenizer": split, "model": model}).to_string())
    };
    let differences = each::in_parallel(&patterns, |(pattern, texts)| {
        let (tok, texts) = match (splitter(pattern, "Isolated"), texts) {
            (Ok(tok), Some(texts)) => (tok, texts),
            (Err(_), None) => return None,
            // Named in the documentation: rare forms that match differently by how they are compiled.
            (Err(e), Some(_)) if e.contains("is not supported") => return None,
            (Err(e), Some(_)) => return Some(format!("{pattern:?} is refused: {e}")),
            (Ok(_), None) => return Some(format!("{pattern:?} is accepted")),
        };
        let between = splitter(pattern, "Removed").unwrap();
        let differ = |(text, want): &(String, Vec<i64>)| {
            let gaps = between.encode_offsets(text, true, false)?.1;
            let pieces = tok.encode_offsets(text, true, false)?.1;
            let got: Vec<i64> = pieces
                .iter()
                .map(|p| if gaps.contains(p) { -(p.1 as i64) } else { p.1 as i64 })
                .collect();
            Ok((got != *want).then(|| format!("{pattern:?} on {text:?}\n  got  {got:?}\n  want {want:?}")))
        };
        match texts.iter().find_map(|case| differ(case).transpose())? {
            Ok(difference) => Some(difference),
            // There are more ways to match the text than are tried. Oniguruma first looks for the characters
            // that a pattern needs, so it can know at once that such a pattern does not match.
            Err(EncodeError::BacktrackLimit(_)) => None,
            Err(e) => Some(format!("{pattern:?}: {e}")),
        }
    });
    let refused = patterns.iter().filter(|p| p.1.is_none()).count();
    assert!(
        patterns.len() >= 200 && refused > 0,
        "{} patterns, {refused} refused",
        patterns.len()
    );
    none(differences.into_iter().flatten().collect());
}

#[derive(Deserialize)]
struct Published {
    texts: Vec<String>,
    /// By the start of the SHA-256 of the file.
    tokenizers: BTreeMap<String, Digests>,
}

/// Each digest is the first eight digits of a SHA-256.
#[derive(Deserialize)]
struct Digests {
    /// Of the ids of each six texts, and of a text that spells every added token.
    ids: String,
    /// The same when special tokens are text.
    plain: String,
    /// One more than the largest id, and two.
    top: u32,
    /// Of the text of every id below `top`, alone.
    tokens: String,
    /// Of the text of a thousand random lists of ids.
    lists: String,
}

fn digest(bytes: impl AsRef<[u8]>, digits: usize) -> String {
    affordance::sha256_hex(bytes.as_ref())[..digits].to_string()
}

/// A thousand lists of ids, as `tools/tokenizer_fixtures.py` makes them.
fn id_lists(top: u32) -> Vec<Vec<u32>> {
    let mut x = 82191u64;
    let mut below = |n: u64| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    (0..1000)
        .map(|_| (0..below(48) + 1).map(|_| below(top as u64) as u32).collect())
        .collect()
}

/// What differs from the record for the tokenizer in this file.
fn differs(published: &Published, path: &Path) -> Option<String> {
    let source = std::fs::read_to_string(path).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    let Some(want) = published.tokenizers.get(&digest(&source, 16)) else {
        return Some(format!("{name} is not on record: run tools/tokenizer_fixtures.py"));
    };
    let tok = Tokenizer::from_json(&source).unwrap();
    let spelled: String = tok.added().iter().map(|t| format!(" {}x\n", t.content)).collect();
    let texts: Vec<&[String]> = published
        .texts
        .chunks(6)
        .chain([std::slice::from_ref(&spelled)])
        .collect();
    for (safe, want) in [(false, &want.ids), (true, &want.plain)] {
        for (at, group) in texts.iter().enumerate() {
            let encode = |step_by_step: bool| {
                let ids = group.iter().flat_map(|text| match step_by_step {
                    true => tok.encode_steps(text, true, safe).unwrap(),
                    false => tok.encode(text, true, safe).unwrap(),
                });
                digest(ids.map(|id| id.to_string()).collect::<Vec<_>>().join(" "), 8)
            };
            let want = &want[8 * at..8 * at + 8];
            for step_by_step in [false, true] {
                if encode(step_by_step) != want {
                    return Some(format!(
                        "{name}: other ids (safe text: {safe}, step by step: {step_by_step}) for one of {group:?}"
                    ));
                }
            }
        }
    }
    let alone: Vec<String> = (0..want.top).map(|id| tok.decode(&[id]).unwrap()).collect();
    if digest(alone.join("\0"), 8) != want.tokens {
        return Some(format!("{name}: the text of an id alone"));
    }
    let lists: Vec<String> = id_lists(want.top).iter().map(|ids| tok.decode(ids).unwrap()).collect();
    if digest(lists.join("\0"), 8) != want.lists {
        return Some(format!("{name}: the text of a list of ids"));
    }
    None
}

/// The bundled tokenizer, with which hosted bindings count.
#[test]
fn gpt2_gives_the_official_ids_and_text() {
    none(
        differs(&recorded("published.json"), &root().join("assets/gpt2-tokenizer.json"))
            .into_iter()
            .collect(),
    );
}

#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn published_tokenizers_give_the_official_ids_and_text() {
    let published = recorded("published.json");
    let paths = each::reference_tokenizers();
    assert!(!paths.is_empty());
    let differences = each::in_parallel(&paths, |path| differs(&published, path));
    none(differences.into_iter().flatten().collect());
}

/// Models whose publishers encode a prompt in pieces, and special tokens in some of them as text: the ids
/// are not those of the whole prompt.
const IN_PIECES: [&str; 7] = [
    "Qwen__Qwen4-35B-A3B",
    "ibm-granite__granite-4.1-3b-llmon-preview",
    "ibm-granite__granite-4.1-8b-llmon-preview",
    "mistralai__Magistral-Small-2509",
    "mistralai__Mistral-Small-3.2-24B-Instruct-2506",
    "moonshotai__Kimi-K3",
    "moonshotai__Kimi-K3.1-Pro",
];

/// The whole prompts that the official templates write, the special tokens in them included.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn official_prompts_give_the_official_ids() {
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(root().join("views/index.json")).unwrap()).unwrap();
    let mut paths = each::reference_tokenizers();
    paths.retain(|path| {
        let model = path.file_stem().unwrap().to_str().unwrap();
        // A model made from another has its template.
        !IN_PIECES.contains(&index[model]["shared"].as_str().unwrap_or(model))
    });
    let results = each::in_parallel(&paths, |path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        let tok = Tokenizer::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let (mut checked, mut differences) = (0, vec![]);
        for set in ["dev", "agent_loops", "heldout1", "heldout2", "heldout3", "heldout_a2"] {
            let Ok(cases) = std::fs::read_to_string(root().join(format!("ref/out/{set}")).join(name)) else {
                continue;
            };
            let cases: BTreeMap<String, Value> = serde_json::from_str(&cases).unwrap();
            for (case, row) in cases {
                let (Some(text), Some(ids)) = (row["text"].as_str(), row["ids"].as_array()) else {
                    continue;
                };
                checked += 1;
                let ids: Vec<u32> = ids.iter().map(|id| id.as_u64().unwrap() as u32).collect();
                if tok.encode(text, true, false).unwrap() != ids {
                    differences.push(format!("{name} {set} {case}"));
                }
            }
        }
        (checked, differences)
    });
    let checked: usize = results.iter().map(|r| r.0).sum();
    assert!(checked > 1000, "{checked} prompts");
    none(results.into_iter().flat_map(|r| r.1).collect());
}
