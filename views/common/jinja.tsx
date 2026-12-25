// What a Jinja chat template means, for views converted from one (tools/jinja2tsx.py): Python's
// truthiness, text, equality and string methods, and Jinja's filters, tests and loop object.
// `undefined` is Jinja's Undefined, `null` is None. A failure Jinja would raise as an
// UndefinedError or TypeError is a TypeError here; `raise_exception` throws an Error.

const fail = msg => { throw new TypeError(msg); };

// ---- where text came from (a program with `"use safe_text"`) ----
// The chat app gives a format the conversation's text (messages, tools, the caller's options) as
// data (`data`): each string a `Data` of pieces, each its text and whether it is data. The
// template's literals stay strings. Joining keeps each piece's origin; trimming trims the outer
// pieces; changing case and replacing keep what they leave as it was; any other operation that
// makes text from data gives data. A dict from the conversation (a `DataDict`) gives its keys as
// data, whatever its values, and a dict made from one is one too. The format's
// text is a string, or a `Data` when any of it is data (`join`), which the chat app writes with the
// template's control tokens as tokens and the data as text. Without safe text nothing is data, and
// each helper takes its plain path (an `instanceof` check).
class Data {}
function mkData(pieces, text) {
  const d = new Data();
  d.pieces = pieces;
  d._text = text;
  return d;
}
export function textOf(v) {
  if (!(v instanceof Data)) return v;
  if (v._text !== undefined) return v._text;
  const ps = v.pieces;
  let s;
  if (ps.length === 1) {
    s = ps[0][0];
  } else {
    const parts = [];
    for (let i = 0; i < ps.length; i++) parts.push(ps[i][0]);
    s = parts.join("");
  }
  if (!Object.isFrozen(v)) v._text = s;
  return s;
}
const isData = v => v instanceof Data;
// A dict from the conversation: a plain dict to the template, whose keys are data.
class DataDict {}
const isDataDict = v => v instanceof DataDict;
const dataDict = o => Object.assign(new DataDict(), o);
// `o` (made from `from`) as a dict from the conversation when `from` is one.
const sameKind = (from, o) => from instanceof DataDict ? dataDict(o) : o;
// Pieces, joined where adjacent ones share an origin; a string when none is data.
function pieces(list) {
  let hasD = false;
  for (let i = 0; i < list.length; i++) {
    if (list[i][1]) { hasD = true; break; }
  }
  if (!hasD) {
    const out = [];
    for (let i = 0; i < list.length; i++) out.push(list[i][0]);
    return out.join("");
  }
  const out = [];
  let curStr = null, curParts = null, curD = false;
  for (let i = 0; i < list.length; i++) {
    const p = list[i], text = p[0];
    if (text === "") continue;
    const d = p[1];
    if (curStr !== null && curD === d) {
      if (curParts === null) curParts = [curStr, text];
      else curParts.push(text);
    } else {
      if (curStr !== null) {
        out.push([curParts !== null ? curParts.join("") : curStr, curD]);
        curParts = null;
      }
      curStr = text;
      curD = d;
    }
  }
  if (curStr !== null) out.push([curParts !== null ? curParts.join("") : curStr, curD]);
  return mkData(out);
}
const piecesOf = v => v instanceof Data ? v.pieces : [[v, false]];
// Text, with its origin dropped (to compare, count, look up).
const plain = v => v instanceof Data ? (v._text !== undefined ? v._text : textOf(v)) : v;
// Whether a value holds data anywhere.
function hasData(v) {
  if (v instanceof Data || v instanceof DataDict) return true;
  if (Array.isArray(v)) {
    for (let i = 0; i < v.length; i++) if (hasData(v[i])) return true;
    return false;
  }
  if (isPlainObject(v)) {
    const vals = Object.values(v);
    for (let i = 0; i < vals.length; i++) if (hasData(vals[i])) return true;
    return false;
  }
  if (v instanceof Map) return [...v.entries()].some(e => hasData(e[0]) || hasData(e[1]));
  return false;
}
// A value with every piece list read as its text (for a serializer).
function plainDeep(v) {
  if (v instanceof Data) return v._text !== undefined ? v._text : textOf(v);
  if (Array.isArray(v)) {
    const out = [];
    for (let i = 0; i < v.length; i++) out.push(plainDeep(v[i]));
    return out;
  }
  if (isPlainObject(v)) {
    const o = {}, ks = Object.keys(v);
    for (let i = 0; i < ks.length; i++) { const k = ks[i]; o[k] = plainDeep(v[k]); }
    return o;
  }
  if (v instanceof Map) return new Map([...v.entries()].map(([k, x]) => [plainDeep(k), plainDeep(x)]));
  return v;
}
// `text` (a result of an operation) as data when any of `from` holds data.
const marked = (text, ...from) => typeof text === "string" && from.some(hasData) ? mkData([[text, true]], text) : text;
// A dict's keys, as data when the dict is from the conversation.
const keyOf = (d, k) => d instanceof DataDict ? mkData([[k, true]], k) : k;
const keysOf = d => {
  const ks = Object.keys(d);
  if (!(d instanceof DataDict)) return ks;
  const out = [];
  for (let i = 0; i < ks.length; i++) out.push(mkData([[ks[i], true]], ks[i]));
  return out;
};
// The conversation's value as data: what the chat app gives a format in a safe program. With
// `ownKeys` its dicts' keys are the app's (a tool's parameter names and schema words).
export function data(v, ownKeys = false) {
  if (typeof v === "string") return mkData([[v, true]], v);
  if (Array.isArray(v)) {
    const out = [];
    for (let i = 0; i < v.length; i++) out.push(data(v[i], ownKeys));
    return out;
  }
  if (isPlainObject(v) && !(v instanceof Data)) {
    const out = ownKeys ? {} : new DataDict();
    const ks = Object.keys(v);
    for (let i = 0; i < ks.length; i++) { const k = ks[i]; out[k] = data(v[k], ownKeys); }
    return out;
  }
  return v;
}
// Append text/Data items into coalesced `(text, isData)` runs without single-item array churn.
function mergePieceRuns(items) {
  const out = [];
  let curStr = null, curParts = null, curD = -1;
  const n = items.length;
  for (let i = 0; i < n; i++) {
    const x = items[i];
    if (x instanceof Data) {
      const ps = x.pieces, pn = ps.length;
      for (let j = 0; j < pn; j++) {
        const p = ps[j], txt = p[0];
        if (txt === "") continue;
        const d = p[1];
        if (curD === d) {
          if (curParts === null) curParts = [curStr, txt];
          else curParts.push(txt);
        } else {
          if (curD !== -1) {
            out.push([curParts !== null ? curParts.join("") : curStr, curD]);
            curParts = null;
          }
          curStr = txt;
          curD = d;
        }
      }
    } else if (x !== "" && x !== undefined) {
      if (curD === false) {
        if (curParts === null) curParts = [curStr, x];
        else curParts.push(x);
      } else {
        if (curD !== -1) {
          out.push([curParts !== null ? curParts.join("") : curStr, curD]);
          curParts = null;
        }
        curStr = x;
        curD = false;
      }
    }
  }
  if (curD !== -1) out.push([curParts !== null ? curParts.join("") : curStr, curD]);
  return mkData(out);
}
// The format's text: a string, or a `Data` when any of it is data.
export function join(out) {
  let anyData = false;
  for (let i = 0; i < out.length; i++) {
    if (out[i] instanceof Data) { anyData = true; break; }
  }
  if (!anyData) return out.join("");
  return mergePieceRuns(out);
}
// A format's text as `[text, data]` pairs, or null when none of it is data.
export const piecesOfText = v => v instanceof Data ? v.pieces : null;

