// Qwen4: a port of the repository's Python encoder (encoding_qwen4.py, Qwen4ChatEncoder), which
// builds the prompt as a list of segments and tokenizes each segment on its own. A segment is
// either scaffolding (control tokens and the text around them) or data (message text, tool
// schemas, arguments), and data never becomes a control token. Here each segment is a <box> (a
// hard tokenization boundary) and all text is safe text, so the ids are the encoder's.
"use strict_tokens";
"use safe_text";
import { QWEN4_TOOLS_EXAMPLE as TOOLS_EXAMPLE, QWEN4_TOOLS_PROSE as TOOLS_PROSE, QWEN4_TOOLS_PROSE_2 as TOOLS_PROSE_2 } from "../third_party/qwen/qwen.tsx";

const present = x => x !== undefined && x !== null;
const ROLES = ["system", "user", "assistant", "tool"];
const EFFORTS = ["xhigh", "high", "low", "off"];

// Python's json.dumps(v, ensure_ascii=False) for a non-string value.
const asText = v => typeof v === "string" ? v : formatJSON(v);

// A segment list: [{s: text or fragment, data: bool}]. Empty text is no segment.
const sp = (segs, s) => { if (s !== "") segs.push({s, data: false}); };
const dt = (segs, s) => { if (s !== "") segs.push({s, data: true}); };

// (enable_thinking, reasoning_effort) -> the effort in force (THINKING_MAPPING).
function effortOf(enable_thinking, reasoning_effort) {
  const t = present(enable_thinking) ? enable_thinking : null;
  const e = present(reasoning_effort) ? reasoning_effort : null;
  if (t !== null && typeof t !== "boolean") throw new Error("ValueError: unsupported enable_thinking value: " + formatPythonValue(t) + ", expected True, False, or None");
  if (e !== null && !EFFORTS.includes(e)) throw new Error("ValueError: unsupported reasoning_effort value: " + formatPythonValue(e) + ", expected one of ('xhigh', 'high', 'low', 'off')");
  if (t === null) return e === null ? "high" : e;
  if (t === true) {
    if (e === "off") throw new Error("ValueError: conflict thinking settings: enable_thinking=True reasoning_effort='off' ");
    return e === null ? "high" : e;
  }
  if (e !== null && e !== "off") throw new Error("ValueError: conflict thinking settings: enable_thinking=False reasoning_effort=" + formatPythonValue(e) + " ");
  return "off";
}

// Call id -> [1-based position, name], first occurrence kept, id-less entries skipped.
function callIndex(calls) {
  const index = {};
  if (!Array.isArray(calls)) return index;
  calls.forEach((c, i) => {
    if (!isPlainObject(c) || !present(c.id)) return;
    const key = String(c.id);
    if (key in index) return;
    index[key] = i + 1;
  });
  return index;
}

// Each run of tool messages in the order of the preceding assistant's calls, when every
// message in the run names one of them (tool_call_id, else id); otherwise as given.
function reorderToolResults(msgs) {
  let out = [];
  let index = {};
  let i = 0;
  while (i < msgs.length) {
    const m = msgs[i];
    if (m.role !== "tool") {
      if (m.role === "assistant") index = callIndex(m.tool_calls);
      out.push(m);
      i++;
      continue;
    }
    let run = [];
    let unresolved = false;
    while (i < msgs.length && msgs[i].role === "tool") {
      const t = msgs[i];
      const cid = "tool_call_id" in t ? t.tool_call_id : t.id;
      const pos = present(cid) && String(cid) in index ? index[String(cid)] : null;
      if (pos === null) unresolved = true;
      run.push({pos, off: run.length, t});
      i++;
    }
    if (!unresolved) run = [...run].sort((a, b) => a.pos - b.pos || a.off - b.off);
    out = [...out, ...run.map(r => r.t)];
  }
  return out;
}

