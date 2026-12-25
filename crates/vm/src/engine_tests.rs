//! What the engine's shortcuts must not change: JavaScript's results, and a render's ids and spans
//! whichever render an agent made before it.
use crate::emit::{Encoder, RunCache};
use crate::{Rendered, View};
use serde_json::{Value as J, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn enc() -> Encoder {
    Encoder::from_file(affordance_test_support::tokenizer().to_str().unwrap()).unwrap()
}

fn now() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 6)
        .unwrap()
        .and_hms_opt(14, 0, 0)
        .unwrap()
}

/// An app of the files of `sources`, by name; the first is the app itself.
fn load(sources: &[(&str, &str)], enc: &Encoder) -> Result<View, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("aff-engine-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, source) in sources {
        std::fs::write(dir.join(name), source).unwrap();
    }
    let view = View::load(&dir.join(sources[0].0), "Main", enc);
    let _ = std::fs::remove_dir_all(&dir);
    view
}

fn view(source: &str, enc: &Encoder) -> View {
    load(&[("app.tsx", source)], enc).unwrap()
}

fn render(view: &View, enc: &Encoder, state: &J, cache: &mut RunCache) -> Result<Rendered, String> {
    view.render(enc, crate::value::state(state), cache, now())
}

/// The render of a one-file app with no state, and its text.
fn show(source: &str, enc: &Encoder) -> Result<(Rendered, String), String> {
    let view = load(&[("app.tsx", source)], enc)?;
    let r = render(&view, enc, &json!({}), &mut RunCache::new(true))?;
    let text = enc.decode(&r.ids)?;
    Ok((r, text))
}

fn run(source: &str) -> String {
    show(source, &enc()).unwrap().1
}

