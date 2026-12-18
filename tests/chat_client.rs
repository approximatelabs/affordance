use crate::tokenizer;
use affordance::{
    emit::Encoder,
    runtime::{Chat, GenRequest, Model, cancel::CancelToken, model::Credentials},
};
use serde_json::{Value as J, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct Fixture {
    key: PathBuf,
    enc: Arc<Encoder>,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let key = std::env::temp_dir().join(format!(
            "aff-chat-key-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&key, "KEY=local-test-key").unwrap();
        let enc = Arc::new(tokenizer::encoder());
        Self { key, enc }
    }
    fn chat(&self, url: &str) -> Chat {
        let mut c = Chat::new(url, "test", Some(Credentials::new(&self.key, "KEY")), self.enc.clone());
        c.timeout = Duration::from_secs(2);
        c
    }
    fn request(&self) -> GenRequest {
        let ids = self
            .enc
            .tok
            .encode(r#"{"messages":[{"role":"user","content":"hello"}]}"#, false)
            .unwrap()
            .get_ids()
            .to_vec();
        GenRequest::new("a", ids, 10, vec![], None, CancelToken::new())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.key);
    }
}
fn receive(stream: &mut TcpStream) -> J {
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut h = vec![];
    let mut b = [0];
    while !h.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut b).unwrap();
        h.push(b[0]);
    }
    let text = String::from_utf8(h).unwrap();
    let n: usize = text
        .lines()
        .find_map(|s| {
            s.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|s| s.trim().parse().unwrap())
        })
        .unwrap();
    let mut body = vec![0; n];
    stream.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}
fn reply(stream: &mut TcpStream, status: u16, body: &J) {
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
fn server(status: u16, body: J) -> (String, std::thread::JoinHandle<J>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let req = receive(&mut stream);
        reply(&mut stream, status, &body);
        req
    });
    (url, task)
}
fn valid(cost: f64) -> J {
    json!({"choices":[{"message":{"content":"ok"},"finish_reason":"stop"}],"usage":{"cost":cost}})
}

#[test]
fn concurrent_requests_do_not_share_a_spending_ledger() {
    let fixture = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let peer = std::thread::spawn(move || {
        // Every request is held open until all four have arrived, so all four are in flight at
        // once (30 s is only the limit for a broken run).
        let until = Instant::now() + Duration::from_secs(30);
        let mut streams = vec![];
        while streams.len() < 4 && Instant::now() < until {
            match listener.accept() {
                Ok((mut s, _)) => {
                    // On macOS an accepted socket inherits the listener's non-blocking mode.
                    s.set_nonblocking(false).unwrap();
                    receive(&mut s);
                    streams.push(s);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => panic!("{e}"),
            }
        }
        let count = streams.len();
        for mut s in streams {
            reply(&mut s, 200, &valid(0.75));
        }
        count
    });
    let chat = Arc::new(fixture.chat(&url));
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut jobs = vec![];
    for _ in 0..4 {
        let c = chat.clone();
        let b = barrier.clone();
        let req = fixture.request();
        jobs.push(std::thread::spawn(move || {
            b.wait();
            c.generate(&req)
        }));
    }
    let results: Vec<_> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
    assert_eq!(peer.join().unwrap(), 4);
    for result in results {
        assert_eq!(result.unwrap().model_meta.unwrap()["usage"], json!({"cost":0.75}));
    }
}
#[test]
fn malformed_success_is_an_error_and_http_status_sets_retryability() {
    let fixture = Fixture::new();
    for (status, body, transient) in [
        (200, json!({}), false),
        (200, json!({"usage":{"cost":0},"choices":[]}), false),
        (500, json!({}), true),
        (403, json!({}), false),
    ] {
        let (url, peer) = server(status, body);
        let chat = fixture.chat(&url);
        let error = chat.generate(&fixture.request()).unwrap_err();
        assert_eq!(error.kind.may_pass(), transient, "{error}");
        peer.join().unwrap();
    }
}
/// A 200 of only keep-alive newlines before the connection closed (a gateway whose upstream
/// dropped) is a cut exchange and is tried again. A 200 whose body is some other text (an HTML
/// page from a wrong base URL) breaks the protocol: it is refused, tried again only as often as
/// the policy's `refused` count allows (none by default), so a wrong URL fails at once.
#[test]
fn a_success_whose_body_is_not_json_is_tried_again_only_when_it_is_empty() {
    use affordance::runtime::model::FailureKind;
    let fixture = Fixture::new();
    for (body, kind, may_pass) in [
        ("\n\n\n", FailureKind::Interrupted, true),
        ("<html>bad gateway</html>", FailureKind::Refused, false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let peer = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            receive(&mut stream);
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").unwrap();
        });
        let error = fixture.chat(&url).generate(&fixture.request()).unwrap_err();
        assert_eq!(error.kind, kind, "{body:?}: {error}");
        assert_eq!(error.kind.may_pass(), may_pass, "{body:?}: {error}");
        peer.join().unwrap();
    }
}

#[test]
fn usage_is_preserved_without_requiring_provider_accounting() {
    let fixture = Fixture::new();
    for usage in [
        None,
        Some(
            json!({"cost":99999,"prompt_tokens":17,"completion_tokens":4,"prompt_tokens_details":{"cached_tokens":9},"provider_usage":{"currency":"EUR","raw":true}}),
        ),
    ] {
        let mut response = valid(0.0);
        if let Some(usage) = &usage {
            response["usage"] = usage.clone();
        } else {
            response.as_object_mut().unwrap().remove("usage");
        }
        let (url, peer) = server(200, response);
        let reply = fixture.chat(&url).generate(&fixture.request()).unwrap();
        assert_eq!(reply.model_meta.as_ref().unwrap()["usage"], usage.unwrap_or(J::Null));
        assert!(reply.model_meta.as_ref().unwrap().get("cost_usd").is_none());
        peer.join().unwrap();
    }
}
#[test]
fn per_call_sampling_cannot_override_host_owned_limits() {
    let fixture = Fixture::new();
    let chat = fixture.chat("http://127.0.0.1:1");
    let mut req = fixture.request();
    req.sampling = json!({"max_tokens":100});
    assert!(chat.generate(&req).unwrap_err().message.contains("host-owned"));
}