function normalizeMessages(messages, preserve_thinking) {
  if (present(preserve_thinking) && typeof preserve_thinking !== "boolean") throw new Error("ValueError: unsupported preserve_thinking value: " + formatPythonValue(preserve_thinking) + ", expected True, False, or None");
  const preserve = present(preserve_thinking) ? preserve_thinking : true;
  let msgs = messages.map(m => {
    let n = {...m};
    if (n.role === "developer") n.role = "system";
    if (!ROLES.includes(n.role)) throw new Error("ValueError: unsupported message role: " + formatPythonValue(n.role) + ", expected ('system', 'user', 'assistant', 'tool')");
    if (!("reasoning_content" in n) && "reasoning" in n) { n.reasoning_content = n.reasoning; delete n.reasoning; }
    return n;
  });
  if (!preserve) {
    let last = -1;
    msgs.forEach((m, i) => { if (m.role === "user") last = i; });
    msgs = msgs.map((m, i) => i < last && m.role === "assistant" ? {...m, reasoning_content: []} : m);
  }
  return reorderToolResults(msgs);
}

function normalizeTools(tools) {
  if (!present(tools) || tools.length === 0) return [];
  return tools.map(t => {
    if (!isPlainObject(t)) throw new Error("ValueError: unsupported tool spec: " + formatPythonValue(t));
    if (t.type === "function" && "function" in t) return t;
    if ("function" in t) return {type: "function", function: t.function};
    return {type: "function", function: t};
  });
}

// `media(part, kind)`: what a layout puts for a picture, sound or video in place of its
// placeholder token (an element carrying the file), or nothing to write the token itself.
function placeholder(segs, open, pad, close, media, part, kind) {
  const element = media ? media(part, kind) : null;
  if (!element) { sp(segs, open + pad + close); return; }
  sp(segs, open);
  segs.push({s: element, data: false});
  sp(segs, close);
}

function renderContent(segs, content, media) {
  if (!present(content)) return;
  if (typeof content === "string" || isFragment(content)) { dt(segs, content); return; }
  if (Array.isArray(content)) {
    for (const part of content) {
      if (typeof part === "string") { dt(segs, part); continue; }
      const type = part.type;
      if (type === "text") dt(segs, present(part.text) ? part.text : "");
      else if (type === "image" || type === "image_url") placeholder(segs, tok.vision_start, tok.image_pad, tok.vision_end, media, part, "image");
      else if (type === "video" || type === "video_url") placeholder(segs, tok.vision_start, tok.video_pad, tok.vision_end, media, part, "video");
      else if (type === "audio" || type === "audio_url") placeholder(segs, tok.audio_start, tok.audio_pad, tok.audio_end, media, part, "audio");
      else throw new Error("ValueError: unsupported content part type: " + formatPythonValue(present(type) ? type : null));
    }
    return;
  }
  dt(segs, asText(content));
}

function reasoningText(r) {
  if (!present(r)) return "";
  if (typeof r === "string") return r;
  if (Array.isArray(r)) return r.map(p => typeof p === "string" ? p : isPlainObject(p) && (!present(p.type) || p.type === "text") ? (present(p.text) ? p.text : "") : asText(p)).join("");
  return asText(r);
}

function argumentPairs(args) {
  if (!present(args)) return [];
  if (typeof args === "string") {
    const s = args.trim();
    if (s === "") return [];
    try { args = JSON.parse(s); } catch (e) { throw new Error("ValueError: tool arguments not valid JSON: " + formatPythonValue(args)); }
  }
  if (isPlainObject(args)) return Object.entries(args);
  if (Array.isArray(args)) {
    let pairs = [];
    for (const item of args) {
      if (!isPlainObject(item)) throw new Error("ValueError: list argument element must be dict, got " + formatPythonValue(item));
      pairs = [...pairs, ...Object.entries(item)];
    }
    return pairs;
  }
  throw new Error("ValueError: unsupported arguments type");
}

