//! What holds for every app source, tried on generated programs that mean nothing and on sources
//! that are no program: each renders or says why it does not, and the same way each time.
use crate::tokenizer;
use affordance::View;
use affordance::emit::{Encoder, RunCache};
use affordance_test_support::tape::{Tape, check};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const NAMES: [&str; 8] = ["a", "b", "c", "f", "o", "s", "x", "y"];
const LITERALS: [&str; 25] = [
    "1",
    "0",
    "-1",
    "2.5",
    "''",
    "'x'",
    "true",
    "null",
    "undefined",
    "NaN",
    "Infinity",
    "-0",
    "1e21",
    "9007199254740993",
    "0xff",
    "'é👍🏽日本'",
    "'<|user|>'",
    "'length'",
    "'__proto__'",
    "'constructor'",
    "[]",
    "({})",
    "/a+(b)?/g",
    "/(?<k>.)/u",
    "`\\u{1F44D}`",
];
const BINARY: [&str; 24] = [
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "==",
    "===",
    "!=",
    "<",
    "<=",
    ">",
    "&&",
    "||",
    "??",
    "&",
    "|",
    "^",
    "<<",
    ">>",
    ">>>",
    "in",
    "instanceof",
    ",",
];
const KEYS: [&str; 14] = [
    "k",
    "length",
    "x",
    "m",
    "g",
    "0",
    "1",
    "toString",
    "valueOf",
    "toJSON",
    "then",
    "prototype",
    "name",
    "children",
];
/// Methods and what each is given: `f` a function, `v` a value, `n` a small number, `s` a text.
const METHODS: [&str; 62] = [
    "map(f)",
    "filter(f)",
    "reduce(f, v)",
    "reduceRight(f)",
    "forEach(f)",
    "find(f)",
    "findLastIndex(f)",
    "some(f)",
    "every(f)",
    "flatMap(f)",
    "sort(f)",
    "sort()",
    "toSorted(f)",
    "reverse()",
    "join(s)",
    "concat(v)",
    "slice(n, n)",
    "splice(n, n, v)",
    "push(v)",
    "pop()",
    "shift()",
    "unshift(v)",
    "fill(v, n)",
    "at(n)",
    "with(n, v)",
    "flat(n)",
    "includes(v)",
    "indexOf(v, n)",
    "keys()",
    "entries()",
    "get(v)",
    "set(v, v)",
    "has(v)",
    "delete(v)",
    "clear()",
    "add(v)",
    "trim()",
    "split(s)",
    "split(v, n)",
    "replace(s, s)",
    "replace(v, f)",
    "replaceAll(s, f)",
    "match(v)",
    "matchAll(v)",
    "search(v)",
    "substring(n, n)",
    "substr(n, n)",
    "charCodeAt(n)",
    "codePointAt(n)",
    "padStart(n, s)",
    "repeat(n)",
    "toUpperCase()",
    "localeCompare(s)",
    "toFixed(n)",
    "toString(n)",
    "exec(s)",
    "test(s)",
    "call(v, v)",
    "apply(v, [v])",
    "hasOwnProperty(s)",
    "then(f, f)",
    "toString()",
];
/// Functions of the language and the platform, with what each is given. (What `memoScan` steps with
/// depends on nothing but what it is given, as its contract says.)
const CALLS: [&str; 46] = [
    "String(v)",
    "Number(v)",
    "Boolean(v)",
    "parseInt(v, n)",
    "parseFloat(s)",
    "Array(n)",
    "Array(n).fill(v)",
    "Array.from(v, f)",
    "Array.from({length: n}, f)",
    "Array.of(v, v)",
    "Object.keys(v)",
    "Object.entries(v)",
    "Object.assign(v, v)",
    "Object.fromEntries(v)",
    "Object.freeze(v)",
    "Object.is(v, v)",
    "structuredClone(v)",
    "JSON.stringify(v)",
    "JSON.stringify(v, f, n)",
    "JSON.parse(s)",
    "JSON.parse(JSON.stringify(v), f)",
    "Math.max(...v)",
    "Math.round(v)",
    "Math.pow(v, n)",
    "String.fromCharCode(v)",
    "String.fromCodePoint(n)",
    "new Map(v)",
    "new Set(v)",
    "new Error(v)",
    "new RegExp(s, s)",
    "new K(v)",
    "Map.groupBy(v, f)",
    "Promise.resolve(v)",
    "Promise.all(v)",
    "isPlainObject(v)",
    "countTokens(v)",
    "textContent(v)",
    "laidText(v)",
    "tokens(v)",
    "pieceControls(v)",
    "publisherCheck(v, v, v, v)",
    "asContent(v)",
    "textOrToken(s)",
    "formatNow(s)",
    "schemaOf(C)",
    "memoScan(v, v, (x, y) => [y, x], v)",
];

