// One template app for any model whose chat format is registered (views/index.json). It is
// given the format (a view from messages and tools to the model's prompt text) and what an
// agent needs to read a reply: the tokens that end one, the reply syntax, and whether the
// prompt ends inside open thinking.
//
// Two rules:
// - Text goes through the format itself. Content that is more than text (an app's screen with
//   its actions, an image) is held back: the format is rendered with a marker in its place, and
//   the content is put where the marker came out.
// - A past reply is written the way the model's publisher writes one: the format is given what
//   the reply said (its text, its thinking, its calls) and writes it. A publisher's template may
//   write a past reply differently from what the model generated (drop its thinking, change its
//   last token, move the tool list): that is the publisher's decision about what the model
//   reads, and the default here. Where the format writes every past reply as exactly the text
//   the model generated, the reply's own tokens are kept, so the prompt extends the last one and
//   a server reuses its work. `keep_replies` keeps the tokens always (the prompt is then the
//   prompt the model saw, its reply, and what the format writes after a reply), for a
//   deployment that prefers reuse to the publisher's rewriting.
import { contentText } from "../lib/log.tsx";
import { prepareTemplateInput, publisherState } from "./input.tsx";

const tokens_of = ids => tokens(ids);

// Held content is marked in the format's text by two private-use characters that occur nowhere
// in what the format is given (a message may hold any character), nor as a JSON escape a format
// may decode (a call's arguments), nor in `avoid`.
function markers(turns, tools, options, avoid) {
  const given = JSON.stringify([turns.map(m => typeof m.content === "string" || isParts(m.content) ? m : {...m, content: null}), tools, options]);
  const lower = given.toLowerCase();
  const free = c => !given.includes(String.fromCharCode(c)) && !avoid.includes(String.fromCharCode(c)) && !lower.includes("\\u" + c.toString(16));
  let open = null;
  for (let c = 0xE000; c <= 0xF8FF; c++) {
    if (!free(c)) continue;
    if (open !== null) return [String.fromCharCode(open), String.fromCharCode(c)];
    open = c;
  }
  throw new Error("every private-use character is in this conversation, so its held content cannot be marked");
}

// A turn's content as a list of parts (text, images, audio, video), as a tool result that
// returns a picture is.
const isParts = c => Array.isArray(c) && c.length > 0 && c.every(p => isPlainObject(p) && typeof p.type === "string");
// The kind of media a part is, or null: by the names chat APIs and templates use for each.
const KINDS = {image: "image", image_url: "image", audio: "audio", input_audio: "audio", audio_url: "audio", video: "video", video_url: "video"};
const kindOf = p => KINDS[p.type] ?? null;
// A media part's source (a data URL), if it has one.
function sourceOf(p, kind) {
  const url = p[kind + "_url"];
  if (typeof url === "string") return url;
  if (url?.url) return url.url;
  if (typeof p[kind] === "string") return p[kind];
  // OpenAI's audio part: base64 data and its format.
  if (p.input_audio?.data) return `data:audio/${p.input_audio.format ?? "wav"};base64,${p.input_audio.data}`;
  return null;
}

// Whether a turn's content is held back from the format (more than text and media parts).
const isHeld = m => !(m.content === null || m.content === undefined || typeof m.content === "string" || isParts(m.content));

// The format's text for `turns`, cut where held content goes: strings, and {held: content}.
// With it, each kind of media's sources in the order the format writes their placeholders.
function rendered(Format, turns, tools, options, generate) {
  // Nothing held: the format's text is used as it is, whatever characters it holds.
  if (options.anything_held === false || (!options.held_marks && !turns.some(isHeld))) {
    return renderedWith(Format, turns, tools, options, generate, null);
  }
  // A format that writes a marker character of its own (decoded from something it was given) is
  // asked again with other markers.
  // The markers chosen for the whole conversation serve each of its prefixes (`held_marks`).
  let avoid = "";
  for (let marks = options.held_marks ?? null; ; marks = null) {
    const out = renderedWith(Format, turns, tools, options, generate, marks ?? markers(turns, tools, options, avoid));
    if (out.clean) return out;
    avoid += out.marks;
  }
}

