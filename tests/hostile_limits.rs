//! Input made to break a program, or to make it work without end, is refused with an error or laid
//! out as something small: sizes a file or a rule claims, links that lead back, arguments that are
//! missing, options a template does not have, and programs that nest or grow too far.
use crate::tokenizer;
use affordance::chat_render::{ChatRenderer, Options, RenderError};
use affordance::emit::RunCache;
use affordance::{View, state_from_json};
use serde_json::{Value as J, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A directory of the test's own, gone with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        // (Tests run side by side, some under one name.)
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let (process, n) = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(format!("aff-hostile-{name}-{process}-{n}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a program renders as text, or its error without the places it came from.
fn render(name: &str, source: &str) -> Result<String, String> {
    let dir = Scratch::new(name);
    let app = dir.write("app.tsx", source);
    let enc = crate::shared::tokenizer(tokenizer::path());
    let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap().naive_utc();
    let said = |e: String| affordance::error_message(&e).to_string();
    let view = View::load(&app, "Main", &enc).map_err(said)?;
    let state = state_from_json(&json!({}), &json!({}));
    let rendered = view.render(&enc, state, &mut RunCache::new(false), now).map_err(said)?;
    enc.tok.decode(&rendered.ids, false).map_err(|e| e.to_string())
}

/// What `run` gives. It has far longer than it takes to refuse something, and one that has no end
/// fails the test it is in, which would otherwise wait for it.
fn at_once<T: Send + 'static>(what: &str, run: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(run());
    });
    let most = std::time::Duration::from_secs(10);
    answer.recv_timeout(most).unwrap_or_else(|e| panic!("{what}: {e}"))
}

/// The `src` of a PNG whose header claims a size, and which holds nothing else.
fn png(width: u32, height: u32) -> String {
    let mut file = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    file.extend(width.to_be_bytes());
    file.extend(height.to_be_bytes());
    format!("data:image/png;base64,{}", affordance::media::base64_encode(&file))
}

/// What a picture of a claimed size is laid out as, under a rule: its tokens, its alt text or an
/// error.
fn picture(width: u32, height: u32, rule: &J) -> Result<String, String> {
    let source = format!(
        "export default function Main() {{ return <><img t=\"<|user|>\" src=\"{}\" alt=\"a strip\" metrics={{{rule}}}/></>; }}",
        png(width, height)
    );
    render("picture", &source)
}

#[test]
fn a_picture_of_any_claimed_size_is_laid_out_or_stands_as_its_alt_text() {
    let lines = json!({"kind": "padgrid", "start": "text:[", "pad": "text:.", "end": "text:]"});
    assert_eq!(picture(32, 64, &lines).unwrap(), "[64*32\n.\n.\n]");
    // A row of cells for every 32 pixels of a height of four billion.
    assert_eq!(picture(1, u32::MAX, &lines).unwrap(), "a strip");
    // (The largest whole number a program can write.)
    let most = (1u64 << 53) - 1;
    for rule in [
        // More tokens than a layout may have, and counts that do not fit 64 bits.
        json!({"kind": "fixed", "tokens": 268_435_457u64}),
        json!({"kind": "fixed", "tokens": most}),
        json!({"kind": "shape", "most": most}),
        json!({"kind": "grid", "cell": 1, "min": most, "max": most}),
        json!({"kind": "ovis_grid", "cell": 1, "min": 1, "max": most, "wrap": most}),
        json!({"kind": "patches", "patch": 1, "limit": most}),
        json!({"kind": "rows", "cell": 1, "longest": most, "row_end": "<|user|>", "end": "<|user|>"}),
        json!({"kind": "dyntiles", "tile": 1, "per_tile": most, "min_tiles": 1, "max_tiles": 100_000}),
    ] {
        assert_eq!(picture(u32::MAX, u32::MAX, &rule).unwrap(), "a strip", "{rule}");
    }
    // Every grid of the most tiles a rule may ask for is tried.
    for rule in [
        json!({"kind": "cohere2", "tile": most, "max_tiles": 100_000, "per_tile": most}),
        json!({"kind": "overlap_crops", "crop": u32::MAX, "patch": 1 << 16, "max_crops": 100_000, "pool": 1}),
    ] {
        assert_eq!(picture(1_000_000, 1_000_000, &rule).unwrap(), "a strip", "{rule}");
    }
}

