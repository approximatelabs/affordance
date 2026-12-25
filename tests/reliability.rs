//! Regression cases for the runtime's boundaries and reliability.
use crate::tokenizer;
use affordance::{
    View,
    emit::{Encoder, RunCache},
    runtime::{FnModel, GenReply, GenRequest, InstanceSpec, Report, Runtime, RuntimeConfig, store::Store},
};
use serde_json::{Value as J, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::channel,
    },
    time::{Duration, Instant},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "aff-reliability-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn app(&self, source: &str) -> PathBuf {
        let p = self.0.join("app.tsx");
        std::fs::write(&p, source).unwrap();
        p
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn encoder() -> Arc<Encoder> {
    Arc::new(tokenizer::encoder())
}

fn config(app: &std::path::Path) -> RuntimeConfig {
    let mut c = RuntimeConfig::new(app);
    c.workers = 1;
    c.model_threads = 1;
    c.exec_threads = 1;
    // For a run that hangs: one that works ends by itself, or is closed by its test.
    c.max_wall = Some(Duration::from_secs(30));
    // The apps are written to a temp directory and import the repository's views.
    c.library = Some(env!("CARGO_MANIFEST_DIR").into());
    c
}
fn model() -> Arc<dyn affordance::runtime::Model> {
    Arc::new(FnModel(|_: &GenRequest| Ok(GenReply::default())))
}
/// Wait until `ready` holds, looking every 5 ms, for at most 20 s.
fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < until, "not in 20 s: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// Run `rt` until `ready` holds, then close it.
fn run_until(mut rt: Runtime, what: &str, ready: impl FnMut() -> bool) -> Report {
    let control = rt.control();
    let run = std::thread::spawn(move || rt.run().unwrap());
    wait_until(what, ready);
    control.close(Duration::ZERO);
    run.join().unwrap()
}
/// The lines in an instance's journal.
fn journal_lines(run: &std::path::Path, id: &str) -> usize {
    let journal = crate::shared::find_instance(run, id).map(|d| std::fs::read(d.join("journal.jsonl")));
    journal.map_or(0, |bytes| {
        bytes.unwrap_or_default().iter().filter(|b| **b == b'\n').count()
    })
}
fn render(source: &str) -> String {
    let dir = Scratch::new();
    let app = dir.app(source);
    let enc = encoder();
    let v = View::load(&app, "Main", &enc).unwrap();
    let r = v
        .render(
            &enc,
            Default::default(),
            &mut RunCache::new(false),
            "2026-10-23T00:00:00".parse().unwrap(),
        )
        .unwrap();
    enc.tok.decode(&r.ids, false).unwrap()
}

/// "A character written as two token ids reads as itself in `textContent`." The ids of one
/// character, split across two `tokens` with empty text between them, decode together.
#[test]
fn a_character_split_across_token_runs_reads_whole_in_text_content() {
    let enc = encoder();
    let ids = enc.tok.encode("\u{1f389}", false).unwrap().get_ids().to_vec();
    assert!(ids.len() >= 2, "{ids:?}");
    let (a, b) = ids.split_at(1);
    let text = render(&format!(
        r#"export default function Main() {{ return textContent(<>{{tokens({a:?})}}{{""}}{{tokens({b:?})}}<box>{{"!"}}</box></>); }}"#
    ));
    assert_eq!(text, "\u{1f389}!");
}

#[test]
fn log_release_reads_current_state_and_commits_only_persisted_prefixes() {
    let dir = Scratch::new();
    let app = dir.app(&format!(
        r#"
import {{useLog,recordText}} from '{}/views/lib/log.tsx';
export default function Main({{denied,reverse,name}}){{
  const log=useLog(name);
  useEffect(()=>{{(async()=>{{
    log.append({{kind:'input',content:'first',id:'forged'}});
    let failed=false, boundary=null;
    try {{boundary=await log.release(100);}} catch(e) {{failed=true;}}
    if(!denied){{
      log.append({{kind:'input',content:'second'}},{{kind:'input',content:'third'}});
      await Promise.all(reverse ? [log.release(3),log.release(2)] : [log.release(2),log.release(3)]);
    }}
    const records=await log.read(0,3);
    const first=await log.get(records[0].id);
    harness.stop({{failed,boundary,records,first:recordText(first),missing:await log.get('e9007199254740991')}});
  }})();}},[]);
  return 'history';
}}
"#,
        env!("CARGO_MANIFEST_DIR")
    ));
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let run = |restore| {
        let mut rt = if restore {
            Runtime::restore(cfg.clone(), encoder(), model()).unwrap()
        } else {
            Runtime::new(cfg.clone(), encoder(), model())
        };
        if !restore {
            for (id, denied, reverse) in [
                ("saved", false, false),
                ("reversed", false, true),
                ("named", false, false),
                ("denied", true, false),
            ] {
                let mut spec = InstanceSpec::new(
                    id,
                    json!({"denied":denied,"reverse":reverse,"name":if id=="named" {"archive"} else {"log"}}),
                );
                spec.model = None;
                if denied {
                    spec.capabilities = Some(vec![]);
                }
                rt.add_instance(spec).unwrap();
            }
        }
        rt.run().unwrap()
    };
    let report = run(false);
    for agent in &report.instances {
        assert!(agent.error.is_none(), "{:?}", agent.error);
        let denied = agent.id == "denied";
        let records = if denied {
            vec!["first"]
        } else {
            vec!["first", "second", "third"]
        };
        assert_eq!(
            agent.stopped,
            Some(
                json!({"failed":denied,"boundary":if denied {J::Null} else {json!(1)}, "first":"first", "missing":null,
            "records":records.into_iter().enumerate().map(|(i,content)|json!({"kind":"input","content":content,"id":format!("{}e{i}",if agent.id=="named" {"archive:"} else {""})})).collect::<Vec<_>>()})
            )
        );
        // Exercise complete journal replay as well as the normal cache-based stop path.
        let _ =
            std::fs::remove_file(crate::shared::instance_dir(&dir.0.join("run"), &agent.id).join("checkpoint.json"));
    }
    let restored = run(true);
    for (before, after) in report.instances.iter().zip(&restored.instances) {
        assert!(after.error.is_none(), "{:?}", after.error);
        assert_eq!(after.stopped, before.stopped);
        assert_eq!(after.state, before.state);
    }
}

#[test]
fn busy_local_calls_allow_timers_inspection_close_and_shutdown() {
    const CHILD: &str = "AFFORDANCE_FAIR_WORKER_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // The scenario runs in a child with a 60 s limit: a runtime that cannot shut down would
        // otherwise hang the test.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "reliability::busy_local_calls_allow_timers_inspection_close_and_shutdown",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            status.is_some_and(|s| s.success()),
            "busy work must not prevent runtime shutdown"
        );
        return;
    }
    for close in [false, true] {
        let dir = Scratch::new();
        let app = dir.app(
            r#"
export default function Main(){
  const [n,setN]=useState(0,'n');
  useEffect(()=>{(async()=>{
    if(harness.instance==='busy'){
      for(;;){await harness.store.put({key:'same',text:'value'});setN(x=>x+1);}
    }else{
      await harness.wait({ms:0});
      const seen=await harness.inspect('busy',{select:['n']});
      await harness.machine.call({});
      harness.stop(seen.instances.busy.version);
    }
  })();},[]);
  return String(n);
}"#,
        );
        let mut cfg = config(&app);
        cfg.dir = Some(dir.0.join("run"));
        cfg.max_wall = if close { None } else { Some(Duration::from_secs(2)) };
        let mut rt = Runtime::new(cfg.clone(), encoder(), model());
        let control = rt.control();
        rt.bind_machine(
            "control",
            Arc::new(move |_: &affordance::runtime::CallContext, _: &J| {
                if close {
                    control.close(Duration::ZERO);
                }
                Ok(json!({}))
            }),
        );
        for id in ["busy", "watcher"] {
            let mut spec = InstanceSpec::new(id, json!({}));
            spec.model = None;
            if id == "watcher" {
                spec.inspect = vec!["busy".into()];
            }
            rt.add_instance(spec).unwrap();
        }
        let report = rt.run().unwrap();
        assert!(!report.complete);
        let watcher = report.instances.iter().find(|a| a.id == "watcher").unwrap();
        assert!(watcher.error.is_none(), "{:?}", watcher.error);
        assert!(watcher.stopped.as_ref().and_then(J::as_u64).is_some_and(|n| n > 0));
        if close {
            let before = report.instances.iter().find(|a| a.id == "busy").unwrap();
            // The restored run ends as soon as the busy agent's journal has grown.
            cfg.max_wall = None;
            let run = dir.0.join("run");
            let start = journal_lines(&run, "busy").max(before.journal_len);
            let mut rt = Runtime::restore(cfg, encoder(), model()).unwrap();
            rt.bind_machine(
                "control",
                Arc::new(|_: &affordance::runtime::CallContext, _: &J| Ok(json!({}))),
            );
            let restored = run_until(rt, "the busy agent goes on", || journal_lines(&run, "busy") > start);
            let after = restored.instances.iter().find(|a| a.id == "busy").unwrap();
            assert!(after.error.is_none(), "{:?}", after.error);
            assert!(
                after.journal_len > before.journal_len,
                "held work must continue after recovery"
            );
        }
    }
}

