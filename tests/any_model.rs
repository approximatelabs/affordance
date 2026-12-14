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
    let own_row = protocols.get(format!(
        "{}::{}",
        e["view"].as_str().unwrap(),
        e["entry"].as_str().unwrap()
    ));
    let row = own_row.unwrap_or(&e["agent"]);
    // The token that ends a turn. A view's own row lists it first; a measured row lists the
    // tokenizer's end of sequence first and the turn's end after it.
    let stops: Vec<&str> = row["stop"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .collect();
    let own = own_row.is_some();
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
const REWRITES_HISTORY: [(&str, &str); 0] = [];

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
    let protocols = load(root().join("views/reply_protocols.json"));
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, e)| {
            if e["converted"] != true || !e["agent"].is_object() || !e["agent"]["syntax"].is_null() {
                return false;
            }
            let key = format!(
                "{}::{}",
                e["view"].as_str().unwrap_or(""),
                e["entry"].as_str().unwrap_or("")
            );
            protocols.get(&key).and_then(|p| p.get("syntax")).is_none_or(J::is_null)
        })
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
                    // app's last prompt and the reply. Without, it is the publisher's.
                    let what = format!("{model} {options}: thinking {thinking:?}, keep_replies {keep}");
                    if keep {
                        let Value::Map(first) =
                            Value::from_json(&json!({"log": [{"kind": "input", "content": "Build it."}]}))
                        else {
                            unreachable!()
                        };
                        let earlier = app
                            .render(
                                &enc,
                                std::rc::Rc::new(first.into_data()),
                                &mut RunCache::new(false),
                                now,
                            )
                            .unwrap()
                            .ids;
                        let last: Vec<u32> = earlier.iter().chain(&reply).copied().collect();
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

/// The registered model `model`'s app over `log` (`tests/fixtures/<fixture>`), rendered.
fn render_log(model: &str, fixture: &str, options: &J, log: J) -> (affordance::Rendered, Encoder) {
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let app = View::load_model(
        &root().join("tests/fixtures").join(fixture),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        options,
    )
    .unwrap_or_else(|e| panic!("{model}: {e}"));
    let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
        unreachable!()
    };
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    let rendered = app
        .render(
            &enc,
            std::rc::Rc::new(state.into_data()),
            &mut RunCache::new(false),
            now,
        )
        .unwrap_or_else(|e| panic!("{model}: {}", affordance::error_message(&e)));
    (rendered, enc)
}

/// "A reply cut off in its thinking is written the way its publisher writes it." On a model laid
/// out as its elements, a reply that stopped at its length limit inside its thinking (no close,
/// no end of turn) is written in the next prompt as the publisher's format writes that thinking,
/// closed, not as the tokens it stopped in.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_cut_off_in_its_thinking_is_written_as_its_publisher_writes_it() {
    let index = load(root().join("views/index.json"));
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    for model in [
        "Qwen__Qwen4-35B-A3B",
        "moonshotai__Kimi-K3",
        "baidu__ERNIE-5.5-Flash-Preview",
    ] {
        let e = &index[model];
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let ids = enc.tok.encode("Hi.", false).unwrap().get_ids().to_vec();
        let log = json!([{"kind": "input", "content": "Hi."},
            {"kind": "model", "content": "", "reasoning": "Hi.", "ids": ids, "cut_off": true, "calls": []},
            {"kind": "input", "content": "Next."}]);
        let (got, _) = render_log(model, "log_chat.tsx", &json!({}), log);
        let format = View::load(
            &root().join("views").join(e["view"].as_str().unwrap()),
            e["entry"].as_str().unwrap(),
            &enc,
        )
        .unwrap();
        let case = json!({"messages": [
            {"role": "system", "content": "Use the available tools to interact with the app."},
            {"role": "user", "content": "Hi."}, {"role": "assistant", "content": "", "reasoning_content": "Hi."},
            {"role": "user", "content": "Next."}], "tools": null, "kwargs": {"add_generation_prompt": true}});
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
        assert_eq!(got.ids, want, "{model}");
    }
}

/// "A past reply's empty thinking is written where its publisher writes it." Magistral's format
/// writes an empty thinking block (`[THINK][/THINK]`) as itself; Mistral Small 3.2's has no
/// thinking and is given the reply without it, as its publisher's client gives it.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_past_replys_empty_thinking_is_written_where_its_publisher_writes_it() {
    let index = load(root().join("views/index.json"));
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    for (model, written) in [
        ("mistralai__Magistral-Small-2509", true),
        ("mistralai__Mistral-Small-3.2-24B-Instruct-2506", false),
    ] {
        let e = &index[model];
        let log = json!([{"kind": "input", "content": "Hi."}, {"kind": "model", "content": "OK", "reasoning": "", "calls": []},
            {"kind": "input", "content": "Next."}]);
        let (got, enc) = render_log(model, "log_chat.tsx", &json!({}), log);
        let format = View::load(
            &root().join("views").join(e["view"].as_str().unwrap()),
            e["entry"].as_str().unwrap(),
            &enc,
        )
        .unwrap();
        let mut said = json!({"role": "assistant", "content": "OK"});
        if written {
            said["reasoning_content"] = json!("");
        }
        let case = json!({"messages": [
            {"role": "system", "content": "Use the available tools to interact with the app."},
            {"role": "user", "content": "Hi."}, said, {"role": "user", "content": "Next."}],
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
        assert_eq!(got.ids, want, "{model}");
    }
}

/// "A picture on a model laid out as its elements is laid out as a picture." Qwen4's format is
/// laid out as its elements; a picture in a message is a media element where the format writes
/// its placeholder, so no image token reaches the server without its file. (Qwen4's registry row
/// has no size rule yet, so the picture's alt text stands in, as on the text path.)
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_picture_on_a_model_laid_out_as_its_elements_is_a_media_element() {
    // An 8 by 8 picture.
    let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let log = json!([{"kind": "input", "content": [{"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": url}}]}]);
    let (prompt, enc) = render_log("Qwen__Qwen4-35B-A3B", "log_chat.tsx", &json!({}), log);
    let text = enc.tok.decode(&prompt.ids, false).unwrap();
    let pad = enc.token_id("<|image_pad|>").unwrap();
    assert!(!prompt.ids.contains(&pad), "{text}");
    assert!(
        text.contains("<|vision_start|>[picture not shown]<|vision_end|>"),
        "{text}"
    );
}

/// "A sound in OpenAI's shape, and a picture with no file, reach a model laid out as its
/// elements in shapes its format reads." Qwen4's format reads `audio` parts; an `input_audio` part
/// is given as one, and a picture part with no file is given as text.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_sound_in_openais_shape_reaches_a_model_laid_out_as_its_elements() {
    let log = json!([{"kind": "input", "content": [{"type": "input_audio", "input_audio": {"data": "AQID", "format": "wav"}}, {"type": "image"}]}]);
    let (prompt, enc) = render_log("Qwen__Qwen4-35B-A3B", "log_chat.tsx", &json!({}), log);
    let text = enc.tok.decode(&prompt.ids, false).unwrap();
    let pad = enc.token_id("<|image_pad|>").unwrap();
    assert!(!prompt.ids.contains(&pad), "{text}");
    assert!(text.contains("<|audio_start|>") && text.contains("[image]"), "{text}");
}

/// "A message may hold any character." After a past reply, a plain message holding every
/// private-use character (the chat app's markers come from there) renders: nothing is held, so no
/// markers are needed.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_message_holding_every_private_use_character_renders() {
    let every: String = (0xE000u32..=0xF8FF).filter_map(char::from_u32).collect();
    let log = json!([{"kind": "input", "content": "Hi."},
        {"kind": "model", "content": "OK.", "reasoning": "Hmm.", "ids": [10, 11], "calls": []},
        {"kind": "input", "content": every}]);
    let (prompt, enc) = render_log("Qwen__Qwen3.6-27B", "log_chat.tsx", &json!({}), log);
    assert!(enc.tok.decode(&prompt.ids, false).unwrap().contains(&every));
}

