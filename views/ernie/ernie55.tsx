// ERNIE 5.5: a port of the repository's Python renderer (encoding_ernie.py, render_chat) and its
// tokenizer's segment encoding (tokenization_ernie.py). The renderer's own markers are control
// tokens; all other text, its own and the caller's, is joined into ordinary runs and encoded with
// added-token matching off. Here the markers are token values and all text is safe text, so the
// runs and ids are the tokenizer's.
"use strict_tokens";
"use safe_text";
import { ERNIE55_AGENT_STORAGE, ERNIE55_EXAMPLES } from "../third_party/baidu/ernie55.tsx";

const present = x => x !== undefined && x !== null;
const EFFORTS = ["low", "medium", "high"];
const START = tok.ernie_im_start;
const END = tok.ernie_im_end;
const THINK = tok.ernie_think;
const THINK_END = tok.ernie_think_end;

// apply_chat_template's own keywords and render_chat's: any other is a TypeError there.
const KNOWN = ["messages", "tools", "documents", "chat_template", "add_generation_prompt", "continue_final_message", "tokenize", "padding", "truncation",
  "max_length", "return_tensors", "return_dict", "return_assistant_tokens_mask", "tokenizer_kwargs", "enable_thinking", "reasoning_effort",
  "system_settings", "agent_storage", "examples", "options", "chat_template_kwargs", "sort_keys"];

// The text an item list stands for (tokens count as their text; a run of exact ids, a past
// reply's, as the text it decodes to).
const textOf = items => items.map(x => typeof x === "string" ? x : x.text ?? textContent(x)).join("");

// Items between character offsets start and end (string items are cut, tokens kept whole).
function sliceItems(items, start, end) {
  let out = [];
  let offset = 0;
  for (const x of items) {
    const len = textOf([x]).length;
    const stop = offset + len;
    if (stop > start && offset < end) out.push(typeof x === "string" ? x.slice(Math.max(0, start - offset), end - offset) : x);
    offset = stop;
    if (offset >= end) break;
  }
  return out;
}

function stripNewlines(items) {
  const t = textOf(items);
  return sliceItems(items, t.length - trimStartChars(t, "\n").length, trimEndChars(t, "\n").length);
}

function validate(messages) {
  if (!Array.isArray(messages) || messages.length === 0) throw new Error("ValueError: messages must be a non-empty list/tuple of message dictionaries");
  messages.forEach((m, i) => {
    if (!isPlainObject(m)) throw new TypeError("messages[" + String(i) + "] must be a dictionary");
    if (!["system", "user", "assistant", "tool"].includes(m.role)) throw new Error("ValueError: Unsupported role at messages[" + String(i) + "]: " + formatPythonValue(present(m.role) ? m.role : null));
    if (Array.isArray(m.content) && m.content.some(b => !isPlainObject(b))) throw new TypeError("Content blocks at messages[" + String(i) + "] must be dictionaries");
  });
}

const jsonText = (v, sortKeys) => formatJSON(v, {sortKeys});