/// Each case is an expression and what JavaScript prints for it.
#[test]
fn changes_in_place_copies_and_numbers_are_javascripts() {
    let enc = enc();
    let cases: &[(&str, &str)] = &[
        // lists that change in place
        (
            "(a => [a.shift(), a.shift(), a.shift(), a.length].join())([1, 2])",
            "1,2,,0",
        ),
        (
            "(a => [a.unshift(), a.unshift(8, 9), a.unshift(undefined), a.join()].join('|'))([1])",
            "1|3|4|,8,9,1",
        ),
        ("(a => [a.splice(1).join(), a.join()].join('|'))([1, 2, 3])", "2,3|1"),
        (
            "(a => [a.splice(-2, 1, 'x', 'y').join(), a.join()].join('|'))([1, 2, 3])",
            "2|1,x,y,3",
        ),
        (
            "(a => [a.splice(1, 99).join(), a.splice(9, 1, 'end').length, a.join()].join('|'))([1, 2, 3])",
            "2,3|0|1,end",
        ),
        (
            "(a => [a.splice(-9, -1, 0).length, a.join()].join('|'))([1, 2, 3])",
            "0|0,1,2,3",
        ),
        (
            "(a => [a.splice(1, undefined).length, a.splice().length, a.splice('1', 1.9).join(), a.join()].join('|'))([1, 2, 3])",
            "0|0|2|1,3",
        ),
        (
            "(a => { const same = a; a.splice(0, 1, 'x'); a.shift(); a.unshift('y'); return same.join() + (same === a); })([1, 2, 3])",
            "y,2,3true",
        ),
        (
            "(a => { a.splice(1, 0, a); a.unshift(a); return [a.length, a[0] === a, a[2] === a, a[3]].join(); })([1, 2])",
            "4,true,true,2",
        ),
        (
            "(a => { const seen = []; for (const x of a) { seen.push(x); if (x < 3) a.shift(); } return seen.join() + '|' + a.join(); })([1, 2, 3, 4, 5])",
            "1,3,4,5|2,3,4,5",
        ),
        (
            "(a => { const list = Object.freeze(a); return ['shift', 'unshift', 'splice'].map(m => { try { list[m](0, 1); return 'changed'; } catch (e) { return e.name; } }).join() + list.join(); })([1, 2])",
            "TypeError,TypeError,TypeError1,2",
        ),
        // copies of an object
        (
            "Object.keys({...{b: 1, 2: 1, a: 1, 1: 1}, 0: 1, c: 1}).join()",
            "0,1,2,b,a,c",
        ),
        (
            r#"Object.keys({...JSON.parse('{"b": 1, "2": 1, "1": 1}')}).join()"#,
            "1,2,b",
        ),
        (
            "(o => { const copy = {...o, b: 3}; copy.c = 4; o.a = 9; return JSON.stringify([o, copy]); })({a: 1, b: 2})",
            r#"[{"a":9,"b":2},{"a":1,"b":3,"c":4}]"#,
        ),
        (
            "(o => { const copy = {...o}; delete copy.k3; copy.k30 = 'new'; o.k5 = 'old'; return [Object.keys(o).length, Object.keys(copy).length, o.k3, copy.k3, o.k30, copy.k30, o.k5, copy.k5, copy.k19].join(); })(Object.fromEntries(Array.from({length: 20}, (_, i) => ['k' + i, i])))",
            "20,20,3,,,new,old,5,19",
        ),
        (
            "JSON.stringify([Object.assign({}, {b: 1}, null, {a: 2, b: 3}), {...null, ...'hi', ...[7]}, {...{a: 1}, ...{a: 2, b: 3}}])",
            r#"[{"b":3,"a":2},{"0":7,"1":"i"},{"a":2,"b":3}]"#,
        ),
        (
            "(o => { const {k0, k7: x, ...rest} = {...o}; return [k0, x, Object.keys(rest).length, rest.k7, rest.k17].join(); })(Object.fromEntries(Array.from({length: 18}, (_, i) => ['k' + i, i])))",
            "0,7,16,,17",
        ),
        // positions in a text
        (
            "((s, n) => [s.indexOf('l', n), s.indexOf('l', 4), s.indexOf('é', 2), s.indexOf('中', -5)].join())('héllo 中', 3)",
            "3,-1,-1,6",
        ),
        (
            "(s => [s.indexOf('', 2), s.indexOf('', 99), s.indexOf('a', 99), ''.indexOf('', 1)].join())('abc')",
            "2,3,-1,0",
        ),
        (
            "(s => [s.startsWith('é', 1), s.startsWith('é'), s.startsWith('', 99), s.startsWith('h', NaN)].join())('hé')",
            "true,false,true,true",
        ),
        (
            "(s => [s.endsWith('é', 2), s.endsWith('h', 1), s.endsWith('é', undefined), s.endsWith('', 0), s.endsWith('é', -1)].join())('hé')",
            "true,true,true,true,false",
        ),
        (
            "(s => [s.includes('h', 1), s.includes('é', 1), s.includes('', 99), s.includes('é', 1.9)].join())('hé')",
            "false,true,true,true",
        ),
        (
            "(s => [s.slice(1), s.slice(-1), s.slice(2, 1), s.slice(1, 99), s.slice(NaN, -1)].join('|'))('hé中')",
            "é中|中||é中|hé",
        ),
        (
            "(s => [s.substring(2, 1), s.substring(-1), s.substring(1, NaN), s.substring(1, 99)].join('|'))('hé中')",
            "é|hé中|h|é中",
        ),
        (
            "(s => [s.substr(-2, 1), s.substr(1), s.substr(1, 99), s.substr(9), s.substr(0, -1)].join('|'))('hé中')",
            "é|é中|é中||",
        ),
        (
            "(s => [s.slice(1500), s.slice(1499, 1501), s.indexOf('中', 1400), s.at(1501)].join('|'))('é'.repeat(1500) + '中x')",
            "中x|é中|1500|x",
        ),
        // integers at the edges: a zero with a sign, and products a double rounds
        (
            "((a, b) => [1 / (a * b), 1 / (b * a), 1 / (a * a), b * b].join())(0, -1)",
            "-Infinity,-Infinity,Infinity,1",
        ),
        (
            "((a, b) => [1 / (a % b), 1 / (-a % b), -a % 3, a % -3, a % 0].join())(4, 2)",
            "Infinity,-Infinity,-1,1,NaN",
        ),
        (
            "((a, b) => [a * a, a * b, b * b, -b * b].join())(94906265, 94906267)",
            "9007199136250225,9007199326062756,9007199515875288,-9007199515875288",
        ),
        (
            "((a, b) => [a % b, -a % b, a % 1, b % a].join())(9007199254740991, 10)",
            "1,-1,0,10",
        ),
        (
            "(a => { let x = a; for (let i = 0; i < 5; i++) x *= a; return [x, x % a, x % 1000].join(); })(1000003)",
            "1.0000180001350006e+36,51188,296",
        ),
    ];
    for (source, want) in cases {
        let app = format!("export default function Main() {{ return String({source}); }}");
        let got = show(&app, &enc).map(|(_, text)| text);
        assert_eq!(got.as_deref(), Ok(*want), "{source}");
    }
}

#[test]
fn a_call_passes_on_every_spread_argument_however_many() {
    let src = r#"function count(...xs) { return xs.length; }
function ends(first, ...xs) { return [first, xs.length, xs[xs.length - 1]].join("/"); }
function pass(...xs) { return ends(...xs); }
export default function Main() {
  const many = Array.from({ length: 70000 }, (_, i) => i);
  return `${count(...many)} ${ends(...many)} ${pass(...many)}`;
}
"#;
    assert_eq!(run(src), "70000 0/69999/69999 0/69999/69999");
}