const isStr = v => typeof v === "string";
const isNum = v => typeof v === "number";
const isBool = v => typeof v === "boolean";
const isList = v => Array.isArray(v);
const isMap = v => isPlainObject(v) && !(v instanceof Data);
const isFn = v => typeof v === "function";

// Keyword arguments travel as a last argument marked this way: `named`, then a dict given as
// `**more` (a dict from the conversation keeps its kind).
export const kw = (named, more) => more === undefined
  ? {...named, __kw: true}
  : Object.assign(more instanceof DataDict ? new DataDict() : {}, named, more, {__kw: true});
const isKw = v => isPlainObject(v) && !(v instanceof Data) && v.__kw === true;
const split = args => args.length && isKw(args[args.length - 1])
  ? [args.slice(0, -1), args[args.length - 1]] : [args, {}];

// Python truthiness.
export function t(v) {
  if (typeof v === "boolean") return v;
  if (v === undefined || v === null || v === "" || v === 0) return false;
  if (typeof v === "string") return true;
  if (v instanceof Data) return (v._text !== undefined ? v._text : textOf(v)) !== "";
  if (Array.isArray(v)) return v.length > 0;
  if (isPlainObject(v)) return Object.keys(v).length > 0;
  if (v instanceof Map) return v.size > 0;
  return true;
}
// What `{{ v }}` prints: Python's str(v); Undefined prints nothing.
export function str(v) {
  if (typeof v === "string" || v instanceof Data) return v;
  if (v === undefined) return "";
  if (typeof v === "function") return "<bound method>";
  return hasData(v) ? marked(formatPythonValue(plainDeep(v)), v) : formatPythonValue(v);
}
// str(v) where Undefined is an error (`~`, string methods).
const text = v => v === undefined ? fail("UndefinedError: value is undefined") : str(v);
const def = v => v === undefined ? fail("UndefinedError: value is undefined") : v;

// Python equality.
export function eq(a, b) {
  if (a === b) return true;
  if (a instanceof Data) {
    a = a._text !== undefined ? a._text : textOf(a);
    if (a === b) return true;
  }
  if (b instanceof Data) {
    b = b._text !== undefined ? b._text : textOf(b);
    if (a === b) return true;
  }
  if (typeof a === "string" || typeof b === "string" || a === undefined || b === undefined || a === null || b === null) return false;
  if (typeof a === "boolean") a = a ? 1 : 0;
  if (typeof b === "boolean") b = b ? 1 : 0;
  if (typeof a === "number" && typeof b === "number") return a === b;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!eq(a[i], b[i])) return false;
    return true;
  }
  if (isPlainObject(a) && isPlainObject(b)) {
    const ka = Object.keys(a), kb = Object.keys(b);
    if (ka.length !== kb.length) return false;
    for (let i = 0; i < ka.length; i++) { const k = ka[i]; if (!(k in b) || !eq(a[k], b[k])) return false; }
    return true;
  }
  return false;
}
function order(a, b) {
  if (a instanceof Data) a = a._text !== undefined ? a._text : textOf(a);
  if (b instanceof Data) b = b._text !== undefined ? b._text : textOf(b);
  if (a === undefined || b === undefined) fail("UndefinedError: value is undefined");
  if (typeof a === "boolean") a = a ? 1 : 0;
  if (typeof b === "boolean") b = b ? 1 : 0;
  if (typeof a === "number" && typeof b === "number") return a < b ? -1 : a > b ? 1 : 0;
  if (typeof a === "string" && typeof b === "string") return a < b ? -1 : a > b ? 1 : 0;
  if (Array.isArray(a) && Array.isArray(b)) {
    for (let i = 0; i < Math.min(a.length, b.length); i++) { const c = order(a[i], b[i]); if (c) return c; }
    return a.length - b.length;
  }
  return fail("TypeError: '<' not supported between these values");
}
export const lt = (a, b) => order(a, b) < 0;
export const le = (a, b) => order(a, b) <= 0;
export const gt = (a, b) => order(a, b) > 0;
export const ge = (a, b) => order(a, b) >= 0;
// `a in b`.
export function has(a, b) {
  if (a instanceof Data) a = a._text !== undefined ? a._text : textOf(a);
  if (b instanceof Data) b = b._text !== undefined ? b._text : textOf(b);
  if (typeof b === "string") return typeof a === "string" ? b.includes(a) : fail("TypeError: 'in <string>' requires string as left operand");
  if (Array.isArray(b)) {
    for (let i = 0; i < b.length; i++) if (eq(b[i], a)) return true;
    return false;
  }
  if (isPlainObject(b)) return typeof a === "string" ? a in b : false;
  if (b instanceof Map) {
    for (const k of b.keys()) if (eq(k, a)) return true;
    return false;
  }
  if (b === undefined) return false;
  return fail("TypeError: argument is not iterable");
}

const isText = v => typeof v === "string" || v instanceof Data;
export function add(a, b) {
  if (a === undefined || b === undefined) fail("UndefinedError: value is undefined");
  if (typeof a === "string" && typeof b === "string") return a + b;
  if (Array.isArray(a) && Array.isArray(b)) return [...a, ...b];
  if (typeof a === "number" && typeof b === "number") return a + b;
  if ((typeof a === "string" || a instanceof Data) && (typeof b === "string" || b instanceof Data)) {
    if (a === "") return b;
    if (b === "") return a;
    return mergePieceRuns([a, b]);
  }
  if ((typeof a === "number" || typeof a === "boolean") && (typeof b === "number" || typeof b === "boolean")) return Number(a) + Number(b);
  return fail("TypeError: unsupported operand type(s) for +");
}
const num = v => { if (v instanceof Data) v = textOf(v); return isNum(v) || isBool(v) ? Number(v) : fail("TypeError: unsupported operand type(s)"); };
export const sub = (a, b) => num(def(a)) - num(def(b));
export function mul(a, b) {
  def(a); def(b);
  if (a instanceof Data || b instanceof Data) return marked(mul(plain(a), plain(b)), a, b);
  if (isStr(a) && isNum(b)) return a.repeat(Math.max(0, b));
  if (isStr(b) && isNum(a)) return b.repeat(Math.max(0, a));
  if (isList(a) && isNum(b)) return Array.from({length: Math.max(0, b)}, () => a).flat();
  return num(a) * num(b);
}
export const div = (a, b) => num(def(a)) / num(def(b));
export const floordiv = (a, b) => Math.floor(num(def(a)) / num(def(b)));
export function mod(a, b) {
  def(a);
  if (isText(a)) return marked(format(plain(a), (isList(b) ? b : [b]).map(plainDeep)), a, b);
  const x = num(a), y = num(def(b));
  return ((x % y) + y) % y;
}
export const pow = (a, b) => num(def(a)) ** num(def(b));
export const neg = a => -num(def(a));
// `a ~ b` joins the text of each part; Undefined is empty text there.
export function concat(...parts) {
  let anyData = false;
  for (let i = 0; i < parts.length; i++) {
    const p = parts[i];
    if (typeof p === "string") continue;
    if (p instanceof Data) {
      anyData = true;
      continue;
    }
    const s = p === undefined ? "" : str(p);
    if (s instanceof Data) anyData = true;
    parts[i] = s;
  }
  if (!anyData) return parts.join("");
  return mergePieceRuns(parts);
}

