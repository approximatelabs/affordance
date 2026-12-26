//! A contract that crosses every part that can fail with a secret in hand: the command line, the deployment's files,
//! a request over HTTP and a model call. The secret is in no message, in no error, and in no file a run writes.
//!
//! Each test puts `SECRET` where a person or a server could, makes that part fail, and reads all that came of it. What a
//! message does repeat is a name: the path of a file, a field, a key of a map, a variable in `${..}`.
//!
//! What an app is given is the app's. `journal.jsonl` stores what an app read, a server's whole answer included, and
//! docs/RUNTIME.md says to treat it as sensitive; so the servers here put the secret in answers that fail.
use crate::each::in_parallel;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const SECRET: &str = "AFF_SECRET_SENTINEL_9421";
/// Enough of the secret to know it by. A message may cut it, and a host is written in lower case.
const PART: &str = "aff_secret";

fn assert_hidden(what: &str, text: &str) {
    assert!(!text.to_ascii_lowercase().contains(PART), "{what}: {text}");
}

/// A directory of its own for one case, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("aff-redaction-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text.replace("SECRET", SECRET)).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The command in `dir`. In an argument `SECRET` is the secret, and `\u{1}` is the byte 0xff, which no `&str` can hold.
fn affordance(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_affordance"));
    command.current_dir(dir).stdin(Stdio::null());
    for arg in args {
        let bytes: Vec<u8> = arg.replace("SECRET", SECRET).into_bytes();
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let bytes = bytes.into_iter().map(|b| if b == 1 { 0xff } else { b }).collect();
            command.arg(std::ffi::OsString::from_vec(bytes));
        }
        #[cfg(not(unix))]
        command.arg(String::from_utf8(bytes).unwrap());
    }
    command
}

/// Runs a command that is to refuse what it was given, and returns what it said, which has no secret in it.
fn refused(dir: &Path, args: &[&str]) -> String {
    let out = affordance(dir, args).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!out.status.success() && !said.trim().is_empty(), "{args:?}: {said}");
    assert_hidden(
        &format!("{args:?}"),
        &(String::from_utf8_lossy(&out.stdout) + said.as_str()),
    );
    said
}

const DEPLOYMENT: &str = "instances: [{id: root, app: app.tsx}]\n\
    model: {kind: chat, url: \"http://127.0.0.1:9/v1\", model: x, context: 1000}\n\
    machines: {home: {kind: local}}\n";

/// A deployment that would run, so that only what a case adds to it is refused.
fn deployment() -> Dir {
    let dir = Dir::new();
    dir.write("app.tsx", "export default function Main() { return 'x'; }");
    dir.write("affordance.yaml", DEPLOYMENT);
    dir
}

#[test]
#[cfg(unix)]
fn no_command_repeats_an_argument_that_it_refuses() {
    let dir = deployment();
    let mut cases: Vec<Vec<&str>> = vec![vec!["SECRET"], vec!["--SECRET"], vec!["SECRET\u{1}"]];
    for command in ["run", "serve", "host", "config"] {
        for args in [
            &["env.TOKEN=SECRET\u{1}"] as &[&str],
            &["--set", "env.TOKEN=SECRET\u{1}"],
            &["-f", "SECRET\u{1}"],
            &["--set=env.TOKEN=SECRET"],
            &["--SECRET"],
            &["--SECRET=1"],
            &["-SECRET"],
            &["env.TOKEN=SECRET"],
            &[".", "SECRET"],
            &[".", "env.TOKEN=SECRET"],
            &["--set", "env.TOKEN=SECRET", "--SECRET"],
            &["--set", "env.TOKEN=SECRET", "--set"],
            &["--set", "env.TOKEN=SECRET", "--set", "workers=0"],
        ] {
            cases.push([&[command], args].concat());
        }
    }
    for command in ["run", "serve"] {
        for flag in ["SECRET", "SECRET=on", "cache-warn=SECRET", "cache-warn-below=SECRET"] {
            cases.push(vec![command, "--flag", flag]);
        }
    }
    for listen in ["SECRET", "SECRET:99999999", ":SECRET", "127.0.0.1:SECRET"] {
        cases.push(vec!["serve", "--listen", listen]);
    }
    for command in ["init", "render", "test", "lint", "check", "render-case", "bench"] {
        cases.push(vec![command, "SECRET\u{1}"]);
    }
    for option in ["--SECRET", "--SECRET=1"] {
        cases.push(vec!["render", "app.tsx", option]);
    }
    in_parallel(&cases, |args| refused(&dir.0, args));
}