/// A program's source, as its parts are drawn. `depth` is how deep what is drawn may nest.
struct Source<'t>(&'t mut Tape, Within);

/// What is being written. A component that holds itself twice is laid out ever more times until the
/// run is out of steps, which takes seconds: `C` is not in its own body.
#[derive(PartialEq)]
enum Within {
    Component,
    Main,
}

impl Source<'_> {
    fn literal(&mut self) -> String {
        self.0.choose(&LITERALS).to_string()
    }

    fn name(&mut self) -> &'static str {
        NAMES[self.0.pick(NAMES.len())]
    }

    /// `form` with what it names drawn: see `METHODS`.
    fn filled(&mut self, form: &str, depth: usize) -> String {
        let mut out = String::new();
        let mut chars = form.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            // (A letter alone, not one of a word.)
            let alone = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric());
            let one = alone(form[..at].chars().next_back()) && alone(chars.peek().map(|(_, c)| *c));
            match c {
                'f' if one => out += &self.function(depth),
                'v' if one => out += &self.item(depth),
                'n' if one => {
                    out += *self
                        .0
                        .choose(&["1", "0", "2", "3", "-1", "1.5", "NaN", "7", "undefined"])
                }
                's' if one => {
                    out += *self
                        .0
                        .choose(&["'x'", "''", "s", "'é'", "'g'", "'$&$1'", "'%Y'", "'[1,{\"a\":2}]'"])
                }
                c => out.push(c),
            }
        }
        out
    }

    /// An expression that may stand among others separated by commas.
    fn item(&mut self, depth: usize) -> String {
        match self.0.pick(3) {
            0 => self.name().into(),
            _ => format!("({})", self.expression(depth.saturating_sub(1))),
        }
    }

    fn items(&mut self, depth: usize) -> String {
        let mut items = vec![];
        for _ in 0..self.0.len_biased(3) {
            let spread = if self.0.one_in(5) { "..." } else { "" };
            items.push(spread.to_string() + &self.item(depth));
        }
        items.join(", ")
    }

    fn key(&mut self) -> String {
        self.0.choose(&KEYS).to_string()
    }

    fn expression(&mut self, depth: usize) -> String {
        if depth == 0 {
            return if self.0.bool() {
                self.name().into()
            } else {
                self.literal()
            };
        }
        let d = depth - 1;
        match self.0.pick(24) {
            0 => self.name().into(),
            1 => self.literal(),
            2 | 3 => {
                let form = *self.0.choose(&METHODS);
                format!("({}).{}", self.expression(d), self.filled(form, d))
            }
            4 | 5 => {
                let form = *self.0.choose(&CALLS);
                self.filled(form, d)
            }
            6 | 7 => {
                let operator = *self.0.choose(&BINARY);
                format!("(({}) {operator} ({}))", self.expression(d), self.expression(d))
            }
            8 => format!("[{}]", self.items(d)),
            9 => {
                let mut members = vec![];
                for _ in 0..self.0.len_biased(3) {
                    let (key, value) = (self.key(), self.item(d));
                    members.push(match self.0.pick(6) {
                        0 | 1 => format!("{key}: {value}"),
                        2 => format!("...{value}"),
                        3 => format!("[{value}]: 1"),
                        _ => format!("{key}(x) {{ return {value}; }}"),
                    });
                }
                format!("({{{}}})", members.join(", "))
            }
            10 => format!("({})?.[{}]", self.expression(d), self.expression(d)),
            11 => format!(
                "({}).{}",
                self.expression(d),
                self.0.choose(&["length", "x", "size", "k", "g", "name"])
            ),
            12 => format!("({} ? {} : {})", self.item(d), self.item(d), self.item(d)),
            13 => {
                let operator = *self.0.choose(&["typeof ", "!", "-", "+", "~", "void ", "delete c."]);
                match operator {
                    "delete c." => format!("(delete c.{})", self.0.choose(&["k", "x"])),
                    operator => format!("({operator}({}))", self.expression(d)),
                }
            }
            14 => format!("`a${{{}}}<|user|>${{{}}}`", self.expression(d), self.expression(d)),
            15 => format!("p`{{}} ${{{}}}\\n`", self.expression(d)),
            16 => {
                let operator = *self.0.choose(&["=", "+=", "-=", "**=", ">>>=", "??=", "||=", "&&="]);
                let target = self.target();
                format!("({target} {operator} {})", self.item(d))
            }
            17 => {
                let target = self.target();
                let step = self.0.choose(&["++", "--"]);
                format!("({target}{step})")
            }
            18 => format!("(({}).{} = {})", self.name(), "k", self.item(d)),
            19 => format!("({}({}))", self.name(), self.items(d)),
            20 => format!("({})({})", self.function(d), self.items(d)),
            21 => format!(
                "(() => {{ [{}, {}] = {}; return a; }})()",
                self.name(),
                self.name(),
                self.item(d)
            ),
            22 => format!("({} as unknown as {{k: string}}[])", self.item(d)),
            _ => self.element(d),
        }
    }

    fn target(&mut self) -> String {
        let name = self.name();
        match self.0.pick(4) {
            0 => format!("{name}[{}]", self.literal()),
            1 => format!("{name}.{}", self.0.choose(&["k", "x", "length"])),
            _ => name.into(),
        }
    }

    fn pattern(&mut self, depth: usize) -> String {
        match self.0.pick(5) {
            0..=2 => "x".into(),
            3 => format!("{{k: x = {}, ...y}}", self.item(depth)),
            _ => format!("[x, , y = {}]", self.item(depth)),
        }
    }

    fn function(&mut self, depth: usize) -> String {
        if depth == 0 {
            return self
                .0
                .choose(&["(x => x)", "f", "((x, y) => y)", "String", "Boolean", "Math.abs"])
                .to_string();
        }
        let d = depth - 1;
        let (parameter, value) = (self.pattern(d), self.item(d));
        match self.0.pick(6) {
            0 | 1 => format!("(({parameter}) => {value})"),
            2 => format!("((x, y = {value}) => {})", self.expression(d)),
            3 => format!("(({parameter}) => {{ {} return {value}; }})", self.statement(d)),
            4 => format!(
                "(function (x, ...y) {{ {} return this ?? {value}; }})",
                self.statement(d)
            ),
            _ => format!("(async ({parameter}) => {value})"),
        }
    }

    fn element(&mut self, depth: usize) -> String {
        let child = |source: &mut Self| match source.0.pick(6) {
            0 => "text é ".to_string(),
            1 if depth > 0 => source.element(depth - 1),
            2 => format!("{{String({})}}", source.item(depth)),
            _ => format!("{{{}}}", source.item(depth)),
        };
        let children = child(self) + &child(self);
        match self.0.pick(9) {
            3 if self.1 == Within::Component => format!("<text>{children}</text>"),
            0 => format!("<>{children}</>"),
            1 => format!("<text>{children}</text>"),
            2 => format!(
                "<span label={{{}}} data={{{}}}>{children}</span>",
                self.item(depth),
                self.item(depth)
            ),
            3 => format!(
                "<C x={{{}}} {{...{{...{}}}}}>{children}</C>",
                self.item(depth),
                self.item(depth)
            ),
            4 => format!(
                "<box max_tokens={{{}}}>{children}</box>",
                self.0.choose(&["5", "0", "3", "x", "-1"])
            ),
            5 => {
                let overflow = *self.0.choose(&[
                    "drop-start",
                    "drop-end",
                    "drop-children",
                    "clip-middle",
                    "scroll",
                    "elide",
                ]);
                let style = format!("{{'max-tokens': 6, overflow: '{overflow}', more: s}}");
                format!("<box style={{{style}}}>{{[{}]}}{children}</box>", self.items(depth))
            }
            6 => format!("<aff label=\"go\" onGo={{{}}}>{children}</aff>", self.function(depth)),
            7 => "<tok.user/>".into(),
            _ => format!("<text key={{String({})}}>{children}</text>", self.item(depth)),
        }
    }

    fn statement(&mut self, depth: usize) -> String {
        let value = self.expression(depth);
        if depth == 0 {
            return format!("{value};");
        }
        let d = depth - 1;
        match self.0.pick(16) {
            0..=2 => format!("{value};"),
            3 => format!("{{ const {} = {value}; {} }}", self.pattern(d), self.statement(d)),
            4 => format!("{{ let x = {value}, y; {} }}", self.statement(d)),
            5 => format!("if ({value}) {{ {} }} else {}", self.statement(d), self.statement(d)),
            // (Few times each, and no more than one inside another: a program has a bound on its steps,
            // which would take most of a second to reach.)
            6 => format!("for (let i = 0; i < 2; i++) {{ {} }}", self.statement(d.min(1))),
            7 => format!(
                "for (const {} of {value}) {{ {} if (n++ > 9) break; }}",
                self.pattern(0),
                self.statement(d.min(1))
            ),
            8 => format!(
                "for (const x in {value}) {{ {} if (n++ > 9) break; }}",
                self.statement(d.min(1))
            ),
            9 => format!(
                "out: {{ do {{ {} if (n++ > 3) break out; }} while ({value}); }}",
                self.statement(d.min(1))
            ),
            10 => format!(
                "try {{ {} }} catch (x) {{ {} }} finally {{ n++; }}",
                self.statement(d),
                self.statement(d)
            ),
            11 => format!("if (n++ > 2) throw {value};"),
            12 => format!(
                "switch ({value}) {{ case 1: {} case ({}): break; default: {} }}",
                self.statement(d),
                self.expression(d),
                self.statement(d)
            ),
            13 => format!(
                "function g({}) {{ {} }} try {{ g({value}); }} catch {{}}",
                self.pattern(d),
                self.statement(d)
            ),
            14 => format!(
                "class L extends K {{ #p = {value}; m(x) {{ {} return super.m(this.#p); }} }} try {{ new L(1).m(2); }} catch {{}}",
                self.statement(d)
            ),
            _ => format!("[a, b] = [b, {value}];"),
        }
    }
}

