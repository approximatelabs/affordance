//! "An app runs on Lumine 2." Lumine 2 (LumineResearch/Lumine2) is a game-playing model on
//! Qwen3.5-9B. It answers each observation with one action, `<|action_start|>dx dy
//! wheel<|action_sep|> keys..<|action_end|>`, sometimes after a thought
//! (`<|thought_start|>..<|thought_end|>`). It reads its past replies as it wrote them, and it
//! was trained with no tool list in its prompt.
use serde_json::json;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A Lumine 2 reply calls the app's action with the mouse and the keys it wrote, its thought is
/// the reply's reasoning, and the next prompt holds the reply exactly as the model wrote it, with
/// no tool list.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_lumine_reply_runs_its_action_and_stays_in_the_prompt_as_written() {
    let enc = affordance::emit::Encoder::from_file(
        root()
            .join("ref/tokenizers/LumineResearch__Lumine2.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let thought = "<|thought_start|>The quest marker is to the right.<|thought_end|>";
    let first = "<|action_start|>24 -6 0<|action_sep|> W Shift<|action_sep|><|action_sep|> W<|action_end|>";
    let second = "<|action_start|>0 0 120<|action_sep|><|action_sep|> Space<|action_end|>";
    let scenario = json!({
        "template": "LumineResearch/Lumine2",
        "syntax": "lumine",
        "props": {"task": "Reach the elevator."},
        "steps": [
            {"expect": {"model_calls": 1, "prompt_contains": ["Reach the elevator."],
                        "prompt_lacks": ["# Tools", "<tool_call>"]}},
            {"model": format!("{thought}{first}<|im_end|>")},
            {"expect": {"model_calls": 1, "state": {"__ui": {"@taken": [{"dx": 24, "dy": -6, "wheel": 0, "keys": [["W", "Shift"], [], ["W"]]}]}},
                        "prompt_contains": [format!("<|im_start|>assistant\n{thought}{first}<|im_end|>\n<|im_start|>user\nframe 1<|im_end|>\n<|im_start|>assistant\n")],
                        "prompt_lacks": ["<think>", "# Tools"]}},
            {"model": format!("{second}<|im_end|>")},
            {"expect": {"model_calls": 1, "prompt_contains": [format!("{thought}{first}<|im_end|>"), format!("{second}<|im_end|>\n<|im_start|>user\nframe 2")]}}
        ]
    });
    let report =
        affordance::scenario::run(&root().join("tests/fixtures/lumine_agent.tsx"), "Main", &enc, &scenario).unwrap();
    assert!(
        report.ok,
        "{}\n{}",
        report.failure.unwrap_or_default(),
        report.log.join("\n")
    );
    assert_eq!(
        report.state["__ui"]["@taken"][1],
        json!({"dx": 0, "dy": 0, "wheel": 120, "keys": [[], ["Space"]]})
    );
    let replies: Vec<_> = report.records.iter().filter(|r| r["kind"] == "model").collect();
    assert_eq!(replies[0]["reasoning"], "The quest marker is to the right.");
    assert!(
        replies
            .iter()
            .all(|r| r["problems"].as_array().is_none_or(|p| p.is_empty())),
        "{replies:?}"
    );
}

/// A reply that is not an action is not run: one with no action, and one whose mouse is not
/// three numbers.
#[test]
fn a_lumine_reply_without_a_well_formed_action_is_not_run() {
    use affordance::reply::{ActionDef, ActionSet, Syntax, parse_reply_typed};
    let actions = ActionSet {
        pattern: None,
        actions: vec![ActionDef {
            name: "action".into(),
            schema: json!({"type": "object"}),
            default: None,
            code: None,
        }],
    };
    let read = |text: &str| parse_reply_typed(text, Syntax::Lumine, &actions, false, false);
    let ok = read("<|thought_start|>Left.<|thought_end|><|action_start|>-5 0 0<|action_sep|> A<|action_end|>");
    assert!(ok.problems.is_empty(), "{:?}", ok.problem_names());
    assert_eq!(ok.think.as_deref(), Some("Left."));
    assert_eq!(
        ok.calls[0].args,
        json!({"dx": -5, "dy": 0, "wheel": 0, "keys": [["A"]]})
    );
    assert_eq!(
        read("<|thought_start|>Hmm.<|thought_end|>").problem_names(),
        ["no_action"]
    );
    assert_eq!(
        read("<|action_start|>left<|action_sep|> A<|action_end|>").problem_names(),
        ["bad_syntax", "no_action"]
    );
    assert_eq!(
        read("<|action_start|>1 2 3<|action_sep|> A").problem_names(),
        ["bad_syntax", "no_action"]
    );
}