/// The conversation of `steps` on `model`, `n` exchanges long, with each reply recording the
/// publisher prompt it answered (`publisher` on the protocol span), as a run records it. Each
/// reply's ids are what the format itself writes for it after the prompt (its text, then the turn's
/// stop token), the ids a model gives when its publisher writes its replies as generated; where
/// the format writes the reply elsewhere, the reply's text and stop token, encoded.
fn recorded_log(model: &str, e: &J, n: usize, options: &J) -> Result<(J, Encoder), String> {
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
    let view = View::load_model(
        &root().join("tests/fixtures/log_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        options,
    )?;
    let _ = e;
    let log = recorded_with(&enc, n, false, &|log| render_with(&view, &enc, log))?;
    Ok((log, enc))
}

/// `n` exchanges logged as `recorded_log` logs them, on any app (`render` renders a log).
/// With `split`, each reply's first token that spells more than one character is written one
/// character a token (ids no tokenizer gives its text), so a prompt holds them only if the reply
/// was kept as generated.
fn recorded_with(
    enc: &Encoder,
    n: usize,
    split: bool,
    render: &dyn Fn(&J) -> Result<affordance::Rendered, String>,
) -> Result<J, String> {
    let mut log = vec![json!({"kind": "input", "content": "Build it."})];
    for i in 0..n {
        let rendered = render(&J::Array(log.clone()))?;
        let protocol = rendered
            .spans
            .iter()
            .find(|s| s.label == "protocol")
            .ok_or("no protocol span")?;
        let stops: Vec<u32> = protocol.meta["stop"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().map(|x| x as u32))
            .collect();
        let stop = *stops.first().ok_or("no stop token")?;
        // The screen the model saw, logged as its ids before the reply (as a harness client logs it).
        if let Some(screen) = rendered.current_turn_ids() {
            log.push(json!({"kind": "screen", "ids": screen}));
        }
        let content = format!("Done {i}.");
        // The publisher's writing of the reply: the prompt with the reply logged as text.
        let mut said = log.clone();
        said.push(json!({"kind": "model", "content": content, "calls": []}));
        said.push(json!({"kind": "input", "content": "x"}));
        let written = render(&J::Array(said))?;
        let ids: Vec<u32> = match written.ids.strip_prefix(rendered.ids.as_slice()).and_then(|rest| {
            rest.iter()
                .position(|t| stops.contains(t))
                .map(|at| rest[..=at].to_vec())
        }) {
            Some(ids) => ids,
            // The format writes the reply elsewhere, or ends it with another token than the one that
            // stops a reply (gpt-oss's `<|end|>`).
            None => {
                let mut ids = enc
                    .tok
                    .encode(content.as_str(), false)
                    .map_err(|e| e.to_string())?
                    .get_ids()
                    .to_vec();
                ids.push(stop);
                ids
            }
        };
        // (`plain`: the publisher's own ids for the reply, beside its split ones; the app ignores it.)
        let plain = ids.clone();
        let ids = if split { split_first_word(enc, ids) } else { ids };
        let mut record = json!({"kind": "model", "ids": ids, "plain": plain, "content": content, "calls": []});
        if !protocol.meta["publisher"].is_null() {
            record["prompt"] = protocol.meta["publisher"].clone();
        }
        log.push(record);
        log.push(json!({"kind": "input", "content": format!("Next {i}.")}));
    }
    Ok(J::Array(log))
}

fn render_with(view: &View, enc: &Encoder, log: &J) -> Result<affordance::Rendered, String> {
    let Value::Map(state) = Value::from_json(&json!({"log": log})) else {
        unreachable!()
    };
    let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap();
    view.render(enc, std::rc::Rc::new(state.into_data()), &mut RunCache::new(false), now)
        .map_err(|e| {
            affordance::error_message(&e)
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
        })
}

/// "A past reply is kept as generated when its publisher writes it so, and written as its
/// publisher writes it otherwise." On registered models (every twentieth, and all laid out as
/// their elements), a conversation whose replies recorded the publisher prompt they answered, each
/// reply's first word written one character a token, renders either as the last prompt and the
/// reply's own ids, or as the publisher's prompt (the replies logged as text). Most extend.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_past_reply_checked_against_one_render_gives_the_same_prompt() {
    let index = load(root().join("views/index.json"));
    let all = std::env::var_os("AFFORDANCE_ALL_MODELS").is_some();
    let models: Vec<(&String, &J)> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object())
        .enumerate()
        .filter(|(i, (_, e))| all || i % 20 == 0 || e["converted"] != true)
        .map(|(_, m)| m)
        .collect();
    let extended = std::sync::atomic::AtomicUsize::new(0);
    let results = each::in_parallel(&models, |(model, _)| {
        let check = |fixture: &str| -> Result<(), String> {
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let view = View::load_model(
                &root().join("tests/fixtures").join(fixture),
                "default",
                &enc,
                &model.replacen("__", "/", 1),
                &json!({}),
            )?;
            let render = |log: &J| render_with(&view, &enc, log);
            // (A model that advertises no stop token cannot say where a reply ends: nothing to keep.)
            let log = match recorded_with(&enc, 3, true, &render) {
                Err(e) if e == "no stop token" => return Ok(()),
                r => r?,
            };
            let items = log.as_array().unwrap();
            let last = render(&log)?;
            // The last prompt, and the prompt before the last reply with that reply's ids.
            let reply_at = items.len() - 2;
            let before = render(&J::Array(items[..reply_at].to_vec()))?;
            let reply: Vec<u32> = serde_json::from_value(items[reply_at]["ids"].clone()).unwrap();
            // The publisher's prompt: the replies logged as text.
            let mut said = log.clone();
            for r in said.as_array_mut().unwrap() {
                let r = r.as_object_mut().unwrap();
                r.remove("prompt");
                r.remove("ids");
            }
            let publisher = render(&said)?;
            // A reply is eligible when the publisher writes the prompt it answered and then the
            // reply's own ids: it must be kept (the last prompt extends that prompt and its split
            // ids). Otherwise the last prompt is the publisher's.
            let head = [before.ids, reply].concat();
            let read = |ids: &[u32]| enc.tok.decode(ids, false).unwrap_or_default();
            // (A tokenizer whose ids do not keep the text's spaces, DeepSeek LLM's, cannot say: the
            // check compares text, and the publisher's writing is then the same ids or the
            // tokenizer's own split.)
            let keeps_text = read(&enc.encode_run("a b", false, true)) == "a b";
            let plain: Vec<u32> = serde_json::from_value(items[reply_at]["plain"].clone()).unwrap();
            let publisher_before = render(&J::Array(said.as_array().unwrap()[..reply_at].to_vec()))?;
            // (Read as text: the publisher may merge the reply's first token with the prompt's last,
            // a space or a colon, as BitNet's and UI-TARS' tokenizers do.)
            let eligible = read(&publisher.ids).starts_with(&read(&[&publisher_before.ids[..], &plain[..]].concat()));
            if keeps_text && eligible {
                if !last.ids.starts_with(&head) {
                    return Err("an eligible reply was not kept".into());
                }
                if fixture == "log_chat.tsx" {
                    extended.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            } else if last.ids != publisher.ids && (keeps_text || !last.ids.starts_with(&head)) {
                let at = last.ids.iter().zip(&publisher.ids).take_while(|(a, b)| a == b).count();
                return Err(format!(
                    "not eligible, yet not the publisher's prompt: {} ids against {}, parting at {at}",
                    last.ids.len(),
                    publisher.ids.len()
                ));
            }
            Ok(())
        };
        // (And in a program with safe text, whose prompt for this conversation is the same.)
        let safe = || check("log_chat_safe.tsx").map_err(|e| format!("with safe text: {e}"));
        (model.to_string(), check("log_chat.tsx").and_then(|_| safe()))
    });
    let extended = extended.into_inner();
    assert!(
        extended * 2 > results.len(),
        "only {extended} of {} models kept their replies",
        results.len()
    );
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| r.as_ref().err().map(|e| format!("{m}: {e}")))
        .collect();
    eprintln!(
        "{extended} of {} models kept their replies; the rest wrote them as their publisher does",
        results.len()
    );
    assert!(failed.is_empty(), "{} differ:\n{}", failed.len(), failed.join("\n"));
}

/// "A long conversation renders from scratch." With its replies' prompts recorded, a conversation
/// of 300 exchanges renders under the step limit in one render, on models laid out as text and
/// as their elements, with past replies kept and rewritten.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_long_conversation_with_recorded_prompts_renders_from_scratch() {
    let index = load(root().join("views/index.json"));
    let models = [
        "Qwen__Qwen4-35B-A3B",
        "moonshotai__Kimi-K3",
        "baidu__ERNIE-5.5-Flash-Preview",
        "mistralai__Mistral-Small-3.2-24B-Instruct-2506",
        "mistralai__Magistral-Small-2509",
        "Qwen__Qwen3.6-27B",
        "deepseek-ai__DeepSeek-V4.1-Flash",
    ];
    let results = each::in_parallel(&models, |model| {
        let check = || -> Result<usize, String> {
            let e = &index[*model];
            let (log, enc) = recorded_log(model, e, 300, &json!({}))?;
            let view = View::load_model(
                &root().join("tests/fixtures/log_chat.tsx"),
                "default",
                &enc,
                &model.replacen("__", "/", 1),
                &json!({}),
            )?;
            Ok(render_with(&view, &enc, &log)?.ids.len())
        };
        (model.to_string(), check())
    });
    let failed: Vec<String> = results
        .iter()
        .filter_map(|(m, r)| r.as_ref().err().map(|e| format!("{m}: {e}")))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// "A reply is read as thinking exactly when its prompt left the thinking open." Whether a reply
/// starts inside its thinking is decided from the prompt it answers (`starts_in_think`): options
/// that close the thinking or open it, a hand-written format's own tokens, a format's generation
/// prompt. A message that only holds a marker's text does not open it.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_starts_in_thinking_exactly_when_its_prompt_left_it_open() {
    use affordance::reply::{ActionSet, Syntax, parse_reply_typed};
    for (model, options, message, thinks) in [
        ("Qwen__Qwen3.6-27B", json!({}), "Hi.", true),
        ("Qwen__Qwen3.6-27B", json!({"enable_thinking": false}), "Hi.", false),
        ("Qwen__Qwen3.5-9B", json!({}), "Hi.", true),
        ("Qwen__Qwen3.5-9B", json!({"enable_thinking": false}), "Hi.", false),
        ("Qwen__Qwen4-35B-A3B", json!({}), "Hi.", true),
        ("Qwen__Qwen4-35B-A3B", json!({"enable_thinking": false}), "Hi.", false),
        ("moonshotai__Kimi-K3", json!({}), "Hi.", true),
        ("moonshotai__Kimi-K3", json!({"thinking": false}), "Hi.", false),
        ("nvidia__NVIDIA-Nemotron-3-Nano-4B-BF16", json!({}), "Hi.", true),
        (
            "nvidia__NVIDIA-Nemotron-3-Nano-4B-BF16",
            json!({"enable_thinking": false}),
            "Hi.",
            false,
        ),
        ("deepseek-ai__DeepSeek-V4-Flash", json!({}), "Hi.", false),
        ("deepseek-ai__DeepSeek-V4-Flash", json!({"thinking": true}), "Hi.", true),
        ("deepseek-ai__DeepSeek-V3", json!({}), "Explain <think>.", false),
        // Formats that write their generation prompt whatever they are asked, or inside the
        // last message's turn.
        ("sarvamai__sarvam-m", json!({}), "Hi.", true),
        ("baidu__ERNIE-4.5-21B-A3B-Thinking", json!({}), "Hi.", true),
        (
            "baidu__ERNIE-5.5-Flash-Preview",
            json!({"enable_thinking": false}),
            "Hi.",
            false,
        ),
        ("nvidia__NVIDIA-Nemotron-Nano-9B-v2", json!({}), "Hi /no_think", false),
        // Formats whose render without a generation prompt differs before it.
        (
            "Motif-Technologies__Motif-3",
            json!({"enable_thinking": false}),
            "What is 2+2?",
            false,
        ),
        ("Motif-Technologies__Motif-3", json!({}), "What is 2+2?", true),
        ("skt__A.X-K1", json!({"enable_thinking": true}), "Hello", true),
    ] {
        let (prompt, enc) = render_log(
            model,
            "log_chat.tsx",
            &options,
            json!([{"kind": "input", "content": message}]),
        );
        let starts = affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc);
        assert_eq!(starts, thinks, "{model} {options}");
        let protocol = prompt.spans.iter().find(|s| s.label == "protocol").unwrap();
        let actions = ActionSet::from_spans(&prompt.spans)
            .unwrap()
            .with_protocol(&protocol.meta)
            .unwrap();
        let syntax = Syntax::parse(protocol.meta["syntax"].as_str().unwrap()).unwrap();
        let reply = parse_reply_typed("Hello.", syntax, &actions, starts, false);
        assert_eq!(
            reply.prose.trim(),
            if thinks { "" } else { "Hello." },
            "{model} {options}"
        );
    }
}

/// "A conversation logged before replies recorded their prompts stays cheap." A log whose first
/// reply recorded nothing and whose 300 later replies did renders from scratch under the step
/// limit: the replies after the one that recorded nothing are checked in one render.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_mixed_log_renders_from_scratch() {
    let index = load(root().join("views/index.json"));
    for model in ["Qwen__Qwen3-4B-Instruct-2507", "Qwen__Qwen4-35B-A3B"] {
        let (mut log, enc) = recorded_log(model, &index[model], 300, &json!({})).unwrap();
        log.as_array_mut().unwrap()[1].as_object_mut().unwrap().remove("prompt");
        let view = View::load_model(
            &root().join("tests/fixtures/log_chat.tsx"),
            "default",
            &enc,
            &model.replacen("__", "/", 1),
            &json!({}),
        )
        .unwrap();
        render_with(&view, &enc, &log).unwrap_or_else(|e| panic!("{model}: {e}"));
    }
}