#[test]
fn child_keys_cannot_alias_persisted_instance_paths() {
    for key in [".", "..", "a/b", "a\\b"] {
        let dir = Scratch::new();
        let app=dir.app(&format!("function Kid(){{return 'child';}} export default function Main(){{return <Mount key={{{}}}><Kid/></Mount>;}}",json!(key)));
        let mut cfg = config(&app);
        cfg.dir = Some(dir.0.join("run"));
        let mut rt = Runtime::new(cfg, encoder(), model());
        rt.add_instance(InstanceSpec::new("parent", json!({}))).unwrap();
        let report = rt.run().unwrap();
        assert!(report.instances[0].error.as_deref().unwrap().contains("key"));
        let saved: J =
            serde_json::from_slice(&std::fs::read(crate::shared::inst(&dir.0, "run/parent/instance.json")).unwrap())
                .unwrap();
        assert_eq!(saved["id"], "parent");
        assert_eq!(report.instances.len(), 1);
    }
}

#[test]
fn a_remount_is_fresh_and_a_restart_restores_that_incarnation() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
function Kid({initial}) { const [n,setN]=useState(initial,'n'); useEffect(()=>{setN(initial+1)},[]); return String(n); }
export default function Main() { const [phase,setPhase]=useState(0,'phase'); useEffect(()=>{(async()=>{
 await harness.wait({ms:30});setPhase(1);await harness.wait({ms:30});setPhase(2);
})()},[]);return phase===1 ? 'off' : <Mount key="kid"><Kid initial={phase===0?10:100}/></Mount>; }
"#,
    );
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    for report in [
        rt.run().unwrap(),
        Runtime::restore(cfg, enc, model()).unwrap().run().unwrap(),
    ] {
        let kid = report.instances.iter().find(|a| a.id == "a/kid").unwrap();
        assert!(kid.error.is_none(), "{:?}", kid.error);
        assert_eq!(kid.state["__ui"]["@n"], 101);
    }
    assert!(dir.0.join("run/retired").is_dir());
}

/// A crash after a parent replaced a child (the input that did it committed) and before the old
/// child's files were set aside leaves the old files under the key. On restore the parent's replay
/// mounts the new child, and the old files, from another mount of the key, are not restored as
/// it: they go aside and the child starts anew. Its own files are restored.
#[test]
fn a_restored_child_is_not_given_the_files_of_an_earlier_mount_of_its_key() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
function Kid({initial}) { const [n,setN]=useState(initial,'n'); useEffect(()=>{setN(initial+1)},[]); return String(n); }
export default function Main() { return <Mount key="kid"><Kid initial={10}/></Mount>; }
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let first = crate::shared::instance_dir(&run, "a/kid");
    // Its own files: restored where they are.
    Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert_eq!(crate::shared::instance_dir(&run, "a/kid"), first);
    // The files of an earlier mount of the key: set aside, and the child starts anew.
    let record = first.join("instance.json");
    let mut written: J = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert!(written["mount"].is_u64(), "{written}");
    written["mount"] = json!(written["mount"].as_u64().unwrap() + 1);
    std::fs::write(&record, written.to_string()).unwrap();
    let report = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
    let kid = report.instances.iter().find(|a| a.id == "a/kid").unwrap();
    assert!(kid.error.is_none(), "{:?}", kid.error);
    assert_eq!(kid.state["__ui"]["@n"], 11);
    assert_ne!(crate::shared::instance_dir(&run, "a/kid"), first);
    assert!(run.join("retired").is_dir());
}

/// A root whose start was committed and whose `instance.json` is then lost (damaged storage) is
/// not started anew when its deployment declares it again: that would issue its committed calls
/// again under a new identity. It fails its start, saying why, and its files stay as they are.
#[test]
fn a_committed_root_whose_record_is_lost_fails_instead_of_starting_anew() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{setN(1)},[]); return String(n); }
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let files = crate::shared::instance_dir(&run, "a");
    std::fs::write(files.join("instance.json"), "{not json").unwrap();
    let mut rt = Runtime::restore(cfg, enc, model()).unwrap();
    rt.set_instances(vec![InstanceSpec::new("a", json!({}))]).unwrap();
    let report = rt.run().unwrap();
    let a = report.instances.iter().find(|i| i.id == "a").unwrap();
    assert!(
        a.error.as_deref().is_some_and(|e| e.contains("instance.json")),
        "{:?}",
        a.error
    );
    assert_eq!(
        std::fs::read_to_string(files.join("instance.json")).unwrap(),
        "{not json"
    );
}

/// "An agent restored before its first input wakes on time." A crash can leave a root whose start
/// was committed with an empty journal and no saved run clock. The logical clock continues from
/// the agent's start (time while stopped does not count), so its one-second wait fires about a
/// second after the restore: not at once, and not decades later.
#[test]
fn a_root_restored_before_its_first_input_wakes_on_time() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{(async()=>{await harness.wait({ms:1000}); setN(1);})()},[]); return String(n); }
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    cfg.max_wall = Some(Duration::from_millis(300));
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let journal = crate::shared::instance_dir(&run, "a").join("journal.jsonl");
    assert_eq!(std::fs::metadata(&journal).unwrap().len(), 0, "the wait has not fired");
    let _ = std::fs::remove_file(run.join("clock.json"));
    // Longer than the wait: time while the run is stopped must not count toward it.
    std::thread::sleep(Duration::from_millis(1_500));
    cfg.max_wall = Some(Duration::from_secs(30));
    let started = std::time::Instant::now();
    let mut rt = Runtime::restore(cfg, enc, model()).unwrap();
    rt.set_instances(vec![InstanceSpec::new("a", json!({}))]).unwrap();
    let report = rt.run().unwrap();
    let a = report.instances.iter().find(|i| i.id == "a").unwrap();
    assert_eq!(a.state["__ui"]["@n"], 1, "{:?} {}", a.error, a.state);
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(600) && waited < Duration::from_secs(20),
        "{waited:?}"
    );
}

/// "A damaged record does not move the run's clock." A start time in the far future in one
/// agent's `instance.json`, and a saved run clock in the far future, are ignored when the restored
/// run's clock is set, so a fresh agent started beside them runs.
#[test]
fn a_damaged_start_time_does_not_move_the_runs_clock() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{(async()=>{await harness.wait({ms:1000}); setN(1);})()},[]); return String(n); }
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    cfg.max_wall = Some(Duration::from_millis(300));
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let record = crate::shared::instance_dir(&run, "a").join("instance.json");
    let mut spec: serde_json::Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    spec["start_ms"] = json!(9_000_000_000_000_000i64);
    std::fs::write(&record, spec.to_string()).unwrap();
    // A saved run clock in the far future is damage too.
    std::fs::write(run.join("clock.json"), r#"{"clock_ms":9000000000000000}"#).unwrap();
    cfg.max_wall = Some(Duration::from_secs(30));
    let mut rt = Runtime::restore(cfg, enc, model()).unwrap();
    rt.set_instances(vec![InstanceSpec::new("b", json!({}))]).unwrap();
    let report = rt.run().unwrap();
    let b = report.instances.iter().find(|i| i.id == "b").unwrap();
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(b.state["__ui"]["@n"], 1);
}

