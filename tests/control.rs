//! A run driven from outside over its control socket (`affordance run --control PATH`) and by
//! signals, as a fleet manager and a terminal drive one: the real command, a real socket.
use crate::controller::Controller;
use serde_json::{Value as J, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A deployment in a fresh directory: `app` as its one agent (no model), kept running.
fn deployment(name: &str, app: &str, home: Option<&Path>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aff-control-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.tsx"), app).unwrap();
    let mut d = json!({
        "app": {"view": "app.tsx", "entry": "Main"},
        "model": {"kind": "chat", "url": "http://127.0.0.1:9/v1", "model": "x", "context": 1000},
        "instances": [{"id": "a", "model": null}],
        "dir": "run",
        "keep_running": true,
        "max_wall_s": 60
    });
    if let Some(home) = home {
        d["machines"] = json!({"home": {"kind": "local", "home": home}});
    }
    std::fs::write(dir.join("deployment.json"), d.to_string()).unwrap();
    dir
}

fn start(dir: &Path, restore: bool) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_affordance"));
    command
        .arg("run")
        .arg("deployment.json")
        .arg("--control")
        .arg(dir.join("control.sock"))
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if restore {
        command.arg("--restore");
    }
    command.spawn().unwrap()
}

fn summary(child: Child) -> J {
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    serde_json::from_slice(&out.stdout).unwrap()
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

const COUNTER: &str = r#"export function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("add", ({by}) => setN(x => x + by));
  return <box>{`n=${n}`}</box>;
}"#;