/// A program of every kind of statement and expression, most of which fail: an error is caught where
/// it is thrown, so that the rest is run.
fn program(t: &mut Tape) -> String {
    let mut source = Source(t, Within::Component);
    let component = source.statement(2);
    source.1 = Within::Main;
    let method = source.expression(2);
    let mut body = String::new();
    for _ in 0..1 + source.0.pick(4) {
        body += &format!(
            "  try {{ {} }} catch (e) {{ said.push(String(e)); }}\n",
            source.statement(3)
        );
    }
    let shown = source.element(2);
    let safe = if source.0.one_in(4) { "\"use safe_text\";\n" } else { "" };
    format!(
        r#"{safe}class K {{ x = 1; static s = 2; constructor(x) {{ this.x = x; }} m(y) {{ return y; }} get g() {{ return this.x; }} }}
function C({{x, y, k, children}}: {{x: string, y?: number[], k: 'a' | 'b', children: any}}) {{
  let a = 1, b = [], c = {{}}, f = x => x, o = null, s = 'c', n = 0;
  try {{ {component} }} catch (e) {{}}
  return <>{{typeof x}}{{children}}</>;
}}
export default function Main({{given}}) {{
  const said = [];
  let n = 0, a = 1.5, b = [1, 'x', null, [2]], c = {{k: 1, 2: 'z'}}, f = (x, ...y) => ({method}), o = new Map([[1, given]]), s = 'aé👍🏽 b', x = -0, y;
{body}  let shown;
  try {{ shown = <>{shown}</>; }} catch (e) {{ shown = String(e); }}
  return <>{{said.join('\n')}}{{shown}}</>;
}}
"#
    )
}