/// "A strict restore refuses an app whose ad-hoc prompt changed." A reply to `model(<View/>)`
/// is replayed only into the prompt it answered, as a turn's reply is.
#[test]
fn a_strict_replay_refuses_a_changed_ad_hoc_prompt() {
    let dir = Scratch::new();
    let source = |text: &str| {
        r#"
function Ask({ t }) { return <>{t}<span label="protocol" syntax="text"/></>; }
export default function Main() { const [v,setV]=useState('','v'); useEffect(()=>{(async()=>{const o=await model(<Ask t="TEXT"/>); setV('answered');})()},[]); return v; }
"#
        .replace("TEXT", text)
    };
    let app = dir.app(&source("Summarize A."));
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    cfg.strict_replay = true;
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let first = rt.run().unwrap();
    assert_eq!(
        first.instances[0].state["__ui"]["@v"], "answered",
        "{:?}",
        first.instances[0].error
    );
    let files = crate::shared::instance_dir(&run, "a");
    let _ = std::fs::remove_file(files.join("checkpoint.json"));
    // The same app replays; one whose prompt changed is refused.
    let same = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert!(same.instances[0].error.is_none(), "{:?}", same.instances[0].error);
    let _ = std::fs::remove_file(files.join("checkpoint.json"));
    dir.app(&source("Summarize B."));
    let changed = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert!(
        changed.instances[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("diverged")),
        "{:?}",
        changed.instances[0].error
    );
    // Without strict replay it restores, and reports where it diverged.
    let _ = std::fs::remove_file(files.join("checkpoint.json"));
    cfg.strict_replay = false;
    let warned = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
    assert!(warned.instances[0].error.is_none(), "{:?}", warned.instances[0].error);
    assert!(warned.instances[0].diverged_at.is_some());
}

