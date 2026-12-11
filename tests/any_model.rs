//! "An agent runs on any registered model." Every model in views/index.json with an `agent`
//! row is bound as the template of a small agent app (no template app of its own: the one
//! `ChatApp`, given the model's format), and a conversation is stepped as a run steps it: the
//! model's reply is logged with its exact token ids and what it said, and a new message follows.
//!
//! A past reply is written the way the model's publisher writes one. Where a publisher's
//! template writes it as the model generated it, the next prompt is the last prompt, the
//! reply's own tokens and what the format adds. Where it rewrites the reply (drops its
//! thinking, say), the next prompt is the template's. With `keep_replies` the reply's tokens
//! are always kept.
use crate::each;
use affordance::View;
use affordance::emit::{Encoder, RunCache};
use affordance::value::Value;
use serde_json::{Value as J, json};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn load(p: PathBuf) -> J {
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

/// The two-turn conversation on `model`: Ok(what was checked) or what went wrong.
fn steps(model: &str, e: &J, keep_replies: bool) -> Result<String, String> {
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
    let name = model.replacen("__", "/", 1);
    let view = View::load_model(
        &root().join("tests/fixtures/any_model_agent.tsx"),
        "Main",
        &enc,
        &name,
        &json!({"keep_replies": keep_replies}),
    )?;
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let render = |log: &J| -> Result<affordance::Rendered, String> {
        let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
            unreachable!()
        };
        view.render(
            &enc,
            std::rc::Rc::new(state.into_data()),
            &mut RunCache::new(false),
            now,
        )
        .map_err(|e| {
            affordance::error_message(&e)
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
        })
    };
    // What the model would write: plain text, after closing the thinking its prompt opened.
    let protocols = load(root().join("views/reply_protocols.json"));
    let row = protocols
        .get(format!(
            "{}::{}",
            e["view"].as_str().unwrap(),
            e["entry"].as_str().unwrap()
        ))
        .unwrap_or(&e["agent"]);
    // The token that ends a turn. A view's own row lists it first; a measured row lists the
    // tokenizer's end of sequence first and the turn's end after it.
    let stops: Vec<&str> = row["stop"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .collect();
    let own = protocols
        .get(format!(
            "{}::{}",
            e["view"].as_str().unwrap(),
            e["entry"].as_str().unwrap()
        ))
        .is_some();
    let stop = if own { stops.first() } else { stops.last() }
        .copied()
        .unwrap_or_default();
    let think = if row["in_think"] == true {
        "I should answer.</think>\n\n"
    } else {
        ""
    };
    let mut log = vec![json!({"kind": "input", "content": "Build it."})];
    let mut last = render(&J::Array(log.clone()))?;
    let mut checked = 0;
    for (reply, next) in [("Built.", "Ship it."), ("Shipped.", "Thanks.")] {
        let ids = enc
            .tok
            .encode(format!("{think}{reply}{stop}"), false)
            .map_err(|e| e.to_string())?
            .get_ids()
            .to_vec();
        let screen = last
            .current_turn_ids()
            .ok_or("the prompt has no current turn")?
            .to_vec();
        log.push(json!({"kind": "screen", "ids": screen}));
        log.push(json!({"kind": "model", "ids": ids, "content": reply, "reasoning": if think.is_empty() { J::Null } else { json!("I should answer.") }}));
        log.push(json!({"kind": "input", "content": next}));
        let now = render(&J::Array(log.clone()))?;
        let want: Vec<u32> = last.ids.iter().chain(&ids).copied().collect();
        if !now.ids.starts_with(&want) {
            let at = now.ids.iter().zip(&want).take_while(|(a, b)| a == b).count();
            let show = |ids: &[u32]| {
                enc.tok
                    .decode(&ids[at.saturating_sub(8)..(at + 10).min(ids.len())], false)
                    .unwrap_or_default()
            };
            return Err(format!(
                "turn {}: the prompt is not the last prompt and the reply: wanted {:?}, got {:?}",
                checked + 1,
                show(&want),
                show(&now.ids)
            ));
        }
        if now.spans.iter().all(|s| s.label != "protocol") {
            return Err("the prompt has no protocol span".into());
        }
        checked += 1;
        last = now;
    }
    Ok(format!("{checked} turns"))
}

/// Formats (a view and its entry) whose vendor writes a past turn differently from the prompt that produced it, so the
/// next prompt is not the last one extended. An agent runs on them; a server recomputes more.
const REWRITES_HISTORY: [(&str, &str); 1] = [(
    "mistral/mistral_common.tsx::MistralCommon",
    "mistral_common before tokenizer v13 writes the tool list before the last user message, so it moves every turn",
)];

#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn an_agent_runs_on_every_registered_model_and_keeps_its_replies_when_asked() {
    let index = load(root().join("views/index.json"));
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object())
        // In the suite: every twentieth model. tools/check-models.sh runs them all.
        .enumerate()
        .filter(|(i, _)| all || i % 20 == 0)
        .map(|(_, m)| m)
        .collect();
    let results = each::in_parallel(&models, |(model, e)| (model.to_string(), steps(model, e, true)));
    let format = |m: &str| {
        format!(
            "{}::{}",
            index[m]["view"].as_str().unwrap(),
            index[m]["entry"].as_str().unwrap()
        )
    };
    let known = |m: &str, e: &str| {
        e.contains("is not the last prompt") && REWRITES_HISTORY.iter().any(|(k, _)| *k == format(m))
    };
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| r.as_ref().err().filter(|e| !known(m, e)).map(|e| format!("{m}: {e}")))
        .collect();
    // A listed format that steps exactly on every one of its models no longer belongs in the list.
    for (key, _) in REWRITES_HISTORY {
        let of_it: Vec<_> = results.iter().filter(|(m, _)| format(m) == key).collect();
        assert!(
            of_it.is_empty() || of_it.iter().any(|(_, r)| r.is_err()),
            "{key} steps exactly: remove it from REWRITES_HISTORY"
        );
    }
    eprintln!(
        "{} of {} models stepped exactly",
        results.len() - failed.len(),
        results.len()
    );
    assert!(
        failed.is_empty(),
        "{} models failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// "A model's tool call is read, whatever its format." For every model whose calls no parser
/// here was written for (`syntax: "pattern"`), the agent app's prompt carries how the format
/// writes a call, measured from the format; a call written by the format itself (the vendor's
/// template, given the call) is read back from that as the same tool and arguments.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_call_in_a_format_no_parser_was_written_for_is_read_from_the_format_itself() {
    use affordance::reply::{ActionSet, Syntax, parse_reply_typed};
    let index = load(root().join("views/index.json"));
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, e)| e["agent"]["syntax"] == "pattern")
        .collect();
    assert!(
        models.len() >= 40,
        "{} models read their calls by pattern",
        models.len()
    );
    // In the suite: every fourth of them. tools/check-models.sh runs them all.
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    let models: Vec<(&String, &J)> = models
        .into_iter()
        .enumerate()
        .filter(|(i, _)| all || i % 4 == 0)
        .map(|(_, m)| m)
        .collect();
    let results = each::in_parallel(&models, |(model, e)| {
        let read = || -> Result<(), String> {
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let name = model.replacen("__", "/", 1);
            let app = View::load_model(
                &root().join("tests/fixtures/any_model_agent.tsx"),
                "Main",
                &enc,
                &name,
                &json!({}),
            )?;
            let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap();
            let Value::Map(state) = Value::from_json(&json!({"log": [{"kind": "input", "content": "Build it."}]}))
            else {
                unreachable!()
            };
            let prompt = app
                .render(
                    &enc,
                    std::rc::Rc::new(state.into_data()),
                    &mut RunCache::new(false),
                    now,
                )
                .map_err(|e| affordance::error_message(&e).to_string())?;
            let protocol = prompt
                .spans
                .iter()
                .find(|s| s.label == "protocol")
                .ok_or("no protocol span")?;
            let actions = ActionSet::from_spans(&prompt.spans)?.with_protocol(&protocol.meta)?;
            // The same call, written by the model's own format.
            let format = View::load(
                &root().join("views").join(e["view"].as_str().unwrap()),
                e["entry"].as_str().unwrap(),
                &enc,
            )?;
            let special = &e["agent"]["special"];
            let tools = json!([{"type": "function", "function": {"name": "shell", "description": "Run a shell command in your VM.",
                "parameters": {"type": "object", "properties": {"command": {"type": "string"}}, "required": ["command"]}}}]);
            let user = json!({"role": "user", "content": "Build it."});
            let id = e["agent"]["id_name"].as_array().map_or("callc0001".to_string(), |a| {
                format!("{}shell{}0", a[0].as_str().unwrap(), a[1].as_str().unwrap())
            });
            let call = json!({"id": id, "type": "function", "function": {"name": "shell", "arguments": {"command": "make -j 4"}}});
            let render = |messages: J, generate: bool| -> Option<Vec<u32>> {
                let case = json!({"messages": messages, "tools": tools, "kwargs": {"add_generation_prompt": generate}});
                format
                    .render_chat_opts(
                        &enc,
                        affordance::state_from_json(&case, special),
                        &mut RunCache::new(false),
                        now,
                        false,
                    )
                    .ok()
                    .map(|r| r.ids)
            };
            let before = render(json!([user]), true).ok_or("the format refuses the conversation")?;
            let with = [J::Null, json!("")]
                .into_iter()
                .filter_map(|content| {
                    render(
                        json!([user, {"role": "assistant", "content": content, "tool_calls": [call]}]),
                        false,
                    )
                })
                .min_by_key(Vec::len)
                .ok_or("the format refuses the call")?;
            let from = with.iter().zip(&before).take_while(|(a, b)| a == b).count();
            let stops: Vec<u32> = e["agent"]["stop"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| enc.token_id(s.as_str()?))
                .collect();
            let body = &with[from..];
            let body = &body[..body.iter().position(|t| stops.contains(t)).unwrap_or(body.len())];
            let text = enc.tok.decode(body, false).map_err(|e| e.to_string())?;
            let reply = parse_reply_typed(&text, Syntax::Pattern, &actions, false, false);
            let got: Vec<(&str, &J)> = reply.calls.iter().map(|c| (c.name.as_str(), &c.args)).collect();
            match got == [("shell", &json!({"command": "make -j 4"}))] {
                true => Ok(()),
                false => Err(format!(
                    "read {got:?} from {text:?} (problems {:?})",
                    reply.problem_names()
                )),
            }
        };
        (model.to_string(), read())
    });
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| r.as_ref().err().map(|e| format!("{m}: {e}")))
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} models failed:\n{}",
        failed.len(),
        results.len(),
        failed.join("\n")
    );
}