/// The calls a list method makes share one frame. Each call still starts afresh, and what one
/// leaves early, catches, captures or does to the list is JavaScript's. The expected lines are what
/// Node prints for the same program.
#[test]
fn every_call_of_a_callback_starts_afresh() {
    let src = r#"export default function Main() {
  const out = [];
  const say = (label, value) => out.push(`${label} ${value}`);
  // A call sees nothing of the call before it.
  say("locals", [1, 2, 3].map((x) => { let y; if (x === 1) y = "set"; return String(y); }));
  say("args", [1, 2].map((x, i, all, more) => `${x}${i}${all.length}${more}`));
  say("missing", [1, 2].map((x, i, all, more) => { const was = more; more = x; return `${was}`; }));
  say("missing, plain", [1, 2].map((x, i, all, more) => { const was = more; more = x; return was; }).map(String));
  say("defaults", [undefined, 2].map((x = 7, i, all, y = x + i) => `${x}/${y}`));
  say("rest", [5, 6].map((...all) => all.length));
  say("rest list", [5, 6].map((x, ...more) => { const kept = more; return `${x}:${kept[0]}:${kept.length}`; }));
  say("closures", [1, 2, 3].map((x) => { let n = x * 10; return () => n++; }).map((f) => `${f()}${f()}`));
  say("params", [1, 2, 3].map((x) => () => (x += 1)).map((f) => f() + f()));
  // Leaving a call early, from loops and handlers.
  say("returns", [1, 2, 3].map((x) => { for (const y of [1, 2, 3]) { for (const z of "ab") { if (y === x) return y + z; } } }));
  say("caught", [1, 2, 3].map((x) => { try { if (x === 2) throw new Error("two"); return x; } catch (e) { return e.message; } finally { out.push(`f${x}`); } }));
  let calls = 0;
  try { [1, 2, 3].map((x) => { calls++; if (x === 2) throw new Error("stop"); return x; }); } catch (e) { say(e.message, calls); }
  say("some", [1, 2, 3].some((x) => { calls++; return x === 2; }) + " " + calls);
  // Calls inside calls.
  const tree = { n: 1, kids: [{ n: 2, kids: [{ n: 3, kids: [] }] }, { n: 4, kids: [] }] };
  const total = (t) => t.kids.map(total).reduce((a, b) => a + b, t.n);
  say("recursion", total(tree));
  const deep = (n) => (n === 0 ? [0] : [n].flatMap((x) => [x, ...deep(x - 1).map((y) => y + x)]));
  say("nested", deep(4));
  say("sorted", [[3, 1, 2], [9, 7, 8]].sort((a, b) => b.sort((x, y) => x - y)[0] - a.sort((x, y) => x - y)[0]).join("|"));
  // The list changes while it is read.
  const grows = [1, 2, 3];
  say("grows", grows.map((x, i, all) => { if (i === 0) all.push(9); return x; }) + " " + grows.length);
  const seen = [];
  [1, 2, 3, 4].forEach((x, i, all) => { seen.push(x); all.pop(); });
  say("shrinks", seen);
  say("replaced", [1, 2, 3].filter((x, i, all) => { all[i + 1] = x + 5; return x > 5; }));
  // `this`: an arrow has the method's, a function its own.
  const box = {
    k: 3,
    arrows(xs) { return xs.map((x) => x * this.k); },
    plain(xs) { return xs.map(function () { return typeof this; }); },
    twice(x) { return x * 2; },
  };
  say("this", box.arrows([1, 2]) + " " + box.plain([1, 2]) + " " + [1, 2].map(box.twice));
  class Sum { constructor() { this.n = 0; } add(xs) { xs.forEach((x) => { this.n += x; }); return this.n; } }
  const sum = new Sum();
  say("class", sum.add([1, 2, 3]) + " " + sum.add([4]));
  // What is called need not be a plain function.
  say("builtins", ["1", "", "x"].filter(Boolean) + " " + [4, 9].map(Math.sqrt) + " " + ["7", "8"].map(Number));
  say("receivers", [1, 2].map(function (x) { return this.k * x; }.bind(box)) + " " + [1, 2].map(function (x) { return this.k + x; }, box));
  say("bound", [1, 2].map(function (a, b) { return `${this.k}${a}${b}`; }.bind(box, "a")));
  return out.join("\n");
}
"#;
    let want = [
        "locals set,undefined,undefined",
        "args 102undefined,212undefined",
        "missing undefined,undefined",
        "missing, plain undefined,undefined",
        "defaults 7/7,2/3",
        "rest 3,3",
        "rest list 5:0:2,6:1:2",
        "closures 1011,2021,3031",
        "params 5,7,9",
        "returns 1a,2a,3a",
        "f1",
        "f2",
        "f3",
        "caught 1,two,3",
        "stop 2",
        "some true 4",
        "recursion 10",
        "nested 4,7,9,10,10",
        "sorted 7,8,9|1,2,3",
        "grows 1,2,3 4",
        "shrinks 1,2",
        "replaced 6,11",
        "this 3,6 undefined,undefined 2,4",
        "class 6 10",
        "builtins 1,x 2,3 7,8",
        "receivers 3,6 4,5",
        "bound 3a1,3a2",
    ];
    assert_eq!(run(src), want.join("\n"));
}