#[test]
fn old_model_results_cannot_resolve_a_new_childs_task() {
    let dir = Scratch::new();
    let app=dir.app(r#"
function Kid() { const [value,setValue]=useState('waiting','value'); useEffect(()=>{(async()=>{const out=await model();setValue(out.text);})()},[]);return <><span label="protocol" syntax="hermes"/>{value}</>; }
export default function Main(){const [on,setOn]=useState(true,'on');useEvent('mount',p=>setOn(p.on));return on?<Mount key="kid"><Kid/></Mount>:'off';}
"#);
    let enc = encoder();
    let output_enc = enc.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let (old_tx, old_called) = channel();
    let (new_tx, new_called) = channel();
    let (answered_tx, old_answered) = channel();
    let (new_called, old_answered) = (Mutex::new(new_called), Mutex::new(old_answered));
    let limit = Duration::from_secs(20);
    let model = Arc::new(FnModel(move |_: &GenRequest| {
        let first = count.fetch_add(1, Ordering::SeqCst) == 0;
        // The first child's call is answered after the second child has made its own, and just
        // before that one is answered.
        if first {
            let _ = old_tx.send(());
            let _ = new_called.lock().unwrap().recv_timeout(limit);
            let _ = answered_tx.send(());
        } else {
            let _ = new_tx.send(());
            let _ = old_answered.lock().unwrap().recv_timeout(limit);
        }
        Ok(GenReply {
            ids: output_enc
                .tok
                .encode(if first { "old" } else { "new" }, false)
                .unwrap()
                .get_ids()
                .to_vec(),
            ..Default::default()
        })
    }));
    let mut cfg = config(&app);
    cfg.model_threads = 2;
    let mut rt = Runtime::new(cfg, enc, model);
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let control = rt.control();
    let run = std::thread::spawn(move || rt.run().unwrap());
    old_called.recv_timeout(limit).expect("the first child calls the model");
    for on in [false, true] {
        control.post("a", "mount", json!({"on": on}), None).wait().unwrap();
    }
    let report = run.join().unwrap();
    let kid = report.instances.iter().find(|a| a.id == "a/kid").unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(kid.state["__ui"]["@value"], "new");
}

#[test]
fn state_updates_preserve_object_order_and_class_identity() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
class A { constructor(){this.x=1;} } class B { constructor(){this.x=1;} }
export default function Main(){const [o,setO]=useState({a:1,b:2},'o');const [v,setV]=useState(new A(),'v');
 const [kind,setKind]=useState(false,'kind');useEffect(()=>{setO({b:2,a:1});setV(new B());},[]);
 useEffect(()=>{setKind(v instanceof B);},[v]);return Object.keys(o).join(',');}
"#,
    );
    let mut rt = Runtime::new(config(&app), encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let report = rt.run().unwrap();
    let state = &report.instances[0].state["__ui"];
    assert_eq!(
        state["@o"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["b", "a"]
    );
    assert_eq!(state["@kind"], true);
}

#[test]
fn nullable_literal_types_accept_null_in_validation() {
    let schema: J = serde_json::from_str(&render(
        "function f({unit}:{unit:'c'|'f'|null}){} export default function Main(){return JSON.stringify(schemaOf(f));}",
    ))
    .unwrap();
    affordance::reply::validate(&schema, &json!({"unit":null})).unwrap();
}

#[test]
fn source_identity_includes_file_roles_but_is_relocation_stable() {
    let a = Scratch::new();
    let b = Scratch::new();
    let enc = encoder();
    let setup = |dir: &Scratch| {
        dir.app("import './a.tsx';import {helper} from './b.tsx';export default function Main(){return helper();}");
        std::fs::write(dir.0.join("a.tsx"), "export function helper(){return 'A';}").unwrap();
        std::fs::write(dir.0.join("b.tsx"), "export function helper(){return 'B';}").unwrap();
    };
    setup(&a);
    setup(&b);
    let first = View::load(&a.0.join("app.tsx"), "Main", &enc).unwrap().source_hash;
    assert_eq!(
        first,
        View::load(&b.0.join("app.tsx"), "Main", &enc).unwrap().source_hash
    );
    let x = std::fs::read(a.0.join("a.tsx")).unwrap();
    let y = std::fs::read(a.0.join("b.tsx")).unwrap();
    std::fs::write(a.0.join("a.tsx"), y).unwrap();
    std::fs::write(a.0.join("b.tsx"), x).unwrap();
    assert_ne!(
        first,
        View::load(&a.0.join("app.tsx"), "Main", &enc).unwrap().source_hash
    );
}

#[test]
fn store_recovers_partial_utf8_tail_and_preserves_committed_records() {
    let dir = Scratch::new();
    let store = Store::new(Some(dir.0.clone()));
    store.call("a", "store.put", &json!({"text":"saved"})).unwrap();
    let file = crate::shared::inst(&dir.0, "a/store.jsonl");
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(b"{\"key\":\"b2\",\"text\":\"\xf0\x9f")
        .unwrap();
    let recovered = Store::new(Some(dir.0.clone()));
    recovered.load("a").unwrap();
    assert_eq!(
        recovered.call("a", "store.get", &json!({"key":"b1"})).unwrap()["text"],
        "saved"
    );
    assert_eq!(
        recovered.call("a", "store.put", &json!({"text":"next"})).unwrap()["key"],
        "b2"
    );
    let again = Store::new(Some(dir.0.clone()));
    again.load("a").unwrap();
    assert_eq!(
        again.call("a", "store.get", &json!({"key":"b2"})).unwrap()["text"],
        "next"
    );
    assert!(
        std::fs::read_dir(crate::shared::instance_dir(&dir.0, "a"))
            .unwrap()
            .any(|e| { e.unwrap().file_name().to_string_lossy().starts_with("torn-store-") })
    );
}

#[test]
fn checkpoints_resume_parent_and_child_suffixes_and_keep_the_complete_history() {
    use std::io::Write;
    let dir = Scratch::new();
    let app = dir.app(
        r#"
function Child({label}) {
  const [n,setN]=useState(10,'n');useEffect(()=>setN(n=>n+1),[]);
  useEvent('bump',()=>setN(n=>n+1));return label+n;
}
export default function Main(){
  const [label,setLabel]=useState('first','label');const [runs,setRuns]=useState(0,'runs');
  const [initial]=useState(harness.env.DEMO,'initial');
  useEffect(()=>setRuns(n=>n+1),[]);
  useEvent('advance',({label})=>setLabel(label));
  return <Mount key='kid'><Child label={label}/></Mount>;
}"#,
    );
    let run = dir.0.join("run");
    let mut cfg = config(&app);
    cfg.dir = Some(run.clone());
    cfg.env.insert("DEMO".into(), "left".into());
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let first = rt.run().unwrap();
    assert!(first.instances.iter().all(|a| a.error.is_none()));
    let read = |path: &std::path::Path| -> J { serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap() };
    let append = |id: &str, name: &str, payload: J, clock: i64| {
        let input = affordance::runtime::Input::Event {
            name: name.into(),
            payload,
            id: None,
            clock_ms: clock,
        };
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(crate::shared::instance_dir(&run, id).join("journal.jsonl"))
                .unwrap(),
            "{}",
            serde_json::to_string(&input).unwrap()
        )
        .unwrap();
    };
    let checkpoint = crate::shared::inst(&run, "a/checkpoint.json");
    let child_checkpoint = crate::shared::inst(&run, "a/kid/checkpoint.json");
    assert!(checkpoint.exists() && child_checkpoint.exists());
    let clock = read(&run.join("clock.json"))["clock_ms"].as_i64().unwrap() + 10;
    append("a", "advance", json!({"label":"second"}), clock);
    append("a/kid", "bump", json!({}), clock + 1);
    let second = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert!(second.instances.iter().all(|a| a.error.is_none()), "{second:?}");
    assert_eq!(
        second.instances.iter().find(|a| a.id == "a/kid").unwrap().state["__ui"]["@n"],
        12
    );
    let saved = read(&checkpoint);
    let child_saved = read(&child_checkpoint);
    let from = saved["data"]["image"]["journaled"].as_u64().unwrap();
    let child_from = child_saved["data"]["image"]["journaled"].as_u64().unwrap();
    assert!(from > 0 && child_from > 0);
    let root_prefix = std::fs::read(crate::shared::inst(&run, "a/journal.jsonl")).unwrap();
    let child_prefix = std::fs::read(crate::shared::inst(&run, "a/kid/journal.jsonl")).unwrap();
    let clock = read(&run.join("clock.json"))["clock_ms"].as_i64().unwrap() + 10;
    append("a", "advance", json!({"label":"third"}), clock);
    append("a/kid", "bump", json!({}), clock + 1);
    let child_journal = crate::shared::inst(&run, "a/kid/journal.jsonl");
    let boundary = std::fs::metadata(&child_journal).unwrap().len();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&child_journal)
        .unwrap()
        .write_all(b"{\"input\":\"event\",\"name\":\"bad\",\"payload\":\"\xf0\x9f")
        .unwrap();
    let third = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert!(third.instances.iter().all(|a| a.error.is_none()), "{third:?}");
    let parent = third.instances.iter().find(|a| a.id == "a").unwrap();
    let child = third.instances.iter().find(|a| a.id == "a/kid").unwrap();
    assert_eq!(parent.state["__ui"]["@label"], "third");
    assert_eq!(parent.state["__ui"]["@runs"], 1);
    assert_eq!(child.state["__ui"]["@n"], 13);
    assert_eq!(child.state["label"], "third");
    for (id, from, prefix) in [("a", from, root_prefix), ("a/kid", child_from, child_prefix)] {
        let records = std::fs::read_to_string(crate::shared::instance_dir(&run, id).join("trace.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<J>(line).unwrap())
            .collect::<Vec<_>>();
        let restored = records.iter().rev().find(|v| v["t"] == "checkpoint_restore").unwrap();
        assert_eq!(restored["from_input"], from);
        assert_eq!(restored["replayed_inputs"], 1);
        assert!(
            std::fs::read(crate::shared::instance_dir(&run, id).join("journal.jsonl"))
                .unwrap()
                .starts_with(&prefix)
        );
    }
    assert!(
        crate::shared::instance_dir(&run, "a/kid")
            .join(format!("torn-journal-{boundary}.bin"))
            .exists()
    );
    // A valid edit of the same byte length must invalidate the certified prefix.
    let root_journal = crate::shared::inst(&run, "a/journal.jsonl");
    let before = std::fs::read_to_string(&root_journal).unwrap();
    let edited = before.replace("\"label\":\"third\"", "\"label\":\"other\"");
    assert_ne!(before, edited);
    assert_eq!(before.len(), edited.len());
    std::fs::write(&root_journal, edited).unwrap();
    let edited = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    let expected = edited.instances.iter().find(|a| a.id == "a").unwrap().state.clone();
    assert_eq!(expected["__ui"]["@label"], "other");
    // A broken cache is disposable; recovery still has the entire original journal.
    std::fs::write(&checkpoint, b"{broken checkpoint").unwrap();
    let restored = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert_eq!(restored.instances.iter().find(|a| a.id == "a").unwrap().state, expected);
    // Configuration changes must rerun initialization under the requested environment.
    cfg.env.insert("DEMO".into(), "right".into());
    let changed = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
    assert!(changed.instances.iter().all(|a| a.error.is_none()), "{changed:?}");
    assert_eq!(
        changed.instances.iter().find(|a| a.id == "a").unwrap().state["__ui"]["@initial"],
        "right"
    );
}

/// A deploy installs the same app in a new release directory and repoints a symlink to it, and
/// the node changes its operational settings (pools, admission, restore turns, timeouts): the
/// images stay usable. A change to what the agent computes (the app's code, its environment, the
/// binding's template) still refuses them. (A release switch alone once made every agent of four
/// fleets replay its whole journal.)
#[test]
fn checkpoints_survive_a_moved_app_and_operational_changes_but_not_semantic_ones() {
    use std::io::Write;
    let dir = Scratch::new();
    let source = "export default function Main(){const [n,setN]=useState(0,'n');const [env]=useState(harness.env.DEMO,'env');\
        useEffect(()=>setN(n=>n+1),[]);useEvent('bump',()=>setN(n=>n+1));return env+n;}";
    for release in ["one", "two"] {
        let views = dir.0.join("releases").join(release).join("views");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(views.join("app.tsx"), source).unwrap();
    }
    let current = dir.0.join("app");
    std::os::unix::fs::symlink(dir.0.join("releases/one"), &current).unwrap();
    let app = current.join("views/app.tsx");
    let run = dir.0.join("run");
    let mut cfg = config(&app);
    cfg.dir = Some(run.clone());
    cfg.env.insert("DEMO".into(), "left".into());
    let enc = encoder();
    let template = |options: J| {
        affordance::runtime::model::with_template(
            model(),
            affordance::runtime::model::ModelTemplate::new("glm53", options).unwrap(),
        )
        .unwrap()
    };
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), template(json!({"reasoning_effort":"high"})));
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    assert!(rt.run().unwrap().instances[0].error.is_none());
    assert!(crate::shared::inst(&run, "a/checkpoint.json").exists());
    let restores = || {
        std::fs::read_to_string(crate::shared::inst(&run, "a/trace.jsonl"))
            .unwrap()
            .lines()
            .filter(|l| serde_json::from_str::<J>(l).unwrap()["t"] == "checkpoint_restore")
            .count()
    };
    let mut bumps = 1;
    // One more input each time, so each restore has a suffix to replay after the image.
    let mut restore = |cfg: &RuntimeConfig, options: J| {
        let clock = serde_json::from_slice::<J>(&std::fs::read(run.join("clock.json")).unwrap()).unwrap()["clock_ms"]
            .as_i64()
            .unwrap()
            + 10;
        let input = affordance::runtime::Input::Event {
            name: "bump".into(),
            payload: json!({}),
            id: None,
            clock_ms: clock,
        };
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(crate::shared::inst(&run, "a/journal.jsonl"))
                .unwrap(),
            "{}",
            serde_json::to_string(&input).unwrap()
        )
        .unwrap();
        bumps += 1;
        let report = Runtime::restore(cfg.clone(), enc.clone(), template(options))
            .unwrap()
            .run()
            .unwrap();
        assert!(report.instances[0].error.is_none(), "{report:?}");
        assert_eq!(report.instances[0].state["__ui"]["@n"], bumps);
        report.instances[0].state["__ui"]["@env"].clone()
    };
    let before = restores();
    // The release switch (the same files under another real path) and every operational knob.
    std::fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink(dir.0.join("releases/two"), &current).unwrap();
    let mut operational = cfg.clone();
    operational.workers = 3;
    operational.model_threads = 5;
    operational.exec_threads = 7;
    operational.model_inflight = Some(2);
    operational.restore_concurrency = Some(1);
    operational.call_timeout = Duration::from_secs(17);
    operational.max_wall = Some(Duration::from_secs(6));
    restore(&operational, json!({"reasoning_effort":"high"}));
    assert_eq!(
        restores(),
        before + 1,
        "a moved app and operational settings keep the image"
    );
    // Semantic changes each refuse the image (a full replay, no restore), then image again.
    let refused = |after: usize| assert_eq!(restores(), after, "a semantic change refuses the image");
    let n = restores();
    std::fs::write(
        dir.0.join("releases/two/views/app.tsx"),
        format!("{source}\n// changed code\n"),
    )
    .unwrap();
    restore(&operational, json!({"reasoning_effort":"high"}));
    refused(n);
    restore(&operational, json!({"reasoning_effort":"high"}));
    assert_eq!(restores(), n + 1);
    restore(&operational, json!({"reasoning_effort":"low"}));
    refused(n + 1);
    let mut environment = operational.clone();
    environment.env.insert("DEMO".into(), "right".into());
    assert_eq!(restore(&environment, json!({"reasoning_effort":"low"})), "right");
    refused(n + 1);
}