// Python's %-formatting: %s %r %d %i %f %x %%, with the flags `0`, `-`, `+`, a width and a precision.
function format(pattern, args) {
  let i = 0;
  return pattern.replace(/%([-+0 ]*)(\d+)?(?:\.(\d+))?([sdirfxX%])/g, (m, flags, width, precision, c) => {
    if (c === "%") return "%";
    const v = args[i++];
    let body = c === "s" ? str(v) : c === "r" ? formatPythonRepr(v)
      : c === "f" ? Math.abs(num(v)).toFixed(precision === undefined ? 6 : Number(precision))
      : c === "x" ? Math.abs(Math.trunc(num(v))).toString(16) : c === "X" ? Math.abs(Math.trunc(num(v))).toString(16).toUpperCase()
      : String(Math.abs(Math.trunc(num(v))));
    if (c === "s" && precision !== undefined) body = body.slice(0, Number(precision));
    const sign = c === "s" || c === "r" ? "" : num(v) < 0 ? "-" : flags.includes("+") ? "+" : flags.includes(" ") ? " " : "";
    const pad = Math.max(0, Number(width || 0) - body.length - sign.length);
    if (flags.includes("-")) return sign + body + " ".repeat(pad);
    if (flags.includes("0") && c !== "s" && c !== "r") return sign + "0".repeat(pad) + body;
    return " ".repeat(pad) + sign + body;
  });
}

// Iteration: a list's items, a dict's keys, a string's characters; Undefined is empty.
export function iter(v) {
  if (v === undefined) return [];
  if (isList(v)) return v;
  if (isStr(v)) return [...v];
  if (v instanceof Data) return [...textOf(v)].map(c => mkData([[c, true]], c));
  if (isMap(v)) return keysOf(v);
  if (v instanceof Map) return [...v.keys()];
  return fail("TypeError: object is not iterable");
}
export function len(v) {
  if (v instanceof Data) v = textOf(v);
  if (v === undefined) return 0;
  if (isStr(v)) return [...v].length;
  if (isList(v)) return v.length;
  if (isMap(v)) return Object.keys(v).length;
  if (v instanceof Map) return v.size;
  return fail("TypeError: object has no len()");
}
const idx = (i, n) => i < 0 ? i + n : i;
// `v[a:b:c]`.
export function slice(v, a, b, c) {
  def(v);
  if (v instanceof Data) {
    // A plain slice keeps each character's origin (strings already index by code point).
    const s = textOf(v);
    if (c !== undefined && c !== null && c !== 1) return marked(slice(s, a, b, c), v);
    const n = s.length;
    const lo = a === undefined || a === null ? 0 : Math.min(Math.max(idx(a, n), 0), n);
    const hi = b === undefined || b === null ? n : Math.min(Math.max(idx(b, n), 0), n);
    return lo < hi ? cut(v, lo, hi) : "";
  }
  const items = typeof v === "string" ? [...v] : Array.isArray(v) ? v : fail("TypeError: object is not subscriptable");
  const n = items.length, step = c === undefined || c === null ? 1 : c;
  if (step === 1) {
    const lo = a === undefined || a === null ? 0 : Math.min(Math.max(a < 0 ? a + n : a, 0), n);
    const hi = b === undefined || b === null ? n : Math.min(Math.max(b < 0 ? b + n : b, 0), n);
    const sliced = items.slice(lo, hi);
    return typeof v === "string" ? sliced.join("") : sliced;
  }
  let out = [];
  if (step > 0) {
    let lo = a === undefined || a === null ? 0 : Math.min(Math.max(idx(a, n), 0), n);
    const hi = b === undefined || b === null ? n : Math.min(Math.max(idx(b, n), 0), n);
    for (let i = lo; i < hi; i += step) out.push(items[i]);
  } else {
    let lo = a === undefined || a === null ? n - 1 : Math.min(Math.max(idx(a, n), -1), n - 1);
    const hi = b === undefined || b === null ? -1 : Math.min(Math.max(idx(b, n), -1), n - 1);
    for (let i = lo; i > hi; i += step) out.push(items[i]);
  }
  return isStr(v) ? out.join("") : out;
}