function makeRenderer(tools, enable_thinking, effort, options, sortKeys) {
  const thinkingOff = ["close", "false"].includes(options.thinking_mode) || enable_thinking === false || enable_thinking === 0 || enable_thinking === "false";
  let counts = {image: 0, video: 0, audio: 0};

  function content(c, role = "user", hasReasoning = false) {
    if (typeof c === "string" || isFragment(c)) return [c];
    if (!Array.isArray(c)) return [];
    let out = [];
    for (const item of c) {
      const kind = item.type;
      if (kind === "text") {
        const v = "text" in item ? item.text : "";
        out.push(typeof v === "string" ? v : formatPythonValue(v));
      } else if (["image_url", "video_url", "audio_url"].includes(kind)) {
        const media = kind.slice(0, -4);
        counts[media] = counts[media] + 1;
        const placeholder = "<" + media + "_start><|" + media + "@placeholder|><" + media + "_end>";
        let prefix;
        if (media === "image") prefix = role === "assistant" && hasReasoning ? " " : " Picture " + String(counts[media]) + ":";
        else if (media === "video") prefix = " Video " + String(counts[media]) + ":";
        else if (role === "user") prefix = " Audio " + String(counts[media]) + ":";
        else if (role === "assistant") prefix = " ";
        else continue;
        out.push(prefix + placeholder);
        if (media === "video") {
          const subtitles = (item.video_url || {}).subtitles;
          if (subtitles && subtitles.length > 0) {
            out.push(" <Start of Audio Content>:");
            for (const [subtitle, start, end] of subtitles) out.push("[" + start.toFixed(1) + "," + end.toFixed(1) + "]", String(subtitle));
            out.push("<End of Audio Content> ");
          }
        }
      }
    }
    return out;
  }

  function assistant(m, body) {
    let reasoning = m.thoughts;
    if (typeof reasoning !== "string") reasoning = m.reasoning_content;
    let thought;
    if (typeof reasoning === "string") thought = [reasoning];
    else {
      const t = textOf(body);
      if (t.includes(THINK_END.text)) {
        const first = t.indexOf(THINK_END.text);
        const start = t.lastIndexOf(THINK.text, first);
        thought = sliceItems(body, start >= 0 ? start + THINK.text.length : 0, first);
        body = sliceItems(body, t.lastIndexOf(THINK_END.text) + THINK_END.text.length, t.length);
      } else thought = [];
    }
    let out = [START, "assistant\n", THINK];
    if (!thinkingOff && textOf(thought).trim()) out = [...out, ...thought];
    out = [...out, THINK_END, ...body];
    const calls = m.tool_calls;
    if (calls && calls.length > 0) {
      out = [...out, tok.ernie_tool_call, "\n"];
      for (const call of calls) {
        const f = call.function || call;
        if (typeof f.name !== "string") throw new TypeError("Expected text, got " + typeof f.name);
        out = [...out, "<invoke name=\"", f.name, "\">"];
        let args = f.arguments;
        if (typeof args === "string") {
          try { args = JSON.parse(args); } catch (e) { throw new Error("JSONDecodeError: " + String(e)); }
        }
        if (!isPlainObject(args)) throw new TypeError("tool call arguments must be a JSON object or its JSON string");
        const keys = sortKeys ? Object.keys(args).sort() : Object.keys(args);
        for (const k of keys) {
          const v = args[k];
          out = [...out, "<parameter name=\"", k, "\">", typeof v === "string" ? v : jsonText(v, sortKeys), "</parameter>"];
        }
        out.push("</invoke>\n");
      }
      out.push(tok.ernie_tool_call_end);
    }
    return [...out, END, "\n"];
  }

  function messages(msgs) {
    const out = [];
    msgs.forEach((m, i) => {
      const role = m.role;
      // The content of a leading system message is rendered (and its media counted) again here.
      const body = content(m.content, role, "reasoning_content" in m);
      if (role === "user" || (role === "system" && i > 0)) out.push(START, role + "\n", ...body, END, "\n");
      else if (role === "assistant" && m.generated) {
        // A model turn logged with exact ids: the generation prompt, then what the model wrote.
        out.push(START, "assistant\n", ...(thinkingOff ? [THINK, THINK_END] : [THINK]), tokens(m.ids), ...(m.ids.at(-1) === END.id ? [] : [END]), "\n");
      } else if (role === "assistant") out.push(...assistant(m, body));
      else if (role === "tool") {
        if (i === 0 || msgs[i - 1].role !== "tool") out.push(START, "tool");
        out.push("\n", tok.ernie_tool_output, ...body, tok.ernie_tool_output_end);
        if (i === msgs.length - 1 || msgs[i + 1].role !== "tool") out.push(END, "\n");
      }
    });
    return out;
  }

  function render(msgs, system_settings, agent_storage, examples, add_generation_prompt) {
    let out = [tok.ERNIE_MASK, START, "system\n"];
    if (msgs[0].role === "system" || system_settings || agent_storage || (examples && examples.length > 0)) {
      out.push(tok.ernie_system_setting);
      if (system_settings) out = [...out, "\n", system_settings];
      if (msgs[0].role === "system") {
        const c = msgs[0].content;
        if (typeof c === "string" || isFragment(c) || Array.isArray(c)) out = [...out, "\n", ...content(c)];
      }
      if (agent_storage) out = [...out, ERNIE55_AGENT_STORAGE, agent_storage];
      if (examples && examples.length > 0 && examples[0] && examples[0].length > 0) {
        out.push(ERNIE55_EXAMPLES);
        [...examples].reverse().forEach((example, i) => {
          validate(example);
          out = [...out, (i ? "\n" : "") + "[示例" + String(i + 1) + "]\n", ...stripNewlines(messages(example))];
        });
      }
      out = [...out, "\n", tok.ernie_system_setting_end, "\n"];
    }
    out.push(tok.ernie_global_setting);
    if (!thinkingOff) {
      const e = effort === undefined ? "high" : effort;
      if (!EFFORTS.includes(e)) throw new Error("ValueError: reasoning_effort must be one of ('low', 'medium', 'high'), got " + formatPythonValue(present(e) ? e : null));
      out = [...out, "\nreasoning_effort=", e];
    }
    const parallel = "parallel_tool_calls" in options ? options.parallel_tool_calls : undefined;
    if (!(parallel === false || parallel === 0 || parallel === "false") && tools.length > 0) out.push("\nparallel_tool_calls=True");
    out = [...out, "\n", tok.ernie_global_setting_end];
    if (tools.length > 0) out = [...out, "\n", tok.ernie_tool_list, "\n[", tools.map(t => jsonText(t, sortKeys)).join(", "), "]\n", tok.ernie_tool_list_end];
    out = [...out, END, "\n", ...stripNewlines(messages(msgs))];
    // The generation prompt, in a span the chat app reads (it changes no ids).
    if (add_generation_prompt) out = [...out, "\n", START, "assistant\n", <span label="generation">{thinkingOff ? [THINK, THINK_END] : [THINK]}</span>];
    return out;
  }

  return render;
}

