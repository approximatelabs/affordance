import { contentText } from "../lib/log.tsx";
// The adapter creates a system turn every render. Keep it stable so transcript scans can reuse
// their unchanged prefix by identity. (The tool table is already the same value while it is the
// same table.)
export function prepareTemplateInput(children, system, generated, alternate = false) {
  const input = templateInput(children, system, generated, alternate);
  const head = memoScan(system === null ? [] : [system], null,
    (s, content) => [null, {role: "system", content}], null).outs;
  return {turns: system === null ? input.turns : [...head, ...input.turns.slice(1)], tools: input.tools};
}

// A text-only template reads a message's `content` as a string. Content parts (a tool result that
// carries an image) become their text, with `[image]` where an image was: never an empty result
// or the parts printed as JSON. Generated turns are re-emitted by ids and pass through.
const hasParts = m => !m.generated && Array.isArray(m.content);
export function textTurns(turns) {
  return turns.some(hasParts) ? turns.map(m => hasParts(m) ? {...m, content: contentText(m.content)} : m) : turns;
}

// A generated turn as the message a format writes a past reply from: what the reply said (its
// text, its thinking, its calls).
export function said(m) {
  if (!m.generated) return m;
  const {generated, ids, reply, provider_state, ...rest} = m;
  const message = {...rest, content: reply?.content ?? ""};
  // Empty thinking is thinking the reply wrote (`<think></think>`), which a format may print.
  if (reply?.reasoning !== undefined && reply?.reasoning !== null) message.reasoning_content = reply.reasoning;
  return message;
}

// The turns a template app gives its format, so that a past reply is written the way the
// model's publisher writes one. A publisher's template may write a past reply differently from
// what the model generated (drop its thinking, change its last token): that is the publisher's
// decision about what the model reads, and the default. Where the format writes every past
// reply as exactly the text the model generated, the replies stay as generated turns (their own
// tokens are kept, so the prompt extends the last one and a server reuses its work).
// `keep_replies` keeps them always. `write(messages, generate)` is the format's text for a
// conversation. A publisher may write a reply as generated while it is the last turn and rewrite
// it once a newer user message follows (Qwen 3.6, DeepSeek V4.1 drop a past reply's thinking
// then): each reply is checked when it arrives, and again, against the conversation up to that
// message, when the next user message arrives. Earlier turns do not change, so a check is kept.
// `deps`: what `write` depends on besides the messages (the tool table, the format's options, as
// a list of values compared by identity): a change checks every reply again.
export function publisherTurns(turns, keep_replies, write, deps = null) {
  if (keep_replies || !turns.some(m => m.generated)) return turns;
  return prefixChecked(turns, write, deps);
}

// The format's text: `write` gives a string, the format's parts (`{parts, text}`), or content
// parts (text and laid-out media, from `textContent`; a picture reads as "[image]").
const textOf = r => typeof r === "string" ? r : Array.isArray(r) ? contentText(r) : r.text;
const partsOf = r => typeof r === "string" ? [r] : Array.isArray(r) ? r : r.parts;

// The conversation as a template app gives it to its format (`given`: the turns, or the turns
// with past replies written as their publisher writes them), and the publisher's prompt for it:
// `rendered`, what `write` gave for it, and `publisher`, its length and digest, which a model
// call records with its reply (`turnRecords`). `kept`, when past replies are kept and the check
// below ran: the publisher prompt's parts with each reply's span as `{reply: i}` (i counts the
// generated turns), where its tokens go.
//
// When every past reply recorded the publisher prompt it answered, one render of the conversation
// checks them all (src/publisher.rs): the publisher's prompt now must start, at each reply, with the
// prompt that reply answered (its digest), and continue with the reply's text and stop token. A
// format that rewrites earlier text, drops a past reply's thinking or writes it in its own way
// fails there. `how`: `stops`, the stop tokens' texts; `allowed`, the control tokens a kept reply
// may hold (its grammar's, for a format whose message text is safe text), or null for those the
// reply's text reads as. A reply without a recorded prompt (an older log) is checked as before.
export function publisherState(turns, keep_replies, write, deps = null, how = null) {
  const generated = turns.some(m => m.generated);
  const written = generated ? memoScan(turns, null, (s, m) => [null, said(m)], null).outs : turns;
  const rendered = write(written, true);
  const publisher = publisherDigest(partsOf(rendered));
  const base = {rendered, publisher, kept: null};
  if (keep_replies || !generated) return {...base, given: turns};
  if (how && turns.every(m => !m.generated || m.reply?.prompt)) {
    const replies = [];
    for (const m of turns) {
      if (!m.generated) continue;
      const r = keptReply(m, how);
      if (!r) return {...base, given: written};
      replies.push(r);
    }
    const check = publisherReplies(partsOf(rendered), replies);
    return check.kept ? {...base, given: turns, kept: check.parts} : {...base, given: written};
  }
  return {...base, given: prefixChecked(turns, write, deps)};
}

// What a past reply is checked with: its recorded prompt, its text and the stop token that ended
// it; null when it cannot be kept (cut off, aborted, no stop token, or a control token where the
// publisher would write text).
function keptReply(m, how) {
  if (m.reply?.cut_off || m.reply?.aborted) return null;
  const all = textContent(m.content);
  const stop = how.stops.find(s => s && all.endsWith(s));
  if (stop === undefined) return null;
  const text = all.slice(0, all.length - stop.length);
  const controls = controlTokens(m.ids);
  if (controls.length && controls[controls.length - 1] === stop) controls.pop();
  const fits = how.allowed ? controls.every(c => how.allowed.includes(c))
    : JSON.stringify(controls) === JSON.stringify(controlsIn(text));
  return fits ? {len: m.reply.prompt.len, digest: m.reply.prompt.digest, text, stop} : null;
}

// The checks for a conversation whose replies recorded no prompt: each reply against renders of
// the conversation's prefixes, kept between renders.
function prefixChecked(turns, given_write, deps) {
  const write = (messages, generate) => textOf(given_write(messages, generate));
  // Each reply as written, kept between renders: the format's scans downstream recognize the
  // conversation's unchanged prefix by identity, so a new object per reply per render would make
  // them redo the whole history every render.
  const written = memoScan(turns, null, (s, m) => [null, said(m)], null).outs;
  // Reply `i` is written as generated in the conversation's first `end` turns: as the last turn,
  // or (with a newer user message) in the prompt that message asks for, generation prompt and all.
  const asGenerated = (i, end) => {
    // A reply cut off by its length limit is unfinished: its publisher writes it as a complete
    // turn (it closes the thinking the reply left open), not as the text it stopped in.
    if (turns[i].reply?.cut_off) return false;
    try {
      return write(written.slice(0, end), end > i + 1).startsWith(write(written.slice(0, i), true) + textContent(turns[i].content));
    } catch (e) {
      return false;
    }
  };
  // State: whether every reply so far is written as generated, and the replies since the last
  // user message (checked again when the next one arrives).
  const scan = memoScan(turns, null, (s, m, i) => {
    const {ok, pending} = s ?? {ok: true, pending: []};
    if (!ok) return [{ok, pending: []}, null];
    if (m.generated) return [{ok: asGenerated(i, i + 1), pending: [...pending, i]}, null];
    if (m.role === "user" && pending.length) return [{ok: pending.every(j => asGenerated(j, i + 1)), pending: []}, null];
    return [{ok, pending}, null];
  }, deps);
  return scan.state?.ok === false ? written : turns;
}
