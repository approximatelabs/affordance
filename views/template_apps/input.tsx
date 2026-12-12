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

// The format's text: `write` gives a string, the format's parts (`{parts, text}`), content parts
// (text and laid-out media, from `textContent`; a picture reads as "[image]"), or its text with its
// laid-out content (`{text, content}`, where the format's own tokens are).
const textOf = r => typeof r === "string" ? r : Array.isArray(r) ? contentText(r) : r.parts ? r.text : textOf(r.text);
const partsOf = r => typeof r === "string" ? [r]
  : Array.isArray(r) ? r.map(p => isPlainObject(p) && p.type === "text" && typeof p.text === "string" ? p.text : p)
  : r.parts ?? partsOf(r.text);

// The conversation as a template app gives it to its format (`given`: the turns, with each past
// reply kept as generated or written as its publisher writes it), and the publisher's prompt for
// it: `rendered`, what `write` gave for it, and `publisher`, its length and digest, which a model
// call records with its reply (`turnRecords`). `kept`, when the check below ran: the publisher
// prompt's parts with each kept reply's span as `{reply: i}` (i counts the generated turns).
//
// When past replies recorded the publisher prompt they answered, one render of the conversation
// checks them (src/publisher.rs): the publisher's prompt now must start, at a reply, with the
// prompt that reply answered (its digest), and continue with the reply's text, its control tokens
// where the publisher writes them (the format's own tokens, when it gives its content) and its
// stop token. The replies after the last one that fails are kept: a fold that rewrote earlier
// history, or a reply logged before replies recorded their prompt, costs only the replies before
// it. `how`: `stops`, the stop tokens' ids; `refuse`, tokens a kept reply may not hold (the
// model's media placeholders). A conversation whose replies recorded nothing is checked as before.
export function publisherState(turns, keep_replies, write, deps = null, how = null) {
  const generated = turns.some(m => m.generated);
  const written = generated ? memoScan(turns, null, (s, m) => [null, said(m)], null).outs : turns;
  let rendered;
  try {
    rendered = write(written, true);
  } catch (e) {
    // Kept as generated, a reply is not written by the publisher (which may refuse its text).
    if (keep_replies) return {rendered: null, publisher: null, kept: null, written, given: turns};
    throw e;
  }
  const parts = partsOf(rendered);
  // The format's own tokens in its text, when it gives its content (else those its text reads as).
  const content = isPlainObject(rendered) ? rendered.content ?? null : null;
  const controls = content ? controlMap(content) : null;
  const publisher = publisherDigest(parts, controls);
  const base = {rendered, publisher, kept: null, written};
  if (keep_replies || !generated) return {...base, given: turns};
  if (how && turns.some(m => m.generated && m.reply?.prompt)) {
    const replies = [];
    for (const m of turns) {
      if (!m.generated) continue;
      const r = m.reply;
      replies.push(r?.prompt && !r.cut_off && !r.aborted
        ? {len: r.prompt.len, digest: r.prompt.digest, ids: m.ids, stops: how.stops, refuse: how.refuse ?? []} : {});
    }
    const check = publisherReplies(parts, replies, controls);
    const keep = replies.map(() => false);
    for (const i of check.kept) keep[i] = true;
    let n = 0;
    const given = turns.map((m, i) => !m.generated ? m : keep[n++] ? m : written[i]);
    return {...base, given, kept: check.parts};
  }
  return {...base, given: prefixChecked(turns, write, deps)};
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