#[test]
fn recovery_caches_skip_secret_environments_and_live_source_values() {
    for source_values in [false, true] {
        let dir = Scratch::new();
        let app=dir.app(if source_values {
            "import {loadModule} from 'affordance:compiler';export default function Main(){const [m]=useState(()=>loadModule(\"export default function Panel(){return 'child';}\"));return <m.default/>;}"
        } else {"export default function Main(){return 'idle';}"});
        let mut cfg = config(&app);
        let run = dir.0.join("run");
        cfg.dir = Some(run.clone());
        if !source_values {
            cfg.env.insert("SECRET".into(), "pin-0042".into());
            cfg.secrets.insert("SECRET".into());
        }
        let enc = encoder();
        let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
        rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
        let first = rt.run().unwrap();
        assert!(first.instances[0].error.is_none());
        assert!(!crate::shared::inst(&run, "a/checkpoint.json").exists());
        let second = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
        assert!(second.instances[0].error.is_none());
        assert_eq!(first.instances[0].state, second.instances[0].state);
    }
}

#[test]
fn corrupt_stores_fail_only_their_instance_and_fresh_starts_archive_them() {
    let dir = Scratch::new();
    let app=dir.app("export default function Main(){const [n,setN]=useState(0,'n');useEffect(()=>setN(n=>n+1),[]);return String(n);}");
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    let enc = encoder();
    let fresh = |cfg: RuntimeConfig| {
        let mut rt = Runtime::new(cfg, enc.clone(), model());
        for id in ["a", "b"] {
            rt.add_instance(InstanceSpec::new(id, json!({}))).unwrap();
        }
        rt.run().unwrap()
    };
    fresh(cfg.clone());
    let path = crate::shared::inst(&run, "a/store.jsonl");
    std::fs::write(&path, b"{broken record}\n").unwrap();
    let restored = Runtime::restore(cfg.clone(), enc.clone(), model())
        .unwrap()
        .run()
        .unwrap();
    assert!(
        restored
            .instances
            .iter()
            .find(|a| a.id == "a")
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("store recovery failed")
    );
    let b = restored.instances.iter().find(|a| a.id == "b").unwrap();
    assert!(b.error.is_none());
    assert_eq!(b.state["__ui"]["@n"], 1);
    assert_eq!(std::fs::read(&path).unwrap(), b"{broken record}\n");
    let restarted = fresh(cfg);
    assert!(restarted.instances.iter().all(|a| a.error.is_none()));
    assert!(!path.exists());
    assert!(run.join("retired").is_dir());
}