const MARKER = "__ERNIE_CONTINUE__";

export default function Ernie55(props) {
  for (const k of Object.keys(props)) {
    if (!KNOWN.includes(k) && !k.endsWith("_token") && k !== "additional_special_tokens") throw new TypeError("render_chat() got an unexpected keyword argument " + formatPythonValue(k));
  }
  const { messages, tools, add_generation_prompt = false, continue_final_message = false, enable_thinking, reasoning_effort, system_settings, agent_storage, examples, chat_template_kwargs, sort_keys = true } = props;
  let options = present(props.options) ? props.options : {};
  if (present(props.chat_template)) throw new Error("ValueError: This tokenizer uses Python rendering; chat_template overrides are unsupported");
  validate(messages);
  if (present(tools) && (!Array.isArray(tools) || tools.some(t => !isPlainObject(t)))) throw new TypeError("tools must be a list of tool schema dictionaries");
  if (present(chat_template_kwargs)) {
    if (!isPlainObject(chat_template_kwargs)) throw new TypeError("chat_template_kwargs must be a dictionary");
    if ("options" in chat_template_kwargs) options = chat_template_kwargs.options;
  }
  if (continue_final_message && add_generation_prompt) throw new Error("ValueError: continue_final_message and add_generation_prompt cannot both be True");
  let msgs = messages;
  if (continue_final_message) {
    // The final message ends where its text ends: a marker after it, cut off after rendering.
    const last = messages.at(-1);
    const c = last.content;
    let changed;
    if (typeof c === "string") changed = {...last, content: c + MARKER};
    else if (Array.isArray(c)) {
      const i = c.findLastIndex(b => typeof b.text === "string");
      if (i < 0) throw new Error("ValueError: continue_final_message requires a final text block");
      changed = {...last, content: c.map((b, j) => j === i ? {...b, text: b.text + MARKER} : b)};
    } else throw new Error("ValueError: continue_final_message requires string or text-block content");
    msgs = [...messages.slice(0, -1), changed];
  }
  if (!isPlainObject(options)) throw new TypeError("options must be a dictionary");
  const render = makeRenderer(present(tools) ? tools : [], enable_thinking, reasoning_effort, options, sort_keys);
  let items = render(msgs, system_settings, agent_storage, examples, add_generation_prompt);
  if (continue_final_message) {
    const end = textOf(items).indexOf(MARKER);
    if (end < 0) throw new Error("ValueError: Final message content was removed by the protocol");
    items = sliceItems(items, 0, end);
  }
  return items;
}

export { Ernie55 };