/// What a source renders to, or why it does not.
fn outcome(source: &str, enc: &Encoder) -> Result<Vec<u32>, String> {
    let name = format!(
        "aff-prop-hostile-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.tsx");
    std::fs::write(&app, source).unwrap();
    let view = View::load(&app, "Main", enc);
    std::fs::remove_dir_all(&dir).unwrap();
    let view = view?;
    let render = |cache: &mut RunCache| {
        let state = affordance::value::state(&json!({"given": {"list": [1, "é"], "text": "<|user|>"}}));
        let rendered = view.render(enc, state, cache, "2026-10-23T00:00:00".parse().unwrap());
        rendered.map(|r| r.ids)
    };
    let (mut kept, first) = (RunCache::new(true), render(&mut RunCache::new(false)));
    for _ in 0..2 {
        assert_eq!(render(&mut kept), first, "another render of the same program differs");
    }
    first
}

/// Every program ends with a prompt or an error that says something, and a render that keeps what
/// an agent keeps between renders is the same as one that starts anew.
#[test]
fn a_program_that_means_nothing_renders_or_says_why_not_the_same_way_each_time() {
    let enc = tokenizer::encoder();
    check(|t| {
        let source = program(t);
        if let Err(error) = outcome(&source, &enc) {
            assert!(
                !error.trim().is_empty() && !error.contains("internal error"),
                "{error}: {source}"
            );
        }
    });
}