/// Text literals joined with `+` in the source are one text, and joined with anything else they
/// are what JavaScript makes of them. What the program prints is what Node prints for it.
#[test]
fn joined_string_literals_are_the_text_that_joining_them_gives() {
    let src = r#"const LONG = "0" + "1" + "2" + "3" + "4" + "5" + "6" + "7" + "8" + "9" + "a" + "b" + "c" + "d" + "e" + "f" +
  "0" + "1" + "2" + "3" + "4" + "5" + "6" + "7" + "8" + "9" + "a" + "b" + "c" + "d" + "e" + "f" +
  "0" + "1" + "2" + "3" + "4" + "5" + "6" + "7" + "8" + "9" + "a" + "b" + "c" + "d" + "e" + "f" +
  "0" + "1" + "2" + "3" + "4" + "5" + "6" + "7" + "8" + "9" + "a" + "b" + "c" + "d" + "e" + "f" +
  "0" + "1" + "2" + "3" + "4" + "5" + "6" + "7" + "8" + "9" + "a" + "b" + "c" + "d" + "e" + "f";
const HIGH = "\u{1F600}" + "\u{1F601}";
const early = () => { try { return LATER; } catch (e) { return e.name; } };
const SEEN = early();
const LATER = "to" + "day";
export default function Main() {
  const out = [];
  const say = (label, value) => out.push(`${label} ${value}`);
  say("plain", "a" + "b" + 'c' + "");
  say("grouped", "a" + ("b" + "c") + (("d" + "e") + "f"));
  say("numbers", 1 + 2 + "a" + "b" + 1 + 2 + "c" + "d");
  say("others", "a" + "b" + null + "c" + undefined + "d" + "e" + true);
  say("names", "a" + "b" + SEEN + "c" + "d");
  say("long", LONG.length + LONG.slice(60, 70));
  say("wide", HIGH + ("a" + "é中" + "😀b"));
  say("in text", `${"x" + "y"}` + "z" + `${1}`);
  say("compared", "1" + "2" === "12" && typeof ("1" + "2"));
  let n = 0;
  for (const c of "ab" + "cd") n += c === "c" ? 10 : 1;
  say("looped", n);
  say("called", ("ab" + "cd").toUpperCase() + ("a" + "b").length + ("a" + "b")[1]);
  say("chosen", ("" + "" || "empty") + ("a" + "" ? "full" : "none"));
  say("later", SEEN + " " + early());
  return out.join("\n");
}
"#;
    let want = [
        "plain abc",
        "grouped abcdef",
        "numbers 3ab12cd",
        "others abnullcundefineddetrue",
        "names abReferenceErrorcd",
        "long 80cdef012345",
        "wide 😀😁aé中😀b",
        "in text xyz1",
        "compared string",
        "looped 13",
        "called ABCD2b",
        "chosen emptyfull",
        "later ReferenceError today",
    ];
    assert_eq!(run(src), want.join("\n"));
}

/// `o.m(args)` calls the `o.m` there was before the arguments ran, on the `o` of that time.
#[test]
fn a_method_is_looked_up_before_its_arguments_run() {
    let src = r#"export default function Main() {
  const out = [];
  let xs = [1];
  const first = xs;
  out.push(xs.push((xs = [7, 8, 9], 2)), first.join("+"), xs.join("+"));
  const own = { push(v) { return `own ${v}`; } };
  out.push(own.push((own.push = null, 3)));
  const late = {};
  try { late.push((late.push = (v) => `late ${v}`, 4)); } catch (e) { out.push(e.name); }
  out.push(late.push(5));
  let text = "abcabc";
  out.push(text.indexOf((text = "xyz", "c")), text);
  let maybe = [3];
  out.push(maybe?.push((maybe = null, 4)), maybe?.push(5));
  return out.join(" ");
}
"#;
    assert_eq!(run(src), "2 1+2 7+8+9 own 3 TypeError late 5 2 xyz 2 ");
}

/// A value written into the prompt is still there for whoever else holds it.
#[test]
fn a_value_that_a_component_returns_can_be_written_again() {
    let enc = enc();
    let src = r#"
const PARTS = [<>{"a"}</>, "b", [<>{"c"}</>, "d"]];
function Same({ of }) { return of; }
function Fresh({ n }) { return [<>{`${n}`}</>, ["x", <>{"y"}</>], n]; }
function Twice({ children }) { return [children, "/", children]; }
export default function Main() {
  const made = [<span label="one">{"1"}</span>, "2"];
  const inner = <>{"in"}{made}</>;
  const held = { list: made, first: made[0] };
  return <>
    {PARTS}{PARTS}{"\n"}
    <Same of={PARTS}/><Same of={PARTS}/>{"\n"}
    <Same of={made}/>{made}<Same of={held.list}/><Same of={held.first}/>{held.first}{made.length}{"\n"}
    <Fresh n={3}/><Fresh n={4}/>{"\n"}
    <Twice>{inner}</Twice><Twice>{made}</Twice>{inner}{"\n"}
    <box label="b" style={{ maxTokens: 50, overflow: "drop-start" }}>{PARTS}{made}<Same of={made}/></box>{PARTS}{made}
  </>;
}"#;
    let (r, text) = show(src, &enc).unwrap();
    let want = "abcdabcd\nabcdabcd\n121212112\n3xy34xy4\nin12/in1212/12in12\nabcd1212abcd12";
    assert_eq!(text, want);
    let ones: Vec<_> = r.spans.iter().filter(|s| s.label == "one").collect();
    assert_eq!(ones.len(), 13);
    for one in ones {
        assert_eq!(enc.decode(&r.ids[one.start..one.end]).unwrap(), "1");
    }
}

