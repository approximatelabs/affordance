//! Group commit and crash recovery: journals are committed together, and a crash between two
//! commits resumes from a consistent cut of every journal.
use crate::tokenizer;
use serde_json::{Value as J, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Askers send numbered messages, one at a time, to a hub on its own worker, each carrying the
/// clock it was sent at; the hub records every message it takes and echoes it back.
const APP: &str = r#"export default function Main({role, hub, n}) {
  const [k, setK] = useState(0, 'k');
  const [sent, setSent] = useState([], 'sent');
  const [got, setGot] = useState([], 'got');
  useEvent('op', p => { setGot(g => [...g, [p.from, p.seq, p.at]]); harness.send(p.from, {seq: p.seq}, {event: 'echo'}); });
  useEvent('echo', p => setK(p.seq + 1));
  useEffect(() => {
    if (role !== 'asker') return;
    if (k < n) { const at = harness.clock_ms; setSent(s => [...s, at]); harness.send(hub, {seq: k, at}, {event: 'op'}); }
    else harness.stop({done: n});
  }, [k]);
  return 'echo';
}"#;
const ASKERS: usize = 3;
const N: usize = 1500;

/// Where the last commit left each file of a kind (`journals`, `stores`).
fn cut_of(dir: &Path, kind: &str) -> serde_json::Map<String, J> {
    let mut cut = serde_json::Map::new();
    for line in std::fs::read_to_string(dir.join("commit.jsonl")).unwrap().lines() {
        let Ok(v) = serde_json::from_str::<J>(line) else { break };
        for (id, at) in v[kind].as_object().into_iter().flatten() {
            cut.insert(id.clone(), at.clone());
        }
    }
    cut
}
/// How much of an instance's file the last commit covers.
fn covered(cut: &serde_json::Map<String, J>, id: &str) -> u64 {
    cut.get(id).map_or(0, |at| at[2].as_u64().unwrap())
}
/// Remove the last line of the commit log: a crash before that commit was synced leaves the log
/// without it, and what it covered uncommitted.
fn drop_last_commit(dir: &Path) {
    let path = dir.join("commit.jsonl");
    let log = std::fs::read_to_string(&path).unwrap();
    let kept = log.trim_end().rfind('\n').expect("a commit is left") + 1;
    std::fs::write(&path, &log[..kept]).unwrap();
}
/// Start the run of `cfg_path`, and kill it when `ready`.
fn kill_when(cfg_path: &Path, mut ready: impl FnMut() -> bool) {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .arg("run")
        .arg(cfg_path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(Instant::now() < deadline, "the run made no progress");
        assert!(
            child.try_wait().unwrap().is_none(),
            "the run ended before it could be killed"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    child.kill().unwrap();
    child.wait().unwrap();
}
fn commits(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("commit.jsonl")).map_or(0, |t| t.lines().count())
}
fn len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}
fn state(dir: &Path, id: &str) -> J {
    let snap: J =
        serde_json::from_slice(&std::fs::read(crate::shared::instance_dir(dir, id).join("snapshot.json")).unwrap())
            .unwrap();
    assert!(snap["error"].is_null(), "{id}: {}", snap["error"]);
    snap["state"]["__ui"].clone()
}