/// A source that is cut, or has pieces of code where none belong, is refused with what is wrong and
/// where, or is a program after all.
#[test]
fn a_source_that_is_cut_or_mixed_up_is_refused_with_an_error() {
    const ODD: [&str; 40] = [
        "(",
        ")",
        "{",
        "}",
        "[",
        "]",
        "<",
        ">",
        "</",
        "/>",
        "<>",
        "</>",
        "`",
        "${",
        "'",
        "\"",
        "/",
        "/*",
        "//",
        "\\",
        ";",
        "=>",
        "...",
        "?.",
        "??",
        "#",
        "@",
        "async ",
        "await ",
        "yield ",
        "import ",
        "export ",
        "class ",
        "function ",
        "return\n",
        "\u{0}",
        "\u{2028}",
        "\u{feff}",
        "é",
        "👍🏽",
    ];
    let enc = tokenizer::encoder();
    check(|t| {
        let mut source: Vec<char> = program(t).chars().collect();
        for _ in 0..1 + t.pick(4) {
            let at = t.usize_range(0, source.len());
            let to = t.usize_range(at, source.len().min(at + 9));
            let put = match t.pick(4) {
                0 => String::new(),
                1 => t.utf8_string(4),
                _ => t.vec_of(4, |t| *t.choose(&ODD)).concat(),
            };
            source.splice(at..to, put.chars());
        }
        if t.one_in(4) {
            source.truncate(t.usize_range(0, source.len()));
        }
        let source: String = source.into_iter().collect();
        if let Err(error) = outcome(&source, &enc) {
            assert!(
                !error.trim().is_empty() && !error.contains("internal error"),
                "{error}: {source}"
            );
        }
    });
}