/// Child lists nest up to a limit, whether or not anything else holds them.
#[test]
fn child_lists_nest_up_to_the_same_depth_whoever_holds_them() {
    let enc = enc();
    let nested = |levels: usize, main: &str| {
        let src = format!(
            r#"
function deep() {{ let list = "x"; for (let i = 0; i < {levels}; i++) list = [list]; return list; }}
function Deep() {{ return deep(); }}
function Same({{ of }}) {{ return of; }}
export default function Main() {{ {main} }}"#
        );
        show(&src, &enc).map(|(_, text)| text)
    };
    let mains = [
        r#"return <><Deep/>{"."}</>;"#,
        r#"const list = deep(); return <><Same of={list}/>{"."}{list ? "" : "none"}</>;"#,
    ];
    for main in mains {
        assert_eq!(nested(3, main).unwrap(), "x.");
        assert_eq!(nested(400, main).unwrap(), "x.");
        let error = nested(401, main).unwrap_err();
        assert!(error.contains("child lists nest more than 400 levels"), "{error}");
    }
}

/// Adding to text with tokens in it makes new text. What it was made from stays as it was.
#[test]
fn adding_to_a_fragment_leaves_the_fragments_it_is_made_from() {
    let enc = enc();
    let (_, text) = show(
        r#"
export default function Main() {
  const open = tok.im_start + "a";
  const sums = [open + "b", open + "c" + open, open + (open + "d") + tok.im_end, "x" + tok.im_end + "y" + "z"];
  let kept;
  const last = (kept = open + "e") + "f" + "g";
  const twice = [1, 2].map((n) => open + String(n) + "!");
  let grown = open;
  for (const word of ["i", "j"]) grown = grown + word + open;
  const attempt = (add) => {
    try {
      return add();
    } catch (e) {
      return e.message;
    }
  };
  const failed = [attempt(() => open + "h" + 5), attempt(() => open + "h" + null + "k")];
  return <>{[...sums, open, kept, last, ...twice, grown, ...failed].map((sum) => <>{sum}{"\n"}</>)}</>;
}"#,
        &enc,
    )
    .unwrap();
    assert_eq!(
        text.replace("<|im_start|>", "<")
            .replace("<|im_end|>", ">")
            .lines()
            .collect::<Vec<_>>(),
        [
            "<ab",
            "<ac<a",
            "<a<ad>",
            "x>yz",
            "<a",
            "<ae",
            "<aefg",
            "<a1!",
            "<a2!",
            "<ai<aj<a",
            "cannot add 5 to a token fragment (convert it with String(x) first)",
            "cannot add null to a token fragment (convert it with String(x) first)",
        ]
    );
}

/// One element in the source is a different component each time its variable is.
#[test]
fn an_element_shows_the_component_its_name_stands_for_at_the_time() {
    let enc = enc();
    let (_, text) = show(
        r#"
const Big = ({ n }) => <text>{`big ${n};`}</text>;
const Small = ({ n }) => <text>{`small ${n};`}</text>;
const kinds = { Big, Small };
function Either({ Row, n }) { return <Row n={n} />; }
export default function Main() {
  const held = [Big, Small, Big].map((Row) => (n) => <Row n={n} />);
  let Last = Small;
  const last = () => <Last n={0} />;
  const before = last();
  Last = Big;
  return <>
    {held.map((show, i) => show(i))}{"\n"}
    {[Big, Small, Big].map((Row, i) => <Either Row={Row} n={i} />)}{"\n"}
    {[0, 1].map((n) => <Small n={n} />)}{[0, 1].map((n) => <kinds.Big n={n} />)}{"\n"}
    {before}{last()}
  </>;
}"#,
        &enc,
    )
    .unwrap();
    let rows = "big 0;small 1;big 2;\n";
    assert_eq!(
        text,
        format!("{rows}{rows}small 0;small 1;big 0;big 1;\nsmall 0;big 0;")
    );
}