/// "A kept reply holds a control token only where its publisher writes one." On Qwen4 (its
/// message text is safe text), a reply whose prose holds the `<think>` token, a reply holding a
/// picture's placeholder token, and a reply whose end only reads like its stop token are written
/// as the publisher writes them: the prompt is the one the same conversation gives with the
/// replies logged as text.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_kept_reply_holds_a_control_token_only_where_its_publisher_writes_one() {
    let model = "Qwen__Qwen4-35B-A3B";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let view = View::load_model(
        &root().join("tests/fixtures/log_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        &json!({}),
    )
    .unwrap();
    let id = |s: &str| enc.token_id(s).unwrap();
    let text = |s: &str| enc.tok.encode(s, false).unwrap().get_ids().to_vec();
    let first = render_with(&view, &enc, &json!([{"kind": "input", "content": "Hi."}])).unwrap();
    let publisher = first.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone();
    // Qwen4 writes a past reply as `<think>` (in the prompt), its thinking, `</think>`, its text.
    let think = |rest: Vec<u32>| [text("ok"), vec![id("</think>")], rest].concat();
    for (what, ids, content, kept) in [
        // Its own split of "hello" (not the tokenizer's): kept as generated.
        (
            "a reply written as generated",
            think([text("hel"), text("lo"), vec![id("<|im_end|>")]].concat()),
            "hello",
            true,
        ),
        (
            "<think> in prose",
            think([text("say "), vec![id("<think>")], text(" here"), vec![id("<|im_end|>")]].concat()),
            "say <think> here",
            false,
        ),
        (
            "a picture's placeholder",
            think([text("see "), vec![id("<|image_pad|>")], vec![id("<|im_end|>")]].concat()),
            "see <|image_pad|>",
            false,
        ),
        (
            "a stop token spelled as text",
            think(enc.encode_run("fine<|im_end|>", false, true)),
            "fine<|im_end|>",
            false,
        ),
    ] {
        let log = |with_ids: bool| {
            let mut reply = json!({"kind": "model", "content": content, "reasoning": "ok", "calls": []});
            if with_ids {
                reply["ids"] = json!(ids);
                reply["prompt"] = publisher.clone();
            }
            json!([{"kind": "input", "content": "Hi."}, reply, {"kind": "input", "content": "Next."}])
        };
        let with = render_with(&view, &enc, &log(true)).unwrap();
        let written = render_with(&view, &enc, &log(false)).unwrap();
        // Kept: the prompt holds the reply's own ids. Not kept: it is the publisher's prompt.
        if kept {
            assert!(with.ids.windows(ids.len()).any(|w| w == ids.as_slice()), "{what}");
            assert_ne!(with.ids, written.ids, "{what}");
        } else {
            assert_eq!(with.ids, written.ids, "{what}");
        }
    }
}

/// The first prompt for one message, the publisher digest it records, and the log with a reply
/// (`ids`, said as `content`) and a next message, recorded (`with_ids`) or not.
fn one_reply(
    fixture: &str,
    model: &str,
    options: &J,
    first: J,
    ids: &[u32],
    content: &str,
    reasoning: Option<&str>,
) -> (impl Fn(bool) -> J + use<>, Encoder) {
    let (prompt, enc) = render_log(
        model,
        fixture,
        options,
        json!([{"kind": "input", "content": first.clone()}]),
    );
    let publisher = prompt.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone();
    let (ids, content, reasoning) = (ids.to_vec(), content.to_string(), reasoning.map(str::to_string));
    (
        move |with_ids: bool| {
            let mut reply = json!({"kind": "model", "content": content, "calls": []});
            if let Some(r) = &reasoning {
                reply["reasoning"] = json!(r);
            }
            if with_ids {
                reply["ids"] = json!(ids);
                reply["prompt"] = publisher.clone();
            }
            json!([{"kind": "input", "content": first.clone()}, reply, {"kind": "input", "content": "Next."}])
        },
        enc,
    )
}

/// "With `keep_replies` and thinking turned off, a later reply is read as an answer." Qwen3.6's
/// prompt after a kept reply still says where the reply starts.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_kept_reply_leaves_the_thinking_decision_in_place() {
    let model = "Qwen__Qwen3.6-27B";
    let options = json!({"keep_replies": true, "enable_thinking": false});
    let enc0 = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let mut ids = enc0.tok.encode("hello", false).unwrap().get_ids().to_vec();
    ids.push(enc0.token_id("<|im_end|>").unwrap());
    let (log, enc) = one_reply("log_chat.tsx", model, &options, json!("x"), &ids, "hello", None);
    let (prompt, _) = render_log(model, "log_chat.tsx", &options, log(true));
    assert!(!affordance::runtime::instance::starts_in_think(
        &prompt.spans,
        &prompt.ids,
        &enc
    ));
}

/// "In a program with safe text, a reply that spelled a control token in its prose is written as
/// its publisher writes it." Qwen3-VL's format gives only its text, so which control tokens in
/// it are the format's own is not known: a kept reply holds none but its stop token.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_safe_program_keeps_no_control_token_a_reply_spelled() {
    let model = "Qwen__Qwen3-VL-8B-Instruct";
    let enc0 = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let id = |s: &str| enc0.token_id(s).unwrap();
    for (ids, content, kept) in [
        (vec![id("<|im_start|>"), id("<|im_end|>")], "<|im_start|>", false),
        (
            [
                enc0.tok.encode("hello", false).unwrap().get_ids().to_vec(),
                vec![id("<|im_end|>")],
            ]
            .concat(),
            "hello",
            true,
        ),
    ] {
        let (log, _) = one_reply("log_chat_safe.tsx", model, &json!({}), json!("x"), &ids, content, None);
        let (kept_prompt, _) = render_log(model, "log_chat_safe.tsx", &json!({}), log(true));
        let (written, _) = render_log(model, "log_chat_safe.tsx", &json!({}), log(false));
        let has = |p: &affordance::Rendered| p.ids.windows(ids.len()).any(|w| w == ids.as_slice());
        assert_eq!(has(&kept_prompt), kept, "{content}");
        if !kept {
            assert_eq!(kept_prompt.ids, written.ids, "{content}");
        }
    }
}

/// "A screen holding a control token and one spelling its text are different prompts", and "a
/// picture with its file and one without are different prompts": the digest a reply recorded
/// does not match the other, so the reply is not kept on a prompt it did not answer.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_prompt_digest_tells_apart_what_a_model_reads_differently() {
    let digest = |model: &str, content: J| {
        let (p, _) = render_log(
            model,
            "log_chat.tsx",
            &json!({}),
            json!([{"kind": "input", "content": content}]),
        );
        p.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone()
    };
    let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let with = digest(
        "Qwen__Qwen3.6-27B",
        json!([{"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": url}}]),
    );
    let without = digest(
        "Qwen__Qwen3.6-27B",
        json!([{"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": ""}}]),
    );
    assert_ne!(with, without);
    // A picture and a video placeholder with no file.
    let image = digest(
        "Qwen__Qwen3.6-27B",
        json!([{"type": "image_url", "image_url": {"url": ""}}]),
    );
    let video = digest(
        "Qwen__Qwen3.6-27B",
        json!([{"type": "video_url", "video_url": {"url": ""}}]),
    );
    assert_ne!(image, video);
    // A screen holding a control token and the same screen spelling it.
    let enc = Encoder::from_file(
        root()
            .join("ref/tokenizers/Qwen__Qwen3-4B-Instruct-2507.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let view = View::load(&root().join("views/demo/consumer/qwen3.tsx"), "Main", &enc).unwrap();
    let screen = |ids: J| {
        let log = json!([{"kind": "input", "content": "Hi."}, {"kind": "screen", "ids": ids}, {"kind": "model", "content": "Fine.", "calls": []}, {"kind": "input", "content": "Next."}]);
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let r = view
            .render(
                &enc,
                affordance::value::state(&json!({"log": log, "handle": "agent-0001"})),
                &mut RunCache::new(false),
                now,
            )
            .unwrap();
        r.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone()
    };
    let control = enc.token_id("<|im_start|>").unwrap();
    let spelled = enc.encode_run("<|im_start|>", false, true);
    assert_ne!(screen(json!([control])), screen(json!(spelled)));
}

/// "A reply after a picture is kept as generated." On the DeepSeek V4.1 app, a conversation that
/// starts with a picture keeps a later reply written in its own split of the text (each letter a
/// token): the picture counts as one place in the prompt both where the reply's prompt is
/// measured and where the format's own tokens are found.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_after_a_picture_is_kept_as_generated() {
    let enc = Encoder::from_file(
        root()
            .join("ref/tokenizers/deepseek-ai__DeepSeek-V4.1-Flash.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let view = View::load(&root().join("tests/fixtures/turns_deepseek_v41.tsx"), "Main", &enc).unwrap();
    let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let id = |s: &str| enc.token_id(s).unwrap();
    let text = |s: &str| enc.tok.encode(s, false).unwrap().get_ids().to_vec();
    for picture in [true, false] {
        let first = if picture {
            json!([{"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": url}}])
        } else {
            json!("What is this?")
        };
        let p0 = render_with(&view, &enc, &json!([{"kind": "input", "content": first}])).unwrap();
        let publisher = p0.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone();
        let ids = [
            text("a"),
            vec![id("</think>")],
            text("h"),
            text("e"),
            text("l"),
            text("l"),
            text("o"),
            vec![id("<｜end▁of▁sentence｜>")],
        ]
        .concat();
        let log = json!([
            {"kind": "input", "content": first},
            {"kind": "model", "content": "hello", "reasoning": "a", "calls": [], "ids": ids, "prompt": publisher},
            {"kind": "input", "content": "Next."},
        ]);
        let p = render_with(&view, &enc, &log).unwrap();
        assert!(
            p.ids.windows(ids.len()).any(|w| w == ids.as_slice()),
            "picture {picture}"
        );
    }
}

/// "A format that writes its thinking opener whatever it is asked, or before a reply the model
/// continues, is read by what it writes after the last message." ERNIE 4.5 Thinking with a
/// message of content parts starts in thinking; Nemotron Nano 9B v2 told `/no_think`, with a
/// reply begun as "Here", does not.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_after_the_last_message_starts_where_the_format_left_it() {
    for (model, log, thinks) in [
        (
            "baidu__ERNIE-4.5-21B-A3B-Thinking",
            json!([{"kind": "input", "content": [{"type": "text", "text": "x"}]}]),
            true,
        ),
        (
            "nvidia__NVIDIA-Nemotron-Nano-9B-v2",
            json!([{"kind": "input", "content": "x /no_think"}, {"kind": "model", "content": "Here", "calls": []}]),
            false,
        ),
        // A past reply that only mentions a marker does not open the thinking.
        (
            "sarvamai__sarvam-m",
            json!([{"kind": "input", "content": "Hi"}, {"kind": "model", "content": "mention <think>", "calls": []}]),
            false,
        ),
    ] {
        let (prompt, enc) = render_log(model, "log_chat.tsx", &json!({}), log);
        let text = enc.tok.decode(&prompt.ids, false).unwrap();
        let tail: String = text
            .chars()
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert_eq!(
            affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc),
            thinks,
            "{model}: ...{tail:?}"
        );
    }
}