function renderedWith(Format, turns, tools, options, generate, marks) {
  const [OPEN, CLOSE] = marks ?? ["", ""];
  const held = [];
  const sources = {image: [], audio: [], video: []};
  const tokens = options.media ?? {};
  const messages = turns.map(m => {
    if (m.content === null || m.content === undefined || typeof m.content === "string") return m;
    if (isParts(m.content)) {
      // A kind the format has no placeholder for is given as text ("[image]" where one was).
      if (m.content.some(p => kindOf(p) && !tokens[kindOf(p)])) return {...m, content: contentText(m.content)};
      return {...m, content: m.content.map(p => {
        const kind = kindOf(p);
        if (!kind) return p;
        sources[kind].push(sourceOf(p, kind));
        return {type: kind};
      })};
    }
    held.push(m.content);
    return {...m, content: OPEN + (held.length - 1) + CLOSE};
  });
  // A format that reads content as a list of parts is given each content as one text part.
  const given = options.content_parts ? messages.map(m => typeof m.content === "string" ? {...m, content: [{type: "text", text: m.content}]} : m) : messages;
  const {content_parts, media, media_metrics, held_marks, anything_held, ...kwargs} = options;
  // A hand-written format gives its laid-out content too (`content`), where its own tokens are.
  const wrote = Format({...kwargs, messages: given, tools: tools.length ? tools : null, add_generation_prompt: generate});
  const text = typeof wrote === "string" ? wrote : wrote.text;
  const content = typeof wrote === "string" ? null : wrote.content;
  // Cut where held content goes, in one pass (`splitMarked`): a marker whose number is not one the
  // app wrote is the format's own text, and the format is asked again with other markers. Each
  // held part keeps its marker's length (`raw`), where the format's own tokens are counted from.
  const out = [];
  if (!marks) out.push(text);
  else {
    const pieces = splitMarked(text, OPEN, CLOSE);
    if (pieces === null) return {clean: false, marks: OPEN + CLOSE};
    for (const x of pieces) {
      if (typeof x === "string") { out.push(x); continue; }
      if (!(x < held.length)) return {clean: false, marks: OPEN + CLOSE};
      out.push({held: held[x], raw: String(x).length + 2});
    }
  }
  // Each media placeholder the format wrote, as its own part: the picture, sound or video in its
  // place (`at`: its number among those of its kind; `src`: its file), so a prompt's digest holds
  // where each is and which file it is.
  let parts = out;
  for (const kind of ["image", "audio", "video"]) {
    const token = tokens[kind];
    if (!token) continue;
    let n = 0;
    parts = parts.flatMap(x => typeof x !== "string" || x.indexOf(token) < 0 ? [x]
      : x.split(token).flatMap((piece, i) => i === 0 ? [piece] : [{media: kind, at: n, src: sources[kind][n] ?? null, last: n++ === sources[kind].length - 1, raw: token.length}, piece]));
  }
  return {clean: true, parts, sources, tokens, text, content, metrics: options.media_metrics ?? {}};
}

// A media element: the format's placeholder token, carrying the image or the clip to the
// model request.
// It is sized by layout: it takes the tokens the model's processor gives it at the size the
// style sheet allows (`img { max-tokens: .. }`), by the model's size rule for that kind of
// file (`metrics`, from the registry row, or the tokenizer's own). With no rule, or when it
// cannot fit, it is not laid out at a guess: its alt text stands in and its file is not sent.
// `last`: it is the newest of its kind in the prompt, so a sheet can give the newest more room
// than the ones before it (`img { max-tokens: 64tok; } img[last] { max-tokens: 1024tok; }`).
function Media({ kind, src, t, metrics, last }) {
  if (kind === "audio") return <audio src={src} t={t} metrics={metrics} last={last}/>;
  if (kind === "video") return <video src={src} t={t} metrics={metrics} last={last}/>;
  return <img src={src} t={t} metrics={metrics} last={last}/>;
}

