//! What holds however an agent is stopped and brought back: rebuilt from its journal at any point,
//! from files a crash cut at any byte, and from files that are damaged.
use crate::tokenizer;
use affordance::View;
use affordance::effects::Outcome;
use affordance::emit::Encoder;
use affordance::runtime::{
    CallContext, Command, FnModel, GenReply, GenRequest, Input, Instance, InstanceConfig, InstanceSpec, Runtime,
    RuntimeConfig, store::Store,
};
use affordance_test_support::tape::{Tape, check};
use serde_json::{Value as J, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A directory of the test's own, gone with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("aff-prop-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn value(t: &mut Tape, depth: usize) -> J {
    match t.pick(if depth == 0 { 6 } else { 8 }) {
        0 => json!(t.pick(9)),
        1 => json!(t.utf8_string(6)),
        2 => json!(-(t.pick(1000) as i64)),
        3 => json!(*t.choose(&[1e-7, -2.5, 1e300, 0.1])),
        4 => json!(t.bool()),
        5 => J::Null,
        6 => t.vec_of(3, |t| value(t, depth - 1)).into(),
        _ => J::Object(
            t.vec_of(3, |t| (t.ascii_string(3), value(t, depth - 1)))
                .into_iter()
                .collect(),
        ),
    }
}

/// Handlers that wait for a call, a timer, two calls, the first of two, a random number, a store
/// and a model, that fail, and an effect with something to undo.
const APP: &str = r#"
export default function Main() {
  const [log, setLog] = useState([], 'log');
  const [n, setN] = useState(0, 'n');
  const say = x => setLog(l => [...l, x].slice(-12));
  const then = async (name, f) => {
    try { const r = await f(); say([name, r === undefined ? 'nothing' : r]); } catch (e) { say([name, e.name, e.message]); }
  };
  const call = q => harness.machine.get('m').call({q});
  useEvent('say', p => say(p));
  useEvent('count', ({by}) => { setN(n => n + by); setN(n => n * 2 % 1001); });
  useEvent('call', p => then('call', () => call(p)));
  useEvent('wait', ({by}) => then('wait', () => harness.wait({ms: by})));
  useEvent('both', p => then('both', () => Promise.all([call(p), call('second')])));
  useEvent('race', p => then('race', () => Promise.race([call(p), harness.wait({ms: p.by})])));
  useEvent('random', () => then('random', () => harness.random()));
  useEvent('store', p => then('store', () => harness.store.put({text: JSON.stringify(p)})));
  useEvent('model', p => then('model', async () => (await model(<>{p.text}</>)).text));
  useEvent('fail', ({by}) => { setN(by); throw new Error('no'); });
  useEffect(() => { if (n % 3 === 1) { say(['enter', n]); return () => say(['leave', n]); } }, [n % 3]);
  return <>{JSON.stringify(log)} {n}</>;
}"#;
const EVENTS: [&str; 11] = [
    "say", "count", "call", "wait", "both", "race", "random", "store", "model", "fail", "unheard",
];

fn agent_config() -> InstanceConfig {
    InstanceConfig {
        context: None,
        retry: Default::default(),
        template: None,
        id: "a".into(),
        props: json!({}),
        env: Default::default(),
        max_new: 100,
        max_turns: None,
        max_prompt: None,
        start_ms: 0,
        seed: 7,
        machines: vec!["m".into()],
        model: Some("default".into()),
    }
}