#[test]
fn a_controller_posts_reads_the_status_and_closes_a_run_over_its_socket() {
    let dir = deployment("socket", COUNTER, None);
    let child = start(&dir, false);
    let mut c = Controller::connect(&dir.join("control.sock"));
    wait_for("the run starts", || {
        c.call(json!({"type": "status"}))["value"]["state"] == "running"
    });
    // A post is answered once its line is committed; one to no such instance says so.
    let posted = c.call(json!({"type": "event", "name": "add", "payload": {"by": 2}, "key": "op-1"}));
    assert_eq!(posted["type"], "result", "{posted}");
    let missing = c.call(json!({"type": "event", "target": "nobody", "name": "add"}));
    assert_eq!(
        (missing["type"].as_str(), missing["message"].as_str()),
        (Some("error"), Some("no instance nobody"))
    );
    let unknown = c.call(json!({"type": "pause"}));
    assert_eq!(unknown["type"], "error", "{unknown}");
    assert_eq!(c.call(json!({"type": "set_model_limit", "limit": 0}))["type"], "result");
    let status = c.call(json!({"type": "status"}))["value"].clone();
    assert_eq!(status["instances"][0]["id"], "a", "{status}");
    // A second controller sees the same run; the first disconnecting leaves it running.
    drop(c);
    let mut c = Controller::connect(&dir.join("control.sock"));
    assert_eq!(c.call(json!({"type": "status"}))["value"]["state"], "running");
    c.close(10_000);
    let exit = std::iter::from_fn(|| c.line())
        .find(|l| l["type"] == "exit")
        .expect("told the run ended");
    assert_eq!(exit["ended"], "closed");
    let report = summary(child);
    assert_eq!(report["ended"], "closed");
    assert!(!dir.join("control.sock").exists(), "the socket is removed with the run");
    // Restored, the same key is taken once: posted again, it is journaled but changes nothing.
    let child = start(&dir, true);
    let mut c = Controller::connect(&dir.join("control.sock"));
    let again = c.call(json!({"type": "event", "name": "add", "payload": {"by": 2}, "key": "op-1"}));
    assert_eq!(again["type"], "result", "{again}");
    let more = c.call(json!({"type": "event", "name": "add", "payload": {"by": 5}, "key": "op-2"}));
    assert_eq!(more["type"], "result", "{more}");
    c.close(0);
    summary(child);
    let snapshot: J =
        serde_json::from_slice(&std::fs::read(crate::shared::inst(&dir, "run/a/snapshot.json")).unwrap()).unwrap();
    assert_eq!(
        snapshot["state"]["__ui"]["@n"], 7,
        "2, then 5; the repeated key changed nothing: {snapshot}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A run ends if one of its machines cannot be started. An event that was posted by then is answered
/// all the same, and the run waits for nothing else.
#[test]
fn a_run_that_cannot_start_answers_a_posted_event_and_ends() {
    let dir = deployment("no-start", COUNTER, None);
    let path = dir.join("deployment.json");
    let mut d: J = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    // The run opens its socket and then starts the machines in this order, which leaves time to post.
    for i in 0..40 {
        d["machines"][format!("m{i}")] = json!({"kind": "command", "argv": ["sleep", "60"], "persistent": true});
    }
    d["machines"]["missing"] = json!({"kind": "command", "argv": ["/no/such/program"], "persistent": true});
    std::fs::write(&path, d.to_string()).unwrap();
    let event = json!({"type": "event", "id": 1, "name": "add", "payload": {"by": 1}});
    let attempt = |_| {
        let _ = std::fs::remove_dir_all(dir.join("run"));
        let mut child = start(&dir, false);
        let (mut told, until) = (None, Instant::now() + Duration::from_secs(30));
        while child.try_wait().unwrap().is_none() {
            if told.is_none()
                && let Ok(mut stream) = UnixStream::connect(dir.join("control.sock"))
            {
                let _ = writeln!(stream, "{event}");
                told = Some(BufReader::new(stream).lines());
            }
            if Instant::now() > until {
                child.kill().unwrap();
                panic!("the run does not end");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        told?
            .map_while(Result::ok)
            .map(|line| serde_json::from_str::<J>(&line).unwrap())
            .find(|line| line["id"] == 1)
    };
    // The run may be over before the event reaches it: then once more.
    let answer = (0..50).find_map(attempt).expect("no run was sent an event in time");
    assert_eq!(
        answer["message"], "the run ended before the post was delivered",
        "{answer}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Ctrl-C (SIGINT) or SIGTERM closes the run: running calls get time to finish, a second signal
/// closes it at once, and either way the command the agent was running is stopped and the run can
/// be restored.
#[test]
fn a_signal_closes_the_run_and_stops_its_commands() {
    let marker = format!("aff-signal-{}", std::process::id());
    let home = std::env::temp_dir().join(format!("{marker}-home"));
    std::fs::create_dir_all(&home).unwrap();
    let app = format!(
        r#"export function Main() {{
  const [done, setDone] = useState(false, "done");
  useEffect(() => {{ (async () => {{
    await harness.machine.get("home").call({{cmd: "touch started; exec -a {marker} sleep 60"}});
    setDone(true);
  }})(); }}, []);
  return <box>{{`done=${{done}}`}}</box>;
}}"#
    );
    let dir = deployment("signal", &app, Some(&home));
    let child = start(&dir, false);
    wait_for("the command starts", || home.join("started").exists());
    let running = || {
        Command::new("pgrep")
            .arg("-f")
            .arg(&marker)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(running());
    let mut c = Controller::connect(&dir.join("control.sock"));
    signal(&child, "TERM");
    wait_for("the first signal is taken", || state(&mut c) == "closing");
    assert!(running(), "the first signal gives the command time to finish");
    signal(&child, "INT");
    let report = summary(child);
    assert_eq!(report["ended"], "closed");
    wait_for("the command is stopped", || !running());
    // Not lost: restored, the command is issued again.
    std::fs::remove_file(home.join("started")).unwrap();
    let child = start(&dir, true);
    wait_for("the restored run issues the command again", || {
        home.join("started").exists()
    });
    let mut c = Controller::connect(&dir.join("control.sock"));
    signal(&child, "TERM");
    // Two signals of one kind that arrive together are one: the second is sent once the first
    // has been taken.
    wait_for("the first signal is taken", || state(&mut c) == "closing");
    signal(&child, "TERM");
    summary(child);
    wait_for("the command is stopped", || !running());
    std::fs::remove_dir_all(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&home);
}

fn signal(child: &Child, name: &str) {
    let mut kill = Command::new("kill");
    let sent = kill.args(["-s", name, &child.id().to_string()]).status().unwrap();
    assert!(sent.success());
}

/// The state of the run in its status: `running`, `closing`.
fn state(c: &mut Controller) -> J {
    c.call(json!({"type": "status"}))["value"]["state"].clone()
}

/// "A restored agent keeps its own secret." Two agents override the deployment's secret `KEY` with
/// values of their own. Secret values are never saved in the run directory; restored, each agent
/// is given its own value again from the deployment, not the deployment-wide one.
#[test]
fn a_restored_agent_keeps_its_own_secret() {
    let dir = std::env::temp_dir().join(format!("aff-control-secret-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("app.tsx"),
        r#"export function Main() {
  const [seen, setSeen] = useState("", "seen");
  const [length, setLength] = useState(0, "length");
  useEvent("check", () => { setSeen(harness.env.KEY); setLength(harness.env.KEY.length); });
  return <box>waiting</box>;
}"#,
    )
    .unwrap();
    let (wide, a, b) = (
        "deployment-wide-value",
        "alpha-agent-secret-1",
        "bravo-agent-secret-value-22",
    );
    let d = json!({
        "app": {"view": "app.tsx", "entry": "Main"},
        "model": {"kind": "chat", "url": "http://127.0.0.1:9/v1", "model": "x", "context": 1000},
        "env": {"KEY": wide},
        "secrets": ["KEY"],
        "instances": [{"id": "a", "model": null, "env": {"KEY": a}}, {"id": "b", "model": null, "env": {"KEY": b}}],
        "dir": "run",
        "keep_running": true,
        "max_wall_s": 60
    });
    std::fs::write(dir.join("deployment.json"), d.to_string()).unwrap();
    let child = start(&dir, false);
    let mut c = Controller::connect(&dir.join("control.sock"));
    wait_for("the run starts", || {
        c.call(json!({"type": "status"}))["value"]["state"] == "running"
    });
    c.close(0);
    summary(child);
    let saved = std::fs::read_to_string(crate::shared::inst(&dir, "run/a/instance.json")).unwrap();
    assert!(!saved.contains(a), "a secret value is never saved: {saved}");
    let child = start(&dir, true);
    let mut c = Controller::connect(&dir.join("control.sock"));
    for id in ["a", "b"] {
        let posted = c.call(json!({"type": "event", "target": id, "name": "check"}));
        assert_eq!(posted["type"], "result", "{posted}");
    }
    c.close(0);
    summary(child);
    let snapshot =
        |id: &str| std::fs::read_to_string(crate::shared::inst(&dir, &format!("run/{id}/snapshot.json"))).unwrap();
    let length = |id: &str| serde_json::from_str::<J>(&snapshot(id)).unwrap()["state"]["__ui"]["@length"].clone();
    assert_eq!((length("a"), length("b")), (json!(a.len()), json!(b.len())));
    // The app kept its secret in its state; the snapshot, which people read, shows it redacted.
    let snapshot = snapshot("a");
    assert!(!snapshot.contains(a) && snapshot.contains("[secret:KEY]"), "{snapshot}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// "A journal missing committed inputs is not replayed as if they never happened." After a clean
/// close, one agent's journal loses its last line (a disk that lost what it said it had written).
/// Restored, that agent fails with what is missing and runs nothing again; the other agent is
/// restored and goes on.
#[test]
fn a_journal_missing_committed_inputs_fails_its_own_restore() {
    let dir = std::env::temp_dir().join(format!("aff-control-short-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.tsx"), COUNTER).unwrap();
    let d = json!({
        "app": {"view": "app.tsx", "entry": "Main"},
        "model": {"kind": "chat", "url": "http://127.0.0.1:9/v1", "model": "x", "context": 1000},
        "instances": [{"id": "a", "model": null}, {"id": "b", "model": null}],
        "dir": "run",
        "keep_running": true,
        "max_wall_s": 60
    });
    std::fs::write(dir.join("deployment.json"), d.to_string()).unwrap();
    let child = start(&dir, false);
    let mut c = Controller::connect(&dir.join("control.sock"));
    for id in ["a", "b"] {
        let posted = c.call(json!({"type": "event", "target": id, "name": "add", "payload": {"by": 3}}));
        assert_eq!(posted["type"], "result", "{posted}");
    }
    c.close(0);
    summary(child);
    // The last committed line of a's journal is gone.
    let journal = crate::shared::inst(&dir, "run/a/journal.jsonl");
    let bytes = std::fs::read(&journal).unwrap();
    let body = &bytes[..bytes.len() - 1];
    let cut = body.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
    std::fs::write(&journal, &bytes[..cut]).unwrap();
    let _ = std::fs::remove_file(crate::shared::inst(&dir, "run/a/checkpoint.json"));
    let child = start(&dir, true);
    let mut c = Controller::connect(&dir.join("control.sock"));
    let status = c.call(json!({"type": "status"}));
    wait_for("the run starts", || {
        c.call(json!({"type": "status"}))["value"]["state"] == "running"
    });
    let posted = c.call(json!({"type": "event", "target": "b", "name": "add", "payload": {"by": 4}}));
    assert_eq!(posted["type"], "result", "{posted} {status}");
    c.close(0);
    let out = child.wait_with_output().unwrap();
    let report: J = serde_json::from_slice(&out.stdout).unwrap();
    let agent = |id: &str| {
        report["per_instance"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    let a = agent("a");
    assert!(
        a["error"]
            .as_str()
            .is_some_and(|e| e.contains("shorter than its last commit")),
        "{a}"
    );
    assert!(agent("b")["error"].is_null(), "{}", agent("b"));
    let snapshot: J =
        serde_json::from_slice(&std::fs::read(crate::shared::inst(&dir, "run/b/snapshot.json")).unwrap()).unwrap();
    assert_eq!(snapshot["state"]["__ui"]["@n"], 7, "{snapshot}");
    assert_eq!(
        std::fs::read(&journal).unwrap().len(),
        cut,
        "a's journal is left as it was"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// "An instance's name is only a name." Instances named like the run's own files (`blobs`,
/// `commit.jsonl`) and with a space run, close and restore with their state; the run's blob store
/// and commit log are untouched by them, and every instance lives under an id the runtime chose.
#[test]
fn names_like_the_runs_own_files_are_only_names() {
    let dir = std::env::temp_dir().join(format!("aff-control-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.tsx"), COUNTER).unwrap();
    let names = ["blobs", "commit.jsonl", "a b"];
    let d = json!({
        "app": {"view": "app.tsx", "entry": "Main"},
        "model": {"kind": "chat", "url": "http://127.0.0.1:9/v1", "model": "x", "context": 1000},
        "instances": names.iter().map(|n| json!({"id": n, "model": null})).collect::<Vec<_>>(),
        "dir": "run",
        "keep_running": true,
        "max_wall_s": 60
    });
    std::fs::write(dir.join("deployment.json"), d.to_string()).unwrap();
    for (round, restore) in [(1, false), (2, true)] {
        let child = start(&dir, restore);
        let mut c = Controller::connect(&dir.join("control.sock"));
        for (i, name) in names.iter().enumerate() {
            let posted = c.call(json!({"type": "event", "target": name, "name": "add", "payload": {"by": i + 1}}));
            assert_eq!(posted["type"], "result", "{name}: {posted}");
        }
        c.close(0);
        summary(child);
        for (i, name) in names.iter().enumerate() {
            let home = crate::shared::instance_dir(&dir.join("run"), name);
            assert!(
                home.starts_with(dir.join("run/instances")),
                "{name}: {}",
                home.display()
            );
            let snapshot: J = serde_json::from_slice(&std::fs::read(home.join("snapshot.json")).unwrap()).unwrap();
            assert_eq!(snapshot["state"]["__ui"]["@n"], json!((i + 1) * round), "{name}");
        }
    }
    assert!(dir.join("run/blobs").is_dir() && dir.join("run/commit.jsonl").is_file());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A turn that runs long is visible while it runs and reported after: the status shows the worker
/// busy on that instance, and the instance's trace gets a `long_input` record saying where the
/// time went (here, its handler). Commit times are in the status too.
#[test]
fn a_long_turn_shows_in_the_status_while_it_runs_and_in_the_trace_after() {
    const SPIN: &str = r#"export function Main() {
  const [n, setN] = useState(0, "n");
  useEvent("spin", ({times}) => { let x = 0; for (let i = 0; i < times; i++) x += JSON.stringify({i, s: "spin"}).length; setN(k => k + 1); });
  return <box>{`n=${n}`}</box>;
}"#;
    let dir = deployment("long-turn", SPIN, None);
    let child = start(&dir, false);
    let mut c = Controller::connect(&dir.join("control.sock"));
    wait_for("the run starts", || {
        c.call(json!({"type": "status"}))["value"]["state"] == "running"
    });
    // The status is renewed about every 100 ms, so a turn shows in it only if it takes longer. The
    // turns are doubled in length until one does, however fast the machine is.
    let (mut busy, mut times) = (None, 60_000);
    while busy.is_none() {
        times *= 2;
        assert!(times < 100_000_000, "no status showed the worker busy");
        let sock = dir.join("control.sock");
        let poster = std::thread::spawn(move || {
            let spin = json!({"type": "event", "name": "spin", "payload": {"times": times}});
            assert_eq!(Controller::connect(&sock).call(spin)["type"], "result");
        });
        while !poster.is_finished() && busy.is_none() {
            let status = c.call(json!({"type": "status"}))["value"].clone();
            let mut workers = status["workers"].as_array().unwrap().iter();
            busy = workers.find(|w| w["busy_ms"].as_u64() > Some(0)).cloned();
            std::thread::sleep(Duration::from_millis(5));
        }
        poster.join().unwrap();
    }
    let busy = busy.unwrap();
    assert_eq!(busy["current"], "a", "{busy}");
    wait_for("the status counts the long turn", || {
        let status = c.call(json!({"type": "status"}))["value"].clone();
        status["workers"][0]["long_turns"].as_u64() >= Some(1)
    });
    let status = c.call(json!({"type": "status"}))["value"].clone();
    assert!(status["commits"]["count"].as_u64() > Some(0), "{status}");
    c.close(0);
    summary(child);
    let trace = std::fs::read_to_string(crate::shared::inst(&dir, "run/a/trace.jsonl")).unwrap();
    let long: Vec<J> = trace
        .lines()
        .map(|l| serde_json::from_str::<J>(l).unwrap())
        .filter(|r| r["t"] == "long_input")
        .collect();
    let longest = |a: &&J, b: &&J| a["turn_ms"].as_f64().partial_cmp(&b["turn_ms"].as_f64()).unwrap();
    let Some(r) = long.iter().max_by(longest) else {
        panic!("no long_input record in {trace}");
    };
    assert_eq!(r["inputs"], 1, "{r}");
    // The spin is in the handler, not in rendering: most of the turn is `other_ms`.
    let (turn, other) = (r["turn_ms"].as_f64().unwrap(), r["other_ms"].as_f64().unwrap());
    assert!(turn > 50.0 && other > turn / 2.0, "{r}");
    std::fs::remove_dir_all(&dir).unwrap();
}
