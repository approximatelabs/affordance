// Kimi K3 and K3.1: a port of the repository's Python encoder (encoding_k3.py, XTML), which builds
// the prompt as a list of segments and tokenizes each on its own: structural markers
// (<|open|>, <|close|>, <|sep|>, <|end_of_msg|>) with special tokens recognized, every other piece
// (tag names, attribute names and values, message text) as plain text. Each segment here is a
// <box> (a hard tokenization boundary) and all text is safe text, so the ids are the encoder's.
// Moonshot AI's work under the models' licenses. Notice: ./NOTICE.md
"use strict_tokens";
"use safe_text";

const present = x => x !== undefined && x !== null;
const EFFORTS = ["low", "high", "max"];

// Python's str() of a value, and json.dumps(v, ensure_ascii=False) in both spacings.
const pyStr = v => typeof v === "string" || isFragment(v) ? v : formatPythonValue(v);
const dumps = v => formatJSON(v);
const compact = v => formatJSON(v, {separators: [",", ":"]});

// Dicts with their keys sorted, at every depth.
function deepSort(v) {
  if (Array.isArray(v)) return v.map(deepSort);
  if (!isPlainObject(v)) return v;
  let out = {};
  for (const k of Object.keys(v).sort()) out[k] = deepSort(v[k]);
  return out;
}

// ---- segments: [{s, special}] ----
const seg = (segs, text, special) => { const s = pyStr(text); if (s !== "") segs.push({s, special}); };
const control = (segs, t) => segs.push({s: t, special: true});
const text = (segs, t) => seg(segs, t, false);

function openTag(segs, tag, attrs = []) {
  control(segs, tok.open);
  text(segs, tag);
  for (const [k, v] of attrs) {
    text(segs, " " + k);
    text(segs, "=\"");
    text(segs, String(pyStr(v)).split("&").join("&amp;").split("\"").join("&quot;"));
    text(segs, "\"");
  }
  control(segs, tok.sep);
}

function closeTag(segs, tag) {
  control(segs, tok.close);
  text(segs, tag);
  control(segs, tok.sep);
}

function internalSystem(segs, type, body) {
  openTag(segs, "message", [["role", "system"], ["type", type]]);
  text(segs, body.trim());
  closeTag(segs, "message");
  control(segs, tok.end_of_msg);
}

// ---- tool-call arguments: [key, type, text] triples, or the raw text when not a JSON object ----

const xtmlType = v => typeof v === "boolean" ? "boolean" : v === null ? "null" : typeof v === "number" ? "number" : typeof v === "string" ? "string" : isPlainObject(v) ? "object" : "array";
const xtmlValue = v => typeof v === "string" ? v : dumps(v);

// The end of the JSON value that starts at s[i] (json.JSONDecoder.raw_decode's extent), or an error.
function valueEnd(s, i) {
  const c = s[i];
  if (c === "\"") {
    let j = i + 1;
    while (j < s.length && s[j] !== "\"") j = s[j] === "\\" ? j + 2 : j + 1;
    if (j >= s.length) throw new Error("Unterminated string");
    return j + 1;
  }
  if (c === "{" || c === "[") {
    let depth = 0;
    let j = i;
    while (j < s.length) {
      const d = s[j];
      if (d === "\"") { j = valueEnd(s, j); continue; }
      if (d === "{" || d === "[") depth++;
      if (d === "}" || d === "]") { depth--; if (depth === 0) return j + 1; }
      j++;
    }
    throw new Error("Unterminated value");
  }
  let j = i;
  while (j < s.length && !" \t\n\r,}]:".includes(s[j])) j++;
  if (j === i) throw new Error("Expecting value");
  return j;
}

function rawDecode(s, i) {
  const end = valueEnd(s, i);
  const raw = s.slice(i, end);
  return [JSON.parse(raw), end];
}