/// "By default a past reply is written the way the model's publisher writes one." About half of
/// the publishers' templates write it as the model generated it, and the prompt then extends the
/// last one with the reply's own tokens. A template that rewrites it decides what the model
/// reads: DeepSeek R1's drops a past reply's thinking, so the next prompt has the answer and
/// not the thinking, and is not the last prompt extended.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_past_reply_is_written_the_way_the_publisher_writes_one() {
    let index = load(root().join("views/index.json"));
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    // One model per template (fine-tunes that keep their base model's template share its view).
    let mut seen = std::collections::HashSet::new();
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object() && e["converted"] == true)
        .filter(|(_, e)| seen.insert(e["view"].as_str().unwrap_or_default().to_string()))
        .enumerate()
        .filter(|(i, _)| all || i % 20 == 0)
        .map(|(_, m)| m)
        .collect();
    let results = each::in_parallel(&models, |(model, e)| (model.to_string(), steps(model, e, false)));
    // Either the prompt extends the last one, or the template rewrote the reply: nothing else
    // (no error, no missing protocol).
    let other: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| {
            r.as_ref()
                .err()
                .filter(|e| !e.contains("is not the last prompt"))
                .map(|e| format!("{m}: {e}"))
        })
        .collect();
    assert!(other.is_empty(), "{}", other.join("\n"));
    let extended = results.iter().filter(|(_, r)| r.is_ok()).count();
    eprintln!(
        "{extended} of {} converted templates write a past reply as the model generated it",
        results.len()
    );
    assert!(extended > 0, "{extended} of {}", results.len());

    // A template that drops a past reply's thinking.
    let model = "deepseek-ai__DeepSeek-R1-Distill-Qwen-1.5B";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let said = "Thinking it over carefully.\n</think>\n\nBuilt.<｜end▁of▁sentence｜>";
    let ids = enc.tok.encode(said, false).unwrap().get_ids().to_vec();
    let prompt = |keep: bool| -> String {
        let view = View::load_model(
            &root().join("tests/fixtures/any_model_agent.tsx"),
            "Main",
            &enc,
            &model.replacen("__", "/", 1),
            &json!({"keep_replies": keep}),
        )
        .unwrap();
        let log = json!([
            {"kind": "input", "content": "Build it."},
            {"kind": "model", "ids": ids, "content": "Built.", "reasoning": "Thinking it over carefully."},
            {"kind": "input", "content": "Ship it."},
        ]);
        let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
            unreachable!()
        };
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let rendered = view
            .render(
                &enc,
                std::rc::Rc::new(state.into_data()),
                &mut RunCache::new(false),
                now,
            )
            .unwrap();
        enc.tok.decode(&rendered.ids, false).unwrap()
    };
    let (publisher, kept) = (prompt(false), prompt(true));
    assert!(
        publisher.contains("Built.") && !publisher.contains("Thinking it over"),
        "{publisher}"
    );
    assert!(
        kept.contains("Thinking it over carefully.\n</think>\n\nBuilt."),
        "{kept}"
    );
}