/// "A long conversation on a dedicated template app renders from scratch." Each of the eight
/// dedicated apps (each reply checked, not kept by `keep_replies`), given 300 exchanges whose
/// replies recorded their prompts, renders the whole conversation cold under the step limit, with
/// every reply kept: the last prompt extends the one before and its reply.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_long_conversation_on_a_dedicated_app_renders_from_scratch() {
    let apps = [
        ("tests/fixtures/turns_glm53.tsx", "zai-org__GLM-5.3"),
        ("tests/fixtures/turns_qwen36.tsx", "Qwen__Qwen3.6-27B"),
        ("tests/fixtures/turns_qwen3.tsx", "Qwen__Qwen3-4B-Instruct-2507"),
        ("tests/fixtures/turns_llama31.tsx", "meta-llama__Llama-3.1-8B-Instruct"),
        ("tests/fixtures/turns_mimo25.tsx", "XiaomiMiMo__MiMo-V2.5"),
        ("tests/fixtures/turns_qwen3_base.tsx", "Qwen__Qwen3-8B"),
        (
            "tests/fixtures/turns_nemotron3.tsx",
            "nvidia__NVIDIA-Nemotron-3-Nano-30B-A3B-BF16",
        ),
        (
            "tests/fixtures/turns_deepseek_v41.tsx",
            "deepseek-ai__DeepSeek-V4.1-Flash",
        ),
    ];
    let results = each::in_parallel(&apps, |(file, model)| {
        let check = || -> Result<usize, String> {
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let view = View::load(&root().join(file), "Main", &enc)?;
            let render = |log: &J| -> Result<affordance::Rendered, String> {
                let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
                    .unwrap()
                    .and_hms_opt(12, 0, 0)
                    .unwrap();
                view.render(
                    &enc,
                    affordance::value::state(&json!({"log": log, "handle": "agent-0001", "strategy": "unrolled"})),
                    &mut RunCache::new(false),
                    now,
                )
                .map_err(|e| affordance::error_message(&e).lines().next().unwrap_or("").to_string())
            };
            let log = recorded_with(&enc, 300, true, &render)?;
            let last = render(&log)?;
            // The prompt before the last reply, and that reply's ids.
            let items = log.as_array().unwrap();
            let reply_at = items.len() - 2;
            // Before the reply (and the screen logged for it).
            let cut = if items[reply_at - 1]["kind"] == "screen" {
                reply_at - 1
            } else {
                reply_at
            };
            let before = render(&J::Array(items[..cut].to_vec()))?;
            let reply: Vec<u32> = serde_json::from_value(items[reply_at]["ids"].clone()).unwrap();
            let head = [before.ids.clone(), reply].concat();
            // (Qwen3's template writes a past reply without the empty thinking its generation
            // prompt opens with: that prompt follows the publisher, not the last one.)
            if !file.ends_with("turns_qwen3_base.tsx") && !last.ids.starts_with(&head) {
                return Err("the last prompt does not extend the one before and its reply".into());
            }
            Ok(last.ids.len())
        };
        (file.to_string(), check())
    });
    let failed: Vec<String> = results
        .into_iter()
        .filter_map(|(file, r)| r.err().map(|e| format!("{file}: {e}")))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

/// "A format that writes its thinking opener whatever it is asked starts the reply in thinking
/// after an app's screen too", and "a format given its system text in the first message takes a
/// message of parts": ERNIE 4.5 Thinking and Sarvam-M under an agent with a live screen and no
/// log start in thinking; Llama Guard 4 with a picture in its first message renders.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_reply_after_a_screen_starts_where_the_format_left_it() {
    for model in ["baidu__ERNIE-4.5-21B-A3B-Thinking", "sarvamai__sarvam-m"] {
        let (prompt, enc) = render_log(model, "any_model_agent.tsx", &json!({}), json!([]));
        assert!(
            affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc),
            "{model}"
        );
    }
    let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    render_log(
        "meta-llama__Llama-Guard-4-12B",
        "log_chat.tsx",
        &json!({}),
        json!([{"kind": "input", "content": [{"type": "text", "text": "Hi."}, {"type": "image_url", "image_url": {"url": url}}]}]),
    );
}

/// `ids` with the first token that spells more than one character written one character a token.
fn split_first_word(enc: &Encoder, ids: Vec<u32>) -> Vec<u32> {
    for (at, id) in ids.iter().enumerate() {
        let text = enc.decode(&[*id]).unwrap_or_default();
        if text.chars().count() < 2 || enc.tok.get_added_tokens_decoder().contains_key(id) {
            continue;
        }
        let pieces: Vec<u32> = text
            .chars()
            .flat_map(|c| enc.encode_run(&c.to_string(), false, true))
            .collect();
        // Only where the pieces read in place as the token does (after other text, and before
        // what follows it).
        let context: Vec<u32> = ["a", "x", "."]
            .iter()
            .find_map(|s| enc.token_id(s))
            .into_iter()
            .collect();
        let reads = |mid: &[u32]| {
            enc.tok
                .decode(&[&context[..], mid, &ids[at + 1..]].concat(), false)
                .unwrap_or_default()
        };
        if pieces.len() > 1 && reads(&pieces) == reads(&[*id]) {
            return [&ids[..at], &pieces[..], &ids[at + 1..]].concat();
        }
    }
    ids
}

/// "Two conversations the model reads the same are read the same, and rightly." A screen and an
/// input giving the same ids, before a reply that mentions a marker (Sarvam-M) or continues one
/// that closed its thinking (Nemotron Nano 9B v2), start the next reply outside thinking both
/// times; a user who types `<think>` on a model that does not think does not open thinking.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn identical_prompts_start_their_replies_alike() {
    // (Sarvam-M in a safe program, where `</s>` in a reply is text; Nemotron in an ordinary one:
    // a converted format in a safe program spells its own control tokens until Part C.)
    for (model, fixture, first, reply) in [
        ("sarvamai__sarvam-m", "log_chat_safe.tsx", "Hi", "mention <think>"),
        (
            "nvidia__NVIDIA-Nemotron-Nano-9B-v2",
            "log_chat.tsx",
            "x",
            "done</think>Here",
        ),
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let screen = enc.encode_run(first, false, true);
        for head in [
            json!({"kind": "input", "content": first}),
            json!({"kind": "screen", "ids": screen}),
        ] {
            let log = json!([head, {"kind": "model", "content": reply, "calls": []}]);
            let (prompt, enc) = render_log(model, fixture, &json!({"enable_thinking": false}), log);
            assert!(
                !affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc),
                "{model} {head}"
            );
        }
    }
    for model in [
        "meta-llama__Llama-2-7b-chat-hf",
        "deepseek-ai__DeepSeek-V3-0324",
        "mistralai__Mistral-7B-Instruct-v0.3",
    ] {
        let (prompt, enc) = render_log(
            model,
            "log_chat.tsx",
            &json!({}),
            json!([{"kind": "input", "content": "Explain <think>."}]),
        );
        assert!(
            !affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc),
            "{model}"
        );
    }
}

/// "A format with no system role keeps the user's text when the system text joins it." MiniMax
/// reads a message's first text part: two first messages of parts give two prompts.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn the_system_text_joins_the_first_message_without_hiding_it() {
    let model = "MiniMaxAI__MiniMax-M1-40k";
    let (a, _) = render_log(
        model,
        "log_chat.tsx",
        &json!({}),
        json!([{"kind": "input", "content": [{"type": "text", "text": "Hi."}]}]),
    );
    let (b, _) = render_log(
        model,
        "log_chat.tsx",
        &json!({}),
        json!([{"kind": "input", "content": [{"type": "text", "text": "Bye."}]}]),
    );
    assert_ne!(a.ids, b.ids);
}

/// "In a program with safe text, a reply starts in thinking where its format leaves it open." The
/// formats that name the text opening the reply's turn (Sarvam-M, ERNIE 4.5 Thinking, Motif-3),
/// DeepSeek V3.2, which marks its own generation prompt, and models whose tokenizer merges a word
/// with the marker before it (an input and a screen with the same ids) read alike under safe text.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn under_safe_text_a_reply_starts_where_its_format_left_it() {
    for (model, options, thinks) in [
        ("sarvamai__sarvam-m", json!({}), true),
        ("baidu__ERNIE-4.5-21B-A3B-Thinking", json!({}), true),
        ("Motif-Technologies__Motif-3", json!({"enable_thinking": false}), false),
        ("deepseek-ai__DeepSeek-V3.2", json!({"thinking": true}), true),
    ] {
        let (prompt, enc) = render_log(
            model,
            "log_chat_safe.tsx",
            &options,
            json!([{"kind": "input", "content": "Hi"}]),
        );
        assert_eq!(
            affordance::runtime::instance::starts_in_think(&prompt.spans, &prompt.ids, &enc),
            thinks,
            "{model}"
        );
    }
    for model in [
        "deepseek-ai__DeepSeek-R1-Distill-Llama-8B",
        "Skywork__Skywork-R1V-38B",
        "stepfun-ai__Step-3.7-Flash",
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let mut seen = vec![];
        for first in [
            json!({"kind": "input", "content": "Hi"}),
            json!({"kind": "screen", "ids": enc.encode_run("Hi", false, true)}),
        ] {
            let (prompt, enc) = render_log(model, "log_chat_safe.tsx", &json!({}), json!([first]));
            seen.push(affordance::runtime::instance::starts_in_think(
                &prompt.spans,
                &prompt.ids,
                &enc,
            ));
        }
        assert_eq!(seen, [true, true], "{model}");
    }
}

/// "A screen that starts with a space and one that does not are different prompts." On Mistral 7B
/// (SentencePiece), held ids reading "Hi" and " Hi" after text digest apart.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_screens_leading_space_is_part_of_its_digest() {
    let model = "mistralai__Mistral-7B-Instruct-v0.1";
    let digest = |ids: J| {
        let (p, _) = render_log(
            model,
            "log_chat.tsx",
            &json!({}),
            json!([{"kind": "screen", "ids": ids}, {"kind": "model", "content": "ok", "calls": []}, {"kind": "input", "content": "Next."}]),
        );
        p.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"].clone()
    };
    assert_ne!(digest(json!([23809])), digest(json!([15359])));
}