// ---- string, dict and list methods, as bound functions ----
// What Python's str.isspace() accepts: strip() and split() with no argument use it.
const WS = " \t\n\r\x0b\x0c\x1c\x1d\x1e\x1f\x85\xa0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000";
const strip = (s, chars, left, right) => {
  const set = chars === undefined || chars === null ? WS : chars;
  let a = 0, b = s.length;
  if (left) while (a < b && set.includes(s[a])) a++;
  if (right) while (b > a && set.includes(s[b - 1])) b--;
  return s.slice(a, b);
};
function pySplit(s, sep, max) {
  if (max === undefined || max === null) max = -1;
  if (sep === undefined || sep === null) {
    const parts = []; let i = 0;
    while (true) {
      while (i < s.length && WS.includes(s[i])) i++;
      if (i >= s.length) break;
      if (max >= 0 && parts.length >= max) { parts.push(strip(s.slice(i), undefined, false, true) === "" ? "" : s.slice(i)); return parts.filter((p, k) => p !== "" || k < parts.length - 1); }
      let j = i;
      while (j < s.length && !WS.includes(s[j])) j++;
      parts.push(s.slice(i, j)); i = j;
    }
    return parts;
  }
  if (sep === "") fail("ValueError: empty separator");
  const parts = []; let i = 0;
  while (max < 0 || parts.length < max) {
    const j = s.indexOf(sep, i);
    if (j < 0) break;
    parts.push(s.slice(i, j)); i = j + sep.length;
  }
  parts.push(s.slice(i));
  return parts;
}
function pyRsplit(s, sep, max) {
  if (max === undefined || max === null || max < 0) return pySplit(s, sep, -1);
  if (sep === undefined || sep === null) fail("TypeError: rsplit without a separator and with a limit is not supported");
  const parts = []; let end = s.length;
  while (parts.length < max) {
    const j = s.lastIndexOf(sep, end - sep.length);
    if (j < 0 || end - sep.length < 0) break;
    parts.unshift(s.slice(j + sep.length, end)); end = j;
  }
  parts.unshift(s.slice(0, end));
  return parts;
}
const starts = (s, p, f) => isList(p) ? p.some(x => f(s, x)) : f(s, p);
// Text from `a` to `b` (code units), each piece keeping its origin.
function cut(v, a, b) {
  if (!isData(v)) return v.slice(a, b);
  const out = [];
  let at = 0;
  for (const [text, d] of v.pieces) {
    const lo = Math.max(a, at), hi = Math.min(b, at + text.length);
    if (lo < hi) out.push([text.slice(lo - at, hi - at), d]);
    at += text.length;
  }
  return pieces(out);
}
// `strip` on text with origins: the outer whitespace (or `chars`) goes, the rest keeps its pieces.
function stripText(v, chars, left, right) {
  const s = plain(v), set = chars === undefined || chars === null ? WS : plain(chars);
  let a = 0, b = s.length;
  if (left) while (a < b && set.includes(s[a])) a++;
  if (right) while (b > a && set.includes(s[b - 1])) b--;
  return cut(v, a, b);
}
// `replace` on text with origins: what is left as it was keeps its origin; each replacement is
// the replacing text's, or data where it replaced data.
function replaceText(v, a, b, n) {
  const s = plain(v), from = plain(a);
  const limit = n === undefined || n === null || n < 0 ? Infinity : n;
  if (from !== "" && limit === Infinity) {
    if (typeof v === "string" && typeof b === "string") return s.split(from).join(b);
    if (v instanceof Data && v.pieces.length === 1 && v.pieces[0][1]) {
      const res = s.split(from).join(plain(b));
      return mkData(res === "" ? [] : [[res, true]]);
    }
  }
  const out = [];
  let at = 0, done = 0;
  while (done < limit) {
    const j = from === "" ? (at <= s.length ? at : -1) : s.indexOf(from, at);
    if (j < 0) break;
    out.push(cut(v, at, j));
    // (An insertion, where `from` is empty, is data beside data.)
    out.push(hasData(cut(v, from === "" ? Math.max(j - 1, 0) : j, j + Math.max(from.length, 1))) ? mkData([[plain(b), true]]) : b);
    at = j + from.length;
    done++;
    if (from === "") { if (at < s.length) out.push(cut(v, at, at + 1)); at++; }
  }
  if (at <= s.length) out.push(cut(v, at, s.length));
  return pieces(out.flatMap(piecesOf));
}
// `sep.join(xs)` with each part's origin.
function joinText(sep, xs) {
  const n = xs.length;
  if (n === 0) return "";
  if (n === 1) {
    const x = xs[0];
    return x instanceof Data ? (x.pieces.length > 0 ? x : "") : x;
  }
  const items = [];
  for (let i = 0; i < n; i++) {
    if (i > 0 && sep !== "") items.push(sep);
    items.push(xs[i]);
  }
  return mergePieceRuns(items);
}
function joinValues(sep, xs) {
  const n = xs.length;
  if (n === 0) return "";
  if (n === 1) {
    const x = xs[0];
    if (typeof x === "string") return x;
    if (x instanceof Data) return x.pieces.length > 0 ? x : "";
    return str(x);
  }
  let anyData = sep instanceof Data;
  const items = [];
  for (let i = 0; i < n; i++) {
    const x = xs[i];
    if (typeof x === "string") {
      items.push(x);
    } else if (x instanceof Data) {
      anyData = true;
      items.push(x);
    } else {
      const s = str(x);
      if (s instanceof Data) anyData = true;
      items.push(s);
    }
  }
  if (!anyData) return items.join(sep);
  return joinText(sep, items);
}
// Upper or lower case, piece by piece.
const caseText = (v, f) => isData(v) ? pieces(v.pieces.map(([text, d]) => [f(text), d])) : f(v);
const title = s => s.replace(/[A-Za-z]+/g, w => w[0].toUpperCase() + w.slice(1).toLowerCase());
// A dict written with keys that are not strings (`{0: "a", 512: "b"}`).
const MAP = {
  get: m => (k, d) => { for (const [key, v] of m) if (eq(key, k)) return v; return d === undefined ? null : d; },
  items: m => () => [...m.entries()], keys: m => () => [...m.keys()], values: m => () => [...m.values()],
};
export const pairs = list => new Map(list);
// The template sandbox refuses calls that change a list or dict.
const mutation = name => () => fail("SecurityError: the template may not call '" + name + "'");
const STR = {
  strip: s => c => strip(s, c, true, true), lstrip: s => c => strip(s, c, true, false), rstrip: s => c => strip(s, c, false, true),
  split: s => (...a) => { const [p, k] = split(a); return pySplit(s, p[0] ?? k.sep, p[1] ?? k.maxsplit); },
  rsplit: s => (...a) => { const [p, k] = split(a); return pyRsplit(s, p[0] ?? k.sep, p[1] ?? k.maxsplit); },
  splitlines: s => () => s === "" ? [] : s.replace(/\r\n?/g, "\n").replace(/\n$/, "").split("\n"),
  startswith: s => p => starts(s, p, (x, y) => x.startsWith(y)), endswith: s => p => starts(s, p, (x, y) => x.endsWith(y)),
  replace: s => (a, b, n) => replaceText(s, a, b, n),
  upper: s => () => s.toUpperCase(), lower: s => () => s.toLowerCase(), title: s => () => title(s),
  capitalize: s => () => s === "" ? s : s[0].toUpperCase() + s.slice(1).toLowerCase(),
  join: s => xs => { const parts = iter(xs).map(x => isText(x) ? x : fail("TypeError: sequence item: expected str")); return isData(s) || parts.some(isData) ? joinText(s, parts) : parts.join(s); },
  find: s => x => s.indexOf(x), rfind: s => x => s.lastIndexOf(x),
  index: s => x => s.indexOf(x) < 0 ? fail("ValueError: substring not found") : s.indexOf(x),
  count: s => x => x === "" ? s.length + 1 : s.split(x).length - 1,
  isdigit: s => () => /^\d+$/.test(s), isalpha: s => () => /^[A-Za-z]+$/.test(s), isalnum: s => () => /^[A-Za-z0-9]+$/.test(s),
  isspace: s => () => /^\s+$/.test(s), isupper: s => () => /[A-Z]/.test(s) && s === s.toUpperCase(), islower: s => () => /[a-z]/.test(s) && s === s.toLowerCase(),
  format: s => (...a) => { const [p, k] = split(a); let i = 0; return s.replace(/\{(\w*)\}/g, (m, n) => str(n === "" ? p[i++] : /^\d+$/.test(n) ? p[Number(n)] : k[n])); },
  removeprefix: s => p => s.startsWith(p) ? s.slice(p.length) : s, removesuffix: s => p => p && s.endsWith(p) ? s.slice(0, -p.length) : s,
  partition: s => sep => { const j = s.indexOf(sep); return j < 0 ? [s, "", ""] : [s.slice(0, j), sep, s.slice(j + sep.length)]; },
  zfill: s => n => s.padStart(n, "0"), encode: s => () => s,
};
function dictGetMethod(k, v) {
  if (typeof k !== "string" && k instanceof Data) k = k._text !== undefined ? k._text : textOf(k);
  if (typeof k === "string") {
    const val = this[k];
    if (val !== undefined || k in this) return val;
  }
  return v === undefined ? null : v;
}
function dictItemsMethod() {
  const ks = keysOf(this);
  const vs = Object.values(this);
  const out = [];
  for (let i = 0; i < ks.length; i++) out.push([ks[i], vs[i]]);
  return out;
}
const DICT = {
  get: d => dictGetMethod.bind(d),
  items: d => dictItemsMethod.bind(d), keys: d => () => keysOf(d),
  values: d => () => Object.values(d),
  copy: d => () => sameKind(d, {...d}),
  update: () => mutation("update"), pop: () => mutation("pop"), popitem: () => mutation("popitem"), setdefault: () => mutation("setdefault"), clear: () => mutation("clear"),
};
const LIST = {
  index: xs => x => { const i = xs.findIndex(y => eq(y, x)); return i < 0 ? fail("ValueError: value is not in list") : i; },
  count: xs => x => xs.filter(y => eq(y, x)).length, copy: xs => () => [...xs],
  append: () => mutation("append"), extend: () => mutation("extend"), pop: () => mutation("pop"), insert: () => mutation("insert"),
  remove: () => mutation("remove"), reverse: () => mutation("reverse"), sort: () => mutation("sort"), clear: () => mutation("clear"),
};