// The parts from `from` on as content: held content in place, each media part as the picture,
// sound or video itself (its placeholder token when it has no file), and each kept reply as its
// tokens (`replies`: each reply's ids, for the parts' `{reply: i}`).
function emit({parts, sources, tokens, metrics, replies}, from = 0) {
  const out = [];
  // Text the processor adds behind the token that closes a file (Ling-VL's newline after its end
  // marker), where the format wrote that token: put in front of the text that follows.
  let after = null;
  for (const x of parts.slice(from)) {
    if (typeof x === "string") {
      out.push(after && x.startsWith(after[0]) ? after[0] + after[1] + x.slice(after[0].length) : x);
      after = null;
      continue;
    }
    after = null;
    if ("reply" in x) out.push(tokens_of(replies[x.reply]));
    else if ("media" in x) {
      const m = metrics[x.media];
      // `index`: the file's place in the prompt, for a rule that numbers its pictures (MiniCPM-V).
      const placed = isPlainObject(m) ? {...m, index: x.at} : m;
      out.push(x.src ? <Media kind={x.media} src={x.src} t={tokens[x.media]} metrics={placed} last={x.at === sources[x.media].length - 1}/> : tokens[x.media]);
      after = x.src && isPlainObject(m) && m.after ? m.after : null;
    } else out.push(x.held);
  }
  return out;
}

// The format's rendering. Formats differ on what an assistant turn must have: one with calls
// and no text is given as "" and, if the format refuses that, as null; one with no thinking is
// given none and, if the format refuses that, an empty one.
// An assistant turn without an empty reasoning field: a format with no thinking at all refuses
// even an empty one (Mistral's V11 tokenizer).
function unthought(m) {
  if (m.role !== "assistant" || m.reasoning_content !== "") return m;
  const {reasoning_content, ...rest} = m;
  return rest;
}

function written(Format, turns, tools, options, generate) {
  return firstAccepted(turns, given => rendered(Format, given, tools, options, generate));
}

// `write` of the turns as given, or as the first of the other ways an assistant turn can be
// written that the format accepts (each tried only if the ones before are refused).
function firstAccepted(turns, write) {
  try {
    return write(turns);
  } catch (e) {
    return otherwiseAccepted(turns, write, e);
  }
}

function otherwiseAccepted(turns, write, first) {
  const bare = m => m.role === "assistant" && m.content === "" && m.tool_calls ? {...m, content: null} : m;
  const thought = m => m.role === "assistant" && m.reasoning_content === undefined ? {...m, reasoning_content: ""} : m;
  const ways = [t => t.map(bare), t => t.map(thought), t => t.map(bare).map(thought), t => t.map(unthought), t => t.map(bare).map(unthought)];
  let refused = first;
  for (const way of ways) {
    try {
      return write(way(turns));
    } catch (e) {
      refused = refused ?? e;
    }
  }
  throw refused;
}

// The prompt with every reply's own tokens: the prompt the model saw, its reply, and what the
// format writes after a reply.
function keeping(Format, turns, tools, options, stop) {
  let last = -1;
  turns.forEach((m, i) => { if (m.generated) last = i; });
  const held = turns.map(heldReply);
  let all;
  try {
    all = rendered(Format, held, tools, options, true);
  } catch (e) {
    all = rendered(Format, held.map(unthought), tools, options, true);
  }
  if (last < 0) return emit(all);
  const reply = turns[last];
  // What the format writes after this reply: everything after its marker.
  const here = all.parts.findIndex(x => typeof x !== "string" && x.held === reply.content);
  if (here < 0) throw new Error("this model's format did not write the assistant turn's content, so the reply cannot be placed in the next prompt");
  // The rest of what the format writes for this turn (its calls again, the turn's end) is
  // already in the reply's tokens, which end with the token that stopped it. A reply that was
  // cut off has no such token: the format's own turn end is kept.
  const text = typeof all.parts[here + 1] === "string" ? all.parts[here + 1] : "";
  const ends = stop.map(s => [text.indexOf(s), s]).filter(([at]) => at >= 0).sort((a, b) => a[0] - b[0])[0];
  if (ends) all.parts[here + 1] = text.slice(ends[0] + (reply.ids?.at(-1) === tok[ends[1]]?.id ? ends[1].length : 0));
  return [keeping(Format, turns.slice(0, last), tools, options, stop), tokens(reply.ids), emit(all, here + 1)];
}

