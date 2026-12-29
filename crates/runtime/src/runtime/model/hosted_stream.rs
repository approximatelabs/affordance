//! A hosted reply as a stream (server-sent events), rebuilt into the response the provider sends
//! when it does not stream, so the reply is read exactly as a non-streamed one is
//! (`hosted::chat_reply`, `anthropic_reply`, `responses_reply`). On the way, its text and reasoning
//! are handed out as they arrive (`Delta::Text`, `Delta::Reasoning`). A stream stopped by its
//! caller becomes a response cut off at its output limit: its text is kept, its calls are not.
use super::{Api, Delta};
use serde_json::{Map, Value as J, json};

/// The response being rebuilt from a stream's events.
pub(super) enum Assembler {
    Chat(ChatStream),
    Anthropic(AnthropicStream),
    Responses(ResponsesStream),
}

#[derive(Default)]
pub(super) struct ChatStream {
    id: J,
    model: J,
    content: String,
    /// The reasoning, and the field the provider sends it in (`reasoning_content` or `reasoning`).
    reasoning: Option<(String, String)>,
    /// Opaque structured reasoning blocks (such as OpenRouter `reasoning_details`) in first-seen order.
    details: Vec<J>,
    /// Tool calls by index: id, name, arguments text.
    calls: Vec<(J, String, String)>,
    finish: Option<String>,
    usage: J,
}