/// A viewport with no label is named by its path.
#[test]
fn a_path_has_each_elements_key_or_its_place_and_a_failed_element_takes_neither() {
    let enc = enc();
    let (rendered, text) = show(
        r#"
const Port = () => <box overflow="scroll" max_tokens={1}>{"one two three"}</box>;
function Broken() {
  const lost = <><Port /><Port key="k" /></>;
  throw new Error("broken");
}
function attempt(make) {
  try {
    return make();
  } catch (e) {
    return <text>{`[${e.message}]`}</text>;
  }
}
export default function Main() {
  return <>
    {Array.from({ length: 11 }, () => <Port />)}
    <turn><Port /><Port key="k" /></turn>
    <turn key={7}><Port key="k" /><Port /><Port key="é/1" /></turn>
    {attempt(() => <span key="s"><Port /><Broken /></span>)}
    <span key="s"><Port /></span>
    {attempt(() => <span key="s" />)}
    <span><Port /></span>
    {attempt(() => <span><Port /></span>)}
  </>;
}"#,
        &enc,
    )
    .unwrap();
    let paths: Vec<_> = rendered
        .spans
        .iter()
        .filter(|s| s.label == "scroll")
        .map(|s| s.meta["target"].as_str().unwrap().strip_suffix("/box:0").unwrap())
        .collect();
    let first: Vec<_> = (0..11).map(|place| format!("Port:{place}")).collect();
    assert_eq!(paths[..11], first);
    assert_eq!(
        paths[11..],
        [
            "turn:0/Port:0",
            "turn:0/Port#1:k",
            "turn#1:7/Port#1:k",
            "turn#1:7/Port:1",
            "turn#1:7/Port#4:é/1",
            "span#1:s/Port:0",
            "span:1/Port:0",
            "span:2/Port:0",
        ]
    );
    assert!(
        text.contains("[broken]") && text.contains("[duplicate sibling key `s`]"),
        "{text}"
    );
}

/// An agent's renders go on from the tool table of the last one. Each of these screens gives the
/// tools, ids and spans that it gives alone, whichever screen came before it.
#[test]
fn a_screen_has_the_same_tools_whichever_screen_came_before_it() {
    let e = enc();
    let v = view(
        r#"
export default function Main({ text, actions, first }) {
  const act = (a) => <aff label={a.label} target={a.target} tool_name={a.name} description={a.description} args_schema={a.schema ?? { type: "object" }} onRun={() => a.label}>{a.label}</aff>;
  const app = asChatTools(<>{first ? act({ label: "first" }) : ""}{text}{actions.map(act)}</>);
  return <>{JSON.stringify(app.tools)}{"\n"}{app.tree}</>;
}"#,
        &e,
    );
    let (open, close) = (
        json!({"label": "open", "description": "Open it."}),
        json!({"label": "close"}),
    );
    let schema = |keys: [&str; 2]| {
        let fields: serde_json::Map<String, J> = keys
            .iter()
            .map(|k| (k.to_string(), json!({"type": "string"})))
            .collect();
        json!({"type": "object", "properties": fields})
    };
    let with = |field: &str, value: J| {
        let mut action = open.clone();
        action[field] = value;
        action
    };
    let screens = [
        json!({"text": "a", "actions": [open, close]}),
        json!({"text": "another text", "actions": [open, close]}),
        json!({"text": "a", "actions": [close, open]}),
        json!({"text": "a", "actions": [open]}),
        json!({"text": "a", "actions": [open, close, open]}),
        json!({"text": "a", "actions": []}),
        json!({"text": "a", "actions": [with("label", json!("start")), close]}),
        json!({"text": "a", "actions": [with("target", json!("door")), close]}),
        json!({"text": "a", "actions": [with("description", json!("Open.")), close]}),
        json!({"text": "a", "actions": [with("schema", schema(["x", "y"])), close]}),
        json!({"text": "a", "actions": [with("schema", schema(["y", "x"])), close]}),
        json!({"text": "a", "actions": [with("name", json!("door")), close]}),
        // The harness's own name: an error.
        json!({"text": "a", "actions": [with("name", json!("callback")), close]}),
        // An action before them: theirs have other handlers.
        json!({"text": "a", "actions": [open, close], "first": true}),
    ];
    let shown = |screen: &J, cache: &mut RunCache| match render(&v, &e, screen, cache) {
        Ok(r) => (json!(r.ids), json!(r.spans)),
        Err(error) => (json!(crate::error_message(&error)), J::Null),
    };
    let alone: Vec<_> = screens.iter().map(|s| shown(s, &mut RunCache::new(true))).collect();
    let errors = alone.iter().filter(|(_, spans)| spans.is_null());
    let errors: Vec<_> = errors.map(|(error, _)| error.as_str().unwrap()).collect();
    let named = "a tool cannot be named `callback`: the harness uses that name for its own callbacks";
    assert_eq!(errors, [named]);
    for (before, b) in screens.iter().enumerate() {
        for (screen, s) in screens.iter().enumerate() {
            let mut cache = RunCache::new(true);
            shown(b, &mut cache);
            for again in 0..2 {
                assert_eq!(shown(s, &mut cache), alone[screen], "{screen} after {before}, {again}");
            }
        }
    }
}