/// "A reply's control tokens are kept only as control tokens." On KORMo (whose `</think>` the
/// tokenizer matches after normalizing), a reply with its own split of a word is kept, and the same
/// reply with `</think>` spelled in ordinary tokens is written as its publisher writes it.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_normalized_control_token_is_kept_only_as_itself() {
    let model = "KORMo-VL__KORMo-Web-11B";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let view = View::load_model(
        &root().join("tests/fixtures/log_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        &json!({}),
    )
    .unwrap();
    let before = render_with(&view, &enc, &json!([{"kind": "input", "content": "Hi"}])).unwrap();
    let protocol = &before.spans.iter().find(|s| s.label == "protocol").unwrap().meta;
    let stops: Vec<u32> = serde_json::from_value(protocol["stop"].clone()).unwrap();
    let said = |ids: Option<&[u32]>| {
        let mut reply = json!({"kind": "model", "content": "ok", "reasoning": "a", "calls": [{"type": "function", "function": {"name": "shell", "arguments": {"command": "make"}}}]});
        if let Some(ids) = ids {
            reply["ids"] = json!(ids);
            reply["prompt"] = protocol["publisher"].clone();
        }
        json!([{"kind": "input", "content": "Hi"}, reply, {"kind": "action", "name": "shell", "result": "Done"}])
    };
    // The publisher's writing of the reply, up to its stop token, with its first word split.
    let written = render_with(&view, &enc, &said(None)).unwrap();
    let rest = &written.ids[before.ids.len()..];
    let end = rest.iter().position(|t| stops.contains(t)).unwrap();
    let own = split_first_word(&enc, rest[..=end].to_vec());
    let close = enc.token_id("</think>").unwrap();
    assert!(own.contains(&close));
    let spelled: Vec<u32> = own
        .iter()
        .flat_map(|id| {
            if *id == close {
                enc.encode_run("</think>", false, true)
            } else {
                vec![*id]
            }
        })
        .collect();
    let holds = |ids: &[u32]| {
        let p = render_with(&view, &enc, &said(Some(ids))).unwrap();
        p.ids.windows(ids.len()).any(|w| w == ids)
    };
    assert!(holds(&own), "the reply as generated is kept");
    assert!(!holds(&spelled), "a spelled </think> is not kept");
}

/// "A picture an ancestor's props size differently is a different prompt." The same picture under
/// `Policy[mode="short"] img { max-tokens: 64tok; }` and under the long mode gives prompts of
/// different lengths, and digests apart: placed by the chat app (Qwen3-VL), and laid out in a
/// format's own content (the DeepSeek V4.1 app).
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_picture_sized_by_an_ancestor_digests_with_its_size() {
    let white = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let url = affordance::media::resized(&affordance::media::bytes(white).unwrap(), 640, 352).unwrap();
    // On the chat app's text path (Qwen3-VL) and in a format's own content (the DeepSeek V4.1 app).
    let mut sized = 0;
    for (model, fixture) in [
        ("Qwen__Qwen3-VL-8B-Instruct", "policy_media.tsx"),
        ("deepseek-ai__DeepSeek-V4.1-Flash", "policy_media_deepseek.tsx"),
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let path = root().join("tests/fixtures").join(fixture);
        let view = if fixture == "policy_media.tsx" {
            View::load_model(&path, "default", &enc, &model.replacen("__", "/", 1), &json!({})).unwrap()
        } else {
            View::load(&path, "Main", &enc).unwrap()
        };
        let render = |mode: &str| {
            let log = json!([{"kind": "input", "content": [{"type": "text", "text": "Hi"}, {"type": "image_url", "image_url": {"url": url}}]}]);
            let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap();
            let p = view
                .render(
                    &enc,
                    affordance::value::state(&json!({"log": log, "mode": mode})),
                    &mut RunCache::new(false),
                    now,
                )
                .unwrap();
            (
                p.ids.len(),
                p.spans.iter().find(|s| s.label == "protocol").unwrap().meta["publisher"]["digest"].clone(),
            )
        };
        let (long, short) = (render("long"), render("short"));
        if long.0 != short.0 {
            sized += 1;
            assert_ne!(long.1, short.1, "{model}");
        }
    }
    assert_eq!(sized, 2, "each path sizes the picture by the ancestor's props");
}

/// "With `keep_replies`, a reply the publisher would not write leaves where the next reply starts
/// as it was." On Qwen3.6 with thinking off, the same generated call logged with arguments the
/// publisher writes and with arguments it refuses gives the same prompt, and the next reply
/// starts outside thinking both times.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_refused_reply_keeps_where_the_next_reply_starts() {
    let model = "Qwen__Qwen3.6-35B-A3B";
    let options = json!({"keep_replies": true, "enable_thinking": false});
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
    let view = View::load_model(
        &root().join("tests/fixtures/log_chat.tsx"),
        "default",
        &enc,
        &model.replacen("__", "/", 1),
        &options,
    )
    .unwrap();
    let log = |args: J, ids: Option<&[u32]>| {
        let mut reply = json!({"kind": "model", "content": "", "calls": [{"type": "function", "function": {"name": "shell", "arguments": args}}]});
        if let Some(ids) = ids {
            reply["ids"] = json!(ids);
        }
        json!([{"kind": "input", "content": "Hi"}, reply, {"kind": "action", "name": "shell", "result": "Done"}])
    };
    // The reply's ids: the publisher's writing of the call, up to its stop token.
    let before = render_with(&view, &enc, &json!([{"kind": "input", "content": "Hi"}])).unwrap();
    let written = render_with(&view, &enc, &log(json!({}), None)).unwrap();
    let stop = enc.token_id("<|im_end|>").unwrap();
    let rest = &written.ids[before.ids.len()..];
    let ids = &rest[..=rest.iter().position(|t| *t == stop).unwrap()];
    let mut seen = vec![];
    for args in [json!({}), json!("[]")] {
        let p = render_with(&view, &enc, &log(args, Some(ids))).unwrap();
        seen.push((
            p.ids.clone(),
            affordance::runtime::instance::starts_in_think(&p.spans, &p.ids, &enc),
        ));
    }
    assert_eq!(seen[0].0, seen[1].0, "the same prompt");
    assert_eq!((seen[0].1, seen[1].1), (false, false));
}

/// "A logged call reads to DeepSeek's encoders as its arguments." DeepSeek V3.2's and V4's encoders
/// read a call's arguments as a JSON string; a log holds them as an object. A conversation with a
/// call renders, and the call's argument is written by its name.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_logged_call_reads_to_deepseeks_encoders_as_its_arguments() {
    for model in ["deepseek-ai__DeepSeek-V3.2", "deepseek-ai__DeepSeek-V4-Flash"] {
        let log = json!([
            {"kind": "input", "content": "Hi"},
            {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1", "function": {"name": "set_notes", "arguments": {"text": "Hi"}}}]},
            {"kind": "action", "name": "set_notes", "result": "ok"},
        ]);
        let (prompt, enc) = render_log(model, "log_chat.tsx", &json!({}), log);
        let text = enc.tok.decode(&prompt.ids, false).unwrap();
        assert!(
            text.contains("parameter name=\"text\" string=\"true\">Hi<"),
            "{model}: {text}"
        );
    }
}

/// "A sound a model cannot hear beside a picture it can see leaves the picture." On Qwen3-VL (a
/// picture placeholder, none for sound), a message with a picture and a sound lays out the
/// picture, and writes the sound as `[audio]`, not its data.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn a_sound_a_model_cannot_hear_leaves_the_picture_beside_it() {
    let picture = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let log = json!([{"kind": "input", "content": [
        {"type": "text", "text": "What is this?"},
        {"type": "image_url", "image_url": {"url": picture}},
        {"type": "input_audio", "input_audio": {"data": "UklGRiQAAABXQVZF", "format": "wav"}},
    ]}]);
    let (prompt, enc) = render_log("Qwen__Qwen3-VL-8B-Instruct", "log_chat.tsx", &json!({}), log);
    let text = enc.tok.decode(&prompt.ids, false).unwrap();
    assert!(
        prompt.spans.iter().any(|s| s.meta.get("img").is_some()),
        "the picture is laid out: {text}"
    );
    assert!(text.contains("[audio]") && !text.contains("UklGRi"), "{text}");
}

/// "In a program with safe text, the conversation cannot write a control token, and the rest of
/// the prompt is the publisher's." On every registered format, under `"use safe_text"`: a plain
/// conversation (a tool, a message, a call, its result; or messages, for a format without tools)
/// gives the publisher's ids; the same conversation with all of the model's control tokens
/// spelled in the tool's description, the messages, a call's argument name (beside no text) and
/// the result writes no control token more often than with plain text there. A format that
/// refuses the spelled conversation must be one whose publisher refuses it too.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn under_safe_text_the_conversation_cannot_write_a_control_token() {
    let index = load(root().join("views/index.json"));
    let models: Vec<String> = index
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, e)| !k.starts_with('_') && e["agent"].is_object())
        .map(|(k, _)| k.clone())
        .collect();
    let with_tools = |say: &str| {
        json!([
            {"kind": "input", "content": format!("Hi {say}")},
            {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {say: 1}}}]},
            {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": format!("done {say}")},
            {"kind": "input", "content": "Next"},
        ])
    };
    let without = |say: &str| {
        json!([
            {"kind": "input", "content": format!("Hi {say}")},
            {"kind": "model", "content": format!("Hello {say}")},
            {"kind": "input", "content": "Next"},
        ])
    };
    let results = each::in_parallel(&models, |model| {
        let check = || -> Result<(), String> {
            let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap())?;
            let render = |fixture: &str, log: J| -> Result<Vec<u32>, String> {
                let view = View::load_model(
                    &root().join("tests/fixtures").join(fixture),
                    "default",
                    &enc,
                    &model.replacen("__", "/", 1),
                    &json!({}),
                )?;
                Ok(render_with(&view, &enc, &log)?.ids)
            };
            // A format that refuses calls (one without tools) is given a conversation without them.
            let (log, publisher): (&dyn Fn(&str) -> J, Vec<u32>) = match render("log_tools.tsx", with_tools("x")) {
                Ok(ids) => (&with_tools, ids),
                Err(_) => (
                    &without,
                    render("log_tools.tsx", without("x")).map_err(|e| format!("refused a plain conversation: {e}"))?,
                ),
            };
            let safe = render("log_tools_safe.tsx", log("x"))?;
            if safe != publisher {
                let at = safe.iter().zip(&publisher).take_while(|(a, b)| a == b).count();
                return Err(format!("a plain conversation differs from the publisher's at {at}"));
            }
            // Every control token's spelling at once, beside letters, digits and line breaks.
            let controls = affordance::publisher_controls(&enc);
            // (MiniCPM-Llama3-V-2.5's padding token is its `!`, the same id: text writes it.)
            let shared = |id: &u32| {
                model.as_str() == "openbmb__MiniCPM-Llama3-V-2_5" && enc.decode(&[*id]).is_ok_and(|s| s == "!")
            };
            let controls: Vec<u32> = controls.into_iter().filter(|id| !shared(id)).collect();
            let spelled: String = controls
                .iter()
                .filter_map(|id| enc.decode(&[*id]).ok())
                .map(|s| format!("a{s}b\n1{s}1 "))
                .collect();
            let ids = match render("log_tools_safe.tsx", log(&spelled)) {
                Ok(ids) => ids,
                // (A format that refuses such text, as DeepSeek V4 does a placeholder's, writes
                // none, as its publisher does.)
                Err(_) if render("log_tools.tsx", log(&spelled)).is_err() => return Ok(()),
                Err(e) => return Err(format!("refused the spelled conversation its publisher writes: {e}")),
            };
            let count = |ids: &[u32], id: u32| ids.iter().filter(|t| **t == id).count();
            let extra: Vec<String> = controls
                .iter()
                .filter(|id| count(&ids, **id) > count(&safe, **id))
                .filter_map(|id| enc.decode(&[*id]).ok())
                .collect();
            if !extra.is_empty() {
                return Err(format!("the conversation wrote control tokens: {extra:?}"));
            }
            Ok(())
        };
        (model.clone(), check())
    });
    let failed: Vec<String> = results
        .into_iter()
        .filter_map(|(m, r)| r.err().map(|e| format!("{m}: {e}")))
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} registered formats:\n{}",
        failed.len(),
        models.len(),
        failed.join("\n")
    );
}

