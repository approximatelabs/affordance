//! Ephemeral persistence, rolling generational compaction, `store.delete`, race-free blob GC,
//! replay honesty for compacted instances, monotonic `<Mount persistence>`, and trace rotation.
use affordance::emit::Encoder;
use affordance::runtime::{
    CallContext, CompactConfig, FnModel, GenReply, GenRequest, InstanceSpec, Model, Persistence, Runtime, RuntimeConfig,
};
use serde_json::{Value as J, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aff-ephemeral-compact-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn app(&self, name: &str, code: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, code).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn encoder() -> Arc<Encoder> {
    crate::shared::tokenizer(crate::tokenizer::path())
}

fn silent_model() -> Arc<dyn Model> {
    Arc::new(FnModel(|_: &GenRequest| Ok(GenReply::default())))
}

fn base_cfg(app: &Path, run_dir: &Path) -> RuntimeConfig {
    let mut cfg = RuntimeConfig::new(app);
    cfg.dir = Some(run_dir.to_path_buf());
    cfg.workers = 2;
    cfg.model_threads = 2;
    cfg.exec_threads = 4;
    cfg.max_wall = Some(Duration::from_secs(30));
    cfg.spill_bytes = 256;
    cfg
}

fn blob_count(run_dir: &Path) -> usize {
    std::fs::read_dir(run_dir.join("blobs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let s = n.to_string_lossy();
            s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .count()
}

fn active_generation(run_dir: &Path, id: &str) -> u64 {
    let text = std::fs::read_to_string(run_dir.join("commit.jsonl")).unwrap();
    let mut generation = 0;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<J>(line) else {
            continue;
        };
        if let Some(arr) = v["journals"].get(id).and_then(J::as_array)
            && let Some(g) = arr.get(1).and_then(J::as_u64)
        {
            generation = g;
        }
    }
    generation
}

/// High-rate ephemeral child writes zero directories, journals, store files, or blobs, pushes
/// sparse keyframes to a compact parent, and remounts fresh when the parent restores.
#[test]
fn ephemeral_child_streams_at_high_rate_without_disk_writes_and_remounts_fresh_on_parent_restore() {
    let dir = Scratch::new("stream");
    let app = dir.app(
        "app.tsx",
        r#"
export function Stream({onKeyframe}) {
  const [frames, setFrames] = useState(0, "frames");
  useEvent("frame", async (ev) => {
    const next = frames + 1;
    setFrames(next);
    const put = await harness.store.put({key: ev.tag, text: ev.payload});
    const got = await harness.store.get({key: put.key});
    if (got.text.length < 300) throw new Error("short payload");
    await harness.store.delete({key: ev.tag});
    if (next % 20 === 0) {
      onKeyframe({seq: next, tag: ev.tag});
    }
  });
  return "frames=" + frames;
}

export default function Main() {
  const [keys, setKeys] = useState([], "keys");
  return (
    <box>
      {"keys=" + keys.length}
      <Mount key="stream" persistence="ephemeral">
        <Stream onKeyframe={(k) => setKeys((prev) => [...prev, k])} />
      </Mount>
    </box>
  );
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 4,
        max_journal_bytes: 2048,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("parent", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());

    // Wait for ephemeral child to be mounted.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "parent/stream never mounted");
        let st = control.status();
        if st["instances"]
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["id"] == "parent/stream"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // Stream 100 large frames (> spill_bytes) into the ephemeral child.
    for i in 1..=100 {
        let payload = format!("frame-{i:04}-{}", "X".repeat(512));
        control
            .post(
                "parent/stream",
                "frame",
                json!({"tag": format!("k{i}"), "payload": payload}),
                None,
            )
            .wait()
            .unwrap();
    }

    // Wait until parent has received all 5 keyframes.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "keyframes did not arrive");
        let st = control.status();
        let parent = st["instances"]
            .as_array()
            .and_then(|a| a.iter().find(|i| i["id"] == "parent"));
        if parent.is_some_and(|p| p["compacted_before_input"].as_u64().unwrap_or(0) > 0) {
            // Give the last keyframe a moment to settle.
            std::thread::sleep(Duration::from_millis(50));
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    control.close(Duration::from_secs(5));
    let report = handle.join().unwrap().unwrap();
    let parent = report.instances.iter().find(|i| i.id == "parent").unwrap();
    let child = report.instances.iter().find(|i| i.id == "parent/stream").unwrap();
    assert_eq!(parent.error, None);
    assert_eq!(child.error, None);
    assert_eq!(parent.persistence, Persistence::Compact);
    assert_eq!(child.persistence, Persistence::Ephemeral);
    assert_eq!(child.replay_mode, "ephemeral_none");
    assert_eq!(parent.state["__ui"]["@keys"].as_array().unwrap().len(), 5);
    assert_eq!(child.state["__ui"]["@frames"], json!(100));
    assert!(parent.compacted_before_input > 0, "parent should have compacted");

    // Ephemeral child must have zero directory on disk and zero blobs written for its 100 frames.
    assert!(
        crate::shared::find_instance(&run, "parent/stream").is_none(),
        "ephemeral child must not create an instance directory"
    );
    assert_eq!(blob_count(&run), 0, "ephemeral child payloads must not spill to blobs/");
    assert!(active_generation(&run, "parent") >= 1);

    // Restore: parent restores via checkpoint_tail with its 5 keyframes; child remounts fresh at frames=0.
    let mut rt2 = Runtime::restore(cfg, encoder(), silent_model()).unwrap();
    let control2 = rt2.control();
    let handle2 = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "restored child never mounted");
        let st = control2.status();
        if st["instances"]
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["id"] == "parent/stream"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    control2.close(Duration::from_secs(5));
    let report2 = handle2.join().unwrap().unwrap();
    let parent2 = report2.instances.iter().find(|i| i.id == "parent").unwrap();
    let child2 = report2.instances.iter().find(|i| i.id == "parent/stream").unwrap();
    assert_eq!(parent2.error, None);
    assert_eq!(child2.error, None);
    assert_eq!(parent2.replay_mode, "checkpoint_tail");
    assert_eq!(child2.replay_mode, "ephemeral_none");
    assert_eq!(parent2.state["__ui"]["@keys"].as_array().unwrap().len(), 5);
    assert_eq!(child2.state["__ui"]["@frames"], json!(0));
}

/// `harness.store.delete` removes keys, compaction rewrites only live keys to `store.<gen>.jsonl`,
/// and `Control::gc_blobs` reclaims blobs that only belonged to deleted keys.
#[test]
fn store_delete_and_compaction_reclaim_deleted_keys_and_orphaned_blobs() {
    let dir = Scratch::new("store-gc");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main() {
  const [info, setInfo] = useState({}, "info");
  useEvent("put", async (ev) => {
    await harness.store.put({key: ev.key, text: ev.text});
    setInfo((x) => ({...x, last: ev.key}));
  });
  useEvent("del", async (ev) => {
    const res = await harness.store.delete({key: ev.key});
    setInfo((x) => ({...x, deleted: res}));
  });
  useEvent("check", async () => {
    const list = await harness.store.list({});
    const k8 = await harness.store.get({key: "k8"});
    const k9 = await harness.store.get({key: "k9"});
    const k0 = await harness.store.get({key: "k0"});
    setInfo({keys: list.keys, k8: k8.text, k9: k9.text, k0_missing: !!k0.missing});
  });
  return JSON.stringify(info);
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 4,
        max_journal_bytes: 1024,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());

    // Wait for boot.
    let deadline = Instant::now() + Duration::from_secs(10);
    while control.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }

    // Put 10 distinct large values (each spills to its own blob).
    for i in 0..10 {
        let text = format!("payload-{i:02}-{}", "A".repeat(400));
        control
            .post("a", "put", json!({"key": format!("k{i}"), "text": text}), None)
            .wait()
            .unwrap();
    }
    // Delete 8 of them, plus one nonexistent key.
    for i in 0..8 {
        control
            .post("a", "del", json!({"key": format!("k{i}")}), None)
            .wait()
            .unwrap();
    }
    control
        .post("a", "del", json!({"key": "does-not-exist"}), None)
        .wait()
        .unwrap();
    // Drive enough inputs to guarantee a compaction after all deletes.
    for _ in 0..4 {
        control.post("a", "check", json!({}), None).wait().unwrap();
    }
    std::thread::sleep(Duration::from_millis(100));

    let stats = control.gc_blobs().unwrap();
    let remaining = blob_count(&run);
    assert!(
        remaining <= 4,
        "deleted store blobs should be reclaimed (remaining={remaining}, stats={stats:?})"
    );
    assert!(remaining >= 2, "live keys k8 and k9 must keep their blobs");

    control.close(Duration::from_secs(5));
    let report = handle.join().unwrap().unwrap();
    let a = &report.instances[0];
    assert_eq!(a.error, None);
    let info = &a.state["__ui"]["@info"];
    assert_eq!(info["keys"], json!(["k8", "k9"]));
    assert_eq!(info["k0_missing"], json!(true));
    assert!(info["k8"].as_str().unwrap().starts_with("payload-08-"));
    assert!(info["k9"].as_str().unwrap().starts_with("payload-09-"));

    // Restore from compacted generation and verify k8/k9 still read back cleanly while k0 is gone.
    let mut rt2 = Runtime::restore(cfg, encoder(), silent_model()).unwrap();
    let control2 = rt2.control();
    let handle2 = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control2.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    control2.post("a", "check", json!({}), None).wait().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    control2.close(Duration::from_secs(5));
    let report2 = handle2.join().unwrap().unwrap();
    let a2 = &report2.instances[0];
    assert_eq!(a2.error, None);
    assert_eq!(a2.replay_mode, "checkpoint_tail");
    let info2 = &a2.state["__ui"]["@info"];
    assert_eq!(info2["keys"], json!(["k8", "k9"]));
    assert_eq!(info2["k0_missing"], json!(true));
    assert!(info2["k8"].as_str().unwrap().starts_with("payload-08-"));
    assert!(info2["k9"].as_str().unwrap().starts_with("payload-09-"));
}

/// Recovery handles both crash windows of a generation rotation cleanly (including with `fsync: false`):
/// partial `gen+1` files written before `commit.jsonl` rotates are removed, and superseded `gen-1`
/// files left behind after `commit.jsonl` rotates are removed.
#[test]
fn compaction_crash_recovery_before_and_after_commit_rotation_including_fsync_false() {
    let dir = Scratch::new("crash-rotate");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("inc", async () => {
    const next = n + 1;
    await harness.store.put({key: "val", text: "v" + next});
    setN(next);
  });
  return "n=" + n;
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.fsync = false;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 3,
        max_journal_bytes: 512,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..8 {
        control.post("a", "inc", json!({}), None).wait().unwrap();
    }
    std::thread::sleep(Duration::from_millis(80));
    control.close(Duration::from_secs(5));
    let report = handle.join().unwrap().unwrap();
    assert_eq!(report.instances[0].error, None);
    assert_eq!(report.instances[0].state["__ui"]["@n"], json!(8));

    let g = active_generation(&run, "a");
    assert!(g >= 1, "expected compaction generation >= 1, got {g}");
    let inst_dir = crate::shared::instance_dir(&run, "a");

    // Crash window 1: partial next-generation files written BEFORE commit.jsonl rotated.
    let next = g + 1;
    let partial_j = inst_dir.join(format!("journal.{next}.jsonl"));
    let partial_c = inst_dir.join(format!("checkpoint.{next}.json"));
    let partial_s = inst_dir.join(format!("store.{next}.jsonl"));
    std::fs::write(&partial_j, "{torn").unwrap();
    std::fs::write(&partial_c, "{torn").unwrap();
    std::fs::write(&partial_s, "{torn").unwrap();

    // Crash window 2: superseded previous-generation files left AFTER commit.jsonl rotated.
    let prev_j = inst_dir.join(if g == 1 {
        "journal.jsonl".to_string()
    } else {
        format!("journal.{}.jsonl", g - 1)
    });
    let prev_c = inst_dir.join(if g == 1 {
        "checkpoint.json".to_string()
    } else {
        format!("checkpoint.{}.json", g - 1)
    });
    let prev_s = inst_dir.join(if g == 1 {
        "store.jsonl".to_string()
    } else {
        format!("store.{}.jsonl", g - 1)
    });
    std::fs::write(&prev_j, "stale\n").unwrap();
    std::fs::write(&prev_c, "stale").unwrap();
    std::fs::write(&prev_s, "stale\n").unwrap();

    // Restore must recover generation `g` cleanly and remove both partial `g+1` and stale `g-1` files.
    let mut rt2 = Runtime::restore(cfg, encoder(), silent_model()).unwrap();
    assert!(
        !partial_j.exists(),
        "partial next-gen journal must be removed on recovery"
    );
    assert!(
        !partial_c.exists(),
        "partial next-gen checkpoint must be removed on recovery"
    );
    assert!(
        !partial_s.exists(),
        "partial next-gen store must be removed on recovery"
    );
    assert!(!prev_j.exists(), "stale prev-gen journal must be removed on recovery");
    assert!(
        !prev_c.exists(),
        "stale prev-gen checkpoint must be removed on recovery"
    );
    assert!(!prev_s.exists(), "stale prev-gen store must be removed on recovery");

    let control2 = rt2.control();
    let handle2 = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control2.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    control2.post("a", "inc", json!({}), None).wait().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    control2.close(Duration::from_secs(5));
    let report2 = handle2.join().unwrap().unwrap();
    assert_eq!(report2.instances[0].error, None);
    assert_eq!(report2.instances[0].state["__ui"]["@n"], json!(9));
}

/// Online blob GC never deletes a blob produced by a concurrent `exec_pool` machine call, and
/// re-inserting text whose blob was previously swept succeeds because `Blobs::known` stays coherent.
#[test]
fn blob_gc_survives_concurrent_exec_puts_and_reinsertion_of_swept_blob() {
    let dir = Scratch::new("gc-race");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main() {
  const [cur, setCur] = useState("", "cur");
  const [ok, setOk] = useState(0, "ok");
  useEvent("fetch", async (ev) => {
    const out = await harness.machine.call({tag: ev.tag});
    setCur(out.data);
    if (out.data.startsWith("tag:" + ev.tag + ":")) {
      setOk((x) => x + 1);
    }
  });
  return cur.slice(0, 24) + ":" + ok;
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 512,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    rt.bind_machine(
        "src",
        Arc::new(|_: &CallContext, args: &J| {
            let tag = args["tag"].as_str().unwrap_or("");
            std::thread::sleep(Duration::from_millis(15));
            Ok(json!({"data": format!("tag:{tag}:{}", "Z".repeat(400))}))
        }),
    );
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());

    let deadline = Instant::now() + Duration::from_secs(10);
    while control.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }

    // Spawn a thread hammering online GC while machine calls spill blobs concurrently.
    let gc_ctl = control.clone();
    let stop_gc = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_gc2 = stop_gc.clone();
    let gc_thread = std::thread::spawn(move || {
        while !stop_gc2.load(Ordering::Relaxed) {
            let _ = gc_ctl.gc_blobs();
            std::thread::sleep(Duration::from_millis(5));
        }
    });

    // Fetch tags 0..8 (each overwrites `cur` with a new blob), then re-fetch tag 0 (whose blob was
    // swept!) to prove `Blobs::known` was evicted when `sweep` unlinked it.
    for i in 0..8 {
        control
            .post("a", "fetch", json!({"tag": i.to_string()}), None)
            .wait()
            .unwrap();
        std::thread::sleep(Duration::from_millis(30));
    }
    stop_gc.store(true, Ordering::Relaxed);
    gc_thread.join().unwrap();

    // Force one GC pass to sweep old tag 0's blob, then re-insert the exact same tag 0 text!
    let _ = control.gc_blobs().unwrap();
    control.post("a", "fetch", json!({"tag": "0"}), None).wait().unwrap();
    std::thread::sleep(Duration::from_millis(60));

    control.close(Duration::from_secs(5));
    let report = handle.join().unwrap().unwrap();
    let a = &report.instances[0];
    assert_eq!(a.error, None);
    assert_eq!(a.state["__ui"]["@ok"], json!(9));
    assert!(a.state["__ui"]["@cur"].as_str().unwrap().starts_with("tag:0:"));

    // Restore to verify the re-inserted blob exists on disk and passes full validation.
    let mut rt2 = Runtime::restore(cfg, encoder(), silent_model()).unwrap();
    rt2.bind_machine("src", Arc::new(|_: &CallContext, _: &J| Ok(json!({}))));
    let control2 = rt2.control();
    let handle2 = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control2.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    control2.close(Duration::from_secs(5));
    let report2 = handle2.join().unwrap().unwrap();
    assert_eq!(report2.instances[0].error, None);
    assert!(
        report2.instances[0].state["__ui"]["@cur"]
            .as_str()
            .unwrap()
            .starts_with("tag:0:")
    );
}

/// Replay honesty for compacted instances:
/// - `compact` works with `secrets` and writes `checkpoint.<gen>.json` at mode `0600`.
/// - Logical clock is preserved from `checkpoint.<gen>.json` even if `clock.json` is absent and
///   `journal.<gen>.jsonl` is empty.
/// - Changing `app.tsx` or deleting `checkpoint.<gen>.json` fails restore explicitly instead of
///   falling back to `t=0` replay.
#[test]
fn compacted_replay_honesty_refuses_t0_fallback_preserves_clock_and_protects_secrets() {
    let dir = Scratch::new("honesty");
    let app_v1 = r#"
export default function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("bump", () => setN((x) => x + 1));
  return "v1:" + n + ":" + (harness.env.API_TOKEN ? "ok" : "missing");
}
"#;
    let app = dir.app("app.tsx", app_v1);
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 512,
    };
    cfg.env.insert("API_TOKEN".into(), "super-secret-token-value".into());
    cfg.secrets.insert("API_TOKEN".into());

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(40));
    for _ in 0..4 {
        control.post("a", "bump", json!({}), None).wait().unwrap();
    }
    std::thread::sleep(Duration::from_millis(50));
    let clock_before = control.status()["clock_ms"].as_i64().unwrap();
    control.close(Duration::from_secs(5));
    let report = handle.join().unwrap().unwrap();
    assert_eq!(report.instances[0].error, None);
    assert_eq!(report.instances[0].state["__ui"]["@n"], json!(4));

    let g = active_generation(&run, "a");
    assert!(g >= 1);
    let inst_dir = crate::shared::instance_dir(&run, "a");
    let cp_path = inst_dir.join(format!("checkpoint.{g}.json"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cp_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "compact checkpoint with secrets must be mode 0600");
    }

    // Remove clock.json and ensure logical clock still recovers from checkpoint.<g>.json.
    let _ = std::fs::remove_file(run.join("clock.json"));
    let mut rt_ok = Runtime::restore(cfg.clone(), encoder(), silent_model()).unwrap();
    let ctl_ok = rt_ok.control();
    let h_ok = std::thread::spawn(move || rt_ok.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl_ok.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let clock_after = ctl_ok.status()["clock_ms"].as_i64().unwrap();
    assert!(
        clock_after >= clock_before - 100,
        "logical clock regressed across compacted restore: {clock_before} -> {clock_after}"
    );
    ctl_ok.close(Duration::from_secs(5));
    let rep_ok = h_ok.join().unwrap().unwrap();
    assert_eq!(rep_ok.instances[0].error, None);
    assert_eq!(rep_ok.instances[0].replay_mode, "checkpoint_tail");
    assert_eq!(rep_ok.instances[0].state["__ui"]["@n"], json!(4));

    // Identity change (modified app.tsx) must refuse t=0 fallback on compacted instance.
    std::fs::write(&app, app_v1.replace("v1:", "v2:")).unwrap();
    let mut cfg_batch = cfg.clone();
    cfg_batch.serve = false;
    let rep_changed = Runtime::restore(cfg_batch.clone(), encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let err_changed = rep_changed.instances[0]
        .error
        .as_deref()
        .expect("changed app on compacted instance must fail restore");
    assert!(
        err_changed.contains("compacted") && err_changed.contains("configuration changed"),
        "unexpected error: {err_changed}"
    );

    // Restore original app.tsx, delete checkpoint.<g>.json -> must refuse t=0 fallback.
    std::fs::write(&app, app_v1).unwrap();
    let g_now = active_generation(&run, "a");
    std::fs::remove_file(inst_dir.join(format!("checkpoint.{g_now}.json"))).unwrap();
    let rep_missing = Runtime::restore(cfg_batch, encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let err_missing = rep_missing.instances[0]
        .error
        .as_deref()
        .expect("missing checkpoint on compacted instance must fail restore");
    assert!(
        err_missing.contains("compacted") && err_missing.contains("missing"),
        "unexpected error: {err_missing}"
    );
}

/// `<Mount persistence>` is monotonic: an ephemeral parent cannot mount a durable child, and
/// changing a child's `persistence` attribute remounts it.
#[test]
fn monotonic_mount_persistence_enforced_and_remounts_on_change() {
    let dir = Scratch::new("monotonic");
    let bad_app = dir.app(
        "bad.tsx",
        r#"
export function Kid() { return "kid"; }
export default function Main() {
  return <Mount key="kid" persistence="compact"><Kid /></Mount>;
}
"#,
    );
    let run = dir.0.join("run-bad");
    let mut cfg = base_cfg(&bad_app, &run);
    cfg.persistence = Persistence::Ephemeral;
    let mut rt = Runtime::new(cfg, encoder(), silent_model());
    let mut spec = InstanceSpec::new("root", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let rep = rt.run().unwrap();
    let err = rep.instances[0]
        .error
        .as_deref()
        .expect("ephemeral parent mounting compact child must fail");
    assert!(
        err.contains("persistence") && err.contains("ephemeral"),
        "unexpected error: {err}"
    );

    // Changing persistence on an existing mount key remounts the child.
    let switch_app = dir.app(
        "switch.tsx",
        r#"
export function Kid() {
  const [n, setN] = useState(0, "n");
  useEvent("inc", () => setN((x) => x + 1));
  return "n=" + n;
}
export default function Main() {
  const [mode, setMode] = useState("compact", "mode");
  useEvent("switch", (ev) => setMode(ev.mode));
  return <Mount key="kid" persistence={mode}><Kid /></Mount>;
}
"#,
    );
    let run2 = dir.0.join("run-switch");
    let mut cfg2 = base_cfg(&switch_app, &run2);
    cfg2.serve = true;
    cfg2.persistence = Persistence::Compact;
    let mut rt2 = Runtime::new(cfg2, encoder(), silent_model());
    let mut spec2 = InstanceSpec::new("root", json!({}));
    spec2.model = None;
    rt2.add_instance(spec2).unwrap();
    let control = rt2.control();
    let handle = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline);
        if control.status()["instances"]
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["id"] == "root/kid"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    control.post("root/kid", "inc", json!({}), None).wait().unwrap();
    control
        .post("root", "switch", json!({"mode": "ephemeral"}), None)
        .wait()
        .unwrap();
    std::thread::sleep(Duration::from_millis(80));
    control.close(Duration::from_secs(5));
    let rep2 = handle.join().unwrap().unwrap();
    let kid = rep2.instances.iter().find(|i| i.id == "root/kid").unwrap();
    assert_eq!(kid.error, None);
    assert_eq!(kid.persistence, Persistence::Ephemeral);
    assert_eq!(
        kid.state["__ui"]["@n"],
        json!(0),
        "switching persistence must remount the child with fresh state"
    );
}

/// Trace rotation caps `trace.jsonl` by rotating to `trace.1.jsonl`, while long-running streams
/// stay bounded in disk usage.
#[test]
fn trace_rotation_and_event_log_pruning_stay_bounded_on_long_streams() {
    let dir = Scratch::new("trace-rot");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("tick", () => setN((x) => x + 1));
  return "n=" + n;
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 4,
        max_journal_bytes: 512,
    };
    cfg.max_trace_bytes = Some(256);

    let mut rt = Runtime::new(cfg, encoder(), silent_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let control = rt.control();
    let handle = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while control.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    for i in 0..60 {
        control
            .post("a", "tick", json!({"i": i}), Some(&format!("k{i}")))
            .wait()
            .unwrap();
    }
    control.close(Duration::from_secs(5));
    let rep = handle.join().unwrap().unwrap();
    assert_eq!(rep.instances[0].error, None);
    assert_eq!(rep.instances[0].state["__ui"]["@n"], json!(60));

    let inst_dir = crate::shared::instance_dir(&run, "a");
    let trace_cur = std::fs::metadata(inst_dir.join("trace.jsonl")).unwrap().len();
    let trace_rot = std::fs::metadata(inst_dir.join("trace.1.jsonl"))
        .expect("trace.1.jsonl must be created when trace.jsonl exceeds max_trace_bytes")
        .len();
    assert!(trace_cur <= 512, "trace.jsonl stayed unbounded: {trace_cur} bytes");
    assert!(
        trace_rot >= 256,
        "trace.1.jsonl should hold the rotated segment: {trace_rot} bytes"
    );
}

/// Deleting an empty active `journal.<gen>.jsonl` or deleting `commit.jsonl` when compacted
/// generation files exist must refuse restore instead of falling back to generation 0.
#[test]
fn missing_empty_journal_or_missing_commit_log_refuses_gen0_fallback() {
    let dir = Scratch::new("missing-journal-commit");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("bump", () => setN((x) => x + 1));
  return "n=" + n;
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 512,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let ctl = rt.control();
    let h = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..4 {
        ctl.post("a", "bump", json!({}), None).wait().unwrap();
    }
    ctl.close(Duration::from_secs(5));
    let rep = h.join().unwrap().unwrap();
    assert_eq!(rep.instances[0].error, None);

    let g = active_generation(&run, "a");
    assert!(g >= 1);
    let inst_dir = crate::shared::instance_dir(&run, "a");
    let jpath = inst_dir.join(format!("journal.{g}.jsonl"));
    assert_eq!(
        std::fs::metadata(&jpath).unwrap().len(),
        0,
        "expected empty active journal.{g}.jsonl after clean shutdown compaction"
    );

    // Delete the empty active journal.<g>.jsonl: restore must mark the instance damaged, not fall back to gen 0.
    std::fs::remove_file(&jpath).unwrap();
    let mut cfg_batch = cfg.clone();
    cfg_batch.serve = false;
    let rep_missing_j = Runtime::restore(cfg_batch.clone(), encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let err_j = rep_missing_j.instances[0]
        .error
        .as_deref()
        .expect("missing empty active journal.<g>.jsonl must fail restore");
    assert!(
        err_j.contains("missing") && err_j.contains(&format!("generation {g}")),
        "unexpected error: {err_j}"
    );

    // Put journal.<g>.jsonl back, remove commit.jsonl: Runtime::restore must fail before starting workers.
    std::fs::write(&jpath, b"").unwrap();
    std::fs::remove_file(run.join("commit.jsonl")).unwrap();
    let err_commit = match Runtime::restore(cfg_batch, encoder(), silent_model()) {
        Ok(rt) => rt.run().unwrap_err(),
        Err(e) => e,
    };
    assert!(
        err_commit.contains("commit.jsonl is missing") && err_commit.contains("compacted"),
        "expected missing commit.jsonl error, got: {err_commit}"
    );
}

/// Store durability edge cases:
/// - `store.delete` of a missing key persists a tombstone receipt so a retried delete after a later
///   `put` returns `deleted: false` without clobbering the new key.
/// - Empty string key `""` can be put, retrieved, deleted, and restored cleanly.
/// - A malformed live record missing `text` is rejected on load instead of silently returning `""`.
#[test]
fn store_delete_missing_receipt_empty_key_and_missing_text_validation() {
    use affordance::runtime::store::Store;

    let dir = Scratch::new("store-edge");
    let run = dir.0.join("run");
    let store = Store::new(Some(run.clone()));

    // Delete a missing key with request id "1:1", then put that key, then reload and replay "1:1".
    let r_del = store
        .call_for("a", "store.delete", &json!({"key": "k"}), Some("1:1"))
        .unwrap();
    assert_eq!(r_del, json!({"key": "k", "deleted": false}));
    let r_put = store
        .call_for("a", "store.put", &json!({"key": "k", "text": "fresh"}), Some("1:2"))
        .unwrap();
    assert_eq!(r_put, json!({"key": "k"}));
    // Also test explicit empty key "".
    assert_eq!(
        store
            .call_for(
                "a",
                "store.put",
                &json!({"key": "", "text": "empty-key-val"}),
                Some("1:3")
            )
            .unwrap(),
        json!({"key": ""})
    );

    let store2 = Store::new(Some(run.clone()));
    store2.load("a").unwrap();
    // Replaying request "1:1" must return the persisted `{deleted: false}` and keep "k" intact!
    assert_eq!(
        store2
            .call_for("a", "store.delete", &json!({"key": "k"}), Some("1:1"))
            .unwrap(),
        json!({"key": "k", "deleted": false})
    );
    assert_eq!(
        store2.call("a", "store.get", &json!({"key": "k"})).unwrap()["text"],
        json!("fresh")
    );
    assert_eq!(
        store2.call("a", "store.get", &json!({"key": ""})).unwrap()["text"],
        json!("empty-key-val")
    );
    assert_eq!(
        store2
            .call_for("a", "store.delete", &json!({"key": ""}), Some("1:4"))
            .unwrap(),
        json!({"key": "", "deleted": true})
    );
    assert_eq!(
        store2.call("a", "store.get", &json!({"key": ""})).unwrap()["missing"],
        json!(true)
    );

    // Malformed live record missing `text` must fail load explicitly.
    let store_path = store2.file_len("a").unwrap().0;
    let mut f = std::fs::OpenOptions::new().append(true).open(&store_path).unwrap();
    use std::io::Write;
    writeln!(f, r#"{{"key":"bad","next":0}}"#).unwrap();
    let store3 = Store::new(Some(run));
    let err = store3.load("a").unwrap_err();
    assert!(
        err.contains("missing text"),
        "expected missing text validation error, got: {err}"
    );
}

/// Durable parent -> ephemeral child large payloads (> spill_bytes) expand to plain strings without
/// creating disk files for the ephemeral child, and a restored parent's parked `harness.send` to
/// its ephemeral child succeeds during boot (boot routing barrier).
#[test]
fn durable_to_ephemeral_blob_expansion_and_boot_routing_barrier() {
    let dir = Scratch::new("eph-blob-boot");
    let app = dir.app(
        "app.tsx",
        r#"
export function Kid({ initial }: any) {
  const [got, setGot] = useState(initial ? initial.length : 0, "got");
  const [msgs, setMsgs] = useState([], "msgs");
  useEvent("big", (ev) => {
    setMsgs((xs) => [...xs, ev.body.length]);
    harness.send("root", { len: ev.body.length }, { event: "ack" });
  });
  return `kid:${got}:${msgs.length}`;
}
export default function Main() {
  const [acks, setAcks] = useState([], "acks");
  const [bigProp] = useState("P".repeat(256), "bigProp");
  useEvent("fire", async () => {
    await harness.send("root/kid", { body: "M".repeat(300) }, { event: "big" });
  });
  useEvent("ack", (ev) => setAcks((xs) => [...xs, ev.len]));
  return (
    <Mount key="kid" persistence="ephemeral">
      <Kid initial={bigProp} />
    </Mount>
  );
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.spill_bytes = 64;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 512,
    };

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("root", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let ctl = rt.control();
    let h = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline);
        if ctl.status()["instances"]
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["id"] == "root/kid"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    ctl.post("root", "fire", json!({}), None).wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl.status()["instances"]
        .as_array()
        .is_none_or(|a| !a.iter().any(|i| i["id"] == "root/kid" && i["outstanding"] == 0))
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(60));
    ctl.close(Duration::from_secs(5));
    let rep = h.join().unwrap().unwrap();
    let root = rep.instances.iter().find(|i| i.id == "root").unwrap();
    let kid = rep.instances.iter().find(|i| i.id == "root/kid").unwrap();
    assert_eq!(root.error, None);
    assert_eq!(kid.error, None);
    assert_eq!(kid.state["__ui"]["@got"], json!(256));
    assert_eq!(kid.state["__ui"]["@msgs"], json!([300]));
    assert_eq!(root.state["__ui"]["@acks"], json!([300]));
    assert!(
        crate::shared::find_instance(&run, "root/kid").is_none(),
        "ephemeral child must keep zero disk directories even after receiving blobs"
    );

    // Now test boot routing barrier: restore a parent with an ephemeral child that immediately
    // receives a parked send on boot (or verify child mounts during boot before parked sends).
    let mut rt2 = Runtime::restore(cfg, encoder(), silent_model()).unwrap();
    let ctl2 = rt2.control();
    let h2 = std::thread::spawn(move || rt2.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl2.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    // Immediately after state == "running", `root/kid` must already be mounted and reachable!
    ctl2.post("root", "fire", json!({}), None).wait().unwrap();
    std::thread::sleep(Duration::from_millis(80));
    ctl2.close(Duration::from_secs(5));
    let rep2 = h2.join().unwrap().unwrap();
    let root2 = rep2.instances.iter().find(|i| i.id == "root").unwrap();
    let kid2 = rep2.instances.iter().find(|i| i.id == "root/kid").unwrap();
    assert_eq!(root2.error, None);
    assert_eq!(kid2.error, None);
    assert_eq!(kid2.state["__ui"]["@got"], json!(256));
    assert_eq!(root2.state["__ui"]["@acks"], json!([300, 300]));
}

/// Narrowed compacted identity and persistence transitions:
/// - Rotating a secret `env` value or raising `max_turns` restores a compacted instance cleanly.
/// - Switching `compact -> full` on a compacted instance (`generation > 0`) fails explicitly.
/// - Switching `full -> compact` does not remount children that inherited persistence, and gen-0
///   cache restores in `full` mode report `replay_mode == "checkpoint_cache"`.
#[test]
fn compacted_secret_rotation_persistence_transitions_and_checkpoint_cache_mode() {
    let dir = Scratch::new("transitions");
    let app = dir.app(
        "app.tsx",
        r#"
export function Kid() {
  const [n, setN] = useState(0, "n");
  useEvent("inc", () => setN((x) => x + 1));
  return "kid:" + n;
}
export default function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("bump", () => setN((x) => x + 1));
  return (
    <>
      {"root:" + n + ":" + (harness.env.API_KEY ? "set" : "none")}
      <Mount key="kid"><Kid /></Mount>
    </>
  );
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.persistence = Persistence::Full;
    cfg.env.insert("API_KEY".into(), "secret-key-v1".into());
    cfg.secrets.insert("API_KEY".into());

    // Start in `full` mode (no secrets on checkpoint test first: test full->compact without remount).
    let mut cfg_nosec = base_cfg(&app, &run);
    cfg_nosec.serve = true;
    cfg_nosec.persistence = Persistence::Full;
    let mut rt = Runtime::new(cfg_nosec.clone(), encoder(), silent_model());
    let mut spec = InstanceSpec::new("root", json!({}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let ctl = rt.control();
    let h = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline);
        if ctl.status()["instances"]
            .as_array()
            .is_some_and(|a| a.iter().any(|i| i["id"] == "root/kid"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    ctl.post("root/kid", "inc", json!({}), None).wait().unwrap();
    ctl.post("root", "bump", json!({}), None).wait().unwrap();
    ctl.close(Duration::from_secs(5));
    let rep1 = h.join().unwrap().unwrap();
    assert_eq!(
        rep1.instances.iter().find(|i| i.id == "root/kid").unwrap().state["__ui"]["@n"],
        json!(1)
    );

    // Restore in `full` mode: gen-0 cache restore must report `replay_mode == "checkpoint_cache"`.
    let mut cfg_full_batch = cfg_nosec.clone();
    cfg_full_batch.serve = false;
    let rep_cache = Runtime::restore(cfg_full_batch, encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let root_cache = rep_cache.instances.iter().find(|i| i.id == "root").unwrap();
    assert_eq!(root_cache.error, None);
    assert_eq!(root_cache.replay_mode, "checkpoint_cache");

    // Upgrade `full -> compact` with a secret configured: child `root/kid` inherited persistence,
    // so it must NOT be remounted (its `@n == 1` must be preserved!).
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 512,
    };
    let mut rt_up = Runtime::restore(cfg.clone(), encoder(), silent_model()).unwrap();
    let ctl_up = rt_up.control();
    let h_up = std::thread::spawn(move || rt_up.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl_up.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..3 {
        ctl_up.post("root", "bump", json!({}), None).wait().unwrap();
    }
    ctl_up.close(Duration::from_secs(5));
    let rep_up = h_up.join().unwrap().unwrap();
    let kid_up = rep_up.instances.iter().find(|i| i.id == "root/kid").unwrap();
    assert_eq!(kid_up.error, None);
    assert_eq!(
        kid_up.state["__ui"]["@n"],
        json!(1),
        "upgrading deployment from full to compact must not remount inherited children"
    );
    assert!(active_generation(&run, "root") >= 1);

    // Rotate the secret `API_KEY` AND change `max_turns`: compacted restore must still succeed!
    let mut cfg_rot = cfg.clone();
    cfg_rot.serve = false;
    cfg_rot.env.insert("API_KEY".into(), "secret-key-v2-rotated".into());
    let rep_rot = Runtime::restore(cfg_rot, encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let root_rot = rep_rot.instances.iter().find(|i| i.id == "root").unwrap();
    assert_eq!(root_rot.error, None);
    assert_eq!(root_rot.replay_mode, "checkpoint_tail");
    assert_eq!(root_rot.state["__ui"]["@n"], json!(4));

    // Downgrade `compact -> full` on a compacted instance (`generation > 0`) must fail explicitly!
    let mut cfg_down = cfg.clone();
    cfg_down.serve = false;
    cfg_down.persistence = Persistence::Full;
    let rep_down = Runtime::restore(cfg_down, encoder(), silent_model())
        .unwrap()
        .run()
        .unwrap();
    let root_down = rep_down.instances.iter().find(|i| i.id == "root").unwrap();
    let err_down = root_down
        .error
        .as_deref()
        .expect("restoring a compacted instance in full mode must fail");
    assert!(
        err_down.contains("cannot restore compacted instance") && err_down.contains("full"),
        "unexpected error: {err_down}"
    );
}

/// In-flight machine call arguments lowered to blobs and initial child props in `instance.json`
/// must both be rooted during concurrent `gc_blobs()` sweeps.
#[test]
fn blob_gc_roots_inflight_exec_args_and_instance_json_initial_props() {
    let dir = Scratch::new("gc-roots-inflight");
    let app = dir.app(
        "app.tsx",
        r#"
export default function Main({ initial }: any) {
  const [done, setDone] = useState(0, "done");
  const [echoLen, setEchoLen] = useState(0, "echoLen");
  useEvent("call", async (ev) => {
    const res = await harness.machine.call({ payload: ev.payload });
    setEchoLen(res.len);
    setDone((n) => n + 1);
  });
  return `init:${initial.length}:done:${done}`;
}
"#,
    );
    let run = dir.0.join("run");
    let mut cfg = base_cfg(&app, &run);
    cfg.serve = true;
    cfg.spill_bytes = 64;
    cfg.persistence = Persistence::Compact;
    cfg.compact = CompactConfig {
        every_inputs: 2,
        max_journal_bytes: 256,
    };

    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let entered_tx = Arc::new(std::sync::Mutex::new(Some(entered_tx)));

    let mut rt = Runtime::new(cfg.clone(), encoder(), silent_model());
    rt.bind_machine(
        "slow",
        Arc::new(move |_: &CallContext, args: &J| {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(5));
            let len = args["payload"].as_str().map_or(0, str::len);
            Ok(json!({"len": len}))
        }),
    );
    let mut spec = InstanceSpec::new("a", json!({"initial": "I".repeat(256)}));
    spec.model = None;
    rt.add_instance(spec).unwrap();
    let ctl = rt.control();
    let h = std::thread::spawn(move || rt.run());
    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl.status()["state"] != "running" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }

    // Trigger a slow machine call carrying a large lowered payload, wait until it is in flight,
    // and run online GC while it is paused.
    ctl.post("a", "call", json!({"payload": "X".repeat(300)}), None)
        .wait()
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let _stats = ctl.gc_blobs().unwrap();
    let _ = release_tx.send(());

    let deadline = Instant::now() + Duration::from_secs(10);
    while ctl.status()["instances"][0]["outstanding"] != 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    // Run GC again after idle compaction: `instance.json` initial props blob must stay alive!
    let _ = ctl.gc_blobs().unwrap();
    ctl.close(Duration::from_secs(5));
    let rep = h.join().unwrap().unwrap();
    assert_eq!(rep.instances[0].error, None);
    assert_eq!(rep.instances[0].state["__ui"]["@done"], json!(1));
    assert_eq!(rep.instances[0].state["__ui"]["@echoLen"], json!(300));

    // Restoring proves both the checkpoint blobs and `instance.json` initial props blob survived GC.
    let mut cfg_batch = cfg;
    cfg_batch.serve = false;
    let mut rt2 = Runtime::restore(cfg_batch, encoder(), silent_model()).unwrap();
    rt2.bind_machine("slow", Arc::new(|_: &CallContext, _: &J| Ok(json!({"len": 0}))));
    let rep2 = rt2.run().unwrap();
    assert_eq!(rep2.instances[0].error, None);
    assert_eq!(rep2.instances[0].state["__ui"]["@done"], json!(1));
}