/// An event, an answer to something the agent waits for, a late or made-up answer, or the clock.
fn input(t: &mut Tape, agent: &Instance, clock_ms: i64) -> Input {
    let clock_ms = clock_ms + [0, 1, 5, 40][t.pick(4)];
    let waiting = agent.outstanding();
    if t.one_in(3) || waiting.is_empty() {
        return Input::Event {
            name: t.choose(&EVENTS).to_string(),
            payload: json!({"by": t.pick(60), "text": t.utf8_string(5), "x": value(t, 1)}),
            // A message can arrive twice.
            id: t.one_in(4).then(|| format!("message {}", t.pick(3))),
            clock_ms,
        };
    }
    let outcome = |t: &mut Tape| match t.pick(5) {
        4 => Outcome::Error((*t.choose(&["it broke", "TimeoutError: late", ""])).into()),
        _ => Outcome::Ok(value(t, 2)),
    };
    match &waiting[t.pick(waiting.len())] {
        Command::Timer { at_ms } => Input::Tick {
            clock_ms: clock_ms.max(*at_ms),
        },
        Command::Generate { task, .. } if !t.one_in(4) => Input::Reply {
            task: *task,
            ids: t.vec_of(5, |t| t.pick(270) as u32),
            cut_off: t.bool(),
            clock_ms,
            prompt: None,
            aborted: false,
            server: None,
            in_think: None,
            publisher: None,
        },
        Command::Generate { task, .. } => {
            let kind = t.choose(&["busy", "refused", "interrupted"]);
            let error =
                json!({"input": "model_error", "task": task, "error": "no", "kind": kind, "clock_ms": clock_ms});
            serde_json::from_value(error).unwrap()
        }
        Command::Call { task, .. } => Input::Result {
            task: if t.one_in(6) { t.pick(30) as u64 } else { *task },
            outcome: outcome(t),
            clock_ms,
        },
        _ => Input::Tick { clock_ms },
    }
}

/// What an agent is, as far as anyone outside can tell.
fn seen(agent: &Instance) -> (J, Vec<Command>, Option<J>, i64, usize) {
    let stopped = agent.stopped().cloned();
    (
        agent.state(),
        agent.outstanding(),
        stopped,
        agent.clock_ms(),
        agent.journal_len(),
    )
}

/// The journal is the agent: rebuilt from the inputs it had taken at any point, as they are
/// written, it is what it was, and it goes on as it would have.
#[test]
fn an_agent_rebuilt_from_its_journal_at_any_point_goes_on_as_it_would_have() {
    let dir = Scratch::new("journal");
    let app = dir.0.join("app.tsx");
    std::fs::write(&app, APP).unwrap();
    let enc = tokenizer::encoder();
    let view = View::load(&app, "Main", &enc).unwrap();
    check(|t| {
        let mut agent = Instance::new(agent_config()).unwrap();
        agent.start(&view, &enc).unwrap();
        let mut history = vec![(None, vec![], seen(&agent))];
        for _ in 0..t.len_biased(24) {
            let mut next = input(t, &agent, agent.clock_ms());
            // One frame takes several events and results in order.
            if t.one_in(4) && matches!(next, Input::Event { .. } | Input::Result { .. }) {
                let more = input(t, &agent, next.clock_ms());
                if matches!(more, Input::Event { .. } | Input::Result { .. }) {
                    next = Input::Batch {
                        inputs: vec![next, more],
                    };
                }
            }
            let commands = agent.handle(&view, &enc, next.clone()).unwrap();
            history.push((Some(next), commands, seen(&agent)));
        }
        let at = t.pick(history.len());
        let written = |input: &Option<Input>| serde_json::to_string(input.as_ref().unwrap()).unwrap();
        let journal: Vec<Input> = history[1..=at]
            .iter()
            .map(|(input, ..)| serde_json::from_str(&written(input)).unwrap())
            .collect();
        let (mut again, outstanding) = Instance::restore(agent_config(), journal, &view, &enc).unwrap();
        assert_eq!(outstanding, again.outstanding());
        assert_eq!(seen(&again), history[at].2, "after {at} inputs");
        for (input, commands, after) in &history[at + 1..] {
            let input = input.clone().unwrap();
            assert_eq!(
                again.handle(&view, &enc, input.clone()).unwrap(),
                *commands,
                "{input:?}"
            );
            assert_eq!(seen(&again), *after, "{input:?}");
        }
    });
}

/// What a store holds, by its own calls.
fn held(store: &Store) -> Vec<(String, J)> {
    let keys = store.call("a", "store.list", &json!({})).unwrap()["keys"].clone();
    let keys: Vec<String> = serde_json::from_value(keys).unwrap();
    let get = |key: &String| store.call("a", "store.get", &json!({"key": key})).unwrap()["text"].clone();
    keys.iter().map(|key| (key.clone(), get(key))).collect()
}

