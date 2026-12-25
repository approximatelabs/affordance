# Changelog

## Unreleased

### Added

- Shared per-`quota_group` provider cooldowns in the model gate (`Model::quota_group`,
  `quota_group` config field, `Runtime::set_quota_group`, `QuotaCoordinator` trait, and default
  `LocalQuotaCoordinator`) with immediate `ResponseHead` cooldown recording, single-probe recovery,
  epoch fencing, immediate cancel/abort eviction of parked calls, `Control::status` cooldown
  reporting, and advisory `<dir>/cooldowns.json` persistence across restarts.
- Host-side model attempt lifecycle metadata (`CallId`, `AttemptPhase`, `AttemptMeta`,
  `AttemptHook`, `GenRequest::with_attempt_hook`, `GenReply.attempt`, `ModelError.attempt`) on
  built-in `Chat`, `Sglang`, and `Completions` clients, allowing Rust embedders to wrap stock
  clients for reservations, `generation_id` capture before disconnect, and reconciliation without
  replacing the HTTP transport.
- `AbortSignal.addEventListener("abort", fn, { signal? })`, `removeEventListener("abort", fn)`,
  `AbortSignal.any(signals)`, and deterministic `AbortSignal.timeout(ms)` (aborting on the
  instance's logical clock with `TimeoutError`, journaled and preserved across checkpoints).
- Per-render `templateOptions` prop on `ModelContext`, shallowly overriding fields of the
  binding's `harness.model.template_options`.
- Optional `extra_body` on `kind: chat` bindings (part of binding identity) and per-call
  `model(view?, { extra_body })` on any binding, merged into the top-level request body with
  host-owned field protection.
- `syntax: "lumine"` (`chat:lumine`) on `MessagesApp` for parsing Lumine 2 actions returned over
  an OpenAI-compatible `chat` endpoint, and Qwen3.5-9B `media_metrics` on
  `LumineResearch/Lumine2` in `views/index.json`.
- Persistence modes (`full`, `compact`, `ephemeral`) at deployment, instance, and `<Mount>` level
  (contract version 10), rolling generational compaction (`compact.every_inputs`,
  `compact.max_journal_bytes`), `harness.store.delete`, trace rotation (`max_trace_bytes`), and
  online mark-and-sweep blob garbage collection (`Control::gc_blobs`).
- Priority and coalesced events (`{ priority: "immediate", coalesce }`) on `harness.send`,
  `Control::post_with`, and the control protocol; buffered durability (`fsync: false`); binary
  HTTP `fetch` (`bodyBase64`, `responseEncoding`, `base64()`, `dataUrl()`) and binary `affordance
  serve` requests/responses (`body_base64`, `chunk_base64`, `res.bytes`, `out.writeBase64`); and
  persistent long-lived streaming `command` machines (`persistent: true`, `events_target`).
- `max_tokens_field: max_completion_tokens` on a `chat` binding sends the output limit in the
  field OpenAI's chat completions require for its newer models. The default stays `max_tokens`.
- Lumine 2 (`"template": "LumineResearch/Lumine2"`), a game-playing model on Qwen3.5-9B. Its
  reply (an optional thought, then one mouse-and-keys action) calls the app's one action with
  `{dx, dy, wheel, keys}`. Its past replies stay the tokens it generated, and its prompt has no
  tool list, as in its training.
- 316 more models, 1,058 in all (1,018,854 exact reference conversations), each matching its
  official output on every case set (`ref/models.txt` lists them). Among them: DeepSeek-V4.1-Flash-1214,
  Qwen4-35B-A3B, Kimi K3 and K3.1-Pro, ERNIE 5.5 Flash, Muse-Glimmer-1.5-30B,
  Nemotron-Labs-Cascade-3-30B-A3B, Nanbeige4.3-3B, Devstral-2 and Ministral-3, Leanstral-1.5,
  hydra-1-flash, Relic-Y2K-20B-Chat, SmolSwarm-9B, Matilda-Quokka-1-40B, Inkling-2-Mini, MiniCPM5,
  GigaChat 4 (708B and 37B) and 3.5 Omni, Hy4, Molmo3, Ling-3.2-air and Ling-3.2-flash,
  granite-vision-5.0, LongCat-2.5, Amazon's Ergo, and 46 open-weight decision models including
  Cloudflare/clef-2, NVIDIA-Nemotron-3.5-Decision-8B-BF16, LiquidAI/d1-Omni-2B, vllm-sr/d3 and
  Decision-2.0, perplexity-ai/pplx-decider, autotrust Decider, internlm/Intern-Decision, baselabs,
  Jev-Omni, Qwen-Audio-3.1-Jev, and THX-02. Twelve previously registered models were also refreshed
  to match updated publisher templates.
- Qwen4, Kimi K3 and ERNIE 5.5 render their prompts with a Python encoder, not a Jinja template.
  Their views are ports of those encoders, checked against the publisher's own code run in the
  sandbox: a user who types a control token such as `<think>` gets text, as with the encoder.
- Two reply syntaxes: `xtml` reads Kimi K3's tool calls (typed `argument` tags) and `ernie` reads
  ERNIE 5.5's (`<invoke>` with `<parameter>` tags).
- A turn that takes longer than `long_input_ms` (default 50; `0` turns it off), counted from
  when its first input was queued, writes a `long_input` record to the instance's trace: how
  long it waited and ran, and how much was rendering, layout and the rest. The run's status shows
  each worker's current turn (`busy_ms`, `current`), its queue (`queued`, `last_wait_ms`) and
  `long_turns`, and recent commit times (`commits`), so a stall is visible while it lasts.
- `AFFORDANCE_TSX_PROFILE=1` profiles the TSX every worker runs and prints, when the run ends,
  each function's calls, its own time, its time with what it called, and how many renders of a
  component had the same props as its last render at the same place.
  `affordance::profile::tsx_take` returns the same per function (`FunctionProfile`).
- `tools/check_templates.py` also watches the encoder and tokenizer files of models that render
  in Python, so a publisher's change to Qwen4's, Kimi K3's, ERNIE 5.5's or DeepSeek V4's encoder
  fails the weekly check like a template change does.
- Property tests check six parts of the engine and the runtime on generated input
  (`tests/prop_*.rs`): box fitting, laid-out text, the publisher check, reply formats, hostile apps
  and recovery from cut or damaged files. A failing test looks for a small case and prints the
  command that runs it again. The generator, `Tape` in `crates/test-support`, uses the standard
  library alone.

### Changed

- The source is a Cargo workspace of five published crates: `affordance-tok` (the tokenizer),
  `affordance-library` (the TSX library and the default tokenizer's file), `affordance-vm` (the
  engine), `affordance-runtime` (agents and their host) and `affordance`, which holds the command and
  re-exports the public API at the same paths. With
  8 compiler jobs, `cargo build --release` after an edit to one function takes 4.2 to 10.5 s (52.5 to
  66.4 s as one crate), and building the tests with `--profile ci` takes 6.9 to 18.6 s (14.4 to 57.8 s).
- Text is encoded and decoded by `affordance-tok` instead of the `tokenizers` crate, with the same
  token ids. It has its own matcher for Oniguruma's regular expressions, so the C library is gone. Its
  only dependency is `memchr`.
- A build of `affordance` on Linux x86-64 compiles 71 crates from other projects instead of 195. The
  runtime has its own HTTP client on `hyper` and `rustls` in place of `reqwest`, and reads YAML itself
  in place of `serde-saphyr`. The `memmap2`, `sha2`, `include_dir` and `ahash` crates are replaced too.
- Public Rust types that came from a replaced crate are the engine's own. `emit::Encoder.tok` and
  `tok_safe` were a `tokenizers::TokenizerImpl`, and are now a smaller type with the methods for
  encoding, decoding and looking up tokens. `emit::Encoder.special_ac` was an
  `aho_corasick::AhoCorasick`, and the hasher of `value::Map` was `ahash::RandomState`. A Rust program
  that names one of the old types, or calls one of their other methods, has to change.
- Release binaries are built in a new profile, `dist`, which optimizes all crates together. The command
  is 26.9 MB instead of 32.9 MB, and a session of agent turns takes 5% less CPU time. A build with
  `--release` is incremental, for use during development. The same session takes 10% more CPU time in it
  than before, and one render takes 15 to 17% longer.
- The benchmark and survey programs are a package of their own, `affordance-tools`:
  `cargo run --release -p affordance-tools --bin turn_bench` instead of `--example turn_bench`.
  `tools/bench/compare_builds.py` compares the compile times, sizes and speeds of commits.
- All TSX evaluation now compiles to and executes on the register bytecode VM (`crates/vm/src/regvm/`),
  removing the previous AST tree-walking interpreter. Converted Jinja templates run through native
  fast paths (`crates/vm/src/jinja_fast.rs`) and fused dict/namespace register instructions, alongside
  incremental prefix caches for `laidText` and `publisherCheck` and linear `Capture` buffering.
  A 100k-token DeepSeek-V4.1-Flash-1214 turn runs in 7.0 ms (down from 251.8 ms before the
  register VM), and a 200k-token turn runs in 11.4 ms.
- In a program with `"use safe_text"`, a registered model's prompt is its publisher's prompt,
  token for token, and nothing in the conversation can become one of its control tokens (a special
  token, or one shaped like `<think>`, `[INST]`, `<｜User｜>`, `<dsml:`, `<function=`, `/nothink`,
  `]<]minimax[>[`, `**NOW STOP THINKING**`, or `|||PHONE_NUMBER|||`). This holds for all 1,058
  registered models. A format converted from a Jinja template tracks which text came from the
  conversation (`J.data`): messages, call arguments and their keys, tool text, and caller options
  stay data (tool parameter names and schema words stay the app's), and join, slice, split,
  replace, strip, and case keep character origins. Hand-written formats get the registry's
  `bos_token` and the like as tokens.
- Safe text turns off control tokens while keeping ordinary added tokens (words, digits,
  punctuation, whitespace runs such as `\n\n`) as the tokenizer reads them. A vocabulary that
  would otherwise build a control token from text (a BPE merge, a Unigram piece such as EKA-1's
  `<im>`, or an `ignore_merges` whole-word entry such as ERNIE 4.5 VL's `<think>` and Xing 4.0's
  control tokens) removes or down-scores those entries only when a load-time check shows safe text
  would emit them, keeping the `Direct` fast path on models that do not leak.
- A message that spells a media placeholder such as `<|image_pad|>` before a real picture, in a
  safe program, leaves the picture in its place instead of letting the spelled text claim the slot.
  A message with media of two kinds that share a placeholder (K-EXAONE's `</vision>`) places each
  in message order.

### Fixed

- A journal or a store is refused if it is shorter than its last commit, or if its last committed line
  lost its end. Every restore refuses it in the same words, and the file stays as it is. Before, a
  restore could cut that line off or add a line end, and the next restore then reported another size or
  went on without the record.
- In a run directory without `commit.jsonl`, a restore repairs the last line of a journal or a store
  before it records the file's length. Before, a crash soon after could make the next restore refuse
  the file.
- `affordance config` and `affordance run` refuse numbers that no run can work with, and name the range
  a field takes. `workers` is 1 to 1,024 and `input_batch` is 1 to 64. `count` is at most 1,000,000, and
  a deployment has at most that many instances and that many machines with their copies. Before, a
  `count` of 2^32 ran out of memory.
- The time limits of a deployment (`call_timeout_s`, `serve.timeout_s` and a machine's `timeout_s`) are
  whole seconds from 1 to 1,000,000,000. A 0 is refused. Before, a machine's `timeout_s` near 2^63 made
  its calls panic. A model binding's `request_timeout_s` still takes any positive number, whole or not, up
  to about 1.8e19. One that ends after the last moment the system clock can hold, such as 1e19, counts as
  30 years.
- A model binding has at most 65,536 `ranks`.
- An error about a command-line argument or a deployment's field says which one it is and what it takes,
  and leaves out what was given. Before, a typing error in `--set env.TOKEN=...` could print the token.
  An error in the YAML of a file gives the line and the column. Before, it printed the lines around the
  place, with any secret in them.
- A server's answer that an error quotes has the binding's key taken out before it is cut to length.
  Before, the start of a key could stay at the cut, and the error of a server that reports no context
  length could quote a page with the whole key.
- A layout and the publisher check find a tokenizer's added tokens as the tokenizer does. Before, a
  layout missed a token that two pieces of text spell together, and the check missed `<Think>` where the
  tokenizer ignores case.
- In a safe program, a control token whose name a decoder writes with a space has its right place in the
  text. Before, the tokens after it stood one character early.
- A tool call is read when the server left out the token that stopped the reply and the call ends in a
  number, a list or an object. Before, such a call of FunctionGemma was refused.
- A restore refuses a journal or a store with a committed record that was overwritten with spaces or line
  breaks. Before, it went on without the record.
- In a deployment's YAML, `1` and `"1"` are the same key. A key that `<<` brings in no longer replaces
  one that the mapping has under either spelling, and a mapping that writes both is an error.
- A cancelled HTTP request, or one past its deadline, gives its caller nothing more. Before, the caller
  still received what had already arrived.
- A KEY of `--set` has at most 64 names. With 32,768 names, `affordance config` ran out of stack.
- A command-line argument that is not UTF-8 is an error that says which argument it is, with exit
  status 1. Every command panicked on one.
- A proxy's answer to `CONNECT` is judged by the status in its first line. A number in a later line
  could count as the status. An entry of `NO_PROXY` may have an IPv6 address in brackets
  (`[fd00::]/8`), which matched nothing before.
- A media rule that would divide by zero is an error, and one file takes at most 268,435,456 tokens.
- `continue_final_message` is an error when the chat view never reads it. It was ignored.
- `affordance lint` reads each directory once, so symbolic links that form a loop no longer keep it
  running. `render-case`, `check` and `bench` print an error and exit with 1 where they panicked.
- A build of the tests that was stopped (`--profile ci`, which `tools/check-engine.sh` uses) could leave
  functions as they were before an edit in the next build, which reported success. The fault is in the
  link-time optimization of incremental builds, in every Rust version tried (1.89 to 1.99). The profile
  no longer uses it.
- Fixed two unbounded loops and two panics in measured reply-format parsing (`crates/vm/src/reply_pattern.rs`),
  a walk-checkpoint cache drift bug in `crates/vm/src/publisher.rs` when parts are appended after a text part,
  a `laidText` cache alias between `<span label>` and `<aff label>` in `crates/vm/src/turns.rs`, panics on
  non-object `image_url`/`function` fields in `crates/runtime/src/runtime/model/hosted.rs`, and CLI panics on
  missing or invalid JSON in `affordance test` and `affordance check`.
- `replace` with an empty pattern in a converted template inserts at every position, as Python
  does (`"hi"` gave `hxi`, not `xhxix`).
- DeepSeek V3.2's and V4's encoders get a logged call's arguments as the JSON string they read
  (V3.2 raised on the object a log holds; V4 wrote it as one argument named `arguments`), kept
  replies too.
- A message with a picture and a sound, on a model that takes pictures only, lays out the picture
  and writes the sound as `[audio]`; before, the whole message was text and the sound its data.
- Media placeholders in `ChatApp` are matched back to the message and part that emitted them, so
  dropped assistant or tool media never steal a later image slot and reordered turns (Gemma 4)
  bind each image to its own slot.
- `keep_replies` handles formats that place tool results inside the calling assistant turn (such
  as Gemma 4, Nemotron Bolt, and FunctionGemma) without dropping the result or repeating empty
  calls, and keeps generated call tokens verbatim on formats like Llama 3.1 that omit assistant
  content for tool calls.
- A panicking journal commit thread wakes waiting callers and workers with a failure instead of
  hanging, and signals an idle serving host to shut down.
- A panicking worker isolates thread-local console lines, recovers and clears poisoned host locks,
  and evicts failed `chat_render` entries.
- `throw new Error("out of fuel")` is catchable while true render and Promise-job fuel exhaustion
  stays uncatchable, and thrown error messages with stack-shaped lines stay intact.
- A registered model's reply starts inside its thinking exactly when its prompt leaves it open,
  read when the model is called from the format's generation prompt: the span a hand-written
  format wraps it in (`<span label="generation">`, with `think` where its markers cannot say), or
  what a converted format adds when asked for one (nothing added: outside thinking). Before, with
  thinking turned off, Qwen3.5, 3.6 and 4 read the answer as unfinished thinking. The decision is
  journaled with the reply (`in_think`); a reply journaled before reads with the registry's flag,
  as it did then. Converted formats whose generation prompt two renders do not isolate (Sarvam-M,
  ERNIE 4.5 Thinking, Nemotron Nano 9B and 12B v2, A.X-K1, Motif-3) name the text that opens the
  reply's turn in their registry row (`think_after`). The thinking markers are the reply syntax's.
- A template app checks its past replies against one render of the conversation. Each reply
  records the publisher prompt it answered (its length and digest, `publisher` on the protocol
  span, `prompt` in the log), and one pass checks that the publisher writes each reply, and
  everything before it, as it was generated (`publisherReplies`). Before, every reply was checked
  against renders of the conversation's prefixes: a registered model's conversation of 100
  exchanges ran out of steps rendered from scratch; 300 now render. A registered DeepSeek V4.1
  session's turn at 24k tokens went from 68 ms to 8 ms, and the dedicated app's from 4.5 ms to
  2.8 ms (9.1 ms to 5.1 ms at 100k). The replies after the last one that is not written as
  generated are kept, so a fold costs only the replies before it. A reply logged without the
  prompt it answered (before this, or by a client that writes its own log) is written as its
  publisher writes it; `keep_replies` keeps every reply. A
  kept reply's last token is its stop token, and it holds a control token only where its
  publisher writes one (counted in the text as laid out: a clipped box, a picture as one place),
  and no media placeholder. In a `"use safe_text"` program, a reply on a format that gives only
  its text keeps no added token but its stop token. A prompt's digest holds what the model
  reads: its text, its control tokens where they are, each picture's and sound's file and how it
  is laid out (its resolved style, or its laid-out tokens), each box's resolved kind, and the
  window. Content whose results are styled by their place (`result:nth-last`) is read laid out
  whole, as the model reads it.
  The prompt a reply answered is journaled with it (`publisher`).

- 16 registered models whose publisher encodes the prompt in pieces (Qwen4 and its fine-tunes,
  Kimi K3 and K3.1, ERNIE 5.5, Mistral Small 3.2, Magistral) wrote their control tokens as text:
  their formats are now laid out as their elements, and each first prompt is the format's own.
  (With `keep_replies`, which must extend the last prompt, they are laid out as text, as before.)
  A picture on Qwen4 goes where the format writes its placeholder.
- A message holding the private-use characters the chat app marks held content with rendered
  wrong or ran out of steps; the app picks markers the conversation does not hold.
- A past reply cut off inside its thinking is written as its publisher writes it (thinking
  closed), not as the tokens it stopped in; a past reply's empty thinking is given to the format,
  which may print it (Magistral).
- Qwen4 with thinking off writes the closed thinking before a past reply's own tokens.
- ERNIE 5.5 dropped a past reply that was the last message.
- The registered-model chat app keeps its system turn between renders, so its checks of past
  replies are kept between renders too. A running Qwen4 agent ran out of steps at its 60th reply.

- A restored run rebuilds every agent and its children before any agent's outstanding work is
  sent, and starts its clock after that. A message to a child that was not yet back failed, and
  its sender waited for an answer that never came. Other inputs wait until then too, and a run
  cannot end, or finish closing, while it boots.
- A child whose start was committed and whose `instance.json` is then lost fails its restore,
  saying why, instead of starting anew and repeating its calls (roots already did). A child
  replaced by a fresh mount is told apart by its record under `retired/`. A record that names its
  instance but no incarnation is damage too, and a damaged instance's files are left in place.
- A recovery image writes the environ as a placeholder; the restored agent's comes from the
  configuration.
- A hosted stream that ends before its finish reason, or in the middle of an event (inside a
  character or a field's name too), is
  `interrupted` and tried again, as on the native bindings, not `refused`. An error event, or a
  reply carrying an error (a Responses `response.failed`), that says the provider is overloaded or
  failing is `busy` or `server`, with the provider's `retry-after`.
- A 200 response that is not an event stream (an HTML page from a wrong base URL or a login
  portal) is `refused` on every streaming binding. The native bindings took it as a stream that
  ended early and tried again without end.
- `--restore` on an empty directory says there is no run there and leaves it empty. It left a
  lock file that made the next start read the directory as an earlier version's run. A new run
  asks again under its directory's lock whether it is empty, and refuses to run over a run that
  started in between (`RuntimeConfig::new_run`, which `affordance run` sets); a directory holding a
  lock and none of a run's files is empty. `--fresh` moves the run's retired instances with it.
- Agents on one worker map a blob they share once, not once each: a fleet of 1,000 agents
  holding the same texts could reach the kernel's limit on memory maps.
- An unmounted child's store file is closed when it leaves, not when the run ends.
- A command's spilled output, and an agent's store writes, are synced through the descriptor
  that wrote them, so a write error the kernel reports once reaches the commit. A failed store
  write rolls back without syncing, which took an earlier write's error from the commit.
- Cancelling calls at shutdown or unmount runs their cleanups after the lock on live calls is
  released.
- The ERNIE reply parser reports a malformed `<parameter>` as a problem instead of panicking.
- `affordance run`, `serve`, `host` and `test` raise their soft limit on open files toward the
  hard limit, to at most 65,536, on 64-bit Linux and macOS. Each agent keeps about three files
  open; a soft limit of 1,024 stopped a fleet near 350 agents.
- `textContent` decodes token ids next to each other together, so a character split across two
  tokens is not lost.
- `ChatRenderer::json` compares messages as they are printed: with their keys in order, and `0.0`
  apart from `-0.0`. A tool call whose arguments changed only in those ways reused the old prompt.
- A strict restore refuses an ad-hoc `model(<View/>)` call that the app issues again with a changed
  prompt, as it refuses a changed turn; a restore that is not strict reports it in `diverged_at`.
- A full replay that hits a read error in the journal fails the restore. It stopped at that record.
- A commit record of the wrong shape (a missing or unknown field, an entry that is not two numbers,
  a closing record with lines after it) is refused as damage, the last line included. A last line
  that is not JSON is still read as the barrier a crash interrupted.
- A restored run's logical clock continues from the latest of its saved clock and, for each
  committed agent (children too), its journal's last clock or, before its first input, its start.
  A time later than the present is damage and ignored. A root restored before its first input, with
  no saved clock, started the clock at 1970, so its timers never fired.
- A converted template's `dict(pairs)` builds the dict from its key-value pairs (it read the list
  as a mapping), and `dict.from_keys(pairs)` works as it does in Hugging Face's template sandbox.
- A page that prints the time with `formatNow` is rebuilt when the printed text changes, not on
  every input. A page that printed the date was rebuilt for every message an agent received.
- A hosted model's history limit counts each message's tokens once. Every rebuild counted the
  whole conversation again (a reply over 1,000 messages went from about 65 ms to 10 ms).
- `textContent` and `messagesJson` tokenize with the agent's run cache, so a template that
  checks past replies does not tokenize the whole conversation again on every render: a turn of
  one agent on DeepSeek V4.1 went from 17 to 12 ms at 5k tokens and from 31 to 20 ms at 20k.
  Cycles are collected once per input instead of at every render and handler.
- A template app that rewrites past replies (DeepSeek V4.1 drops past thinking) keeps each
  rewritten reply between renders, so its scans redo only what is new: they redid the whole
  conversation on every render. An app with no `<Mount>` is not evaluated just to look for
  children. A fleet of 2,000 agents on DeepSeek V4.1 went from 9.7 to 5.2 CPU ms per turn at
  20k tokens (3.1 renders per turn to 2.1).
- `log.step()` (and so `useLoop` and `useConversation`) writes a model's reply together with
  its tools' results, in the same order as before: the page is no longer rendered between them.
  An app that reads `log.records` while its tools run sees the reply once they finish; `log.call()`
  still writes the reply at once. A fleet of 2,000 agents on DeepSeek V4.1 renders 1.1 times per
  turn instead of 2.1 (4.8 to 3.5 CPU ms per turn at 20k tokens). The fast tokenizer also skips
  its CJK-only split on ASCII text, and each thread uses its own copy of its regexes.
- A model reply with status 200 whose body is only whitespace (a gateway's keep-alive newlines,
  then its upstream dropped) is an interrupted exchange and is tried again; it was refused, so
  the call failed at once. Any other body that is not JSON, such as an HTML page from a wrong base
  URL, is still refused, on hosted and native servers alike.
- Decoding token ids to text uses a table of each token's bytes for tokenizers whose decoder is
  byte-level (DeepSeek, Qwen, GLM, Llama 3, GPT-2), with the same text as the tokenizer library.
  The template check that keeps past replies as generated decodes the conversation on every
  reply: a turn of one agent on DeepSeek V4.1 went from 21.7 to 3.8 ms at 20k tokens, and a fleet
  of 600 agents whose prompts extend the last went from 16.2 to 5.7 CPU ms per turn.
- A tool that stops the agent (`harness.stop`) no longer loses its turn from the log: the jobs
  already queued when the agent stops still run, as a page's script finishes after
  `window.close()`, so the loop writes the reply and the tool's result. Nothing they ask for is
  sent. `log.step` with a bad `order` writes the reply and `not run` results before it throws.
- Each agent keeps its own tool table between renders, compared by its exact JSON text: a schema
  whose keys changed only in order is printed in its new order, and agents with different tools
  on one worker no longer make each other's templates redo their whole history.
- A template's check of past replies is done again when its tools or options change (thinking
  mode, reasoning effort): it kept the answer for the old ones.
- The run cache that `textContent` and `messagesJson` share on a worker keeps at most 64 MiB of
  runs in use, dropping the rest; it grew with every conversation the worker had rendered.
- A panic in one agent's input no longer turns off cycle collection on its worker.
- Two runtimes can no longer own one run directory: a runtime that locked `runtime.lock` just as
  `--fresh` moved it aside locks the new one instead, and `--fresh` holds the lock before it
  reads the directory.
- A blob put by two agents at once is published without replacing a file the first already
  synced, and blob and store files are synced through the descriptors that wrote them, so a
  write error the disk reports once reaches the commit.
- A commit no longer fails the run when a directory it was to sync has been retired since (an
  instance whose start failed), and a run whose start fails stops its commit thread.
- A crash after a parent replaced a child, before the old child's files were set aside, no
  longer restores the old child as the new one: each mount of a key is numbered from the
  parent's journal, and the child's files are restored only for the same mount.
- A root whose start was committed and whose `instance.json` is lost fails its start, saying
  why, when its deployment declares it again. It started anew, issuing its committed calls again.
- `textContent` lays out only the boxes in a conversation and keeps the rest as written (a box is
  encoded on its own in layout): one agent on DeepSeek V4.1 at 100k tokens went from 9.8 to 8.2
  ms per turn.
- A worker no longer waits for a commit's file system sync to save an agent's recovery image
  between inputs: the image is saved after a later input instead.
- A turn started by a timer is measured like any other: it shows in a worker's status and writes
  a `long_input` record when it runs long.
- The bundled GPT-2 tokenizer, which hosted bindings count prompts with, encodes ASCII text on the
  fast path (it fell back to the tokenizer library for everything): laying out a hosted prompt of
  200 messages went from 8.2 to 0.9 ms. Other text still takes the tokenizer's path.
- `formatNow` with a time zone (`%z`, `%Z`, `%+`) is an error an app can catch. It ended the
  worker.
- A commit waits for blob files that a recovery image's save is still syncing, and a failed blob
  sync fails the run instead of passing on a later retry.
- A new instance's first model or machine call waits until its directory is durable.
- A commit record whose write or sync failed is removed from the commit log, so a restore does
  not treat it as committed.
- `affordance run --fresh` refuses a run directory a runtime is still running in.
- A `harness.store.put` made again on restore (its record committed, its result not) returns the
  key it already got instead of writing a second entry: each record names the call that wrote
  it.
- A commit syncs each new instance's directory once.
- A commit of 16 or more files syncs the run's file system at once (`syncfs`) on Linux 5.17+
  with ext4, btrfs or f2fs (`syncfs: false` turns it off), and a new instance's
  `instance.json` is synced by the commit that registers it. With 10,000 instances on a disk
  whose flushes take 35 ms, start-up went from 57 s to 3 s and the run from 490 s to 160 s.
- An instance whose start no commit recorded starts anew on restore instead of being restored
  from files that may never have reached the disk.
- A remount right after the remounted tree started children no longer fails the run with "No
  such file or directory": the old tree's files are committed before they move.

## 0.2.0 (beta)

A run is now controlled the way a browser's embedder controls a page, and its files are laid out
by id. Runs written by 0.1 are refused, with what to do (finish them with 0.1, or start over with
`--fresh`). Deployments, apps that use `harness.agent`, and `command` machines need the changes
listed under "Changed".

### Added

- `Control` (`Runtime::control()` in Rust): post an event to an instance, close the run with a
  time limit for running calls, read its status, and change a model binding's limit. A posted
  event is answered once it is committed, and one posted again with the same `key` is delivered
  once. The same protocol runs over stdio (`affordance host`) and over a Unix socket
  (`affordance run --control PATH`). SIGINT and SIGTERM close a run; a second signal closes it at
  once.
- `subscribe {streams: ["status"]}` on the control protocol pushes the run's status each time it
  changes.
- `dispatch(output, {calls: [i]})` runs only the tool calls an app picks, each once. The library's
  loops run a reply's calls one after another by default; `{order: "parallel"}` and
  `{stop_on_error: true}` change that.
- `run.json` records which version of Affordance wrote a run directory. A run of another version
  is refused before anything in it is read, and `--fresh` moves the whole directory under
  `retired/`.

### Changed

- `--resume` is `--restore`.
- A deployment lists its instances as `instances: [{id, app?, count?, ...}]`. An entry with
  `count: N` is N copies.
- Each instance's files are in `instances/<UUIDv7>/`, named by an id the runtime assigns: an
  instance's name never becomes a path. `per_instance` machine places are named by that id.
- The core says instance: `harness.instance` (was `harness.agent`), `InstanceSpec`,
  `add_instance`, `instance.json`, and the status and report keys `instances` and `per_instance`.
- A `command` machine receives `{client: {id, name}, call, env, args}` (was `{agent, task, env,
  args}`). A call sent again after a restore carries the same `client.id` and `call`, so a
  machine doing something that cannot be undone can recognise a repeat. In Rust,
  `CallContext.client` and `CallContext.call`; model captures and hosted session ids say `client`.
- `input_batch` groups journal writes only: each event in a batch takes its own turn.
- The clock stands still while a run closes and while its instances restore, so a timer neither
  fires nor loses time then.

### Removed

- The file-based control: `control/pause.json`, the inbox and receipt files, `model_inflight`,
  `observed.json` and the root `checkpoint.json`. Use the control protocol instead.

### Fixed

- DeepSeek V4.1 without tools kept a past reply's thinking, which its official template drops.
- Eight models sent no pictures at all. A picture rule that fails is now a render error.
- One malformed tool call no longer fails the good calls to the same tool in a reply.
- A restored instance keeps its own secret. A journal missing committed inputs fails its restore
  instead of replaying a shorter history.
- Hosted model bindings report an unreachable server and a cancelled call as the native ones do.
- ssh machines put `--` before the host, and an instance's environment reaches ssh and docker
  machines on standard input, not the command line. Snapshots hide secret values, and an app
  cannot forge fields of the host protocol.
- A streamed reply no longer holds a model thread while a slow reader catches up, and the native
  bindings stream too.

## 0.1.0 (beta)

The first public release.

- A TSX view language, interpreted in Rust, that renders state into exact token ids with
  layout under a token budget (token style sheets).
- Prompt formats for 740 models (57 written by hand, 135 more that use one of those formats
  unchanged, and 548 converted from the publisher's chat template), matching the official templates'
  token ids on the conformance corpus
  (`affordance check`). `tools/add_model.py` adds a model.
- Pictures and sound sized in tokens by the style sheet (`img { max-tokens: 256tok; }`), sent
  at the size laid out; a video shown as sized frames ([docs/MEDIA.md](docs/MEDIA.md)).
- An agent runtime: an event loop per instance, model bindings (SGLang, OpenAI-compatible
  completions and chat, Anthropic Messages, OpenAI Responses), machines (local, SSH, Docker),
  timers, messages, child instances, journals with deterministic replay, and recovery images.
- One command, `affordance`: `run` a deployment (`affordance.yaml`, found from the current
  directory upward, layered with `affordance.local.yaml`, `-f` files, `--set` and `${VAR}`),
  `config`, `init`, `render`, `test`, `lint` and `check`. The TSX library is bundled
  (`@affordance/...` imports).
- `affordance serve`: an app behind HTTP. Requests arrive as `request` events, answers go to the
  machine `client` (whole or streamed). `views/lib/openai_server.tsx` builds an
  OpenAI-compatible endpoint on it; `views/demo/memory_server` is a chat model with a memory
  longer than its context, for any OpenAI client.
- `AbortController` and `AbortSignal`: `model()`, machine calls and `fetch` take `{signal}`. An
  aborted model call resolves with what it generated (journaled, so the log keeps the partial
  reply); a machine call or `fetch` rejects with `AbortError`.
- The chat library for frontends (`views/lib/frontend.tsx`) reports each model reply, takes a
  `before` step (where an app folds its context), and lets an embedder replace the conversation
  (`reset`, `continue`); `useLog` gains `reset(records)`. With these, pi runs with Affordance as
  its agent core: pi's loop is an Affordance app, and pi's interface is unchanged.
- `views/lib/model_layer.tsx`: Affordance as another harness's model layer. The harness sends each
  model call (system prompt, messages, tools) and gets the parsed reply back, streamed; its loop,
  tools and sessions stay its own.
- `affordance host`: a deployment driven by a frontend over stdio (JSON lines in and out: prompts,
  aborts and answers; reply deltas, command output, trace records and questions on the machine
  `ui`). `views/lib/frontend.tsx` is its chat loop, and `views/demo/host` a coding chat that asks
  before each command.
- `views/tools/files.tsx`: `read`, `write` and `edit` tools over a machine's shell (library TSX).
- Editor types: `affordance init` writes `affordance.d.ts` and `tsconfig.json`.
- `useLoop` ends on a reply with no tool call, with the reply as the instance's answer; before,
  it asked again with the same page until the turn limit. `idle(out)` lets an app go on.
- `affordance run` exits with a failure when an app stops on an error (`loop_error`).
- `affordance test` runs the app `affordance init` writes (`"template": "messages"` in the
  scenario), and refuses a scenario with no `steps`.
- A model binding's `retry`: one policy for what happens after a model call fails
  (`{for_s, wait_s, on, refused}`; 300 s under the command, `forever` for a fleet). A call can
  state its own: `model(view, {retry: ...})`. Model clients make one attempt and name the kind of
  failure; every further attempt is journaled and traced. The command prints a
  failing model call, and a reply whose tool call the server left as text, on stderr.
- `Date.now()` (the journal's clock) and `console.log` and friends (the instance's trace, never
  journaled); a missing browser global names what to use instead.
- Streaming to live views: `RuntimeConfig.observer` sees native ids, hosted text and reasoning
  (chat, Anthropic Messages and Responses now stream over server-sent events), and a command's
  output as it is written.
