# Architecture

Affordance has one engine, implemented in Rust. Applications and reusable application policies
are written in the TSX subset described in [LANGUAGE.md](../spec/LANGUAGE.md).
[CONTRACTS.md](../spec/CONTRACTS.md) maps the public boundaries and their guarantees.
File modules isolate declarations and share values only through explicit imports/exports;
functions and closures retain their defining scope during calls and replay. Runtime source
loading (`loadModule` from `affordance:compiler`) uses those same owned lexical environments
and the same executor; apps supply dependency namespaces and own revision selection.

The renderer loads an app and its imports, compiles them to register bytecode
(`crates/vm/src/regvm/`), evaluates the app against state, lays out its token fragments, and returns
exact token IDs plus the actions still visible in the final layout. Adapters project those actions
into each model's protocol. Cropping never leaves an invisible action callable by the model.

An instance's state machine takes one input and returns commands. The host runs model requests,
machine calls, timers, and message delivery, then feeds their results back as journaled inputs.
Each instance owns its state and children. The host owns external I/O, permissions, and durable
storage. Replaying the journal reconstructs the instance. Eligible idle or step-boundary data states
can restore from a verified checkpoint plus newer journal inputs, and instances may run in `full`,
`compact` (rolling generational compaction with online blob garbage collection), or `ephemeral`
(in-memory) persistence modes.

Conversation logs, folding, agent loops, and task-specific tools are TSX library or app code.
The core provides the operations these policies need; it does not choose a task or training
algorithm. Model servers and command executors are external bindings.

`crates/runtime/src/connectors/` supplies host integrations through the existing executor interface.
The HTTP connector understands HTTP requests and responses; the MCP implementation is a TSX library
over global Fetch (`views/lib/mcp.tsx`). The embedded standard library (`crates/vm/src/web.tsx`)
provides Fetch, Headers and buffered Response behavior over the same executor boundary, without MCP
in the engine. Apps choose which discovered tools become affordances. See
`docs/HTTP_AND_MCP.md` for deployment and replay behavior.

## The crates

The repository is one Cargo workspace with five published crates. An edit compiles the crate it is in
and the crates that use it, directly or through another one.

| Crate | Directory | Uses | What it holds |
|---|---|---|---|
| `affordance-tok` | `crates/tok/` | none | The tokenizer. It reads a `tokenizer.json`, then encodes text and decodes tokens as the `tokenizers` crate does. |
| `affordance-library` | `crates/library/` | none | The TSX library (`views/`) and the default tokenizer's file, as data |
| `affordance-vm` | `crates/vm/` | `affordance-tok`, `affordance-library` | The engine: language, layout and reply parsing. It does no I/O beyond loading an app's files. |
| `affordance-runtime` | `crates/runtime/` | `affordance-vm`, `affordance-library` | Instances, the host that runs them, model and machine bindings, journals and recovery, connectors, and scenario tests |
| `affordance` | the root | `affordance-runtime`, `affordance-vm`, `affordance-library` | The public API, re-exported from the crates above, and the `affordance` command |

`affordance-tok` is written in Rust and calls no C code. Its only dependency is `memchr`, a crate that
searches for bytes. Many tokenizers split text with regular expressions in the syntax of Oniguruma, a
C library. The crate has its own matcher for them, in `crates/tok/src/onig/`.

Programs that embed Affordance depend on `affordance`, whose paths (`affordance::View`,
`affordance::runtime::Runtime`) are the supported ones. The other four crates are published because
a registry package can only name other registry packages, and their own paths may change in any
release. What the runtime needs of the engine beyond the public API is in `affordance_vm::internal`,
which is hidden from the documentation.

Two more crates are never published. `crates/test-support/` holds what the tests share, including the
generator of input for the property tests. `tools/` holds the benchmarks and the programs that
measure models.

## Repository boundary

The public framework consists of the crates above, reusable `views/`, the language/runtime
specifications, API guides, regression tests, and small examples. The one installed binary is
`affordance`.

Python in `ref/`, `bench/`, and test support is development tooling. It supplies independent
reference outputs and tests interoperability; no Python process is required to use the Rust
renderer or generic runtime. Examples that expose a Python tool do so explicitly through a
machine binding, as an application choice. Their executable helpers live in
`tools/examples/` in the development checkout and are excluded from the runtime package.

Training, game emulation, evaluation controllers and experimental model runners are a separate
project, `affordance-research`. Its results do not define the framework's behavior or install
dependencies.

A small Courier app remains as an example of state, layouts, and actions. Its training code,
model weights, datasets, and game-specific executables belong to the research project.

## Release boundary

Each published crate's `Cargo.toml` lists the files in its source package. Development caches and
run output are ignored. A release must pass the validation in `docs/DEVELOPING.md`; publication
also requires project license and release metadata to be chosen by the project owner.