function parseArgumentsObject(s) {
  let i = 0;
  const ws = () => { while (i < s.length && " \t\n\r".includes(s[i])) i++; };
  ws();
  if (s[i] !== "{") throw new Error("JSON arguments must be an object");
  i++;
  ws();
  if (i >= s.length) throw new Error("Unexpected end of JSON object");
  let parsed = [];
  if (s[i] === "}") return parsed;
  while (true) {
    const [key, afterKey] = rawDecode(s, i);
    i = afterKey;
    if (typeof key !== "string") throw new Error("JSON object key must be a string");
    ws();
    if (s[i] !== ":") throw new Error("Expects ':'");
    i++;
    ws();
    const start = i;
    const [value, end] = rawDecode(s, i);
    i = end;
    parsed.push([key, xtmlType(value), typeof value === "string" ? value : s.slice(start, end)]);
    ws();
    const c = s[i];
    i++;
    ws();
    if (c === "}") break;
    if (c !== ",") throw new Error("Expect '}' or ','");
  }
  return parsed;
}

// -> {args, block}: the argument triples, or the raw text to put in a <json> block.
function normalizeArguments(a) {
  if (!present(a)) return {args: [], block: null};
  if (isPlainObject(a)) return {args: Object.entries(a).map(([k, v]) => [String(k), xtmlType(v), xtmlValue(v)]), block: null};
  if (typeof a === "string") {
    if (a === "") return {args: [], block: null};
    try { return {args: parseArgumentsObject(a), block: null}; } catch (e) { return {args: [], block: a}; }
  }
  throw new TypeError("Kimi K3 tool call arguments must be a dict or a JSON object string.");
}

// ---- messages ----

function callIndex(calls) {
  let index = {};
  if (!Array.isArray(calls)) return index;
  calls.forEach((c, i) => {
    if (!isPlainObject(c) || !present(c.id)) return;
    const key = String(c.id);
    if (key in index) return;
    const name = isPlainObject(c.function) ? c.function.name : c.name;
    index[key] = [i + 1, name];
  });
  return index;
}

// Each run of tool messages in the order of the preceding assistant's calls, when every
// message in the run names one of them; a matched message takes that call's tool name.
function reorderToolResults(messages) {
  let out = [];
  let index = {};
  let i = 0;
  while (i < messages.length) {
    const m = messages[i];
    if (isPlainObject(m) && m.role === "assistant") {
      index = m.tool_calls && m.tool_calls.length > 0 ? callIndex(m.tool_calls) : {};
      out.push(m);
      i++;
      continue;
    }
    if (!isPlainObject(m) || m.role !== "tool") { out.push(m); i++; continue; }
    let run = [];
    let unresolved = false;
    while (i < messages.length && isPlainObject(messages[i]) && messages[i].role === "tool") {
      const t = messages[i];
      const cid = "tool_call_id" in t ? t.tool_call_id : t.id;
      const hit = present(cid) && String(cid) in index ? index[String(cid)] : null;
      if (hit === null) unresolved = true;
      run.push({pos: hit === null ? null : hit[0], name: hit === null ? null : hit[1], off: run.length, t});
      i++;
    }
    if (unresolved) { out = [...out, ...run.map(r => r.t)]; continue; }
    run = [...run].sort((a, b) => a.pos - b.pos || a.off - b.off);
    for (const r of run) {
      if (!present(r.name)) { out.push(r.t); continue; }
      let resolved = {...r.t, tool: r.name};
      if ("name" in resolved) resolved.name = r.name;
      out.push(resolved);
    }
  }
  return out;
}

function normalizeMessage(m) {
  if (!isPlainObject(m)) return m;
  let n = {...m};
  if (present(n.tools)) n.tools = deepSort(n.tools);
  if (!n.tool_calls || n.tool_calls.length === 0) return n;
  n.tool_calls = n.tool_calls.map(tc => {
    if (!isPlainObject(tc)) return tc;
    if (isPlainObject(tc.function)) {
      const {args, block} = normalizeArguments(tc.function.arguments);
      return {...tc, function: {...tc.function, arguments: args, _block: block}};
    }
    const {args, block} = normalizeArguments(tc.arguments);
    return {...tc, arguments: args, _block: block};
  });
  return n;
}