function toolCall(segs, tc) {
  const f = isPlainObject(tc.function) ? tc.function : tc;
  const name = present(f.name) ? f.name : "";
  let body = "<function=" + name + ">\n";
  for (const [k, v] of argumentPairs(f.arguments)) body = body + "<parameter=" + asText(k) + ">\n" + asText(v) + "\n</parameter>\n";
  sp(segs, tok.tool_call + "\n");
  dt(segs, body + "</function>\n");
  sp(segs, tok.tool_call_end);
}


function system(segs, m, tools, media) {
  sp(segs, tok.im_start + "system\n");
  let content = [];
  renderContent(content, m.content, media);
  content.forEach(s => segs.push(s));
  if (tools.length > 0) {
    if (content.some(s => s.s !== "")) sp(segs, "\n\n");
    sp(segs, TOOLS_PROSE);
    for (const t of tools) { dt(segs, formatJSON(t)); sp(segs, "\n"); }
    sp(segs, TOOLS_PROSE_2);
    sp(segs, tok.tool_call + "\n");
    dt(segs, TOOLS_EXAMPLE);
    sp(segs, tok.tool_call_end);
  }
  sp(segs, tok.im_end + "\n");
}

function assistant(segs, m, media) {
  sp(segs, tok.im_start + "assistant\n");
  let content = [];
  renderContent(content, m.content, media);
  // The outer whitespace of the content's text, up to the first media segment, is dropped.
  for (const s of content) {
    if (s.s === "") continue;
    if (!s.data) break;
    s.s = s.s.trimStart();
    if (s.s !== "") break;
  }
  for (const s of [...content].reverse()) {
    if (s.s === "") continue;
    if (!s.data) break;
    s.s = s.s.trimEnd();
    if (s.s !== "") break;
  }
  sp(segs, tok.think);
  dt(segs, reasoningText(m.reasoning_content).trim());
  sp(segs, tok.think_end);
  content.forEach(s => { if (s.s !== "") segs.push(s); });
  for (const tc of (present(m.tool_calls) && m.tool_calls.length > 0 ? m.tool_calls : [])) toolCall(segs, tc);
  sp(segs, tok.im_end);
  sp(segs, "\n");
}

export default function Qwen4({ messages, tools, add_generation_prompt = true, enable_thinking, reasoning_effort, preserve_thinking = true, media = null }) {
  const effort = effortOf(enable_thinking, reasoning_effort);
  const msgs = normalizeMessages(messages, preserve_thinking);
  const toolList = normalizeTools(tools);
  const all = [{role: "system", content: "Reasoning effort is set to " + effort + "."}, ...msgs];
  return <>
    {all.map((m, i) => {
      // A model turn logged with exact ids: the generation prompt, then what the model wrote.
      if (m.role === "assistant" && m.generated) {
        return <><box>{tok.im_start + "assistant\n"}</box><box>{tok.think}</box>{effort === "off" && <box>{tok.think_end}</box>}<box>{tokens(m.ids)}</box>
          {m.ids.at(-1) === tok.im_end.id ? "" : <box>{tok.im_end}</box>}<box>{"\n"}</box></>;
      }
      let segs = [];
      if (m.role === "system") system(segs, m, i === 0 ? toolList : [], media);
      else if (m.role === "user") { sp(segs, tok.im_start + "user\n"); renderContent(segs, m.content, media); sp(segs, tok.im_end + "\n"); }
      else if (m.role === "assistant") assistant(segs, m, media);
      else { sp(segs, tok.im_start + "tool\n"); renderContent(segs, m.content, media); sp(segs, "\n" + tok.im_end + "\n"); }
      return segs.map(s => <box>{s.s}</box>);
    })}
    {add_generation_prompt && <span label="generation"><box>{tok.im_start + "assistant\n"}</box><box>{tok.think}</box>{effort === "off" && <box>{tok.think_end}</box>}</span>}
  </>;
}

export { Qwen4 };