#[test]
fn no_command_repeats_a_value_that_does_not_fit_its_key() {
    let dir = deployment();
    let mut sets: Vec<String> = [
        "SECRET",
        "env.TOKEN: SECRET",
        "=SECRET",
        "env..TOKEN=SECRET",
        "env[TOKEN]=SECRET",
        "env[SECRET].TOKEN=1",
        "[0]=SECRET",
        "env.TOKEN='SECRET",
        "env.TOKEN=\"SECRET",
        "env.TOKEN=\"\\SECRET\"",
        "env.TOKEN=*SECRET",
        "env.TOKEN=!SECRET!x y",
        "env.TOKEN=!!int SECRET",
        "env.TOKEN=!!binary SECRET",
        "env.TOKEN=@SECRET",
        "env.TOKEN=[SECRET",
        "env.TOKEN={SECRET: 1, SECRET: 2}",
        "env.TOKEN=a: SECRET: b",
        "dir=[SECRET]",
        "secrets=SECRET",
        "persistence=SECRET",
        "machines.home.kind=SECRET",
        "machines.home={kind: command, argv: [{a: SECRET}]}",
        "machines.home={kind: http, url: \"http://me:SECRET@host/\"}",
        "machines.home={kind: http, url: \"SECRET://host/\"}",
        "machines.home={kind: http, url: \"http://host/\", headers: {Host: SECRET}}",
        "machines.home={kind: http, url: \"http://host/\", headers: {A: \"SECRET\\n\"}}",
        "machines.home={kind: http, url: \"http://host/\", headers: {A: [SECRET]}}",
        "model.kind=SECRET",
        "model.url=http://me:SECRET@host/",
        "model.url=SECRET",
        "model.headers={Authorization: SECRET}",
        "model.headers={A: \"SECRET\\n\"}",
        "model.headers={A: [SECRET]}",
        "model.retry.on=[SECRET]",
    ]
    .map(String::from)
    .into();
    for number in [
        "workers",
        "input_batch",
        "long_input_ms",
        "model_threads",
        "exec_threads",
        "model_inflight",
        "restore_concurrency",
        "spill_bytes",
        "max_trace_bytes",
        "call_timeout_s",
        "max_wall_s",
        "serve.timeout_s",
        "serve.max_body_bytes",
        "compact.every_inputs",
        "compact.max_journal_bytes",
        "machines.home.count",
        "machines.home.timeout_s",
        "model.context",
        "model.request_timeout_s",
        "instances[0].max_new",
        "instances[0].max_turns",
    ] {
        for value in ["SECRET", "[SECRET]", "{a: SECRET}", "-1"] {
            sets.push(format!("{number}={value}"));
        }
    }
    in_parallel(&sets, |set| {
        // The secret stands in a place of its own as well: an error elsewhere does not print the deployment.
        refused(&dir.0, &["run", "--set", "env.TOKEN=SECRET", "--set", set])
    });
}