/// Fold streamed `reasoning_details` fragments in first-seen order.
/// Indexed blocks merge by `(index, compatible type, compatible id)` where omitted or empty `id`
/// acts as absent while explicit `id: null` only matches `id: null`. Fragments with the same
/// non-empty `id` also merge when at most one carries `index`, keeping anonymous unindexed blocks
/// independent.
fn chat_details(out: &mut Vec<J>, delta: &J) -> Result<(), String> {
    if delta.is_null() {
        return Ok(());
    }
    let absent_type = |v: &J| v.is_null() || v.as_str() == Some("");
    let has_id = |o: &Map<String, J>| o.get("id").and_then(J::as_str).is_some_and(|s| !s.is_empty());
    let id_compatible = |a: &Map<String, J>, b: &Map<String, J>| match (a.get("id"), b.get("id")) {
        (None, _) | (_, None) => true,
        (Some(J::String(s)), _) | (_, Some(J::String(s))) if s.is_empty() => true,
        (Some(x), Some(y)) => x == y,
    };
    for part in delta.as_array().ok_or("expected reasoning_details array")? {
        let fields = part.as_object().ok_or("expected reasoning detail object")?;
        let slot = out.iter_mut().rev().find(|b| {
            let Some(b_obj) = b.as_object() else {
                return false;
            };
            let same_type = absent_type(&part["type"]) || absent_type(&b["type"]) || part["type"] == b["type"];
            let same_id = id_compatible(fields, b_obj);
            let keyed_by_index = part["index"].is_u64() && part["index"] == b["index"];
            let keyed_by_id = (part["index"].is_null() || b["index"].is_null())
                && has_id(fields)
                && fields.get("id") == b_obj.get("id");
            same_type && same_id && (keyed_by_index || keyed_by_id)
        });
        let Some(block) = slot else {
            if out.len() >= MAX_PARTS {
                return Err("too many reasoning details".into());
            }
            out.push(part.clone());
            continue;
        };
        let obj = block.as_object_mut().ok_or("expected reasoning detail object")?;
        for (key, value) in fields {
            if value.is_null() {
                continue;
            }
            match obj.get_mut(key) {
                None => {
                    obj.insert(key.clone(), value.clone());
                }
                Some(existing) if existing.is_null() => {
                    *existing = value.clone();
                }
                Some(J::String(dst)) if matches!(key.as_str(), "data" | "text" | "summary") => {
                    if let J::String(src) = value {
                        dst.push_str(src);
                    } else {
                        return Err("conflicting reasoning metadata".into());
                    }
                }
                Some(J::String(dst)) if value.is_string() && dst.is_empty() => {
                    *dst = value.as_str().unwrap_or_default().to_owned();
                }
                Some(J::String(_)) if value.as_str() == Some("") => {}
                Some(existing) if existing != value => {
                    return Err("conflicting reasoning metadata".into());
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct AnthropicStream {
    message: Map<String, J>,
    blocks: Vec<J>,
    /// A tool_use block's input as streamed JSON text, by block index.
    inputs: Vec<String>,
}

#[derive(Default)]
pub(super) struct ResponsesStream {
    /// Finished output items, by output index.
    items: Vec<(u64, J)>,
    /// Message text not yet in a finished item.
    partial: String,
    done: Option<J>,
    id: J,
    model: J,
    /// The output indexes of the function calls begun, in order: a call's place is its position here.
    calls: Vec<u64>,
}

/// The most tool calls or content blocks one streamed reply may name. A server's index sizes a
/// list here, so it is bounded before it is used.
const MAX_PARTS: usize = 1024;

impl Assembler {
    pub(super) fn new(api: &Api) -> Self {
        match api {
            Api::Chat => Assembler::Chat(Default::default()),
            Api::Anthropic { .. } => Assembler::Anthropic(Default::default()),
            Api::Responses { .. } => Assembler::Responses(Default::default()),
        }
    }

    /// One event. False when the caller stopped the stream.
    pub(super) fn event(
        &mut self,
        name: &str,
        data: &str,
        on: &mut dyn FnMut(Delta<'_>) -> bool,
    ) -> Result<bool, String> {
        if data == "[DONE]" {
            return Ok(true);
        }
        let ev: J = serde_json::from_str(data).map_err(|e| format!("stream event is not JSON ({e})"))?;
        // Capture provider generation id and raw usage before rejecting an error event so the
        // host's attempt metadata preserves them on mid-stream provider errors.
        match self {
            Assembler::Chat(s) => {
                if s.id.is_null() && ev["id"].is_string() {
                    s.id = ev["id"].clone();
                }
                if s.model.is_null() && ev["model"].is_string() {
                    s.model = ev["model"].clone();
                }
                if ev["usage"].is_object() {
                    s.usage = ev["usage"].clone();
                }
            }
            Assembler::Anthropic(s) => {
                if !s.message.contains_key("id") && ev["message"]["id"].is_string() {
                    s.message.insert("id".into(), ev["message"]["id"].clone());
                }
            }
            Assembler::Responses(s) => {
                if s.id.is_null() && ev["response"]["id"].is_string() {
                    s.id = ev["response"]["id"].clone();
                }
            }
        }
        if ev.get("error").is_some_and(|e| !e.is_null()) && !matches!(self, Assembler::Responses(_)) {
            return Err(format!("stream error: {}", super::brief(&ev["error"].to_string())));
        }
        let mut go = true;
        let mut text = |delta: Delta<'_>, go: &mut bool| {
            if *go && !matches!(delta, Delta::Text("") | Delta::Reasoning("")) {
                *go = on(delta);
            }
        };
        match self {
            Assembler::Chat(s) => {
                let Some(choice) = ev["choices"].as_array().and_then(|c| c.first()) else {
                    return Ok(true);
                };
                let delta = &choice["delta"];
                if let Some(t) = delta["content"].as_str() {
                    s.content.push_str(t);
                    text(Delta::Text(t), &mut go);
                }
                // One of the two names a server may use, the first present: a server that sends
                // both as aliases says it once, as the reply that is not streamed reads it.
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(t) = delta[key].as_str() {
                        s.reasoning
                            .get_or_insert_with(|| (String::new(), key.into()))
                            .0
                            .push_str(t);
                        text(Delta::Reasoning(t), &mut go);
                        break;
                    }
                }
                if go {
                    chat_details(&mut s.details, &delta["reasoning_details"])?;
                }
                for call in delta["tool_calls"].as_array().into_iter().flatten() {
                    let i = call["index"].as_u64().unwrap_or(0) as usize;
                    if i >= MAX_PARTS {
                        return Err(format!("stream names tool call {i}: a reply holds at most {MAX_PARTS}"));
                    }
                    if s.calls.len() <= i {
                        s.calls.resize(i + 1, (J::Null, String::new(), String::new()));
                    }
                    let slot = &mut s.calls[i];
                    if call["id"].is_string() {
                        slot.0 = call["id"].clone();
                    }
                    if let Some(n) = call["function"]["name"].as_str() {
                        slot.1.push_str(n);
                    }
                    if let Some(a) = call["function"]["arguments"].as_str() {
                        slot.2.push_str(a);
                    }
                    let piece = Delta::Call {
                        index: i,
                        id: call["id"].as_str(),
                        name: call["function"]["name"].as_str(),
                        arguments: call["function"]["arguments"].as_str().unwrap_or_default(),
                    };
                    text(piece, &mut go);
                }
                if let Some(f) = choice["finish_reason"].as_str() {
                    s.finish = Some(f.into());
                }
            }
            Assembler::Anthropic(s) => match ev["type"].as_str().unwrap_or(name) {
                "message_start" => {
                    s.message = ev["message"].as_object().cloned().unwrap_or_default();
                }
                "content_block_start" => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    if i >= MAX_PARTS {
                        return Err(format!(
                            "stream names content block {i}: a reply holds at most {MAX_PARTS}"
                        ));
                    }
                    if s.blocks.len() <= i {
                        s.blocks.resize(i + 1, J::Null);
                        s.inputs.resize(i + 1, String::new());
                    }
                    // Fields are written into the block as its events arrive, so it must be an
                    // object: anything else from a server is a broken stream, not a panic.
                    if !ev["content_block"].is_object() {
                        return Err("anthropic: a content block is not an object".into());
                    }
                    s.blocks[i] = ev["content_block"].clone();
                    if s.blocks[i]["type"] == "tool_use" {
                        let piece = Delta::Call {
                            index: s.blocks[..i].iter().filter(|b| b["type"] == "tool_use").count(),
                            id: s.blocks[i]["id"].as_str(),
                            name: s.blocks[i]["name"].as_str(),
                            arguments: "",
                        };
                        text(piece, &mut go);
                    }
                }
                "content_block_delta" => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    let Some(block) = s.blocks.get_mut(i) else {
                        return Err("anthropic stream: a delta before its block".into());
                    };
                    let delta = &ev["delta"];
                    let append = |block: &mut J, key: &str, more: &str| {
                        let now = block[key].as_str().unwrap_or_default().to_string();
                        block[key] = json!(now + more);
                    };
                    match delta["type"].as_str() {
                        Some("text_delta") => {
                            let t = delta["text"].as_str().unwrap_or_default();
                            append(block, "text", t);
                            text(Delta::Text(t), &mut go);
                        }
                        Some("thinking_delta") => {
                            let t = delta["thinking"].as_str().unwrap_or_default();
                            append(block, "thinking", t);
                            text(Delta::Reasoning(t), &mut go);
                        }
                        Some("signature_delta") => {
                            append(block, "signature", delta["signature"].as_str().unwrap_or_default())
                        }
                        Some("input_json_delta") => {
                            let more = delta["partial_json"].as_str().unwrap_or_default();
                            s.inputs[i].push_str(more);
                            let index = s.blocks[..i].iter().filter(|b| b["type"] == "tool_use").count();
                            text(
                                Delta::Call {
                                    index,
                                    id: None,
                                    name: None,
                                    arguments: more,
                                },
                                &mut go,
                            );
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    for (k, v) in ev["delta"].as_object().into_iter().flatten() {
                        s.message.insert(k.clone(), v.clone());
                    }
                    let usage = s.message.entry("usage").or_insert_with(|| json!({}));
                    // A usage that is not an object (a server's mistake) is replaced, not indexed.
                    if !usage.is_object() {
                        *usage = json!({});
                    }
                    for (k, v) in ev["usage"].as_object().into_iter().flatten() {
                        if !v.is_null() {
                            usage[k] = v.clone();
                        }
                    }
                    // The starting count is provisional. Never promote it to a final count.
                    if ev["delta"]["stop_reason"].is_string()
                        && usage.get("output_tokens").is_some_and(|v| !v.is_null())
                        && !ev["usage"]["output_tokens"].is_u64()
                    {
                        return Err("message_delta missing final usage.output_tokens".into());
                    }
                }
                _ => {}
            },
            Assembler::Responses(s) => match ev["type"].as_str().unwrap_or(name) {
                "response.created" | "response.in_progress" => {
                    if ev["response"]["id"].is_string() {
                        s.id = ev["response"]["id"].clone();
                    }
                    if ev["response"]["model"].is_string() {
                        s.model = ev["response"]["model"].clone();
                    }
                }
                "response.output_text.delta" | "response.refusal.delta" => {
                    let t = ev["delta"].as_str().unwrap_or_default();
                    s.partial.push_str(t);
                    text(Delta::Text(t), &mut go);
                }
                "response.reasoning_summary_text.delta" => {
                    text(Delta::Reasoning(ev["delta"].as_str().unwrap_or_default()), &mut go);
                }
                "response.output_item.added" if ev["item"]["type"] == "function_call" => {
                    s.calls.push(ev["output_index"].as_u64().unwrap_or(0));
                    let piece = Delta::Call {
                        index: s.calls.len() - 1,
                        id: ev["item"]["call_id"].as_str(),
                        name: ev["item"]["name"].as_str(),
                        arguments: "",
                    };
                    text(piece, &mut go);
                }
                "response.function_call_arguments.delta" => {
                    let at = ev["output_index"].as_u64().unwrap_or(0);
                    if let Some(index) = s.calls.iter().position(|&o| o == at) {
                        let piece = Delta::Call {
                            index,
                            id: None,
                            name: None,
                            arguments: ev["delta"].as_str().unwrap_or_default(),
                        };
                        text(piece, &mut go);
                    }
                }
                "response.output_item.done" => {
                    if ev["item"]["type"] == "message" {
                        s.partial.clear();
                    }
                    s.items
                        .push((ev["output_index"].as_u64().unwrap_or(0), ev["item"].clone()));
                }
                "response.completed" | "response.incomplete" | "response.failed" => {
                    if s.id.is_null() && ev["response"]["id"].is_string() {
                        s.id = ev["response"]["id"].clone();
                    }
                    s.done = Some(ev["response"].clone());
                }
                "error" => {
                    return Err(format!(
                        "responses stream error: {}",
                        super::brief(&ev.get("error").unwrap_or(&ev).to_string())
                    ));
                }
                _ => {}
            },
        }
        Ok(go)
    }

    /// Provider generation/message/response id observed so far on the stream, if any.
    pub(super) fn generation_id(&self) -> Option<&str> {
        match self {
            Assembler::Chat(s) => s.id.as_str(),
            Assembler::Anthropic(s) => s.message.get("id").and_then(J::as_str),
            Assembler::Responses(s) => s.done.as_ref().and_then(|d| d["id"].as_str()).or_else(|| s.id.as_str()),
        }
        .filter(|id| !id.is_empty())
    }

    /// Raw provider usage object observed so far on the stream, before client normalization.
    pub(super) fn raw_usage(&self) -> Option<&J> {
        match self {
            Assembler::Chat(s) => s.usage.is_object().then_some(&s.usage),
            Assembler::Anthropic(s) => s.message.get("usage").filter(|u| u.is_object()),
            Assembler::Responses(s) => s.done.as_ref().and_then(|d| d.get("usage")).filter(|u| u.is_object()),
        }
        .filter(|u| u.as_object().is_some_and(|o| !o.is_empty()))
    }

    /// The response as the provider sends it unstreamed. `stopped`: the caller stopped the stream,
    /// so the response is cut off where it was.
    pub(super) fn finish(self, stopped: bool) -> Result<J, String> {
        const ENDED: &str = "stream ended without a finish reason";
        match self {
            Assembler::Chat(s) => {
                let finish = match (stopped, s.finish) {
                    (true, _) => "length".to_string(),
                    (false, Some(f)) => f,
                    (false, None) => return Err(ENDED.into()),
                };
                let mut message = json!({"role": "assistant", "content": s.content});
                if let Some((text, key)) = s.reasoning {
                    message[key] = json!(text);
                }
                if matches!(finish.as_str(), "stop" | "tool_calls" | "function_call") && !s.details.is_empty() {
                    message["reasoning_details"] = J::Array(s.details);
                }
                if !stopped && !s.calls.is_empty() {
                    message["tool_calls"] = s
                        .calls
                        .into_iter()
                        .map(|(id, name, args)| json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}}))
                        .collect();
                }
                Ok(
                    json!({"id": s.id, "model": s.model, "choices": [{"index": 0, "message": message, "finish_reason": finish}], "usage": s.usage}),
                )
            }
            Assembler::Anthropic(mut s) => {
                let mut message = s.message;
                if stopped {
                    message.insert("stop_reason".into(), json!("max_tokens"));
                } else if !message.get("stop_reason").is_some_and(J::is_string) {
                    return Err(ENDED.into());
                }
                // A block can end mid-argument. Wait for the stop reason and final usage.
                // Keep malformed input as text for diagnostics. The reply reader requires
                // objects for completed calls and discards every call on a cutoff.
                for (block, input) in s.blocks.iter_mut().zip(s.inputs) {
                    if !input.is_empty() && block.is_object() {
                        block["input"] = serde_json::from_str(&input).unwrap_or_else(|_| J::String(input));
                    }
                }
                message.insert(
                    "content".into(),
                    J::Array(s.blocks.into_iter().filter(|b| !b.is_null()).collect()),
                );
                Ok(J::Object(message))
            }
            Assembler::Responses(mut s) => match s.done {
                Some(response) if !stopped || response["status"] == "completed" => Ok(response),
                _ if stopped => {
                    s.items.sort_by_key(|(i, _)| *i);
                    let mut output: Vec<J> = s.items.into_iter().map(|(_, item)| item).collect();
                    if !s.partial.is_empty() {
                        output.push(json!({"type": "message", "role": "assistant", "status": "incomplete",
                            "content": [{"type": "output_text", "text": s.partial, "annotations": []}]}));
                    }
                    Ok(json!({"id": s.id, "model": s.model, "status": "incomplete",
                        "incomplete_details": {"reason": "max_output_tokens"}, "output": output, "usage": {}}))
                }
                _ => Err(ENDED.into()),
            },
        }
    }
}

/// What a stream's failing event says went wrong: an error event naming an overloaded or
/// rate-limited provider is `Busy`, one naming the provider's own failure is `Server` (each tried
/// again as its HTTP status would be); anything else, and a malformed event, is `Refused`.
pub(super) fn error_kind(data: &str) -> super::FailureKind {
    error_kind_of(&serde_json::from_str(data).unwrap_or(J::Null))
}

/// Whether a stream error event explicitly reports provider rate limiting (as opposed to
/// general overload or other busy errors).
pub(super) fn is_rate_limit(data: &str) -> bool {
    is_rate_limit_of(&serde_json::from_str(data).unwrap_or(J::Null))
}

/// `is_rate_limit` for an already-parsed event or response JSON.
pub(super) fn is_rate_limit_of(ev: &J) -> bool {
    let error = match ev.get("error") {
        Some(e) if !e.is_null() => e,
        _ => ev,
    };
    let named = |key: &str| error.get(key).and_then(J::as_str).unwrap_or("");
    [named("type"), named("code")]
        .iter()
        .any(|n| matches!(*n, "rate_limit_error" | "rate_limit_exceeded"))
}

/// `error_kind` of an event or a reply, read: its `error` object, or the event itself.
pub(super) fn error_kind_of(ev: &J) -> super::FailureKind {
    use super::FailureKind;
    let error = match ev.get("error") {
        Some(e) if !e.is_null() => e,
        _ => ev,
    };
    let named = |key: &str| error.get(key).and_then(J::as_str).unwrap_or("");
    match [named("type"), named("code")] {
        [t, c]
            if [t, c]
                .iter()
                .any(|n| matches!(*n, "overloaded_error" | "rate_limit_error" | "rate_limit_exceeded")) =>
        {
            FailureKind::Busy
        }
        [t, c]
            if [t, c]
                .iter()
                .any(|n| matches!(*n, "api_error" | "server_error" | "internal_server_error")) =>
        {
            FailureKind::Server
        }
        _ => FailureKind::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recorded stream through the client's own event parser (`http::SseParser`), cut into
    /// seven-byte pieces as a network would cut it, then the assembler.
    fn run(api: Api, stream: &str, stop_after: Option<usize>) -> (Result<J, String>, Vec<String>) {
        use crate::runtime::http::{HttpError, SseParser};
        let mut parser = SseParser::default();
        let mut assembler = Assembler::new(&api);
        let mut seen = vec![];
        let mut stopped = false;
        let mut failed = None;
        let pieces: Vec<&[u8]> = stream.as_bytes().chunks(7).collect();
        for (n, piece) in pieces.iter().enumerate() {
            let mut on_event = |name: &str, data: &str| -> Result<bool, HttpError> {
                let mut on = |d: Delta<'_>| {
                    seen.push(format!("{d:?}"));
                    stop_after.is_none_or(|n| seen.len() < n)
                };
                match assembler.event(name, data, &mut on) {
                    Ok(true) => Ok(true),
                    Ok(false) => {
                        stopped = true;
                        Ok(false)
                    }
                    Err(e) => {
                        failed = Some(e);
                        Ok(false)
                    }
                }
            };
            if !parser.feed(piece, n + 1 == pieces.len(), &mut on_event).unwrap() {
                break;
            }
        }
        if let Some(e) = failed {
            return (Err(e), seen);
        }
        (assembler.finish(stopped), seen)
    }

    #[test]
    fn chat_stream_retains_indexed_continuation_blocks() {
        let stream = r#"data: {"id":"c","model":"m","choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","index":0,"data":"fixture","id":"a"}]}}]}

data: {"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","index":0,"data":"-blob","id":"a"},{"type":"reasoning.summary","index":1,"summary":"test"}]},"finish_reason":"tool_calls"}]}