/// A store's file cut at any byte, as a crash leaves it, has the entries written whole before the
/// cut; it goes on from there, however often that happens, and what is damaged is refused as it is.
#[test]
fn a_store_cut_at_any_byte_has_what_was_written_whole_and_goes_on() {
    let dir = Scratch::new("store");
    check(|t| {
        let _ = std::fs::remove_dir_all(&dir.0);
        let store = Store::new(Some(dir.0.clone()));
        let file = |dir: &Path| crate::shared::inst(dir, "a/store.jsonl");
        // What it held once each write was made, by the length of its file then.
        let mut after: Vec<(usize, Vec<(String, J)>)> = vec![];
        let write = |t: &mut Tape, store: &Store, after: &mut Vec<_>| {
            let key = t.bool().then(|| *t.choose(&["k", "b2", "é"]));
            let args = json!({"key": key, "text": t.utf8_string(10)});
            if t.one_in(5) && key.is_some() {
                store.call("a", "store.delete", &args).unwrap();
            } else {
                store.call("a", "store.put", &args).unwrap();
            }
            let len = std::fs::read(file(&dir.0)).unwrap_or_default().len();
            after.push((len, held(store)));
        };
        store.call("a", "store.put", &json!({"text": "first"})).unwrap();
        after.push((std::fs::read(file(&dir.0)).unwrap().len(), held(&store)));
        for _ in 0..t.len_biased(8) {
            write(t, &store, &mut after);
        }
        for _ in 0..1 + t.pick(3) {
            let bytes = std::fs::read(file(&dir.0)).unwrap();
            let cut = t.usize_range(0, bytes.len());
            std::fs::write(file(&dir.0), &bytes[..cut]).unwrap();
            // (A last line without its end is whole.)
            after.retain(|(len, _)| *len <= cut + 1);
            let store = Store::new(Some(dir.0.clone()));
            store.load("a").unwrap();
            let want = after.last().map(|(_, held)| held.clone()).unwrap_or_default();
            assert_eq!(held(&store), want, "cut to {cut} of {} bytes", bytes.len());
            write(t, &store, &mut after);
            let again = Store::new(Some(dir.0.clone()));
            again.load("a").unwrap();
            assert_eq!(held(&again), held(&store));
        }
        let mut bytes = std::fs::read(file(&dir.0)).unwrap();
        if !bytes.is_empty() {
            let at = t.pick(bytes.len());
            bytes[at] = t.u8();
            std::fs::write(file(&dir.0), &bytes).unwrap();
            let refused = Store::new(Some(dir.0.clone())).load("a");
            if refused.is_err_and(|e| !e.contains("store.jsonl")) {
                panic!("an error that does not name the file");
            }
        }
    });
}

/// Asks its machine for one value after another and keeps them.
const CALLS: &str = r#"
export default function Main({count}) {
  const [seen, setSeen] = useState([], 'seen');
  useEffect(() => { (async () => {
    for (let i = seen.length; i < count; i++) {
      const r = await harness.machine.get('m').call({i});
      setSeen(s => [...s, r]);
    }
  })(); }, []);
  return String(seen.length);
}"#;

/// What the machine answers: what JSON writes in different ways, a cut inside each included.
fn answers() -> Vec<J> {
    vec![
        json!(1),
        json!({"x": -5, "text": "é👍\n\"\\"}),
        json!([1e-7, -2.5e300, null, true]),
        json!(""),
        json!({"a": {"b": [[], {}]}}),
        json!("last"),
    ]
}

/// Runs the agent to its end in `dir`, from its start or from its files. Gives why it failed, or
/// what it has seen.
fn run(app: &Path, dir: &Path, restore: bool) -> Result<J, String> {
    run_asking(app, dir, restore).0
}