// `o.name` (Jinja tries an attribute, then an item).
// A string method's parts of text with origins (`split`, `partition`, `splitlines`), each keeping
// its origins: each part is cut where it lies. `sep`: the text between parts, where they lie one
// after another (`split` with a separator; "" for `partition`); else each is found after the last
// (whitespace and line breaks, which a part does not hold, lie between).
function piecesAt(v, parts, sep) {
  const s = plain(v);
  let at = 0;
  return parts.map(x => {
    const j = sep === undefined ? s.indexOf(x, at) : at;
    at = j + x.length + (sep ?? "").length;
    return cut(v, j, j + x.length);
  });
}
// `split` and `rsplit` on text with origins.
const splitText = name => v => (...a) => {
  const given = a.map(x => isKw(x) ? kw(plainDeep(x)) : plain(x));
  if (!isData(v)) return STR[name](v)(...given);
  const [p, k] = split(given);
  const sep = p[0] ?? k.sep;
  return piecesAt(v, STR[name](textOf(v))(...given), sep === undefined || sep === null ? undefined : sep);
};
const TEXT = {
  split: splitText("split"), rsplit: splitText("rsplit"),
  partition: v => sep => isData(v) ? piecesAt(v, STR.partition(textOf(v))(plain(sep)), "") : STR.partition(v)(plain(sep)),
  splitlines: v => () => isData(v) ? piecesAt(v, STR["splitlines"](textOf(v))()) : STR["splitlines"](v)(),
  strip: v => c => stripText(v, c, true, true), lstrip: v => c => stripText(v, c, true, false), rstrip: v => c => stripText(v, c, false, true),
  join: v => xs => STR.join(v)(xs), replace: v => (a, b, n) => replaceText(v, a, b, n),
  upper: v => () => caseText(v, x => x.toUpperCase()), lower: v => () => caseText(v, x => x.toLowerCase()),
};
// A string method, on text that may hold data: those in `TEXT` keep each piece's origin; any other
// method on data, or given data, gives data.
const textMethod = (o, name) => (...args) => {
  if (name in TEXT) return TEXT[name](o)(...args);
  const r = STR[name](plain(o))(...args.map(plainDeep));
  if (!isData(o) && !args.some(hasData)) return r;
  return isList(r) ? r.map(x => marked(x, o, ...args)) : marked(r, o, ...args);
};
export function attr(o, name) {
  if (typeof name !== "string" && name instanceof Data) name = name._text !== undefined ? name._text : textOf(name);
  if (isPlainObject(o)) {
    if (o instanceof Data) return name in STR ? textMethod(o, name) : undefined;
    if (!(name in DICT)) return o[name];
    if (!(o instanceof DataDict) && (o instanceof Namespace || o instanceof Loop || o instanceof Cycler || o instanceof Joiner)) return o[name];
    if (name === "get") return dictGetMethod.bind(o);
    if (name === "items") return dictItemsMethod.bind(o);
    return DICT[name](o);
  }
  if (o === undefined) return fail("UndefinedError: value is undefined and has no attribute '" + name + "'");
  if (o === null) return undefined;
  if (typeof o === "string") return name in STR ? (name in TEXT ? TEXT[name](o) : textMethod(o, name)) : undefined;
  if (Array.isArray(o)) return name in LIST ? LIST[name](o) : undefined;
  if (o instanceof Map) return name in MAP ? MAP[name](o) : undefined;
  // `dict.x`: the class has no attribute x, so Jinja reads `dict['x']`, which on Python 3.9 and
  // later is a generic alias of dict, and calling it calls dict (GigaChat 3.5 writes
  // `dict.from_keys(pairs)`). `dict.fromkeys` is the real class method.
  if (o === dict || o === J.dict) return name === "fromkeys" ? (keys, v) => dict(iter(keys).map(key => [key, v === undefined ? null : v])) : dict;
  return undefined;
}
// `o[key]` (Jinja tries an item, then an attribute).
export function item(o, key) {
  if (key instanceof Data) key = key._text !== undefined ? key._text : textOf(key);
  if (o === undefined) return fail("UndefinedError: value is undefined and has no element");
  if (o === null) return undefined;
  if (Array.isArray(o)) {
    if (typeof key === "number") return o[key < 0 ? key + o.length : key];
    return typeof key === "string" ? attr(o, key) : undefined;
  }
  if (typeof o === "string") {
    if (typeof key === "number") { const items = [...o]; return items[key < 0 ? key + items.length : key]; }
    return typeof key === "string" ? attr(o, key) : undefined;
  }
  if (isPlainObject(o)) {
    if (o instanceof Data) return typeof key === "number" ? marked(item(textOf(o), key), o) : attr(o, key);
    if (o instanceof Loop || o instanceof Namespace) return o[key];
    return typeof key === "string" && key in o ? o[key] : typeof key === "string" && key in DICT ? DICT[key](o) : undefined;
  }
  if (o instanceof Map) { for (const [k, v] of o) if (eq(k, key)) return v; return undefined; }
  return undefined;
}
// A call: `f(args, kw({..}))`.
export function call(f, ...args) {
  if (typeof f !== "function") return fail(f === undefined ? "UndefinedError: value is undefined and cannot be called" : "TypeError: object is not callable");
  return f(...args);
}