/// "An agent runs on a model whose format has no tool calls: its reply is its answer." For
/// every registered model with no call syntax, the agent app's prompt says the reply is text,
/// and a reply is read as prose with no call (the loop ends an agent on such a reply, with the
/// prose as its answer).
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_from_a_format_with_no_tool_calls_is_read_as_text() {
    use affordance::reply::{ActionSet, Problem, Syntax, parse_reply_typed};
    let index = load(root().join("views/index.json"));
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, e)| e["converted"] == true && e["agent"].is_object() && e["agent"]["syntax"].is_null())
        .collect();
    assert!(models.len() >= 100, "{} models have no call syntax", models.len());
    // In the suite: every eighth of them. tools/check-models.sh runs them all.
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    let models: Vec<(&String, &J)> = models
        .into_iter()
        .enumerate()
        .filter(|(i, _)| all || i % 8 == 0)
        .map(|(_, m)| m)
        .collect();
    let results = each::in_parallel(&models, |(model, _)| {
        let read = || -> Result<(), String> {
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let app = View::load_model(
                &root().join("tests/fixtures/any_model_agent.tsx"),
                "Main",
                &enc,
                &model.replacen("__", "/", 1),
                &json!({}),
            )?;
            let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap();
            let Value::Map(state) = Value::from_json(&json!({"log": [{"kind": "input", "content": "Build it."}]}))
            else {
                unreachable!()
            };
            let prompt = app
                .render(
                    &enc,
                    std::rc::Rc::new(state.into_data()),
                    &mut RunCache::new(false),
                    now,
                )
                .map_err(|e| affordance::error_message(&e).to_string())?;
            let protocol = prompt
                .spans
                .iter()
                .find(|s| s.label == "protocol")
                .ok_or("no protocol span")?;
            let name = protocol.meta["syntax"].as_str().ok_or("the protocol names no syntax")?;
            if name != "text" {
                return Err(format!("syntax {name:?}"));
            }
            let actions = ActionSet::from_spans(&prompt.spans)?.with_protocol(&protocol.meta)?;
            let in_think = protocol.meta["in_think"].as_bool().unwrap_or(false);
            let said = if in_think {
                "Plan it.</think>It is built."
            } else {
                "It is built."
            };
            let reply = parse_reply_typed(said, Syntax::parse(name)?, &actions, in_think, false);
            if reply.prose != "It is built." || !reply.calls.is_empty() || reply.problems != [Problem::NoAction] {
                return Err(format!(
                    "read as {:?}, {} calls, {} problems",
                    reply.prose,
                    reply.calls.len(),
                    reply.problems.len()
                ));
            }
            Ok(())
        };
        read().err().map(|e| format!("{model}: {e}"))
    });
    let failed: Vec<String> = results.into_iter().flatten().collect();
    assert!(
        failed.is_empty(),
        "{} of {} models failed:\n{}",
        failed.len(),
        models.len(),
        failed.join("\n")
    );
}