/// `run`, and the first answer that the agent asked its machine for.
fn run_asking(app: &Path, dir: &Path, restore: bool) -> (Result<J, String>, usize) {
    let asked = Arc::new(AtomicUsize::new(usize::MAX));
    (run_with(app, dir, restore, asked.clone()), asked.load(Ordering::SeqCst))
}

fn run_with(app: &Path, dir: &Path, restore: bool, asked: Arc<AtomicUsize>) -> Result<J, String> {
    let answers = answers();
    let mut config = RuntimeConfig::new(app);
    config.workers = 1;
    config.model_threads = 1;
    config.exec_threads = 1;
    config.fsync = false;
    config.max_wall = Some(Duration::from_secs(20));
    config.dir = Some(dir.to_path_buf());
    let enc: Arc<Encoder> = crate::shared::tokenizer(tokenizer::path());
    let model = Arc::new(FnModel(|_: &GenRequest| Ok(GenReply::default())));
    let mut runtime = if restore {
        Runtime::restore(config, enc, model)?
    } else {
        let mut runtime = Runtime::new(config, enc, model);
        let mut spec = InstanceSpec::new("a", json!({"count": answers.len()}));
        spec.model = None;
        runtime.add_instance(spec)?;
        runtime
    };
    let machine = move |_: &CallContext, args: &J| {
        let i = args["i"].as_u64().unwrap() as usize;
        asked.fetch_min(i, Ordering::SeqCst);
        Ok(answers[i].clone())
    };
    runtime.bind_machine("m", Arc::new(machine));
    let report = runtime.run()?;
    let agent = report.instances.first().ok_or("no instance")?;
    agent.error.clone().map_or_else(|| Ok(agent.state.clone()), Err)
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// A restore that refuses a journal for what it lost leaves the journal as it is and moves nothing
/// out of it, so the next restore refuses it in the same words.
fn refuses(app: &Path, dir: &Path, journal: &Path, bytes: &[u8], why: &str) {
    let error = run(app, dir, true).unwrap_err();
    assert!(error.contains(why), "{error}");
    assert_eq!(std::fs::read(journal).unwrap(), bytes);
    let beside = std::fs::read_dir(journal.parent().unwrap()).unwrap().flatten();
    let moved: Vec<_> = beside
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".bin"))
        .collect();
    assert_eq!(moved, Vec::<String>::new());
}

/// What a restore says of a journal of `len` bytes that lost committed ones.
fn short(len: usize) -> String {
    format!("is {len} bytes, shorter than its last commit")
}

/// A journal that ends inside a line, or without the end of its last line, has lost committed
/// bytes. Every restore says so.
#[test]
fn a_journal_that_lost_committed_bytes_is_refused_the_same_way_every_time() {
    let dir = Scratch::new("short");
    let app = dir.0.join("app.tsx");
    std::fs::write(&app, CALLS).unwrap();
    let whole = dir.0.join("whole");
    run(&app, &whole, false).unwrap();
    let journal = crate::shared::inst(&whole, "a/journal.jsonl");
    let committed = std::fs::read(&journal).unwrap();
    let last_line = committed.trim_ascii_end().iter().rposition(|&b| b == b'\n').unwrap() + 1;
    for keep in [0, 5, last_line, last_line + 9, committed.len() - 2, committed.len() - 1] {
        std::fs::write(&journal, &committed[..keep]).unwrap();
        for _ in 0..3 {
            refuses(&app, &whole, &journal, &committed[..keep], &short(keep));
        }
    }
}

/// Takes the closing record off the commit log, as a crash before it was written leaves the log.
fn reopen(dir: &Path) {
    let log = std::fs::read_to_string(dir.join("commit.jsonl")).unwrap();
    let open = log.strip_suffix("{\"closed\":true}\n").unwrap_or(&log);
    std::fs::write(dir.join("commit.jsonl"), open).unwrap();
}