// A generated turn as a message whose content is held back (its tokens go where the format
// writes it). Whatever else the format writes for the turn is discarded, so it is given an
// empty thinking (some formats refuse an assistant turn without one) and its calls without
// their data (a later tool result may be written from their names and ids).
function heldReply(m) {
  if (!m.generated) return m;
  const {generated, ids, reply, ...rest} = m;
  if (rest.reasoning_content === undefined) rest.reasoning_content = "";
  if (rest.tool_calls) rest.tool_calls = rest.tool_calls.map(c => ({...c, function: {...c.function, arguments: {}}}));
  return rest;
}

// A format laid out as its elements (one whose publisher encodes it in pieces, each read on its
// own, with control tokens only where the format writes them): past replies as its publisher
// writes them, or as generated where `publisherTurns` finds them written so. A picture, sound or
// video is laid out where the format writes its placeholder, carrying its file, when the model
// has a placeholder token for that kind; otherwise it is given as text ("[image]").
function elementPrompt(Format, turns, tools, options, keep_replies, stop, syntax) {
  const {content_parts, media, media_metrics, ...kwargs} = options;
  const tokens = media ?? {};
  // A media part the format can lay out (its kind has a token and the part a file) is given as
  // `{type: kind, ..}`, the name every format reads; any other is given as text ("[image]").
  const asShown = p => {
    const kind = isPlainObject(p) ? kindOf(p) : null;
    if (!kind) return p;
    if (!tokens[kind] || !sourceOf(p, kind)) return {type: "text", text: "[" + kind + "]"};
    return p.type === kind ? p : {...p, type: kind};
  };
  const format = (messages, generate) => firstAccepted(messages, given => {
    const shown = given.map(m => Array.isArray(m.content) && m.content.some(p => asShown(p) !== p)
      ? {...m, content: m.content.map(asShown)} : m);
    const props = {...kwargs, messages: shown, tools: tools.length ? tools : null, add_generation_prompt: generate};
    // Only a format with placeholder tokens is given the writer (a format refuses an option it
    // does not know).
    return Format(Object.keys(tokens).length ? {...props, media: mediaWriter(shown, tokens, media_metrics ?? {})} : props);
  });
  // Its text, to compare with what a reply said (a laid-out picture reads as "[image]"), and its
  // content, where its own tokens are.
  const text = (messages, generate) => {
    const content = <>{format(messages, generate)}</>;
    return {text: textContent(content), content};
  };
  const state = publisherState(turns, keep_replies, text, [Format, tools, JSON.stringify(options ?? null)],
    {stops: stop.map(idOf).filter(id => id !== undefined), refuse: mediaIds(media)});
  // Kept replies are written by the format itself, as their ids (its `generated` turns).
  const prompt = format(state.given, true);
  // Where the format leaves the reply's thinking: as it declares it, or by its own tokens.
  const generation = spanMeta(prompt, "generation");
  const declared = typeof generation?.think === "boolean" ? generation.think : declaredThinking(prompt, thinkingMarks(syntax), stop);
  return {prompt, publisher: state.publisher, declared};
}

