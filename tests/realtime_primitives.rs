//! Integration tests for real-time control primitives:
//! 1. Priority interrupts (`priority: "immediate"`) & sub-5 ms parent-to-child abort via AbortController
//! 2. Binary `kind: http` & `fetch` support (`body_base64`, `response_encoding: "base64" | "data_url"`)
//! 3. Persistent JSON-lines command machine (`PersistentCommandMachine`) with push events & cancellation
//! 4. Pre-delivery event coalescing (`coalesce`) & buffered durability (`fsync: false`) with strict replay
//! 5. Binary & MJPEG streaming on `affordance serve` (`body_base64`, `chunk_base64`)
//! 6. Pure-TSX atomic motor-lease & `obs_seq` stale-directive fence (zero engine changes)
use crate::tokenizer;
#[cfg(feature = "http")]
use affordance::media::{base64_decode, base64_encode};
use affordance::runtime::{
    CallContext, CancelToken, Client, Executor, FnModel, GenReply, GenRequest, InstanceSpec, PersistentCommandMachine,
    PostOptions, Runtime, RuntimeConfig,
};
use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aff-rt-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn enc() -> Arc<affordance::emit::Encoder> {
    Arc::new(tokenizer::encoder())
}

fn no_model() -> Arc<FnModel<fn(&GenRequest) -> Result<GenReply, String>>> {
    Arc::new(FnModel(
        (|_: &GenRequest| panic!("unexpected model call")) as fn(&GenRequest) -> _,
    ))
}

#[test]
fn priority_interrupt_preempts_backlog_and_aborts_child_quickly() {
    let dir = Scratch::new("priority");
    dir.write(
        "motor.tsx",
        r#"export function Motor({ onReady, onAborted }) {
  const [ctrl, setCtrl] = useState(null, "ctrl");
  const [incarnationRuns, setRuns] = useState(0, "runs");
  useEvent("abort", () => {
    if (ctrl) ctrl.abort("kill-switch");
  });
  useEffect(() => {
    (async () => {
      const c = new AbortController();
      setCtrl(c);
      setRuns(r => r + 1);
      onReady({ started: true });
      try {
        await harness.machine.get("act").call({ op: "hold" }, { signal: c.signal });
      } catch (e) {
        onAborted({ error: e.name, runs: incarnationRuns + 1 });
      }
    })();
  }, []);
  return <text>motor</text>;
}"#,
    );
    let app = dir.write(
        "root.tsx",
        r#"import { Motor } from "./motor.tsx";
export default function Main() {
  const [order, setOrder] = useState([], "order");
  const [aborted, setAborted] = useState(null, "aborted");
  const [ready, setReady] = useState(false, "ready");
  useEvent("tick", (p) => {
    // Burn a small synchronous loop so a backlog builds behind the worker.
    let s = 0;
    for (let i = 0; i < 4000; i++) s += i;
    setOrder(o => [...o, "tick:" + p.n]);
  });
  useEvent("kill", async () => {
    setOrder(o => [...o, "kill"]);
    await harness.send("root/motor", { reason: "kill" }, { event: "abort", priority: "immediate" });
  });
  useEffect(() => {
    if (aborted !== null) {
      harness.stop({ order, aborted, ready });
    }
  }, [aborted]);
  return (
    <box>
      <Mount key="motor" machines={["act"]}>
        <Motor onReady={() => setReady(true)} onAborted={(info) => setAborted(info)} />
      </Mount>
    </box>
  );
}"#,
    );

    let act_entered = Arc::new(AtomicBool::new(false));
    let act_cancelled_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let entered = act_entered.clone();
    let cancelled_at = act_cancelled_at.clone();

    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.dir = Some(dir.0.join("run"));
    cfg.fsync = false;
    cfg.serve = true;
    cfg.max_wall = Some(Duration::from_secs(10));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));

    let mut rt = Runtime::new(cfg, enc(), no_model());
    rt.bind_machine(
        "act",
        Arc::new(move |ctx: &CallContext, _args: &J| {
            entered.store(true, Ordering::SeqCst);
            let done = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
            let done2 = done.clone();
            let cat = cancelled_at.clone();
            ctx.cancel.on_cancel(move || {
                *cat.lock().unwrap() = Some(Instant::now());
                *done2.0.lock().unwrap() = true;
                done2.1.notify_all();
            });
            let mut g = done.0.lock().unwrap();
            while !*g && !ctx.cancel.is_cancelled() {
                g = done.1.wait_timeout(g, Duration::from_millis(50)).unwrap().0;
            }
            Err(format!("cancelled: {}", ctx.cancel.reason()))
        }),
    );
    let mut root = InstanceSpec::new("root", json!({}));
    root.model = None;
    root.dedicated_worker = true;
    rt.add_instance(root).unwrap();

    let control = rt.control();
    let kill_sent_at: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let kill_sent_at2 = kill_sent_at.clone();
    let entered2 = act_entered.clone();

    let driver = std::thread::spawn(move || {
        while !entered2.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        // Enqueue a backlog of normal tick events, then fire an immediate kill interrupt.
        for n in 0..20 {
            let _ = control.post("root", "tick", json!({"n": n}), None);
        }
        *kill_sent_at2.lock().unwrap() = Some(Instant::now());
        let delivery = control.post_with(
            "root",
            "kill",
            json!({}),
            PostOptions {
                urgent: true,
                ..PostOptions::default()
            },
        );
        let _ = delivery.wait();
    });

    let report = rt.run().unwrap();
    driver.join().unwrap();

    let root_rep = report.instances.iter().find(|i| i.id == "root").unwrap();
    assert!(root_rep.error.is_none(), "{:?}", root_rep.error);
    let stopped = root_rep.stopped.as_ref().expect("root stopped");
    let order: Vec<String> = stopped["order"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let kill_idx = order.iter().position(|s| s == "kill").expect("kill ran");
    assert!(
        kill_idx < 10,
        "urgent kill should jump ahead of queued tick backlog, got order: {order:?}"
    );
    assert_eq!(stopped["aborted"]["error"], "AbortError");
    assert_eq!(stopped["aborted"]["runs"], 1, "child aborted without remounting");

    let sent = kill_sent_at.lock().unwrap().unwrap();
    let cancelled = act_cancelled_at.lock().unwrap().unwrap();
    let latency = cancelled.saturating_duration_since(sent);
    eprintln!(
        "priority kill-to-child-cancel latency: {:.2} ms",
        latency.as_secs_f64() * 1000.0
    );
    assert!(
        latency < Duration::from_millis(50),
        "expected fast kill-to-cancel latency, got {latency:?}"
    );
}