/// "A past reply's thinking is dropped where the publisher drops it." Qwen 3.6 and DeepSeek V4.1
/// keep a reply's thinking while it is the last turn and drop it once a newer user message
/// follows (DeepSeek only without tools; GLM 5.3 keeps it). The model generated the thinking; the
/// next prompt must still be the publisher's (unless `keep_replies`). Checked with tools (the
/// agent app) and without (a plain chat).
#[test]
#[cfg_attr(not(feature = "test-tokenizers"), ignore = "needs tools/fetch-test-tokenizers.sh")]
fn a_past_replys_thinking_is_dropped_where_the_publisher_drops_it() {
    let index = load(root().join("views/index.json"));
    let protocols = load(root().join("views/reply_protocols.json"));
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let thinking = "Weighing the build steps carefully.";
    let tools = json!([{"type": "function", "function": {"name": "shell", "description": "Run a shell command in your VM.",
        "parameters": {"type": "object", "properties": {"command": {"type": "string"}}, "required": ["command"]}}}]);
    let mut problems = vec![];
    for model in [
        "Qwen__Qwen3.6-27B",
        "zai-org__GLM-5.3",
        "deepseek-ai__DeepSeek-V4.1-Flash",
    ] {
        for (fixture, with_tools) in [("any_model_agent.tsx", true), ("plain_chat.tsx", false)] {
            let e = &index[model];
            let enc =
                Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
            // The publisher's own format: does it keep the thinking of a reply before the last user message?
            let format = View::load(
                &root().join("views").join(e["view"].as_str().unwrap()),
                e["entry"].as_str().unwrap(),
                &enc,
            )
            .unwrap();
            let messages = json!([
                {"role": "user", "content": "Build it."},
                {"role": "assistant", "content": "Built.", "reasoning_content": thinking},
                {"role": "user", "content": "Ship it."},
            ]);
            let mut case = json!({"messages": messages, "kwargs": {"add_generation_prompt": true}});
            if with_tools {
                case["tools"] = tools.clone();
            }
            let official = format
                .render_chat_opts(
                    &enc,
                    affordance::state_from_json(&case, &e["agent"]["special"]),
                    &mut RunCache::new(false),
                    now,
                    false,
                )
                .unwrap();
            let publisher_drops = !enc.tok.decode(&official.ids, false).unwrap().contains(thinking);
            // The app, with the reply as the model generated it (its thinking in its own tokens).
            let row = protocols
                .get(format!(
                    "{}::{}",
                    e["view"].as_str().unwrap(),
                    e["entry"].as_str().unwrap()
                ))
                .unwrap_or(&e["agent"]);
            let open = if row["in_think"] == true { "" } else { "<think>" };
            let stop = row["stop"][0].as_str().unwrap_or_default();
            let said = format!("{open}{thinking}</think>Built.{stop}");
            let ids = enc.tok.encode(said, false).unwrap().get_ids().to_vec();
            let view = View::load_model(
                &root().join("tests/fixtures").join(fixture),
                "Main",
                &enc,
                &model.replacen("__", "/", 1),
                &json!({}),
            )
            .unwrap();
            let log = json!([
                {"kind": "input", "content": "Build it."},
                {"kind": "model", "ids": ids, "content": "Built.", "reasoning": thinking},
                {"kind": "input", "content": "Ship it."},
            ]);
            let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
                unreachable!()
            };
            let prompt = view
                .render(
                    &enc,
                    std::rc::Rc::new(state.into_data()),
                    &mut RunCache::new(false),
                    now,
                )
                .unwrap();
            let app_drops = !enc.tok.decode(&prompt.ids, false).unwrap().contains(thinking);
            let tools = if with_tools { "with tools" } else { "without tools" };
            eprintln!(
                "{model} {tools}: publisher drops past thinking: {publisher_drops}; the app drops it: {app_drops}"
            );
            if publisher_drops != app_drops {
                problems.push(format!(
                    "{model} {tools}: the publisher {} the past reply's thinking, the app {} it",
                    if publisher_drops { "drops" } else { "keeps" },
                    if app_drops { "drops" } else { "keeps" }
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// "A registered model's agent reads the prompt its publisher writes." The first prompt of a
/// chat whose message is in its log, rendered through the model's registered template (the chat app given the model's
/// format), is the format's own prompt for the same messages, which the conformance sets hold
/// to the publisher's token for token, whatever characters the message holds.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_registered_models_first_prompt_is_its_formats_prompt() {
    let index = load(root().join("views/index.json"));
    let protocols = load(root().join("views/reply_protocols.json"));
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object())
        .filter(|(_, e)| {
            let row = protocols
                .get(format!(
                    "{}::{}",
                    e["view"].as_str().unwrap_or(""),
                    e["entry"].as_str().unwrap_or("")
                ))
                .unwrap_or(&e["agent"]);
            // A format with no system role is given the system text in the first user turn.
            row["system_role"] != false && e["agent"]["system_role"] != false
        })
        .enumerate()
        .filter(|(i, (_, e))| all || i % 10 == 0 || e["converted"] != true)
        .map(|(_, m)| m)
        .collect();
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let results = each::in_parallel(&models, |(model, e)| {
        let check = || -> Result<(), String> {
            // The message holds the characters the chat app marks held content with in its
            // format's text: they are the message's, and stay.
            let message = "Answer briefly. \u{e000}0\u{e001}";
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let app = View::load_model(
                &root().join("tests/fixtures/log_chat.tsx"),
                "default",
                &enc,
                &model.replacen("__", "/", 1),
                &json!({}),
            )?;
            let Value::Map(state) = Value::from_json(&json!({"log": [{"kind": "input", "content": message}]})) else {
                unreachable!()
            };
            let got = app
                .render(
                    &enc,
                    std::rc::Rc::new(state.into_data()),
                    &mut RunCache::new(false),
                    now,
                )
                .map_err(|e| affordance::error_message(&e).to_string())?
                .ids;
            let format = View::load(
                &root().join("views").join(e["view"].as_str().unwrap()),
                e["entry"].as_str().unwrap(),
                &enc,
            )?;
            // A format that reads content as a list of parts is given it so, as the chat app gives it.
            let content = |text: &str| match e["agent"]["parts"] == true {
                true => json!([{"type": "text", "text": text}]),
                false => json!(text),
            };
            let case = json!({"messages": [
                {"role": "system", "content": content("Use the available tools to interact with the app.")},
                {"role": "user", "content": content(message)}], "tools": null, "kwargs": {"add_generation_prompt": true}});
            let want = format
                .render_chat_opts(
                    &enc,
                    affordance::state_from_json(&case, &e["agent"]["special"]),
                    &mut RunCache::new(false),
                    now,
                    false,
                )
                .map_err(|e| affordance::error_message(&e).to_string())?
                .ids;
            if got == want {
                return Ok(());
            }
            let at = got.iter().zip(&want).take_while(|(a, b)| a == b).count();
            Err(format!(
                "{} ids, the format's {}; they part at {at}: {:?} against {:?}",
                got.len(),
                want.len(),
                &got[at..(at + 6).min(got.len())],
                &want[at..(at + 6).min(want.len())]
            ))
        };
        (model.to_string(), check())
    });
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| r.as_ref().err().map(|e| format!("{m}: {e}")))
        .collect();
    eprintln!("{} of {} models matched", results.len() - failed.len(), results.len());
    assert!(
        failed.is_empty(),
        "{} models differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// "With thinking turned off, the model's answer is read as its answer." A format that thinks by
/// default closes the thinking in its generation prompt when `enable_thinking` is false; the
/// reply that follows is the answer, not unfinished thinking.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn with_thinking_off_a_registered_models_reply_is_its_answer() {
    use affordance::reply::{ActionSet, Syntax, parse_reply_typed};
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    for model in ["Qwen__Qwen3.6-27B", "Qwen__Qwen3.5-9B", "Qwen__Qwen4-35B-A3B"] {
        for (options, thinks) in [(json!({}), true), (json!({"enable_thinking": false}), false)] {
            let enc =
                Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
            let app = View::load_model(
                &root().join("tests/fixtures/plain_chat.tsx"),
                "default",
                &enc,
                &model.replacen("__", "/", 1),
                &options,
            )
            .unwrap();
            let Value::Map(state) = Value::from_json(&json!({"log": []})) else {
                unreachable!()
            };
            let prompt = app
                .render(
                    &enc,
                    std::rc::Rc::new(state.into_data()),
                    &mut RunCache::new(false),
                    now,
                )
                .unwrap();
            let protocol = prompt.spans.iter().find(|s| s.label == "protocol").unwrap();
            assert_eq!(protocol.meta["in_think"], thinks, "{model} {options}");
            let actions = ActionSet::from_spans(&prompt.spans)
                .unwrap()
                .with_protocol(&protocol.meta)
                .unwrap();
            let syntax = Syntax::parse(protocol.meta["syntax"].as_str().unwrap()).unwrap();
            let reply = parse_reply_typed("Hello.", syntax, &actions, thinks, false);
            let answer = if thinks { "" } else { "Hello." };
            assert_eq!(reply.prose.trim(), answer, "{model} {options}");
        }
    }
}

/// "On a model whose format is laid out as its elements, the next prompt is its publisher's."
/// For every registered model whose publisher encodes its prompt in pieces (`"use safe_text"`),
/// a conversation with a past reply, logged with the ids the model generated (with and without
/// thinking), renders as the format renders the same messages, under each option that changes
/// how a format thinks. With `keep_replies` the next prompt extends the last one and the reply.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_past_reply_on_a_model_laid_out_as_elements_is_its_publishers() {
    let index = load(root().join("views/index.json"));
    let protocols = load(root().join("views/reply_protocols.json"));
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object() && e["converted"] != true)
        .filter(|(_, e)| {
            std::fs::read_to_string(root().join("views").join(e["view"].as_str().unwrap()))
                .is_ok_and(|s| s.contains("\"use safe_text\""))
        })
        .collect();
    assert!(models.len() >= 10, "{} models", models.len());
    let mut checked = 0;
    for (model, e) in models {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let format = View::load(
            &root().join("views").join(e["view"].as_str().unwrap()),
            e["entry"].as_str().unwrap(),
            &enc,
        )
        .unwrap();
        let row = &protocols[format!("{}::{}", e["view"].as_str().unwrap(), e["entry"].as_str().unwrap())];
        let stops: Vec<u32> = row["stop"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| enc.token_id(s.as_str()?))
            .collect();
        // With the format's defaults, and with each option that changes how it thinks.
        for options in [
            json!({}),
            json!({"enable_thinking": false}),
            json!({"preserve_thinking": false}),
            json!({"thinking": false}),
        ] {
            let render = |messages: J, generate: bool| -> Option<Vec<u32>> {
                let mut kwargs = options.clone();
                kwargs["add_generation_prompt"] = json!(generate);
                let case = json!({"messages": messages, "tools": null, "kwargs": kwargs});
                format
                    .render_chat_opts(
                        &enc,
                        affordance::state_from_json(&case, &e["agent"]["special"]),
                        &mut RunCache::new(false),
                        now,
                        false,
                    )
                    .ok()
                    .map(|r| r.ids)
            };
            let system = json!({"role": "system", "content": "Use the available tools to interact with the app."});
            let (first, next) = (
                json!({"role": "user", "content": "Build it."}),
                json!({"role": "user", "content": "Ship it."}),
            );
            for thinking in [None, Some("The user wants it built.")] {
                let mut said = json!({"role": "assistant", "content": "Built."});
                if let Some(t) = thinking {
                    said["reasoning_content"] = json!(t);
                }
                // A format that refuses the turn (thinking on a model with none) is not asked.
                let (Some(before), Some(with), Some(want)) = (
                    render(json!([system, first]), true),
                    render(json!([system, first, said]), false),
                    render(json!([system, first, said, next]), true),
                ) else {
                    continue;
                };
                // What the model generated: the format's writing of the reply, through its stop
                // token. Under an option, a reply the model could not have generated after that
                // prompt (thinking after a prompt that closed it) is not one to log.
                if !with.starts_with(&before) {
                    assert!(
                        options != json!({}),
                        "{model}: the reply is not written after the prompt"
                    );
                    continue;
                }
                let mut reply = with[before.len()..].to_vec();
                if let Some(i) = reply.iter().position(|t| stops.contains(t)) {
                    reply.truncate(i + 1);
                }
                for keep in [false, true] {
                    let app = View::load_model(
                        &root().join("tests/fixtures/log_chat.tsx"),
                        "default",
                        &enc,
                        &model.replacen("__", "/", 1),
                        &{
                            let mut o = options.clone();
                            o["keep_replies"] = json!(keep);
                            o
                        },
                    )
                    .unwrap();
                    let log = json!([{"kind": "input", "content": "Build it."},
                    {"kind": "model", "content": "Built.", "reasoning": thinking, "ids": reply},
                    {"kind": "input", "content": "Ship it."}]);
                    let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
                        unreachable!()
                    };
                    let got = app
                        .render(
                            &enc,
                            std::rc::Rc::new(state.into_data()),
                            &mut RunCache::new(false),
                            now,
                        )
                        .unwrap()
                        .ids;
                    // With `keep_replies` the reply stays as generated: the prompt extends the
                    // last prompt and the reply. Without, it is the publisher's.
                    let what = format!("{model} {options}: thinking {thinking:?}, keep_replies {keep}");
                    if keep {
                        let last: Vec<u32> = before.iter().chain(&reply).copied().collect();
                        assert!(got.starts_with(&last), "{what}");
                    } else {
                        assert_eq!(got, want, "{what}");
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 30, "{checked} checked");
}

/// "A format that prints the date prints the day's date in a long-running agent." A registered
/// Llama 3.2 agent keeps the pieces of its past replies between turns; the next day its prompt
/// is the one a fresh render gives that day, not the day before's.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_kept_prompt_prints_the_days_date_the_next_day() {
    use affordance::runtime::{Command, Input, Instance, InstanceConfig};
    let model = "meta-llama__Llama-3.2-3B-Instruct";
    let name = model.replacen("__", "/", 1);
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let reply = enc.tok.encode("Built.<|eot_id|>", false).unwrap().get_ids().to_vec();
    let dir = std::env::temp_dir().join(format!("aff-kept-date-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    let log = json!([{"kind": "input", "content": "Build it."}, {"kind": "model", "content": "Built.", "ids": reply},
        {"kind": "input", "content": "Ship it."}]);
    std::fs::write(
        &app,
        format!(
            "import {{ ModelContext }} from {:?};\nconst LOG = {log};\nexport default function Main() {{ const [log] = useState(LOG, 'log'); useEvent('ask', async () => {{ await model(); }}); return <ModelContext log={{log}} strategy=\"unrolled\"/>; }}\n",
            root().join("views/lib/model.tsx").to_str().unwrap()
        ),
    )
    .unwrap();
    let view = View::load_model(&app, "Main", &enc, &name, &json!({"keep_replies": true})).unwrap();
    let start_ms = 1_791_000_000_000;
    let mut agent = Instance::new(InstanceConfig {
        context: None,
        retry: Default::default(),
        template: Some(
            affordance::runtime::model::ModelTemplate::new(name.clone(), json!({"keep_replies": true})).unwrap(),
        ),
        id: "a".into(),
        props: json!({}),
        env: Default::default(),
        max_new: 32,
        max_turns: None,
        max_prompt: None,
        start_ms,
        seed: 1,
        machines: vec![],
        model: Some("default".into()),
    })
    .unwrap();
    agent.start(&view, &enc).unwrap();
    let ask = |agent: &mut Instance, clock_ms: i64| -> (u64, Vec<u32>) {
        let commands = agent
            .handle(
                &view,
                &enc,
                Input::Event {
                    name: "ask".into(),
                    payload: json!({}),
                    id: None,
                    clock_ms,
                },
            )
            .unwrap();
        commands
            .iter()
            .find_map(|c| match c {
                Command::Generate { task, ids, .. } => Some((*task, ids.to_vec())),
                _ => None,
            })
            .expect("a model call")
    };
    let fresh = |clock_ms: i64| -> Vec<u32> {
        let now = chrono::DateTime::from_timestamp_millis(clock_ms).unwrap().naive_utc();
        view.render(&enc, Default::default(), &mut RunCache::new(false), now)
            .unwrap()
            .ids
    };
    let day = 86_400_000;
    let (task, first) = ask(&mut agent, start_ms + 1_000);
    assert_eq!(first, fresh(start_ms + 1_000));
    agent
        .handle(
            &view,
            &enc,
            Input::Reply {
                task,
                ids: reply.clone(),
                cut_off: false,
                clock_ms: start_ms + 2_000,
                prompt: None,
                aborted: false,
                server: None,
            },
        )
        .unwrap();
    let (_, next) = ask(&mut agent, start_ms + day);
    assert_ne!(first, next, "the date changed");
    assert_eq!(next, fresh(start_ms + day));
    let _ = std::fs::remove_dir_all(&dir);
}

/// "A tool call's arguments keep the characters they spell." A call whose arguments are a JSON
/// string writing private-use characters as escapes (which the format decodes) prints those
/// characters, and the screen is written once, where it goes.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_calls_escaped_characters_are_printed_as_the_format_prints_them() {
    let model = "deepseek-ai__DeepSeek-V4-Flash";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let app = View::load_model(
        &root().join("tests/fixtures/plain_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        &json!({}),
    )
    .unwrap();
    let arguments = r#"{"command": "0"}"#;
    let call = json!([{"id": "c1", "type": "function", "function": {"name": "shell", "arguments": arguments}}]);
    let log = json!([{"kind": "input", "content": "Run it."}, {"kind": "model", "content": "", "calls": call},
        {"kind": "action", "name": "shell", "tool_call_id": "c1", "result": "done"}]);
    let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
        unreachable!()
    };
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let got = app
        .render(
            &enc,
            std::rc::Rc::new(state.into_data()),
            &mut RunCache::new(false),
            now,
        )
        .unwrap()
        .ids;
    let text = enc.tok.decode(&got, false).unwrap();
    assert!(text.contains("\u{e000}0\u{e001}"), "{text}");
    assert_eq!(text.matches("Answer briefly.").count(), 1, "{text}");
}

/// "A reply is read as thinking exactly when its prompt left the thinking open." Options that
/// close the thinking (or never open it), or open it where the format does not by default, are
/// read from the generation prompt itself.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_starts_in_thinking_exactly_when_its_prompt_left_it_open() {
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    for (model, options, thinks) in [
        ("internlm__Intern-S1", json!({}), true),
        ("internlm__Intern-S1", json!({"enable_thinking": false}), false),
        ("moonshotai__Kimi-K3", json!({}), true),
        ("moonshotai__Kimi-K3", json!({"thinking": false}), false),
        ("deepseek-ai__DeepSeek-V4-Flash", json!({}), false),
        ("deepseek-ai__DeepSeek-V4-Flash", json!({"enable_thinking": true}), true),
        ("Qwen__Qwen3.6-27B", json!({"enable_thinking": false}), false),
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let app = View::load_model(
            &root().join("tests/fixtures/plain_chat.tsx"),
            "default",
            &enc,
            &model.replacen("__", "/", 1),
            &options,
        )
        .unwrap();
        let Value::Map(state) = Value::from_json(&json!({"log": []})) else {
            unreachable!()
        };
        let prompt = app
            .render(
                &enc,
                std::rc::Rc::new(state.into_data()),
                &mut RunCache::new(false),
                now,
            )
            .unwrap();
        let protocol = prompt.spans.iter().find(|s| s.label == "protocol").unwrap();
        assert_eq!(protocol.meta["in_think"], thinks, "{model} {options}");
    }
}

/// "A past reply with an empty thinking is written as the format writes a reply without one." A
/// format with no thinking (Mistral's before tokenizer v13) refuses an empty one; the reply is
/// given without it, as the publisher's client gives it.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_past_reply_with_empty_thinking_is_written_on_a_format_without_thinking() {
    let model = "mistralai__Mistral-Small-3.2-24B-Instruct-2506";
    let index = load(root().join("views/index.json"));
    let e = &index[model];
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let app = View::load_model(
        &root().join("tests/fixtures/log_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        &json!({}),
    )
    .unwrap();
    let log = json!([{"kind": "input", "content": "Hi."}, {"kind": "model", "content": "OK", "reasoning": "", "calls": []},
        {"kind": "input", "content": "Next."}]);
    let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
        unreachable!()
    };
    let got = app
        .render(
            &enc,
            std::rc::Rc::new(state.into_data()),
            &mut RunCache::new(false),
            now,
        )
        .unwrap()
        .ids;
    let format = View::load(
        &root().join("views").join(e["view"].as_str().unwrap()),
        e["entry"].as_str().unwrap(),
        &enc,
    )
    .unwrap();
    let case = json!({"messages": [
        {"role": "system", "content": "Use the available tools to interact with the app."},
        {"role": "user", "content": "Hi."}, {"role": "assistant", "content": "OK"}, {"role": "user", "content": "Next."}],
        "tools": null, "kwargs": {"add_generation_prompt": true}});
    let want = format
        .render_chat_opts(
            &enc,
            affordance::state_from_json(&case, &e["agent"]["special"]),
            &mut RunCache::new(false),
            now,
            false,
        )
        .unwrap()
        .ids;
    assert_eq!(got, want);
}