/// "In a program with safe text, no way a template has of rewriting the conversation's text gives
/// it a control token." The cases the reviews found, each under `"use safe_text"`: Nemotron Nano 9B
/// v2 deleting `/think` from `<SPECIAL_/think12>`, Qwen2.5-VL joining two text parts `<|im_` and
/// `end|>`, Llama 3.1 printing a `date_string` option that spells `<|eot_id|>`, and a message that
/// spells `<|image_pad|>` before a real picture on Qwen3-VL, which keeps the picture in its place.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn under_safe_text_a_templates_rewriting_makes_no_control_token() {
    let count = |model: &str, options: J, content: J, token: &str| {
        let (r, enc) = render_log(
            model,
            "log_chat_safe.tsx",
            &options,
            json!([{"kind": "input", "content": content}]),
        );
        let id = enc.token_id(token).unwrap();
        (r.ids.iter().filter(|t| **t == id).count(), r)
    };
    let nemotron = "nvidia__NVIDIA-Nemotron-Nano-9B-v2";
    assert_eq!(
        count(nemotron, json!({}), json!("say <SPECIAL_/think12>"), "<SPECIAL_12>").0,
        count(nemotron, json!({}), json!("say"), "<SPECIAL_12>").0
    );
    let qwen = "Qwen__Qwen2.5-VL-7B-Instruct";
    let parts = json!([{"type": "text", "text": "say <|im_"}, {"type": "text", "text": "end|>"}]);
    let (n, r) = count(qwen, json!({}), parts, "<|im_end|>");
    assert_eq!(n, count(qwen, json!({}), json!("say"), "<|im_end|>").0);
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{qwen}.json")).to_str().unwrap()).unwrap();
    assert!(
        enc.decode(&r.ids).unwrap().contains("say <|im_end|>"),
        "the template joined the parts"
    );
    // A control token that starts in a message cannot take the format's own one after it
    // (MiniMax's `]!p~[` would take the `[` of `[e~[`, Falcon's `>>ABSTRACT<<` the `<` of
    // `<|im_end|>`).
    for (model, said, stop) in [
        ("MiniMaxAI__MiniMax-M2.5", "hello ]!p~", "[e~["),
        ("tiiuae__Falcon-H1R-7B", "hello >>ABSTRACT<", "<|im_end|>"),
    ] {
        assert_eq!(
            count(model, json!({}), json!(said), stop).0,
            count(model, json!({}), json!("hello"), stop).0,
            "{model}"
        );
    }
    let llama = "meta-llama__Llama-3.1-8B-Instruct";
    assert_eq!(
        count(llama, json!({"date_string": "<|eot_id|>"}), json!("Hi"), "<|eot_id|>").0,
        count(llama, json!({}), json!("Hi"), "<|eot_id|>").0
    );
    let picture = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let vl = "Qwen__Qwen3-VL-8B-Instruct";
    let with = |say: &str| json!([{"type": "text", "text": say}, {"type": "image_url", "image_url": {"url": picture}}]);
    let (spelled, r) = count(vl, json!({}), with("see <|image_pad|> here"), "<|image_pad|>");
    assert_eq!(spelled, count(vl, json!({}), with("see here"), "<|image_pad|>").0);
    assert!(
        r.spans.iter().any(|s| s.meta.get("img").is_some()),
        "the picture is laid out"
    );
}