/// A journal as long as its last commit whose last line lost its end was changed after it was
/// committed. It is not taken for an append that a crash cut: every restore refuses it, and every
/// byte stays, also those written after the commit.
#[test]
fn a_committed_last_line_that_lost_its_end_is_refused_and_every_byte_is_kept() {
    let dir = Scratch::new("last-line");
    let app = dir.0.join("app.tsx");
    std::fs::write(&app, CALLS).unwrap();
    let whole = dir.0.join("whole");
    run(&app, &whole, false).unwrap();
    let journal = crate::shared::inst(&whole, "a/journal.jsonl");
    let committed = std::fs::read(&journal).unwrap();
    let body = committed.strip_suffix(b"}\n").unwrap();
    for closed in [true, false] {
        if !closed {
            reopen(&whole);
        }
        for end in ["  ", "} "] {
            for after in ["", "{\"input\":\"ti", "{\"input\":\"tick\",\"clock_ms\":1}\n"] {
                let bytes = [body, end.as_bytes(), after.as_bytes()].concat();
                std::fs::write(&journal, &bytes).unwrap();
                for _ in 0..2 {
                    refuses(&app, &whole, &journal, &bytes, "has no line end at its last commit");
                }
            }
        }
    }
}

/// How many records a journal has, when each of its lines is one.
fn records(journal: &[u8]) -> Option<usize> {
    let lines = journal.split_inclusive(|b| *b == b'\n');
    let record = |line: &[u8]| {
        let line = line.strip_suffix(b"\n")?;
        serde_json::from_slice::<Input>(line).ok()
    };
    lines.map(|line| record(line).map(|_| 1)).sum()
}

/// `bytes` with something in its first `keep` changed: what a disk or another program can do to a file.
fn damage(t: &mut Tape, bytes: &[u8], keep: usize) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let at = t.pick(keep);
    let line = bytes[..at].iter().rposition(|b| *b == b'\n').map_or(0, |end| end + 1);
    let end = at + bytes[at..keep].iter().position(|b| *b == b'\n').unwrap();
    match t.pick(7) {
        // It ends early.
        0 => bytes.truncate(at),
        // One byte has another value.
        1 => bytes[at] ^= 1 + t.pick(255) as u8,
        // A record lost its end, and the next one follows on its line.
        2 => bytes[end - 1..=end].fill(b' '),
        // A record, or the rest of it, is blank or zero.
        3 => bytes[line..=end].fill(*t.choose(b"\n \0\r")),
        4 => bytes[at..end].fill(*t.choose(b"\n \0\r")),
        // There is something else in the middle of a record, in its place or before it.
        5 => {
            let to = t.usize_range(at, end);
            bytes[at..=to].fill_with(|| t.u8());
        }
        _ => {
            let more = [vec![t.u8()], t.bytes(12)].concat();
            bytes.splice(at..at, more);
        }
    }
    bytes
}

/// Whatever happens to the bytes that a commit covers, a restore keeps every one of them as it finds it, and it goes
/// on only when each line there is still a record. (A line has no checksum: a record with another number in it is
/// one too, and it is taken as it is. None is passed over.)
#[test]
fn a_journal_damaged_anywhere_in_its_commit_is_refused_and_keeps_every_committed_byte() {
    let dir = Scratch::new("damaged");
    let app = dir.0.join("app.tsx");
    std::fs::write(&app, CALLS).unwrap();
    let whole = dir.0.join("whole");
    run(&app, &whole, false).unwrap();
    let committed = std::fs::read(crate::shared::inst(&whole, "a/journal.jsonl")).unwrap();
    let count = records(&committed).unwrap();
    assert_eq!(count, answers().len());
    check(|t| {
        let dir = dir.0.join("copy");
        let _ = std::fs::remove_dir_all(&dir);
        copy(&whole, &dir);
        let journal = crate::shared::inst(&dir, "a/journal.jsonl");
        for rebuilt in ["checkpoint.json", "snapshot.json"] {
            let _ = std::fs::remove_file(journal.with_file_name(rebuilt));
        }
        if t.bool() {
            reopen(&dir);
        }
        let bytes = damage(t, &committed, committed.len());
        t.assume(bytes != committed);
        std::fs::write(&journal, &bytes).unwrap();
        let kept = &bytes[..committed.len().min(bytes.len())];
        for _ in 0..2 {
            let ended = run(&app, &dir, true);
            let after = std::fs::read(&journal).unwrap();
            let said = || format!("{:?}, which ends in {ended:?}", String::from_utf8_lossy(&bytes));
            assert!(after.starts_with(kept), "{}", said());
            // (A longer file can still have its lines where the commit has them.)
            let whole = kept.len() == committed.len() && records(kept) == Some(count);
            assert!(whole || ended.is_err(), "a restore goes on from {}", said());
        }
    });
}

