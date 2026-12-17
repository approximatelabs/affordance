//! Regression tests for the register bytecode VM migration: fuel budgeting on back edges,
//! inline-cache safety across `await`, assignment and update evaluation order, optional calls,
//! JSX attribute spread snapshots, TDZ semantics, compiler diagnostics, and async control flow.
use crate::tokenizer;
use affordance::{
    View,
    effects::Outcome,
    emit::RunCache,
    runtime::{Command, Input, Instance, InstanceConfig},
};
use serde_json::{Value as J, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

fn now() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 13)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap()
}

fn eval_tsx(src: &str) -> Result<String, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aff-regvm-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.tsx");
    std::fs::write(&path, src).unwrap();
    let enc = tokenizer::encoder();
    let view = View::load(&path, "Main", &enc)?;
    let r = view.render(
        &enc,
        std::rc::Rc::new(Default::default()),
        &mut RunCache::new(false),
        now(),
    )?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(enc.tok.decode(&r.ids, false).unwrap())
}

/// Run an async `useEvent('go', ...)` handler inside a real `Instance`, driving `harness.wait`
/// timers and recording every `harness.store.put({ text })` call.
fn run_instance_go(src: &str) -> Result<Vec<String>, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aff-regvm-inst-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.tsx");
    std::fs::write(&path, src).unwrap();
    let enc = tokenizer::encoder();
    let view = View::load(&path, "Main", &enc)?;
    let config = InstanceConfig {
        context: None,
        retry: Default::default(),
        template: None,
        id: "regvm".into(),
        props: json!({}),
        env: BTreeMap::new(),
        max_new: 16,
        max_turns: None,
        max_prompt: None,
        start_ms: 0,
        seed: 7,
        machines: vec![],
        model: None,
    };
    let mut agent = Instance::new(config).unwrap();
    let mut cmds = agent.start(&view, &enc)?;
    let mut clock = 1i64;
    let mut outputs = Vec::new();
    let res = agent.handle(
        &view,
        &enc,
        Input::Event {
            name: "go".into(),
            payload: json!({}),
            id: None,
            clock_ms: clock,
        },
    );
    match res {
        Ok(more) => cmds.extend(more),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    }
    let mut guard = 0;
    while !cmds.is_empty() {
        guard += 1;
        assert!(guard < 64, "instance loop did not settle");
        let batch = std::mem::take(&mut cmds);
        for cmd in batch {
            match cmd {
                Command::Timer { at_ms } => {
                    clock = clock.max(at_ms);
                    match agent.handle(&view, &enc, Input::Tick { clock_ms: clock }) {
                        Ok(more) => cmds.extend(more),
                        Err(e) => {
                            let _ = std::fs::remove_dir_all(&dir);
                            return Err(e);
                        }
                    }
                }
                Command::Call { task, name, args } if name == "store.put" => {
                    if let Some(t) = args.get("text").and_then(J::as_str) {
                        outputs.push(t.to_string());
                    }
                    clock += 1;
                    match agent.handle(
                        &view,
                        &enc,
                        Input::Result {
                            task,
                            outcome: Outcome::Ok(json!({ "key": "k" })),
                            clock_ms: clock,
                        },
                    ) {
                        Ok(more) => cmds.extend(more),
                        Err(e) => {
                            let _ = std::fs::remove_dir_all(&dir);
                            return Err(e);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(outputs)
}

#[test]
fn labeled_continue_and_finally_continue_burn_fuel() {
    let err1 = eval_tsx(
        r#"
export default function Main() {
  outer: while (true) {
    continue outer;
  }
  return "done";
}
"#,
    )
    .unwrap_err();
    assert!(
        err1.contains("limit") || err1.contains("steps") || err1.contains("fuel"),
        "expected fuel/step limit error, got: {err1}"
    );

    let err2 = eval_tsx(
        r#"
export default function Main() {
  outer: while (true) {
    try {
      continue outer;
    } finally {}
  }
  return "done";
}
"#,
    )
    .unwrap_err();
    assert!(
        err2.contains("limit") || err2.contains("steps") || err2.contains("fuel"),
        "expected fuel/step limit error through finally, got: {err2}"
    );
}

#[test]
fn module_method_call_across_await_survives_suspension() {
    let out = run_instance_go(
        r#"
export default function Main() {
  useEvent("go", async () => {
    // Prime inline cache before suspending across an await inside a module method call.
    const before = Array.isArray([1, 2]);
    const after = Array.isArray(await harness.wait({ ms: 5 }));
    const keys = Object.keys((await harness.store.put({ text: "ping" })) as any);
    await harness.store.put({ text: JSON.stringify({ before, after, keys }) });
  });
  return "hi";
}
"#,
    )
    .unwrap();
    assert_eq!(
        out,
        vec![
            "ping".to_string(),
            r#"{"before":true,"after":false,"keys":["key"]}"#.to_string(),
        ]
    );
}

#[test]
fn assignment_preserves_target_on_throw_and_evaluates_compound_lhs_first() {
    let out = eval_tsx(
        r#"
export default function Main() {
  let x = 7;
  try {
    x = (true && (() => { throw new Error("boom"); })()) as any;
  } catch {}
  let y = 2;
  y += (y = 5);
  let z = 0;
  try {
    z ||= (() => { throw new Error("boom2"); })() as any;
  } catch {}
  return `${x},${y},${z}`;
}
"#,
    )
    .unwrap();
    assert_eq!(out, "7,7,0");

    let async_out = run_instance_go(
        r#"
export default function Main() {
  useEvent("go", async () => {
    let x = 7;
    try {
      x = await Promise.reject("bad");
    } catch {}
    await harness.store.put({ text: String(x) });
  });
  return "hi";
}
"#,
    )
    .unwrap();
    assert_eq!(async_out, vec!["7".to_string()]);
}

#[test]
fn computed_update_evaluates_base_and_index_once() {
    let out = eval_tsx(
        r#"
export default function Main() {
  let i = 0;
  const a = [10, 20];
  const prev = a[i++]++;
  let calls = 0;
  const o = { x: 3 };
  const get = () => { calls++; return o; };
  const next = ++get().x;
  return `${i},${prev},${a[0]},${a[1]},${calls},${next},${o.x}`;
}
"#,
    )
    .unwrap();
    assert_eq!(out, "1,10,11,20,1,4,4");
}

#[test]
fn optional_method_and_fill_evaluation_order() {
    let out = eval_tsx(
        r#"
export default function Main() {
  let threw = "";
  try {
    const o: any = {};
    o?.missing();
  } catch (e) {
    threw = String(e);
  }
  const o2: any = {
    m(a: any) { return "orig:" + a; }
  };
  const r2 = o2?.m((o2.m = () => "new", 1));
  const r3 = (null as any)?.missing((() => { throw new Error("should not eval"); })());

  const log: string[] = [];
  function factory(n: number) {
    log.push("factory:" + n);
    return {
      fill(v: string) {
        log.push("fill:" + v);
        return "ok";
      }
    };
  }
  function arg() {
    log.push("arg");
    return "v";
  }
  factory(3).fill(arg());
  const built = Array(3).fill("x").join("");
  return `${threw.includes("TypeError")}|${r2}|${r3}|${log.join(",")}|${built}`;
}
"#,
    )
    .unwrap();
    assert_eq!(out, "true|orig:1|undefined|factory:3,arg,fill:v|xxx");
}

#[test]
fn jsx_spread_snapshots_and_validates_before_later_attrs() {
    let out = eval_tsx(
        r#"
function Show(props: any) {
  return `${props.a}:${props.b}`;
}
export default function Main() {
  const p = { a: "old" };
  const el = <Show {...p} b={(p.a = "new", "ok")} />;
  let ran = false;
  let err = "";
  try {
    const _bad = <Show {...(42 as any)} b={(ran = true, "ok")} />;
  } catch (e) {
    err = String(e);
  }
  return <>{el}|{String(ran)}|{String(err.includes("TypeError"))}</>;
}
"#,
    )
    .unwrap();
    assert_eq!(out, "old:ok|false|true");
}

#[test]
fn tdz_in_hoisted_init_and_switch_cases() {
    let out = eval_tsx(
        r#"
function hoistedSelf() {
  function f() {}
  let x = x;
  return x;
}
function switchCase(n: number) {
  switch (n) {
    case 1:
      let x = "a";
    case 2:
      return x;
  }
  return "none";
}
function switchClosure(n: number) {
  switch (n) {
    case 1:
      let x = "c";
    case 2:
      return (() => x)();
  }
  return "none";
}
export default function Main() {
  const results: string[] = [];
  try { hoistedSelf(); results.push("ok"); } catch (e) { results.push(String(e).includes("ReferenceError") ? "ref" : String(e)); }
  try { results.push(String(switchCase(2))); } catch (e) { results.push(String(e).includes("ReferenceError") ? "ref" : String(e)); }
  results.push(String(switchCase(1)));
  try { results.push(String(switchClosure(2))); } catch (e) { results.push(String(e).includes("ReferenceError") ? "ref" : String(e)); }
  results.push(String(switchClosure(1)));
  return results.join("|");
}
"#,
    )
    .unwrap();
    assert_eq!(out, "ref|ref|a|ref|c");
}

#[test]
fn compiler_errors_report_syntax_error() {
    let err = eval_tsx(
        r#"
export default function Main() {
  break;
  return "x";
}
"#,
    )
    .unwrap_err();
    assert!(
        err.contains("SyntaxError") && err.contains("break"),
        "expected SyntaxError for illegal break, got: {err}"
    );
}

#[test]
fn async_try_finally_for_of_super_and_jsx_suspension_rules() {
    let out = run_instance_go(
        r#"
class Base {
  tag() { return "base"; }
}
class Child extends Base {
  async run(items: number[]) {
    const log: string[] = [];
    outer: for (const n of items) {
      try {
        await harness.wait({ ms: 5 });
        log.push(`${super.tag()}:${n}`);
        if (n === 2) {
          throw new Error("two");
        }
        if (n === 3) {
          break outer;
        }
      } catch (e: any) {
        log.push(`caught:${e.message}`);
        continue outer;
      } finally {
        log.push(`fin:${n}`);
      }
    }
    return log;
  }
}
export default function Main() {
  useEvent("go", async () => {
    const c = new Child();
    const log = await c.run([1, 2, 3, 4]);
    await harness.store.put({ text: JSON.stringify(log) });
  });
  return "ok";
}
"#,
    )
    .unwrap();
    assert_eq!(
        out,
        vec![r#"["base:1","fin:1","base:2","caught:two","fin:2","base:3","fin:3"]"#.to_string()]
    );

    // Concurrent async handlers suspending inside open JSX elements must isolate their document
    // stacks so neither leaks into the other and a rejected child unwinds cleanly.
    let jsx_out = run_instance_go(
        r#"
function Box({ children }: any) { return <>{children}</>; }
export default function Main() {
  useEvent("go", async () => {
    const a = (async () => <Box>A:{await harness.wait({ ms: 10 }).then(() => "ok")}</Box>)();
    const b = (async () => {
      try {
        return <Box>B:{await Promise.reject("boom")}</Box>;
      } catch (e: any) {
        return <Box>B:caught:{String(e)}</Box>;
      }
    })();
    const [ra, rb] = await Promise.all([a, b]);
    await harness.store.put({
      text: `${ra.includes("A:ok")}|${rb.includes("B:caught:boom")}|${ra.includes("B:")}|${rb.includes("A:")}`,
    });
  });
  return "ok";
}
"#,
    )
    .unwrap();
    assert_eq!(jsx_out, vec!["true|true|false|false".to_string()]);
}