/// A size that the app states is the layout's, and is no more than a layout may have.
#[test]
fn a_stated_size_that_no_layout_may_have_is_not_made() {
    let source = |element: &str| format!("export default function Main() {{ return <>{element}</>; }}");
    for tag in ["img", "audio", "video"] {
        for size in [268_435_457u64, 1 << 40, (1 << 53) - 1] {
            let element = format!("<{tag} tok_size={{{size}}} t=\"<|user|>\" alt=\"a strip\"/>");
            assert_eq!(render("stated", &source(&element)).unwrap(), "a strip", "{tag} {size}");
        }
    }
    let padded = "<box tok_size={9007199254740991} pad=\"<|user|>\">text</box>";
    let error = render("stated", &source(padded)).unwrap_err();
    assert!(error.contains("RangeError: Invalid content size"), "{error}");
}

#[test]
fn a_size_rule_that_would_divide_by_nothing_or_cut_too_many_tiles_is_an_error() {
    // 2^32 cut to 32 bits is zero.
    let past = 1u64 << 32;
    let names = json!({"start": "", "end": "", "patch": "", "global": "", "col_sep": "", "row_sep": "", "marker": "", "thumbnail": ""});
    let sizes = json!({"cell": 32, "tile": 448, "per_tile": 256, "min": 1, "max": 65536, "split_over": 0, "min_tiles": 1,
        "max_tiles": 4, "patch": 14, "downsample": 3, "max_tokens": 1024, "min_pixels": 1, "longest": 1540});
    let rule = |kind: &str, key: &str, value: u64| {
        let mut rule = names.clone();
        for (k, v) in sizes.as_object().unwrap() {
            // (A canvas names its patch token; the other rules' patch is a size.)
            if !(kind == "canvas" && k == "patch") {
                rule[k] = v.clone();
            }
        }
        rule["kind"] = json!(kind);
        rule[key] = json!(value);
        rule
    };
    for (kind, key) in [
        ("canvas", "tile"),
        ("dyntiles", "tile"),
        ("ovis_grid", "cell"),
        ("lines", "patch"),
        ("lines", "downsample"),
        ("rows", "cell"),
        ("tiles", "cell"),
        ("tiles", "tile"),
    ] {
        for value in [0, past] {
            let error = picture(640, 480, &rule(kind, key, value)).unwrap_err();
            let wanted = format!("media metrics need `{key}` above zero and at most 4294967295");
            assert!(error.contains(&wanted), "{kind} {key} {value}: {error}");
        }
    }
    for (rule, wanted) in [
        (
            json!({"kind": "marked_grid", "cell": past, "min": 1, "max": 65536, "start": "", "end": ""}),
            "`cell` must be above zero and at most 4294967295",
        ),
        (
            json!({"kind": "overlap_crops", "crop": past + 378}),
            "crop must be a whole number of at most 4294967295",
        ),
        (
            json!({"kind": "overlap_crops", "crop": u32::MAX, "patch": 1, "pool": 1}),
            "rows of patches, over 100000",
        ),
    ] {
        let error = picture(640, 480, &rule).unwrap_err();
        assert!(error.contains(wanted), "{rule}: {error}");
    }
    for kind in ["canvas", "dyntiles", "tiles", "cohere2", "overlap_crops"] {
        for value in [100_001, past, (1 << 53) - 1] {
            let error = picture(640, 480, &rule(kind, "max_tiles", value)).unwrap_err();
            assert!(
                error.contains("a picture is cut into at most 100000 tiles"),
                "{kind} {value}: {error}"
            );
        }
    }
}