data: [DONE]

"#;
        let response = run(Api::Chat, stream, None).0.unwrap();
        assert_eq!(
            response["choices"][0]["message"]["reasoning_details"],
            json!([
                {"type":"reasoning.encrypted","index":0,"data":"fixture-blob","id":"a"},
                {"type":"reasoning.summary","index":1,"summary":"test"}
            ])
        );
    }

    #[test]
    fn chat_sends_continuation_only_with_its_assistant_turn() {
        let details = json!([{"type":"reasoning.encrypted","data":"fixture","id":"a","index":0}]);
        let doc = json!({"messages":[
            {"role":"assistant","content":"","tool_calls":[{"id":"a","function":{"name":"read","arguments":"{}"}}],
             "provider_state":json!({"kind":"chat","model":"m","reasoning_details":details}).to_string()},
            {"role":"tool","tool_call_id":"a","content":"done"}]});
        let messages = crate::runtime::model::hosted::messages(&doc, "m").unwrap();
        assert_eq!(messages[0]["reasoning_details"], details);
        assert!(messages[1].get("reasoning_details").is_none());
    }

    #[test]
    fn chat_opaque_state_is_bound_to_completed_turns_and_model() {
        use crate::runtime::model::hosted::{chat_reply, messages};
        let details = json!([{"type":"reasoning.text","text":"x","signature":"signed","extra":2}]);
        let mut resp = json!({"choices":[{"finish_reason":"tool_calls","message":{"reasoning_details":details,
            "tool_calls":[{"id":"a","function":{"name":"read","arguments":"{}"}}]}}]});
        let reply = chat_reply(&resp, "m").unwrap().0;
        let doc = json!({"messages":[{"role":"assistant","tool_calls":reply["tool_calls"],"provider_state":reply["provider_state"]},
          {"role":"tool","content":"r","tool_call_id":"a"}]});
        assert_eq!(messages(&doc, "m").unwrap()[0]["reasoning_details"], details);
        assert!(messages(&doc, "other").is_err());

        // Completed non-tool turns also keep opaque reasoning blocks for multi-turn continuation.
        let prose_resp =
            json!({"choices":[{"finish_reason":"stop","message":{"content":"3","reasoning_details":details}}]});
        let prose_reply = chat_reply(&prose_resp, "m").unwrap().0;
        let prose_doc = json!({"messages":[
            {"role":"assistant","content":"3","provider_state":prose_reply["provider_state"]},
            {"role":"user","content":"Are you sure?"}
        ]});
        let out = messages(&prose_doc, "m").unwrap();
        assert_eq!(out[0]["reasoning_details"], details);
        assert!(out[1].get("reasoning_details").is_none());

        // Cutoffs and abnormal stops drop partial reasoning state so unsigned fragments are never replayed.
        for reason in ["length", "content_filter", "error"] {
            resp["choices"][0]["finish_reason"] = json!(reason);
            assert!(chat_reply(&resp, "m").unwrap().0.get("provider_state").is_none());
        }

        // Cross-protocol state is ignored, empty arrays are omitted, and non-object items fail.
        let other_api = json!({"messages":[{"role":"assistant","content":"ok",
            "provider_state":json!({"kind":"anthropic","model":"m","content":[]}).to_string()}]});
        assert!(messages(&other_api, "m").unwrap()[0].get("reasoning_details").is_none());
        let empty_details = json!({"messages":[{"role":"assistant","content":"ok",
            "provider_state":json!({"kind":"chat","model":"m","reasoning_details":[]}).to_string()}]});
        assert!(
            messages(&empty_details, "m").unwrap()[0]
                .get("reasoning_details")
                .is_none()
        );
        let bad_item = json!({"messages":[{"role":"assistant","content":"ok",
            "provider_state":json!({"kind":"chat","model":"m","reasoning_details":["bad"]}).to_string()}]});
        assert!(messages(&bad_item, "m").is_err());
    }

    #[test]
    fn chat_stream_cutoff_and_caller_stop_drop_reasoning_details() {
        let make = |finish: &str| {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"c","model":"m","choices":[{"delta":{"content":"Hi","reasoning_details":[{"type":"reasoning.encrypted","index":0,"id":"a","data":"part"}]}}]}),
                json!({"choices":[{"delta":{"content":"!"},"finish_reason":finish}]}),
            )
        };
        for reason in ["length", "content_filter"] {
            let resp = run(Api::Chat, &make(reason), None).0.unwrap();
            assert!(resp["choices"][0]["message"].get("reasoning_details").is_none());
        }
        let stopped = run(Api::Chat, &make("stop"), Some(1)).0.unwrap();
        assert!(stopped["choices"][0]["message"].get("reasoning_details").is_none());
    }

    #[test]
    fn chat_preserves_distinct_blocks_handles_late_signatures_and_rejects_conflicts() {
        let mut blocks = vec![];
        let parts = json!([
            {"type":"reasoning.text","index":0,"id":"a","text":"x","signature":""},
            {"type":"reasoning.text","index":0,"id":"b","text":"y","signature":"s"},
            {"type":"reasoning.text","text":"z"},
            {"type":"reasoning.text","text":"t"},
            {"type":"reasoning.encrypted","id":"u1","data":"aa"},
            {"type":"reasoning.encrypted","index":0,"id":null,"data":"text-sig"},
            {"type":"reasoning.encrypted","index":0,"id":"call_1","data":"call-sig"}
        ]);
        chat_details(&mut blocks, &parts).unwrap();
        // Trailing signature fills an empty initial signature, mixed indexed/unindexed same-id merges,
        // and explicit id: null stays separate from id: "call_1" at the same index.
        chat_details(
            &mut blocks,
            &json!([
                {"type":"reasoning.text","id":"a","text":"!","signature":"signed"},
                {"type":"reasoning.text","index":0,"id":"a","signature":""},
                {"type":"reasoning.encrypted","id":"u1","data":"bb"}
            ]),
        )
        .unwrap();
        assert_eq!(
            json!(blocks),
            json!([
                {"type":"reasoning.text","index":0,"id":"a","text":"x!","signature":"signed"},
                {"type":"reasoning.text","index":0,"id":"b","text":"y","signature":"s"},
                {"type":"reasoning.text","text":"z"},
                {"type":"reasoning.text","text":"t"},
                {"type":"reasoning.encrypted","id":"u1","data":"aabb"},
                {"type":"reasoning.encrypted","index":0,"id":null,"data":"text-sig"},
                {"type":"reasoning.encrypted","index":0,"id":"call_1","data":"call-sig"}
            ])
        );
        // Conflicting non-empty metadata is rejected rather than silently overwritten.
        assert!(
            chat_details(
                &mut blocks,
                &json!([{"type":"reasoning.text","index":0,"id":"b","signature":"bad"}])
            )
            .is_err()
        );
        assert!(chat_details(&mut blocks, &json!("bad")).is_err());
    }

    #[test]
    fn chat_chunks_rebuild_the_completion() {
        let stream = r#"data: {"id":"c1","model":"m","choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"Think."}}]}

data: {"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"Hel"}}]}

data: {"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"lo"}}]}

data: {"id":"c1","model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"t1","type":"function","function":{"name":"ls","arguments":"{\"p"}}]}}]}