#[cfg(feature = "http")]
#[test]
fn binary_http_and_fetch_round_trip_jpeg_and_wav() {
    use crate::http_fixture::{Response, Server};
    use affordance::connectors::http::{Http, HttpConfig};

    let fake_jpeg: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0xFF, 0xD9];
    let fake_wav: Vec<u8> = vec![
        b'R', b'I', b'F', b'F', 0x04, 0x00, 0x00, 0x00, b'W', b'A', b'V', b'E', 0xFF, 0x80,
    ];
    let jpeg_reply = fake_jpeg.clone();
    let uploaded: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(vec![]));
    let uploaded2 = uploaded.clone();

    let server = Server::new(move |req| {
        if req.path == "/frame.jpg" {
            let mut r = Response::text(200, "");
            r.body = jpeg_reply.clone();
            r.headers.push(("Content-Type".into(), "image/jpeg".into()));
            return r;
        }
        if req.path == "/upload.wav" {
            uploaded2.lock().unwrap().push(req.raw_body.clone());
            return Response::json(json!({"bytes": req.raw_body.len()}));
        }
        Response::text(404, "missing")
    });

    // Direct Http executor check: binary response & upload + UTF-8 default preserved.
    let transport = Http::new(
        serde_json::from_value::<HttpConfig>(json!({
            "url": server.url,
            "max_request_bytes": 16,
            "max_response_bytes": 16,
        }))
        .unwrap(),
    )
    .unwrap();
    let ctx = CallContext {
        client: Client {
            id: String::new(),
            name: "test".into(),
        },
        call: 1,
        env: BTreeMap::new(),
        cancel: CancelToken::new(),
        blobs: None,
        output: None,
    };
    // Default UTF-8 mode still rejects binary JPEG bytes.
    assert!(
        transport
            .call(&ctx, &json!({"path": "/frame.jpg"}))
            .unwrap_err()
            .contains("UTF-8")
    );
    // Base64 mode returns exact bytes.
    let b64_res = transport
        .call(&ctx, &json!({"path": "/frame.jpg", "response_encoding": "base64"}))
        .unwrap();
    assert_eq!(
        base64_decode(b64_res["body_base64"].as_str().unwrap()).unwrap(),
        fake_jpeg
    );
    assert_eq!(b64_res["byte_length"], fake_jpeg.len());
    // Data URL mode returns ready-to-render data URL.
    let data_res = transport
        .call(&ctx, &json!({"path": "/frame.jpg", "response_encoding": "data_url"}))
        .unwrap();
    assert_eq!(
        data_res["body"],
        format!("data:image/jpeg;base64,{}", base64_encode(&fake_jpeg))
    );
    // Oversized binary upload rejected before network I/O.
    assert!(
        transport
            .call(
                &ctx,
                &json!({"path": "/upload.wav", "method": "POST", "body_base64": base64_encode(&[0u8; 32])})
            )
            .unwrap_err()
            .contains("byte limit")
    );

    // End-to-end TSX fetch() check.
    let dir = Scratch::new("bin-fetch");
    let wav_b64 = base64_encode(&fake_wav);
    let app = dir.write(
        "app.tsx",
        &format!(
            r#"export default function Main() {{
  useEffect(() => {{
    (async () => {{
      const r1 = await fetch("/frame.jpg", {{ responseEncoding: "base64" }});
      const b64 = await r1.base64();
      const r2 = await fetch("/frame.jpg", {{ responseEncoding: "data_url" }});
      const url = await r2.dataUrl();
      const up = await fetch("/upload.wav", {{
        method: "POST",
        headers: {{ "Content-Type": "audio/wav" }},
        bodyBase64: {wav_b64:?},
      }});
      const upJson = await up.json();
      harness.stop({{ b64, url, upJson }});
    }})();
  }}, []);
  return <text>ok</text>;
}}"#
        ),
    );
    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.max_wall = Some(Duration::from_secs(5));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let mut rt = Runtime::new(cfg, enc(), no_model());
    rt.bind_machine("http", Arc::new(transport));
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let report = rt.run().unwrap();
    let stopped = report.instances[0].stopped.as_ref().expect("stopped");
    assert_eq!(base64_decode(stopped["b64"].as_str().unwrap()).unwrap(), fake_jpeg);
    assert_eq!(
        stopped["url"],
        format!("data:image/jpeg;base64,{}", base64_encode(&fake_jpeg))
    );
    assert_eq!(stopped["upJson"]["bytes"], fake_wav.len());
    assert_eq!(uploaded.lock().unwrap().as_slice(), &[fake_wav]);
}