#[test]
fn late_messages_after_stop_do_not_force_a_checkpoint_for_every_input() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export function Halt(){useEffect(()=>harness.stop('done'),[]);return 'stopped';}
export function Sender(){const [seen,setSeen]=useState([],'seen');
  useEffect(()=>{(async()=>{for(let n=0;n<3;n++){
    await harness.send('halt',{text:'late'});
    const out=await harness.machine.call({cmd:'checkpoint'});setSeen(v=>[...v,out.inputs]);
  }})();},[]);return String(seen.length);}
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    let enc = encoder();
    let mut rt = Runtime::new(cfg, enc, model());
    let observed = run.clone();
    rt.bind_machine(
        "home",
        Arc::new(move |_: &affordance::runtime::CallContext, _: &J| {
            let image = crate::shared::find_instance(&observed, "halt")
                .ok_or("no instance halt")?
                .join("checkpoint.json");
            let image: J = serde_json::from_slice(&std::fs::read(&image).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            Ok(json!({"inputs":image["data"]["image"]["journaled"]}))
        }),
    );
    for (id, entry) in [("halt", "Halt"), ("sender", "Sender")] {
        let mut spec = InstanceSpec::new(id, json!({}));
        spec.entry = Some(entry.into());
        rt.add_instance(spec).unwrap();
    }
    let report = rt.run().unwrap();
    assert!(report.instances.iter().all(|a| a.error.is_none()), "{report:?}");
    let sender = report.instances.iter().find(|a| a.id == "sender").unwrap();
    assert_eq!(sender.state["__ui"]["@seen"], json!([0, 0, 0]));
    assert_eq!(sender.metrics.handler_errors, 0);
    let saved: J = serde_json::from_slice(
        &std::fs::read(crate::shared::instance_dir(&run, "halt").join("checkpoint.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["data"]["image"]["journaled"], 3);
}

#[test]
fn root_and_child_journals_recover_repeatedly_before_new_appends() {
    use std::io::Write;
    let dir = Scratch::new();
    let app=dir.app("function Child(){const [n,setN]=useState(0,'n');useEffect(()=>{(async()=>{while(true){await harness.wait({ms:5});setN(x=>x+1);}})();},[]);return String(n);}export default function Main(){return <Mount key='child'><Child/></Mount>;}");
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let run = dir.0.join("run");
    let enc = encoder();
    let mut first = Runtime::new(cfg.clone(), enc.clone(), model());
    first.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let first_report = run_until(first, "the child counts", || journal_lines(&run, "a/child") > 2);
    assert!(
        first_report.instances.iter().all(|a| a.error.is_none()),
        "{first_report:?}"
    );
    let child = crate::shared::inst(cfg.dir.as_ref().unwrap(), "a/child/journal.jsonl");
    let root = crate::shared::inst(cfg.dir.as_ref().unwrap(), "a/journal.jsonl");
    let mut last = first_report.instances.iter().find(|a| a.id == "a/child").unwrap().state["__ui"]["@n"]
        .as_u64()
        .unwrap();
    for attempt in 0..3 {
        let mut prefixes = vec![];
        for path in [&root, &child] {
            let prefix = std::fs::read(path).unwrap();
            prefixes.push(prefix);
            let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            f.write_all(if attempt % 2 == 0 {
                b"{\"input\":\"event\",\"name\":\"\xf0\x9f"
            } else {
                b"{\"input\":"
            })
            .unwrap();
            f.sync_all().unwrap();
        }
        let restored = Runtime::restore(cfg.clone(), enc.clone(), model()).unwrap();
        let before = journal_lines(&run, "a/child");
        let report = run_until(restored, "the child goes on", || {
            journal_lines(&run, "a/child") > before
        });
        assert!(report.instances.iter().all(|a| a.error.is_none()), "{report:?}");
        let n = report.instances.iter().find(|a| a.id == "a/child").unwrap().state["__ui"]["@n"]
            .as_u64()
            .unwrap();
        assert!(
            n > last,
            "child failed to progress after recovery {attempt}: {report:?}"
        );
        last = n;
        for (path, prefix) in [&root, &child].into_iter().zip(prefixes) {
            let bytes = std::fs::read(path).unwrap();
            assert!(bytes.starts_with(&prefix));
            for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                serde_json::from_slice::<affordance::runtime::Input>(line).unwrap();
            }
        }
    }
    let mut bytes = std::fs::read(&root).unwrap();
    bytes.extend_from_slice(b"{\"input\":\"result\"}");
    std::fs::write(&root, &bytes).unwrap();
    // A bad record is not torn: the agent's own restore refuses it, and its journal is kept.
    cfg.max_wall = Some(Duration::from_millis(100));
    let report = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
    let a = report.instances.iter().find(|a| a.id == "a").unwrap();
    assert!(
        a.error.as_deref().is_some_and(|e| e.contains("restore failed")),
        "{report:?}"
    );
    assert_eq!(std::fs::read(&root).unwrap(), bytes);
}

/// A journal record this binary cannot read (written by a newer one) fails that agent's
/// restore alone: the rest of the fleet resumes.
#[test]
fn one_unreadable_journal_does_not_stop_the_fleet() {
    use std::io::Write;
    let dir = Scratch::new();
    let app = dir.app(
        "export default function Main(){const [n,setN]=useState(0,'n');useEffect(()=>{setN(1);},[]);return String(n);}",
    );
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let enc = encoder();
    let mut first = Runtime::new(cfg.clone(), enc.clone(), model());
    for id in ["a", "b", "c"] {
        first.add_instance(InstanceSpec::new(id, json!({}))).unwrap();
    }
    assert!(first.run().unwrap().instances.iter().all(|a| a.error.is_none()));
    let journal = crate::shared::inst(&dir.0, "run/b/journal.jsonl");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(b"{\"input\":\"unknown-variant\",\"clock_ms\":1}\n")
        .unwrap();
    let bytes = std::fs::read(&journal).unwrap();
    let report = Runtime::restore(cfg, enc, model()).unwrap().run().unwrap();
    for agent in &report.instances {
        if agent.id == "b" {
            assert!(
                agent.error.as_deref().is_some_and(|e| e.contains("restore failed")),
                "{report:?}"
            );
        } else {
            assert!(agent.error.is_none(), "{report:?}");
            assert_eq!(agent.state["__ui"]["@n"], json!(1));
        }
    }
    assert_eq!(std::fs::read(&journal).unwrap(), bytes);
}

/// One runtime owns a run directory: a second one over it (a restore, or a fresh run) is refused
/// before it recovers anything, and the first runs on unaffected. The lock goes with its owner.
#[test]
fn a_second_runtime_cannot_take_a_live_run_directory() {
    let dir = Scratch::new();
    let app=dir.app("export default function Main(){const [n,setN]=useState(0,'n');useEffect(()=>{(async()=>{while(true){await harness.wait({ms:5});setN(x=>x+1);}})();},[]);return String(n);}");
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let run = dir.0.join("run");
    let enc = encoder();
    let mut first = Runtime::new(cfg.clone(), enc.clone(), model());
    first.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let control = first.control();
    let running = std::thread::spawn(move || first.run());
    wait_until("the first counts", || journal_lines(&run, "a") > 0);
    let err = Runtime::restore(cfg.clone(), enc.clone(), model())
        .err()
        .expect("a restore over a live directory must fail");
    assert!(
        err.contains("in use by another runtime") && err.contains(&cfg.dir.as_ref().unwrap().display().to_string()),
        "{err}"
    );
    let mut fresh = Runtime::new(cfg.clone(), enc.clone(), model());
    fresh.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    assert!(
        fresh
            .run()
            .err()
            .is_some_and(|e| e.contains("in use by another runtime"))
    );
    let before = journal_lines(&run, "a");
    wait_until("the first runs on", || journal_lines(&run, "a") > before);
    control.close(Duration::ZERO);
    let report = running.join().unwrap().unwrap();
    assert!(report.instances.iter().all(|a| a.error.is_none()), "{report:?}");
    let n = report.instances[0].state["__ui"]["@n"].as_u64().unwrap();
    let restored = Runtime::restore(cfg, enc, model()).unwrap();
    let before = journal_lines(&run, "a");
    let restored = run_until(restored, "the restored one goes on", || {
        journal_lines(&run, "a") > before
    });
    assert!(
        restored.instances[0].error.is_none() && restored.instances[0].state["__ui"]["@n"].as_u64().unwrap() > n,
        "{restored:?}"
    );
}

#[test]
fn inspection_grants_are_independent_of_other_api_capabilities() {
    let dir = Scratch::new();
    let app=dir.app("export default function Main(){useEffect(()=>{(async()=>{try{await harness.inspect('*');harness.stop('allowed');}catch(e){harness.stop(e.message);}})()},[]);return 'reader';}");
    let mut rt = Runtime::new(config(&app), encoder(), model());
    let mut spec = InstanceSpec::new("reader", json!({}));
    spec.inspect = vec!["*".into()];
    spec.capabilities = Some(vec!["store.*".into()]);
    rt.add_instance(spec).unwrap();
    assert_eq!(rt.run().unwrap().instances[0].stopped, Some(json!("allowed")));
}

// Counts this process's threads in `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn completed_runtimes_release_their_background_threads() {
    const CHILD: &str = "AFFORDANCE_RELIABILITY_THREAD_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "reliability::completed_runtimes_release_their_background_threads",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let threads = || std::fs::read_dir("/proc/self/task").unwrap().count();
    let before = threads();
    let enc = encoder();
    for queued in [false, true, false] {
        let dir = Scratch::new();
        let app=dir.app(if queued {"export default function Main(){useEffect(()=>{model();},[]);return <span label=\"protocol\" syntax=\"hermes\">waiting</span>;}"} else {"export default function Main(){return 'idle';}"});
        let mut cfg = config(&app);
        cfg.dir = Some(dir.0.join("run"));
        if queued {
            cfg.model_inflight = Some(0);
            cfg.max_wall = Some(Duration::from_millis(30));
        }
        let mut rt = Runtime::new(cfg, enc.clone(), model());
        rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
        rt.run().unwrap();
    }
    wait_until("the threads of the runtimes end", || threads() <= before);
}

/// A saved name is only a name: it never becomes a path (instances live under ids the runtime
/// assigned), and one that is not a valid name is refused on restore, with nothing written outside
/// the run.
#[test]
fn restore_refuses_a_saved_name_that_is_not_a_name() {
    let dir = Scratch::new();
    let app = dir.app("export default function Main(){return 'idle';}");
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let enc = encoder();
    let mut rt = Runtime::new(cfg.clone(), enc.clone(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let path = crate::shared::inst(&dir.0, "run/a/instance.json");
    let mut saved: J = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    saved["id"] = json!("..");
    std::fs::write(&path, saved.to_string()).unwrap();
    let err = Runtime::restore(cfg, enc, model())
        .err()
        .expect("an invalid saved name must fail");
    assert!(err.contains("is not a name"), "{err}");
    let mut beside: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    beside.sort();
    assert_eq!(beside, ["app.tsx", "run"], "nothing was written outside the run");
}

#[test]
fn an_inspection_cursor_refreshes_after_a_child_is_remounted() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
function Kid({initial}) { const [n]=useState(initial,'n'); return String(n); }
export default function Main() {
 const [phase,setPhase]=useState(0,'phase'); const [seen,setSeen]=useState(null,'seen');
 useEffect(()=>{(async()=>{
  // Asked again until the child, or its next incarnation, is there: a mount takes a moment.
  const look = async (since) => { for (;;) {
   const seen = await harness.inspect('a/kid',{select:['n'],since});
   const kid = seen.instances['a/kid']; if (since ? kid.changed : !kid.error) return seen;
   await harness.wait({ms:5});
  } };
  const first = await look(undefined);
  setPhase(1); await harness.wait({ms:0}); setPhase(2);
  const second = await look(first.since); setSeen(second.instances['a/kid']);
 })()},[]);
 return phase===1?'off':<Mount key="kid"><Kid initial={phase===0?1:2}/></Mount>;
}
"#,
    );
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let mut rt = Runtime::new(cfg, encoder(), model());
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.inspect = vec!["a/kid".into()];
    rt.add_instance(spec).unwrap();
    let report = rt.run().unwrap();
    let parent = report.instances.iter().find(|a| a.id == "a").unwrap();
    let seen = &parent.state["__ui"]["@seen"];
    assert_eq!(seen["version"], 0, "both incarnations have empty journals");
    assert_eq!(seen["changed"], true);
    assert_eq!(seen["changes"], json!([{"key":"n","set":2}]));
}

/// A new instance's record is made durable by the commit that registers it, not when it is
/// written. A crash before that commit can leave a directory whose record is empty: the restore
/// does not mistake it for the instance (or fail on it), and restores the real one.
#[test]
fn a_directory_left_by_a_crash_before_its_first_commit_is_not_an_instance() {
    let dir = Scratch::new();
    let app = dir.app(
        "export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{setN(1)},[]); return String(n); }",
    );
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let mut rt = Runtime::new(cfg.clone(), encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let first = rt.run().unwrap();
    assert!(first.instances[0].error.is_none(), "{:?}", first.instances[0].error);
    // What a power loss before a new instance's first commit can leave: its directory, its
    // record empty, a journal line nothing committed.
    let left = dir.0.join("run/instances/0190aaaa-0000-7000-8000-00000000dead");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("instance.json"), "").unwrap();
    std::fs::write(left.join("journal.jsonl"), "{\"input\":\"tick\",\"clock_ms\":1}\n").unwrap();
    let restored = Runtime::restore(cfg, encoder(), model()).unwrap().run().unwrap();
    assert_eq!(restored.instances.len(), 1);
    let a = &restored.instances[0];
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(a.state["__ui"]["@n"], 1);
}

/// A fresh mount over a child retires the child's whole tree, which moves its files. Files the
/// child wrote since the last commit (its store records, the records and journals of children it
/// started) are synced by the commit by path: the remount waits for everything written so far, so
/// the commit never opens a file that has moved (that failed the whole run with "No such file or
/// directory").
#[test]
fn a_remount_right_after_its_tree_grew_does_not_fail_the_run() {
    // (From a review: the child keeps writing to its store, each put after some work, so a put
    // is in flight when the remount lands.)
    let source = r#"
function Kid() {
  useEffect(() => {
    const step = () => {
      let s = 0; for (let i = 0; i < 100000; i++) { s += i % 7; }
      harness.store.put({text: 'note ' + s}).then(step);
    };
    harness.wait({ms: 5}).then(() => { step(); step(); });
  }, []);
  return "kid";
}
export default function Main() {
  const [phase, setPhase] = useState(0, "phase");
  useEffect(() => { (async () => {
    await harness.wait({ms: 40}); setPhase(1);
    await harness.wait({ms: 1}); setPhase(2);
    await harness.wait({ms: 150}); harness.stop({done: true});
  })(); }, []);
  return phase === 1 ? "off" : <Mount key="kid"><Kid/></Mount>;
}"#;
    for _ in 0..10 {
        let dir = Scratch::new();
        let app = dir.app(source);
        let mut cfg = config(&app);
        cfg.dir = Some(dir.0.join("run"));
        let mut rt = Runtime::new(cfg, encoder(), model());
        rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
        let report = rt.run().unwrap();
        for i in &report.instances {
            assert!(i.error.is_none(), "{}: {:?}", i.id, i.error);
        }
        let a = report.instances.iter().find(|i| i.id == "a").unwrap();
        assert_eq!(a.stopped, Some(json!({"done": true})));
    }
}

/// An instance whose start the commit log never named did nothing committed, and its record
/// may never have reached the disk: a restore starts it anew (its old directory set aside) rather
/// than restoring it.
#[test]
fn an_instance_whose_start_was_never_committed_starts_anew() {
    let dir = Scratch::new();
    let app = dir.app(
        "export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{setN(k=>k+1)},[]); return String(n); }",
    );
    let mut cfg = config(&app);
    cfg.dir = Some(dir.0.join("run"));
    let mut rt = Runtime::new(cfg.clone(), encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    assert!(rt.run().unwrap().instances[0].error.is_none());
    let before = crate::shared::instance_dir(&dir.0.join("run"), "a");
    // As if the process died before the commit that would have named it.
    std::fs::write(
        dir.0.join("run/commit.jsonl"),
        "{\"epoch\":0,\"journals\":{},\"stores\":{}}\n",
    )
    .unwrap();
    let mut rt = Runtime::restore(cfg, encoder(), model()).unwrap();
    // Not restored: added again from the deployment, as `affordance run` adds missing roots.
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let report = rt.run().unwrap();
    let a = report.instances.iter().find(|i| i.id == "a").unwrap();
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(a.state["__ui"]["@n"], 1, "started anew, its effect run once");
    let after = crate::shared::instance_dir(&dir.0.join("run"), "a");
    assert_ne!(before, after, "a new directory");
    assert!(!before.exists(), "the old one set aside");
}

/// "Restoring an empty directory says there is no run there, and a new run can still start in
/// it." The refused restore leaves nothing behind that the next start reads as an old run.
#[test]
fn restoring_an_empty_directory_leaves_it_ready_for_a_new_run() {
    let dir = Scratch::new();
    let app = dir.app("export default function Main() { return 'hi'; }");
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    std::fs::create_dir_all(&run).unwrap();
    cfg.dir = Some(run.clone());
    let err = Runtime::restore(cfg.clone(), encoder(), model()).err().unwrap();
    assert!(err.contains("no run here to restore"), "{err}");
    assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
    let mut rt = Runtime::new(cfg, encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let report = rt.run().unwrap();
    assert!(report.instances[0].error.is_none(), "{:?}", report.instances[0].error);
}

/// "An agent that is unmounted lets go of its files." A child writes to its store and is then
/// unmounted while its parent keeps running: the child's store file is closed then, not when the
/// run ends (a fleet that replaces children would otherwise run out of descriptors).
#[test]
#[cfg(target_os = "linux")]
fn an_unmounted_child_closes_its_store_file() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
function Kid() { useEffect(()=>{(async()=>{ await harness.store.put({text: 'kept'}); })()},[]); return 'kid'; }
export default function Main() {
  const [on,setOn]=useState(true,'on');
  useEvent('unmount',()=>setOn(false));
  return on ? <Mount key="kid"><Kid/></Mount> : 'off';
}
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    cfg.serve = true;
    let mut rt = Runtime::new(cfg, encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let control = rt.control();
    let running = std::thread::spawn(move || rt.run().unwrap());
    let open = || {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .flatten()
            .filter_map(|e| std::fs::read_link(e.path()).ok())
            .filter(|p| p.starts_with(&run) && p.ends_with("store.jsonl"))
            .count()
    };
    wait_until("the child's store file is open", || open() > 0);
    control.post("a", "unmount", json!({}), None).wait().unwrap();
    wait_until("the unmounted child's store file is closed", || open() == 0);
    control.close(Duration::ZERO);
    running.join().unwrap();
}

/// "Agents holding the same large text map it once." Twenty agents on one worker each keep the
/// same 200 kB string in state, which the runtime keeps as one blob file: the process maps that
/// file once for the worker, not once per agent (a kernel allows a process only so many maps).
#[test]
#[cfg(target_os = "linux")]
fn agents_on_a_worker_share_one_map_of_a_blob() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export default function Main() {
  const [s,setS]=useState('','s');
  useEffect(()=>{(async()=>{ setS('a quiet line of text, '.repeat(9000)); await harness.machine.call({}); })()},[]);
  return String(s.length);
}
"#,
    );
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    cfg.workers = 1;
    cfg.serve = true;
    let mut rt = Runtime::new(cfg, encoder(), model());
    let holding = Arc::new(AtomicUsize::new(0));
    let holds = holding.clone();
    rt.bind_machine(
        "holds",
        Arc::new(move |_: &affordance::runtime::CallContext, _: &J| {
            holds.fetch_add(1, Ordering::SeqCst);
            Ok(J::Null)
        }),
    );
    for i in 0..20 {
        rt.add_instance(InstanceSpec::new(&format!("a{i}"), json!({}))).unwrap();
    }
    let control = rt.control();
    let running = std::thread::spawn(move || rt.run().unwrap());
    let blobs = run.join("blobs").display().to_string();
    let mut most = 0;
    wait_until("every agent holds the text, and the process maps it", || {
        let all = holding.load(Ordering::SeqCst) == 20;
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let now = maps.lines().filter(|l| l.contains(&blobs)).count();
        most = most.max(now);
        all && now > 0
    });
    control.close(Duration::ZERO);
    let report = running.join().unwrap();
    assert!(
        report
            .instances
            .iter()
            .all(|i| i.error.is_none() && i.state["__ui"]["@s"].as_str().is_some_and(|s| s.len() > 100_000))
    );
    assert!(most <= 2, "{most} maps of one blob for 20 agents on one worker");
}

/// "A child whose record is lost is not started again from nothing." A child that ran a machine
/// call loses its `instance.json`; on restore its parent mounts it again, and it fails, saying
/// why, instead of starting anew and running the call a second time. A child replaced by a fresh
/// mount whose start a crash left uncommitted is no loss: the commit log still names the old
/// incarnation, whose record is set aside under `retired/`, and the new one starts.
#[test]
fn a_committed_child_whose_record_is_lost_fails_instead_of_starting_anew() {
    let dir = Scratch::new();
    let app = dir.app(
        r#"
export function Kid(){const [r,setR]=useState(null,'r');useEffect(()=>{(async()=>{const o=await harness.machine.call({});setR(o.n);})()},[]);return 'kid';}
export function Calm(){return 'calm';}
export default function Main({replace}){const [g,setG]=useState(0,'g');
  useEffect(()=>{if(replace && g===0) harness.wait({ms:100}).then(()=>setG(1));},[g]);
  return g===0 ? <Mount key="kid" machine="home"><Kid/></Mount> : <Mount key="kid" machine="home"><Calm/></Mount>;}
"#,
    );
    for replace in [false, true] {
        let run = dir.0.join(format!("run-{replace}"));
        let mut cfg = config(&app);
        cfg.dir = Some(run.clone());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let start = |restore: bool| {
            let mut rt = if restore {
                Runtime::restore(cfg.clone(), encoder(), model()).unwrap()
            } else {
                Runtime::new(cfg.clone(), encoder(), model())
            };
            let seen = calls.clone();
            rt.bind_machine(
                "home",
                Arc::new(move |_: &affordance::runtime::CallContext, _: &J| {
                    Ok(json!({"n": seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1}))
                }),
            );
            if !restore {
                rt.add_instance(InstanceSpec::new("p", json!({"replace": replace})))
                    .unwrap();
            }
            rt.run().unwrap()
        };
        let first = start(false);
        assert!(first.instances.iter().all(|i| i.error.is_none()), "{first:?}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let kid = crate::shared::instance_dir(&run, "p/kid");
        if replace {
            // A crash after the old child was set aside and before the new one's start was
            // committed: the log names the old incarnation, and the new one has no files yet.
            let old = std::fs::read_dir(run.join("retired"))
                .unwrap()
                .flatten()
                .find_map(|e| {
                    let v: J = serde_json::from_slice(&std::fs::read(e.path().join("instance.json")).ok()?).ok()?;
                    (v["id"] == "p/kid").then(|| (v["incarnation"].clone(), e.path()))
                })
                .expect("the replaced child is set aside");
            let len = std::fs::metadata(old.1.join("journal.jsonl")).unwrap().len();
            let log: Vec<String> = std::fs::read_to_string(run.join("commit.jsonl"))
                .unwrap()
                .lines()
                .map(|line| {
                    let mut v: J = serde_json::from_str(line).unwrap();
                    if v["journals"].get("p/kid").is_some() {
                        v["journals"]["p/kid"] = json!([old.0, 0, len]);
                    }
                    if v["stores"].get("p/kid").is_some() {
                        v["stores"].as_object_mut().unwrap().remove("p/kid");
                    }
                    v.to_string()
                })
                .collect();
            std::fs::write(run.join("commit.jsonl"), log.join("\n") + "\n").unwrap();
            // Its files not yet made, or only its record's first write (its name, no incarnation).
            let saved = dir.0.join(format!("saved-{replace}"));
            copy_tree(&run, &saved);
            std::fs::remove_dir_all(&kid).unwrap();
            let report = start(true);
            assert!(report.instances.iter().all(|i| i.error.is_none()), "{report:?}");
            assert!(report.instances.iter().any(|i| i.id == "p/kid"));
            std::fs::remove_dir_all(&run).unwrap();
            copy_tree(&saved, &run);
            std::fs::write(kid.join("instance.json"), json!({"id": "p/kid"}).to_string()).unwrap();
            let report = start(true);
            assert!(report.instances.iter().all(|i| i.error.is_none()), "{report:?}");
            continue;
        }
        std::fs::remove_file(kid.join("instance.json")).unwrap();
        let report = start(true);
        let k = report.instances.iter().find(|i| i.id == "p/kid").unwrap();
        assert!(
            k.error.as_deref().is_some_and(|e| e.contains("instance.json")),
            "{:?}",
            k.error
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "the call ran again");
        assert!(kid.join("journal.jsonl").exists(), "its files are left as they are");
    }
}

/// "A damaged record is not a fresh start." A committed root whose `instance.json` still names it
/// but no longer its incarnation fails its restore, saying why, instead of starting anew.
#[test]
fn a_committed_root_whose_record_lost_its_incarnation_fails_instead_of_starting_anew() {
    let dir = Scratch::new();
    let app = dir.app("export default function Main() { const [n,setN]=useState(0,'n'); useEffect(()=>{setN(1)},[]); return String(n); }");
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    cfg.dir = Some(run.clone());
    let mut rt = Runtime::new(cfg.clone(), encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    rt.run().unwrap();
    let record = crate::shared::instance_dir(&run, "a").join("instance.json");
    std::fs::write(&record, json!({"id": "a"}).to_string()).unwrap();
    let snapshot = record.with_file_name("snapshot.json");
    let before = std::fs::read_to_string(&snapshot).unwrap();
    let mut rt = Runtime::restore(cfg, encoder(), model()).unwrap();
    rt.set_instances(vec![InstanceSpec::new("a", json!({}))]).unwrap();
    let report = rt.run().unwrap();
    let a = report.instances.iter().find(|i| i.id == "a").unwrap();
    assert!(
        a.error.as_deref().is_some_and(|e| e.contains("instance.json")),
        "{:?}",
        a.error
    );
    // Its files stay where they are, for its owner to repair, its snapshot too.
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        json!({"id": "a"}).to_string()
    );
    assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), before);
}