#[test]
fn a_program_that_grows_or_nests_without_end_is_an_error() {
    let deep = |open: &str, inside: &str, close: &str| {
        format!(
            "return <>{{{}{inside}{}}}</>;",
            open.repeat(100_000),
            close.repeat(100_000)
        )
    };
    let depth = "source nesting exceeds 256 levels";
    let string = "RangeError: Invalid string length";
    let array = "RangeError: Invalid array length";
    let calls = "RangeError: Maximum call stack size exceeded";
    let regex = "SyntaxError: invalid regular expression";
    let parts = "RangeError: a part of the prompt nests more than 400 levels";
    for (body, error) in [
        (deep("(", "1", ")").as_str(), depth),
        (&deep("[", "", "]"), depth),
        (&deep("- ", "1", ""), depth),
        (&deep("<>", "", "</>"), depth),
        ("function f() { return f(); } return f();", calls),
        ("return JSON.parse('['.repeat(100000));", calls),
        (
            "try { while (true) {} } catch (e) { return 'caught'; } return 'done';",
            "out of fuel",
        ),
        ("let s = 'x'; for (;;) s += s; return s;", string),
        ("return 'x'.repeat(1e10);", string),
        ("return 'x'.padStart(1e12);", string),
        ("return 'x'.repeat(-1);", "RangeError: Invalid count value"),
        ("return Array(1e10).join();", array),
        ("return Array(-1).join();", array),
        (
            "const a = []; a[4294967290] = 1; return a.join();",
            "sparse arrays are not supported",
        ),
        (
            "const a = []; a.length = 4294967295; return a.join();",
            "sparse arrays are not supported",
        ),
        (
            "const a = {}; a.a = a; return JSON.stringify(a);",
            "TypeError: Converting circular structure to JSON",
        ),
        ("const a = []; a.push(a); return publisherCheck([a], []).digest;", parts),
        (
            "const a = []; a.push(a); return publisherCheck([{laid: a}], []).digest;",
            parts,
        ),
        (
            "let a = {}; for (let i = 0; i < 100000; i++) a = {content: a}; return publisherCheck([a], []).digest;",
            parts,
        ),
        ("return new RegExp('('.repeat(100000)).source;", regex),
        ("return new RegExp('a{1000}{1000}{1000}').source;", regex),
    ] {
        let start = body.chars().take(60).collect::<String>();
        let said = render("program", &format!("export default function Main() {{ {body} }}")).unwrap_err();
        assert!(
            said.contains(error),
            "{start}: {}",
            said.chars().take(200).collect::<String>()
        );
    }
    // A pattern that a backtracking matcher would try in 2^5000 ways.
    let patterns = "const a = 'a'.repeat(5000); return `${/(a+)+b/.test(a)} ${/^(([a-z])+.)+[A-Z]([a-z])+$/.test(a)}`;";
    let said = render("program", &format!("export default function Main() {{ {patterns} }}"));
    assert_eq!(said.unwrap(), "false false");
}

/// What a program repeats is shared until it is read or laid out as one text, which would take all the
/// memory there is.
#[test]
fn a_program_that_makes_more_text_than_memory_holds_is_an_error() {
    let string = "RangeError: Invalid string length";
    let content = "RangeError: Invalid content size";
    for (body, error) in [
        ("return s.replace('x', \"$'\".repeat(100000));", string),
        ("return s.replace(/x/, '$`$&$\\''.repeat(100000));", string),
        ("return s.replaceAll('x', s);", string),
        ("return (<>{Array(100000).fill(s)}</>).includes('y');", content),
        ("return textContent(<>{Array(100000).fill(s)}</>);", content),
        ("return laidText(Array(100000).fill(s));", content),
        ("return <>{Array(100000).fill(s)}</>;", content),
        ("return Array(100000).fill(s);", content),
        ("let a = <>{'x'}</>; for (;;) a = <>{a}{a}</>;", content),
        ("let a = <><tok.user/></>; for (;;) a = a + a;", content),
        (
            "const a = tokens(Array(1000000).fill(5)); return <>{Array(100000).fill(a)}</>;",
            content,
        ),
    ] {
        let source = format!("export default function Main() {{ const s = 'x'.repeat(1000000); {body} }}");
        let said = render("repeats", &source).unwrap_err();
        assert!(
            said.contains(error),
            "{body}: {}",
            said.chars().take(200).collect::<String>()
        );
    }
}