// ---- namespace, loop, cycler, joiner ----
export class Namespace { constructor(o) { Object.assign(this, o); delete this.__kw; } }
function namespaceRest(a) {
  const [p, k] = split(a);
  return new Namespace({...(p[0] || {}), ...k});
}
export function namespace(...a) {
  if (a.length === 1) {
    const a0 = a[0];
    if (isPlainObject(a0) && !(a0 instanceof Data) && a0.__kw === true) return new Namespace(a0);
  }
  return namespaceRest(a);
}
export function setattr(ns, name, value) {
  if (!(ns instanceof Namespace)) fail("TemplateRuntimeError: cannot assign attribute on a non-namespace object");
  ns[name] = value;
}
export class Loop {
  constructor(items, depth0) { this.items = items; this.length = items.length; this.index0 = 0; this.depth0 = depth0 || 0; this.last_changed = undefined; this.has_changed = false; }
  get index() { return this.index0 + 1; }
  get first() { return this.index0 === 0; }
  get last() { return this.index0 === this.length - 1; }
  get revindex() { return this.length - this.index0; }
  get revindex0() { return this.length - this.index0 - 1; }
  get depth() { return this.depth0 + 1; }
  get previtem() { return this.index0 > 0 ? this.items[this.index0 - 1] : undefined; }
  get nextitem() { return this.index0 < this.length - 1 ? this.items[this.index0 + 1] : undefined; }
  get cycle() { return (...xs) => xs[this.index0 % xs.length]; }
  get changed() { return (...xs) => { const same = this.has_changed && eq(this.last_changed, xs); this.has_changed = true; this.last_changed = xs; return !same; }; }
}
export class Cycler {
  constructor(items) { this.items = items; this.pos = 0; }
  get current() { return this.items[this.pos]; }
  get next() { return () => { const v = this.items[this.pos]; this.pos = (this.pos + 1) % this.items.length; return v; }; }
  get reset() { return () => { this.pos = 0; }; }
}
export const cycler = (...xs) => new Cycler(xs);
export class Joiner { constructor(sep) { this.sep = sep; this.used = false; } }
export const joiner = (sep = ", ") => { const j = new Joiner(sep); return () => { if (!j.used) { j.used = true; return ""; } return j.sep; }; };
export function range(a, b, c) {
  if (b === undefined) { b = a; a = 0; }
  const step = c === undefined ? 1 : c, out = [];
  if (step === 0) fail("ValueError: range() arg 3 must not be zero");
  for (let i = a; step > 0 ? i < b : i > b; i += step) out.push(i);
  return out;
}
// dict(mapping, **kw) or dict(pairs, **kw): a list of key-value pairs gives a dict of them, with
// non-string keys kept (as a Map, like a dict literal with such keys).
function dictRest(a) {
  // Keys read as text; a dict with a key from the conversation, or made from one, is one too.
  const given = a.map(x => x instanceof Map ? [...x.entries()] : x);
  const fromData = given.some(x => isDataDict(x) || (isList(x) && x.some(e => isList(e) && isData(e[0]))));
  // (A dict with a key that is not text is a Map, whose keys keep their origin.)
  const text = given.every(x => !isList(x) || x.every(e => !isList(e) || isText(e[0])));
  const made = dictOf(...given.map(x => isList(x) && text ? x.map(e => isList(e) ? [plain(e[0]), ...e.slice(1)] : e) : x));
  if (!fromData) return made;
  if (isMap(made)) return dataDict(made);
  // (A Map's keys from a dict of the conversation, given as keywords, are data.)
  const named = given.at(-1);
  return isDataDict(named) && made instanceof Map ? new Map([...made.entries()].map(([k, x]) => [isStr(k) && k in named ? mkData([[k, true]], k) : k, x])) : made;
}
export function dict(...a) {
  if (a.length === 2) {
    const src = a[0], k = a[1];
    if (isPlainObject(src) && !(src instanceof Data) && isPlainObject(k) && !(k instanceof Data) && k.__kw === true) {
      const o = (src instanceof DataDict || k instanceof DataDict) ? new DataDict() : {};
      Object.assign(o, src, k);
      delete o.__kw;
      return o;
    }
  }
  return dictRest(a);
}
function dictOf(...a) {
  const [p, k] = split(a);
  const named = Object.entries(k).filter(([key]) => key !== "__kw");
  const src = p[0];
  if (isList(src)) {
    const entries = [...src.map(e => {
      const pair = [...iter(e)];
      if (pair.length !== 2) fail("ValueError: dictionary update sequence element has length " + String(pair.length) + "; 2 is required");
      return pair;
    }), ...named];
    if (entries.every(([key]) => isStr(key))) { let o = {}; for (const [key, v] of entries) o[key] = v; return o; }
    let m = new Map();
    for (const [key, v] of entries) { const same = [...m.keys()].find(x => eq(x, key)); m.set(same === undefined ? key : same, v); }
    return m;
  }
  const o = {...(src || {}), ...k};
  delete o.__kw;
  return o;
}
export function raise_exception(message) { throw new Error(message); }
export const strftime_now = fmt => formatNow(fmt);