#[test]
fn a_file_that_is_not_yaml_is_refused_by_its_line_and_column_alone() {
    let cases = [
        ("env:\n  TOKEN: SECRET\n  bad: a: b\n", 6, 9),
        ("env:\n  TOKEN: \"SECRET\n", 5, 10),
        ("env:\n  TOKEN: 'SECRET'SECRET\n", 5, 36),
        ("env:\n  TOKEN: \"\\SECRET\"\n", 5, 11),
        ("env: {TOKEN: SECRET\n", 4, 6),
        ("env: {TOKEN: *SECRET}\n", 4, 14),
        ("env: {TOKEN: !SECRET!x y}\n", 4, 14),
        ("env: {TOKEN: !!int SECRET}\n", 4, 20),
        ("env: {TOKEN: @SECRET}\n", 4, 14),
        ("env: {TOKEN: SECRET, A: 9421e9421}\n", 4, 43),
        ("env:\n  TOKEN: SECRET\n\tA: b\n", 6, 2),
    ];
    // The file, one laid over it, and one named on the command line are read alike.
    let files = ["affordance.yaml", "affordance.local.yaml", "more.yaml"];
    let cases: Vec<_> = cases.iter().flat_map(|case| files.map(|file| (file, case))).collect();
    in_parallel(&cases, |(file, (text, line, column))| {
        let dir = deployment();
        dir.write(file, &format!("{DEPLOYMENT}{text}"));
        let args: &[&str] = if *file == "more.yaml" {
            &["config", "-f", file]
        } else {
            &["config"]
        };
        let said = refused(&dir.0, args);
        assert!(
            said.contains(&format!("{file}: line {line} column {column}: ")),
            "{text}: {said}"
        );
        assert_eq!(said.lines().count(), 1, "{said}");
        assert!(!said.contains("9421"), "{said}");
    });
    // A file that is YAML and no deployment.
    for (text, why) in [
        ("SECRET\n", "a deployment must be a map"),
        (
            "env: {TOKEN: \"SECRET${AFF_NEVER_SET}\"}\n",
            "${AFF_NEVER_SET} is not set",
        ),
        ("env: {TOKEN: \"SECRET${\"}\n", "at env.TOKEN: unclosed ${"),
        ("workers: SECRET\n", "workers must be a whole number"),
    ] {
        let dir = deployment();
        dir.write("more.yaml", text);
        let said = refused(&dir.0, &["config", "-f", "more.yaml"]);
        assert!(said.contains(why), "{text}: {said}");
    }
}

/// Every beginning of a deployment, and every one with a character put in somewhere: whatever that breaks, the reader's
/// message has nothing of a value in it.
#[test]
fn no_message_about_a_text_of_yaml_repeats_a_value() {
    let text =
        "env:\n  A: SECRET\n  B: \"SECRET\"\n  C: 'SECRET'\n  D: |\n    SECRET\n    SECRET\n  E: >-\n    SECRET\n\
                list:\n  - SECRET\n  - [SECRET, \"SECRET\"]\nmap: {F: SECRET, G: 'SECRET'}\n"
            .replace("SECRET", SECRET);
    let mut refusals = 0;
    let mut read = |text: &str| {
        if let Err(e) = affordance_runtime::yaml::from_str(text) {
            assert_hidden(text, &e.message);
            refusals += 1;
        }
    };
    for at in 0..=text.len() {
        read(&text[..at]);
        for c in "*&!|>%@`'\"[]{},:-?#\\\n\t\u{1}".chars() {
            read(&format!("{}{c}{}", &text[..at], &text[at..]));
        }
    }
    assert!(refusals > 1000, "{refusals}");
}

#[cfg(feature = "http")]
mod requests {
    use super::{Dir, SECRET, affordance, assert_hidden};
    use crate::each::in_parallel;
    use crate::tokenizer;
    use affordance::connectors::http::{Http, HttpConfig};
    use affordance::runtime::http::{post_json, post_sse};
    use affordance::runtime::{CallContext, CancelToken, Client, Executor, GenRequest, model::from_config};
    use serde_json::{Value as J, json};
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A server that is sent the secret, and answers in a way that fails with the secret in the answer.
    struct Server {
        /// `127.0.0.1:PORT`.
        at: String,
        /// The start of each request, up to its body.
        heads: Arc<Mutex<Vec<String>>>,
    }

