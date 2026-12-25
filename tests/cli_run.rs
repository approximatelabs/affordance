//! `affordance run`, `config` and `init`: finding a deployment, layering files and overrides,
//! `${VAR}`s, paths relative to the file that names them, the journal directory, and an app
//! outside any checkout importing the bundled library.
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn affordance(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_affordance"))
        .args(args)
        .current_dir(dir)
        .env_remove("DEPLOY_TEST_URL")
        .output()
        .unwrap()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aff-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The real path: on macOS the temp directory is behind a symlink, and a resolved deployment
    // names real paths.
    dir.canonicalize().unwrap()
}

fn stdout(out: &Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    assert!(!out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Layers apply in order: the file, affordance.local.yaml, each -f, each --set; maps merge, lists
/// and scalars replace, null removes. Paths are relative to the file that names them, `${VAR}`s
/// come from the environment, and secrets are hidden.
#[test]
fn config_layers_files_and_overrides_in_order() {
    let dir = temp("layers");
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "app: {view: app/main.tsx}\nmodel: {kind: chat, url: http://base/v1, model: m, context: 100}\n\
         instances: [{id: a, max_turns: 2}, {id: b}]\nworkers: 2\nenv: {KEY: \"${DEPLOY_TEST_KEY:-unset}\"}\nsecrets: [KEY]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.local.yaml"),
        "model: {url: http://local/v1}\nworkers: 3\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("over")).unwrap();
    std::fs::write(dir.join("over/more.yaml"), "model: {context: 200}\nlibrary: lib\n").unwrap();
    let out = affordance(
        &dir,
        &[
            "config",
            "-f",
            "over/more.yaml",
            "--set",
            "instances[1].max_turns=9",
            "--set",
            "workers=null",
            "--set",
            "model.model=\"0.10\"",
        ],
    );
    let text = stdout(&out);
    let body = text.split_once('\n').unwrap().1;
    let config: serde_json::Value = affordance_runtime::yaml::from_str(body).unwrap();
    assert_eq!(config["model"]["url"], "http://local/v1", "{text}");
    assert_eq!(config["model"]["context"], 200);
    assert_eq!(config["model"]["model"], "0.10", "a quoted value stays a string");
    assert_eq!(
        config["instances"],
        json!([{"id": "a", "max_turns": 2}, {"id": "b", "max_turns": 9}])
    );
    assert!(config.get("workers").is_none(), "null removes a key");
    // Paths: relative to the file that names them.
    let canon = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(config["app"]["view"], canon(&dir.join("app/main.tsx")));
    assert_eq!(config["library"], canon(&dir.join("over/lib")));
    assert_eq!(config["dir"], canon(&dir.join(".affordance")));
    assert_eq!(config["env"]["KEY"], "<redacted>");
    assert!(text.starts_with("# resolved from: "), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `affordance run` finds affordance.yaml from a subdirectory; a misnamed file, an unset
/// variable and a rerun over an existing run each say what to do.
#[test]
fn run_finds_its_file_and_explains_what_it_will_not_do() {
    let dir = temp("find");
    std::fs::create_dir_all(dir.join("deep/er")).unwrap();
    std::fs::write(dir.join("affordance.yaml"), "app: {view: x.tsx}\n").unwrap();
    let found = stdout(&affordance(&dir.join("deep/er"), &["config"]));
    assert!(
        found.contains(&dir.join("affordance.yaml").display().to_string()),
        "{found}"
    );

    let misnamed = temp("misnamed");
    std::fs::write(misnamed.join("affordance.yml"), "app: {view: x.tsx}\n").unwrap();
    assert!(stderr(&affordance(&misnamed, &["run"])).contains("rename it to affordance.yaml"));

    std::fs::write(dir.join("affordance.yaml"), "model: {url: \"${DEPLOY_TEST_URL}\"}\n").unwrap();
    let unset = stderr(&affordance(&dir, &["config"]));
    assert!(
        unset.contains("${DEPLOY_TEST_URL} is not set") && unset.contains("model.url"),
        "{unset}"
    );

    std::fs::write(dir.join("affordance.yaml"), "app: {view: x.tsx}\n").unwrap();
    // A directory that holds an earlier run (its record).
    std::fs::create_dir_all(dir.join(".affordance")).unwrap();
    std::fs::write(
        dir.join(".affordance/run.json"),
        format!("{{\"contract\":{}}}", affordance::runtime::host::CONTRACT_VERSION),
    )
    .unwrap();
    let rerun = stderr(&affordance(&dir, &["run"]));
    assert!(rerun.contains("--restore") && rerun.contains("--fresh"), "{rerun}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&misnamed);
}

/// An OpenAI-compatible stand-in that answers with `replies` in order.
fn server(replies: Vec<serde_json::Value>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for reply in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut length, mut line) = (0, String::new());
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let text = reply.to_string();
            write!(
                &stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    url
}

/// `affordance init` writes an agent that runs outside any checkout: its `@affordance/` imports
/// come from the library bundled in the binary, its tokenizer is the default. A second init into
/// the same directory refuses.
#[test]
fn an_initialized_agent_runs_outside_a_checkout() {
    let dir = temp("init");
    let made = stdout(&affordance(&dir, &["init", "agent"]));
    assert!(made.contains("affordance run"), "{made}");
    assert!(dir.join("agent/affordance.d.ts").is_file() && dir.join("agent/tsconfig.json").is_file());
    assert!(stderr(&affordance(&dir, &["init", "agent"])).contains("already exists"));
    let answer = json!({"choices": [{"message": {"content": null, "tool_calls": [{"id": "c1", "type": "function",
        "function": {"name": "answer", "arguments": "{\"text\": \"done\"}"}}]}, "finish_reason": "tool_calls"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5}});
    let url = server(vec![answer]);
    let out = affordance(&dir.join("agent"), &["run", "--set", &format!("model.url={url}")]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!({"answer": "done"}),
        "{report}"
    );
    assert!(crate::shared::inst(&dir, "agent/.affordance/first/journal.jsonl").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every deployment the repository ships (examples and demos) loads: it parses, and its layers and
/// paths resolve.
#[test]
fn every_shipped_deployment_loads() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut found = 0;
    for dir in ["examples", "views"] {
        let mut stack = vec![root.join(dir)];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|n| n == "affordance.yaml") {
                    found += 1;
                    let out = affordance(&root, &["config", path.to_str().unwrap()]);
                    assert!(
                        out.status.success(),
                        "{}: {}",
                        path.display(),
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }
        }
    }
    assert!(found >= 5, "found {found} deployments");
}

/// The library's file tools (`@affordance/tools/files.tsx`) read, write and edit text files through
/// a machine's shell: a path with a space and a quote, content with quotes and newlines, a range of
/// lines, an exact single replacement, and failures a model can act on.
#[test]
fn the_file_tools_read_write_and_edit_through_the_shell() {
    let dir = temp("files");
    std::fs::write(
        dir.join("app.tsx"),
        r#"import { fileTools } from "@affordance/tools/files.tsx";
export default function Main() {
  useEffect(() => {
    const go = async () => {
      const {read, write, edit} = fileTools(harness.machine.get("home"));
      const path = "notes/it's a file.txt";
      const out = [];
      const failing = async f => { try { await f(); return "no error"; } catch (e) { return e.message; } };
      out.push(await write({path, content: "one\ntwo 'q' \"d\" $HOME\nthree\nthree\n"}));
      out.push(await read({path}));
      out.push(await edit({path, old_string: "two 'q' \"d\" $HOME", new_string: "2"}));
      out.push(await read({path, offset: 2, limit: 1}));
      out.push(await failing(() => edit({path, old_string: "three", new_string: "3"})));
      out.push(await edit({path, old_string: "three", new_string: "3", replace_all: true}));
      out.push(await read({path}));
      out.push(await failing(() => edit({path, old_string: "absent", new_string: "x"})));
      out.push((await failing(() => read({path: "missing.txt"}))).includes("No such file"));
      harness.stop(out);
    };
    go();
  }, []);
  return "";
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "instances: [{id: root, app: app.tsx}]\nmodel: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: none, context: 4096}\nmachines:\n  home: {kind: local, home: work}\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let out = affordance(&dir, &["run"]);
    let report: serde_json::Value =
        serde_json::from_str(&stdout(&out)).unwrap_or_else(|e| panic!("{e}: {}", stderr(&out)));
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!([
            "wrote notes/it's a file.txt",
            "one\ntwo 'q' \"d\" $HOME\nthree\nthree\n",
            "edited notes/it's a file.txt (1 replacement)",
            "2\n",
            "old_string matches 2 places in notes/it's a file.txt: give more of the surrounding text, or set replace_all",
            "edited notes/it's a file.txt (2 replacements)",
            "one\n2\n3\n3\n",
            "old_string was not found in notes/it's a file.txt",
            true
        ]),
        "{report}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("work/notes/it's a file.txt")).unwrap(),
        "one\n2\n3\n3\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// With no model server running, `affordance run` says so on the terminal, keeps trying for the
/// binding's `retry.for_s`, then gives the app the error and ends with a failure. Nothing listens on port 9.
#[test]
fn a_run_with_no_model_server_says_so_and_stops_when_its_retry_time_has_passed() {
    let dir = temp("unreachable");
    stdout(&affordance(&dir, &["init", "agent"]));
    let started = std::time::Instant::now();
    let out = affordance(
        &dir.join("agent"),
        &[
            "run",
            "--set",
            "model.url=http://127.0.0.1:9/v1",
            "--set",
            "model.retry.for_s=2",
        ],
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("first: the model call failed (chat: unreachable"),
        "{said}"
    );
    assert!(said.contains("Trying again in 1 s"), "{said}");
    assert!(said.contains("is not tried again: the app gets the error"), "{said}");
    // The report is printed, and the run fails: a script can tell the agent never got an answer.
    assert!(!out.status.success());
    assert!(said.contains("1 of 1 instances failed"), "{said}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["per_instance"][0]["stopped"]["reason"], "loop_error", "{report}");
}

/// Render a one-file app with the command and return the text it prints (or its error).
fn render(dir: &Path, source: &str, state: &str) -> String {
    std::fs::write(dir.join("app.tsx"), source).unwrap();
    std::fs::write(dir.join("state.json"), state).unwrap();
    let out = affordance(dir, &["render", "app.tsx", "--state", "state.json"]);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    all.lines()
        .find_map(|l| l.strip_prefix("text    ").map(str::to_owned))
        .unwrap_or(all)
}

/// Data never changes what code means: a state key or prop named after a platform function or a
/// language global does not replace it.
#[test]
fn a_state_key_does_not_replace_a_platform_name() {
    let dir = temp("names");
    let text = render(
        &dir,
        "export default function Main({model}) { const [n] = useState(3, 'n'); \
         return `${Math.max(1, 2)} ${JSON.stringify({a: n})} ${model}`; }",
        r#"{"model": "gpt", "JSON": 5, "Math": {"max": 7}, "useState": 1}"#,
    );
    assert_eq!(text, r#"2 {"a":3} gpt"#);
}

/// Control flow and evaluation order as JavaScript has them.
#[test]
fn break_ternary_arrows_and_spread_order_follow_javascript() {
    let dir = temp("language");
    let text = render(
        &dir,
        "export default function Main({flag}) { const out = []; \
         for (let i = 0; i < 3; i++) { blk: { out.push('in' + i); if (i === 1) break; } out.push('after' + i); } \
         const id = v => v; const f = flag ? id : x => x * 2; \
         let x = [1]; const g = () => { x.push(2); return 3; }; x = [...x, g()]; \
         return `${out.join(',')} ${f(4)} ${JSON.stringify(x)}`; }",
        r#"{"flag": false}"#,
    );
    assert_eq!(text, "in0,after0,in1 8 [1,3]");
}

/// Values and formats that used to end the process are errors an app can catch.
#[test]
fn a_cyclic_value_a_huge_indent_and_a_bad_date_format_are_errors() {
    let dir = temp("bounds");
    let text = render(
        &dir,
        "export default function Main() { const a = [1]; a.push(a); const said = []; \
         for (const f of [() => formatJSON(a), () => formatJSON({a: 1}, {indent: 4000000000000}), () => formatNow('%Q %'), () => formatNow('%H:%M %z')]) \
         { try { f(); said.push('no error'); } catch (e) { said.push(e.message); } } return said.join(' | '); }",
        "{}",
    );
    assert_eq!(
        text,
        "Converting circular structure to JSON | formatJSON indent is at most 64 | formatNow: `%Q %` is not a strftime format | formatNow: `%H:%M %z` cannot be printed (the render clock is UTC with no time zone)"
    );
}

/// An action written after a box's last token is still offered when the box overflows and keeps
/// its end.
#[test]
fn an_action_at_the_end_of_an_overflowing_box_is_kept() {
    let dir = temp("box-end");
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { return <box max_tokens={4} overflow=\"clip-start\">\
         {\"one two three four five six seven eight\"}<aff label=\"t\" name=\"go\" onGo={() => 1}></aff></box>; }",
    )
    .unwrap();
    std::fs::write(dir.join("state.json"), "{}").unwrap();
    let shown = stdout(&affordance(&dir, &["render", "app.tsx", "--state", "state.json"]));
    assert!(shown.contains(" five six seven eight"), "{shown}");
    assert!(shown.contains("action     go()"), "{shown}");
}

/// A machine command of several lines runs every line, also after one that reads standard input,
/// and a fractional `timeout_s` is a time limit.
#[test]
fn a_command_runs_its_later_lines_after_one_that_reads_standard_input() {
    let dir = temp("stdin");
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { useEffect(() => { const go = async () => { \
         const r = await harness.machine.get('home').call({cmd: 'echo first\\ncat\\necho AFTER\\nexit 7', timeout_s: 5.5}); \
         harness.stop({output: r.output, exit: r.exit}); }; go(); }, []); return 'x'; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "instances: [{id: root, app: app.tsx}]\nmodel: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: x, context: 1000}\nmachines: {home: {kind: local}}\n",
    )
    .unwrap();
    let report: serde_json::Value = serde_json::from_str(&stdout(&affordance(&dir, &["run"]))).unwrap();
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!({"output": "first\nAFTER\n", "exit": 7}),
        "{report}"
    );
}

/// `affordance config` hides a secret's value wherever the deployment puts it.
#[test]
fn config_hides_a_secret_value_in_props_and_headers() {
    let dir = temp("secret");
    std::fs::write(
        dir.join("affordance.yaml"),
        "app: {view: app.tsx}\nenv: {API: \"${AUDIT_SECRET}\"}\nsecrets: [API]\n\
         model: {kind: chat, url: http://base/v1, model: m, context: 100, headers: {X-Gateway: \"token ${AUDIT_SECRET}\"}}\n\
         instances: [{id: a, props: {key: \"${AUDIT_SECRET}\"}}]\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_affordance"))
        .args(["config"])
        .current_dir(&dir)
        .env("AUDIT_SECRET", "sk-very-secret-value")
        .output()
        .unwrap();
    let shown = stdout(&out);
    assert!(!shown.contains("sk-very-secret-value"), "{shown}");
    assert_eq!(shown.matches("<redacted>").count(), 3, "{shown}");
}

/// The app `affordance init` writes can be tested with a scripted model, and a reply with no tool
/// call ends the agent with that reply as its answer. A scenario with no steps is an error.
#[test]
fn an_initialized_agent_is_testable_and_a_prose_reply_is_its_answer() {
    let dir = temp("test-init");
    stdout(&affordance(&dir, &["init", "agent"]));
    let agent = dir.join("agent");
    std::fs::write(
        agent.join("prose.json"),
        r#"{"template": "messages", "props": {"task": "count"}, "steps": [
            {"model": {"text": "There are 3 files."}},
            {"expect": {"stopped": {"answer": "There are 3 files."}, "model_calls": 0}}]}"#,
    )
    .unwrap();
    assert!(stdout(&affordance(&agent, &["test", "app.tsx", "prose.json"])).contains("PASS"));
    std::fs::write(agent.join("none.json"), r#"{"stepz": []}"#).unwrap();
    let refused = affordance(&agent, &["test", "app.tsx", "none.json"]);
    assert!(!refused.status.success());
}

/// "A run directory belongs to the version that wrote it." A directory a version before stamps
/// left (instance directories, a commit log, no run.json) is refused by `run` and `--restore` with
/// what to do, and nothing in it is touched; `--fresh` sets all of it aside under retired/ and
/// starts a run stamped with this version.
#[test]
fn a_run_of_another_version_is_refused_until_set_aside() {
    let dir = temp("versions");
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { return <>hi</>; }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "app: {view: app.tsx}\nmodel: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: x, context: 1000}\ninstances: [{id: a, model: null}]\n",
    )
    .unwrap();
    // What Affordance 0.1 left: an instance directory named after it, and its commit log.
    let old = dir.join(".affordance");
    std::fs::create_dir_all(old.join("a")).unwrap();
    std::fs::write(old.join("a/agent.json"), "{\"id\":\"a\"}").unwrap();
    std::fs::write(old.join("a/journal.jsonl"), "{\"input\":\"tick\",\"clock_ms\":1}\n").unwrap();
    std::fs::write(old.join("commit.jsonl"), "{\"closed\":true}\n").unwrap();
    std::fs::write(old.join("runtime.lock"), "").unwrap();
    for args in [&["run"][..], &["run", "--restore"][..]] {
        let said = stderr(&affordance(&dir, args));
        assert!(
            said.contains("earlier version of Affordance") && said.contains("--fresh"),
            "{said}"
        );
    }
    assert!(
        old.join("a/journal.jsonl").is_file() && !old.join("run.json").exists(),
        "nothing was touched"
    );
    let out = affordance(&dir, &["run", "--fresh"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let retired: Vec<_> = std::fs::read_dir(old.join("retired")).unwrap().flatten().collect();
    assert_eq!(retired.len(), 1);
    assert!(
        retired[0].path().join("a/journal.jsonl").is_file(),
        "the old run is kept"
    );
    let stamp: serde_json::Value = serde_json::from_slice(&std::fs::read(old.join("run.json")).unwrap()).unwrap();
    assert_eq!(stamp["contract"], affordance::runtime::host::CONTRACT_VERSION);
    // A run of this version asks for a choice, and --restore continues it.
    assert!(stderr(&affordance(&dir, &["run"])).contains("--restore"));
    assert!(affordance(&dir, &["run", "--restore"]).status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

/// "A machine can tell a re-sent call from a new one." A `command` machine gets
/// `{client: {id, name}, call, env, args}`. When a run is killed while a command is running, the
/// restored run sends that command again, with the same client id and call number.
#[test]
fn a_command_resent_after_a_crash_carries_the_same_client_and_call() {
    let dir = temp("resent");
    let log = dir.join("calls.log");
    let done = dir.join("let-it-finish");
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { useEffect(() => { const go = async () => { \
         const r = await harness.machine.get('ops').call({charge: 5}); harness.stop(r); }; go(); }, []); \
         return 'x'; }",
    )
    .unwrap();
    // The command records what it was sent, then waits until told to finish (so the one left
    // running by the crash ends too).
    let script = format!(
        "line=$(cat); printf '%s\\n' \"$line\" >> '{log}'; \
         while [ ! -e '{done}' ]; do sleep 0.05; done; echo '{{\"charged\": true}}'",
        log = log.display(),
        done = done.display()
    );
    std::fs::write(
        dir.join("affordance.yaml"),
        serde_json::to_string(&json!({
            "instances": [{"id": "shop", "app": "app.tsx"}],
            "model": {"kind": "chat", "url": "http://127.0.0.1:9/v1", "model": "x", "context": 1000},
            "machines": {"ops": {"kind": "command", "argv": ["sh", "-c", script]}},
        }))
        .unwrap(),
    )
    .unwrap();
    let mut run = Command::new(env!("CARGO_BIN_EXE_affordance"))
        .args(["run"])
        .current_dir(&dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !log.exists() {
        assert!(std::time::Instant::now() < deadline, "the command never started");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The crash: the runtime is killed outright, mid-command.
    run.kill().unwrap();
    run.wait().unwrap();
    std::fs::write(&done, "").unwrap();
    let out = affordance(&dir, &["run", "--restore"]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap_or_else(|_| panic!("{}", stderr(&out)));
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!({"charged": true}),
        "{report}"
    );
    let calls: Vec<serde_json::Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    let first = &calls[0];
    assert_eq!(first["client"]["name"], "shop");
    assert!(
        first["client"]["id"].as_str().is_some_and(|id| id.len() == 36),
        "{first}"
    );
    assert_eq!(first["args"], json!({"charge": 5}));
    assert_eq!(
        (&calls[1]["client"], &calls[1]["call"]),
        (&first["client"], &first["call"]),
        "the re-sent call is recognisable"
    );
}

/// A stand-in for OpenAI's chat completions with its newer models: a request with `max_tokens` is
/// refused with OpenAI's own 400, one with `max_completion_tokens` is answered with `answer`. It
/// keeps every request body it receives.
fn openai_like(answer: &str) -> (String, std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let (kept, answer) = (seen.clone(), answer.to_string());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut length, mut line) = (0, String::new());
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let (status, reply) = if request.get("max_tokens").is_some() {
                (
                    400,
                    json!({"error": {"message": "Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead.", "type": "invalid_request_error", "param": "max_tokens", "code": "unsupported_parameter"}}),
                )
            } else {
                (
                    200,
                    json!({"id": "c", "object": "chat.completion", "model": "gpt-test", "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": answer}}], "usage": {"prompt_tokens": 10, "completion_tokens": 2}}),
                )
            };
            kept.lock().unwrap().push(request);
            let text = reply.to_string();
            let _ = write!(
                &stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, seen)
}

/// "My agent runs on an OpenAI model that takes only max_completion_tokens." Against a server that
/// refuses `max_tokens`, the default chat binding fails with the server's own reason, and
/// `max_tokens_field: max_completion_tokens` sends the run's limit in that field instead.
#[test]
fn a_chat_binding_can_send_its_output_limit_as_max_completion_tokens() {
    let dir = temp("max-completion");
    stdout(&affordance(&dir, &["init", "agent"]));
    let app = dir.join("agent");
    let (url, seen) = openai_like("Done.");
    let url_set = format!("model.url={url}");
    let refused = affordance(&app, &["run", "--set", &url_set, "--set", "model.retry.for_s=0"]);
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success());
    assert!(
        said.contains("max_completion_tokens"),
        "the server's reason is shown: {said}"
    );

    let out = affordance(
        &app,
        &[
            "run",
            "--fresh",
            "--set",
            &url_set,
            "--set",
            "model.max_tokens_field=max_completion_tokens",
        ],
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", stderr(&out)));
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(report["per_instance"][0]["stopped"]["answer"], "Done.", "{report}");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert!(last.get("max_tokens").is_none(), "{last}");
    assert!(last["max_completion_tokens"].as_u64().is_some_and(|n| n > 0), "{last}");

    // Any other value is a configuration error, before a request is sent.
    let bad = affordance(
        &app,
        &[
            "run",
            "--fresh",
            "--set",
            &url_set,
            "--set",
            "model.max_tokens_field=limit",
        ],
    );
    assert!(
        stderr(&bad).contains("max_tokens_field must be max_tokens or max_completion_tokens"),
        "{}",
        stderr(&bad)
    );
}

/// "A run is not stopped by a low limit on open files." Started under a soft limit of 256 open
/// files, `affordance run` raises its own soft limit toward the hard one, to at most 65,536
/// (each agent keeps files open), and the commands its machines run see the raised limit.
#[test]
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")
))]
fn a_run_raises_its_open_file_limit_to_the_hard_limit() {
    let dir = temp("nofile");
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { useEffect(() => { const go = async () => { \
         const r = await harness.machine.get('home').call({cmd: 'ulimit -Sn; ulimit -Hn'}); \
         harness.stop({output: r.output}); }; go(); }, []); return 'x'; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "instances: [{id: root, app: app.tsx}]\nmodel: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: x, context: 1000}\nmachines: {home: {kind: local}}\n",
    )
    .unwrap();
    let out = Command::new("sh")
        .args([
            "-c",
            "ulimit -Sn 256 && exec \"$0\" run",
            env!("CARGO_BIN_EXE_affordance"),
        ])
        .current_dir(&dir)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let output = report["per_instance"][0]["stopped"]["output"]
        .as_str()
        .unwrap()
        .to_string();
    let limits: Vec<&str> = output.lines().collect();
    assert_eq!(limits.len(), 2, "{output}");
    let hard: u64 = limits[1].parse().unwrap_or(u64::MAX);
    assert_eq!(limits[0], hard.min(65_536).to_string(), "{output}");
}

/// A Unix command line may hold any bytes. An argument that is not UTF-8 is an error that says which
/// one it is, for every command, wherever it stands.
#[test]
#[cfg(unix)]
fn an_argument_that_is_not_utf_8_is_an_error_that_gives_its_place() {
    use std::os::unix::ffi::OsStrExt;
    let dir = temp("not-utf-8");
    let odd = std::ffi::OsStr::from_bytes(b"app-\xff.tsx");
    for (before, place) in [
        (&[][..], "argument 1"),
        (&["run"], "argument 2"),
        (&["lint"], "argument 2"),
        (&["config", "--set"], "argument 3"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_affordance"))
            .args(before)
            .arg(odd)
            .current_dir(&dir)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{before:?}: {said}");
        assert!(
            said.starts_with(&format!("affordance: {place} is not valid UTF-8")),
            "{before:?}: {said}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--output results.json` writes the file in the current directory, and a path in a directory that
/// does not exist yet makes that directory.
#[test]
fn an_output_file_may_be_a_bare_name_or_in_a_new_directory() {
    let dir = temp("output");
    std::fs::create_dir_all(dir.join("views")).unwrap();
    std::fs::write(dir.join("views/index.json"), "{}").unwrap();
    for output in ["results.json", "new/deep/results.json"] {
        let out = Command::new(env!("CARGO_BIN_EXE_affordance"))
            .env("AFFORDANCE_ROOT", &dir)
            .args(["bench", "--output", output])
            .current_dir(&dir)
            .output()
            .unwrap();
        stdout(&out);
        assert_eq!(std::fs::read_to_string(dir.join(output)).unwrap(), "{}", "{output}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A deployment whose one agent runs a command on the machine `home` and stops with its output.
fn runs_a_command(dir: &Path) {
    std::fs::write(
        dir.join("app.tsx"),
        "export default function Main() { useEffect(() => { const go = async () => { \
         const r = await harness.machine.get('home').call({cmd: 'echo ran'}); \
         harness.stop({output: r.output}); }; go(); }, []); return 'x'; }",
    )
    .unwrap();
    std::fs::write(
        dir.join("affordance.yaml"),
        "instances: [{id: root, app: app.tsx}]\nmodel: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: x, context: 1000}\nmachines: {home: {kind: local}}\n",
    )
    .unwrap();
}

/// A number that no run can work with is refused when the deployment is read, by `config` and by
/// `run`, with the field and the range it takes.
#[test]
fn a_limit_or_count_out_of_range_is_refused_with_the_range_it_takes() {
    let dir = temp("ranges");
    runs_a_command(&dir);
    let limit = "must be a whole number from 1 to 1000000000";
    let copies = "must be a whole number from 0 to 1000000";
    for (set, field, range) in [
        ("workers=0", "workers", "must be a whole number from 1 to 1024"),
        ("workers=1025", "workers", "from 1 to 1024"),
        ("workers=18446744073709551615", "workers", "from 1 to 1024"),
        ("workers=two", "workers", "from 1 to 1024"),
        ("input_batch=0", "input_batch", "must be a whole number from 1 to 64"),
        ("input_batch=65", "input_batch", "from 1 to 64"),
        ("exec_threads=-1", "exec_threads", "must be a whole number from 0"),
        ("call_timeout_s=0", "call_timeout_s", limit),
        ("call_timeout_s=-1", "call_timeout_s", limit),
        ("call_timeout_s=9223372036854775807", "call_timeout_s", limit),
        ("max_wall_s=-0.5", "max_wall_s", "must be a number from 0 to 1000000000"),
        ("max_wall_s=1e300", "max_wall_s", "from 0 to 1000000000"),
        ("machines.home.timeout_s=0", "machine home: timeout_s", limit),
        ("machines.home.timeout_s=1.5", "machine home: timeout_s", limit),
        ("machines.home.timeout_s=1e300", "machine home: timeout_s", limit),
        (
            "machines.home.timeout_s=18446744073709551615",
            "machine home: timeout_s",
            limit,
        ),
        ("machines.home.count=4294967296", "machine home: count", copies),
        ("machines.home.count=many", "machine home: count", copies),
        ("instances[0].count=4294967296", "instance 0: count", copies),
        ("instances[0].count=-1", "instance 0: count", copies),
        (
            "instances[0].max_new=many",
            "instance 0: max_new",
            "must be a whole number from 0",
        ),
        ("serve.timeout_s=18446744073709551615", "serve.timeout_s", limit),
        ("serve.timeout_s=soon", "serve.timeout_s", limit),
        (
            "serve.max_body_bytes=8MB",
            "serve.max_body_bytes",
            "must be a whole number",
        ),
    ] {
        for command in ["config", "run"] {
            let said = stderr(&affordance(&dir, &[command, "--set", set]));
            assert!(
                said.starts_with(&format!("affordance: {field}")) && said.contains(range),
                "{command} --set {set}: {said}"
            );
        }
    }
    // Not numbers of JSON, which a deployment is.
    for set in ["call_timeout_s=.nan", "machines.home.timeout_s=.inf"] {
        let said = stderr(&affordance(&dir, &["run", "--set", set]));
        assert!(
            said.starts_with("affordance: argument 3 (--set): VALUE is not YAML with a value in JSON"),
            "{said}"
        );
    }
    // Together, over the limit that each entry is within.
    for (section, entries) in [
        ("instances", "[{id: a, count: 600000}, {id: b, count: 600000}]"),
        (
            "machines",
            "{\"a-{n}\": {kind: local, count: 600000}, \"b-{n}\": {kind: local, count: 600000}}",
        ),
    ] {
        std::fs::write(dir.join("many.yaml"), format!("{section}: {entries}\n")).unwrap();
        for command in ["config", "run"] {
            let said = stderr(&affordance(&dir, &[command, "-f", "many.yaml"]));
            assert!(
                said.starts_with(&format!("affordance: {section}: ")) && said.contains("at most 1000000"),
                "{said}"
            );
        }
    }
    // Nothing ran.
    assert!(!dir.join(".affordance").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The longest limits a deployment takes are limits like any other: the command runs.
#[test]
fn a_run_with_the_longest_limits_and_most_workers_works() {
    let dir = temp("longest");
    runs_a_command(&dir);
    let mut args = vec!["run"];
    for set in [
        "workers=1024",
        "call_timeout_s=1000000000",
        "max_wall_s=1000000000",
        "machines.home.timeout_s=1000000000",
    ] {
        args.extend(["--set", set]);
    }
    let report: serde_json::Value = serde_json::from_str(&stdout(&affordance(&dir, &args))).unwrap();
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!({"output": "ran\n"}),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model binding's time limits are any positive seconds (spec/HARNESS.md), also ones that end
/// after the last moment a clock can hold. Its `ranks` are at most 65,536.
#[test]
fn a_model_binding_takes_a_time_limit_without_end_and_refuses_ranks_no_server_has() {
    let dir = temp("binding");
    stdout(&affordance(&dir, &["init", "agent"]));
    let answer = json!({"choices": [{"message": {"content": null, "tool_calls": [{"id": "c1", "type": "function",
        "function": {"name": "answer", "arguments": "{\"text\": \"done\"}"}}]}, "finish_reason": "tool_calls"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5}});
    let url = format!("model.url={}", server(vec![answer]));
    let long = ["--set", "model.request_timeout_s=1e19", "--set", "model.stall_s=1e19"];
    let agent = dir.join("agent");
    let out = affordance(&agent, &[&["run", "--set", &url][..], &long].concat());
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        report["per_instance"][0]["stopped"],
        json!({"answer": "done"}),
        "{report}"
    );
    let tokenizer = crate::tokenizer::path();
    let tokenizer = Path::new(&tokenizer).canonicalize().unwrap();
    for kind in ["sglang", "completions"] {
        for ranks in ["65537", "4294967295", "18446744073709551615"] {
            let model = format!(
                "model={{kind: {kind}, url: \"http://127.0.0.1:9\", ranks: {ranks}, tokenizer: \"{}\"}}",
                tokenizer.display()
            );
            let said = stderr(&affordance(
                &agent,
                &["run", "--fresh", "--set", "model=null", "--set", &model],
            ));
            assert!(said.contains("ranks is over the limit of 65536"), "{said}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A KEY of `--set` has at most 64 names, however many are written: more is an error, never a
/// program that runs out of stack.
#[test]
fn a_set_key_that_names_nothing_or_goes_too_deep_is_an_error() {
    let dir = temp("set-keys");
    std::fs::write(dir.join("affordance.yaml"), "app: {view: x.tsx}\n").unwrap();
    let nested = |names: usize| format!("env.{}=1", vec!["a"; names - 1].join("."));
    stdout(&affordance(&dir, &["config", "--set", &nested(64)]));
    for names in [65, 32_768] {
        let said = stderr(&affordance(&dir, &["config", "--set", &nested(names)]));
        assert!(
            said.contains("at most 64 names") && said.contains(&names.to_string()) && said.len() < 200,
            "{said}"
        );
    }
    for (set, why) in [
        ("workers", "expected KEY=VALUE"),
        ("=1", "empty key"),
        ("env..A=1", "empty key"),
        ("[0]=1", "names no list"),
        ("instances[x].id=a", "bad index"),
        ("instances[-1].id=a", "bad index"),
        ("instances[99999999999999999999].id=a", "bad index"),
        ("instances[0=a", "bad index"),
    ] {
        let said = stderr(&affordance(&dir, &["config", "--set", set]));
        assert!(
            said.starts_with("affordance: argument 3 (--set): ") && said.contains(why),
            "{set}: {said}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error about an argument or a field says which one it is and what it takes. What was given is
/// not repeated: it may be a secret, and nothing has hidden the deployment's secrets yet.
#[test]
#[cfg(unix)]
fn an_error_never_repeats_an_argument_or_a_refused_value() {
    use std::os::unix::ffi::OsStringExt;
    const SECRET: &str = "sk-5en71ne1";
    let dir = temp("no-echo");
    runs_a_command(&dir);
    let refused = |args: &[&str], why: &str| {
        // `\u{1}` stands for the byte 0xff, which a `&str` cannot hold.
        let bytes = |arg: &&str| {
            let arg = arg.replace("SECRET", SECRET).into_bytes().into_iter();
            std::ffi::OsString::from_vec(arg.map(|b| if b == 1 { 0xff } else { b }).collect())
        };
        let out = Command::new(env!("CARGO_BIN_EXE_affordance"))
            .args(args.iter().map(bytes))
            .current_dir(&dir)
            .output()
            .unwrap();
        let said = stderr(&out);
        assert!(said.contains(why), "{args:?}: expected {why:?}: {said}");
        assert!(!said.contains(SECRET), "{args:?}: {said}");
    };
    refused(&["SECRET"], "argument 1 is not a command");
    refused(
        &["run", "--set", "env.TOKEN=SECRET\u{1}"],
        "argument 3 is not valid UTF-8",
    );
    refused(&["run", "--set=env.TOKEN=SECRET"], "argument 2 is not an option");
    refused(&["run", "env.TOKEN=SECRET"], "argument 2 is not one this command takes");
    refused(&["run", ".", "SECRET"], "argument 3 is not one this command takes");
    refused(
        &["run", "--flag", "cache-warn=SECRET"],
        "flag cache-warn: expected on, off or auto",
    );
    refused(&["run", "--flag", "SECRET=on"], "--flag: unknown flag");
    for (set, why) in [
        ("SECRET", "expected KEY=VALUE"),
        ("env.TOKEN: SECRET", "expected KEY=VALUE"),
        ("env..TOKEN=SECRET", "empty key"),
        ("env[TOKEN]=SECRET", "bad index"),
        ("env[SECRET].TOKEN=1", "bad index"),
        ("[0]=SECRET", "an index names no list"),
        ("env.TOKEN='SECRET", "VALUE is not YAML"),
        ("env.TOKEN=*SECRET", "VALUE is not YAML"),
        ("env.TOKEN=!!int SECRET", "VALUE is not YAML"),
        ("env.TOKEN={SECRET: 1, SECRET: 2}", "VALUE is not YAML"),
    ] {
        for command in ["config", "run"] {
            refused(&[command, "--set", set], &format!("argument 3 (--set): {why}"));
        }
    }
    for (field, why) in [
        ("workers", "must be a whole number from 1 to 1024"),
        ("input_batch", "must be a whole number from 1 to 64"),
        ("call_timeout_s", "must be a whole number from 1 to 1000000000"),
        ("max_wall_s", "must be a number from 0 to 1000000000"),
        ("serve.timeout_s", "must be a whole number from 1 to 1000000000"),
        ("machines.home.count", "must be a whole number from 0 to 1000000"),
        (
            "machines.home.kind",
            "kind must be local, ssh, docker, bwrap, command or http",
        ),
        ("instances[0].max_new", "max_new must be a whole number"),
    ] {
        for command in ["config", "run"] {
            refused(&[command, "--set", &format!("{field}=SECRET")], why);
        }
    }
    for (set, why) in [
        ("dir=[SECRET]", "dir must be a path"),
        ("persistence=SECRET", "persistence: a value has the wrong type or range"),
        (
            "compact.every_inputs=SECRET",
            "compact: a value has the wrong type or range",
        ),
        ("secrets=SECRET", "secrets: a value has the wrong type or range"),
        (
            "instances[0].machines=SECRET",
            "instance root: a value has the wrong type or range",
        ),
        (
            "machines.home={kind: command, argv: [{a: SECRET}]}",
            "machine home: argv must be",
        ),
        (
            "machines.home={kind: http, url: \"http://127.0.0.1:9\", timeout_ms: SECRET}",
            "machine home: a value has the wrong type or range: expected u64",
        ),
        ("model.context=SECRET", "model.context must be a positive integer"),
        (
            "model.request_timeout_s=SECRET",
            "model.request_timeout_s must be finite positive seconds",
        ),
        ("model.retry.on=[SECRET]", "model.retry.on: each kind must be"),
    ] {
        refused(&["run", "--set", set], why);
    }
    // A binding of an unknown kind has to name a tokenizer before its kind is read.
    let tokenizer = Path::new(&crate::tokenizer::path()).canonicalize().unwrap();
    let tokenizer = format!("model.tokenizer={}", tokenizer.display());
    refused(
        &["run", "--set", "model.kind=SECRET", "--set", &tokenizer],
        "model.kind must be",
    );
    assert!(!dir.join(".affordance").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