// ---- filters ----
const getter = name => { const path = String(plain(name)).split("."); return v => path.reduce((o, k) => o === undefined || o === null ? undefined : (/^\d+$/.test(k) ? item(o, Number(k)) : item(o, k)), v); };
const TESTS = {
  defined: v => v !== undefined, undefined: v => v === undefined, none: v => v === null,
  string: v => isStr(v), mapping: v => isMap(v), number: v => isNum(v) || isBool(v),
  integer: v => isNum(v) && Number.isInteger(v) && formatPythonValue(v).indexOf(".") < 0, float: v => isNum(v) && formatPythonValue(v).indexOf(".") >= 0,
  boolean: v => isBool(v), true: v => v === true, false: v => v === false,
  iterable: v => isStr(v) || isList(v) || isMap(v) || v === undefined, sequence: v => isStr(v) || isList(v) || isMap(v),
  callable: v => isFn(v), sameas: (v, o) => v === o,
  equalto: (v, o) => eq(v, o), eq: (v, o) => eq(v, o), "==": (v, o) => eq(v, o), ne: (v, o) => !eq(v, o), "!=": (v, o) => !eq(v, o),
  lt: (v, o) => lt(v, o), lessthan: (v, o) => lt(v, o), "<": (v, o) => lt(v, o), le: (v, o) => le(v, o), "<=": (v, o) => le(v, o),
  gt: (v, o) => gt(v, o), greaterthan: (v, o) => gt(v, o), ">": (v, o) => gt(v, o), ge: (v, o) => ge(v, o), ">=": (v, o) => ge(v, o),
  in: (v, o) => has(v, o), odd: v => v % 2 === 1, even: v => v % 2 === 0, divisibleby: (v, n) => v % n === 0,
  lower: v => str(v) === str(v).toLowerCase(), upper: v => str(v) === str(v).toUpperCase(),
  truthy: v => t(v), falsy: v => !t(v),
};
function testRest(name, val, args) {
  return TESTS[name](val, ...args.map(plain));
}
export function test(name, v, ...args) {
  const val = v instanceof Data ? (v._text !== undefined ? v._text : textOf(v)) : v;
  if (args.length === 0) {
    if (name === "string") return typeof val === "string";
    if (name === "mapping") return isPlainObject(val);
    if (name === "iterable") return typeof val === "string" || Array.isArray(val) || isPlainObject(val) || val === undefined;
    if (name === "defined") return val !== undefined;
    if (name === "undefined") return val === undefined;
    if (name === "none") return val === null;
    if (name in TESTS) return TESTS[name](val);
    fail("TemplateAssertionError: No test named '" + name + "'");
  }
  if (!(name in TESTS)) fail("TemplateAssertionError: No test named '" + name + "'");
  if (args.length === 1) {
    const a0 = args[0];
    return TESTS[name](val, a0 instanceof Data ? (a0._text !== undefined ? a0._text : textOf(a0)) : a0);
  }
  return testRest(name, val, args);
}
// The test or the truthiness a `select`-like filter applies.
const pred = args => args.length ? v => test(args[0], v, ...args.slice(1)) : v => t(v);
const escape = s => str(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/'/g, "&#39;").replace(/"/g, "&#34;");
const FILTERS = {
  trim: (v, c) => strip(str(v), c, true, true),
  tojson: (v, ...a) => { const [p, k] = split(a); const indent = p[0] ?? k.indent; def(v); return formatJSON(v, {ascii: k.ensure_ascii === true, ...(indent === undefined || indent === null ? {} : {indent}), ...(k.separators ? {separators: k.separators} : {}), ...(k.sort_keys ? {sortKeys: true} : {})}); },
  length: v => len(v), count: v => len(v),
  string: v => str(v), safe: v => v, e: v => escape(v), escape: v => escape(v), forceescape: v => escape(v),
  upper: v => str(v).toUpperCase(), lower: v => str(v).toLowerCase(), title: v => title(str(v)),
  capitalize: v => STR.capitalize(str(v))(),
  replace: (v, a, b, n) => STR.replace(str(v))(str(a), str(b), n),
  default: (v, ...a) => { const [p, k] = split(a); const d = p.length ? p[0] : "", loose = p[1] ?? k.boolean; return v === undefined || (loose && !t(v)) ? d : v; },
  d: (v, ...a) => FILTERS.default(v, ...a),
  first: v => iter(def(v))[0], last: v => { const xs = iter(def(v)); return xs[xs.length - 1]; },
  list: v => [...iter(v)], reverse: v => isStr(v) ? [...v].reverse().join("") : [...iter(v)].reverse(),
  join: (v, ...a) => { const [p, k] = split(a); const sep = p[0] ?? k.d ?? "", at = p[1] ?? k.attribute; return iter(v).map(x => str(at === undefined ? x : getter(at)(x))).join(sep); },
  int: (v, d = 0) => { if (isBool(v)) return v ? 1 : 0; if (isNum(v)) return Math.trunc(v); const s = str(v).trim(); return /^[+-]?\d+$/.test(s) ? parseInt(s) : /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s) ? Math.trunc(Number(s)) : d; },
  float: (v, d = 0.0) => { const n = isNum(v) ? v : Number(str(v).trim()); return Number.isNaN(n) ? d : n; },
  abs: v => Math.abs(num(v)), round: (v, n = 0) => { const f = 10 ** n; return Math.round(num(v) * f) / f; },
  sum: (v, ...a) => { const [p, k] = split(a); const at = p[0] ?? k.attribute, start = p[1] ?? k.start ?? 0; return iter(v).reduce((s, x) => add(s, at === undefined ? x : getter(at)(x)), start); },
  min: v => iter(v).reduce((m, x) => m === undefined || lt(x, m) ? x : m, undefined),
  max: v => iter(v).reduce((m, x) => m === undefined || gt(x, m) ? x : m, undefined),
  items: v => v === undefined ? [] : v instanceof Map ? [...v.entries()] : isMap(v) ? Object.entries(v) : fail("TypeError: Can only get item pairs from a mapping."),
  dictsort: v => Object.entries(v).sort((a, b) => order(a[0].toLowerCase(), b[0].toLowerCase())),
  sort: (v, ...a) => { const [p, k] = split(a); const reverse = p[0] ?? k.reverse, at = k.attribute; const key = at === undefined ? x => x : getter(at); const low = x => (x = plain(x), isStr(x) && !(p[1] ?? k.case_sensitive) ? x.toLowerCase() : x); const xs = [...iter(v)].map((x, i) => [x, i]).sort((x, y) => order(low(key(x[0])), low(key(y[0]))) || x[1] - y[1]).map(x => x[0]); return reverse ? xs.reverse() : xs; },
  unique: v => { const low = x => (x = plain(x), isStr(x) ? x.toLowerCase() : x); const out = []; for (const x of iter(v)) if (!out.some(y => eq(low(x), low(y)))) out.push(x); return out; },
  map: (v, ...a) => { if (!t(v)) return []; const [p, k] = split(a); if (k.attribute !== undefined) { const g = getter(k.attribute); return iter(v).map(x => { const r = g(x); return r === undefined && "default" in k ? k.default : r; }); } return iter(v).map(x => filter(p[0], x, ...p.slice(1))); },
  // A value that is false (None, an empty string) selects nothing, as in Jinja.
  select: (v, ...a) => t(v) ? iter(v).filter(pred(a)) : [], reject: (v, ...a) => t(v) ? iter(v).filter(x => !pred(a)(x)) : [],
  selectattr: (v, name, ...a) => { if (!t(v)) return []; const g = getter(name), f = pred(a); return iter(v).filter(x => f(g(x))); },
  rejectattr: (v, name, ...a) => { if (!t(v)) return []; const g = getter(name), f = pred(a); return iter(v).filter(x => !f(g(x))); },
  indent: (v, ...a) => { const [p, k] = split(a); const width = p[0] ?? k.width ?? 4, first = p[1] ?? k.first ?? false, blank = p[2] ?? k.blank ?? false; const pad = isStr(width) ? width : " ".repeat(width); const lines = (str(v) + "\n").split("\n"); const body = lines.slice(0, -1); const out = body.map((l, i) => (i === 0 ? first : true) && (blank || l !== "") ? pad + l : l).join("\n"); return out; },
  wordcount: v => (str(v).match(/\w+/g) || []).length,
  truncate: (v, n = 255, kill = false, end = "...") => { const s = str(v); if (s.length <= n + 5) return s; if (kill) return s.slice(0, n - end.length) + end; const cut = s.slice(0, n - end.length); const j = cut.lastIndexOf(" "); return (j < 0 ? cut : cut.slice(0, j)) + end; },
  batch: (v, n, fill) => { const xs = iter(v), out = []; for (let i = 0; i < xs.length; i += n) { const row = xs.slice(i, i + n); while (fill !== undefined && row.length < n) row.push(fill); out.push(row); } return out; },
  format: (v, ...a) => format(str(v), a), striptags: v => str(v).replace(/<[^>]*>/g, "").replace(/\s+/g, " ").trim(),
  attr: (v, name) => attr(v, name), pprint: v => str(v), center: (v, n = 80) => { const s = str(v), pad = Math.max(0, n - s.length); return " ".repeat(Math.floor(pad / 2)) + s + " ".repeat(pad - Math.floor(pad / 2)); },
  urlencode: v => encodeURIComponent(str(v)), xmlattr: v => Object.entries(v).filter(e => e[1] !== null && e[1] !== undefined).map(e => " " + e[0] + '="' + escape(e[1]) + '"').join(""),
};
// Filters on values that hold data: those that pass items through (`PASS`) keep them; those that
// make text from text keep origins where `TEXT` does; any other that makes text from data gives
// data.
const PASS = {
  first: true, last: true, select: true, reject: true, selectattr: true, rejectattr: true, map: true, sort: true,
  unique: true, batch: true, default: true, d: true, attr: true, sum: true, min: true, max: true, safe: true,
  length: true, count: true,
};
const DATA_FILTERS = {
  trim: (v, c) => stripText(str(v), c, true, true), upper: v => caseText(str(v), x => x.toUpperCase()), lower: v => caseText(str(v), x => x.toLowerCase()),
  replace: (v, a, b, n) => replaceText(str(v), str(a), str(b), n), string: v => str(v), pprint: v => str(v),
  join: (v, ...a) => { const [p, k] = split(a); const sep = p[0] ?? k.d ?? "", at = p[1] ?? k.attribute; return joinText(sep, iter(v).map(x => str(at === undefined ? x : getter(plain(at))(x)))); },
  list: v => isData(v) ? iter(v) : [...iter(v)], reverse: v => isData(v) ? marked(FILTERS.reverse(textOf(v)), v) : FILTERS.reverse(v),
  items: v => isMap(v) ? DICT.items(v)() : FILTERS.items(v),
  dictsort: v => Object.entries(v).sort((a, b) => order(a[0].toLowerCase(), b[0].toLowerCase())).map(([k, x]) => [keyOf(v, k), x]),
};
// Whether a filter's value or argument holds data (a container is looked through).
const holdsData = x => x instanceof Data || ((Array.isArray(x) || isPlainObject(x) || x instanceof Map) && hasData(x));
function filterRest(name, v, args) {
  if (name in PASS) return FILTERS[name](v, ...args);
  if (!holdsData(v) && !args.some(holdsData)) return FILTERS[name](v, ...args);
  if (name in DATA_FILTERS) return DATA_FILTERS[name](v, ...args);
  const r = FILTERS[name](plainDeep(v), ...args.map(plainDeep));
  if (!Array.isArray(r)) return marked(r, v, ...args);
  const out = [];
  for (let i = 0; i < r.length; i++) out.push(marked(r[i], v, ...args));
  return out;
}
export function filter(name, v, ...args) {
  if (name === "length" || name === "count") return len(v);
  const argc = args.length;
  if (name === "join" && argc <= 1) {
    const sep = argc === 0 ? "" : args[0];
    if (typeof sep === "string" || sep instanceof Data) return joinValues(sep, iter(v));
  }
  if (!(name in FILTERS)) fail("TemplateAssertionError: No filter named '" + name + "'");
  if (argc === 0) {
    if (name in PASS || !holdsData(v)) return FILTERS[name](v);
    if (name in DATA_FILTERS) return DATA_FILTERS[name](v);
    const r = FILTERS[name](plainDeep(v));
    if (!Array.isArray(r)) return marked(r, v);
    const out = [];
    for (let i = 0; i < r.length; i++) out.push(marked(r[i], v));
    return out;
  }
  if (argc === 1) {
    const a0 = args[0];
    if (name in PASS || (!holdsData(v) && !holdsData(a0))) return FILTERS[name](v, a0);
    if (name in DATA_FILTERS) return DATA_FILTERS[name](v, a0);
    const r = FILTERS[name](plainDeep(v), plainDeep(a0));
    if (!Array.isArray(r)) return marked(r, v, a0);
    const out = [];
    for (let i = 0; i < r.length; i++) out.push(marked(r[i], v, a0));
    return out;
  }
  return filterRest(name, v, args);
}