/// Forty-one lists that take no memory, and that come to two million million values when each is
/// gone through wherever it stands.
const SHARED: &str = "let a = []; for (let i = 0; i < 40; i++) a = [a, a];";

/// A list that shares its lists is small until it is written out or laid out, where it would take all
/// the time there is, though nothing in it is ever written.
#[test]
fn a_value_that_shares_its_lists_is_refused_where_it_would_be_written_out() {
    let large = "RangeError: Invalid value size";
    let fuel = "out of fuel";
    for (body, error) in [
        ("return publisherCheck([a], []).digest;", large),
        ("return publisherCheck([{laid: a}], []).digest;", large),
        ("return publisherCheck([{held: a}], []).digest;", large),
        ("return <>{a}</>;", large),
        ("return a;", large),
        ("return <box>{a}</box>;", large),
        ("const C = ({children}) => <>{children}</>; return <C>{a}</C>;", large),
        ("const C = () => a; return <C/>;", large),
        ("return textContent(a);", large),
        ("return laidText(<>{a}</>).text;", large),
        ("return JSON.stringify(a);", large),
        ("return JSON.stringify({a}, null, 2);", large),
        ("return JSON.stringify(a, (key, value) => value);", fuel),
        ("return formatJSON(a);", large),
        ("return formatPythonRepr(a);", large),
        ("return String(a);", large),
        ("return `${a}`;", large),
        ("return a.join('');", large),
        ("return String(a == 'x');", large),
        ("return String(countTokens(a));", large),
        ("return String(a.flat(Infinity).length);", fuel),
        ("return <span label=\"x\" data={a}>.</span>;", large),
        ("return <aff label=\"x\" data={a}>.</aff>;", large),
        (
            "return <box label=\"x\" args_schema={{a}} onRun={() => null}>.</box>;",
            large,
        ),
        ("const [kept] = useState(a); return String(kept.length);", large),
        // Objects that share objects come to as many.
        (
            "let m = {}; for (let i = 0; i < 40; i++) m = {x: m, y: m}; return JSON.stringify(m);",
            large,
        ),
    ] {
        let source = format!("export default function Main() {{ {SHARED} {body} }}");
        let said = at_once(body, move || render("shared", &source)).unwrap_err();
        assert!(
            said.contains(error),
            "{body}: {}",
            said.chars().take(200).collect::<String>()
        );
    }
    // A program can catch the error, and what does not go through the value takes it.
    for (body, text) in [
        (
            "try { return JSON.stringify(a); } catch (e) { return e.name; }",
            "RangeError",
        ),
        ("console.log(a); return 'said';", "said"),
        ("return `${structuredClone(a).length} ${[...a, ...a].length}`;", "2 4"),
        ("return JSON.stringify({a, b: 1}, ['b']);", "{\"b\":1}"),
        // Ten thousand lists of a hundred are fewer values than one may come to.
        (
            "const b = Array(10000).fill(Array(100).fill(1)); return `${JSON.stringify(b).length} ${String(b).length}`;",
            "2020001 1999999",
        ),
    ] {
        let source = format!("export default function Main() {{ {SHARED} {body} }}");
        assert_eq!(
            at_once(body, move || render("shared", &source)).unwrap(),
            text,
            "{body}"
        );
    }
}

/// The same where a handler hands a value to its host: its state, and what it asks for or says.
#[test]
fn a_value_that_shares_its_lists_is_refused_where_a_handler_hands_it_over() {
    for body in [
        "return {kept: a};",
        "harness.send('agent', a);",
        "harness.send('agent', {a});",
        "await harness.machine.call({cmd: a});",
        "harness.stop(a);",
        "harness.stop({reason: a});",
        "await harness.store.put({key: 'k', value: a});",
    ] {
        let source = format!(
            "export default function Main() {{
              return <box label=\"go\" onRun={{async () => {{ {SHARED} {body} }}}}>.</box>;
            }}"
        );
        let run = move || {
            let dir = Scratch::new("hands-over");
            let app = dir.write("app.tsx", &source);
            let enc = crate::shared::tokenizer(tokenizer::path());
            let now = chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap().naive_utc();
            let view = View::load(&app, "Main", &enc).unwrap();
            let state = state_from_json(&json!({}), &json!({}));
            let handled = view.act_effects(&enc, state, now, "run", 0, &json!({}), &json!({}), vec![]);
            handled
                .map(|_| ())
                .map_err(|e| affordance::error_message(&e).to_string())
        };
        let said = at_once(body, run).unwrap_err();
        assert!(said.contains("RangeError: Invalid value size"), "{body}: {said}");
    }
}