// What a format laid out as elements writes for a picture, sound or video part: the media
// element, or null.
function mediaWriter(messages, tokens, metrics) {
  const parts = {image: [], audio: [], video: []};
  for (const m of messages) {
    if (!Array.isArray(m.content) || m.generated) continue;
    for (const p of m.content) {
      const kind = isPlainObject(p) ? kindOf(p) : null;
      if (kind && tokens[kind]) parts[kind].push(p);
    }
  }
  // Numbered in the order the format writes them (it may reorder messages: tool results by call).
  const written = {image: 0, audio: 0, video: 0};
  return (p, kind) => {
    const list = parts[kind] ?? [];
    const src = list.includes(p) ? sourceOf(p, kind) : null;
    if (!src) return null;
    const at = written[kind]++;
    const placed = isPlainObject(metrics[kind]) ? {...metrics[kind], index: at} : metrics[kind];
    return <Media kind={kind} src={src} t={tokens[kind]} metrics={placed} last={at === list.length - 1}/>;
  };
}

// The prompt for `turns`, ending where the model writes next.
export function chatPrompt(Format, turns, tools, given_options, stop, keep_replies = false, marks = null) {
  // Held-content markers are chosen once, for the whole conversation, not for each prefix a
  // reply check or a kept reply renders.
  // Whether anything is held, and with what markers, is asked once for the conversation, not for
  // each prefix rendered. (A conversation that leaves no character free has each render choose.)
  const anything_held = turns.some(isHeld);
  let held_marks = null;
  if (anything_held) {
    try {
      held_marks = markers(turns, tools, given_options, "");
    } catch (e) {
      held_marks = null;
    }
  }
  const options = {...given_options, held_marks, anything_held};
  const write = (messages, generate) => written(Format, messages, tools, options, generate);
  const state = publisherState(turns, keep_replies, write, [Format, tools, JSON.stringify(given_options ?? null)],
    {stops: stop.map(idOf).filter(id => id !== undefined), refuse: mediaIds(given_options.media)});
  const ids = () => turns.filter(m => m.generated).map(m => m.ids);
  // `keep_replies` keeps every reply in the prompt it extends (`keeping`, a render per reply).
  // Kept and checked in one render: the publisher's prompt with each reply's own tokens in place.
  // Kept by the older checks (a reply with no recorded prompt): as before, a render per reply.
  // Written as their publisher writes them: the publisher's prompt.
  const prompt = keep_replies && turns.some(m => m.generated) ? keeping(Format, turns, tools, options, stop)
    : state.kept ? emit({...state.rendered, parts: state.kept, replies: ids()})
    : state.given.some(m => m.generated) ? keeping(Format, state.given, tools, options, stop)
    : emit(state.rendered);
  // The publisher refused the conversation as said (a kept reply it would not write): where the
  // reply starts is the registry's.
  if (!state.rendered) return {prompt, publisher: null, declared: undefined};
  // The generation prompt: what the format adds when asked for one (it holds no message unless the
  // format puts one there). Not found when the format writes no more, or writes something else.
  // (Only asked when the format can think and did not say where the reply starts.)
  // As the format declares it (a span in its content), or by its own tokens.
  const generation = state.rendered.content ? spanMeta(state.rendered.content, "generation") : null;
  let declared = typeof generation?.think === "boolean" ? generation.think : declaredThinking(state.rendered.content, marks, stop);
  let tail = "";
  if (marks && declared === undefined) {
    const R = state.rendered.text;
    const without = written(Format, state.written, tools, options, false).text;
    tail = R.length > without.length && R.startsWith(without) ? R.slice(without.length) : "";
    if (!tail) declared = thinkingAfterLast(Format, state.written, tools, options, marks, state.rendered);
  }
  return {prompt: withRegion(prompt, tail) ?? prompt, publisher: state.publisher, declared};
}

