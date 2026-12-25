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

// The format's text as parts: `write` gives a string, the format's parts (`{parts, text}`),
// content parts (text and laid-out media, from `textContent`; a picture reads as "[image]"), or
// a format's laid-out content read by `laidText` (`{text, controls, think, generation}`).
const partsOf = r => typeof r === "string" ? [r]
  : Array.isArray(r) ? r.map(p => isPlainObject(p) && p.type === "text" && typeof p.text === "string" ? p.text : p)
  : r.parts ?? partsOf(r.text);

// The conversation as a template app gives it to its format (`given`: the turns, with each past
// reply kept as generated or written as its publisher writes it), and the publisher's prompt for
// it: `rendered`, what `write` gave for it, and `publisher`, its length and digest, which a model
// call records with its reply (`turnRecords`). With `splice`, `kept`: the publisher prompt's parts
// with each kept reply's span as `{reply: i}` (i counts the generated turns).
//
// A publisher's template may write a past reply differently from what the model generated (drop
// its thinking, change its last token): that is the publisher's decision about what the model
// reads, and the default. A reply it writes exactly as generated keeps its own tokens, so the
// prompt extends the last one and a server reuses its work. One render of the conversation checks
// every reply (`publisherCheck`, crates/vm/src/publisher.rs): the publisher's prompt now must start, at a
// reply, with the prompt that reply answered (the digest it recorded), and continue with the
// reply's text, its control tokens where the publisher writes them (the format's own tokens, when
// it gives them) and its stop token. The replies after the last one that fails are kept: a fold
// that rewrote earlier history, or a reply that recorded no prompt, costs only the replies before
// it. `keep_replies` keeps every reply. `how`: `stops`, the stop tokens' ids; `refuse`, tokens a
// kept reply may not hold (the model's media placeholders).
export function publisherState(turns, keep_replies, write, how = null, splice = false) {
  const generated = turns.some(m => m.generated);
  const written = generated ? memoScan(turns, null, (s, m) => [null, said(m)], null).outs : turns;
  let rendered;
  try {
    rendered = write(written, true);
  } catch (e) {
    // Kept as generated, a reply is not written by the publisher (which may refuse its text).
    if (keep_replies && generated) return {rendered: null, publisher: null, kept: null, written, given: turns};
    throw e;
  }
  const keeping = !keep_replies && generated;
  // A reply cut off or aborted is unfinished: its publisher writes it as a complete turn.
  const replies = !keeping ? [] : turns.filter(m => m.generated).map(({ids, reply: r}) => r?.prompt && !r.cut_off && !r.aborted
    ? {len: r.prompt.len, digest: r.prompt.digest, ids, stops: how?.stops ?? [], refuse: how?.refuse ?? []} : {});
  // In a safe program the parts come back with the format's control tokens as tokens, kept
  // replies or not (`kept`: the parts to write).
  const controls = isPlainObject(rendered) ? rendered.controls ?? null : null;
  const asTokens = splice && controls !== null && safeText();
  const check = publisherCheck(partsOf(rendered), controls, replies, (keeping && splice) || asTokens);
  const publisher = {len: check.len, digest: check.digest};
  if (!keeping) return {rendered, publisher, kept: asTokens ? check.parts : null, written, given: turns};
  const keep = replies.map(() => false);
  for (const i of check.kept) keep[i] = true;
  let n = 0;
  const given = turns.map((m, i) => !m.generated ? m : keep[n++] ? m : written[i]);
  return {rendered, publisher, kept: check.parts ?? null, written, given};
}

// A format laid out as content, as `publisherState` writes it: what `laidText` reads in it.
export const laidOut = format => (messages, generate) => laidText(format(messages, generate));

// Where a format laid out as content says its reply starts, for the protocol span: its
// declaration (`think_declared`) and its generation prompt's text (`generation`), as `laidText`
// reads them (`runtime::instance::starts_in_think`).
export const thinkingOf = state => ({think_declared: state.rendered?.think, generation: state.rendered?.generation});