/// What a program adds to a fragment counts before it is copied into a new one, whichever side it
/// is on.
#[test]
fn a_fragment_and_what_is_added_to_it_are_weighed_together() {
    // A run of ids weighs four bytes for each: 134 runs of a million are just under the most.
    let near = "const ids = tokens(Array(1000000).fill(5)); const near = <>{Array(134).fill(ids)}</>;
        const text = 'x'.repeat(1000000);";
    for (sum, fits) in [
        ("near + 'x'", true),
        ("'x' + near", true),
        ("near + <tok.user/>", true),
        ("near + text", false),
        ("text + near", false),
        ("near + <>{text}</>", false),
        ("near + near", false),
        ("near + ids", false),
    ] {
        let source = format!(
            "export default function Main() {{
              {near}
              try {{ const sum = {sum}; return 'fits'; }} catch (e) {{ return `${{e.name}}: ${{e.message}}`; }}
            }}"
        );
        let said = at_once(sum, move || render("weighed", &source)).unwrap();
        let expected = if fits {
            "fits"
        } else {
            "RangeError: Invalid content size: its text and tokens take more than 536870888 bytes"
        };
        assert!(said.contains(expected), "{sum}: {said}");
    }
}

/// A component takes about five times as long as a plain call, and counts as that many steps.
#[test]
fn a_component_counts_as_the_calls_it_takes_as_long_as() {
    // Seven of the ten million steps a render has are taken by plain calls: one for each, and one
    // for the function around it.
    let then = |body: &str, times: u32| {
        let source = format!(
            "function C() {{ return null; }}
            export default function Main() {{
              Array(3500000).fill(0).forEach(() => {{ C(); }});
              Array({times}).fill(0).forEach(() => {{ {body}; }});
              return 'done';
            }}"
        );
        render("components", &source)
    };
    assert_eq!(then("C()", 1_490_000).unwrap(), "done");
    assert_eq!(then("<C/>", 490_000).unwrap(), "done");
    let error = then("<C/>", 510_000).unwrap_err();
    assert!(error.contains("out of fuel"), "{error}");
}