// Where a format that writes its generation prompt whatever it is asked (ERNIE 4.5 Thinking),
// inside the last message's turn (Sarvam-M), or before an assistant message the reply continues
// (Nemotron Nano 9B v2) leaves the reply's thinking: by the last thinking marker in what the
// format writes after the last message that is not the assistant's. That text is found by
// writing the conversation twice, the message ending in one unused character and then another:
// it is what follows where the two differ. Undefined when no marker is there, or the format
// does not write the message's end as given.
function thinkingAfterLast(Format, turns, tools, options, marks, rendered) {
  if (!marks || !turns.length) return undefined;
  let from = turns.length - 1;
  while (from > 0 && turns[from].role === "assistant") from--;
  const m = turns[from];
  const decide = after => {
    const opened = after.lastIndexOf(marks[0]);
    const closed = Math.max(...marks.slice(1).map(m => after.lastIndexOf(m)));
    return opened < 0 && closed < 0 ? undefined : opened > closed;
  };
  // Held content (an app's screen) is already a part of its own in the render.
  if (isHeld(m)) {
    const at = rendered.parts.findIndex(x => isPlainObject(x) && x.held === m.content);
    return at < 0 ? undefined : decide(rendered.parts.slice(at + 1).filter(x => typeof x === "string").join(""));
  }
  // The message's content with `c` at its end: as given, or (for a format that does not write a
  // message's parts) as its text.
  const endings = [
    c => typeof m.content === "string" ? m.content + c : isParts(m.content) ? [...m.content, {type: "text", text: c}] : null,
    c => isParts(m.content) ? m.content.filter(p => p.type === "text").map(p => p.text).join("") + c : null,
  ];
  let a = "", b = "";
  // The assistant's messages after it (a reply the model continues) are held: their text is not
  // searched for markers, only what the format writes around them.
  const later = from + 1 < turns.length;
  let held_marks = options.held_marks;
  try {
    if (later && !held_marks) held_marks = markers(turns, tools, options, "");
  } catch (e) {
    return undefined;
  }
  const given = later ? {...options, held_marks, anything_held: true} : options;
  const shown = c => turns.map((t, i) => i === from ? {...t, content: ending(c)}
    : i > from && typeof t.content === "string" && t.content !== "" ? {...t, content: <>{t.content}</>} : t);
  let ending = null;
  for (const e of endings) {
    ending = e;
    try {
      const [x, y] = markers(turns, tools, options, (held_marks ?? []).join(""));
      if (ending(x) === null) continue;
      const write = c => written(Format, shown(c), tools, given, true).text;
      a = write(x);
      b = write(y);
    } catch (e) {
      continue;
    }
    if (a !== b) break;
  }
  if (a.length !== b.length || a === b) return undefined;
  // Where they differ: the longest common start, by halving (each comparison one pass).
  let lo = 0, hi = a.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (a.startsWith(b.slice(0, mid))) lo = mid; else hi = mid - 1;
  }
  const after = a.slice(lo + 1);
  if (after !== b.slice(lo + 1)) return undefined;
  // Without the held messages' markers.
  const pieces = later ? splitMarked(after, held_marks[0], held_marks[1]) : [after];
  return pieces === null ? undefined : decide(pieces.filter(x => typeof x === "string").join(""));
}

// The prompt with its generation prompt, the text `tail` at its end, in a `generation` span (no
// token changes), where the runtime reads whether the reply starts inside thinking; null if the
// prompt does not end with it as text.
function withRegion(p, tail) {
  if (!tail) return null;
  if (typeof p === "string") return p.endsWith(tail) ? [p.slice(0, p.length - tail.length), <span label="generation">{tail}</span>] : null;
  if (Array.isArray(p) && p.length) {
    const last = withRegion(p[p.length - 1], tail);
    return last === null ? null : [...p.slice(0, -1), last];
  }
  return null;
}

// A token's id, or undefined for one the tokenizer does not have.
const idOf = s => { try { return tok[s]?.id; } catch (e) { return undefined; } };

