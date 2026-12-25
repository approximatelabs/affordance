// The helpers of `views/common/jinja.tsx` that also have a native form, each called both ways on the
// same arguments: `J.x` is the native form, the exported `x` the TSX one. `Main` returns the calls
// whose results or errors differ, one a line: nothing when all agree.
import {
  J, args as argsOf, deep_sort, filter, kw, loop, namespace, str, t,
} from "../../../views/common/jinja.tsx";

// A value with its kind at every level. (`_text` is what a piece list keeps of its own text.)
function show(v, levels = 0) {
  if (levels > 100) return "...";
  const inner = x => show(x, levels + 1);
  if (v === undefined) return "undefined";
  if (typeof v === "function") return "function";
  if (Array.isArray(v)) return "[" + v.map(inner).join(", ") + "]";
  if (v instanceof Map) return "Map" + inner([...v.entries()]);
  if (v instanceof Set) return "Set" + inner([...v]);
  if (isPlainObject(v)) {
    const fields = Object.entries(v).filter(([k]) => k !== "_text");
    const kind = v.constructor === undefined ? "" : v.constructor.name;
    return kind + "{" + fields.map(([k, x]) => k + ": " + inner(x)).join(", ") + "}";
  }
  return typeof v + " " + (Object.is(v, -0) ? "-0" : JSON.stringify(v) + String(v));
}
const attempt = f => {
  try { return show(f()); } catch (e) { return "throws " + String(e); }
};

class Point { constructor(x) { this.x = x; } }
const nested = (n, v) => { for (let i = 0; i < n; i++) v = i % 2 ? [v] : {k: v}; return v; };
const cycle = () => { const o = {a: 1}; o.self = [o]; return o; };
const schema = {
  type: "object", required: ["path"], "10": 1, "9": [true, null, 1.5],
  properties: {path: {type: "string", description: "é\n\"q\" 😀"}, "\ue000": 1, "😀": 2, "": {}, zed: [], Alpha: {b: 1, a: 2}},
};
const values = (cyclic = true) => [
  undefined, null, true, false, 0, -0, 1, -7, 1.5, 1e21, NaN, JSON.parse("12345678901234567890"),
  "", "  a b \n", "\u00a0\u2003x\u3000", "xxabxx", "ÀÉ straße ΑΣ", "😀a😀", "a\"\\\u0001\u007f",
  [], [3, "b", null, undefined], [[1], {a: "x"}], {}, schema, Object.freeze({b: 1, a: [2]}), new Point(2),
  new Map([["k", 1]]), x => x, nested(20, "x"), nested(90, "x"), ...(cyclic ? [cycle()] : []),
  J.data(" hi "), J.data({b: "x", a: ["y"]}), J.data({a: "x"}, true), [J.data("z"), "z"],
  J.kw({indent: 2}), J.kw({a: 1}, J.data({c: "w"})), J.kw({a: 1}, J.data({c: "w"}, true)), J.namespace(J.kw({n: 1})),
];
const options = () => [
  [], [undefined], [null], [""], ["x"], [" a"], ["é"], [2], [0], [65], [-1], ["\t"], [true], [[1]], [{indent: 2}],
  [J.kw({})], [J.kw({indent: 4})], [J.kw({indent: 99})], [J.kw({indent: null, ensure_ascii: true})], [J.kw({ensure_ascii: 1})],
  [J.kw({separators: [",", ":"], sort_keys: true})], [J.kw({separators: [1], sort_keys: 0})], [J.kw({separators: ""})],
  [J.kw({boolean: true})], [J.kw({boolean: 0})], [J.data("x")], [J.kw({}, J.data({indent: "x"}))],
  ["d", true], ["d", false], [undefined, true], ["d", J.kw({boolean: true})], ["d", null], [J.kw({}), J.kw({boolean: 1})], ["d", 1, 2],
];

const calls = {
  filter: name => {
    const out = [];
    // (Before a filter that needs only the value's own level, the TSX form looks for marked text at
    // every level inside, and a value inside itself has no last one.)
    const vs = values(!["items", "list", "length"].includes(name)), os = options();
    for (let i = 0; i < vs.length; i++) {
      for (let j = 0; j < os.length; j++) {
        out.push([name + " " + i + " " + j, () => J.filter(name, vs[i], ...os[j]), () => filter(name, vs[i], ...os[j])]);
      }
    }
    return out;
  },
  one: () => values().flatMap((v, i) => [
    ["str " + i, () => J.str(v), () => str(v)],
    ["deep_sort " + i, () => J.deep_sort(v), () => deep_sort(v)],
    ["args " + i, () => J.args(v), () => argsOf(v)],
    ["namespace " + i, () => J.namespace(v), () => namespace(v)],
    ["t " + i, () => J.t(v), () => t(v)],
    // A converted template gives `kw` an object and `loop` a list.
    ...(isPlainObject(v) ? [["kw " + i, () => J.kw(v), () => kw(v)]] : []),
    ...(Array.isArray(v) ? [["loop " + i, () => J.loop(v), () => loop(v)]] : []),
  ]),
  two: () => options().flatMap((a, i) => [
    ["args of options " + i, () => J.args(a), () => argsOf(a)],
    ["deep_sort of options " + i, () => J.deep_sort(a), () => deep_sort(a)],
    ...(isPlainObject(a[0]) ? [["kw with options " + i, () => J.kw({a: 1, b: 2}, a[0]), () => kw({a: 1, b: 2}, a[0])]] : []),
  ]),
  // An object that a helper is given and the program goes on using is left as it was.
  kept: () => {
    const plain = {a: 1}, named = J.kw({b: [2]}), frozen = Object.freeze({c: 3}), list = [1, named];
    const made = [J.kw(plain), J.kw(frozen), J.kw(plain, {d: 4}), J.namespace(named), J.args(list), J.deep_sort(plain)];
    // (`list` makes a list of its own, which a template may add to.)
    J.filter("list", list).push(3);
    return [["kept", () => [plain, named, frozen, list, made.length], () => [{a: 1}, {b: [2], __kw: true}, {c: 3}, [1, {b: [2], __kw: true}], 6]]];
  },
};

export default function Main({ kind, name }) {
  const differ = [];
  for (const [what, native, tsx] of calls[kind](name)) {
    const a = attempt(native), b = attempt(tsx);
    if (a !== b) differ.push(what + ": native " + a + ", TSX " + b);
  }
  return differ.join("\n");
}