// `split`: each part its own piece (K3.1's first encoder, still in copies of it).
function content(segs, m, split) {
  const c = m.content;
  if (typeof c === "string" || isFragment(c)) { text(segs, c); return; }
  if (!present(c)) return;
  const parts = isPlainObject(c) ? Object.keys(c) : [...c];
  const hasReasoning = ["reasoning_content", "reasoning"].some(k => typeof m[k] === "string" && m[k] !== "");
  // Text parts are one piece (so BPE merges across them), unless the message has reasoning.
  if (!split && !hasReasoning && parts.every(p => p.type === "text")) { text(segs, parts.map(p => pyStr(p.text)).join("")); return; }
  for (const p of parts) {
    // The image placeholder is text (not in the vocabulary): the processor replaces it.
    if (p.type === "image" || p.type === "image_url") text(segs, "<|kimi_image_placeholder|>");
    else {
      if (!("text" in p)) throw new Error("KeyError: 'text'");
      text(segs, p.text);
    }
  }
}

function assistantBody(segs, m, thinking, split) {
  if (thinking) {
    const r = m.reasoning_content || m.reasoning;
    openTag(segs, "think");
    if (present(r) && pyStr(r) !== "") text(segs, r);
    closeTag(segs, "think");
  }
  openTag(segs, "response");
  content(segs, m, split);
  closeTag(segs, "response");
  if (m.tool_calls && m.tool_calls.length > 0) {
    openTag(segs, "tools");
    m.tool_calls.forEach((tc, i) => {
      const f = "function" in tc ? tc.function : tc;
      if (!("name" in f)) throw new Error("KeyError: 'name'");
      openTag(segs, "call", [["tool", f.name], ["index", i + 1]]);
      const block = f._block;
      if (present(block)) {
        openTag(segs, "json", [["type", "object"]]);
        text(segs, block);
        closeTag(segs, "json");
      } else {
        for (const [k, type, value] of (present(f.arguments) ? f.arguments : [])) {
          openTag(segs, "argument", [["key", k], ["type", type]]);
          text(segs, value);
          closeTag(segs, "argument");
        }
      }
      closeTag(segs, "call");
    });
    closeTag(segs, "tools");
  }
}

function toolDeclare(segs, tools, dynamic) {
  const body = dynamic
    ? "## New Tools Available\nThe system dynamically extends the toolset via lazy-loading.\nYou have access to all existing and extended tools.\nHere are the specs for the extended tools.\n\n```json\n" + compact(tools) + "\n```"
    : "# Tools\nHere are the available tools, described in JSONSchema.\n\n```json\n" + compact(tools) + "\n```";
  openTag(segs, "message", [["role", "system"], ["type", "tool-declare"]]);
  text(segs, body);
  closeTag(segs, "message");
  control(segs, tok.end_of_msg);
}

function responseSchema(rf) {
  if (!present(rf) || !isPlainObject(rf)) return null;
  const js = rf.json_schema;
  if (!present(js)) return null;
  if (isPlainObject(js)) return "schema" in js ? js.schema : ("json_schema" in js ? js.json_schema : js);
  return js;
}