/// An agent's render uses the spans of its last render's actions again where they say the same. On
/// each of these screens the actions say what they say when it is rendered alone, whichever screen
/// came before it, down to the order of their fields.
#[test]
fn an_action_says_the_same_whichever_screen_came_before_it() {
    let e = enc();
    let v = view(
        r#"
function declared(query, page) {}
const RUN = {
  none: () => {},
  one: (value) => {},
  other: (text) => {},
  two: (value, page) => {},
  named: (id, limit) => {},
  defaults: ({ id = 0, limit = 3 }) => {},
  declared,
  optional: ({ id, limit = 3 }) => {},
  required: ({ id, limit }) => {},
  renamed: ({ key, limit = 3 }) => {},
};
function Action({ label, attrs, schema, run, close, timer }) {
  const given = schema === undefined ? attrs : { ...attrs, args_schema: schema };
  if (run === undefined) return <aff label={label} {...given}>{"[plain]"}</aff>;
  if (timer) return <span label={label} {...given} onInterval={RUN[run]}>{"[timed]"}</span>;
  if (close === undefined) return <aff label={label} {...given} onRun={RUN[run]}>{"[run]"}</aff>;
  return <aff label={label} {...given} onRun={RUN[run]} onClose={RUN[close]}>{"[both]"}</aff>;
}
export default function Main({ text, actions }) {
  return <>{text}{actions.map(a => <Action {...a} />)}{"\n"}</>;
}"#,
        &e,
    );
    let door = json!({"label": "door", "attrs": {"description": "Open it.", "after": 1}, "run": "optional"});
    let bell = json!({"label": "bell", "attrs": {}, "run": "none"});
    let with = |fields: &[(&str, J)]| {
        let mut action = door.clone();
        for (field, value) in fields {
            action[field] = value.clone();
        }
        json!([action, bell])
    };
    let mut nameless = door.clone();
    nameless.as_object_mut().unwrap().remove("label");
    let mut screens = vec![
        json!([door, bell]),
        json!([bell, door]),
        json!([door]),
        json!([bell, door, bell]),
        json!([]),
        with(&[("label", json!("gate"))]),
        with(&[("label", json!(["door"]))]),
        with(&[("label", json!(["gate"]))]),
        with(&[("label", J::Null)]),
        json!([nameless, bell]),
        with(&[("timer", json!(true))]),
        with(&[("close", json!("none"))]),
        with(&[("close", json!("one"))]),
        // What an `<aff>` with no handler says is its attributes, here under a handler's names.
        json!([{"label": "run", "attrs": {
            "target": "door", "params": ["id", "limit"], "required_params": ["id"], "object_param": false,
            "number": 0, "props": {"label": "door", "description": "Open it.", "after": 1},
        }}, bell]),
    ];
    let runs = [
        "none", "one", "other", "two", "named", "defaults", "declared", "required", "renamed",
    ];
    screens.extend(runs.map(|run| with(&[("run", json!(run))])));
    let attrs = [
        json!({"after": 1, "description": "Open it."}),
        json!({"description": "Close it.", "after": 1}),
        json!({"description": "Open it."}),
        json!({"description": "Open it.", "every": 1}),
        json!({"description": "Open it.", "after": 1.5}),
        json!({"description": "Open it.", "after": "1"}),
        json!({"description": "Open it.", "after": true}),
        json!({"description": "Open it.", "after": 0.0}),
        json!({"description": "Open it.", "after": -0.0}),
        json!({"description": "Open it.", "after": 1, "every": 2}),
        json!({"description": "Open it.", "after": 1, "default": {"a": 1, "b": [1, 2]}}),
        json!({"description": "Open it.", "after": 1, "default": {"b": [1, 2], "a": 1}}),
        json!({"description": "Open it.", "after": 1, "default": {"a": 1, "b": [1, 2, 3]}}),
        json!({"description": "Open it.", "after": 1, "items": [1, 2]}),
        json!({"description": "Open it.", "after": 1, "items": [1, 3]}),
    ];
    screens.extend(attrs.map(|attrs| with(&[("attrs", attrs)])));
    let schemas = [
        json!({"type": "object", "properties": {"id": {"type": "string"}, "limit": {"type": "integer"}}}),
        json!({"type": "object", "properties": {"limit": {"type": "integer"}, "id": {"type": "string"}}}),
        json!({"type": "object", "properties": {"id": {"type": "string"}, "limit": {"type": "number"}}}),
        json!({"type": "object", "properties": {"id": {"type": "string"}}}),
    ];
    screens.extend(schemas.map(|schema| with(&[("schema", schema)])));

    let render = |text: &str, actions: &J, cache: &mut RunCache| {
        let page = json!({"text": text, "actions": actions});
        self::render(&v, &e, &page, cache).unwrap()
    };
    let shown = |r: &Rendered| (r.ids.clone(), json!(r.spans).to_string());
    let alone: Vec<_> = screens
        .iter()
        .map(|s| shown(&render("a", s, &mut RunCache::new(true))))
        .collect();
    let different: std::collections::HashSet<_> = alone.iter().collect();
    assert_eq!(different.len(), screens.len(), "two screens say the same");
    for before in &screens {
        for (screen, alone) in screens.iter().zip(&alone) {
            let mut cache = RunCache::new(true);
            render("a", before, &mut cache);
            assert_eq!(
                shown(&render("a", screen, &mut cache)),
                *alone,
                "{screen} after {before}"
            );
        }
    }
}

