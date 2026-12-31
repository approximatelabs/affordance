//! `AbortController`: a model call stopped by its signal keeps what it generated; a machine call or
//! `fetch` rejects with `AbortError`; the journal decides a race; replay and restore agree.
use crate::tokenizer;
use affordance::{
    View,
    effects::Outcome,
    runtime::{Command, Input, Instance, InstanceConfig},
};
use serde_json::{Value as J, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

const APP: &str = r#"
import {GLM53App} from '@ROOT@/views/template_apps/glm53.tsx';
import {TurnStrategy} from '@ROOT@/views/strategies/turn_strategy.tsx';
function Ask(){
  return <GLM53App><TurnStrategy strategy='unrolled' log={[{kind:'input',content:'Say something long.'}]}/></GLM53App>;
}
export default function Main(){
  const [out,setOut]=useState(null,'out');
  const [turn,setTurn]=useRef(null,'turn');
  useEvent('ask',async()=>{
    const c=new AbortController();
    setTurn(c);
    const o=await model(<Ask/>,{signal:c.signal});
    setOut({text:o.text,aborted:!!o.aborted,cut_off:o.cut_off,signal:c.signal.aborted});
  });
  useEvent('page',async()=>{
    const c=new AbortController();
    setTurn(c);
    const o=await model({signal:c.signal});
    setOut({text:o.text,aborted:!!o.aborted,calls:o.calls.length});
  });
  useEvent('call',async()=>{
    const c=new AbortController();
    setTurn(c);
    try{await harness.machine.get('http').call({path:'/slow'},{signal:c.signal});setOut('answered');}
    catch(e){setOut([e.name,c.signal.aborted]);}
  });
  useEvent('piped',async()=>{
    const o=await model(<Ask/>,{pipe:{machine:'sink',call:{},text:'[\uE000]'}});
    await harness.machine.get('sink').call({after:true});
    setOut({text:o.text});
  });
  useEvent('stop',()=>{turn().abort();});
  useEvent('early',async()=>{
    const c=new AbortController();
    c.abort('enough');
    const seen=[c.signal.aborted,c.signal.reason];
    try{c.signal.throwIfAborted();}catch(e){seen.push(e);}
    try{await model(<Ask/>,{signal:c.signal});}catch(e){seen.push(e.name);}
    try{await fetch('https://example.com/',{signal:AbortSignal.abort()});}catch(e){seen.push(e.name);}
    const fresh=new AbortController();
    seen.push(fresh.signal.aborted,fresh.signal.reason===undefined);
    fresh.abort();
    seen.push(fresh.signal.reason.name);
    setOut(seen);
  });
  useEvent('listeners',()=>{
    const c=new AbortController();
    const log=[];
    const f1=function(ev){
      log.push(['f1',ev.type,ev.target===c.signal,this===c.signal,c.signal.aborted,c.signal.reason]);
      c.signal.removeEventListener('abort',f2);
    };
    const f2=()=>{log.push(['f2']);};
    const f3=(ev)=>{log.push(['f3',ev.type]);};
    c.signal.addEventListener('abort',f1);
    c.signal.addEventListener('abort',f1); // duplicate ignored
    c.signal.addEventListener('abort',f2);
    c.signal.addEventListener('abort',f3,{once:true});
    const gate=new AbortController();
    const f4=()=>{log.push(['f4']);};
    c.signal.addEventListener('abort',f4,{signal:gate.signal});
    gate.abort();
    c.abort('boom');
    // Adding after abort is a no-op.
    c.signal.addEventListener('abort',()=>{log.push(['late']);});
    setOut(log);
  });
  useEvent('any_test',async()=>{
    const a=new AbortController();
    const b=new AbortController();
    const both=AbortSignal.any([a.signal,b.signal]);
    const events=[];
    both.addEventListener('abort',()=>{events.push(both.reason);});
    setTurn(a);
    // Already-aborted input aborts composite immediately with the first aborted reason.
    const pre=AbortSignal.any([AbortSignal.abort('first'),AbortSignal.abort('second')]);
    try{
      await harness.machine.get('http').call({path:'/slow'},{signal:both});
      setOut('answered');
    }catch(e){
      setOut({err:e.name,reason:both.reason,events,pre:pre.reason,b_aborted:b.signal.aborted});
    }
  });
  useEvent('timeout_model',async()=>{
    const outer=new AbortController();
    setTurn(outer);
    const t=AbortSignal.timeout(500);
    const sig=AbortSignal.any([outer.signal,t]);
    const o=await model(<Ask/>,{signal:sig});
    setOut({text:o.text,aborted:!!o.aborted,sig_aborted:sig.aborted,reason:sig.reason?sig.reason.name:null});
  });
  useEvent('timeout_call',async()=>{
    const t=AbortSignal.timeout(250);
    try{
      await harness.machine.get('http').call({path:'/slow'},{signal:t});
      setOut('answered');
    }catch(e){
      setOut({err:e.name,reason:t.reason?t.reason.name:null});
    }
  });
  useEvent('timeout_listener',()=>{
    const t=AbortSignal.timeout(100);
    t.addEventListener('abort',(ev)=>{
      setOut({fired:true,type:ev.type,reason:ev.target.reason.name});
    });
  });
  return <GLM53App><TurnStrategy strategy='unrolled' log={[]}/></GLM53App>;
}"#;

struct Rig {
    config: InstanceConfig,
    agent: Instance,
    view: View,
    enc: affordance::emit::Encoder,
    clock: i64,
    journal: Vec<Input>,
}

impl Rig {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aff-abort-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.tsx");
        std::fs::write(&path, APP.replace("@ROOT@", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let enc = tokenizer::encoder();
        let view = View::load(&path, "Main", &enc).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let config = InstanceConfig {
            context: None,
            retry: Default::default(),
            template: None,
            id: "a".into(),
            props: json!({}),
            env: BTreeMap::new(),
            max_new: 100,
            max_turns: None,
            max_prompt: None,
            start_ms: 0,
            seed: 7,
            machines: vec!["http".into()],
            model: Some("default".into()),
        };
        let mut agent = Instance::new(config.clone()).unwrap();
        // The page's own first turn is not this test's: the app has no loop.
        agent.start(&view, &enc).unwrap();
        Self {
            config,
            agent,
            view,
            enc,
            clock: 0,
            journal: vec![],
        }
    }
    fn input(&mut self, input: Input) -> Vec<Command> {
        self.clock = input.clock_ms();
        self.journal.push(input.clone());
        let out = self.agent.handle(&self.view, &self.enc, input).unwrap();
        for t in self.agent.take_trace() {
            assert_ne!(t["t"], "handler_error", "{t}");
        }
        out
    }
    fn event(&mut self, name: &str) -> Vec<Command> {
        self.clock += 1;
        self.input(Input::Event {
            name: name.into(),
            payload: json!({}),
            id: None,
            clock_ms: self.clock,
        })
    }
    fn reply(&mut self, task: u64, text: &str, stop: bool, aborted: bool) -> Vec<Command> {
        let mut ids = self.enc.tok.encode(text, false).unwrap().get_ids().to_vec();
        if stop {
            ids.push(self.enc.token_id("<|user|>").unwrap());
        }
        self.clock += 1;
        self.input(Input::Reply {
            server: None,
            task,
            ids,
            cut_off: false,
            clock_ms: self.clock,
            prompt: None,
            aborted,
            in_think: None,
            publisher: None,
        })
    }
    fn out(&self) -> J {
        self.agent.state()["__ui"]["@out"].clone()
    }
    fn restored(&self) -> (Instance, Vec<Command>) {
        Instance::restore(self.config.clone(), self.journal.clone(), &self.view, &self.enc).unwrap()
    }
}

fn generate(commands: &[Command]) -> (u64, bool) {
    commands
        .iter()
        .find_map(|c| match c {
            Command::Generate { task, opts, .. } => Some((*task, opts.abortable)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no model call in {commands:?}"))
}

#[test]
fn an_aborted_model_call_resolves_with_what_it_generated() {
    let mut rig = Rig::new();
    let (task, abortable) = generate(&rig.event("ask"));
    assert!(abortable, "a call with a signal streams, so it can be stopped");
    assert_eq!(rig.event("stop"), vec![Command::Abort { task }]);
    assert!(rig.reply(task, "</think>Once upon a", false, true).is_empty());
    assert_eq!(
        rig.out(),
        json!({"text": "Once upon a", "aborted": true, "cut_off": true, "signal": true})
    );
    // Replay reads the same journal to the same state.
    let (restored, outstanding) = rig.restored();
    assert_eq!(restored.state(), rig.agent.state());
    assert!(outstanding.is_empty());
}

#[test]
fn an_aborted_page_call_keeps_its_text_and_makes_no_call() {
    let mut rig = Rig::new();
    let (task, _) = generate(&rig.event("page"));
    assert_eq!(rig.event("stop"), vec![Command::Abort { task }]);
    rig.reply(
        task,
        "</think>Let me check.<tool_call>shell<arg_key>cmd</arg_key>",
        false,
        true,
    );
    assert_eq!(rig.out()["aborted"], true);
    assert_eq!(rig.out()["calls"], 0);
    assert!(rig.out()["text"].as_str().unwrap().starts_with("Let me check."));
}

#[test]
fn a_reply_that_wins_the_race_is_whole() {
    let mut rig = Rig::new();
    let (task, _) = generate(&rig.event("ask"));
    rig.event("stop");
    // The whole reply was on its way when the abort reached the model: the journal says so.
    rig.reply(task, "</think>Done.", true, false);
    assert_eq!(
        rig.out(),
        json!({"text": "Done.", "aborted": false, "cut_off": false, "signal": true})
    );
}

#[test]
fn an_aborted_call_is_stopped_again_on_restore_not_reissued_whole() {
    let mut rig = Rig::new();
    let (task, _) = generate(&rig.event("ask"));
    rig.event("stop");
    // A crash before the reply: the restored agent asks for the call and its stop together.
    let (mut restored, outstanding) = rig.restored();
    let at = |c: &Command| outstanding.iter().position(|o| o == c);
    let issued = outstanding
        .iter()
        .position(|c| matches!(c, Command::Generate { task: t, .. } if *t == task))
        .unwrap();
    assert!(at(&Command::Abort { task }).unwrap() > issued, "{outstanding:?}");
    // The host answers it at once with nothing generated.
    let reply = Input::Reply {
        server: None,
        task,
        ids: vec![],
        cut_off: false,
        clock_ms: rig.clock + 1,
        prompt: None,
        aborted: true,
        in_think: None,
        publisher: None,
    };
    restored.handle(&rig.view, &rig.enc, reply).unwrap();
    assert_eq!(restored.state()["__ui"]["@out"]["aborted"], true);
    assert_eq!(restored.state()["__ui"]["@out"]["text"], "");
}

#[test]
fn an_aborted_model_call_that_fails_ends_as_stopped_not_retried() {
    let mut rig = Rig::new();
    let (task, _) = generate(&rig.event("ask"));
    rig.event("stop");
    rig.clock += 1;
    let commands = rig.input(Input::ModelError {
        task,
        error: "HTTP 503".into(),
        kind: affordance::runtime::model::FailureKind::Interrupted,
        retry_after_ms: None,
        evidence: None,
        clock_ms: rig.clock,
    });
    assert!(
        !commands.iter().any(|c| matches!(c, Command::Timer { .. })),
        "{commands:?}"
    );
    assert_eq!(rig.out()["aborted"], true);
}

#[test]
fn an_aborted_machine_call_is_cancelled_and_rejects() {
    let mut rig = Rig::new();
    let commands = rig.event("call");
    let task = commands
        .iter()
        .find_map(|c| match c {
            Command::Call { task, .. } => Some(*task),
            _ => None,
        })
        .unwrap();
    assert_eq!(rig.event("stop"), vec![Command::Cancel { task }]);
    assert_eq!(rig.out(), json!(["AbortError", true]));
    // Its late result changes nothing.
    rig.clock += 1;
    rig.input(Input::Result {
        task,
        outcome: Outcome::Ok(json!({"status": 200})),
        clock_ms: rig.clock,
    });
    assert_eq!(rig.out(), json!(["AbortError", true]));
    assert_eq!(rig.restored().0.state(), rig.agent.state());
}

#[test]
fn an_already_aborted_signal_rejects_at_once_and_issues_nothing() {
    let mut rig = Rig::new();
    let commands = rig.event("early");
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::Generate { .. } | Command::Call { .. })),
        "{commands:?}"
    );
    assert_eq!(
        rig.out(),
        json!([
            true,
            "enough",
            "enough",
            "AbortError",
            "AbortError",
            false,
            true,
            "AbortError"
        ])
    );
    assert_eq!(rig.restored().0.state(), rig.agent.state());
}

/// A model that streams one token every 10 ms, for up to ten seconds, and stops when told. After
/// five tokens it posts the user's Escape (the event `stop`) to the agent.
struct Streaming {
    opener: Vec<u32>,
    word: u32,
    control: std::sync::Mutex<Option<affordance::runtime::Control>>,
}
impl affordance::runtime::Model for Streaming {
    fn generate(
        &self,
        _: &affordance::runtime::GenRequest,
    ) -> Result<affordance::runtime::GenReply, affordance::runtime::model::ModelError> {
        panic!("a call with a signal streams")
    }
    fn generate_stream(
        &self,
        req: &affordance::runtime::GenRequest,
        on_tokens: &mut dyn FnMut(affordance::runtime::Delta<'_>) -> bool,
    ) -> Result<affordance::runtime::GenReply, affordance::runtime::model::ModelError> {
        let mut ids = self.opener.clone();
        on_tokens(affordance::runtime::Delta::Ids(&self.opener));
        for n in 0..1000 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            ids.push(self.word);
            if !on_tokens(affordance::runtime::Delta::Ids(&[self.word])) {
                break;
            }
            if n == 4 {
                let control = self.control.lock().unwrap();
                drop(control.as_ref().unwrap().post(&req.client, "stop", json!({}), None));
            }
        }
        Ok(affordance::runtime::GenReply {
            ids,
            ..Default::default()
        })
    }
}

#[test]
fn escape_stops_a_streaming_reply_and_the_journal_keeps_it() {
    use affordance::runtime::{InstanceSpec, Runtime, RuntimeConfig};
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("aff-abort-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(&app, APP.replace("@ROOT@", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let enc = Arc::new(tokenizer::encoder());
    let word = enc.tok.encode("a", false).unwrap().get_ids()[0];
    let model = Arc::new(Streaming {
        opener: enc.tok.encode("</think>", false).unwrap().get_ids().to_vec(),
        word,
        control: Default::default(),
    });
    let mut cfg = RuntimeConfig::new(app.clone());
    cfg.dir = Some(dir.join("run"));
    cfg.library = Some(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/views")));
    cfg.max_wall = Some(std::time::Duration::from_secs(30));
    let mut rt = Runtime::new(cfg, enc, model.clone());
    let control = rt.control();
    *model.control.lock().unwrap() = Some(control.clone());
    drop(control.post("a", "ask", json!({}), None));
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.machines = Some(vec![]);
    rt.add_instance(spec).unwrap();
    let report = rt.run().unwrap();
    let a = &report.instances[0];
    assert_eq!(a.error, None);
    let out = &a.state["__ui"]["@out"];
    assert_eq!(out["aborted"], true, "{out}");
    assert_eq!(out["signal"], true);
    let text = out["text"].as_str().unwrap();
    let words = text.matches('a').count();
    assert!((5..50).contains(&words), "stopped soon after the Escape: {text:?}");
    let journal = std::fs::read_to_string(crate::shared::inst(&dir, "run/a/journal.jsonl")).unwrap();
    assert!(journal.contains(r#""aborted":true"#), "{journal}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native model that streams its reply's ids in five quick pieces.
struct QuickIds {
    pieces: Vec<Vec<u32>>,
    took: std::sync::Mutex<Option<std::time::Duration>>,
}
impl affordance::runtime::Model for QuickIds {
    fn generate(
        &self,
        _: &affordance::runtime::GenRequest,
    ) -> Result<affordance::runtime::GenReply, affordance::runtime::model::ModelError> {
        panic!("a piped call streams")
    }
    fn generate_stream(
        &self,
        _: &affordance::runtime::GenRequest,
        on_tokens: &mut dyn FnMut(affordance::runtime::Delta<'_>) -> bool,
    ) -> Result<affordance::runtime::GenReply, affordance::runtime::model::ModelError> {
        let started = std::time::Instant::now();
        let mut ids = vec![];
        for piece in &self.pieces {
            ids.extend_from_slice(piece);
            on_tokens(affordance::runtime::Delta::Ids(piece));
        }
        *self.took.lock().unwrap() = Some(started.elapsed());
        Ok(affordance::runtime::GenReply {
            ids,
            ..Default::default()
        })
    }
}

/// "A native model's reply is piped as text, a slow sink never holds the model call, and what the
/// app writes after the reply comes after it." The sink takes 150 ms a piece; the model streams
/// five pieces at once and is done long before the sink; the app's own write after `model()`
/// resolves reaches the sink after every piece.
#[test]
fn a_native_reply_is_piped_without_waiting_on_a_slow_sink() {
    use affordance::runtime::{InstanceSpec, Runtime, RuntimeConfig};
    use std::sync::{Arc, Mutex};
    let dir = std::env::temp_dir().join(format!("aff-pipe-native-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(&app, APP.replace("@ROOT@", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let enc = Arc::new(tokenizer::encoder());
    let mut pieces: Vec<Vec<u32>> = ["</think>", "one ", "two ", "three ", "four"]
        .iter()
        .map(|t| enc.tok.encode(*t, false).unwrap().get_ids().to_vec())
        .collect();
    pieces.push(enc.tok.encode("<|user|>", false).unwrap().get_ids().to_vec());
    let model = Arc::new(QuickIds {
        pieces,
        took: Mutex::new(None),
    });
    let written: Arc<Mutex<Vec<J>>> = Arc::default();
    let log = written.clone();
    let mut cfg = RuntimeConfig::new(app.clone());
    cfg.dir = Some(dir.join("run"));
    cfg.library = Some(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/views")));
    cfg.max_wall = Some(std::time::Duration::from_secs(30));
    let mut rt = Runtime::new(cfg, enc, model.clone());
    rt.bind_machine(
        "sink",
        Arc::new(move |_: &affordance::runtime::CallContext, args: &J| {
            if args.get("chunk").is_some() {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            log.lock().unwrap().push(args.clone());
            Ok(json!({}))
        }),
    );
    drop(rt.control().post("a", "piped", json!({}), None));
    let mut spec = InstanceSpec::new("a", json!({}));
    spec.machines = Some(vec!["sink".into()]);
    rt.add_instance(spec).unwrap();
    let report = rt.run().unwrap();
    assert_eq!(report.instances[0].error, None);
    let took = model.took.lock().unwrap().unwrap();
    assert!(
        took < std::time::Duration::from_millis(300),
        "the model call waited on the sink: {took:?}"
    );
    let written = written.lock().unwrap();
    let chunks: Vec<&str> = written.iter().filter_map(|a| a["chunk"].as_str()).collect();
    let text: String = chunks
        .iter()
        .map(|c| c.trim_start_matches('[').trim_end_matches(']'))
        .collect();
    assert!(text.contains("one two three four"), "{chunks:?}");
    assert_eq!(
        written.last().unwrap()["after"],
        true,
        "the app's own write came after every piece: {written:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn abort_signal_listeners_fire_synchronously_dedup_and_honor_removal() {
    let mut rig = Rig::new();
    rig.event("listeners");
    assert_eq!(
        rig.out(),
        json!([["f1", "abort", true, true, true, "boom"], ["f3", "abort"]])
    );
    assert_eq!(rig.restored().0.state(), rig.agent.state());
}

#[test]
fn abort_signal_any_propagates_first_abort_across_handlers_and_cancels_call() {
    let mut rig = Rig::new();
    let commands = rig.event("any_test");
    let task = commands
        .iter()
        .find_map(|c| match c {
            Command::Call { task, .. } => Some(*task),
            _ => None,
        })
        .unwrap();
    assert_eq!(rig.event("stop"), vec![Command::Cancel { task }]);
    assert_eq!(
        rig.out(),
        json!({
            "err": "AbortError",
            "reason": {"name": "AbortError"},
            "events": [{"name": "AbortError"}],
            "pre": "first",
            "b_aborted": false
        })
    );
    assert_eq!(rig.restored().0.state(), rig.agent.state());
}

#[test]
fn abort_signal_timeout_aborts_composed_model_call_and_drops_timer_on_early_reply() {
    // Path 1: timeout fires -> model call aborted with TimeoutError reason.
    let mut rig = Rig::new();
    let commands = rig.event("timeout_model");
    let (task, abortable) = generate(&commands);
    assert!(abortable);
    assert!(
        commands.contains(&Command::Timer { at_ms: 501 }),
        "expected timeout timer at 501: {commands:?}"
    );
    // Restore mid-call keeps both Generate and Timer.
    let (_, outstanding) = rig.restored();
    assert!(outstanding.contains(&Command::Timer { at_ms: 501 }), "{outstanding:?}");
    let tick_cmds = rig.input(Input::Tick { clock_ms: 501 });
    assert_eq!(tick_cmds, vec![Command::Abort { task }]);
    assert!(rig.reply(task, "</think>Partial", false, true).is_empty());
    assert_eq!(
        rig.out(),
        json!({"text": "Partial", "aborted": true, "sig_aborted": true, "reason": "TimeoutError"})
    );
    assert!(rig.agent.quiescent());
    assert!(rig.agent.outstanding_summary().timers.is_empty());
    assert_eq!(rig.restored().0.state(), rig.agent.state());

    // Path 2: model answers early -> timeout timer is dropped and instance is quiescent immediately.
    let mut rig2 = Rig::new();
    let commands2 = rig2.event("timeout_model");
    let (task2, _) = generate(&commands2);
    assert!(rig2.reply(task2, "</think>Fast", true, false).is_empty());
    assert_eq!(
        rig2.out(),
        json!({"text": "Fast", "aborted": false, "sig_aborted": false, "reason": null})
    );
    assert!(rig2.agent.quiescent());
    assert!(rig2.agent.outstanding_summary().timers.is_empty());
}

#[test]
fn abort_signal_timeout_rejects_machine_call_with_timeout_error_and_fires_listener() {
    let mut rig = Rig::new();
    let commands = rig.event("timeout_call");
    let task = commands
        .iter()
        .find_map(|c| match c {
            Command::Call { task, .. } => Some(*task),
            _ => None,
        })
        .unwrap();
    assert!(commands.contains(&Command::Timer { at_ms: 251 }), "{commands:?}");
    let tick_cmds = rig.input(Input::Tick { clock_ms: 251 });
    assert_eq!(tick_cmds, vec![Command::Cancel { task }]);
    assert_eq!(rig.out(), json!({"err": "TimeoutError", "reason": "TimeoutError"}));
    assert_eq!(rig.restored().0.state(), rig.agent.state());

    // Standalone AbortSignal.timeout with listener stays non-quiescent until tick fires listener.
    let mut rig2 = Rig::new();
    let cmds2 = rig2.event("timeout_listener");
    assert!(cmds2.contains(&Command::Timer { at_ms: 101 }), "{cmds2:?}");
    assert!(!rig2.agent.quiescent());
    assert!(rig2.input(Input::Tick { clock_ms: 101 }).is_empty());
    assert_eq!(
        rig2.out(),
        json!({"fired": true, "type": "abort", "reason": "TimeoutError"})
    );
    assert!(rig2.agent.quiescent());
    assert_eq!(rig2.restored().0.state(), rig2.agent.state());
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Option<(String, J)> {
    use std::io::Read;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let path = head.lines().next()?.split_whitespace().nth(1)?.to_string();
    let len: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(J::Null);
    Some((path, body))
}

#[test]
fn sglang_abort_signal_interrupts_ttft_silent_stream_and_voluntary_stop_with_abort_request() {
    use affordance::runtime::model::Sglang;
    use affordance::runtime::{InstanceSpec, Runtime, RuntimeConfig};
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy)]
    enum Mode {
        TtftStall,
        SilentMidStream,
        VoluntaryMidStream,
    }

    let enc = Arc::new(tokenizer::encoder());
    let partial_ids: Vec<u32> = enc.tok.encode("</think>Hello ", false).unwrap().get_ids().to_vec();
    let token_a = enc.tok.encode("a", false).unwrap().get_ids()[0];

    // Run `VoluntaryMidStream` first: it waits for the server to stream a chunk before posting
    // `stop`, which is immune to cold TLS/HTTP client startup latency (e.g. macOS Keychain roots)
    // and warms the shared HTTP client before the `AbortSignal.timeout(400)` stall modes run.
    for (mode_name, mode) in [
        ("voluntary_mid_stream", Mode::VoluntaryMidStream),
        ("ttft_stall", Mode::TtftStall),
        ("silent_mid_stream", Mode::SilentMidStream),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_gen_rid: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let seen_aborts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first_chunk_sent = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let srv_gen = seen_gen_rid.clone();
        let srv_aborts = seen_aborts.clone();
        let srv_done = done.clone();
        let srv_first = first_chunk_sent.clone();
        let srv_partial = partial_ids.clone();
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut workers = vec![];
            while !srv_done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let srv_gen = srv_gen.clone();
                        let srv_aborts = srv_aborts.clone();
                        let srv_done = srv_done.clone();
                        let srv_first = srv_first.clone();
                        let srv_partial = srv_partial.clone();
                        workers.push(std::thread::spawn(move || {
                            stream.set_nonblocking(false).unwrap();
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let Some((path, body)) = read_http_request(&mut stream) else {
                                return;
                            };
                            if path == "/abort_request" {
                                if let Some(rid) = body["rid"].as_str() {
                                    srv_aborts.lock().unwrap().push(rid.to_string());
                                }
                                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                                return;
                            }
                            if path != "/generate" {
                                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                return;
                            }
                            assert_eq!(body["stream"], true, "{mode_name}: expected streaming /generate");
                            if let Some(rid) = body["rid"].as_str() {
                                *srv_gen.lock().unwrap() = Some(rid.to_string());
                            }
                            match mode {
                                Mode::TtftStall => {
                                    // Hold connection open without sending response headers.
                                    let deadline = Instant::now() + Duration::from_secs(10);
                                    while Instant::now() < deadline && !srv_done.load(Ordering::SeqCst) {
                                        std::thread::sleep(Duration::from_millis(20));
                                    }
                                }
                                Mode::SilentMidStream => {
                                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
                                    let chunk = json!({
                                        "output_ids": srv_partial,
                                        "meta_info": {"prompt_tokens": 10, "completion_tokens": srv_partial.len(), "finish_reason": null}
                                    });
                                    let _ = write!(stream, "data: {chunk}\n\n");
                                    let _ = stream.flush();
                                    // Go silent for 10 seconds mid-stream.
                                    let deadline = Instant::now() + Duration::from_secs(10);
                                    while Instant::now() < deadline && !srv_done.load(Ordering::SeqCst) {
                                        std::thread::sleep(Duration::from_millis(20));
                                    }
                                }
                                Mode::VoluntaryMidStream => {
                                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
                                    let mut ids = srv_partial;
                                    for i in 0..200 {
                                        if i > 0 {
                                            ids.push(token_a);
                                        }
                                        let chunk = json!({
                                            "output_ids": ids,
                                            "meta_info": {"prompt_tokens": 10, "completion_tokens": ids.len(), "finish_reason": null}
                                        });
                                        if write!(stream, "data: {chunk}\n\n").is_err() || stream.flush().is_err() {
                                            break;
                                        }
                                        srv_first.store(true, Ordering::SeqCst);
                                        std::thread::sleep(Duration::from_millis(20));
                                    }
                                }
                            }
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            for w in workers {
                let _ = w.join();
            }
        });

        let dir = std::env::temp_dir().join(format!("aff-sglang-abort-{mode_name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app_src = match mode {
            Mode::TtftStall | Mode::SilentMidStream => format!(
                r#"
import {{GLM53App}} from '{root}/views/template_apps/glm53.tsx';
import {{TurnStrategy}} from '{root}/views/strategies/turn_strategy.tsx';
function Ask(){{
  return <GLM53App><TurnStrategy strategy='unrolled' log={{[{{kind:'input',content:'Hi'}}]}}/></GLM53App>;
}}
export default function Main(){{
  const [out,setOut]=useState(null,'out');
  useEvent('go',async()=>{{
    const sig=AbortSignal.timeout(400);
    const o=await model(<Ask/>,{{signal:sig}});
    setOut({{text:o.text,aborted:!!o.aborted,cut_off:o.cut_off,reason:sig.reason?sig.reason.name:null}});
  }});
  return <GLM53App><TurnStrategy strategy='unrolled' log={{[]}}/></GLM53App>;
}}
"#,
                root = env!("CARGO_MANIFEST_DIR")
            ),
            Mode::VoluntaryMidStream => format!(
                r#"
import {{GLM53App}} from '{root}/views/template_apps/glm53.tsx';
import {{TurnStrategy}} from '{root}/views/strategies/turn_strategy.tsx';
function Ask(){{
  return <GLM53App><TurnStrategy strategy='unrolled' log={{[{{kind:'input',content:'Hi'}}]}}/></GLM53App>;
}}
export default function Main(){{
  const [out,setOut]=useState(null,'out');
  const [ctrl,setCtrl]=useRef(null,'ctrl');
  useEvent('go',async()=>{{
    const c=new AbortController();
    setCtrl(c);
    const o=await model(<Ask/>,{{signal:c.signal}});
    setOut({{text:o.text,aborted:!!o.aborted,cut_off:o.cut_off}});
  }});
  useEvent('stop',()=>{{ctrl()?.abort();}});
  return <GLM53App><TurnStrategy strategy='unrolled' log={{[]}}/></GLM53App>;
}}
"#,
                root = env!("CARGO_MANIFEST_DIR")
            ),
        };
        let app_path = dir.join("app.tsx");
        std::fs::write(&app_path, app_src).unwrap();

        let mut model = Sglang::new(&format!("http://{addr}"), 1);
        model.stall = Duration::from_secs(30);
        model.window = affordance::runtime::model::Window::Unbounded;
        let mut cfg = RuntimeConfig::new(app_path);
        cfg.library = Some(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/views")));
        cfg.max_wall = Some(Duration::from_secs(10));
        let mut rt = Runtime::new(cfg, enc.clone(), Arc::new(model));
        let control = rt.control();
        let mut spec = InstanceSpec::new("a", json!({}));
        spec.machines = Some(vec![]);
        rt.add_instance(spec).unwrap();
        drop(control.post("a", "go", json!({}), None));

        let stopper = if matches!(mode, Mode::VoluntaryMidStream) {
            let c = control.clone();
            let flag = first_chunk_sent.clone();
            Some(std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(3);
                while !flag.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(40));
                drop(c.post("a", "stop", json!({}), None));
            }))
        } else {
            None
        };

        let started = Instant::now();
        let report = rt.run().unwrap();
        let elapsed = started.elapsed();
        if let Some(s) = stopper {
            let _ = s.join();
        }
        done.store(true, Ordering::SeqCst);
        let _ = server.join();
        let _ = std::fs::remove_dir_all(&dir);

        let a = &report.instances[0];
        assert_eq!(a.error, None, "{mode_name}: instance error");
        let out = &a.state["__ui"]["@out"];
        assert!(
            elapsed < Duration::from_secs(3),
            "{mode_name}: abort took {elapsed:?} instead of interrupting immediately"
        );
        assert_eq!(out["aborted"], true, "{mode_name}: {out}");
        assert_eq!(out["cut_off"], true, "{mode_name}: {out}");
        match mode {
            Mode::TtftStall => {
                assert_eq!(out["text"], "", "{mode_name}: {out}");
                assert_eq!(out["reason"], "TimeoutError", "{mode_name}: {out}");
            }
            Mode::SilentMidStream => {
                assert_eq!(out["text"], "Hello", "{mode_name}: {out}");
                assert_eq!(out["reason"], "TimeoutError", "{mode_name}: {out}");
            }
            Mode::VoluntaryMidStream => {
                assert!(out["text"].as_str().unwrap().starts_with("Hello"), "{mode_name}: {out}");
            }
        }
        let gen_rid = seen_gen_rid
            .lock()
            .unwrap()
            .clone()
            .expect("server should have seen /generate rid");
        let aborts = seen_aborts.lock().unwrap().clone();
        assert!(
            aborts.iter().any(|r| r == &gen_rid),
            "{mode_name}: expected POST /abort_request for rid {gen_rid}, got {aborts:?}"
        );
    }
}

#[test]
fn chat_abort_signal_interrupts_ttft_and_silent_mid_stream_and_stream_true_works() {
    use affordance::runtime::model::from_config;
    use affordance::runtime::{InstanceSpec, Runtime, RuntimeConfig};
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let enc = Arc::new(tokenizer::encoder());
    // Verify `stream: true` on `kind: chat` streams on plain `generate()` (no signal/observer),
    // and warm the shared HTTP client before the `AbortSignal.timeout` stall checks below.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (path, body) = read_http_request(&mut stream).unwrap();
        assert_eq!(path, "/v1/chat/completions");
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"], json!({"include_usage": true}));
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
        let c1 = json!({"id":"c2","model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"Streamed ok"},"finish_reason":"stop"}]});
        let _ = write!(stream, "data: {c1}\n\ndata: [DONE]\n\n");
    });
    let model = from_config(
        &json!({
            "kind": "chat",
            "url": format!("http://{addr}/v1"),
            "model": "m",
            "context": "none",
            "stream": true
        }),
        enc.clone(),
    )
    .unwrap();
    let mut req = affordance::runtime::GenRequest::new(
        "c",
        enc.tok
            .encode(r#"{"messages":[{"role":"user","content":"hi"}]}"#, false)
            .unwrap()
            .get_ids()
            .to_vec(),
        16,
        vec![],
        None,
        affordance::runtime::CancelToken::new(),
    );
    req.extra_body = json!({"chat_template_kwargs": {"enable_thinking": false}});
    let reply = model.generate(&req).unwrap();
    let _ = server.join();
    let wire: J = serde_json::from_str(&enc.decode(&reply.ids).unwrap()).unwrap();
    assert_eq!(wire["content"], "Streamed ok");
    assert!(!reply.aborted);

    for (mode_name, mid_stream) in [("chat_ttft_stall", false), ("chat_silent_mid_stream", true)] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let srv_done = done.clone();
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut workers = vec![];
            while !srv_done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let srv_done = srv_done.clone();
                        workers.push(std::thread::spawn(move || {
                            stream.set_nonblocking(false).unwrap();
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let Some((path, body)) = read_http_request(&mut stream) else {
                                return;
                            };
                            assert_eq!(path, "/v1/chat/completions");
                            assert_eq!(body["stream"], true, "{mode_name}: expected stream: true");
                            if mid_stream {
                                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
                                let c1 = json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello "},"finish_reason":null}]});
                                let c2 = json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"world"},"finish_reason":null}]});
                                let _ = write!(stream, "data: {c1}\n\ndata: {c2}\n\n");
                                let _ = stream.flush();
                            }
                            let deadline = Instant::now() + Duration::from_secs(10);
                            while Instant::now() < deadline && !srv_done.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            for w in workers {
                let _ = w.join();
            }
        });

        let dir = std::env::temp_dir().join(format!("aff-chat-abort-{mode_name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app_path = dir.join("app.tsx");
        std::fs::write(
            &app_path,
            r#"
import {ModelContext} from '@affordance/lib/model.tsx';
export default function Main(){
  const [out,setOut]=useState(null,'out');
  useEvent('go',async()=>{
    const sig=AbortSignal.timeout(400);
    const o=await model({signal:sig});
    setOut({text:o.text,aborted:!!o.aborted,cut_off:o.cut_off,reason:sig.reason?sig.reason.name:null});
  });
  return <ModelContext strategy='unrolled' log={[{kind:'input',content:'Hi'}]}>Ready</ModelContext>;
}
"#,
        )
        .unwrap();

        // Also verifies `stream: true` is accepted by `from_config` on `kind: chat`.
        let model = from_config(
            &json!({
                "kind": "chat",
                "url": format!("http://{addr}/v1"),
                "model": "m",
                "context": "none",
                "stream": true,
                "stall_s": 30
            }),
            enc.clone(),
        )
        .unwrap();

        let mut cfg = RuntimeConfig::new(app_path);
        cfg.library = Some(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/views")));
        cfg.max_wall = Some(Duration::from_secs(10));
        let mut rt = Runtime::new(cfg, enc.clone(), model);
        let control = rt.control();
        let mut spec = InstanceSpec::new("a", json!({}));
        spec.machines = Some(vec![]);
        rt.add_instance(spec).unwrap();
        drop(control.post("a", "go", json!({}), None));

        let started = Instant::now();
        let report = rt.run().unwrap();
        let elapsed = started.elapsed();
        done.store(true, Ordering::SeqCst);
        let _ = server.join();
        let _ = std::fs::remove_dir_all(&dir);

        let a = &report.instances[0];
        assert_eq!(a.error, None, "{mode_name}: instance error");
        let out = &a.state["__ui"]["@out"];
        assert!(
            elapsed < Duration::from_secs(3),
            "{mode_name}: abort took {elapsed:?} instead of interrupting immediately"
        );
        assert_eq!(out["aborted"], true, "{mode_name}: {out}");
        assert_eq!(out["cut_off"], true, "{mode_name}: {out}");
        assert_eq!(out["reason"], "TimeoutError", "{mode_name}: {out}");
        assert_eq!(
            out["text"],
            if mid_stream { "Hello world" } else { "" },
            "{mode_name}: {out}"
        );
    }
}