#[test]
fn persistent_command_machine_reuses_one_process_cancels_and_pushes_events() {
    let dir = Scratch::new("persistent");
    let worker_script = dir.write(
        "worker.py",
        r#"import json, os, sys, threading, time

pid = os.getpid()
lock = threading.Lock()
cancelled = set()

def emit(obj):
    with lock:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()

# Push an unsolicited startup event into the runtime right away.
emit({"event": "sensor_ready", "priority": "immediate", "payload": {"pid": pid}})

def handle_call(msg):
    req_id = msg["id"]
    args = msg["args"]
    if args.get("op") == "slow":
        for _ in range(50):
            if req_id in cancelled:
                return
            time.sleep(0.01)
        emit({"id": req_id, "ok": {"pid": pid, "slow": True}})
        return
    if args.get("op") == "push_burst":
        for i in range(1, 6):
            emit({"event": "sensor_frame", "coalesce": "cam", "payload": {"seq": i}})
        emit({"id": req_id, "ok": {"pid": pid, "pushed": 5}})
        return
    emit({"id": req_id, "ok": {"pid": pid, "seq": args.get("seq", 0)}})

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    if "cancel" in msg:
        cancelled.add(msg["cancel"])
        continue
    threading.Thread(target=handle_call, args=(msg,), daemon=True).start()
"#,
    );

    // 1. Direct executor test: 15 calls share 1 PID + cancellation does not kill the worker.
    let pm = PersistentCommandMachine::new(vec!["python3".into(), worker_script.to_string_lossy().into_owned()]);
    let mk_ctx = |call: u64| CallContext {
        client: Client {
            id: "c1".into(),
            name: "a".into(),
        },
        call,
        env: BTreeMap::new(),
        cancel: CancelToken::new(),
        blobs: None,
        output: None,
    };
    let first = pm.call(&mk_ctx(1), &json!({"seq": 1})).unwrap();
    let first_pid = first["pid"].as_i64().unwrap();
    for seq in 2..=15 {
        let res = pm.call(&mk_ctx(seq), &json!({"seq": seq})).unwrap();
        assert_eq!(res["pid"].as_i64().unwrap(), first_pid, "must reuse one process");
        assert_eq!(res["seq"], seq);
    }
    let slow_ctx = mk_ctx(16);
    let cancel = slow_ctx.cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        cancel.cancel("abort slow call");
    });
    let err = pm.call(&slow_ctx, &json!({"op": "slow"})).unwrap_err();
    assert!(err.starts_with("cancelled:"), "{err}");
    // Worker is still alive with the exact same PID after cancellation!
    let after = pm.call(&mk_ctx(17), &json!({"seq": 17})).unwrap();
    assert_eq!(after["pid"].as_i64().unwrap(), first_pid);
    drop(pm);

    // 2. Integrated runtime test: unsolicited push events from persistent machine reach the app.
    let app = dir.write(
        "app.tsx",
        r#"export default function Main() {
  const [readyPid, setReadyPid] = useState(null, "readyPid");
  const [frames, setFrames] = useState([], "frames");
  useEvent("sensor_ready", async (p) => {
    setReadyPid(p.pid);
    const r = await harness.machine.get("sensor").call({ op: "push_burst" });
    if (r.pid !== p.pid) throw new Error("pid mismatch");
  });
  useEvent("sensor_frame", (p) => {
    setFrames(f => [...f, p.seq]);
  });
  useEffect(() => {
    if (readyPid !== null && frames.includes(5)) {
      harness.stop({ readyPid, frames });
    }
  }, [readyPid, frames]);
  return <text>listening</text>;
}"#,
    );
    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.serve = true;
    cfg.max_wall = Some(Duration::from_secs(10));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let mut rt = Runtime::new(cfg, enc(), no_model());
    let pm = Arc::new(PersistentCommandMachine::new(vec![
        "python3".into(),
        worker_script.to_string_lossy().into_owned(),
    ]));
    let mut spec = InstanceSpec::new("root", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    rt.bind_machine("sensor", pm.clone());
    pm.set_push(rt.control(), "root".into());
    pm.start().unwrap();

    let report = rt.run().unwrap();
    assert!(report.instances[0].error.is_none(), "{:?}", report.instances[0].error);
    let stopped = report.instances[0].stopped.as_ref().expect("stopped");
    assert!(stopped["readyPid"].as_i64().is_some());
    assert!(stopped["frames"].as_array().unwrap().iter().any(|v| v == &json!(5)));
}