/// The metadata of a turn, of the history and of a `<span>` is its attributes, whichever ones came
/// before it.
#[test]
fn a_turn_says_its_own_attributes_whichever_turns_came_before_it() {
    let e = enc();
    let source = r#"
function Part({ kind, label, attrs, text }) {
  const given = { ...attrs, run: () => 1, body: <text>{"body"}</text> };
  if (kind === "turn") return <turn {...given}>{text}</turn>;
  if (kind === "history") return <history {...given}>{text}</history>;
  if (label === undefined) return <span {...given}>{text}</span>;
  return <span label={label} {...given}>{text}</span>;
}
export default function Main({ parts }) {
  return <>{parts.map((part) => <Part {...part} text="x" />)}</>;
}"#;
    let plain = view(source, &e);
    // Under a rule by position, layout counts the results of a history.
    let sheet = "result:nth-last(n+2 / 1) { max-tokens: 1tok; }";
    let graded = format!("import \"./graded.tss\";\n{source}");
    let graded = load(&[("app.tsx", &graded), ("graded.tss", sheet)], &e).unwrap();
    let mut parts = vec![];
    for attrs in [
        json!({}),
        json!({"role": "user"}),
        json!({"role": "assistant"}),
        json!({"kind": "user"}),
        json!({"role": "user", "n": 1}),
        json!({"n": 1, "role": "user"}),
        json!({"role": "user", "n": 1.5}),
        json!({"role": "user", "n": "1"}),
        json!({"role": "user", "n": true}),
        json!({"role": "user", "n": null}),
        json!({"role": "user", "n": {"a": [1, 2]}}),
        json!({"role": "user", "n": {"a": [1, 3]}}),
        json!({"graded": false}),
        json!({"graded": true}),
    ] {
        parts.push(json!({"kind": "turn", "attrs": attrs}));
        parts.push(json!({"kind": "history", "attrs": attrs}));
        parts.push(json!({"kind": "span", "attrs": attrs}));
        for label in ["turn", "history", "é"] {
            parts.push(json!({"kind": "span", "label": label, "attrs": attrs}));
        }
    }
    for (view, graded) in [(&plain, false), (&graded, true)] {
        let says = |cache: &mut RunCache, parts: &[&J]| -> Vec<(String, String)> {
            let page = render(view, &e, &json!({"parts": parts}), cache).unwrap();
            page.spans
                .iter()
                .map(|s| (s.label.to_string(), s.meta.to_string()))
                .collect()
        };
        let own = |part: &J| {
            let kind = part["kind"].as_str().unwrap();
            let label = if kind == "span" {
                part["label"].as_str().unwrap_or("")
            } else {
                kind
            };
            let mut attrs = part["attrs"].clone();
            if graded && kind == "history" {
                attrs["graded"] = json!(true);
            }
            let meta = if attrs == json!({}) { J::Null } else { attrs };
            (label.to_string(), meta.to_string())
        };
        for before in &parts {
            // In one page, and from one page of an agent to the next.
            let mut cache = RunCache::new(true);
            let page: Vec<_> = parts.iter().flat_map(|part| [before, part]).collect();
            let said: Vec<_> = page.iter().map(|part| own(part)).collect();
            assert_eq!(says(&mut cache, &page), said, "after {before}");
            assert_eq!(says(&mut cache, &[before]), [own(before)]);
            for part in &parts {
                assert_eq!(says(&mut cache, &[part]), [own(part)], "a page after {before}");
            }
        }
    }
}

/// The control tokens that `laidText` lists are the caller's: changing them changes nothing that a
/// later read gives, in the same render or in the agent's next.
#[test]
fn changing_the_controls_of_a_read_leaves_later_reads_as_they_are() {
    let e = enc();
    let v = view(
        r#"
export default function Main() {
  const content = <>{tok.im_start}{"a"}{tok.im_end}</>;
  const read = () => laidText(content).controls;
  const first = read();
  const was = JSON.stringify(first);
  first[0][0] = 7;
  first[0][1] = "mine";
  first.pop();
  return [was, JSON.stringify(first), JSON.stringify(read())].join(" ");
}"#,
        &e,
    );
    let mut cache = RunCache::new(true);
    let both = r#"[[0,"<|im_start|>"],[13,"<|im_end|>"]]"#;
    for _ in 0..2 {
        let r = render(&v, &e, &json!({}), &mut cache).unwrap();
        assert_eq!(e.decode(&r.ids).unwrap(), format!(r#"{both} [[7,"mine"]] {both}"#));
    }
}