    /// Reads one request. A client that opens with TLS has said all it will once its first bytes are here.
    fn head(stream: &mut TcpStream) -> Option<String> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (mut seen, mut byte) = (vec![], [0]);
        while !seen.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).ok()?;
            seen.push(byte[0]);
            if seen == [0x16] {
                return Some("TLS".into());
            }
        }
        let head = String::from_utf8(seen).unwrap();
        let length = head.lines().find_map(|line| {
            let line = line.to_ascii_lowercase();
            line.strip_prefix("content-length:").map(|n| n.trim().parse().unwrap())
        });
        stream.read_exact(&mut vec![0; length.unwrap_or(0)]).ok()?;
        Some(head)
    }

    impl Server {
        /// It serves until the test program ends.
        fn new(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let at = listener.local_addr().unwrap().to_string();
            let (heads, answer) = (Arc::new(Mutex::new(vec![])), Arc::new(answer));
            let seen = heads.clone();
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let (seen, answer) = (seen.clone(), answer.clone());
                    std::thread::spawn(move || {
                        let Some(head) = head(&mut stream) else { return };
                        seen.lock().unwrap().push(head.clone());
                        let _ = stream.write_all(answer(&head).as_bytes());
                    });
                }
            });
            Server { at, heads }
        }

        fn saw(&self, text: &str) -> bool {
            self.heads.lock().unwrap().iter().any(|head| head.contains(text))
        }
    }

    fn page(status: &str, kind: &str, body: &str) -> String {
        let length = body.len();
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
        )
    }

    /// The ways to fail. The first ones are answers with a status, which a request to a plain server returns as they are.
    const STATUSES: usize = 6;
    const FAILURES: [(&str, fn(&str) -> String); 13] = [
        ("refuses in JSON", |head| {
            page(
                "401 No",
                "application/json",
                &json!({"error": {"message": head}}).to_string(),
            )
        }),
        ("refuses in text", |head| page("403 No", "text/plain", head)),
        ("fails", |head| {
            page("500 No", "text/html", &format!("<pre>{head}</pre>"))
        }),
        ("answers with a page", |head| {
            page("200 OK", "text/html", &format!("<pre>{head}</pre>"))
        }),
        ("answers with the secret where a message is cut", |_| {
            page("200 OK", "text/html", &format!("{}{SECRET}", "x".repeat(288)))
        }),
        ("answers with no reply", |head| {
            page("200 OK", "application/json", &json!({"debug": head}).to_string())
        }),
        ("streams what is not JSON", |_| {
            page("200 OK", "text/event-stream", &format!("data: {{{SECRET}\n\n"))
        }),
        ("streams what is not JSON, cut", |_| {
            page(
                "200 OK",
                "text/event-stream",
                &format!("data: {}{SECRET}\n\n", "x".repeat(288)),
            )
        }),
        ("streams an error", |head| {
            page(
                "200 OK",
                "text/event-stream",
                &format!("data: {}\n\n", json!({"error": {"message": head}})),
            )
        }),
        ("stops in the middle", |_| {
            format!("HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n{{\"a\": \"{SECRET}")
        }),
        ("sends a line that is no header", |_| {
            format!("HTTP/1.1 200 OK\r\n{SECRET} {SECRET}\r\n\r\n")
        }),
        ("does not speak HTTP", |_| format!("{SECRET}\r\n\r\n")),
        ("says nothing", |_| String::new()),
    ];

    /// The error, which has no secret in it.
    fn error<T, E: std::fmt::Display + std::fmt::Debug>(what: &str, result: Result<T, E>) -> String {
        let Err(e) = result else {
            panic!("{what}: this has to fail")
        };
        assert_hidden(what, &format!("{e} {e:?}"));
        e.to_string()
    }

    fn context() -> CallContext {
        CallContext {
            client: Client {
                id: String::new(),
                name: "caller".into(),
            },
            call: 1,
            env: BTreeMap::from([("TOKEN".into(), SECRET.into())]),
            cancel: CancelToken::new(),
            blobs: None,
            output: None,
        }
    }

    fn http(config: J) -> Result<Http, String> {
        let config: HttpConfig = serde_json::from_value(config).map_err(|e| e.to_string())?;
        Http::new(config)
    }

    /// A binding that sends the secret in its path, its query and two protected headers.
    fn binding(origin: &str, options: J) -> Http {
        let mut config = json!({
            "url": format!("{origin}/{SECRET}/?key={SECRET}"),
            "headers": {"Authorization": {"env": "TOKEN", "prefix": "Bearer "}, "X-Key": SECRET},
            "timeout_ms": 5000,
        });
        config
            .as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        http(config).unwrap()
    }

    #[test]
    fn a_request_that_is_refused_before_it_is_sent_is_not_repeated() {
        for config in [
            json!({"url": format!("http://me:{SECRET}@host/")}),
            json!({"url": format!("http://{SECRET}@host/")}),
            json!({"url": format!("{SECRET}://host/")}),
            json!({"url": format!("http://host:{SECRET}/")}),
            json!({"url": format!("http://[{SECRET}]/")}),
            json!({"url": format!("http://{SECRET}\u{f6}/")}),
            json!({"url": format!("http://host/#{SECRET}")}),
            json!({"url": "http://host/", "headers": {format!("{SECRET} "): "a"}}),
            json!({"url": "http://host/", "headers": {"Host": SECRET}}),
            json!({"url": "http://host/", "headers": {"A": format!("{SECRET}\n")}}),
            json!({"url": "http://host/", "headers": {"A": {"env": SECRET, "suffix": SECRET}}}),
            json!({"url": "http://host/", "headers": {"A": SECRET, "a": SECRET}}),
        ] {
            error(&config.to_string(), http(config));
        }
        let api = binding("http://127.0.0.1:9", json!({}));
        for request in [
            json!({"path": format!("http://{SECRET}/")}),
            json!({"path": format!("//me:{SECRET}@127.0.0.1:9/")}),
            json!({"path": format!("http://127.0.0.1:{SECRET}/")}),
            json!({"path": format!("#{SECRET}")}),
            json!({"method": format!("{SECRET} ")}),
            json!({"headers": {"Authorization": SECRET}}),
            json!({"headers": {"Host": SECRET}}),
            json!({"headers": {"A": format!("{SECRET}\r\nB: c")}}),
            json!({"headers": {format!("{SECRET}:"): "a"}}),
            json!({"body_base64": format!("{SECRET}!")}),
            json!({"response_encoding": SECRET}),
            json!({"timeout_ms": SECRET}),
            json!({SECRET: 1}),
        ] {
            error(&request.to_string(), api.call(&context(), &request));
        }
        // A header taken from the environment is read when a request is sent.
        let mut ctx = context();
        ctx.env.insert("TOKEN".into(), format!("{SECRET}\n"));
        assert_eq!(
            error("a header", api.call(&ctx, &json!({}))),
            "http: invalid header value"
        );
    }

    #[test]
    fn a_request_that_fails_names_no_address_and_no_header() {
        in_parallel(&FAILURES[STATUSES..], |(what, answer)| {
            let server = Server::new(*answer);
            let api = binding(&format!("http://{}", server.at), json!({}));
            // A stream of events is an answer like any other here: only one that breaks is an error.
            if !what.starts_with("streams") {
                error(what, api.call(&context(), &json!({})));
                assert!(server.saw(&format!("Bearer {SECRET}")) && server.saw(&format!("x-key: {SECRET}")));
            }
            // Its answer to the first bytes of TLS has no TLS in it.
            error(
                what,
                binding(&format!("https://{}", server.at), json!({})).call(&context(), &json!({})),
            );
        });
        let answers = Server::new(FAILURES[0].1);
        let origin = format!("http://{}", answers.at);
        error(
            "a large answer",
            binding(&origin, json!({"max_response_bytes": 8})).call(&context(), &json!({})),
        );
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", silent.local_addr().unwrap());
        let late = binding(&origin, json!({"timeout_ms": 50})).call(&context(), &json!({}));
        assert_eq!(error("no answer in time", late), "TimeoutError: HTTP request timed out");
        // Nothing listens at the discard port.
        let nobody = binding("http://127.0.0.1:9", json!({})).call(&context(), &json!({}));
        assert_eq!(error("no server", nobody), "http: connection failed");
    }

    /// The client under every request, as a Rust program may use it.
    #[test]
    fn the_http_client_takes_the_key_out_of_what_a_server_answers() {
        let headers = [("Authorization", format!("Bearer {SECRET}"))];
        let (wait, cancel) = (Duration::from_secs(5), CancelToken::new());
        in_parallel(&FAILURES, |(what, answer)| {
            let server = Server::new(*answer);
            for scheme in ["http", "https"] {
                let url = format!("{scheme}://{}/{SECRET}?key={SECRET}", server.at);
                match post_json(&url, b"{}", &headers, wait, &cancel) {
                    // The status is the caller's to judge, and the body is an answer.
                    Ok((status, _)) => assert!(status != 200 || *what == "answers with no reply", "{what}"),
                    failed => drop(error(what, failed)),
                }
                match post_sse(&url, b"{}", &headers, wait, &cancel, |_| Ok(true)) {
                    Ok(()) => assert_eq!(*what, "streams an error"),
                    failed => drop(error(what, failed)),
                }
            }
            assert!(server.saw(SECRET));
        });
    }

    #[test]
    fn a_model_call_that_fails_does_not_repeat_its_key() {
        let dir = Dir::new();
        dir.write("key", "KEY=SECRET\n");
        let enc = Arc::new(tokenizer::encoder());
        let prompt = "{\"messages\":[{\"role\":\"user\",\"content\":\"hello\"}]}\n";
        let ids = enc.tok.encode(prompt, false).unwrap().get_ids().to_vec();
        in_parallel(&FAILURES, |(what, answer)| {
            let server = Server::new(*answer);
            for kind in ["sglang", "completions", "chat", "anthropic", "responses"] {
                for stream in [false, true] {
                    let mut config = json!({"kind": kind, "url": format!("http://{}", server.at), "stream": stream,
                        "context": 200_000, "key_file": dir.0.join("key"), "key_name": "KEY"});
                    if !matches!(kind, "sglang" | "completions") {
                        config["model"] = json!("m");
                    }
                    let model = from_config(&config, enc.clone()).unwrap();
                    let request = GenRequest::new("one", ids.clone(), 16, vec![99], None, CancelToken::new());
                    let failed = model.generate(&request).map_err(|e| format!("{e:?}"));
                    error(&format!("{kind}, stream {stream}: {what}"), failed);
                }
            }
            assert!(server.saw(SECRET));
        });
    }

    /// Everything under `dir`, names and contents.
    fn written(dir: &Path) -> Vec<(String, String)> {
        let mut found = vec![];
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(written(&path));
            } else {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                found.push((path.display().to_string(), text));
            }
        }
        found
    }

    const APP: &str = r#"export default function Main() {
  useEffect(() => { (async () => {
    const seen = [];
    for (const name of ["api", "broken", "tls", "away"]) {
      try { seen.push((await harness.machine.get(name).call({path: "v1"})).status); }
      catch (e) { seen.push(e.message); }
    }
    try { await model(); seen.push("a reply"); } catch (e) { seen.push(e.message); }
    harness.stop({seen});
  })(); }, []);
  return <>{'{"messages":[{"role":"user","content":"hello"}]}\n'}<span label="protocol" syntax="chat"/></>;
}"#;

    /// A run whose requests carry the secret in protected headers, in a proxy's login, in a host behind that proxy and in
    /// a model's key. One request succeeds, and every other fails with the secret in what was answered.
    #[test]
    fn a_run_writes_no_protected_header_key_or_login_into_its_files() {
        in_parallel(&FAILURES, |(what, answer)| {
            let dir = Dir::new();
            dir.write("app.tsx", APP);
            dir.write("key", "KEY=SECRET\n");
            let api = Server::new(|_| page("200 OK", "text/plain", "fine"));
            let broken = Server::new(|_| format!("{SECRET}\r\n\r\n"));
            let proxy = Server::new(|head| page("407 No", "text/plain", head));
            let server = Server::new(*answer);
            let machine = |origin: String| {
                let headers = json!({"Authorization": {"env": "TOKEN", "prefix": "Bearer "}, "X-Key": SECRET});
                json!({"kind": "http", "url": origin, "headers": headers})
            };
            let config = json!({
                "instances": [{"id": "root", "app": "app.tsx"}],
                "machines": {
                    "api": machine(format!("http://{}/", api.at)),
                    "broken": machine(format!("http://{}/", broken.at)),
                    "tls": machine(format!("https://{}/", broken.at)),
                    "away": machine(format!("https://{SECRET}.example/{SECRET}/")),
                },
                "model": {"kind": "chat", "url": format!("http://{}", server.at), "model": "m", "context": 100_000,
                    "key_file": "key", "key_name": "KEY", "stream": what.starts_with("streams"), "retry": {"for_s": 0}},
                "env": {"TOKEN": SECRET}, "secrets": ["TOKEN"], "dir": "out/run", "max_wall_s": 20,
            });
            // Written as it is: the secret stands in it already.
            std::fs::write(dir.0.join("affordance.yaml"), config.to_string()).unwrap();
            let out = affordance(&dir.0, &["run"])
                .env("AFFORDANCE_CAPTURE_DIR", dir.0.join("out/capture"))
                .env("HTTPS_PROXY", format!("http://me:{SECRET}@{}", proxy.at))
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .output()
                .unwrap();
            let (stdout, stderr) = (
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            // Each request was made, and the proxy was sent its login and the host.
            assert!(
                api.saw(&format!("Bearer {SECRET}")) && broken.saw(SECRET) && server.saw(SECRET),
                "{what}: {stdout} {stderr}"
            );
            let heads = proxy.heads.lock().unwrap().clone();
            let login = heads
                .iter()
                .flat_map(|head| head.lines())
                .find_map(|line| line.split_once("Basic "));
            let login = login
                .unwrap_or_else(|| panic!("{what}: {heads:?} {stderr}"))
                .1
                .trim()
                .to_string();
            assert!(proxy.saw(&SECRET.to_ascii_lowercase()));

            let files = written(&dir.0.join("out"));
            for name in ["journal.jsonl", "trace.jsonl", "instance.json", "capture"] {
                assert!(
                    files.iter().any(|(path, _)| path.contains(name)),
                    "{what}: no {name}: {stderr}"
                );
            }
            let said = [
                ("stdout".to_string(), stdout.to_string()),
                ("stderr".to_string(), stderr.to_string()),
            ];
            for (name, text) in files.iter().chain(&said) {
                assert_hidden(&format!("{what}: {name}"), &format!("{name} {text}"));
                assert!(!text.contains(&login), "{what}: {name}: {text}");
            }
            let journal = &files
                .iter()
                .find(|(path, _)| path.ends_with("journal.jsonl"))
                .unwrap()
                .1;
            assert!(journal.contains("http: "), "{what}: {journal}");
        });
    }
}