// Where a hand-written format, in its own laid-out content, left the reply's thinking: true when
// the last of its thinking tokens and stop tokens is the opener, false when it is a closer, and
// undefined (not said) when it is a stop token, none, or the markers are not single tokens.
function declaredThinking(content, marks, stop) {
  if (!content || !marks) return undefined;
  const open = idOf(marks[0]);
  const ends = marks.slice(1).map(idOf).filter(id => id !== undefined);
  if (open === undefined || !ends.length) return undefined;
  const last = lastControl(content, [open, ...ends, ...stop.map(idOf).filter(id => id !== undefined)]);
  return last === open ? true : ends.includes(last) ? false : undefined;
}

// The text that opens a reply's thinking and the texts that end it, by the reader that reads it
// (src/reply_formats.rs); Kimi K3's response channel also ends it. Readers with no thinking
// block, and pattern formats (their measured markers are not reliable), have none.
const THINKING = {mistral_args: ["[THINK]", "[/THINK]"], ernie: ["<ernie:think>", "</ernie:think>"],
  xtml: ["<|open|>think<|sep|>", "<|close|>think<|sep|>", "<|open|>response<|sep|>"]};
const NO_THINKING = ["harmony", "atem", "lumine", "choice", "chat", "pattern"];
const thinkingMarks = syntax => NO_THINKING.includes(syntax) ? null : THINKING[syntax] ?? ["<think>", "</think>"];

// The ids of a model's media placeholder tokens (its `media`: kind to token): a kept reply may not
// hold one, which would reach the model with no file.
const mediaIds = media => Object.values(media ?? {}).map(idOf).filter(id => id !== undefined);

// How the format writes a tool call, for the reply reader (src/reply_pattern.rs). The format is
// asked to write calls whose every piece is a string that occurs nowhere else, so where each
// lands is known and what lies between is the format's own writing: one call with one argument,
// with two, with a number, with none, and two calls; and a turn with thinking.
const piece = (kind, i) => String.fromCharCode(kind) + i;
const NAME = 0xE010;
const KEY = 0xE020;
const VALUE = 0xE030;
const ID = 0xE040;

// What the format writes for an assistant turn `turn` after the prompt, up to the turn's end.
function probed(Format, given_options, tools, turn, stop) {
  const {content_parts, media, media_metrics, ...options} = given_options;
  const user = {role: "user", content: "x"};
  const given = tools.length ? tools : null;
  let prompt, full;
  const asText = w => typeof w === "string" ? w : w.text;
  try { prompt = asText(Format({...options, messages: [user], tools: given, add_generation_prompt: true})); } catch (e) { return null; }
  // A turn with calls has no text. Formats differ on whether that is null or "", and one that
  // prints the wrong one as text ("None") is given the other: the shorter writing is kept.
  for (const content of turn.content === undefined ? [null, ""] : [turn.content]) {
    try {
      const text = asText(Format({...options, messages: [user, {role: "assistant", ...turn, content}], tools: given, add_generation_prompt: false}));
      if (full === undefined || text.length < full.length) full = text;
    } catch (e) {}
  }
  if (full === undefined) return null;
  let at = 0;
  while (at < prompt.length && at < full.length && prompt[at] === full[at]) at++;
  let body = full.slice(at);
  const ends = stop.map(s => body.indexOf(s)).filter(i => i >= 0).sort((a, b) => a - b)[0];
  return ends === undefined ? body : body.slice(0, ends);
}

export function callProbe(Format, options, tools, stop, id_name) {
  const call = (i, args) => ({id: piece(ID, i - 1), type: "function", function: {name: piece(NAME, i), arguments: args}});
  const calls = list => probed(Format, options, tools, {tool_calls: list}, stop);
  const arg = i => ({[piece(KEY, i)]: piece(VALUE, i)});
  const thought = probed(Format, options, tools, {reasoning_content: piece(VALUE, 8), content: piece(VALUE, 9)}, stop);
  const [at8, at9] = thought ? [thought.indexOf(piece(VALUE, 8)), thought.indexOf(piece(VALUE, 9))] : [-1, -1];
  return {
    one: calls([call(1, arg(1))]),
    pair: calls([call(1, {...arg(1), ...arg(2)})]),
    number: calls([call(1, {[piece(KEY, 1)]: 7})]),
    none: calls([call(1, {})]),
    two: calls([call(1, arg(1)), call(2, arg(2))]),
    think: at8 >= 0 && at9 > at8 ? [thought.slice(0, at8), thought.slice(at8 + 2, at9)] : null,
    id_name: id_name ?? null,
  };
}