/// A run stopped by a crash is its last commit and whatever was written after it: restored from
/// any commit, with its journal cut at any byte past that one, it ends as a run that was never
/// stopped. A journal that lost or changed what was committed keeps its bytes, refused or not.
#[test]
fn a_run_cut_at_any_byte_ends_as_if_it_had_not_been_and_a_damaged_one_is_kept() {
    let dir = Scratch::new("run");
    let app = dir.0.join("app.tsx");
    std::fs::write(&app, CALLS).unwrap();
    let whole = dir.0.join("whole");
    let want = run(&app, &whole, false).unwrap();
    assert_eq!(want["__ui"]["@seen"], J::from(answers()), "{want}");
    let commits = std::fs::read_to_string(whole.join("commit.jsonl")).unwrap();
    let commits: Vec<&str> = commits.split_inclusive('\n').collect();
    // How much of the journal each line of the log says is committed.
    let mut kept = vec![];
    for line in &commits {
        let line: J = serde_json::from_str(line).unwrap();
        let len = line["journals"]["a"][2].as_u64().map(|len| len as usize);
        kept.push(len.or(kept.last().copied()).unwrap_or(0));
    }
    // (An agent whose start was never committed is not brought back.)
    let first = kept.iter().position(|&len| len > 0).unwrap();
    check(|t| {
        let dir = dir.0.join("cut");
        let _ = std::fs::remove_dir_all(&dir);
        copy(&whole, &dir);
        let journal = crate::shared::inst(&dir, "a/journal.jsonl");
        for rebuilt in ["checkpoint.json", "snapshot.json"] {
            let _ = std::fs::remove_file(journal.with_file_name(rebuilt));
        }
        let mut bytes = std::fs::read(&journal).unwrap();
        let last = t.usize_range(first, commits.len() - 1);
        // A run without its log has what its journal has: nothing says what was committed.
        let logged = !t.one_in(4);
        let keep = if logged { kept[last] } else { 0 };
        let closed = commits[last].contains("closed");
        if logged {
            std::fs::write(dir.join("commit.jsonl"), commits[..=last].concat()).unwrap();
        } else {
            std::fs::remove_file(dir.join("commit.jsonl")).unwrap();
        }
        let damaged = logged && t.one_in(4);
        if damaged {
            let at = t.pick(keep);
            if t.bool() {
                bytes.truncate(at);
            } else {
                bytes[at] = t.u8();
            }
        } else {
            bytes.truncate(t.usize_range(keep, bytes.len()));
            if logged && !closed && t.bool() {
                bytes.extend(t.bytes(12));
            }
        }
        std::fs::write(&journal, &bytes).unwrap();
        for _ in 0..1 + t.pick(2) {
            if bytes.len() < keep {
                refuses(&app, &dir, &journal, &bytes, &short(bytes.len()));
                continue;
            }
            let (ended, asked) = run_asking(&app, &dir, true);
            // What follows the last commit may be cut off; what was committed stays as it was.
            assert!(std::fs::read(&journal).unwrap().starts_with(&bytes[..keep]));
            if !damaged {
                let answered = records(&bytes[..keep]).unwrap();
                assert!(
                    asked >= answered,
                    "answer {asked} was asked for again, of {answered} committed"
                );
                assert_eq!(
                    ended.as_ref(),
                    Ok(&want),
                    "commit {last}, {} bytes of {keep}",
                    bytes.len()
                );
            }
            // The run may have crashed before it closed its log.
            if t.bool() {
                reopen(&dir);
            }
        }
    });
}