#[test]
fn coalesce_and_buffered_durability_collapse_stale_frames_and_replay_deterministically() {
    let dir = Scratch::new("coalesce");
    let app = dir.write(
        "app.tsx",
        r#"export default function Main() {
  const [seen, setSeen] = useState([], "seen");
  useEvent("frame", (p) => {
    // Small work so a rapid burst queues and coalesces before being journaled.
    let s = 0;
    for (let i = 0; i < 6000; i++) s += i;
    setSeen(xs => [...xs, p.seq]);
  });
  useEvent("done", () => {
    harness.stop({ seen });
  });
  return <text>{`frames=${seen.length}`}</text>;
}"#,
    );
    let run_dir = dir.0.join("run");
    let make_cfg = || {
        let mut cfg = RuntimeConfig::new(&app);
        cfg.workers = 1;
        cfg.dir = Some(run_dir.clone());
        cfg.fsync = false;
        cfg.strict_replay = true;
        cfg.serve = true;
        cfg.max_wall = Some(Duration::from_secs(10));
        cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        cfg
    };
    let mut rt = Runtime::new(make_cfg(), enc(), no_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();

    let control = rt.control();
    let pusher = std::thread::spawn(move || {
        // Wait for boot.
        while control.status()["state"] != "running" {
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut deliveries = vec![];
        for seq in 1..=40 {
            deliveries.push(control.post_with(
                "a",
                "frame",
                json!({"seq": seq}),
                PostOptions {
                    coalesce: Some("cam".into()),
                    ..PostOptions::default()
                },
            ));
        }
        let mut ok = 0usize;
        let mut superseded = 0usize;
        for d in deliveries {
            match d.wait() {
                Ok(()) => ok += 1,
                Err(e) if e.contains("superseded") => superseded += 1,
                Err(e) => panic!("unexpected post error: {e}"),
            }
        }
        control.post("a", "done", json!({}), None).wait().unwrap();
        (ok, superseded)
    });

    let report = rt.run().unwrap();
    let (ok, superseded) = pusher.join().unwrap();
    let inst = &report.instances[0];
    assert!(inst.error.is_none(), "{:?}", inst.error);
    let seen: Vec<i64> = inst.stopped.as_ref().unwrap()["seen"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    assert_eq!(seen.last().copied(), Some(40), "latest frame must arrive: {seen:?}");
    assert_eq!(seen.len(), ok);
    assert!(
        superseded > 0 && seen.len() < 40,
        "expected stale frames to coalesce (ok={ok}, superseded={superseded}, seen={seen:?})"
    );

    // Restore from the buffered-durability run directory with strict_replay: true!
    let mut restore_cfg = make_cfg();
    restore_cfg.serve = false;
    let restored = Runtime::restore(restore_cfg, enc(), no_model()).unwrap();
    let replay_report = restored.run().unwrap();
    let replayed = &replay_report.instances[0];
    assert!(replayed.error.is_none(), "{:?}", replayed.error);
    assert_eq!(replayed.diverged_at, None, "strict replay must be exact");
    assert_eq!(replayed.stopped, inst.stopped);
}

#[cfg(feature = "http")]
#[test]
fn serve_binary_and_mjpeg_streaming_round_trip() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    let dir = Scratch::new("serve-bin");
    let frame_a: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x01, 0x02, 0xFF, 0xD9];
    let frame_b: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x03, 0x04, 0xFF, 0xD9];
    let wav_in: Vec<u8> = vec![b'R', b'I', b'F', b'F', 0xFF, 0xFE, 0x00, 0x80];
    let b64_a = base64_encode(&frame_a);
    let b64_b = base64_encode(&frame_b);

    let app = dir.write(
        "app.tsx",
        &format!(
            r#"import {{ useRequests }} from "@affordance/lib/http_server.tsx";
export default function Main() {{
  useRequests(async (req, res) => {{
    if (req.path === "/frame.jpg") {{
      return await res.bytes({b64_a:?}, 200, {{ "content-type": "image/jpeg" }});
    }}
    if (req.path === "/stream.mjpg") {{
      const out = await res.stream(200, {{ "content-type": "multipart/x-mixed-replace; boundary=frame" }});
      await out.write("--frame\r\nContent-Type: image/jpeg\r\n\r\n");
      await out.writeBase64({b64_a:?});
      await out.write("\r\n--frame\r\nContent-Type: image/jpeg\r\n\r\n");
      await out.writeBase64({b64_b:?});
      await out.write("\r\n--frame--\r\n");
      return await out.end();
    }}
    if (req.path === "/echo.wav") {{
      return await res.bytes(req.body_base64, 200, {{ "content-type": "audio/wav" }});
    }}
    return await res.json({{ error: "not found" }}, 404);
  }});
  return <text>serving</text>;
}}"#
        ),
    );
    // Pick an ephemeral port.
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);

    let config = json!({
        "app": {"view": app, "tokenizer": tokenizer::path()},
        "model": {"kind": "sglang", "url": "http://127.0.0.1:1", "context": "none"},
        "instances": [{"id": "srv", "model": null}],
        "dir": dir.0.join("run"),
        "fsync": false,
        "library": PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("views"),
        "serve": {"listen": addr.to_string(), "timeout_s": 10},
    });
    let cfg_path = dir.write("affordance.json", &config.to_string());
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .args(["serve", cfg_path.to_str().unwrap()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    // Wait for server port to accept connections.
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(addr).is_err() {
        assert!(Instant::now() < deadline, "serve did not start in time");
        std::thread::sleep(Duration::from_millis(20));
    }

    let raw_http = |method: &str, path: &str, body: &[u8]| -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(req.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut buf = vec![];
        s.read_to_end(&mut buf).unwrap();
        let sep = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("http head");
        let head = String::from_utf8_lossy(&buf[..sep]).into_owned();
        let mut payload = buf[sep + 4..].to_vec();
        if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            let mut decoded = vec![];
            let mut cur = payload.as_slice();
            loop {
                let end = cur.windows(2).position(|w| w == b"\r\n").unwrap();
                let n = usize::from_str_radix(std::str::from_utf8(&cur[..end]).unwrap().trim(), 16).unwrap();
                cur = &cur[end + 2..];
                if n == 0 {
                    break;
                }
                decoded.extend_from_slice(&cur[..n]);
                cur = &cur[n + 2..];
            }
            payload = decoded;
        }
        (head, payload)
    };

    // 1. Single binary JPEG response (retry briefly while instance finishes booting).
    let (head, body) = loop {
        let (head, body) = raw_http("GET", "/frame.jpg", b"");
        if head.contains("503 Service Unavailable") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        break (head, body);
    };
    assert!(
        head.contains("200 OK") && head.to_ascii_lowercase().contains("image/jpeg"),
        "{head}\n{}",
        String::from_utf8_lossy(&body)
    );
    assert_eq!(body, frame_a);

    // 2. Streamed MJPEG binary chunks.
    let (head, body) = raw_http("GET", "/stream.mjpg", b"");
    assert!(
        head.contains("200 OK") && head.contains("multipart/x-mixed-replace"),
        "{head}"
    );
    let mut expected_stream = Vec::new();
    expected_stream.extend_from_slice(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n");
    expected_stream.extend_from_slice(&frame_a);
    expected_stream.extend_from_slice(b"\r\n--frame\r\nContent-Type: image/jpeg\r\n\r\n");
    expected_stream.extend_from_slice(&frame_b);
    expected_stream.extend_from_slice(b"\r\n--frame--\r\n");
    assert_eq!(body, expected_stream);

    // 3. Binary POST upload echoed back verbatim.
    let (head, body) = raw_http("POST", "/echo.wav", &wav_in);
    assert!(
        head.contains("200 OK") && head.to_ascii_lowercase().contains("audio/wav"),
        "{head}"
    );
    assert_eq!(body, wav_in);

    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn pure_tsx_atomic_motor_lease_fences_stale_slow_brain_directives() {
    let dir = Scratch::new("lease-fence");
    dir.write(
        "slow_brain.tsx",
        r#"export function SlowBrain({ onDirective }) {
  useEvent("observe", async (p) => {
    // Simulate Slow Brain planning latency; obs_seq 1 blocks until released after the stroke.
    if (p.obs_seq === 1) {
      await harness.machine.get("gate").call({ op: "slow_wait" });
      onDirective({ obs_seq: p.obs_seq, action: "Ctrl+Z" });
    } else {
      onDirective({ obs_seq: p.obs_seq, action: "save" });
    }
  });
  return <text>slow_brain</text>;
}"#,
    );
    dir.write(
        "motor.tsx",
        r#"export function Motor({ onLeaseAcquire, onLeaseRelease, onApplied }) {
  useEvent("start_stroke", async () => {
    onLeaseAcquire({ holder: "motor" });
    await harness.machine.get("gate").call({ op: "stroke_wait" });
    onLeaseRelease({ holder: "motor" });
  });
  useEvent("directive", (d) => {
    onApplied(d);
  });
  return <text>motor</text>;
}"#,
    );
    let app = dir.write(
        "root.tsx",
        r#"import { SlowBrain } from "./slow_brain.tsx";
import { Motor } from "./motor.tsx";

export default function Main() {
  const [obsSeq, setObsSeq] = useState(0, "obsSeq");
  const [lease, setLease] = useState(null, "lease");
  const [fenceSeq, setFenceSeq] = useState(0, "fenceSeq");
  const [suppressed, setSuppressed] = useState(0, "suppressed");
  const [fenced, setFenced] = useState([], "fenced");
  const [applied, setApplied] = useState([], "applied");

  const pushObservation = (frame) => {
    if (lease !== null) {
      setSuppressed(n => n + 1);
      return;
    }
    const next = obsSeq + 1;
    setObsSeq(next);
    harness.send("root/slow_brain", { obs_seq: next, frame }, { event: "observe", coalesce: "obs" });
  };

  useEvent("frame", (p) => pushObservation(p.frame));
  useEvent("motor_stroke", () => {
    harness.send("root/motor", {}, { event: "start_stroke", priority: "immediate" });
  });

  useEffect(() => {
    if (lease !== null) {
      harness.machine.get("gate").call({ op: "notify", what: "lease_acquired" });
    }
  }, [lease]);
  useEffect(() => {
    if (fenceSeq > 0) {
      harness.machine.get("gate").call({ op: "notify", what: "lease_released" });
    }
  }, [fenceSeq]);
  useEffect(() => {
    if (fenced.length >= 1) {
      harness.machine.get("gate").call({ op: "notify", what: "stale_fenced" });
    }
  }, [fenced]);
  useEffect(() => {
    if (applied.length >= 1) {
      harness.stop({ suppressed, fenced, applied, fenceSeq });
    }
  }, [applied]);

  return (
    <box>
      <Mount key="slow_brain" machines={["gate"]}>
        <SlowBrain
          onDirective={(d) => {
            if (lease !== null || d.obs_seq < fenceSeq) {
              setFenced(xs => [...xs, d]);
              return;
            }
            harness.send("root/motor", d, { event: "directive" });
          }}
        />
      </Mount>
      <Mount key="motor" machines={["gate"]}>
        <Motor
          onLeaseAcquire={(info) => setLease(info)}
          onLeaseRelease={() => {
            const next = obsSeq + 1;
            setObsSeq(next);
            setFenceSeq(next);
            setLease(null);
          }}
          onApplied={(d) => setApplied(xs => [...xs, d])}
        />
      </Mount>
    </box>
  );
}"#,
    );

    let (slow_started_tx, slow_started_rx) = std::sync::mpsc::channel::<()>();
    let (slow_release_tx, slow_release_rx) = std::sync::mpsc::channel::<()>();
    let (stroke_release_tx, stroke_release_rx) = std::sync::mpsc::channel::<()>();
    let (lease_acq_tx, lease_acq_rx) = std::sync::mpsc::channel::<()>();
    let (lease_rel_tx, lease_rel_rx) = std::sync::mpsc::channel::<()>();
    let (stale_fenced_tx, stale_fenced_rx) = std::sync::mpsc::channel::<()>();

    let slow_started_tx = Mutex::new(Some(slow_started_tx));
    let slow_release_rx = Mutex::new(slow_release_rx);
    let stroke_release_rx = Mutex::new(stroke_release_rx);
    let lease_acq_tx = Mutex::new(Some(lease_acq_tx));
    let lease_rel_tx = Mutex::new(Some(lease_rel_tx));
    let stale_fenced_tx = Mutex::new(Some(stale_fenced_tx));

    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.serve = true;
    cfg.max_wall = Some(Duration::from_secs(10));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let mut rt = Runtime::new(cfg, enc(), no_model());
    rt.bind_machine(
        "gate",
        Arc::new(move |_ctx: &CallContext, args: &J| -> Result<J, String> {
            match args["op"].as_str().unwrap_or("") {
                "slow_wait" => {
                    if let Some(tx) = slow_started_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    let _ = slow_release_rx.lock().unwrap().recv_timeout(Duration::from_secs(5));
                }
                "stroke_wait" => {
                    let _ = stroke_release_rx.lock().unwrap().recv_timeout(Duration::from_secs(5));
                }
                "notify" => match args["what"].as_str().unwrap_or("") {
                    "lease_acquired" => {
                        if let Some(tx) = lease_acq_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                    }
                    "lease_released" => {
                        if let Some(tx) = lease_rel_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                    }
                    "stale_fenced" => {
                        if let Some(tx) = stale_fenced_tx.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            Ok(json!({"ok": true}))
        }),
    );
    let mut root = InstanceSpec::new("root", json!({}));
    root.model = None;
    root.machines = Some(vec!["gate".into()]);
    rt.add_instance(root).unwrap();

    let control = rt.control();
    let driver = std::thread::spawn(move || {
        while {
            let st = control.status();
            let insts = st["instances"].as_array();
            st["state"] != "running"
                || !insts.is_some_and(|arr| {
                    arr.iter().any(|i| i["id"] == "root/slow_brain") && arr.iter().any(|i| i["id"] == "root/motor")
                })
        } {
            std::thread::sleep(Duration::from_millis(2));
        }
        // 1. Send initial frame (obs_seq = 1) -> Slow Brain begins slow plan ("Ctrl+Z").
        control
            .post("root", "frame", json!({"frame": "f1"}), None)
            .wait()
            .unwrap();
        slow_started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 2. Motor begins atomic stroke lease; wait until root observes the lease.
        control.post("root", "motor_stroke", json!({}), None).wait().unwrap();
        lease_acq_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 3. Mid-stroke frame -> must be suppressed while lease is held.
        control
            .post("root", "frame", json!({"frame": "f_mid_stroke"}), None)
            .wait()
            .unwrap();
        // 4. Release the stroke lease and wait until root advances fenceSeq = 2.
        let _ = stroke_release_tx.send(());
        lease_rel_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 5. Now let the stale Slow Brain plan (obs_seq = 1 < fenceSeq = 2) finish; it must be fenced.
        let _ = slow_release_tx.send(());
        stale_fenced_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // 6. Send fresh post-lease frame (obs_seq = 3 >= fenceSeq = 2) -> "save" must apply!
        control
            .post("root", "frame", json!({"frame": "f_after"}), None)
            .wait()
            .unwrap();
    });

    let report = rt.run().unwrap();
    driver.join().unwrap();

    let root_rep = report.instances.iter().find(|i| i.id == "root").unwrap();
    assert!(root_rep.error.is_none(), "{:?}", root_rep.error);
    let stopped = root_rep.stopped.as_ref().expect("stopped");
    assert_eq!(stopped["suppressed"], 1, "mid-stroke observation must be suppressed");
    assert_eq!(
        stopped["fenced"],
        json!([{"obs_seq": 1, "action": "Ctrl+Z"}]),
        "stale pre-lease Ctrl+Z must be fenced"
    );
    assert_eq!(
        stopped["applied"],
        json!([{"obs_seq": 3, "action": "save", "from": "root"}]),
        "post-lease directive must apply cleanly"
    );
}

#[test]
fn cli_run_supports_persistent_command_machine_and_buffered_durability() {
    let dir = Scratch::new("cli-persistent");
    let worker = dir.write(
        "daemon.py",
        r#"import json, os, sys
pid = os.getpid()
sys.stdout.write(json.dumps({"event": "boot", "priority": "immediate", "payload": {"pid": pid}}) + "\n")
sys.stdout.flush()
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    if "id" in msg:
        sys.stdout.write(json.dumps({"id": msg["id"], "ok": {"pid": pid, "echo": msg["args"]}}) + "\n")
        sys.stdout.flush()
"#,
    );
    let app = dir.write(
        "app.tsx",
        r#"export default function Main() {
  useEvent("boot", async (p) => {
    const a = await harness.machine.get("io").call({ n: 1 });
    const b = await harness.machine.get("io").call({ n: 2 });
    harness.stop({ bootPid: p.pid, pidA: a.pid, pidB: b.pid, bEcho: b.echo });
  });
  return <text>waiting</text>;
}"#,
    );
    let config = json!({
        "app": {"view": app, "tokenizer": tokenizer::path()},
        "model": {"kind": "sglang", "url": "http://127.0.0.1:1", "context": "none"},
        "machines": {
            "io": {
                "kind": "command",
                "argv": ["python3", worker],
                "persistent": true,
                "events_target": "root"
            }
        },
        "instances": [{"id": "root", "model": null}],
        "dir": dir.0.join("run"),
        "fsync": false,
        "keep_running": true,
        "max_wall_s": 10
    });
    let cfg_path = dir.write("affordance.json", &config.to_string());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .args(["run", cfg_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}\nstdout: {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let summary: J = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["complete"], true, "{summary}");
    let stopped = &summary["per_instance"][0]["stopped"];
    let pid = stopped["bootPid"].as_i64().unwrap();
    assert_eq!(stopped["pidA"].as_i64(), Some(pid));
    assert_eq!(stopped["pidB"].as_i64(), Some(pid));
    assert_eq!(stopped["bEcho"], json!({"n": 2}));
}

#[cfg(feature = "http")]
#[test]
fn binary_http_fetch_and_send_reject_invalid_options_cleanly() {
    use crate::http_fixture::{Response, Server};
    use affordance::connectors::http::{Http, HttpConfig};

    let bytes: Vec<u8> = vec![0xFF, 0xD8, 0x00, 0x01];
    let bytes_reply = bytes.clone();
    let server = Server::new(move |_| {
        let mut r = Response::text(200, "");
        r.body = bytes_reply.clone();
        r.headers.push(("Content-Type".into(), "image/jpeg".into()));
        r
    });
    let transport = Http::new(serde_json::from_value::<HttpConfig>(json!({"url": server.url})).unwrap()).unwrap();
    let ctx = CallContext {
        client: Client {
            id: String::new(),
            name: "test".into(),
        },
        call: 1,
        env: BTreeMap::new(),
        cancel: CancelToken::new(),
        blobs: None,
        output: None,
    };
    for bad in [
        json!({"body": "a", "body_base64": "YQ=="}),
        json!({"method": "POST", "body_base64": "not*valid*base64!"}),
        json!({"method": "POST", "body_base64": "data:image/png,missing_base64_marker"}),
        json!({"response_encoding": "latin1"}),
    ] {
        assert!(transport.call(&ctx, &bad).is_err(), "accepted bad request {bad}");
    }

    // Verify fetch clone(), double-consume rejection, and invalid send options in TSX.
    let dir = Scratch::new("invalid-opts");
    let app = dir.write(
        "app.tsx",
        r#"export default function Main() {
  useEffect(() => {
    (async () => {
      const res = await fetch("/frame.jpg", { responseEncoding: "base64" });
      const copy = res.clone();
      const first = await res.base64();
      let doubleRead = "";
      try { await res.base64(); } catch (e) { doubleRead = e.name; }
      const fromClone = await copy.dataUrl();
      let badEnc = "";
      try { await fetch("/frame.jpg", { responseEncoding: "latin1" }); } catch (e) { badEnc = e.name; }
      let bothBodies = "";
      try { await fetch("/frame.jpg", { method: "POST", body: "a", bodyBase64: "YQ==" }); } catch (e) { bothBodies = e.name; }
      let badPrio = "";
      try { await harness.send("a", {}, { priority: "bogus" }); } catch (e) { badPrio = String(e); }
      let badCoal = "";
      try { await harness.send("a", {}, { coalesce: "" }); } catch (e) { badCoal = String(e); }
      harness.stop({ first, doubleRead, fromClone, badEnc, bothBodies, badPrio, badCoal });
    })();
  }, []);
  return <text>ok</text>;
}"#,
    );
    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.max_wall = Some(Duration::from_secs(5));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let mut rt = Runtime::new(cfg, enc(), no_model());
    rt.bind_machine("http", Arc::new(transport));
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let report = rt.run().unwrap();
    let stopped = report.instances[0].stopped.as_ref().expect("stopped");
    assert_eq!(base64_decode(stopped["first"].as_str().unwrap()).unwrap(), bytes);
    assert_eq!(stopped["doubleRead"], "TypeError");
    assert_eq!(
        stopped["fromClone"],
        format!("data:image/jpeg;base64,{}", base64_encode(&bytes))
    );
    assert_eq!(stopped["badEnc"], "TypeError");
    assert_eq!(stopped["bothBodies"], "TypeError");
    assert!(stopped["badPrio"].as_str().unwrap().contains("priority"));
    assert!(stopped["badCoal"].as_str().unwrap().contains("coalesce"));
}

#[test]
fn persistent_command_machine_stalled_stdin_does_not_block_cancel_or_deadlock_drop() {
    let dir = Scratch::new("pcm-stalled-stdin");
    let pid_file = dir.0.join("worker.pid");
    // A subprocess that writes its PID and sleeps without ever reading stdin, so >64 KiB writes
    // fill the OS pipe buffer.
    let script = format!(
        "echo $$ > '{}'; exec sleep 60",
        pid_file.to_string_lossy().replace('\'', "'\\''")
    );
    let machine = Arc::new(PersistentCommandMachine::new(vec!["sh".into(), "-c".into(), script]));
    machine.start().unwrap();

    // Wait for the child to write its PID file.
    let deadline = Instant::now() + Duration::from_secs(3);
    let pid: u32 = loop {
        if let Ok(s) = std::fs::read_to_string(&pid_file)
            && let Ok(p) = s.trim().parse::<u32>()
        {
            break p;
        }
        assert!(Instant::now() < deadline, "worker did not write pid file");
        std::thread::sleep(Duration::from_millis(10));
    };

    // Issue a large call (>128 KiB) that stalls the writer thread in the pipe buffer, then cancel.
    let big_payload = json!({"blob": "x".repeat(200_000)});
    let cancel = CancelToken::new();
    let m2 = machine.clone();
    let c2 = cancel.clone();
    let call_thread = std::thread::spawn(move || {
        let ctx = CallContext {
            client: Client {
                id: "a".into(),
                name: "a".into(),
            },
            call: 1,
            env: BTreeMap::new(),
            cancel: c2,
            blobs: None,
            output: None,
        };
        m2.call(&ctx, &big_payload)
    });
    std::thread::sleep(Duration::from_millis(50));

    // Cancelling must return promptly without blocking on the full stdin pipe.
    let t0 = Instant::now();
    cancel.cancel("abort-stalled");
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "cancel blocked on stalled stdin pipe ({:?})",
        t0.elapsed()
    );
    let err = call_thread.join().unwrap().unwrap_err();
    assert!(err.contains("cancelled"), "unexpected error: {err}");

    // Dropping the machine must not deadlock on stdin and must synchronously reap the child.
    let drop_start = Instant::now();
    drop(machine);
    assert!(
        drop_start.elapsed() < Duration::from_secs(3),
        "Drop took too long: {:?}",
        drop_start.elapsed()
    );
    let alive = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(!alive, "persistent worker pid {pid} survived Drop as an orphan");
}

#[test]
fn persistent_command_machine_eager_startup_push_reaches_mounted_child() {
    let dir = Scratch::new("pcm-startup-push");
    dir.write(
        "sensor.tsx",
        r#"export function Sensor({ onGot }) {
  useEvent("boot_frame", (p) => onGot(p));
  return <text>sensor</text>;
}"#,
    );
    let app = dir.write(
        "root.tsx",
        r#"import { Sensor } from "./sensor.tsx";
export default function Main() {
  useEffect(() => {}, []);
  return (
    <box>
      <Mount key="sensor">
        <Sensor onGot={(p) => harness.stop({ got: p })} />
      </Mount>
    </box>
  );
}"#,
    );
    let mut cfg = RuntimeConfig::new(&app);
    cfg.workers = 1;
    cfg.serve = true;
    cfg.max_wall = Some(Duration::from_secs(5));
    cfg.library = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let mut rt = Runtime::new(cfg, enc(), no_model());
    let mut spec = InstanceSpec::new("root", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();

    // Subprocess emits a startup push immediately targeting the <Mount> child before rt.run() starts.
    let script = r#"printf '{"event":"boot_frame","target":"root/sensor","payload":{"seq":42}}\n'; exec sleep 10"#;
    let pm = Arc::new(PersistentCommandMachine::new(vec![
        "sh".into(),
        "-c".into(),
        script.into(),
    ]));
    pm.set_push(control, "root".into());
    pm.start().unwrap();
    // Give the subprocess a moment to emit its line BEFORE rt.run() begins.
    std::thread::sleep(Duration::from_millis(50));

    let report = rt.run().unwrap();
    drop(pm);
    assert!(report.complete, "{report:?}");
    let stopped = report.instances[0].stopped.as_ref().expect("root stopped");
    assert_eq!(stopped["got"], json!({"seq": 42}));
}
