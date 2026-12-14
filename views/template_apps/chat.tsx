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
import { prepareTemplateInput, publisherState, laidOut, said } from "./input.tsx";
import { J } from "../common/jinja.tsx";

// `tokens(ids)`, under a name `emit`'s `tokens` (the format's placeholders) does not hide.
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
  const tokens = options.media ?? {};
  const heldAt = new Set();
  // The files each placeholder stands for, in the order the messages hold them (two kinds may
  // share one), each with its kind, file source, message index, and sender role.
  const files = {};
  const messages = turns.map((m, i) => {
    if (m.content === null || m.content === undefined || typeof m.content === "string") return m;
    if (isParts(m.content)) {
      // A kind the format has no placeholder for is given as text ("[audio]" where one was); the
      // parts it can place stay.
      const content = m.content.map(p => {
        const kind = kindOf(p);
        if (!kind) return p;
        if (!tokens[kind]) return {type: "text", text: "[" + kind + "]"};
        const token = tokens[kind];
        (files[token] ??= []).push({kind, src: sourceOf(p, kind), msg: i, role: m.role});
        return {type: kind};
      });
      // (A message whose only media were given as text is text, as one without them was.)
      const replaced = m.content.some(p => kindOf(p));
      return {...m, content: replaced && content.every(p => p.type === "text") ? contentText(content) : content};
    }
    held.push(m.content);
    heldAt.add(i);
    return {...m, content: OPEN + (held.length - 1) + CLOSE};
  });
  // A format that reads content as a list of parts is given each content as one text part.
  const given = options.content_parts ? messages.map(m => typeof m.content === "string" ? {...m, content: [{type: "text", text: m.content}]} : m) : messages;
  const {provenance, special_keys = []} = options;
  const kwargs = formatOptions(options);
  // In a safe program a converted format is given the conversation as data (`J.data`): the
  // messages (not a held content's marker, which is the app's), the tools' values, and every
  // option but the registry's own (`special`). Its text comes back as pieces, each the template's or data.
  const asData = v => provenance ? J.data(v) : v;
  const inputs = {};
  for (const k of Object.keys(kwargs)) inputs[k] = special_keys.includes(k) ? kwargs[k] : asData(kwargs[k]);
  const shown = !provenance ? given : given.map((m, i) => {
    const d = J.data(heldAt.has(i) ? {...m, content: null} : m);
    if (ROLES.includes(m.role)) d.role = m.role;
    if (heldAt.has(i)) d.content = m.content;
    return d;
  });
  // (A tool's keys, its parameter names and schema words, are the app's.)
  const wrote = Format({...inputs, messages: shown, tools: tools.length ? (provenance ? J.data(tools, true) : tools) : null, add_generation_prompt: generate});
  // A hand-written format gives what `laidText` reads in its content too: where its own tokens
  // are (`controls`), and its generation prompt (`generation`, with `think` where it says). A
  // converted one in a safe program gives pieces, each the template's or data: its control tokens
  // are those in its own pieces.
  const pieces = J.piecesOfText(wrote) ?? (provenance && typeof wrote === "string" ? [[wrote, false]] : null);
  const {text, controls = null, think, generation} = pieces ? {text: pieces.map(p => p[0]).join(""), controls: pieceControls(pieces)}
    : typeof wrote === "string" ? {text: wrote} : wrote;
  // Where held content and media go, in the format's text (`cuts`). A marker whose number is not
  // one the app wrote is the format's own text, and the format is asked again with other markers.
  const cuts = [];
  if (marks) {
    for (let open = text.indexOf(OPEN); open >= 0; open = text.indexOf(OPEN, open + 1)) {
      const close = text.indexOf(CLOSE, open);
      const number = close > open + 1 ? text.slice(open + 1, close) : "";
      const index = Number(number);
      if (!(index < held.length) || String(index) !== number) return {clean: false, marks: OPEN + CLOSE};
      cuts.push({at: open, len: close + 1 - open, part: {held: held[index], raw: number.length + 2}});
    }
  }
  // Each media placeholder the format wrote, as its own part: the picture, sound or video in its
  // place (`at`: its number among those of its kind; `src`: its file), so a prompt's digest holds
  // where each is and which file it is. The places stand for the files in the order the messages
  // hold them. In a safe program only the format's own placeholders count (a message's spelling is
  // text).
  const own = !safeText() ? text : pieces ? pieces.map(([t, d]) => d ? "\u0000".repeat(t.length) : t).join("")
    : controls ? ownPlaceholders(text, controls, Object.values(tokens)) : text;
  if (options.media_ablate === false) {
    const placesOf = {};
    for (const token of new Set(Object.values(tokens))) {
      const places = [];
      for (let j = own.indexOf(token); j >= 0; j = own.indexOf(token, j + token.length)) places.push(j);
      placesOf[token] = places;
    }
    return {clean: true, own, placesOf};
  }
  for (const token of new Set(Object.values(tokens))) {
    const them = files[token] ?? [];
    const places = [];
    for (let j = own.indexOf(token); j >= 0; j = own.indexOf(token, j + token.length)) places.push(j);
    const matched = matchPlaces(Format, turns, tools, options, generate, marks, token, tokens, own, places, them);
    const fallbackKind = MEDIA.find(m => tokens[m] === token);
    places.forEach((j, k) => {
      const f = matched[k];
      cuts.push({at: j, len: token.length, part: {media: f ? f.kind : fallbackKind, src: f ? f.src : null, raw: token.length}});
    });
  }
  cuts.sort((a, b) => a.at - b.at);
  // Each placed file's number among those of its kind placed, and whether it is the last real file.
  const placed = {};
  for (const c of cuts) if (c.part.media && c.part.src) c.part.at = placed[c.part.media] = (placed[c.part.media] ?? -1) + 1;
  for (const c of cuts) if (c.part.media && c.part.src) c.part.last = c.part.at === placed[c.part.media];
  const parts = [];
  let at = 0;
  for (const c of cuts) {
    parts.push(text.slice(at, c.at), c.part);
    at = c.at + c.len;
  }
  parts.push(text.slice(at));
  return {clean: true, parts, tokens, text, controls, think, generation, metrics: options.media_metrics ?? {}};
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
function emit({parts, tokens, metrics, replies}, from = 0) {
  const out = [];
  // Text the processor adds behind the token that closes a file (Ling-VL's newline after its end
  // marker), where the format wrote that token: put in front of the text that follows.
  let after = null;
  const behind = s => after && s.startsWith(after[0]) ? after[0] + after[1] + s.slice(after[0].length) : s;
  for (const x of parts.slice(from)) {
    if (typeof x === "string") {
      out.push(behind(x));
      after = null;
      continue;
    }
    // Text with the format's control tokens as tokens (a safe program's): its text and tokens.
    if (Array.isArray(x)) {
      const [first, ...rest] = x;
      out.push(typeof first === "string" ? [behind(first), ...rest]
        : after && first.startsWith(after[0]) ? [first, after[1], ...rest] : x);
      after = null;
      continue;
    }
    after = null;
    if ("reply" in x) out.push(tokens_of(replies[x.reply]));
    else if ("media" in x) {
      const m = metrics[x.media];
      // `index`: the file's place in the prompt, for a rule that numbers its pictures (MiniCPM-V).
      const placed = isPlainObject(m) ? {...m, index: x.at} : m;
      out.push(x.src ? <Media kind={x.media} src={x.src} t={tokens[x.media]} metrics={placed} last={x.last}/> : textOrToken(tokens[x.media]));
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

// Match each placeholder offset in `places` to the message file that produced it.
// Fast path (0 extra renders): a single media message or all-user media with matching counts.
// Otherwise, ablate by role first (1 render per non-user role that drops all its media), then by
// individual message, locating vanished slots inside the changed text window so dropped or
// reordered turns (GLM-4.5V, Qwen3-VL, MiniCPM-V, Dolphin, K-EXAONE, Muse-Glimmer, Gemma 4) get
// their own files.
function matchPlaces(Format, turns, tools, options, generate, marks, token, tokens, own, places, them) {
  if (!places.length || !them.length) return places.map(() => null);
  const byMsg = new Map();
  for (const f of them) {
    if (!byMsg.has(f.msg)) byMsg.set(f.msg, []);
    byMsg.get(f.msg).push(f);
  }
  if (places.length === them.length && (byMsg.size === 1 || them.every(f => f.role === "user"))) {
    return them;
  }
  const ablate = (dropSet, fill = "") => {
    const next = turns.map((m, i) => {
      if (!dropSet.has(i) || !isParts(m.content)) return m;
      return {
        ...m,
        content: m.content.map(p => {
          const kind = kindOf(p);
          return kind && tokens[kind] === token ? {type: "text", text: fill} : p;
        }),
      };
    });
    const inner = {...options, media_ablate: false};
    try {
      return firstAccepted(next, given => renderedWith(Format, given, tools, inner, generate, marks));
    } catch (e) {
      return null;
    }
  };
  const diffWindow = (altOwn, altPlaces, suffixFirst) => {
    const minLen = Math.min(own.length, altOwn.length);
    let pre = 0, suf = 0;
    if (suffixFirst) {
      while (suf < minLen && own[own.length - 1 - suf] === altOwn[altOwn.length - 1 - suf]) suf++;
      while (pre < minLen - suf && own[pre] === altOwn[pre]) pre++;
    } else {
      while (pre < minLen && own[pre] === altOwn[pre]) pre++;
      while (suf < minLen - pre && own[own.length - 1 - suf] === altOwn[altOwn.length - 1 - suf]) suf++;
    }
    const baseEnd = own.length - suf, altEnd = altOwn.length - suf;
    const inBase = [];
    for (let k = 0; k < places.length; k++) {
      if (places[k] + token.length > pre && places[k] < baseEnd) inBase.push(k);
    }
    const altIn = [];
    for (const p of altPlaces) if (p + token.length > pre && p < altEnd) altIn.push(p);
    return {inBase, altIn};
  };
  const vanishedSlots = (altOwn, altPlaces) => {
    const delta = places.length - altPlaces.length;
    if (delta <= 0) return {pinned: []};
    const L = diffWindow(altOwn, altPlaces, false);
    const R = diffWindow(altOwn, altPlaces, true);
    const same = L.inBase.length === R.inBase.length && L.inBase.every((v, i) => v === R.inBase[i]);
    if (same && L.inBase.length === delta) return {pinned: L.inBase};
    // Adjacent identical placeholders make left-aligned and right-aligned diffs land on opposite
    // ends of the contiguous run; record the full run so a marker retry or elimination pins it.
    if (L.inBase.length === delta && R.inBase.length === delta) {
      const lo = Math.min(L.inBase[0], R.inBase[0]);
      const hi = Math.max(L.inBase[L.inBase.length - 1], R.inBase[R.inBase.length - 1]);
      const run = [];
      for (let k = lo; k <= hi; k++) run.push(k);
      return {run, delta};
    }
    if (L.inBase.length - L.altIn.length !== delta) return null;
    // Narrow out surviving slots whose surrounding text still matches `altOwn`.
    let lo = 0, hi = L.inBase.length, alo = 0, ahi = L.altIn.length;
    const near = (a, b) => {
      const aL = own.slice(Math.max(0, a - 8), a), bL = altOwn.slice(Math.max(0, b - 8), b);
      const aR = own.slice(a + token.length, a + token.length + 8), bR = altOwn.slice(b + token.length, b + token.length + 8);
      return aL.length > 0 && aL === bL && aR.length > 0 && aR === bR;
    };
    while (hi - lo > delta && alo < ahi && near(places[L.inBase[lo]], L.altIn[alo])) { lo++; alo++; }
    while (hi - lo > delta && alo < ahi && near(places[L.inBase[hi - 1]], L.altIn[ahi - 1])) { hi--; ahi--; }
    return hi - lo === delta ? {pinned: L.inBase.slice(lo, hi)} : null;
  };
  // Group media messages by role so a role whose format drops all its media costs 1 render total.
  const byRole = new Map();
  for (const msgIdx of byMsg.keys()) {
    const role = turns[msgIdx].role;
    if (!byRole.has(role)) byRole.set(role, []);
    byRole.get(role).push(msgIdx);
  }
  const assigned = places.map(() => null);
  const used = new Set();
  const deferred = [];
  let ambiguous = false;
  const probeMark = !own.includes("\uE0FF") ? "\uE0FF" : "x";
  const claim = (slots, msgFiles) => {
    const count = Math.min(slots.length, msgFiles.length);
    for (let k = 0; k < count; k++) {
      if (assigned[slots[k]] !== null) return false;
      assigned[slots[k]] = msgFiles[k];
      used.add(msgFiles[k]);
    }
    return true;
  };
  for (const [, msgList] of byRole) {
    let singleRoleResult = null;
    if (msgList.length > 1) {
      const r = ablate(new Set(msgList));
      if (!r) { ambiguous = true; break; }
      if (places.length - r.placesOf[token].length <= 0) continue;
    } else {
      singleRoleResult = ablate(new Set(msgList));
      if (!singleRoleResult) { ambiguous = true; break; }
    }
    for (const msgIdx of msgList) {
      const r = msgList.length === 1 ? singleRoleResult : ablate(new Set([msgIdx]));
      if (!r) { ambiguous = true; break; }
      let res = vanishedSlots(r.own, r.placesOf[token]);
      if (res === null) { ambiguous = true; break; }
      // If adjacent placeholders left a contiguous run, retry with a marker in place of the media
      // so a message whose text lands at its placeholder breaks the symmetry.
      if (res.run) {
        const rm = ablate(new Set([msgIdx]), probeMark);
        const resM = rm && vanishedSlots(rm.own, rm.placesOf[token]);
        if (resM?.pinned) res = resM;
      }
      const msgFiles = byMsg.get(msgIdx);
      if (res.pinned) {
        if (!claim(res.pinned, msgFiles)) { ambiguous = true; break; }
      } else {
        deferred.push({msgFiles, run: res.run, delta: res.delta});
      }
    }
    if (ambiguous) break;
  }
  // Resolve contiguous-run candidates by eliminating slots already pinned to other messages.
  let pending = deferred;
  while (!ambiguous && pending.length) {
    const nextPending = [];
    let progress = false;
    for (const item of pending) {
      const free = item.run.filter(k => assigned[k] === null);
      if (free.length === item.delta) {
        if (!claim(free, item.msgFiles)) { ambiguous = true; break; }
        progress = true;
      } else {
        nextPending.push(item);
      }
    }
    if (!progress) { ambiguous = true; break; }
    pending = nextPending;
  }
  if (ambiguous) return places.map(() => null);
  // In non-safe mode, if counts match and a turn manually spelled its own placeholder (Qwen3-VL
  // ordinary rendering), pin ablated slots and fill remaining slots only with unused files whose
  // own message spelled `token`.
  if (!safeText() && places.length === them.length) {
    const rest = them.filter(f => !used.has(f) && contentText(turns[f.msg].content).includes(token));
    let ri = 0;
    for (let k = 0; k < assigned.length; k++) {
      if (assigned[k] === null && ri < rest.length) assigned[k] = rest[ri++];
    }
  }
  return assigned;
}

// The prompt with every reply's own tokens: the prompt the model saw, its reply, and what the
// format writes after a reply. `read` gets what the last render says of where the reply starts
// (its `think` and `generation`), and the turns it rendered (`turns`).
function keeping(Format, turns, tools, options, stop, read = {}) {
  let last = -1;
  turns.forEach((m, i) => { if (m.generated) last = i; });
  // A format that writes a call's result inside the calling reply's turn (before its content, as
  // Gemma 4 does, or after its content with the call repeated and no turn stop in between, as
  // Nemotron Bolt and FunctionGemma do) cannot splice that reply without dropping the result or
  // duplicating the call: write that calling turn as the publisher writes it while keeping earlier
  // replies as generated.
  if (last >= 0 && turns[last + 1]?.role === "tool" && options.inline_results) {
    return keeping(Format, turns.map((m, i) => i === last ? said(m) : m), tools, options, stop, read);
  }
  let held = turns.map(m => heldReply(m, options.args_json));
  let all;
  try {
    all = rendered(Format, held, tools, options, true);
  } catch (e) {
    held = held.map(unthought);
    all = rendered(Format, held, tools, options, true);
  }
  read.think = all.think;
  read.generation = all.generation;
  read.turns = held;
  if (last < 0) return emit(tokened(all));
  const reply = turns[last];
  // What the format writes after this reply: everything after its marker.
  const here = all.parts.findIndex(x => typeof x !== "string" && x.held === reply.content);
  if (here < 0) throw new Error("this model's format did not write the assistant turn's content, so the reply cannot be placed in the next prompt");
  // The rest of what the format writes for this turn (its calls again, the turn's end) is
  // already in the reply's tokens, which end with the token that stopped it. A reply that was
  // cut off has no such token: the format's own turn end is kept.
  const text = typeof all.parts[here + 1] === "string" ? all.parts[here + 1] : "";
  // (In a safe program, where the format's own tokens are known, only those end it: a result
  // that spells a stop token is text.)
  const ends = safeText() && all.controls ? ownStops(all, here + 1, stop)
    : stop.map(s => [text.indexOf(s), s]).filter(([at]) => at >= 0).sort((a, b) => a[0] - b[0])[0];
  if (ends) all = dropPrefix(all, here + 1, ends[0] + (reply.ids?.at(-1) === tok[ends[1]]?.id ? ends[1].length : 0));
  return [keeping(Format, turns.slice(0, last), tools, options, stop), tokens(reply.ids), emit(tokened(all), here + 1)];
}

// A generated turn as a message whose content is held back (its tokens go where the format
// writes it). Whatever else the format writes for the turn is discarded, so it is given an
// empty thinking (some formats refuse an assistant turn without one) and its calls without
// their data (a later tool result may be written from their names and ids).
function heldReply(m, args_json) {
  if (!m.generated) return m;
  const {generated, ids, reply, ...rest} = m;
  if (rest.reasoning_content === undefined) rest.reasoning_content = "";
  // (Arguments as the format reads them: JSON text for one that reads them so, `args_json`.)
  if (rest.tool_calls) rest.tool_calls = rest.tool_calls.map(c => ({...c, function: {...c.function, arguments: args_json ? "{}" : {}}}));
  return rest;
}

// Whether a format embeds a call's tool result inside the calling assistant turn (Gemma 4 writes
// results before assistant content; Nemotron Bolt and FunctionGemma write calls after content
// with no stop token separating call from result): probed once per format.
function inlineResults(Format, options, stop) {
  const {args_json, content_parts} = options;
  return memoScan([Format], null, (s, F) => {
    const name = "f";
    const id = "c1ab3de5f";
    const call = {type: "function", id, function: {name, arguments: args_json ? "{\"k\":\"\\uE103\"}" : {k: "\uE103"}}};
    const tool = {type: "function", function: {name, description: "", parameters: {type: "object", properties: {k: {type: "string"}}}}};
    const messages = [
      {role: "user", content: "x"},
      {role: "assistant", content: "\uE101", tool_calls: [call]},
      {role: "tool", tool_call_id: id, name, content: "\uE102"},
    ];
    try {
      const {text} = firstAccepted(messages, given => rendered(F, given, [tool], {...formatOptions(options), args_json, content_parts}, false));
      const iContent = text.indexOf("\uE101"), iResult = text.indexOf("\uE102"), iArg = text.indexOf("\uE103");
      if (iResult < 0) return [null, false];
      if (iContent < 0 || iResult < iContent) return [null, true];
      if (iArg > iContent && iArg < iResult && !stop.some(st => text.slice(iArg, iResult).includes(st))) return [null, true];
      return [null, false];
    } catch (e) {
      return [null, false];
    }
  }, [args_json, content_parts, stop.join("\0")]).outs[0];
}

// The options a format is given: the caller's, without the app's own.
function formatOptions(options) {
  const {content_parts, media, media_metrics, held_marks, anything_held, provenance, special_keys, args_json, media_ablate, inline_results, ...kwargs} = options;
  return kwargs;
}

// A format laid out as its elements (one whose publisher encodes it in pieces, each read on its
// own, with control tokens only where the format writes them): past replies as its publisher
// writes them, or as generated where `publisherState` finds them written so. A picture, sound or
// video is laid out where the format writes its placeholder, carrying its file, when the model
// has a placeholder token for that kind; otherwise it is given as text ("[image]").
function elementPrompt(Format, turns, tools, options, keep_replies, stop) {
  const {media, media_metrics} = options;
  const kwargs = formatOptions(options);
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
  // Its text, to compare with what a reply said (a laid-out picture reads as "[image]"), where its
  // own tokens are, and where it declares the reply starts.
  const state = publisherState(turns, keep_replies, laidOut((messages, generate) => <>{format(messages, generate)}</>),
    {stops: stop.map(idOf).filter(id => id !== undefined), refuse: mediaIds(media)});
  // Kept replies are written by the format itself, as their ids (its `generated` turns).
  return {prompt: format(state.given, true), publisher: state.publisher, declared: state.rendered?.think, generation: state.rendered?.generation};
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
export function chatPrompt(Format, turns, tools, given_options, stop, keep_replies = false, thinks = false) {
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
  const state = publisherState(turns, keep_replies, write,
    {stops: stop.map(idOf).filter(id => id !== undefined), refuse: mediaIds(given_options.media)}, true);
  // `keep_replies` keeps every reply in the prompt it extends (`keeping`, a render per reply);
  // otherwise the publisher's prompt, with each reply it writes as generated in its own tokens.
  const read = {};
  const prompt = keep_replies && turns.some(m => m.generated)
    ? keeping(Format, turns, tools, {...options, inline_results: inlineResults(Format, options, stop)}, stop, read)
    : state.kept ? emit({...state.rendered, parts: state.kept, replies: turns.filter(m => m.generated).map(m => m.ids)})
    : emit(state.rendered);
  // Where the reply starts: as the format declares it, else its generation prompt, as the format
  // marks it (a `generation` span), else what it adds when asked for one (nothing added: an empty
  // generation prompt; something else written: none found). Asked only when the format can think.
  // The conversation as said, or, when the publisher refuses it (a kept reply it would not write),
  // as the render that kept the replies has it.
  const said = state.rendered ? {rendered: state.rendered, turns: state.written, write: written}
    : {rendered: read, turns: read.turns ?? turns.map(m => heldReply(m, options.args_json)), write: rendered};
  const {think: declared, generation: marked} = said.rendered;
  let generation = marked;
  if (thinks && declared === undefined && marked === undefined) {
    try {
      const R = state.rendered ? state.rendered.text : said.write(Format, said.turns, tools, options, true).text;
      const without = said.write(Format, said.turns, tools, options, false).text;
      if (R.startsWith(without)) generation = R.slice(without.length);
    } catch (e) {}
  }
  return {prompt, publisher: state.publisher, declared, generation};
}

// A rendering with the first `n` characters of its text part `k` taken out, and its control
// tokens' offsets (code points, a held or media part its `raw` length) moved with them.
function dropPrefix(r, k, n) {
  const s = r.parts[k];
  const start = startOf(r.parts, k);
  const controls = r.controls && r.controls.filter(([at]) => at < start || at >= start + n)
    .map(([at, name]) => [at >= start + n ? at - n : at, name]);
  return {...r, parts: r.parts.map((p, i) => i === k ? s.slice(n) : p), controls};
}

// Where part `k` of a rendering's parts starts, in code points (a held or media part its `raw`
// length), as the format's control tokens' offsets count.
function startOf(parts, k) {
  let start = 0;
  for (const p of parts.slice(0, k)) start += typeof p === "string" ? p.length : (p.raw ?? 1);
  return start;
}

// The first of the format's own stop tokens in text part `k` of a rendering: its offset in the
// part and its text, or undefined.
function ownStops(r, k, stop) {
  const start = startOf(r.parts, k), len = r.parts[k].length;
  const hit = r.controls.find(([at, name]) => at >= start && at < start + len && stop.includes(name));
  return hit && [hit[0] - start, hit[1]];
}

// A rendering whose text parts are written with the format's control tokens as token values, in a
// safe program (where text is never a token): by the offsets the format gave (`controls`).
function tokened(r) {
  if (!safeText() || !r.controls) return r;
  return {...r, parts: publisherCheck(r.parts, r.controls, [], true).parts};
}

// The kinds of media, in the order a placeholder they share is first read as.
const MEDIA = ["image", "audio", "video"];

// The roles a chat format writes as its own (`<|` + role + `|>`): a message's stays the template's
// text in a safe program.
const ROLES = ["system", "user", "assistant", "tool", "developer", "function", "ipython"];

// A format's text with each media placeholder it did not write as a token (a message's spelling,
// in a safe program) hidden, so that only its own are cut out as media.
function ownPlaceholders(text, controls, placeholders) {
  const own = new Map(controls);
  const hidden = [];
  for (const p of new Set(placeholders)) {
    for (let j = text.indexOf(p); j >= 0; j = text.indexOf(p, j + p.length)) {
      if (own.get(j) !== p) hidden.push([j, p.length]);
    }
  }
  hidden.sort((a, b) => a[0] - b[0]);
  let out = "", at = 0;
  for (const [j, n] of hidden) { out += text.slice(at, j) + "\u0000".repeat(n); at = j + n; }
  return out + text.slice(at);
}

// A token's id, or undefined for one the tokenizer does not have.
const idOf = s => { try { return tok[s]?.id; } catch (e) { return undefined; } };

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
  const options = formatOptions(given_options);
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
// No tools, one value for every render (`publisherState` keeps its scans while it is the same).
const NO_TOOLS = Object.freeze([]);

// The first user message with the system text before it, for a format with no system role: in
// its first text part when it is a list of parts (a format may read only that part), else beside
// it.
function withSystem(system, content) {
  if (!isParts(content)) return [system + "\n\n", content];
  const at = content.findIndex(p => p.type === "text");
  if (at < 0) return [{type: "text", text: system + "\n\n"}, ...content];
  return content.map((p, i) => i === at ? {...p, text: system + "\n\n" + p.text} : p);
}

export function ChatApp({ children, system = "Use the available tools to interact with the app.", format, text = true, stop = [],
                          syntax = null, in_think = false, alternate = false, system_role = true, tools = true, parts = false, id_name = null, media = null, media_metrics = null, special = {}, keep_replies = false, think_after = null, args_json = false, converted = false, options = {} }) {
  // The turns keep their identity between renders (the system turn too), so the scans over them
  // (`publisherState`) redo only what is new.
  const input = prepareTemplateInput(children, system_role ? system : null, true, alternate);
  const Format = format;
  let turns = input.turns;
  if (!system_role && system) {
    const first = turns.findIndex(m => m.role === "user");
    const merged = first < 0 ? null : memoScan([turns[first]], null, (s, m) => [null, {...m, content: withSystem(system, m.content)}], [system]).outs[0];
    if (first >= 0) turns = [...turns.slice(0, first), merged, ...turns.slice(first + 1)];
  }
  // A format whose encoder reads a call's arguments as a JSON string (`args_json`: DeepSeek
  // V3.2's and V4's) is given them so; a log holds them as an object.
  if (args_json) turns = memoScan(turns, null, (s, m) => [null, !m.tool_calls ? m
    : {...m, tool_calls: m.tool_calls.map(c => typeof c.function?.arguments === "string" || c.function?.arguments === undefined ? c
      : {...c, function: {...c.function, arguments: formatJSON(c.function.arguments)}})}], null).outs;
  // A converted format in a safe program keeps where its text came from (`provenance`); the
  // registry's `special` values are the template's own, unless the caller gives one. A
  // hand-written format in a safe program is given each as its token (`bos_token`), as it would
  // write it.
  const safe = safeText();
  const own = safe && !converted ? Object.fromEntries(Object.entries(special).map(([k, v]) => [k, typeof v === "string" ? textOrToken(v) : v])) : special;
  const all = {...own, ...options, content_parts: parts, media, media_metrics,
    provenance: converted && safe, special_keys: Object.keys(special).filter(k => !(k in options)), args_json};
  // With `keep_replies` a prompt must extend the last one, which a format laid out as its
  // elements does not promise (Mistral's moves its tool list to the last user message): it is then
  // laid out as its text, its replies kept in place (the same function while the format is). (Its
  // text runs on where its elements part: Qwen4's `\n` before a message that starts with one is
  // read with it.)
  const flat = text || !keep_replies ? null
    : memoScan([Format], null, (s, F) => [null, props => laidText(<>{F(props)}</>)], null).outs[0];
  // A format whose generation prompt two renders do not isolate names where its reply turn
  // opens (`think_after`), and is not rendered twice.
  const thinks = !think_after && thinkingMarks(syntax ?? "text") !== null;
  const {prompt, publisher, declared, generation} = text || flat ? chatPrompt(flat ?? Format, turns, tools ? input.tools : NO_TOOLS, all, stop, keep_replies, thinks)
    : elementPrompt(Format, turns, tools ? input.tools : NO_TOOLS, all, keep_replies, stop);
  // Whether a reply starts inside its thinking is decided when the model is called, from this
  // prompt (`runtime::instance::starts_in_think`): as the format declares it (`think_declared`),
  // else by the reply syntax's thinking markers after the text that opens the reply's turn
  // (`think_after`), else in its generation prompt's text (`generation`), else as the registry
  // says (`in_think`).
  const thinking = {in_think, think_declared: declared, think_after, generation};
  const stops = stop.map(s => tok[s]?.id).filter(id => id !== undefined);
  // A format with no way to write a tool call: its reply is text. `publisher`: the publisher
  // prompt's length and digest, which the reply carries back to the log.
  if (syntax !== "pattern") return [prompt, <span label="protocol" syntax={syntax ?? "text"} stop={stops} publisher={publisher} {...thinking}/>];
  // Measured once for a set of tools.
  const calls = memoScan([JSON.stringify(input.tools)], null,
    (s, json) => [null, callProbe(Format, all, JSON.parse(json), stop, id_name)], null).outs[0];
  return [prompt, <span label="protocol" syntax="pattern" calls={calls} stop={stops} publisher={publisher} {...thinking}/>];
}