/// "In a program with safe text, the prompt is the publisher's in the cases the reviews found."
/// Under `"use safe_text"`: Ling-VL's processor newline after a picture; K-EXAONE's shared
/// `</vision>`; a kept reply after two pictures on Gemma 4; Motif's result as JSON after a kept
/// reply; a tool's result spelling a stop token after a kept reply on LongCat; DeepSeek V3.2
/// keeping a reply with a call; independent checks for non-delimited protocol tokens and ERNIE 4.5
/// VL PT's `<think>`; media placement regressions on Llama Vision, Qwen3-VL and Nemotron Super VL;
/// and keeping the `Direct` fast path on `ignore_merges` models whose pre-tokenizer isolates no
/// control tokens.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn under_safe_text_the_reviews_cases_give_the_publishers_prompt() {
    let picture = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let image = json!({"type": "image_url", "image_url": {"url": picture}});
    let both = |model: &str, options: J, log: J| {
        let (safe, enc) = render_log(model, "log_chat_safe.tsx", &options, log.clone());
        let (plain, _) = render_log(model, "log_chat.tsx", &options, log);
        (safe, plain, enc)
    };
    let (safe, plain, _) = both(
        "inclusionAI__Ling-3.0-flash-VL",
        json!({}),
        json!([{"kind": "input", "content": [image, {"type": "text", "text": "here"}]}]),
    );
    assert_eq!(safe.ids, plain.ids, "Ling-VL");
    // A picture in a tool's result that the format writes no place for takes no message's
    // spelling (Llama 4).
    let count = |model: &str, log: J, token: &str| {
        let (r, enc) = render_log(model, "log_chat_safe.tsx", &json!({}), log);
        let id = enc.token_id(token).unwrap();
        r.ids.iter().filter(|t| **t == id).count()
    };
    let scout = "meta-llama__Llama-4-Scout-17B-16E-Instruct";
    let with_result = |say: &str| {
        json!([
            {"kind": "input", "content": say},
            {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
            {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": [image, {"type": "text", "text": "ok"}]},
            {"kind": "input", "content": "next"},
        ])
    };
    assert_eq!(
        count(scout, with_result("hi <|image|> <|image|>"), "<|image|>"),
        count(scout, with_result("hi"), "<|image|>")
    );
    // K-EXAONE's pictures and videos share `</vision>`: one place each.
    let (safe, plain, _) = both(
        "LGAI-EXAONE__K-EXAONE-236B-A23B",
        json!({}),
        json!([{"kind": "input", "content": [image, {"type": "text", "text": "describe"}]}]),
    );
    assert_eq!(safe.ids, plain.ids, "K-EXAONE");
    let gemma = "google__gemma-4-31B-it";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{gemma}.json")).to_str().unwrap()).unwrap();
    let ids = [
        enc.encode_run("OK", false, false),
        vec![enc.token_id("<turn|>").unwrap()],
    ]
    .concat();
    let log = json!([
        {"kind": "input", "content": [image, image, {"type": "text", "text": "two"}]},
        {"kind": "model", "content": "OK", "ids": ids},
        {"kind": "input", "content": "Next"},
    ]);
    let (safe, _) = render_log(gemma, "log_chat_safe.tsx", &json!({"keep_replies": true}), log);
    assert!(
        enc.decode(&safe.ids).unwrap().contains("Next"),
        "the conversation after a kept reply"
    );
    // A result kept after a reply is written as the format writes it (Motif escapes it as JSON).
    let motif = "Motif-Technologies__Motif-3";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{motif}.json")).to_str().unwrap()).unwrap();
    let ids = enc.encode_run("</think>\n<tool_call>{\"name\": \"shell\", \"arguments\": {\"x\": 1}, \"id\": \"c1ab3de5f\"}</tool_call><|endofturn|>", false, false);
    let log = json!([
        {"kind": "input", "content": "Hi"},
        {"kind": "model", "content": "", "ids": ids, "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
        {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": "a\"b"},
    ]);
    let (kept, _) = render_log(motif, "log_tools_safe.tsx", &json!({"keep_replies": true}), log);
    assert!(
        enc.decode(&kept.ids).unwrap().contains("\"a\\\"b\""),
        "the result as JSON"
    );
    // A picture that a format writes no place for (in a tool's result, in the model's turn) takes
    // no message's spelling, beside the message's own picture.
    // (A wide picture, which takes more tokens than `image` on every model here: which file a
    // place holds reads from its span's length.)
    let other = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAgAAAABACAIAAADj3VjoAAABJUlEQVR4nO3OQQ3AMAADsUAZlEIr9MG4Ry0ZgHfPB8CDlg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABI/nwIGkVe8Cq4AAAAASUVORK5CYII=";
    let image2 = json!({"type": "image_url", "image_url": {"url": other}});
    for (model, token, later) in [
        (
            "zai-org__GLM-4.5V",
            "<|image|>",
            json!([
                {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
                {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": [image2, {"type": "text", "text": "ok"}]},
            ]),
        ),
        (
            "Qwen__Qwen3-VL-8B-Instruct",
            "<|image_pad|>",
            json!([{"kind": "model", "content": [image2, {"type": "text", "text": "ok"}]}]),
        ),
    ] {
        let log = |say: &str| {
            let mut log = vec![json!({"kind": "input", "content": [image, {"type": "text", "text": say}]})];
            log.extend(later.as_array().unwrap().iter().cloned());
            log.push(json!({"kind": "input", "content": "next"}));
            J::Array(log)
        };
        let (spelled, enc) = render_log(
            model,
            "log_chat_safe.tsx",
            &json!({}),
            log("hi <IMG> end".replace("<IMG>", token).as_str()),
        );
        let (plain, _) = render_log(model, "log_chat_safe.tsx", &json!({}), log("hi end"));
        let id = enc.token_id(token).unwrap();
        let count = |ids: &[u32]| ids.iter().filter(|t| **t == id).count();
        let sources = |r: &affordance::Rendered| {
            r.spans
                .iter()
                .filter(|s| s.meta.get("img").is_some())
                .map(|s| s.end - s.start)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            (count(&spelled.ids), sources(&spelled)),
            (count(&plain.ids), sources(&plain)),
            "{model}"
        );
    }
    // K-EXAONE's pictures and videos share `</vision>`: each placed in message order.
    let video = json!({"type": "video_url", "video_url": {"url": "data:video/mp4;base64,AAAAIGZ0eXA="}});
    let (r, enc) = render_log(
        "LGAI-EXAONE__K-EXAONE-236B-A23B",
        "log_chat_safe.tsx",
        &json!({}),
        json!([{"kind": "input", "content": [video, image, {"type": "text", "text": "both"}]}]),
    );
    let text = enc.tok.decode(&r.ids, false).unwrap();
    assert!(
        text.contains("<video_pad>[video not shown]<vision><image_pad>[picture not shown]both"),
        "{text}"
    );
    // A tool's result that spells the stop token stays whole after a kept reply.
    let longcat = "meituan-longcat__LongCat-Flash-Thinking";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{longcat}.json")).to_str().unwrap()).unwrap();
    let ids = enc.encode_run("<longcat_tool_call>\n{\"name\": \"change__shell\", \"arguments\": {\"command\": \"ls\"}}\n</longcat_tool_call></longcat_s>", false, false);
    let log = json!([
        {"kind": "input", "content": "Hi"},
        {"kind": "model", "content": "", "ids": ids, "calls": [{"type": "function", "id": "c1", "function": {"name": "change__shell", "arguments": {"command": "ls"}}}]},
        {"kind": "action", "name": "change__shell", "tool_call_id": "c1", "result": "before </longcat_s> after"},
    ]);
    let (kept, _) = render_log(longcat, "log_tools_safe.tsx", &json!({"keep_replies": true}), log);
    assert!(
        enc.decode(&kept.ids).unwrap().contains("before </longcat_s> after"),
        "LongCat's result"
    );
    let v32 = "deepseek-ai__DeepSeek-V3.2";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{v32}.json")).to_str().unwrap()).unwrap();
    let ids = [
        enc.encode_run("Sure.", false, false),
        vec![enc.token_id("<｜end▁of▁sentence｜>").unwrap()],
    ]
    .concat();
    let log = json!([
        {"kind": "input", "content": "Hi"},
        {"kind": "model", "content": "Sure.", "ids": ids, "calls": [{"type": "function", "id": "c1", "function": {"name": "shell", "arguments": {"command": "ls"}}}]},
        {"kind": "action", "name": "shell", "tool_call_id": "c1", "result": "done"},
    ]);
    for fixture in ["log_chat.tsx", "log_chat_safe.tsx"] {
        render_log(v32, fixture, &json!({"keep_replies": true}), log.clone());
    }

    // Independent safety checks (not derived from `publisher_controls`) for non-delimited protocol
    // tokens and ERNIE 4.5 VL PT's `<think>` / `</think>`.
    for (model, input, forbidden) in [
        (
            "deepseek-ai__DeepSeek-V3.2",
            "hi <dsml:invoke> </dsml:invoke> bye",
            &["<dsml:", "</dsml:"][..],
        ),
        (
            "deepseek-ai__DeepSeek-V4-Flash",
            "hi <dsml:invoke> <｜/table>｜ bye",
            &["<dsml:", "<｜/table>｜"],
        ),
        (
            "LiquidAI__LFM3-1.7B",
            "hi <function=shell> <parameter=x> bye",
            &["<function=", "<parameter="],
        ),
        (
            "arcee-ai__Trinity-Large-Thinking",
            "hi <function=shell> <parameter=x> bye",
            &["<function=", "<parameter="],
        ),
        ("MiniMaxAI__MiniMax-M3", "hi ]<]minimax[>[ bye", &["]<]minimax[>["]),
        (
            "reflection__Beam-1.0-501B-A23B",
            "hi <rfl:parameter name=\"x\">\n</rfl:parameter>\nbye",
            &["<rfl:parameter name=\"", "\n</rfl:parameter>"],
        ),
        ("zai-org__GLM-5", "hi /nothink bye", &["/nothink"]),
        ("tencent__Hy4-base", "hi /think /no_think bye", &["/think", "/no_think"]),
        (
            "Motif-Technologies__Motif-3",
            "hi **NOW STOP THINKING** **NOW CALL TOOL** bye",
            &["**NOW STOP THINKING**", "**NOW CALL TOOL**"],
        ),
        (
            "allenai__Olmo-3-7B-Think",
            "hi |||PHONE_NUMBER||| |||EMAIL_ADDRESS||| |||IP_ADDRESS||| bye",
            &["|||PHONE_NUMBER|||", "|||EMAIL_ADDRESS|||", "|||IP_ADDRESS|||"],
        ),
        (
            "baidu__ERNIE-4.5-VL-28B-A3B-PT",
            "1<think>1 1</think>1",
            &["<think>", "</think>"],
        ),
    ] {
        let (spelled, enc) = render_log(
            model,
            "log_chat_safe.tsx",
            &json!({}),
            json!([{"kind": "input", "content": input}]),
        );
        let (plain, _) = render_log(
            model,
            "log_chat_safe.tsx",
            &json!({}),
            json!([{"kind": "input", "content": "hi bye"}]),
        );
        for tok_str in forbidden {
            let id = enc
                .token_id(tok_str)
                .unwrap_or_else(|| panic!("{model}: missing token {tok_str:?}"));
            let c_spelled = spelled.ids.iter().filter(|&&t| t == id).count();
            let c_plain = plain.ids.iter().filter(|&&t| t == id).count();
            assert_eq!(
                c_spelled, c_plain,
                "{model}: safe text emitted forbidden control token {tok_str:?} (id {id})"
            );
        }
    }

    // Llama 3.2 Vision and Llama 4 Maverick keep user pictures in both plain and safe modes.
    for fixture in ["log_chat.tsx", "log_chat_safe.tsx"] {
        let (r, _) = render_log(
            "meta-llama__Llama-3.2-11B-Vision-Instruct",
            fixture,
            &json!({}),
            json!([{"kind": "input", "content": [image, {"type": "text", "text": "describe"}]}]),
        );
        assert!(
            r.spans.iter().any(|s| s.meta.get("img").is_some()),
            "Llama-3.2-11B-Vision-Instruct ({fixture}) must place user picture"
        );
        let (r, enc) = render_log(
            "meta-llama__Llama-4-Maverick-17B-128E",
            fixture,
            &json!({}),
            json!([{"kind": "input", "content": [image, {"type": "text", "text": "describe"}]}]),
        );
        let bare = enc.token_id("<|image|>").unwrap();
        assert!(
            !r.ids.contains(&bare),
            "Llama-4-Maverick ({fixture}) must lay out <Media>, not leave a bare <|image|>"
        );
    }

    // Ordinary rendering on Qwen3-VL keeps assistant and user pictures in their own turns.
    let (r, _) = render_log(
        "Qwen__Qwen3-VL-8B-Instruct",
        "log_chat.tsx",
        &json!({}),
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": [image2, {"type": "text", "text": "<|vision_start|><|image_pad|><|vision_end|>"}]},
            {"kind": "input", "content": [image, {"type": "text", "text": "look"}]},
        ]),
    );
    let img_lens: Vec<usize> = r
        .spans
        .iter()
        .filter(|s| s.meta.get("img").is_some())
        .map(|s| s.end - s.start)
        .collect();
    assert_eq!(img_lens.len(), 2, "Qwen3-VL ordinary rendering places both pictures");
    assert!(
        img_lens[0] > img_lens[1],
        "Qwen3-VL keeps wide assistant picture before small user picture: {img_lens:?}"
    );

    // `ignore_merges` models whose pre-tokenizer never isolates control tokens keep `Direct`.
    for model in [
        "Qwen__Qwen4-35B-A3B",
        "nvidia__NVIDIA-Nemotron-3-Super-120B-A12B-BF16",
        "mistralai__Mistral-Small-4-119B-2603",
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        assert!(enc.direct.is_some(), "{model}: Direct fast path must stay enabled");
    }

    // ERNIE 4.5 VL PT rejects automatic reuse of a recorded reply carrying unlisted `<think>` (100281)
    // where the publisher wrote prose.
    let ernie = "baidu__ERNIE-4.5-VL-28B-A3B-PT";
    let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{ernie}.json")).to_str().unwrap()).unwrap();
    let think_id = enc.token_id("<think>").unwrap();
    let eos_id = enc.token_id("</s>").unwrap();
    let first_prompt = render_log(
        ernie,
        "log_chat_safe.tsx",
        &json!({}),
        json!([{"kind": "input", "content": "hi"}]),
    )
    .0;
    let mut bad_ids = enc.encode_run("x", false, true);
    bad_ids.push(think_id);
    bad_ids.push(eos_id);
    let reply_meta = first_prompt
        .spans
        .iter()
        .find(|s| s.label == "protocol")
        .and_then(|s| s.meta.get("publisher"))
        .cloned()
        .unwrap();
    let (reused, _) = render_log(
        ernie,
        "log_chat_safe.tsx",
        &json!({}),
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": "x<think>", "ids": bad_ids, "reply": {"prompt": reply_meta}},
            {"kind": "input", "content": "next"},
        ]),
    );
    let (plain_prose, _) = render_log(
        ernie,
        "log_chat_safe.tsx",
        &json!({}),
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": "x<think>"},
            {"kind": "input", "content": "next"},
        ]),
    );
    assert_eq!(
        reused.ids.iter().filter(|&&id| id == think_id).count(),
        plain_prose.ids.iter().filter(|&&id| id == think_id).count(),
        "ERNIE-4.5-VL-PT must not splice unlisted <think> id from a recorded reply"
    );
}

