//! Real-HTTP integration tests for shared per-`quota_group` provider cooldowns and structured
//! attempt lifecycle metadata (`CallId`, `AttemptMeta`, `AttemptPhase`, `AttemptHook`), including
//! an end-to-end billing/reconciliation wrapper around stock `Chat`.
use crate::tokenizer;
use affordance::{
    emit::Encoder,
    runtime::{
        AttemptMeta, AttemptPhase, CallId, Chat, Credentials, Delta, GenReply, GenRequest, InstanceSpec,
        LocalQuotaCoordinator, Model, QuotaCoordinator, Runtime, RuntimeConfig, Window,
        cancel::CancelToken,
        model::{FailureKind, ModelError, RetryPolicy, from_config},
    },
};
use serde_json::{Value as J, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

fn messages_app(name: &str, body: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aff-quota-test-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(
        &app,
        format!(
            "import {{ MessagesApp }} from \"@affordance/template_apps/messages.tsx\";\n\
             import {{ TurnStrategy }} from \"@affordance/strategies/turn_strategy.tsx\";\n\
             function Ask({{ tag }}: {{ tag: string }}) {{\n\
               return <MessagesApp><TurnStrategy strategy=\"unrolled\" log={{[{{ kind: \"input\", content: tag }}]}} /></MessagesApp>;\n\
             }}\n\
             {body}"
        ),
    )
    .unwrap();
    app
}

fn runtime_cfg(app: &std::path::Path) -> RuntimeConfig {
    let mut cfg = RuntimeConfig::new(app);
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("views"));
    cfg
}

fn last_user_content(body: &J) -> &str {
    body["messages"]
        .as_array()
        .and_then(|msgs| msgs.iter().rev().find(|m| m["role"] == "user"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or("unknown")
}

fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aff-quota-dir-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct RawRequest {
    body: J,
}

fn read_http_request(stream: &mut TcpStream) -> Option<RawRequest> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read_exact(&mut b).is_err() {
            return None;
        }
        head.push(b[0]);
    }
    let head_str = String::from_utf8_lossy(&head);
    let content_len: usize = head_str
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    let mut body = vec![0u8; content_len];
    if content_len > 0 && stream.read_exact(&mut body).is_err() {
        return None;
    }
    let parsed = serde_json::from_slice(&body).unwrap_or(J::Null);
    Some(RawRequest { body: parsed })
}