/// The process is killed, and the last commits did not reach the disk. The askers then lose everything after the last
/// commit (as a power loss would) while the hub keeps all it wrote: the hub's journal holds
/// messages whose sends the askers no longer have. Recovery cuts every journal back to the last
/// commit, so on restore each message is taken exactly once, with the clock of the send the
/// asker's journal kept (a message from the lost timeline carries another clock).
#[test]
fn a_crash_between_commits_resumes_from_a_consistent_cut() {
    let root = std::env::temp_dir().join(format!("aff-group-commit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let app = root.join("echo.tsx");
    std::fs::write(&app, APP).unwrap();
    let dir: PathBuf = root.join("run");
    let mut agents = vec![json!({"id": "hub", "model": null, "props": {"role": "hub"}, "dedicated_worker": true})];
    for i in 0..ASKERS {
        agents
            .push(json!({"id": format!("asker-{i}"), "model": null, "props": {"role": "asker", "hub": "hub", "n": N}}));
    }
    let cfg = json!({"app": {"view": app, "tokenizer": tokenizer::path()}, "model": {"kind": "sglang", "url": "http://127.0.0.1:1", "context": "none"},
        "instances": agents, "dir": dir, "workers": 2});
    let cfg_path = root.join("run.json");
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();

    // Killed while messages go back and forth, a few commits in.
    kill_when(&cfg_path, || {
        let hub = crate::shared::find_instance(&dir, "hub").map(|d| d.join("journal.jsonl"));
        commits(&dir) >= 4 && hub.is_some_and(|hub| len(&hub) > 20_000)
    });
    // The power loss: the latest commits are gone, back to one after which both the hub and the
    // askers wrote more, and the askers lose what it does not cover.
    let journal = |id: &str| crate::shared::instance_dir(&dir, id).join("journal.jsonl");
    let askers: Vec<String> = (0..ASKERS).map(|i| format!("asker-{i}")).collect();
    let cut = loop {
        let cut = cut_of(&dir, "journals");
        let uncommitted = |id: &str| len(&journal(id)) > covered(&cut, id);
        if uncommitted("hub") && askers.iter().any(|id| uncommitted(id)) {
            break cut;
        }
        drop_last_commit(&dir);
    };
    for id in &askers {
        let file = std::fs::OpenOptions::new().write(true).open(journal(id)).unwrap();
        file.set_len(covered(&cut, id)).unwrap();
    }

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .arg("run")
        .arg(&cfg_path)
        .arg("--restore")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        std::fs::read_dir(crate::shared::instance_dir(&dir, "hub"))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("uncommitted-journal-")),
        "the hub's uncommitted lines are set aside"
    );
    let hub = state(&dir, "hub");
    let got = hub["@got"].as_array().unwrap();
    assert_eq!(got.len(), ASKERS * N, "every message is taken exactly once");
    for i in 0..ASKERS {
        let id = format!("asker-{i}");
        let asker = state(&dir, &id);
        assert_eq!(asker["@k"], json!(N));
        let sent = asker["@sent"].as_array().unwrap();
        assert_eq!(sent.len(), N);
        let taken: Vec<&J> = got.iter().filter(|m| m[0] == json!(id)).collect();
        assert_eq!(taken.len(), N);
        for (seq, m) in taken.iter().enumerate() {
            assert_eq!(m[1], json!(seq), "{id}: in order, once each");
            assert_eq!(m[2], sent[seq], "{id} #{seq}: the hub took the send the asker kept");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Each step, an asker puts a store entry and sends the hub a 70 KiB text (a blob in the hub's
/// journal, and in its state); the hub echoes. Blob and store files are synced by the commits,
/// not by each write.
const FILES_APP: &str = r#"export default function Main({role, hub, n, me}) {
  const [k, setK] = useState(0, 'k');
  const [keys, setKeys] = useState([], 'keys');
  const [got, setGot] = useState([], 'got');
  const [last, setLast] = useState('', 'last');
  useEvent('op', p => { setGot(g => [...g, [p.from, p.seq, p.text.length, p.text.slice(-12)]]); setLast(p.text); harness.send(p.from, {seq: p.seq}, {event: 'echo'}); });
  useEvent('echo', p => setK(p.seq + 1));
  useEffect(() => {
    if (role !== 'asker') return;
    if (k >= n) { harness.stop({done: n}); return; }
    harness.store.put({text: me + ' note ' + k}).then(({key}) => {
      setKeys(ks => [...ks, [key, k]]);
      harness.send(hub, {seq: k, text: (me + ':' + k + ':').padEnd(70 * 1024, '.') + me + '#' + String(k).padStart(5, '0')}, {event: 'op'});
    });
  }, [k]);
  return 'files';
}"#;

/// Every blob reference in a JSON text: (sha256, bytes).
fn blob_refs(text: &str) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find("\\u0000blob:") {
        let tail = &rest[i + "\\u0000blob:".len()..];
        let mut parts = tail.split(':');
        let (Some(hash), Some(bytes)) = (parts.next(), parts.next()) else {
            break;
        };
        out.push((hash.to_string(), bytes.parse().unwrap()));
        rest = &tail[64..];
    }
    out
}
fn prefix(path: &Path, len: u64) -> String {
    let bytes = std::fs::read(path).unwrap_or_default();
    String::from_utf8_lossy(&bytes[..(len as usize).min(bytes.len())]).into_owned()
}
/// Killed between commits, then a power loss simulated: every journal and store loses what
/// the last commit did not cover, and every blob file no committed line (or synced recovery
/// image) refers to is left empty, as a file renamed into place before its data reached the
/// disk can be. On restore, every blob any journal, store or image refers to exists with its
/// content, every key an asker learned reads back its text, and the hub took each text once.
#[test]
fn a_crash_between_commits_keeps_every_blob_and_store_entry_a_committed_line_refers_to() {
    const N: usize = 40;
    let root = std::env::temp_dir().join(format!("aff-group-commit-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let app = root.join("files.tsx");
    std::fs::write(&app, FILES_APP).unwrap();
    let dir: PathBuf = root.join("run");
    let mut agents = vec![json!({"id": "hub", "model": null, "props": {"role": "hub"}, "dedicated_worker": true})];
    for i in 0..ASKERS {
        agents.push(json!({"id": format!("asker-{i}"), "model": null, "props": {"role": "asker", "hub": "hub", "n": N, "me": format!("asker-{i}")}}));
    }
    let cfg = json!({"app": {"view": app, "tokenizer": tokenizer::path()}, "model": {"kind": "sglang", "url": "http://127.0.0.1:1", "context": "none"},
        "instances": agents, "dir": dir, "workers": 2});
    let cfg_path = root.join("run.json");
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();
    let mut ids = vec!["hub".to_string()];
    ids.extend((0..ASKERS).map(|i| format!("asker-{i}")));
    // Killed while blobs are written, a few commits in.
    kill_when(&cfg_path, || {
        commits(&dir) >= 4 && std::fs::read_dir(dir.join("blobs")).map_or(0, |d| d.count()) >= 20
    });
    // The power loss: the latest commits are gone, back to one that does not cover every blob.
    let instance = |id: &str| crate::shared::instance_dir(&dir, id);
    let (journals, stores, uncovered) = loop {
        let (journals, stores) = (cut_of(&dir, "journals"), cut_of(&dir, "stores"));
        let mut keep = std::collections::BTreeSet::new();
        for id in &ids {
            let image = std::fs::read_to_string(instance(id).join("checkpoint.json")).unwrap_or_default();
            for text in [
                prefix(&instance(id).join("journal.jsonl"), covered(&journals, id)),
                prefix(&instance(id).join("store.jsonl"), covered(&stores, id)),
                image,
            ] {
                keep.extend(blob_refs(&text).into_iter().map(|(hash, _)| hash));
            }
        }
        let blobs = std::fs::read_dir(dir.join("blobs")).unwrap().flatten();
        let named = blobs.map(|e| e.file_name().to_string_lossy().into_owned());
        let uncovered: Vec<String> = named.filter(|n| n.len() == 64 && !keep.contains(n)).collect();
        if !uncovered.is_empty() {
            break (journals, stores, uncovered);
        }
        drop_last_commit(&dir);
    };
    for id in &ids {
        for (file, cut) in [("journal.jsonl", &journals), ("store.jsonl", &stores)] {
            if let Ok(file) = std::fs::OpenOptions::new().write(true).open(instance(id).join(file)) {
                file.set_len(covered(cut, id)).unwrap();
            }
        }
    }
    for hash in uncovered {
        std::fs::File::create(dir.join("blobs").join(hash)).unwrap();
    }

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .arg("run")
        .arg(&cfg_path)
        .arg("--restore")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // Every reference anywhere reads back its content.
    for id in &ids {
        for file in ["journal.jsonl", "store.jsonl", "checkpoint.json", "snapshot.json"] {
            let text = std::fs::read_to_string(crate::shared::instance_dir(&dir, id).join(file)).unwrap_or_default();
            for (hash, bytes) in blob_refs(&text) {
                let content = std::fs::read(dir.join("blobs").join(&hash))
                    .unwrap_or_else(|e| panic!("{id}/{file}: blob {hash}: {e}"));
                assert_eq!(content.len() as u64, bytes, "{id}/{file}: blob {hash} has its length");
                assert_eq!(
                    affordance::sha256_hex(&content),
                    hash,
                    "{id}/{file}: blob {hash} has its content"
                );
            }
        }
    }
    let hub = state(&dir, "hub");
    let got = hub["@got"].as_array().unwrap();
    assert_eq!(got.len(), ASKERS * N, "every text is taken exactly once");
    for i in 0..ASKERS {
        let id = format!("asker-{i}");
        let taken: Vec<&J> = got.iter().filter(|m| m[0] == json!(id)).collect();
        for (seq, m) in taken.iter().enumerate() {
            assert_eq!(m[1], json!(seq));
            assert_eq!(m[2], json!(70 * 1024 + id.len() + 6), "{id} #{seq}");
            assert_eq!(m[3], json!(format!("{}#{seq:05}", &id[id.len() - 6..])), "{id} #{seq}");
        }
        // Every key the asker learned reads back the text it put.
        let records: Vec<J> = std::fs::read_to_string(crate::shared::instance_dir(&dir, &id).join("store.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let keys = state(&dir, &id)["@keys"].as_array().unwrap().clone();
        assert_eq!(keys.len(), N);
        // One record per put: a put made again on restore (its record committed, its result not)
        // got the key it already had rather than a second entry.
        assert_eq!(records.len(), N, "{id}: one store record per put");
        for pair in keys {
            let (key, k) = (pair[0].as_str().unwrap(), pair[1].as_u64().unwrap());
            let text = records
                .iter()
                .rev()
                .find(|r| r["key"] == key)
                .unwrap_or_else(|| panic!("{id}: key {key} is in its store"))["text"]
                .clone();
            assert_eq!(text, json!(format!("{id} note {k}")), "{id}: key {key}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A root mounts a child; another root, on its own worker, sends the child numbered messages one
/// at a time, and the child records each and echoes it back. A send that is not delivered is
/// counted.
const FAMILY_APP: &str = r#"export function Kid() {
  const [got, setGot] = useState([], 'got');
  useEffect(() => { harness.send('q', {}, {event: 'ready'}); }, []);
  useEvent('op', p => { setGot(g => [...g, p.seq]); harness.send('q', {seq: p.seq}, {event: 'echo'}); });
  return 'kid';
}
export function Parent() { return <Mount key="kid"><Kid/></Mount>; }
export default function Sender({n}) {
  const [k, setK] = useState(0, 'k');
  const [ready, setReady] = useState(false, 'ready');
  const [failed, setFailed] = useState([], 'failed');
  useEvent('ready', () => setReady(true));
  useEvent('echo', p => setK(p.seq + 1));
  useEffect(() => {
    if (!ready) return;
    if (k < n) harness.send('p/kid', {seq: k}, {event: 'op'}).then(r => { if (!r.delivered) setFailed(f => [...f, k]); }, e => setFailed(f => [...f, k]));
    else harness.stop({done: n});
  }, [k, ready]);
  return 'sender';
}"#;

/// "A message to another agent's child survives crashes." The run is killed three times while a
/// root on one worker passes messages to a child of a root on another, and restored each time:
/// every restore rebuilds the child before any send goes out, so no send fails, the child takes
/// every message exactly once, and the sender hears every echo.
#[test]
fn a_parent_and_its_child_restored_after_crashes_lose_no_message() {
    const N: usize = 400;
    let root = std::env::temp_dir().join(format!("aff-family-crash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let app = root.join("family.tsx");
    std::fs::write(&app, FAMILY_APP).unwrap();
    let dir: PathBuf = root.join("run");
    let cfg = json!({"app": {"view": app, "tokenizer": tokenizer::path()}, "model": {"kind": "sglang", "url": "http://127.0.0.1:1", "context": "none"},
        "instances": [{"id": "p", "model": null, "entry": "Parent", "dedicated_worker": true},
                      {"id": "q", "model": null, "props": {"n": N}, "dedicated_worker": true}], "dir": dir, "workers": 2});
    let cfg_path = root.join("run.json");
    std::fs::write(&cfg_path, cfg.to_string()).unwrap();
    let mut kills = 0;
    for round in 0..3 {
        let mut run = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"));
        run.arg("run").arg(&cfg_path);
        if round > 0 {
            run.arg("--restore");
        }
        let log = root.join(format!("round-{round}.log"));
        let mut child = run
            .stdout(std::fs::File::create(root.join(format!("round-{round}.out"))).unwrap())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let (start, deadline) = (commits(&dir), Instant::now() + Duration::from_secs(60));
        while commits(&dir) < start + 5 && child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the run made no progress");
            std::thread::sleep(Duration::from_millis(2));
        }
        if child.try_wait().unwrap().is_none() {
            child.kill().unwrap();
            kills += 1;
        }
        child.wait().unwrap();
    }
    assert!(
        kills > 0,
        "the run finished before any kill: {}{}",
        std::fs::read_to_string(root.join("round-0.out")).unwrap_or_default(),
        std::fs::read_to_string(root.join("round-0.log")).unwrap_or_default()
    );
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_affordance"))
        .arg("run")
        .arg(&cfg_path)
        .arg("--restore")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(state(&dir, "q")["@k"], json!(N));
    assert_eq!(state(&dir, "q")["@failed"], json!([]), "no send failed");
    let got = state(&dir, "p/kid")["@got"].clone();
    assert_eq!(
        got,
        json!((0..N).collect::<Vec<_>>()),
        "every message, in order, once each"
    );
    let _ = std::fs::remove_dir_all(&root);
}