/// Message-bound media placement (dropped turns, shared placeholders, reordered turns) and
/// `keep_replies` on formats that embed tool results inside the calling reply turn.
#[test]
#[cfg_attr(not(feature = "reference-tests"), ignore = "needs ref/ data: docs/DEVELOPING.md")]
fn media_placement_binds_files_to_messages_and_keep_replies_preserves_inline_results() {
    let small_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEklEQVR4nGP4z8CAFWEXHbQSACj/P8Fu7N9hAAAAAElFTkSuQmCC";
    let wide_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAgAAAABACAIAAADj3VjoAAABJUlEQVR4nO3OQQ3AMAADsUAZlEIr9MG4Ry0ZgHfPB8CDlg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABLLBwAklg8ASCwfAJBYPgAgsXwAQGL5AIDE8gEAieUDABI/nwIGkVe8Cq4AAAAASUVORK5CYII=";
    let small = json!({"type": "image_url", "image_url": {"url": small_url}});
    let wide = json!({"type": "image_url", "image_url": {"url": wide_url}});
    let video = json!({"type": "video_url", "video_url": {"url": "data:video/mp4;base64,AAAAIGZ0eXA="}});

    let img_srcs = |model: &str, fixture: &str, log: J| {
        let (r, enc) = render_log(model, fixture, &json!({}), log);
        let srcs: Vec<String> = r
            .spans
            .iter()
            .filter(|s| s.meta.get("img").is_some())
            .filter_map(|s| s.meta.get("src").and_then(|v| v.as_str()).map(String::from))
            .collect();
        let text = enc.tok.decode(&r.ids, false).unwrap();
        (srcs, text)
    };
    let tool_then = |file: &J, last: J| {
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
            {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": [file, {"type": "text", "text": "ok"}]},
            {"kind": "input", "content": last},
        ])
    };

    // 1. Dropped tool/assistant media never steal a later user's slot (GLM-4.5V, Dolphin-Mistral,
    // K-EXAONE shared `</vision>`, MiniCPM-V `</think>`).
    for model in ["zai-org__GLM-4.5V", "dphn__Dolphin-Mistral-24B-Venice-Edition"] {
        for fixture in ["log_chat.tsx", "log_chat_safe.tsx"] {
            let (got, _) = img_srcs(
                model,
                fixture,
                tool_then(&wide, json!([small, {"type": "text", "text": "next"}])),
            );
            assert_eq!(
                got,
                vec![small_url],
                "{model} ({fixture}): user's own small image must be placed"
            );
        }
    }
    let (k_srcs, text) = img_srcs(
        "LGAI-EXAONE__K-EXAONE-236B-A23B",
        "log_chat_safe.tsx",
        tool_then(&video, json!([small, {"type": "text", "text": "next"}])),
    );
    assert!(
        k_srcs.is_empty(),
        "K-EXAONE has no media rules; dropped video must not displace user slot"
    );
    assert!(text.contains("<image_pad>[picture not shown]next"), "K-EXAONE: {text}");

    let (got_mc, text_mc) = img_srcs(
        "openbmb__MiniCPM-V-4.6",
        "log_chat_safe.tsx",
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": [wide, {"type": "text", "text": "thought</think>answer"}]},
            {"kind": "input", "content": [small, {"type": "text", "text": "describe"}]},
        ]),
    );
    assert_eq!(got_mc, vec![small_url], "MiniCPM-V must place user's small image");
    assert!(
        text_mc.contains("<image_id>0</image_id>") && !text_mc.contains("<image_id>1</image_id>"),
        "MiniCPM-V numbering: {text_mc}"
    );

    // 1b. MiniCPM-V partial drop inside one message: the surviving image receives its own file,
    // not the dropped earlier image from inside `</think>`.
    for fixture in ["log_chat.tsx", "log_chat_safe.tsx"] {
        let (got_partial, _) = img_srcs(
            "openbmb__MiniCPM-V-4.6",
            fixture,
            json!([
                {"kind": "input", "content": "hi"},
                {"kind": "model", "content": [wide, {"type": "text", "text": "thought</think>"}, small, {"type": "text", "text": "answer"}]},
                {"kind": "input", "content": [wide, {"type": "text", "text": "next"}]},
            ]),
        );
        assert_eq!(
            got_partial,
            vec![small_url, wide_url],
            "MiniCPM-V ({fixture}): partial drop must bind surviving small image, not dropped wide image"
        );
    }

    // 1c. Qwen3-VL with `add_vision_id: true`: mixed-role images all bind (fast path and ablation),
    // and 30 tool-result images under `keep_replies: true` stay well within interpreter fuel.
    for fixture in ["log_chat.tsx", "log_chat_safe.tsx"] {
        let (r, _) = render_log(
            "Qwen__Qwen3-VL-8B-Instruct",
            fixture,
            &json!({"add_vision_id": true}),
            json!([
                {"kind": "input", "content": [small, {"type": "text", "text": "first"}]},
                {"kind": "model", "content": "", "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
                {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": [wide, {"type": "text", "text": "tool"}]},
                {"kind": "input", "content": [small, {"type": "text", "text": "last"}]},
            ]),
        );
        let srcs: Vec<String> = r
            .spans
            .iter()
            .filter(|s| s.meta.get("img").is_some())
            .filter_map(|s| s.meta.get("src").and_then(|v| v.as_str()).map(String::from))
            .collect();
        assert_eq!(
            srcs,
            vec![small_url, wide_url, small_url],
            "Qwen3-VL add_vision_id ({fixture}) must bind all 3 images"
        );
    }
    let qwen_enc = Encoder::from_file(
        root()
            .join("ref/tokenizers/Qwen__Qwen3-VL-8B-Instruct.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let qwen_stop = qwen_enc.token_id("<|im_end|>").unwrap();
    let mut many = vec![json!({"kind": "input", "content": "start"})];
    for i in 0..25 {
        let call_ids: Vec<u32> = qwen_enc
            .encode_run(&format!("step {i}"), false, false)
            .into_iter()
            .chain([qwen_stop])
            .collect();
        many.push(json!({
            "kind": "model",
            "content": format!("step {i}"),
            "ids": call_ids,
            "calls": [{"type": "function", "id": format!("c{i}"), "function": {"name": "shell", "arguments": {"x": i}}}]
        }));
        many.push(json!({
            "kind": "action",
            "name": "shell",
            "tool_call_id": format!("c{i}"),
            "result": [small, {"type": "text", "text": "x".repeat(400)}]
        }));
    }
    let (r_many, _) = render_log(
        "Qwen__Qwen3-VL-8B-Instruct",
        "log_chat_safe.tsx",
        &json!({"keep_replies": true}),
        json!(many),
    );
    let many_count = r_many.spans.iter().filter(|s| s.meta.get("img").is_some()).count();
    assert_eq!(many_count, 25, "Qwen3-VL must bind 25 tool images under keep_replies");

    // 2. Gemma 4 reorders a tool result's image before its calling assistant turn's image: each
    // slot receives its own file, not the swapped one.
    let (g_reordered, _) = img_srcs(
        "google__gemma-4-31B-it",
        "log_chat_safe.tsx",
        json!([
            {"kind": "input", "content": "hi"},
            {"kind": "model", "content": [small, {"type": "text", "text": "asst"}], "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "shell", "arguments": {"x": 1}}}]},
            {"kind": "action", "name": "shell", "tool_call_id": "c1ab3de5f", "result": [wide, {"type": "text", "text": "tool"}]},
        ]),
    );
    assert_eq!(
        g_reordered,
        vec![wide_url, small_url],
        "Gemma 4 must place wide tool image before small assistant image"
    );

    // 3. `keep_replies` on formats that embed tool results inside the calling reply turn
    // (Gemma 4, Nemotron-3.5-Bolt-E4B, functiongemma-270m-it): tool result appears once, no
    // duplicate empty call is emitted, and non-calling replies before and after stay as generated.
    for (model, stop_tok, call_text, empty_call_marker) in [
        (
            "google__gemma-4-31B-it",
            "<turn|>",
            "<|tool_call>call:change__shell{command:<|\"|>ls<|\"|>}<tool_call|>",
            "call:change__shell{}",
        ),
        (
            "nvidia__NVIDIA-Nemotron-3.5-Bolt-E4B-BF16",
            "<turn|>",
            "<|tool_call>call:change__shell{command:<|\"|>ls<|\"|>}<tool_call|>",
            "call:change__shell{}",
        ),
        (
            "google__functiongemma-270m-it",
            "<end_of_turn>",
            "<start_function_call>call:change__shell{command:<escape>ls<escape>}<end_function_call>",
            "call:change__shell{}",
        ),
    ] {
        let enc = Encoder::from_file(root().join(format!("ref/tokenizers/{model}.json")).to_str().unwrap()).unwrap();
        let stop_id = enc.token_id(stop_tok).unwrap();
        let split_ok = [enc.token_id("O").unwrap(), enc.token_id("K").unwrap(), stop_id];
        let split_after = [enc.token_id("Y").unwrap(), enc.token_id("E").unwrap(), stop_id];
        let call_ids: Vec<u32> = enc
            .encode_run(call_text, false, false)
            .into_iter()
            .chain([stop_id])
            .collect();
        let log = json!([
            {"kind": "input", "content": "Hi"},
            {"kind": "model", "content": "OK", "ids": split_ok},
            {"kind": "input", "content": "Again"},
            {"kind": "model", "content": "", "ids": call_ids, "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "change__shell", "arguments": {"command": "ls"}}}]},
            {"kind": "action", "name": "change__shell", "tool_call_id": "c1ab3de5f", "result": "RESULT_UNIQUE_99"},
            {"kind": "model", "content": "YE", "ids": split_after},
            {"kind": "input", "content": "Followup"},
        ]);
        for fixture in ["log_tools.tsx", "log_tools_safe.tsx"] {
            let (kept, _) = render_log(model, fixture, &json!({"keep_replies": true}), log.clone());
            let decoded = enc.decode(&kept.ids).unwrap();
            assert_eq!(
                decoded.matches("RESULT_UNIQUE_99").count(),
                1,
                "{model} ({fixture}): tool result must appear exactly once: {decoded}"
            );
            assert!(
                !decoded.contains(empty_call_marker),
                "{model} ({fixture}): must not repeat call with empty arguments: {decoded}"
            );
            assert!(
                kept.ids.windows(3).any(|w| w == split_ok),
                "{model} ({fixture}): earlier reply's split tokens must stay kept"
            );
            assert!(
                kept.ids.windows(3).any(|w| w == split_after),
                "{model} ({fixture}): reply after inline tool result must stay kept"
            );
        }
    }

    // 4. `keep_replies` on Llama-3.1-8B-Instruct (which omits assistant content for tool calls
    // but separates the call and ipython result with `<|eot_id|>`): keeps compact generated call
    // tokens verbatim without re-serializing with spaces.
    let llama_enc = Encoder::from_file(
        root()
            .join("ref/tokenizers/meta-llama__Llama-3.1-8B-Instruct.json")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let llama_eot = llama_enc.token_id("<|eot_id|>").unwrap();
    let compact_call = r#"{"name":"change__shell","parameters":{"command":"ls"}}"#;
    let llama_call_ids: Vec<u32> = llama_enc
        .encode_run(compact_call, false, false)
        .into_iter()
        .chain([llama_eot])
        .collect();
    let llama_log = json!([
        {"kind": "input", "content": "Run ls"},
        {"kind": "model", "content": "", "ids": llama_call_ids, "calls": [{"type": "function", "id": "c1ab3de5f", "function": {"name": "change__shell", "arguments": {"command": "ls"}}}]},
        {"kind": "action", "name": "change__shell", "tool_call_id": "c1ab3de5f", "result": "RESULT_LLAMA_42"},
    ]);
    for fixture in ["log_tools.tsx", "log_tools_safe.tsx"] {
        let (kept, _) = render_log(
            "meta-llama__Llama-3.1-8B-Instruct",
            fixture,
            &json!({"keep_replies": true}),
            llama_log.clone(),
        );
        let decoded = llama_enc.decode(&kept.ids).unwrap();
        assert!(
            kept.ids.windows(llama_call_ids.len()).any(|w| w == llama_call_ids),
            "Llama-3.1 ({fixture}): compact generated call tokens must stay verbatim: {decoded}"
        );
        assert_eq!(
            decoded.matches("RESULT_LLAMA_42").count(),
            1,
            "Llama-3.1 ({fixture}): tool result must appear once: {decoded}"
        );
    }
}