/// "A run killed between taking its directory's lock and writing its stamp leaves a directory
/// a new run can use." A directory holding only the lock file holds no run: a restore says so,
/// and a new run starts there.
#[test]
fn a_directory_holding_only_a_lock_is_empty() {
    let dir = Scratch::new();
    let app = dir.app("export default function Main() { return 'hi'; }");
    let mut cfg = config(&app);
    let run = dir.0.join("run");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("runtime.lock"), "").unwrap();
    cfg.dir = Some(run.clone());
    let err = Runtime::restore(cfg.clone(), encoder(), model()).err().unwrap();
    assert!(err.contains("no run here to restore"), "{err}");
    let mut rt = Runtime::new(cfg, encoder(), model());
    rt.add_instance(InstanceSpec::new("a", json!({}))).unwrap();
    let report = rt.run().unwrap();
    assert!(report.instances[0].error.is_none(), "{:?}", report.instances[0].error);
}

/// A copy of the directory `from` at `to`.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// "A run set aside keeps its own retired instances." Starting over (`--fresh`) moves the run,
/// with the records of the instances it replaced, under one `retired/<time>/`: restored from
/// there, it can tell a replaced child from a lost one. Runs set aside before stay where they are.
#[test]
fn a_run_set_aside_keeps_its_retired_instances() {
    let dir = Scratch::new();
    let run = dir.0.join("run");
    std::fs::create_dir_all(run.join("retired/old-kid")).unwrap();
    std::fs::write(
        run.join("retired/old-kid/instance.json"),
        r#"{"id":"p/kid","incarnation":7}"#,
    )
    .unwrap();
    std::fs::create_dir_all(run.join("retired/20260101T000000.000Z/instances")).unwrap();
    std::fs::write(
        run.join("run.json"),
        format!("{{\"contract\":{}}}", affordance::runtime::host::CONTRACT_VERSION),
    )
    .unwrap();
    affordance::runtime::layout::set_aside(&run).unwrap();
    let saved: Vec<_> = std::fs::read_dir(run.join("retired"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(saved.len(), 2, "{saved:?}");
    let new = saved.iter().find(|n| !n.starts_with("2026010")).unwrap();
    assert!(
        run.join("retired")
            .join(new)
            .join("retired/old-kid/instance.json")
            .exists()
    );
    assert!(run.join("retired").join(new).join("run.json").exists());
}
