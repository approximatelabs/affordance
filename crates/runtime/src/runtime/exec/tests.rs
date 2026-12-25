//! A `local` machine's shell: which one runs, what starting it costs the runtime, how long a call
//! waits for it, and what becomes of the processes it leaves behind.
use super::{CallContext, Client, CommandMachine, Exec, Executor, Output, PersistentCommandMachine, Target, child};
use crate::runtime::cancel::CancelToken;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("aff-shell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn path(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn context(env: &[(&str, &str)]) -> CallContext {
    CallContext {
        client: Client {
            id: String::new(),
            name: "a".into(),
        },
        call: 0,
        env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        cancel: CancelToken::new(),
        blobs: None,
        output: None,
    }
}

/// A shell whose commands start in `home`.
fn shell(home: &Path) -> Exec {
    Exec {
        target: Target::Local {
            home: Some(home.display().to_string()),
            per_instance: false,
        },
        default_timeout_s: 60,
        max_capture: 1 << 20,
    }
}

/// Whether a process runs. One that has ended and that nobody has waited for yet does not.
fn runs(pid: u64) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
    !state.is_empty() && !state.starts_with('Z')
}

thread_local! {
    static FORKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A fork copies the page tables of the whole runtime and write-protects its memory, for every
/// command, however small. So none is made, whether the command gets the runtime's PATH or one of
/// its own, and with a home or without.
#[test]
fn a_command_starts_without_forking_the_runtime() {
    extern "C" fn forking() {
        FORKS.with(|n| n.set(n.get() + 1));
    }
    unsafe extern "C" {
        fn pthread_atfork(
            prepare: Option<extern "C" fn()>,
            parent: Option<extern "C" fn()>,
            child: Option<extern "C" fn()>,
        ) -> i32;
    }
    // SAFETY: the handler only adds to a counter of the thread that forks, before the fork.
    assert_eq!(unsafe { pthread_atfork(Some(forking), None, None) }, 0);
    let home = Scratch::new("fork");
    let own = format!("{}:{}", home.0.display(), std::env::var("PATH").unwrap());
    for (exec, env) in [
        (Exec::local(), vec![]),
        (shell(&home.0), vec![]),
        (shell(&home.0), vec![("PATH", own.as_str()), ("TOKEN", "t")]),
    ] {
        let r = exec.call(&context(&env), &json!({"cmd": "echo ran"})).unwrap();
        assert_eq!((&r["output"], &r["exit"]), (&json!("ran\n"), &json!(0)));
    }
    assert_eq!(FORKS.with(|n| n.get()), 0, "forks made to run three commands");
}

/// The shell is the first `bash` that may be executed on the PATH the command is given, as a shell
/// would look it up from the directory the command starts in.
#[test]
fn the_shell_is_the_first_one_on_the_commands_own_path() {
    let program = |path: String, text: &str, mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        let path = Path::new(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let dir = Scratch::new("path");
    std::fs::create_dir_all(dir.path("directory/bash")).unwrap();
    program(dir.path("plain/bash"), "#!/bin/sh\necho plain\n", 0o644);
    program(dir.path("own/bash"), "#!/bin/sh\necho own \"$@\"\n", 0o755);
    program(dir.path("home/near/bash"), "#!/bin/sh\necho near\n", 0o755);
    let run = |path: &str| shell(&dir.0.join("home")).call(&context(&[("PATH", path)]), &json!({"cmd": "echo real"}));
    let (directory, plain, own) = (dir.path("directory"), dir.path("plain"), dir.path("own"));
    let r = run(&format!("{directory}:{plain}:{own}:/usr/bin:/bin")).unwrap();
    assert_eq!(
        r["output"], "own -l -s\n",
        "neither a directory nor a file that may not be run"
    );
    let r = run(&format!("near:{own}")).unwrap();
    assert_eq!(
        r["output"], "near\n",
        "a relative entry is taken from the command's home"
    );
    let r = run(&format!("{plain}:/usr/bin:/bin")).unwrap();
    assert_eq!(r["output"], "real\n");
    let e = run(&plain).unwrap_err();
    assert!(e.starts_with("exec: Permission denied"), "{e}");
    let e = run(&dir.path("nowhere")).unwrap_err();
    assert!(e.starts_with("exec: No such file"), "{e}");
}

/// Standard output and error arrive in the order they were written, also what the shell itself says
/// before it reads the command. In what it prints, the shell calls itself `bash`.
#[test]
fn both_outputs_keep_their_order() {
    let cmd = "for i in 1 2 3; do echo out $i; echo err $i >&2; done; echo \"$0\"; no-such-command";
    let r = Exec::local().call(&context(&[]), &json!({"cmd": cmd})).unwrap();
    let output = r["output"].as_str().unwrap();
    let error = output
        .strip_prefix("out 1\nerr 1\nout 2\nerr 2\nout 3\nerr 3\nbash\n")
        .unwrap_or_else(|| panic!("{output}"));
    assert!(
        error.starts_with("bash: line ") && error.ends_with("no-such-command: command not found\n"),
        "{output}"
    );
    assert_eq!(r["exit"], 127);
}

/// A shell exits and leaves a process in the background: the result comes without waiting for that
/// process, which lives on. What it prints is still read and shown, so it never meets a closed or a
/// full pipe.
#[test]
fn a_process_left_in_the_background_lives_on_after_the_result() {
    let home = Scratch::new("background");
    let shown = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut context = context(&[]);
    let sink = shown.clone();
    context.output = Some(Output(Arc::new(move |b: &[u8]| {
        sink.lock().unwrap().extend_from_slice(b)
    })));
    let cmd = "(until [ -e go ]; do sleep 0.02; done; head -c 300000 /dev/zero | tr '\\0' x; echo; echo late; \
               echo yes > lived) & echo started";
    let r = shell(&home.0).call(&context, &json!({"cmd": cmd})).unwrap();
    assert_eq!((&r["output"], &r["exit"]), (&json!("started\n"), &json!(0)));
    std::fs::write(home.path("go"), "").unwrap();
    wait_until("the process in the background got to its end", || {
        home.0.join("lived").exists() && shown.lock().unwrap().ends_with(b"late\n")
    });
    assert_eq!(
        shown.lock().unwrap().len(),
        "started\n".len() + 300_000 + "\nlate\n".len()
    );
}

#[test]
fn a_command_that_closes_its_output_is_waited_for() {
    let cmd = "echo before; exec >/dev/null 2>&1; sleep 0.4; exit 7";
    let r = Exec::local().call(&context(&[]), &json!({"cmd": cmd})).unwrap();
    assert_eq!((&r["output"], &r["exit"]), (&json!("before\n"), &json!(7)));
    assert!(r["seconds"].as_f64().unwrap() >= 0.4, "{r}");
}

/// A command that reads none of a large input, and prints more than a pipe holds first.
#[test]
fn input_and_output_larger_than_a_pipe_do_not_wait_for_each_other() {
    let cmd = "head -c 300000 /dev/zero | tr '\\0' x; cat | wc -c";
    let r = Exec::local()
        .call(&context(&[]), &json!({"cmd": cmd, "stdin": "y".repeat(300_000)}))
        .unwrap();
    let output = r["output"].as_str().unwrap();
    assert_eq!(output.trim_start_matches('x').trim(), "300000");
    assert_eq!(output.bytes().filter(|b| *b == b'x').count(), 300_000);
}

/// A command past its limit that ignores SIGTERM is killed after a grace period, with all it
/// started; what it printed until then was seen.
#[test]
fn a_command_that_ignores_being_told_to_stop_is_killed_and_keeps_its_output() {
    let mut command = std::process::Command::new("sh");
    let script = "trap '' TERM; sleep 60 & echo $! $$; while :; do sleep 0.1; done";
    command.args(["-c", script]);
    let mut seen = vec![];
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let ended = child::start(command)
        .unwrap()
        .finish(
            b"",
            &cancel,
            Instant::now() + Duration::from_secs(60),
            Duration::from_millis(200),
            |bytes| {
                seen.extend_from_slice(bytes);
                // Told to stop once it ignores that.
                if seen.ends_with(b"\n") {
                    stop.cancel("enough");
                }
            },
        )
        .unwrap();
    assert!(ended.stopped && !ended.timed_out);
    for pid in String::from_utf8(seen).unwrap().split_whitespace() {
        let pid = pid.parse().unwrap();
        wait_until("the command and what it started are gone", || !runs(pid));
    }
}

#[test]
fn a_call_cancelled_before_it_starts_runs_nothing() {
    let home = Scratch::new("cancelled");
    let context = context(&[]);
    context.cancel.cancel("the run is closing");
    let e = shell(&home.0)
        .call(&context, &json!({"cmd": "touch ran; sleep 30"}))
        .unwrap_err();
    assert_eq!(e, "cancelled: the run is closing");
    assert!(!home.0.join("ran").exists());
}

/// Closing a long-lived command ends what it started too, also a process that ignores SIGTERM.
#[test]
fn closing_a_persistent_command_kills_a_descendant_that_ignores_sigterm() {
    let script = r#"(trap "" TERM; exec sleep 60) & child=$!
while read -r call; do echo "{\"id\": 1, \"ok\": $child}"; done"#;
    let machine = PersistentCommandMachine::new(vec!["sh".into(), "-c".into(), script.into()]);
    let pid = machine.call(&context(&[]), &json!({})).unwrap().as_u64().unwrap();
    assert!(runs(pid));
    drop(machine);
    wait_until("the descendant is gone", || !runs(pid));
}

/// One thread's panic while it holds the process group's lock does not keep the group from being
/// stopped, or its command from being waited for.
#[test]
fn a_group_is_stopped_after_a_panic_poisoned_its_lock() {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let group = child::Group::of(&command);
    group.poison();
    let waiting = group.clone();
    let waited = std::thread::spawn(move || waiting.wait(&mut command).unwrap());
    group.stop(Duration::from_secs(20));
    assert!(!waited.join().unwrap().success());
}

/// A machine that panics fails its call at once, with what the panic said.
#[test]
fn a_machine_that_panics_fails_its_call_before_the_deadline() {
    let cancel = CancelToken::new();
    let e = super::with_deadline(|| panic!("fell"), Duration::from_secs(600), &cancel).unwrap_err();
    assert_eq!(e, "the machine panicked: fell");
    assert!(!cancel.is_cancelled());
}

/// A command that ends without reading its call is judged by its exit.
#[test]
fn a_command_machine_reports_what_its_command_said() {
    let machine = |script: &str| CommandMachine::new(vec!["sh".into(), "-c".into(), script.into()]);
    let r = machine("cat >/dev/null; echo '{\"n\": 1}'").call(&context(&[]), &json!({}));
    assert_eq!(r, Ok(json!({"n": 1})));
    let e = machine("echo broken >&2; exit 3")
        .call(&context(&[]), &json!({}))
        .unwrap_err();
    assert!(e.contains("broken"), "{e}");
}

/// A command that is given no input finds its standard input at its end, and one that reads it does
/// not wait.
#[test]
fn a_command_without_input_reads_the_end_at_once() {
    let mut command = std::process::Command::new("sh");
    command.args(["-c", "cat; echo read"]);
    let mut printed = vec![];
    let ended = child::start(command)
        .unwrap()
        .finish(
            &[],
            &CancelToken::new(),
            Instant::now() + Duration::from_secs(60),
            child::GRACE,
            |bytes| printed.extend_from_slice(bytes),
        )
        .unwrap();
    assert_eq!(String::from_utf8(printed).unwrap(), "read\n");
    assert!(ended.status.unwrap().success() && !ended.timed_out);
}

/// A machine with a limit that ends after the last moment a clock can hold runs its command.
#[test]
fn a_machine_with_a_limit_without_end_runs_its_command() {
    let machine = Exec {
        default_timeout_s: u64::MAX,
        ..Exec::local()
    };
    let r = machine.call(&context(&[]), &json!({"cmd": "echo ran"})).unwrap();
    assert_eq!((&r["output"], &r["exit"]), (&json!("ran\n"), &json!(0)));
}