/// What a program's source is read as is sometimes told only by its end. However deep such text nests,
/// it is read about once for each level, not twice as often for each.
#[test]
fn a_source_that_nests_what_only_its_end_explains_loads_at_once() {
    let shapes = [
        // Parameters or a parenthesis before a `:`; a return type or the other choice after it.
        ("(a ? (b = ", ") : 1)"),
        ("(a ? (b) : (c = ", "))"),
        ("(a ? (b = ", ", 1) : 2)"),
        // A component's props, or a parameter that is taken apart.
        ("(({a = ", "}, b) => a)"),
        ("(({a = ", "}: {a: string}, b) => a)"),
        // Type arguments or a comparison.
        ("a<(b = ", ")"),
        // Targets of an assignment or an array, and what a loop declares.
        ("(() => { [a[", "], b].length; })"),
        ("(() => { [() => { ", " }].length; })"),
        ("(() => { for (let {a = ", "} = {}, i = 0; i < 1; i++) {} })"),
        ("(() => { switch (a) { case (b = ", "): break; } })"),
        // Several at once.
        ("(a ? (b = ({c = a<(d = ", ")}, e) => (() => { [c].length; })) : 1)"),
    ];
    // No program: `async` before what is no arrow function is a call, which has no named arguments.
    let refused = [("(a ? async (b = ", ") : 1)")];
    // So many levels of any of them are a program. (A level of the longest takes thirteen of the 256
    // that a source has.)
    const PROGRAM: usize = 16;
    let dir = Scratch::new("ambiguous");
    for (open, close) in shapes.into_iter().chain(refused) {
        let program = !refused.contains(&(open, close));
        for depth in [8, PROGRAM, 30, 60, 2000] {
            let nested = format!("{}1{}", open.repeat(depth), close.repeat(depth));
            for (end, whole) in [("", true), ("}", false)] {
                let source = format!(
                    "export default function Main() {{ let a = 0, b = 0, c = 0; const v = () => {nested}{end}; return 'ok'; }}"
                );
                let app = dir.write("app.tsx", &source);
                // It takes about a millisecond, and reading each level twice would double that sixty
                // times. (The best of a few: other work on the machine is not the parser's.)
                let most = std::time::Duration::from_secs(1);
                let (best, loaded) = at_once(&format!("{open}1{close} {depth} deep"), move || {
                    let enc = crate::shared::tokenizer(tokenizer::path());
                    let load = || {
                        let start = std::time::Instant::now();
                        let loaded = View::load(&app, "Main", &enc).map(drop);
                        (start.elapsed(), loaded)
                    };
                    let mut tries = (0..5).map(|_| load());
                    let first = tries.next().expect("one of five");
                    if first.0 < most {
                        first
                    } else {
                        tries.min_by_key(|(took, _)| *took).expect("four more")
                    }
                });
                assert!(best < most, "{open}1{close} {depth} deep took {best:?}");
                match loaded {
                    Ok(()) => assert!(
                        program && whole && depth < 2000,
                        "{open}1{close} {depth} deep is no program"
                    ),
                    // (A program may nest deeper than one can.)
                    Err(error) => assert!(
                        !program || !whole || depth > PROGRAM,
                        "{open}1{close} {depth} deep: {error}"
                    ),
                }
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn linting_reads_a_directory_once_whatever_links_lead_to_it() {
    use std::os::unix::fs::symlink;
    let dir = Scratch::new("lint");
    // Two links back to the top, and two in each of thirty directories to the next one: 2^30 ways
    // to the last.
    for link in ["one", "two"] {
        symlink(&dir.0, dir.0.join(link)).unwrap();
    }
    for i in 0..30 {
        std::fs::create_dir(dir.0.join(format!("d{i}"))).unwrap();
        for link in ["x", "y"] {
            symlink(format!("../d{}", i + 1), dir.0.join(format!("d{i}/{link}"))).unwrap();
        }
    }
    let last = dir.write("d30/a.tsx", "export const n = len('abc');");
    let found = affordance::lint::lint_paths(std::slice::from_ref(&dir.0));
    let files: Vec<&str> = found.iter().map(|f| f.file.as_str()).collect();
    assert_eq!(files, [last.to_str().unwrap()]);
    // A directory that only a link leads to is read, by the link's name.
    let outside = Scratch::new("lint-outside");
    outside.write("b.tsx", "export const n = len('abc');");
    symlink(&outside.0, dir.0.join("three")).unwrap();
    let found = affordance::lint::lint_paths(std::slice::from_ref(&dir.0));
    assert!(
        found.iter().any(|f| Path::new(&f.file) == dir.0.join("three/b.tsx")),
        "{found:?}"
    );
    assert_eq!(found.len(), 2);
}

fn command(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_affordance"));
    command.env("AFFORDANCE_ROOT", root).args(args).output().unwrap()
}

#[test]
fn a_development_command_that_cannot_run_says_why_and_fails() {
    let dir = Scratch::new("commands");
    let refused = |args: &[&str], why: &str| {
        let out = command(&dir.0, args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {said}");
        assert!(said.starts_with("ERROR ") && said.contains(why), "{args:?}: {said}");
        assert!(!said.contains("panicked"), "{args:?}: {said}");
    };
    let case = ["render-case", "--model", "m", "--case", "c"];
    refused(&["render-case"], "missing --model");
    refused(&["render-case", "--model", "m"], "missing --case");
    // Outside a source checkout.
    refused(&case, "views/index.json");
    refused(&["bench"], "set AFFORDANCE_ROOT");
    for (index, why) in [
        ("{", "views/index.json"),
        ("[]", "not an object of models"),
        (r#"{"m": {"entry": "Main"}}"#, "\"m\" has no `view`"),
        (r#"{"m": {"view": "app.tsx"}}"#, "\"m\" has no `entry`"),
        (
            r#"{"other": {"view": "app.tsx", "entry": "Main"}}"#,
            "\"m\" is not a model",
        ),
    ] {
        dir.write("views/index.json", index);
        refused(&case, why);
    }
    dir.write("views/index.json", r#"{"m": {"view": "app.tsx", "entry": "Main"}}"#);
    refused(&case, "ref/tokenizers/m.json");
    refused(&["bench"], "ref/tokenizers/m.json");
    std::fs::create_dir_all(dir.0.join("ref/tokenizers")).unwrap();
    std::fs::copy(tokenizer::path(), dir.0.join("ref/tokenizers/m.json")).unwrap();
    dir.write("ref/tokenizers/m.special.json", "{}");
    refused(&case, "app.tsx");
    dir.write("views/app.tsx", "export function Main() { return 'ok'; }");
    refused(&case, "ref/cases_dev.json");
    for cases in ["{}", "[]"] {
        dir.write("ref/cases_dev.json", cases);
        refused(&case, "no case \"c\"");
    }
    dir.write("ref/cases_dev.json", "{}");
    refused(&["check"], "not an array of cases");
    dir.write("ref/out/dev/m.json", r#"{"c": {"ids": ["x"]}}"#);
    refused(&["bench"], "not an array of cases");
    dir.write("ref/cases_dev.json", r#"[{"id": "c", "messages": []}]"#);
    refused(&["bench"], "are not token ids");
    for threads in ["x", "0", "1,,2", "-1"] {
        refused(
            &["bench", "--threads", threads],
            "--threads needs whole numbers above zero",
        );
    }
    std::fs::remove_file(dir.0.join("views/index.json")).unwrap();
    refused(&["check"], "views/index.json");
}

#[test]
fn a_chat_view_that_does_not_go_on_from_the_last_message_refuses_to_be_asked_to() {
    let dir = Scratch::new("chat");
    let ignores = "export default function Main({ messages }) { return messages.map(m => m.content + '.'); }";
    let reads = "export default function Main({ messages, continue_final_message }) {
        return messages.map((m, i) => m.content + (continue_final_message && i === messages.length - 1 ? '' : '.'));
    }";
    let enc = crate::shared::tokenizer(tokenizer::path());
    let renderer = |name: &str, source: &str| {
        let mut options = Options::new(dir.write(name, source), "Main", tokenizer::path());
        options.workers = 1;
        let renderer = ChatRenderer::json(options).unwrap();
        let enc = enc.clone();
        move |kwargs: J| {
            let messages = [
                json!({"role": "user", "content": "a"}),
                json!({"role": "assistant", "content": "b"}),
            ];
            renderer
                .render(&messages, None, &kwargs)
                .map(|ids| enc.tok.decode(&ids, false).unwrap())
        }
    };
    let (ignores, reads) = (renderer("ignores.tsx", ignores), renderer("reads.tsx", reads));
    for off in [
        json!({}),
        json!({"continue_final_message": false}),
        json!({"continue_final_message": null}),
    ] {
        assert_eq!(ignores(off.clone()).unwrap(), "a.b.", "{off}");
        assert_eq!(reads(off).unwrap(), "a.b.");
    }
    let on = json!({"continue_final_message": true});
    assert_eq!(reads(on.clone()).unwrap(), "a.b");
    let Err(RenderError::Failed(why)) = ignores(on) else {
        panic!("the option was ignored")
    };
    assert!(why.contains("continue_final_message is not supported"), "{why}");
    // The conversation is rendered as before after that.
    assert_eq!(ignores(json!({})).unwrap(), "a.b.");
}