// `text`: the format is a function from messages to prompt text (a converted template). A
// hand-written format takes laid-out content and generated turns itself.
// `alternate`: the format requires user and assistant turns to alternate, so a user turn after
// another joins it. `system_role`: false for a format with no system turn; the system text then
// opens the first user turn. `special`: the tokenizer's named tokens, as its template reads them.
// `tools`: false for a format that refuses tools; the model then only talks. `parts`: the
// format reads content as a list of parts. `id_name`: the text before and after a tool's name in
// a call id, for a format that writes ids and no names. `media`: the token the format writes
// where an image, an audio clip or a video goes.
// No tools, one value for every render (`publisherTurns` keeps its checks while it is the same).
const NO_TOOLS = Object.freeze([]);

export function ChatApp({ children, system = "Use the available tools to interact with the app.", format, text = true, stop = [],
                          syntax = null, in_think = false, alternate = false, system_role = true, tools = true, parts = false, id_name = null, media = null, media_metrics = null, special = {}, keep_replies = false, options = {} }) {
  // The turns keep their identity between renders (the system turn too), so the scans over them
  // (`publisherTurns`) redo only what is new.
  const input = prepareTemplateInput(children, system_role ? system : null, true, alternate);
  const Format = format;
  let turns = input.turns;
  if (!system_role && system) {
    const first = turns.findIndex(m => m.role === "user");
    const merged = first < 0 ? null : memoScan([turns[first]], null, (s, m) => [null, {...m, content: isParts(m.content) ? [{type: "text", text: system + "\n\n"}, ...m.content] : [system + "\n\n", m.content]}], [system]).outs[0];
    if (first >= 0) turns = [...turns.slice(0, first), merged, ...turns.slice(first + 1)];
  }
  const all = {...special, ...options, content_parts: parts, media, media_metrics};
  // With `keep_replies` a prompt must extend the last one, which a format laid out as its
  // elements does not promise (Mistral's moves its tool list to the last user message): it is then
  // laid out as its text, its replies kept in place (the same function while the format is).
  const flat = text || !keep_replies ? null
    : memoScan([Format], null, (s, F) => [null, props => textContent(<>{F(props)}</>)], null).outs[0];
  const marks = thinkingMarks(syntax ?? "text");
  const {prompt, publisher, declared} = text || flat ? chatPrompt(flat ?? Format, turns, tools ? input.tools : NO_TOOLS, all, stop, keep_replies, marks)
    : elementPrompt(Format, turns, tools ? input.tools : NO_TOOLS, all, keep_replies, stop, syntax);
  // Whether a reply starts inside its thinking is decided when the model is called, from this
  // prompt: as the format declares it (`think_declared`), else by the `think` markers in its
  // generation prompt, else as the registry says (`in_think`).
  const thinking = {in_think, think: marks, think_declared: declared};
  const stops = stop.map(s => tok[s]?.id).filter(id => id !== undefined);
  // A format with no way to write a tool call: its reply is text. `publisher`: the publisher
  // prompt's length and digest, which the reply carries back to the log.
  if (syntax !== "pattern") return [prompt, <span label="protocol" syntax={syntax ?? "text"} stop={stops} publisher={publisher} {...thinking}/>];
  // Measured once for a set of tools.
  const calls = memoScan([JSON.stringify(input.tools)], null,
    (s, json) => [null, callProbe(Format, all, JSON.parse(json), stop, id_name)], null).outs[0];
  return [prompt, <span label="protocol" syntax="pattern" calls={calls} stop={stops} publisher={publisher} {...thinking}/>];
}