#[test]
fn chat_binding_and_per_call_extra_body_merge_without_overriding_owned_fields() {
    let fixture = Fixture::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let sent = receive(&mut stream);
        let body = serde_json::to_string(&valid(0.0)).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        sent
    });
    let mut chat = fixture.chat(&url);
    chat.extra_body = json!({"action_only": false, "preset": "default"});
    let mut req = fixture.request();
    req.extra_body = json!({"action_only": true, "cursor_xy": [640, 360]});
    chat.generate(&req).unwrap();
    let sent = peer.join().unwrap();
    assert_eq!(sent["action_only"], true);
    assert_eq!(sent["preset"], "default");
    assert_eq!(sent["cursor_xy"], json!([640, 360]));

    // Host-owned fields are rejected in extra_body.
    let mut bad = fixture.request();
    bad.extra_body = json!({"messages": []});
    assert!(chat.generate(&bad).unwrap_err().message.contains("host-owned"));

    // Config parser accepts extra_body on chat bindings.
    let model = affordance::runtime::model::from_config(
        &json!({
            "kind": "chat",
            "url": url,
            "model": "lumine2",
            "template_options": {"syntax": "lumine"},
            "extra_body": {"action_only": true},
            "context": "none",
        }),
        fixture.enc.clone(),
    )
    .unwrap();
    assert_eq!(
        model.binding_identity().unwrap()["client"]["extra_body"],
        json!({"action_only": true})
    );
}

#[test]
fn chat_lumine_syntax_parses_lumine_action_from_chat_json_envelope() {
    use affordance::reply::{ActionDef, ActionSet, Syntax, parse_reply_typed};
    let actions = ActionSet {
        actions: vec![ActionDef {
            name: "act".into(),
            schema: json!({"type": "object"}),
            default: None,
            code: None,
        }],
        pattern: None,
    };
    let envelope = json!({
        "reasoning": null,
        "content": "<|thought_start|>click button<|thought_end|><|action_start|>12 -4 0<|action_sep|>W<|action_sep|><|action_end|>",
        "tool_calls": []
    })
    .to_string();
    let parsed = parse_reply_typed(&envelope, Syntax::parse("chat:lumine").unwrap(), &actions, false, false);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    assert_eq!(parsed.think.as_deref(), Some("click button"));
    assert_eq!(parsed.calls.len(), 1);
    assert_eq!(parsed.calls[0].name, "act");
    assert_eq!(
        parsed.calls[0].args,
        json!({"dx": 12, "dy": -4, "wheel": 0, "keys": [["W"], []]})
    );
}

#[test]
fn model_context_template_options_override_binding_defaults_and_lumine2_has_media_metrics() {
    // 1. LumineResearch__Lumine2 ships Qwen3.5-9B media_metrics matching Lumine2-EN.
    let index: J = serde_json::from_str(include_str!("../views/index.json")).unwrap();
    let m = &index["LumineResearch__Lumine2"]["agent"]["media_metrics"];
    assert_eq!(m, &index["LumineResearch__Lumine2-EN"]["agent"]["media_metrics"]);
    assert_eq!(m["image"]["kind"], "grid");
    assert_eq!(m["image"]["cell"], 32);

    // 2. ModelContext templateOptions overrides binding template_options dynamically.
    let dir = std::env::temp_dir().join(format!("aff-mc-opts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(
        &app,
        format!(
            r#"import {{ModelContext}} from '{0}/views/lib/model.tsx';
export default function Main({{override}}) {{
  return <ModelContext templateOptions={{override}} strategy="unrolled">hello</ModelContext>;
}}"#,
            env!("CARGO_MANIFEST_DIR")
        ),
    )
    .unwrap();
    let enc = crate::tokenizer::encoder();
    let view = affordance::View::load_model(&app, "Main", &enc, "messages", &json!({"syntax": "chat"})).unwrap();
    let mut cache = affordance::emit::RunCache::new(false);
    let now = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    let harness = affordance::value::Value::from_json(&json!({
        "model": {"name": "test", "template": "messages", "template_options": {"syntax": "chat"}}
    }));
    let state_of = |v: J| -> std::rc::Rc<affordance::value::Map> {
        let mut map = affordance::value::Map::default();
        for (k, val) in v.as_object().unwrap() {
            map.insert(std::rc::Rc::from(k.as_str()), affordance::value::Value::from_json(val));
        }
        std::rc::Rc::new(map)
    };
    let r_default = view
        .render_with_harness(
            &enc,
            state_of(json!({"override": null})),
            &mut cache,
            now,
            harness.clone(),
        )
        .unwrap();
    let proto_default = r_default
        .spans
        .iter()
        .find(|s| s.label == "protocol" && s.kind == "label")
        .unwrap();
    assert_eq!(proto_default.meta["syntax"], "chat");

    let r_override = view
        .render_with_harness(
            &enc,
            state_of(json!({"override": {"syntax": "lumine"}})),
            &mut cache,
            now,
            harness,
        )
        .unwrap();
    let proto_override = r_override
        .spans
        .iter()
        .find(|s| s.label == "protocol" && s.kind == "label")
        .unwrap();
    assert_eq!(proto_override.meta["syntax"], "chat:lumine");
    let _ = std::fs::remove_dir_all(&dir);
}