struct RawServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl RawServer {
    fn start(handler: impl Fn(usize, RawRequest, TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handler = Arc::new(handler);
        let counter = Arc::new(AtomicUsize::new(0));
        let handle = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let handler = handler.clone();
                        let counter = counter.clone();
                        std::thread::spawn(move || {
                            if let Some(req) = read_http_request(&mut stream) {
                                let seq = counter.fetch_add(1, Ordering::SeqCst);
                                handler(seq, req, stream);
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        RawServer {
            url,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for RawServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn chat_ok_json(id: &str, text: &str, usage: J) -> String {
    let body = json!({
        "id": id,
        "model": "test-model",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
        "usage": usage,
    })
    .to_string();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Request-Id: req-{id}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn chat_request(enc: &Encoder, prompt: &str) -> GenRequest {
    let doc = json!({"messages": [{"role": "user", "content": prompt}], "tools": []});
    let ids = enc
        .tok
        .encode(format!("{doc}\n").as_str(), false)
        .unwrap()
        .get_ids()
        .to_vec();
    GenRequest::new("client-1", ids, 32, vec![], None, CancelToken::new())
}

fn chat_client(url: &str, enc: Arc<Encoder>) -> Chat {
    let mut c = Chat::new(&format!("{url}/v1"), "test-model", None, enc);
    c.window = Window::Configured(4096);
    c.timeout = Duration::from_secs(10);
    c.retry = RetryPolicy {
        for_ms: Some(15_000),
        wait_ms: (50, 200),
        ..RetryPolicy::default()
    };
    c
}

#[test]
fn shared_cooldown_blocks_peer_agent_and_recovers_via_single_probe() {
    let enc = Arc::new(tokenizer::encoder());
    let arrivals: Arc<Mutex<Vec<(String, Instant)>>> = Default::default();
    let other_arrivals: Arc<Mutex<Vec<Instant>>> = Default::default();
    let first_429_at: Arc<Mutex<Option<Instant>>> = Default::default();
    let probe_head_sent = Arc::new(AtomicBool::new(false));
    let probe_release = Arc::new(AtomicBool::new(false));
    let probe_saw_concurrent_before_head = Arc::new(AtomicBool::new(false));
    let probe_in_head_wait = Arc::new(AtomicBool::new(false));

    let arrivals_s = arrivals.clone();
    let first_429_s = first_429_at.clone();
    let probe_head_s = probe_head_sent.clone();
    let probe_rel_s = probe_release.clone();
    let probe_conc_s = probe_saw_concurrent_before_head.clone();
    let probe_wait_s = probe_in_head_wait.clone();

    let shared_server = RawServer::start(move |seq, req, mut stream| {
        let tag = last_user_content(&req.body).to_string();
        let now = Instant::now();
        arrivals_s.lock().unwrap().push((tag.clone(), now));
        if seq == 0 {
            *first_429_s.lock().unwrap() = Some(now);
            let body = r#"{"error":{"message":"rate limited"}}"#;
            let resp = format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
        if seq == 1 {
            // Probe request: hold briefly BEFORE sending headers to confirm no peer slips in
            // while the group is in `Probing`, then send 200 SSE headers and hold the stream open
            // briefly to confirm peers are released at `ResponseHead` without waiting for EOF.
            probe_wait_s.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(120));
            probe_wait_s.store(false, Ordering::SeqCst);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: req-probe\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.flush();
            probe_head_s.store(true, Ordering::SeqCst);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !probe_rel_s.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let chunk = format!(
                "data: {}\n\ndata: [DONE]\n\n",
                json!({"id": "gen-probe", "model": "test-model", "choices": [{"index": 0, "delta": {"content": "ok-probe"}, "finish_reason": "stop"}]})
            );
            let _ = stream.write_all(chunk.as_bytes());
            return;
        }
        if probe_wait_s.load(Ordering::SeqCst) {
            probe_conc_s.store(true, Ordering::SeqCst);
        }
        // Peer arrived after probe's 200 ResponseHead: let probe finish streaming too!
        probe_rel_s.store(true, Ordering::SeqCst);
        let chunk = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id": format!("gen-{seq}"), "model": "test-model", "choices": [{"index": 0, "delta": {"content": format!("ok-{tag}")}, "finish_reason": "stop"}]})
        );
        let _ = stream.write_all(chunk.as_bytes());
    });

    let other_s = other_arrivals.clone();
    let other_server = RawServer::start(move |_, _, mut stream| {
        other_s.lock().unwrap().push(Instant::now());
        let _ = stream.write_all(
            chat_ok_json("other", "ok-other", json!({"prompt_tokens": 1, "completion_tokens": 1})).as_bytes(),
        );
    });

    let app = messages_app(
        "shared-cooldown",
        r#"
export default function Main({ tag, delayMs }: { tag: string; delayMs?: number }) {
  const [out, setOut] = useState(null, "out");
  useEffect(() => {
    (async () => {
      if (delayMs) await harness.wait({ ms: delayMs });
      const r = await model(<Ask tag={tag} />, { max_new: 16 });
      setOut(r.text);
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag={out ?? "pending"} />;
}
"#,
    );

    let mut shared_chat = chat_client(&shared_server.url, enc.clone());
    shared_chat.stream = true;
    shared_chat.quota_group = Some("openrouter".into());

    let mut other_chat = chat_client(&other_server.url, enc.clone());
    other_chat.quota_group = Some("other-provider".into());

    let mut cfg = runtime_cfg(&app);
    cfg.workers = 2;
    cfg.model_threads = 8;
    let mut rt = Runtime::new(cfg, enc.clone(), Arc::new(shared_chat));
    rt.bind_model("other", enc.clone(), Arc::new(other_chat));

    // Agent A fires immediately and triggers 429; Agents B and C start 60 ms later (during cooldown);
    // Agent Other runs on an unrelated quota group during the same cooldown.
    rt.add_instance(InstanceSpec::new("agent-a", json!({"tag": "a", "delayMs": 0})))
        .unwrap();
    rt.add_instance(InstanceSpec::new("agent-b", json!({"tag": "b", "delayMs": 60})))
        .unwrap();
    rt.add_instance(InstanceSpec::new("agent-c", json!({"tag": "c", "delayMs": 60})))
        .unwrap();
    let mut other_spec = InstanceSpec::new("agent-other", json!({"tag": "other", "delayMs": 80}));
    other_spec.model = Some("other".into());
    rt.add_instance(other_spec).unwrap();

    let control = rt.control();
    let observed_cooling = Arc::new(AtomicBool::new(false));
    let obs_flag = observed_cooling.clone();
    let status_thread = std::thread::spawn(move || {
        for _ in 0..80 {
            let st = control.status();
            if st["cooldowns"]["openrouter"]["state"] == "cooling" {
                obs_flag.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });

    let report = rt.run().unwrap();
    let _ = status_thread.join();
    assert!(report.complete, "all agents should finish: {:?}", report.instances);

    let t429 = first_429_at.lock().unwrap().expect("first 429 recorded");
    let log = arrivals.lock().unwrap().clone();
    assert_eq!(log.len(), 4, "1 initial 429 + 3 successful calls: {log:?}");

    // Every request after the initial 429 must wait for the 1s cooldown!
    for (tag, at) in &log[1..] {
        let delta = at.saturating_duration_since(t429);
        assert!(
            delta >= Duration::from_millis(850),
            "peer {tag} fired too early during 1s cooldown: {delta:?}"
        );
    }

    // No peer slipped through while the single probe was waiting for response headers.
    assert!(
        !probe_saw_concurrent_before_head.load(Ordering::SeqCst),
        "only a single probe may run before ResponseHead arrives"
    );
    assert!(probe_head_sent.load(Ordering::SeqCst));
    assert!(
        probe_release.load(Ordering::SeqCst),
        "queued peers should be released as soon as the probe's 200 ResponseHead arrives (while streaming)"
    );

    // Unrelated quota group completed well before the 1s cooldown ended.
    let other_at = other_arrivals.lock().unwrap()[0];
    assert!(
        other_at.saturating_duration_since(t429) < Duration::from_millis(600),
        "unrelated quota_group should not be blocked by openrouter cooldown"
    );
    assert!(
        observed_cooling.load(Ordering::SeqCst),
        "Control::status should surface active cooldowns"
    );
}

#[test]
fn truncated_429_body_still_records_cooldown_at_response_head() {
    let enc = Arc::new(tokenizer::encoder());
    let arrivals: Arc<Mutex<Vec<Instant>>> = Default::default();
    let arrivals_s = arrivals.clone();

    let server = RawServer::start(move |seq, _, mut stream| {
        arrivals_s.lock().unwrap().push(Instant::now());
        if seq == 0 {
            // Send 429 + Retry-After: 1 with a declared Content-Length of 500 bytes, write only
            // 10 bytes, and close immediately so body reading fails with EOF.
            let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nX-Request-Id: req-trunc\r\nContent-Length: 500\r\nConnection: close\r\n\r\n{\"error\":";
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
        let _ = stream
            .write_all(chat_ok_json("ok", "recovered", json!({"prompt_tokens": 1, "completion_tokens": 1})).as_bytes());
    });

    // Direct client check: AttemptMeta still has ResponseHead, status 429, rate_limited true, request_id.
    let direct = chat_client(&server.url, enc.clone());
    let mut req = chat_request(&enc, "direct");
    let seen = Arc::new(Mutex::new(Vec::<AttemptMeta>::new()));
    let seen_c = seen.clone();
    req.with_attempt_hook(move |m| seen_c.lock().unwrap().push(m.clone()));
    let err = direct.generate(&req).unwrap_err();
    let meta = err
        .attempt
        .as_deref()
        .expect("truncated 429 error must carry AttemptMeta");
    assert_eq!(meta.phase, AttemptPhase::ResponseHead);
    assert_eq!(meta.status, Some(429));
    assert!(meta.rate_limited);
    assert_eq!(meta.request_id.as_deref(), Some("req-trunc"));
    assert_eq!(meta.retry_after_ms, Some(1000));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|m| m.rate_limited && m.status == Some(429)),
        "on_attempt must fire at ResponseHead before body read fails"
    );

    // Runtime check: a truncated 429 on agent-a still cools agent-b in the same quota_group.
    let arrivals2: Arc<Mutex<Vec<Instant>>> = Default::default();
    let arrivals2_s = arrivals2.clone();
    let server2 = RawServer::start(move |seq, _, mut stream| {
        arrivals2_s.lock().unwrap().push(Instant::now());
        if seq == 0 {
            let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 500\r\nConnection: close\r\n\r\n{\"cut";
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
        let _ = stream
            .write_all(chat_ok_json("ok2", "done", json!({"prompt_tokens": 1, "completion_tokens": 1})).as_bytes());
    });

    let app = messages_app(
        "trunc-429",
        r#"
export default function Main({ delayMs }: { delayMs?: number }) {
  useEffect(() => {
    (async () => {
      if (delayMs) await harness.wait({ ms: delayMs });
      const r = await model(<Ask tag="hi" />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag="ok" />;
}
"#,
    );
    let mut c = chat_client(&server2.url, enc.clone());
    c.quota_group = Some("trunc-group".into());
    let mut rt = Runtime::new(runtime_cfg(&app), enc.clone(), Arc::new(c));
    rt.add_instance(InstanceSpec::new("a", json!({"delayMs": 0}))).unwrap();
    rt.add_instance(InstanceSpec::new("b", json!({"delayMs": 60}))).unwrap();
    let report = rt.run().unwrap();
    assert!(report.complete);
    let log = arrivals2.lock().unwrap().clone();
    assert_eq!(log.len(), 3);
    assert!(
        log[1].saturating_duration_since(log[0]) >= Duration::from_millis(850),
        "peer fired during cooldown after truncated 429: {:?}",
        log[1].saturating_duration_since(log[0])
    );
}

#[test]
fn second_429_on_probe_extends_cooldown_and_model_inflight_recheck_holds_queued_jobs() {
    let enc = Arc::new(tokenizer::encoder());
    let arrivals: Arc<Mutex<Vec<Instant>>> = Default::default();
    let arrivals_s = arrivals.clone();

    let server = RawServer::start(move |seq, _, mut stream| {
        arrivals_s.lock().unwrap().push(Instant::now());
        if seq == 0 || seq == 1 {
            // Both initial call AND the first recovery probe return 429 Retry-After: 1.
            let body = r#"{"error":{"message":"still limited"}}"#;
            let resp = format!(
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
        let _ =
            stream.write_all(chat_ok_json("ok", "ok", json!({"prompt_tokens": 1, "completion_tokens": 1})).as_bytes());
    });

    let app = messages_app(
        "probe-429-and-inflight",
        r#"
export default function Main({ tag }: { tag: string }) {
  useEffect(() => {
    (async () => {
      const r = await model(<Ask tag={tag} />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag={tag} />;
}
"#,
    );

    let mut c = chat_client(&server.url, enc.clone());
    c.quota_group = Some("limited".into());
    let mut cfg = runtime_cfg(&app);
    // Intentionally set model_inflight > model_threads so agents 2 and 3 sit in model_pool's queue
    // when agent 1 records the first 429.
    cfg.model_threads = 1;
    cfg.model_inflight = Some(4);
    let mut rt = Runtime::new(cfg, enc.clone(), Arc::new(c));
    for tag in ["a", "b", "c"] {
        rt.add_instance(InstanceSpec::new(tag, json!({"tag": tag}))).unwrap();
    }
    let report = rt.run().unwrap();
    assert!(report.complete);

    let log = arrivals.lock().unwrap().clone();
    assert_eq!(log.len(), 5, "two 429s + three successes: {log:?}");
    assert!(
        log[1].saturating_duration_since(log[0]) >= Duration::from_millis(850),
        "first cooldown violated (model_inflight > model_threads re-check): {:?}",
        log[1].saturating_duration_since(log[0])
    );
    assert!(
        log[2].saturating_duration_since(log[1]) >= Duration::from_millis(850),
        "second 429 on probe must extend cooldown before third request: {:?}",
        log[2].saturating_duration_since(log[1])
    );
}

#[test]
fn inconclusive_probe_hands_off_single_probe_without_reopening() {
    let enc = Arc::new(tokenizer::encoder());
    let attempts = Arc::new(AtomicUsize::new(0));
    let concurrent_during_probe2 = Arc::new(AtomicBool::new(false));
    let probe2_waiting = Arc::new(AtomicBool::new(false));

    struct FlakyProbeModel {
        attempts: Arc<AtomicUsize>,
        probe2_waiting: Arc<AtomicBool>,
        concurrent_during_probe2: Arc<AtomicBool>,
        enc: Arc<Encoder>,
    }
    impl Model for FlakyProbeModel {
        fn quota_group(&self) -> Option<&str> {
            Some("flaky-group")
        }
        fn retry(&self) -> RetryPolicy {
            RetryPolicy {
                for_ms: Some(15_000),
                wait_ms: (30, 100),
                ..RetryPolicy::default()
            }
        }
        fn generate(&self, req: &GenRequest) -> Result<GenReply, ModelError> {
            let n = self.attempts.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                // Probe 1 fails Unsent (no ResponseHead): must be Inconclusive, NOT Recovered!
                return Err(ModelError::of(FailureKind::Unreachable, "dns failed").with_attempt(AttemptMeta::unsent()));
            }
            if n == 1 {
                // Probe 2 waits briefly before reporting ResponseHead: no third agent should enter yet!
                self.probe2_waiting.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(120));
                self.probe2_waiting.store(false, Ordering::SeqCst);
            } else if self.probe2_waiting.load(Ordering::SeqCst) {
                self.concurrent_during_probe2.store(true, Ordering::SeqCst);
            }
            let head = AttemptMeta {
                phase: AttemptPhase::ResponseHead,
                status: Some(200),
                request_id: Some(format!("r-{n}")),
                generation_id: Some(format!("g-{n}")),
                retry_after_ms: None,
                rate_limited: false,
                usage: None,
            };
            req.observe_attempt(&head);
            let ids = self
                .enc
                .tok
                .encode(r#"{"reasoning":"","content":"ok","tool_calls":[]}"#, false)
                .unwrap()
                .get_ids()
                .to_vec();
            Ok(GenReply {
                ids,
                attempt: Some(AttemptMeta {
                    phase: AttemptPhase::Complete,
                    ..head
                }),
                ..Default::default()
            })
        }
    }

    let coord = Arc::new(LocalQuotaCoordinator::new());
    // Seed a short cooldown so the first admitted call is a probe.
    coord.record_rate_limit("flaky-group", Instant::now(), Some(Duration::from_millis(80)));

    let app = messages_app(
        "inconclusive-probe",
        r#"
export default function Main({ tag }: { tag: string }) {
  useEffect(() => {
    (async () => {
      const r = await model(<Ask tag={tag} />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag={tag} />;
}
"#,
    );
    let mut cfg = runtime_cfg(&app);
    cfg.quota = Some(coord);
    cfg.model_threads = 6;
    let model = Arc::new(FlakyProbeModel {
        attempts: attempts.clone(),
        probe2_waiting: probe2_waiting.clone(),
        concurrent_during_probe2: concurrent_during_probe2.clone(),
        enc: enc.clone(),
    });
    let mut rt = Runtime::new(cfg, enc.clone(), model);
    for tag in ["a", "b", "c"] {
        rt.add_instance(InstanceSpec::new(tag, json!({"tag": tag}))).unwrap();
    }
    let report = rt.run().unwrap();
    assert!(report.complete);
    assert!(
        !concurrent_during_probe2.load(Ordering::SeqCst),
        "an Unsent probe failure must pass the single probe to the next caller without reopening the group"
    );
}

#[test]
fn abort_evicts_call_parked_in_cooldown_immediately_without_sending() {
    let enc = Arc::new(tokenizer::encoder());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_s = hits.clone();
    let server = RawServer::start(move |_, _, mut stream| {
        hits_s.fetch_add(1, Ordering::SeqCst);
        let _ = stream.write_all(chat_ok_json("never", "never", json!({})).as_bytes());
    });

    let app = messages_app(
        "abort-in-cooldown",
        r#"
export default function Main() {
  const [out, setOut] = useState(null, "out");
  useEffect(() => {
    (async () => {
      const r = await model(<Ask tag="parked" />, { max_new: 16, signal: AbortSignal.timeout(120) });
      setOut({ text: r.text, aborted: !!r.aborted });
      harness.stop({ text: r.text, aborted: !!r.aborted });
    })();
  }, []);
  return <Ask tag="parked" />;
}
"#,
    );

    let coord = Arc::new(LocalQuotaCoordinator::new());
    // 30-second cooldown: if Abort did not evict queued calls from ModelGate, this test would hang!
    coord.record_rate_limit("long-cool", Instant::now(), Some(Duration::from_secs(30)));

    let mut c = chat_client(&server.url, enc.clone());
    c.quota_group = Some("long-cool".into());
    let mut cfg = runtime_cfg(&app);
    cfg.quota = Some(coord);
    let mut rt = Runtime::new(cfg, enc.clone(), Arc::new(c));
    rt.add_instance(InstanceSpec::new("parked", json!({}))).unwrap();

    let started = Instant::now();
    let report = rt.run().unwrap();
    let elapsed = started.elapsed();

    assert!(report.complete);
    assert_eq!(report.instances[0].stopped, Some(json!({"text": "", "aborted": true})));
    assert!(
        elapsed < Duration::from_secs(3),
        "aborted call parked in 30s cooldown took {elapsed:?}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "evicted call must never hit the provider"
    );
}

#[test]
fn advisory_cooldowns_survive_restore_while_replay_ignores_them() {
    let enc = Arc::new(tokenizer::encoder());
    let dir = temp_dir("restore-cooldown");
    let app = messages_app(
        "restore-cooldown",
        r#"
export default function Main({ tag }: { tag: string }) {
  useEffect(() => {
    (async () => {
      const r = await model(<Ask tag={tag} />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag={tag} />;
}
"#,
    );

    // Run 1: "completed" finishes immediately on an unrelated binding; "pending" hits 429 Retry-After: 2
    // on "persisted-group", and we close the run before the 2s retry fires so "pending" stays outstanding
    // and cooldowns.json is written.
    let run1_t429 = Arc::new(Mutex::new(None::<Instant>));
    let run1_t429_s = run1_t429.clone();
    let server1 = RawServer::start(move |_, req, mut stream| {
        let tag = last_user_content(&req.body);
        if tag == "completed" {
            let _ = stream.write_all(
                chat_ok_json(
                    "done1",
                    "already-done",
                    json!({"prompt_tokens": 1, "completion_tokens": 1}),
                )
                .as_bytes(),
            );
            return;
        }
        *run1_t429_s.lock().unwrap() = Some(Instant::now());
        let body = r#"{"error":{"message":"slow down"}}"#;
        let resp = format!(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    });

    let mut c1 = chat_client(&server1.url, enc.clone());
    c1.quota_group = Some("persisted-group".into());
    // Retry delay shorter than the 2s provider cooldown so Run 2's restore tests cooldown persistence.
    c1.retry = RetryPolicy {
        for_ms: Some(30_000),
        wait_ms: (100, 100),
        ..RetryPolicy::default()
    };
    let c1_other = chat_client(&server1.url, enc.clone());

    let mut cfg1 = runtime_cfg(&app);
    cfg1.dir = Some(dir.clone());
    let mut rt1 = Runtime::new(cfg1, enc.clone(), Arc::new(c1));
    rt1.bind_model("done-model", enc.clone(), Arc::new(c1_other));
    let mut done_spec = InstanceSpec::new("completed", json!({"tag": "completed"}));
    done_spec.model = Some("done-model".into());
    rt1.add_instance(done_spec).unwrap();
    rt1.add_instance(InstanceSpec::new("pending", json!({"tag": "pending"})))
        .unwrap();

    let ctrl1 = rt1.control();
    let t429_watch = run1_t429.clone();
    let closer = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let st = ctrl1.status();
            let done_stopped = st["instances"]
                .as_array()
                .is_some_and(|a| a.iter().any(|i| i["id"] == "completed" && i["state"] == "stopped"));
            if t429_watch.lock().unwrap().is_some() && done_stopped {
                ctrl1.close(Duration::from_millis(200));
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let report1 = rt1.run().unwrap();
    let _ = closer.join();
    assert!(!report1.complete, "pending agent should still be outstanding");
    assert!(
        dir.join("cooldowns.json").exists(),
        "advisory cooldowns.json should be persisted"
    );
    let t429 = run1_t429.lock().unwrap().expect("429 occurred in run 1");

    // Run 2: restore from disk. "completed" replays from journal with zero network calls;
    // "pending" must wait out the remaining ~2s cooldown loaded from cooldowns.json!
    let run2_calls: Arc<Mutex<Vec<(String, Instant)>>> = Default::default();
    let run2_calls_s = run2_calls.clone();
    let server2 = RawServer::start(move |_, req, mut stream| {
        let tag = last_user_content(&req.body).to_string();
        run2_calls_s.lock().unwrap().push((tag, Instant::now()));
        let _ = stream.write_all(
            chat_ok_json(
                "resumed",
                "resumed-ok",
                json!({"prompt_tokens": 1, "completion_tokens": 1}),
            )
            .as_bytes(),
        );
    });

    let mut c2 = chat_client(&server2.url, enc.clone());
    c2.quota_group = Some("persisted-group".into());
    let c2_other = chat_client(&server2.url, enc.clone());

    let mut cfg2 = runtime_cfg(&app);
    cfg2.dir = Some(dir.clone());
    let mut rt2 = Runtime::restore(cfg2, enc.clone(), Arc::new(c2)).unwrap();
    rt2.bind_model("done-model", enc.clone(), Arc::new(c2_other));
    let report2 = rt2.run().unwrap();
    assert!(report2.complete);

    let calls2 = run2_calls.lock().unwrap().clone();
    assert_eq!(
        calls2.len(),
        1,
        "replayed completed agent must make zero HTTP calls: {calls2:?}"
    );
    assert_eq!(calls2[0].0, "pending");
    let total_wait = calls2[0].1.saturating_duration_since(t429);
    assert!(
        total_wait >= Duration::from_millis(1800),
        "restored call should honor remaining persisted cooldown: waited {total_wait:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quota_group_config_validation_and_replay_identity_exclusion() {
    let enc = Arc::new(tokenizer::encoder());
    let base = json!({
        "kind": "chat",
        "url": "http://127.0.0.1:9999/v1",
        "model": "gpt-test",
        "context": 4096
    });
    let mut with_group = base.clone();
    with_group["quota_group"] = json!("openrouter");

    let m1 = from_config(&base, enc.clone()).unwrap();
    let m2 = from_config(&with_group, enc.clone()).unwrap();
    assert_eq!(m1.quota_group(), None);
    assert_eq!(m2.quota_group(), Some("openrouter"));
    assert_eq!(
        m1.replay_identity(),
        m2.replay_identity(),
        "quota_group is operational scheduling config and must not alter replay_identity"
    );

    let mut bad = base.clone();
    bad["quota_group"] = json!("");
    assert!(
        from_config(&bad, enc).is_err(),
        "empty quota_group must fail config validation"
    );
}

#[test]
fn attempt_meta_distinguishes_pre_stream_400_mid_stream_disconnect_rate_limit_and_raw_usage() {
    let enc = Arc::new(tokenizer::encoder());
    let key_file = std::env::temp_dir().join(format!("aff-attempt-meta-key-{}.env", std::process::id()));
    std::fs::write(&key_file, "API_KEY=sk-secret-value-1234567890\n").unwrap();

    // 1. Pre-stream HTTP 400 with x-request-id
    let s400 = RawServer::start(|_, _, mut stream| {
        let body = r#"{"error":{"message":"bad request sk-secret-value-1234567890"}}"#;
        let resp = format!(
            "HTTP/1.1 400 Bad Request\r\nX-Request-Id: req-400-sk-secret-value-1234567890\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    });
    let mut c400 = Chat::new(
        &format!("{}/v1", s400.url),
        "test-model",
        Some(Credentials::new(&key_file, "API_KEY")),
        enc.clone(),
    );
    c400.window = Window::Configured(4096);
    let mut req = chat_request(&enc, "bad");
    let seen400 = Arc::new(Mutex::new(Vec::<AttemptMeta>::new()));
    let s400_c = seen400.clone();
    req.with_attempt_hook(move |m| s400_c.lock().unwrap().push(m.clone()));
    let err400 = c400.generate(&req).unwrap_err();
    let meta400 = err400.attempt.as_deref().expect("400 carries AttemptMeta");
    assert_eq!(meta400.phase, AttemptPhase::ResponseHead);
    assert_eq!(meta400.status, Some(400));
    assert_eq!(meta400.generation_id, None);
    assert!(!meta400.rate_limited);
    assert!(
        meta400
            .request_id
            .as_deref()
            .is_some_and(|r| r.contains("[redacted]") && !r.contains("sk-secret-value")),
        "echoed credentials in trace header must be redacted: {:?}",
        meta400.request_id
    );
    assert_eq!(seen400.lock().unwrap().len(), 1);

    // 2. Mid-stream SSE disconnect after generation_id arrives: hook fires BEFORE disconnect!
    let s_mid = RawServer::start(|_, _, mut stream| {
        let head =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: req-mid\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let chunk = format!(
            "data: {}\n\n",
            json!({"id": "gen-mid-123", "model": "test-model", "choices": [{"index": 0, "delta": {"content": "Hel"}}]})
        );
        let _ = stream.write_all(chunk.as_bytes());
        let _ = stream.flush();
        // Abrupt EOF without finish_reason or [DONE].
    });
    let mut c_mid = chat_client(&s_mid.url, enc.clone());
    c_mid.stream = true;
    let mut req_mid = chat_request(&enc, "stream-drop");
    let events_mid = Arc::new(Mutex::new(Vec::<AttemptMeta>::new()));
    let em_c = events_mid.clone();
    req_mid.with_attempt_hook(move |m| em_c.lock().unwrap().push(m.clone()));
    let err_mid = c_mid.generate(&req_mid).unwrap_err();
    assert_eq!(err_mid.kind, FailureKind::Interrupted);
    let meta_mid = err_mid
        .attempt
        .as_deref()
        .expect("mid-stream error carries AttemptMeta");
    assert_eq!(meta_mid.phase, AttemptPhase::Streaming);
    assert_eq!(meta_mid.status, Some(200));
    assert_eq!(meta_mid.request_id.as_deref(), Some("req-mid"));
    assert_eq!(meta_mid.generation_id.as_deref(), Some("gen-mid-123"));
    let evs = events_mid.lock().unwrap().clone();
    assert!(
        evs.len() >= 2
            && evs[0].phase == AttemptPhase::ResponseHead
            && evs[1].generation_id.as_deref() == Some("gen-mid-123"),
        "expected ResponseHead then generation_id observation before drop: {evs:?}"
    );

    // 3. Mid-stream SSE error chunk carrying generation_id and rate_limit_error
    let s_err_ev = RawServer::start(|_, _, mut stream| {
        let payload = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {}\n\n",
            json!({"id": "gen-rl-9", "error": {"type": "rate_limit_error", "message": "too fast"}})
        );
        let _ = stream.write_all(payload.as_bytes());
    });
    let mut c_err_ev = chat_client(&s_err_ev.url, enc.clone());
    c_err_ev.stream = true;
    let err_ev = c_err_ev.generate(&chat_request(&enc, "rl-stream")).unwrap_err();
    assert_eq!(err_ev.kind, FailureKind::Busy);
    let meta_ev = err_ev.attempt.as_deref().unwrap();
    assert_eq!(meta_ev.generation_id.as_deref(), Some("gen-rl-9"));
    assert!(meta_ev.rate_limited);

    // 4. Anthropic raw usage preserved BEFORE anthropic_reply normalization, AND panicking hook caught!
    let s_anth = RawServer::start(|_, _, mut stream| {
        let body = json!({
            "id": "msg_raw_1",
            "type": "message",
            "role": "assistant",
            "model": "claude-test",
            "content": [{"type": "text", "text": "hello"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 12, "output_tokens": 5, "cost": 0.0042}
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nAnthropic-Request-Id: req-anth-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    });
    let mut c_anth = Chat::anthropic(&s_anth.url, "claude-test", None, enc.clone());
    c_anth.window = Window::Configured(4096);
    let mut req_anth = chat_request(&enc, "anth");
    let second_hook_ran = Arc::new(AtomicBool::new(false));
    let shr = second_hook_ran.clone();
    req_anth.with_attempt_hook(|_| panic!("observer bug must not drop paid reply"));
    req_anth.with_attempt_hook(move |m| {
        if m.phase == AttemptPhase::Complete {
            shr.store(true, Ordering::SeqCst);
        }
    });
    let reply_anth = c_anth.generate(&req_anth).expect("panicking hook must not fail call");
    assert!(second_hook_ran.load(Ordering::SeqCst), "chained hook must still run");
    let meta_anth = reply_anth.attempt.as_ref().expect("reply carries AttemptMeta");
    assert_eq!(meta_anth.phase, AttemptPhase::Complete);
    assert_eq!(meta_anth.status, Some(200));
    assert_eq!(meta_anth.request_id.as_deref(), Some("req-anth-1"));
    assert_eq!(meta_anth.generation_id.as_deref(), Some("msg_raw_1"));
    let raw_usage = meta_anth.usage.as_ref().expect("raw usage preserved");
    assert_eq!(raw_usage["input_tokens"], 12);
    assert_eq!(raw_usage["cost"], 0.0042);
    assert!(
        raw_usage.get("prompt_tokens").is_none(),
        "AttemptMeta.usage must hold raw pre-normalization usage: {raw_usage}"
    );

    // 5. Pre-head AbortSignal on streaming Chat never synthesizes fake status Some(200).
    let s_stall = RawServer::start(|_, _, _stream| {
        std::thread::sleep(Duration::from_secs(2));
    });
    let mut c_stall = chat_client(&s_stall.url, enc.clone());
    c_stall.stream = true;
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        cancel_bg.cancel_by_signal("aborted before headers");
    });
    let mut req_stall = chat_request(&enc, "stall");
    req_stall.cancel = cancel;
    let reply_aborted = c_stall
        .generate_stream(&req_stall, &mut |_| true)
        .expect("signal abort during TTFT resolves as empty aborted reply");
    assert!(reply_aborted.aborted);
    let meta_aborted = reply_aborted.attempt.as_ref().unwrap();
    assert_eq!(
        meta_aborted.status, None,
        "pre-head abort must not fabricate status 200"
    );
    assert!(meta_aborted.phase <= AttemptPhase::PossiblySent);

    let _ = std::fs::remove_file(&key_file);
}

/// Example host-side billing/reconciliation wrapper around stock `Arc<Chat>` (no custom HTTP client).
/// Reserves funds once per logical call (`CallId::logical_key()`), persists provider `generation_id`
/// via `on_attempt` before a mid-stream disconnect, defers uncertain attempts via Affordance's retry
/// scheduler (`FailureKind::Busy` with `rate_limited: false`, so peer agents on the same
/// `quota_group` are NOT cooled), reconciles against a provider billing lookup, and settles once.
struct BillingModel {
    inner: Arc<dyn Model>,
    ledger: Arc<Mutex<Ledger>>,
}

#[derive(Default)]
struct Ledger {
    reserved: HashMap<(String, u64, u64, usize), u64>,
    uncertain: HashMap<(String, u64, u64, usize), String>,
    settled_generations: Vec<String>,
    total_charged_cents: u64,
    seen_calls: Vec<CallId>,
}

impl BillingModel {
    fn key(call: &CallId) -> (String, u64, u64, usize) {
        (call.instance.clone(), call.incarnation, call.handler, call.effect)
    }

    fn execute(
        &self,
        req: &GenRequest,
        run: impl FnOnce(&GenRequest) -> Result<GenReply, ModelError>,
    ) -> Result<GenReply, ModelError> {
        let call = req.call.clone().expect("runtime always populates CallId");
        let logical = Self::key(&call);
        {
            let mut l = self.ledger.lock().unwrap();
            l.seen_calls.push(call.clone());
            // Reconcile any previously uncertain generation before dispatching a new attempt.
            if let Some(gen_id) = l.uncertain.remove(&logical) {
                // Simulated lookup of provider billing record for `gen_id`: settle partial charge once.
                l.settled_generations.push(gen_id);
                l.total_charged_cents += 3;
            }
            // Reserve budget once per logical call (not re-reserved on retries or restores).
            l.reserved.entry(logical.clone()).or_insert(10);
        }

        let live_gen = Arc::new(Mutex::new(None::<String>));
        let live_gen_hook = live_gen.clone();
        let mut wrapped_req = req.clone();
        wrapped_req.with_attempt_hook(move |meta| {
            if let Some(gen_id) = &meta.generation_id {
                *live_gen_hook.lock().unwrap() = Some(gen_id.clone());
            }
        });

        match run(&wrapped_req) {
            Ok(reply) => {
                let mut l = self.ledger.lock().unwrap();
                l.reserved.remove(&logical);
                let gen_id = reply
                    .attempt
                    .as_ref()
                    .and_then(|a| a.generation_id.clone())
                    .or_else(|| live_gen.lock().unwrap().clone())
                    .unwrap_or_else(|| "unknown".into());
                let cents = reply
                    .attempt
                    .as_ref()
                    .and_then(|a| a.usage.as_ref())
                    .and_then(|u| u["cost_cents"].as_u64())
                    .unwrap_or(5);
                l.settled_generations.push(gen_id);
                l.total_charged_cents += cents;
                Ok(reply)
            }
            Err(err) => {
                let phase = err.attempt.as_deref().map(|a| a.phase);
                let gen_id = err
                    .attempt
                    .as_deref()
                    .and_then(|a| a.generation_id.clone())
                    .or_else(|| live_gen.lock().unwrap().clone());
                if phase.is_some_and(|p| p >= AttemptPhase::Streaming)
                    && let Some(gen_id) = gen_id
                {
                    // Uncertain mid-stream disconnect: record generation_id for reconciliation and
                    // ask Affordance's retry scheduler to come back in 80 ms. `attempt: None` (not
                    // `rate_limited: true`), so peer agents in the same quota_group are NOT cooled!
                    self.ledger.lock().unwrap().uncertain.insert(logical, gen_id);
                    let mut deferred = ModelError::of(FailureKind::Busy, "deferring for generation reconciliation");
                    deferred.retry_after = Some(Duration::from_millis(80));
                    return Err(deferred);
                }
                if phase == Some(AttemptPhase::Unsent) || err.attempt.as_deref().and_then(|a| a.status) == Some(400) {
                    self.ledger.lock().unwrap().reserved.remove(&logical);
                }
                Err(err)
            }
        }
    }
}

impl Model for BillingModel {
    fn validate(&self) -> Result<(), ModelError> {
        self.inner.validate()
    }
    fn template(&self) -> Option<affordance::runtime::model::ModelTemplate> {
        self.inner.template()
    }
    fn context(&self) -> Option<usize> {
        self.inner.context()
    }
    fn retry(&self) -> RetryPolicy {
        self.inner.retry()
    }
    fn binding_identity(&self) -> Option<J> {
        self.inner.binding_identity()
    }
    fn quota_group(&self) -> Option<&str> {
        self.inner.quota_group()
    }
    fn generate(&self, req: &GenRequest) -> Result<GenReply, ModelError> {
        self.execute(req, |r| self.inner.generate(r))
    }
    fn generate_stream(
        &self,
        req: &GenRequest,
        on_tokens: &mut dyn FnMut(Delta<'_>) -> bool,
    ) -> Result<GenReply, ModelError> {
        self.execute(req, |r| self.inner.generate_stream(r, on_tokens))
    }
}

#[test]
fn call_id_stability_and_billing_wrapper_reconcile_without_cooling_peers() {
    let enc = Arc::new(tokenizer::encoder());
    let peer_arrivals: Arc<Mutex<Vec<Instant>>> = Default::default();
    let disconnect_at: Arc<Mutex<Option<Instant>>> = Default::default();
    let peer_arrivals_s = peer_arrivals.clone();
    let disconnect_s = disconnect_at.clone();

    let server = RawServer::start(move |seq, req, mut stream| {
        let tag = last_user_content(&req.body);
        if tag == "peer" {
            peer_arrivals_s.lock().unwrap().push(Instant::now());
            let body = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {}\n\ndata: [DONE]\n\n",
                json!({
                    "id": "gen-peer-1",
                    "model": "test-model",
                    "choices": [{"index": 0, "delta": {"content": "peer-ok"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 2, "completion_tokens": 2, "cost_cents": 4}
                })
            );
            let _ = stream.write_all(body.as_bytes());
            return;
        }
        if seq == 0 {
            // First attempt for "billed": send 200 + generation_id chunk, then disconnect mid-stream.
            *disconnect_s.lock().unwrap() = Some(Instant::now());
            let body = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: req-billed-0\r\nConnection: close\r\n\r\ndata: {}\n\n",
                json!({"id": "gen-billed-partial", "model": "test-model", "choices": [{"index": 0, "delta": {"content": "partial"}}]})
            );
            let _ = stream.write_all(body.as_bytes());
            return;
        }
        let body = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {}\n\ndata: [DONE]\n\n",
            json!({
                "id": "gen-billed-final",
                "model": "test-model",
                "choices": [{"index": 0, "delta": {"content": "billed-ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 5, "completion_tokens": 4, "cost_cents": 7}
            })
        );
        let _ = stream.write_all(body.as_bytes());
    });

    let app = messages_app(
        "billing-wrapper",
        r#"
export default function Main({ tag, delayMs }: { tag: string; delayMs?: number }) {
  useEffect(() => {
    (async () => {
      if (delayMs) await harness.wait({ ms: delayMs });
      const r = await model(<Ask tag={tag} />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag={tag} />;
}
"#,
    );

    let mut base = chat_client(&server.url, enc.clone());
    base.stream = true;
    // Note: configure quota_group via Runtime::set_quota_group as well as Model::quota_group.
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let wrapper = Arc::new(BillingModel {
        inner: Arc::new(base),
        ledger: ledger.clone(),
    });

    let mut cfg = runtime_cfg(&app);
    cfg.workers = 2;
    let mut rt = Runtime::new(cfg, enc.clone(), wrapper);
    rt.set_quota_group("default", "billing-group");
    rt.add_instance(InstanceSpec::new("billed", json!({"tag": "billed", "delayMs": 0})))
        .unwrap();
    rt.add_instance(InstanceSpec::new("peer", json!({"tag": "peer", "delayMs": 30})))
        .unwrap();

    let report = rt.run().unwrap();
    assert!(report.complete, "both billed and peer agents should complete");

    let l = ledger.lock().unwrap();
    assert!(l.reserved.is_empty(), "all reservations should be settled");
    assert!(l.uncertain.is_empty(), "all uncertain generations should be reconciled");
    // 3 cents reconciled partial + 7 cents final + 4 cents peer = 14 cents total.
    assert_eq!(l.total_charged_cents, 14);
    assert!(l.settled_generations.contains(&"gen-billed-partial".to_string()));
    assert!(l.settled_generations.contains(&"gen-billed-final".to_string()));
    assert!(l.settled_generations.contains(&"gen-peer-1".to_string()));

    // Verify CallId stability across retries of the same logical call:
    // (instance, incarnation, handler, effect) stayed identical while task incremented.
    let billed_calls: Vec<&CallId> = l.seen_calls.iter().filter(|c| c.instance == "billed").collect();
    assert_eq!(
        billed_calls.len(),
        2,
        "expected 2 attempts for billed: {billed_calls:?}"
    );
    assert_eq!(billed_calls[0].logical_key(), billed_calls[1].logical_key());
    assert_ne!(billed_calls[0].task, billed_calls[1].task);

    // Wrapper-synthesized FailureKind::Busy did NOT cool the shared quota_group for peer!
    let t_disc = disconnect_at.lock().unwrap().unwrap();
    let t_peer = peer_arrivals.lock().unwrap()[0];
    assert!(
        t_peer.saturating_duration_since(t_disc) < Duration::from_millis(500),
        "local wrapper Busy must not trigger provider cooldown for peer"
    );
}

#[test]
fn call_id_logical_key_survives_crash_restore() {
    let enc = Arc::new(tokenizer::encoder());
    let dir = temp_dir("call-id-restore");
    let app = messages_app(
        "call-id-restore",
        r#"
export default function Main() {
  useEffect(() => {
    (async () => {
      const r = await model(<Ask tag="restore-me" />, { max_new: 16 });
      harness.stop(r.text);
    })();
  }, []);
  return <Ask tag="ok" />;
}
"#,
    );

    struct RecordingModel {
        calls: Arc<Mutex<Vec<CallId>>>,
        enc: Arc<Encoder>,
        block_until_cancelled: bool,
    }
    impl Model for RecordingModel {
        fn generate(&self, req: &GenRequest) -> Result<GenReply, ModelError> {
            self.calls.lock().unwrap().push(req.call.clone().expect("CallId set"));
            if self.block_until_cancelled {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !req.cancel.is_cancelled() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                return Err(ModelError::cancelled("closed"));
            }
            let ids = self
                .enc
                .tok
                .encode(r#"{"reasoning":"","content":"restored","tool_calls":[]}"#, false)
                .unwrap()
                .get_ids()
                .to_vec();
            Ok(GenReply {
                ids,
                ..Default::default()
            })
        }
    }

    let seen1 = Arc::new(Mutex::new(Vec::<CallId>::new()));
    let mut cfg1 = runtime_cfg(&app);
    cfg1.dir = Some(dir.clone());
    let mut rt1 = Runtime::new(
        cfg1,
        enc.clone(),
        Arc::new(RecordingModel {
            calls: seen1.clone(),
            enc: enc.clone(),
            block_until_cancelled: true,
        }),
    );
    rt1.add_instance(InstanceSpec::new("agent", json!({}))).unwrap();
    let ctrl1 = rt1.control();
    let seen1_watch = seen1.clone();
    let closer = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen1_watch.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        ctrl1.close(Duration::from_millis(20));
    });
    let report1 = rt1.run().unwrap();
    let _ = closer.join();
    assert!(!report1.complete);

    let seen2 = Arc::new(Mutex::new(Vec::<CallId>::new()));
    let mut cfg2 = runtime_cfg(&app);
    cfg2.dir = Some(dir.clone());
    let rt2 = Runtime::restore(
        cfg2,
        enc.clone(),
        Arc::new(RecordingModel {
            calls: seen2.clone(),
            enc: enc.clone(),
            block_until_cancelled: false,
        }),
    )
    .unwrap();
    let report2 = rt2.run().unwrap();
    assert!(report2.complete);

    let c1 = &seen1.lock().unwrap()[0];
    let c2 = &seen2.lock().unwrap()[0];
    assert_eq!(
        c1.logical_key(),
        c2.logical_key(),
        "logical_key must stay identical across crash and restore: {c1:?} vs {c2:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