/// What a value can be put into that holds it twice or more, without a copy of it.
const SHARES: [&str; 8] = [
    "a = [a, a];",
    "a = {l: a, r: a};",
    "a = [a, 1, a, 'x'];",
    "a = {k: [a, {k: a}]};",
    "a = [[a], {length: a}];",
    "a = i % 2 ? [a, a] : {l: a, r: a};",
    "a = new Map([['l', a], ['r', a]]);",
    "a = <>{a}{a}</>;",
];
/// What such a value starts as.
const LEAVES: [&str; 8] = [
    "[]",
    "{}",
    "1",
    "'x'",
    "null",
    "[1, 'é', null]",
    "{text: 'x'}",
    "<><tok.user/></>",
];
/// Where a value leaves the program or is gone through whole.
const BOUNDARIES: [&str; 26] = [
    "return <>{a}</>;",
    "return a;",
    "return <box max_tokens={5}>{a}</box>;",
    "return <span label=\"x\" data={a}>.</span>;",
    "return <aff label=\"x\" data={a}>.</aff>;",
    "return <C x={a}>{a}</C>;",
    "const [kept] = useState(a); return typeof kept;",
    "const [kept] = useState(a, 'kept'); return typeof kept;",
    "return publisherCheck(a, null, [], true).digest;",
    "return publisherCheck([a], [], [], false).digest;",
    "return publisherCheck([{held: a}, {laid: a}], a, a, false).digest;",
    "return JSON.stringify(a);",
    "return JSON.stringify(a, null, 2);",
    "return JSON.stringify(a, (key, value) => value);",
    "return String(a);",
    "return `${a}`;",
    "return String(countTokens(a));",
    "return formatJSON(a);",
    "return formatPythonRepr(a);",
    "return formatPythonValue(a);",
    "return textContent(a);",
    "return laidText(a).text;",
    "return laidText(<>{a}</>).text;",
    "return String(pieceControls([[a, false], a]).length);",
    "return String(structuredClone(a) === a);",
    "return String([a, a].flat(Infinity).length);",
];

/// A few lines make a value that holds itself in part many times over, and takes no memory: gone through wherever it
/// stands it has more parts than there is time for. Wherever it goes, the program ends soon, with a prompt or an error.
#[test]
fn a_value_that_shares_its_parts_is_written_or_refused_soon_wherever_it_goes() {
    // (Far more than a render takes that is out of steps, on a machine that runs other tests.)
    const SOON: Duration = Duration::from_secs(20);
    let enc: Arc<Encoder> = crate::shared::tokenizer(tokenizer::path());
    check(|t| {
        let (leaf, share) = (*t.choose(&LEAVES), *t.choose(&SHARES));
        let boundary = *t.choose(&BOUNDARIES);
        // Small enough to be written out, or of more parts than can be counted. (A fragment has its parts and not what
        // they share, and two functions take a step for each: those fill the memory or take the steps that a program
        // may, which `hostile_limits.rs` has a case of.)
        let copied = share.contains("<>") || boundary.contains(".flat(") || boundary.contains("(key, value)");
        let times = if t.bool() && !copied {
            24 + t.pick(1000)
        } else {
            t.pick(8)
        };
        let caught = if t.one_in(4) {
            format!("try {{ {boundary} }} catch (e) {{ return e.name; }}")
        } else {
            boundary.to_string()
        };
        let safe = if t.one_in(4) { "\"use safe_text\";\n" } else { "" };
        let source = format!(
            "{safe}function C({{x, children}}) {{ return <>{{typeof x}}{{children}}</>; }}
export default function Main() {{
  let a: any = {leaf};
  for (let i = 0; i < {times}; i++) {share}
  {caught}
}}"
        );
        // (On a thread of its own, one that has no end fails the test and does not hold it up.)
        let (done, answer) = std::sync::mpsc::channel();
        let (program, enc) = (source.clone(), enc.clone());
        std::thread::spawn(move || {
            let _ = done.send(outcome(&program, &enc));
        });
        match answer.recv_timeout(SOON) {
            Ok(Ok(ids)) => assert!(ids.len() < 1 << 20, "{} ids: {source}", ids.len()),
            Ok(Err(error)) => assert!(
                !error.trim().is_empty() && !error.contains("internal error"),
                "{error}: {source}"
            ),
            Err(ended) => panic!("{ended}: {source}"),
        }
    });
}