// A call's positional and keyword arguments.
export const args = list => split(list);
// `a, b = value`.
export function unpack(v, n) {
  const items = iter(def(v));
  if (items.length !== n) fail("ValueError: " + (items.length < n ? "not enough" : "too many") + " values to unpack (expected " + n + ")");
  return items;
}

export const loop = items => new Loop(items);
// A dict written with computed keys (`{key: value}` where the key is an expression): keys read as
// text.
export function obj(entries) {
  const o = entries.some(e => isData(e[0])) ? dataDict({}) : {};
  for (const [k, v] of entries) o[plain(k)] = v;
  return o;
}
// A value with every dict's keys in Python's sorted order, at any depth (Kimi's code sorts the
// tools this way before its template runs).
export function deep_sort(v) {
  if (isList(v)) return v.map(deep_sort);
  if (!isMap(v)) return v;
  const out = sameKind(v, {});
  for (const k of Object.keys(v).sort((a, b) => order(a, b))) out[k] = deep_sort(v[k]);
  return out;
}
const _jr = __jinjaRuntime(Data, DataDict, Namespace, Loop, Cycler, Joiner, attr, item, iter, test, str, concat, join, add, namespace, dict, slice, filter, neg, unpack, args, deep_sort);
// Everything above, as the one name converted views use.
export const J = Object.freeze({
  kw: _jr.kw, t: _jr.t, str: _jr.str, eq: _jr.eq, lt: _jr.lt, le: _jr.le, gt: _jr.gt, ge: _jr.ge,
  has: _jr.has, add: _jr.add, sub: _jr.sub, mul, div, floordiv, mod, pow, neg: _jr.neg, concat: _jr.concat,
  iter: _jr.iter, len: _jr.len, slice: _jr.slice, attr: _jr.attr, item: _jr.item, call: _jr.call,
  namespace: _jr.namespace, setattr: _jr.setattr, loop: _jr.loop, cycler, joiner, range, dict: _jr.dict,
  raise_exception, strftime_now, test: _jr.test, filter: _jr.filter, args: _jr.args, unpack: _jr.unpack, pairs, deep_sort: _jr.deep_sort,
  join: _jr.join, obj, plainDeep, marked, data: _jr.data, piecesOfText, textOf,
});