data: {"id":"c1","model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\":1}"}}]},"finish_reason":"tool_calls"}]}

data: {"id":"c1","model":"m","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":4}}

data: [DONE]

"#;
        let (resp, seen) = run(Api::Chat, stream, None);
        let resp = resp.unwrap();
        // The call arrives in pieces too: its id and name with the first, its arguments' text as sent.
        assert_eq!(
            seen,
            [
                "Reasoning(\"Think.\")",
                "Text(\"Hel\")",
                "Text(\"lo\")",
                "Call { index: 0, id: Some(\"t1\"), name: Some(\"ls\"), arguments: \"{\\\"p\" }",
                "Call { index: 0, id: None, name: None, arguments: \"\\\":1}\" }"
            ]
        );
        let (reply, cut_off, usage) = crate::runtime::model::hosted::chat_reply(&resp, "m").unwrap();
        assert_eq!(
            reply,
            json!({"reasoning": "Think.", "content": "Hello", "tool_calls": [{"id": "t1", "name": "ls", "arguments": {"p": 1}}]})
        );
        assert!(!cut_off);
        assert_eq!(usage["completion_tokens"], 4);
        // Stopped in the middle: the text so far, cut off, with no call.
        let (resp, _) = run(Api::Chat, stream, Some(2));
        let (reply, cut_off, _) = crate::runtime::model::hosted::chat_reply(&resp.unwrap(), "m").unwrap();
        assert_eq!(
            reply,
            json!({"reasoning": "Think.", "content": "Hel", "tool_calls": []})
        );
        assert!(cut_off);
        // A stream that ends early is an error, never a reply.
        let cut = stream
            .split("data: [DONE]")
            .next()
            .unwrap()
            .replace(r#","finish_reason":"tool_calls""#, "");
        assert!(run(Api::Chat, &cut, None).0.is_err());
    }

    #[test]
    fn anthropic_events_rebuild_the_message() {
        let stream = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude","content":[],"stop_reason":null,"usage":{"input_tokens":10,"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Hmm."}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Sure."}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"tu_1","name":"ls","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"p\":"}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"1}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":20}}