export default function KimiK3({ messages, tools, add_generation_prompt = true, thinking = true, thinking_effort, tool_choice, response_format, response_schema, split = false, efforts = EFFORTS }) {
  const effort = thinking_effort === undefined ? "max" : thinking_effort;
  const msgs = reorderToolResults(messages).map(normalizeMessage);
  const toolList = deepSort(tools);
  let schema = response_schema;
  if (response_schema === undefined) { const s = responseSchema(response_format); if (s !== null) schema = s; }
  if (present(schema)) schema = deepSort(schema);
  let segs = [];
  if (toolList && toolList.length > 0) toolDeclare(segs, toolList, false);
  if (thinking && present(effort) && !efforts.includes(effort)) throw new Error("AssertionError: Unsupported thinking_effort=" + formatPythonValue(effort) + "; supported values are " + formatPythonValue([...efforts].sort()) + ".");
  if (thinking && efforts.includes(effort)) {
    internalSystem(segs, "thinking-effort", "`thinking_effort` guides on how much to think in your thinking channel (not including the response channel), supported values include `low`, `medium`, `high`, and `max`.\nNow the system is invoked with `thinking_effort=" + effort + "`.");
  }
  let calls = null;
  let toolIndex = 0;
  msgs.forEach((m, i) => {
    if (!isPlainObject(m)) throw new Error("ValueError: Kimi K3 messages must be dicts, got " + typeof m + " at index " + String(i) + ".");
    const role = m.role;
    if (role === "user") {
      openTag(segs, "message", m.name ? [["role", "user"], ["name", m.name]] : [["role", "user"]]);
      content(segs, m, split);
      closeTag(segs, "message");
      control(segs, tok.end_of_msg);
    } else if (role === "system" && m.tools && m.tools.length > 0) {
      toolDeclare(segs, m.tools, true);
    } else if (role === "system") {
      openTag(segs, "message", m.name ? [["role", "system"], ["name", m.name]] : [["role", "system"]]);
      content(segs, m, split);
      closeTag(segs, "message");
      control(segs, tok.end_of_msg);
    } else if (role === "tool") {
      toolIndex++;
      let name = "tool" in m ? m.tool : m.name;
      if (!present(name) && present(calls) && toolIndex <= calls.length) {
        const tc = calls[toolIndex - 1];
        name = ("function" in tc ? tc.function : tc).name;
      }
      if (!present(name)) throw new Error("ValueError: Kimi K3 tool messages need a resolvable tool name: carry `tool`/`name`, or match a preceding assistant tool_call by order.");
      openTag(segs, "message", [["role", "tool"], ["tool", name], ["index", toolIndex]]);
      content(segs, m, split);
      closeTag(segs, "message");
      control(segs, tok.end_of_msg);
    } else if (role === "assistant" && m.generated) {
      // A model turn logged with exact ids: the generation prompt, then what the model wrote.
      calls = present(m.tool_calls) ? m.tool_calls : null;
      toolIndex = 0;
      openTag(segs, "message", [["role", "assistant"]]);
      openTag(segs, thinking ? "think" : "response");
      segs.push({ids: m.ids});
      if (m.ids.at(-1) !== tok.end_of_msg.id) control(segs, tok.end_of_msg);
    } else if (role === "assistant") {
      calls = present(m.tool_calls) ? m.tool_calls : null;
      toolIndex = 0;
      openTag(segs, "message", m.name ? [["role", "assistant"], ["name", m.name]] : [["role", "assistant"]]);
      assistantBody(segs, m, thinking, split);
      closeTag(segs, "message");
      control(segs, tok.end_of_msg);
    } else {
      throw new Error("ValueError: Unknown message role " + formatPythonValue(present(role) ? role : null) + " at index " + String(i) + ".");
    }
  });
  if (tool_choice === "required") internalSystem(segs, "tool-choice", "The system is invoked with `tool_choice=required`.\nYou MUST call tools in the next message.");
  else if (tool_choice === "none") internalSystem(segs, "tool-choice", "The system is invoked with `tool_choice=none`.\nYou MUST NOT call any tools in the next message.");
  const rfType = isPlainObject(response_format) ? ("type" in response_format ? response_format.type : response_format) : response_format;
  if (rfType === "json_object") {
    internalSystem(segs, "response-format", "The system is invoked with `response_format=json_object`.\nYour response must be raw JSON data without markdown code blocks (```json) or any additional formatting.");
  } else if (rfType === "json_schema") {
    internalSystem(segs, "response-format", "The system is invoked with `response_format=json_schema`.\nYour response must be raw JSON data without markdown code blocks (```json) or any additional formatting.\nThe JSON data must match the following schema:\n```json\n" + compact(present(schema) ? schema : null) + "\n```");
  }
  if (add_generation_prompt) {
    openTag(segs, "message", [["role", "assistant"]]);
    openTag(segs, thinking ? "think" : "response");
  }
  // Where the reply starts: in its thinking channel, or in its response (a zero-width span the
  // app reads; it changes no ids).
  const out = segs.map(s => "ids" in s ? <box>{tokens(s.ids)}</box> : <box>{s.s}</box>);
  return add_generation_prompt ? [...out, <span label="generation" think={!!thinking}/>] : out;
}

// Copies of K3.1's first encoder: text parts are pieces of their own; one copy also accepts
// `thinking_effort=medium`.
export const KimiK31Split = state => KimiK3({...state, split: true});
export const KimiK31SplitMedium = state => KimiK3({...state, split: true, efforts: ["low", "medium", "high", "max"]});

export { KimiK3 };