event: message_stop
data: {"type":"message_stop"}

"#;
        let (resp, seen) = run(Api::Anthropic { cache_ttl: "5m".into() }, stream, None);
        let resp = resp.unwrap();
        assert_eq!(
            seen,
            [
                "Reasoning(\"Hmm.\")",
                "Text(\"Sure.\")",
                "Call { index: 0, id: Some(\"tu_1\"), name: Some(\"ls\"), arguments: \"\" }",
                "Call { index: 0, id: None, name: None, arguments: \"{\\\"p\\\":\" }",
                "Call { index: 0, id: None, name: None, arguments: \"1}\" }"
            ]
        );
        assert_eq!(
            resp["content"][0],
            json!({"type":"thinking","thinking":"Hmm.","signature":"sig"})
        );
        assert_eq!(resp["content"][2]["input"], json!({"p": 1}));
        assert_eq!(resp["usage"], json!({"input_tokens": 10, "output_tokens": 20}));
        let (reply, cut_off, _) = crate::runtime::model::hosted::anthropic_reply(&resp, "claude").unwrap();
        assert_eq!(reply["content"], "Sure.");
        assert_eq!(
            reply["tool_calls"],
            json!([{"id": "tu_1", "name": "ls", "arguments": {"p": 1}}])
        );
        assert!(!cut_off);
        // Stopped after the thinking: no text, the signed thinking kept, cut off.
        let (resp, _) = run(Api::Anthropic { cache_ttl: "5m".into() }, stream, Some(1));
        let (reply, cut_off, _) = crate::runtime::model::hosted::anthropic_reply(&resp.unwrap(), "claude").unwrap();
        assert!(cut_off);
        assert_eq!(reply["reasoning"], "Hmm.");
        assert_eq!(reply["tool_calls"], json!([]));
    }

    #[test]
    fn responses_events_end_in_the_response() {
        let done = json!({"id":"r1","model":"gpt","status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Hi there","annotations":[]}]}],"usage":{"input_tokens":3,"output_tokens":2}});
        let stream = format!(
            "event: response.created\ndata: {}\n\nevent: response.output_text.delta\ndata: {}\n\nevent: response.output_text.delta\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
            json!({"type":"response.created","response":{"id":"r1","model":"gpt","status":"in_progress"}}),
            json!({"type":"response.output_text.delta","delta":"Hi"}),
            json!({"type":"response.output_text.delta","delta":" there"}),
            json!({"type":"response.completed","response":done}),
        );
        let api = || Api::Responses { strict_tools: false };
        let (resp, seen) = run(api(), &stream, None);
        assert_eq!(resp.unwrap(), done);
        assert_eq!(seen, ["Text(\"Hi\")", "Text(\" there\")"]);
        let (resp, _) = run(api(), &stream, Some(1));
        let (reply, cut_off, _) = crate::runtime::model::hosted::responses_reply(&resp.unwrap(), "gpt").unwrap();
        assert!(cut_off);
        assert_eq!(reply["content"], "Hi");
    }
    #[test]
    fn a_responses_function_call_streams_in_pieces() {
        let stream = r#"
data: {"type":"response.created","response":{"id":"r1","model":"m"}}

data: {"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"c1","name":"ls","arguments":""}}

data: {"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"p\":"}

data: {"type":"response.function_call_arguments.delta","output_index":1,"delta":"1}"}

"#;
        let (_, seen) = run(Api::Responses { strict_tools: false }, stream, None);
        assert_eq!(
            seen,
            [
                "Call { index: 0, id: Some(\"c1\"), name: Some(\"ls\"), arguments: \"\" }",
                "Call { index: 0, id: None, name: None, arguments: \"{\\\"p\\\":\" }",
                "Call { index: 0, id: None, name: None, arguments: \"1}\" }"
            ]
        );
    }
}
