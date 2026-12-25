//! TSX runtime interpreter: state (JSON) + view program -> token stream via `regvm`.

use crate::ast::*;
#[path = "compiler.rs"]
pub(crate) mod compiler;
#[path = "document.rs"]
pub(crate) mod document;
use crate::emit::{Item, Out, SpanKind, SpanSpec};
use crate::modules::Binding;
use crate::value::*;
use document::{Path, Siblings};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

pub type RResult<T> = Result<T, String>;
/// Private unwind used only by resumable action dispatch.
/// Turn maps a template was handed, by address: the log record index and kind each came from.
type TurnOrigins = std::collections::HashMap<usize, (usize, Rc<str>), crate::hash::RandomState>;

pub const SUSPEND: &str = "\u{0}suspend";

/// A module constant: its binding, its initializer, and the initializer's code once a render needed it.
pub struct Constant {
    pub binding: Binding,
    pub init: Expr,
    code: std::cell::OnceCell<Result<Rc<crate::regvm::Chunk>, String>>,
}

impl std::fmt::Debug for Constant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Constant")
            .field("binding", &self.binding)
            .field("init", &self.init)
            .finish()
    }
}

impl Constant {
    pub(crate) fn new(binding: Binding, init: Expr) -> Self {
        Self {
            binding,
            init,
            code: Default::default(),
        }
    }
    fn code(&self) -> Result<Rc<crate::regvm::Chunk>, String> {
        self.code
            .get_or_init(|| crate::regvm::compile_expr(&self.init, true))
            .clone()
    }
}

pub struct Program {
    pub funcs: HashMap<Binding, Rc<Func>>,
    pub consts: Vec<Constant>,
    pub entry: Sym,
    pub root: Sym,
    pub modules: HashMap<Sym, crate::modules::Scope>,
    /// Shadowable platform globals, pointing into the isolated standard-library module.
    pub globals: HashMap<Sym, Binding>,
    pub pragmas: Vec<String>,
    /// Token style sheet rules from imported `.tss` files.
    pub styles: Vec<crate::style::Rule>,
    /// Where modules may come from (canonical directories): the app's own and the library's.
    /// Empty: anywhere (a trusted author's tool or test). See `View::load_within`.
    pub roots: Vec<std::path::PathBuf>,
    /// The deployment's model templates: what `affordance:model` is made from.
    pub templates: Vec<String>,
    /// Its modules as a run finds them, once a run needed them.
    pub(crate) start: std::cell::OnceCell<crate::modules::Start>,
}

impl Program {
    pub(crate) fn start(&self) -> &crate::modules::Start {
        self.start.get_or_init(|| crate::modules::Start::of(self))
    }
}

enum Call {
    Normal,
    Body(Option<Rc<crate::effects::Promise>>),
}

/// The steps one render or handler run may take: a runaway view is an error, never a hung worker
/// that hosts other instances. A loop iteration or a function call is one step, and a component
/// element is five: its call and `COMPONENT_STEPS`. What a value or a fragment comes to is bounded
/// apart from the steps that made it (`value::MAX_TREE_VALUES`, `emit::MAX_CONTENT`).
pub const FUEL: u64 = 10_000_000;

/// The steps a component element takes besides the call it makes: its styles, its place among its
/// siblings and what it lays out take about as long as this many calls.
pub(crate) const COMPONENT_STEPS: u64 = 4;

thread_local! {
    static COLLECT_AT_INPUT_END: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` (an instance's input) with cycle collection deferred to its end: the renders and
/// handlers it runs would each walk the same structures again.
/// The flag is put back however `f` ends: a panic the host contains must not leave the worker's
/// thread with collection deferred for good.
pub fn collect_at_input_end<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            COLLECT_AT_INPUT_END.with(|c| c.set(self.0));
        }
    }
    let was = COLLECT_AT_INPUT_END.with(|c| c.replace(true));
    let restore = Restore(was);
    let out = f();
    drop(restore);
    if !was {
        crate::value::sweep();
    }
    out
}

/// Whether app code may call `__testPanic(message)` (`define_test_panic`).
static TEST_PANIC: AtomicBool = AtomicBool::new(false);

/// Define `__testPanic(message)` for app code in this process: a fault inside the interpreter, for
/// the runtime's tests that an agent's panic is its own. Nothing else defines it.
pub fn define_test_panic() {
    TEST_PANIC.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod collect_tests {
    /// A panic inside an input (the host catches it and the worker goes on) does not leave
    /// collection deferred on the thread.
    #[test]
    fn a_panic_in_an_input_does_not_leave_collection_deferred() {
        let r = std::panic::catch_unwind(|| super::collect_at_input_end(|| panic!("an input panicked")));
        assert!(r.is_err());
        assert!(!super::COLLECT_AT_INPUT_END.with(|c| c.get()));
    }
}

/// One TSX function's profile (`profile_start` / `profile_take`).
#[derive(Default, Clone, Debug, PartialEq)]
pub struct FunctionProfile {
    /// Calls (a component's are its renders).
    pub calls: u64,
    /// Time in it and what it called, in nanoseconds.
    pub inclusive_ns: u64,
    /// Time in its own code, not counting the TSX functions it called.
    pub self_ns: u64,
    /// Renders of a component whose props were the same (each prop `Object.is` the last render's
    /// at the same place in the document) as its previous render there: what `React.memo` would
    /// skip.
    pub same_props: u64,
}

thread_local! {
    /// A per-function profile of TSX on this thread, by function name.
    static PROFILE: std::cell::RefCell<Option<HashMap<String, FunctionProfile>>> = const { std::cell::RefCell::new(None) };
    /// While profiling: the time each open call has spent in the calls it made.
    static PROFILE_CHILDREN: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
    /// While profiling: each component's last props, by the instance rendering it and its place
    /// in that instance's document (a worker interleaves many instances' renders).
    static PROFILE_PROPS: std::cell::RefCell<HashMap<(Rc<str>, String, String), Value>> = std::cell::RefCell::new(HashMap::new());
    /// The instance whose input this thread is running (`profile_owner`).
    static PROFILE_OWNER: std::cell::RefCell<Rc<str>> = std::cell::RefCell::new(Rc::from(""));
}

/// Name the instance whose input runs on this thread now, for the profile's same-props count.
pub fn profile_owner(id: &str) {
    if profiling() {
        PROFILE_OWNER.with(|o| *o.borrow_mut() = Rc::from(id));
    }
}

/// Start profiling named TSX functions on this thread.
pub(crate) fn profile_start() {
    PROFILE.with(|p| *p.borrow_mut() = Some(HashMap::new()));
    PROFILE_CHILDREN.with(|c| c.borrow_mut().clear());
    PROFILE_PROPS.with(|c| c.borrow_mut().clear());
}

/// Stop profiling: each function's profile, the most self time first.
pub(crate) fn profile_take() -> Vec<(String, FunctionProfile)> {
    let m = PROFILE.with(|p| p.borrow_mut().take()).unwrap_or_default();
    PROFILE_PROPS.with(|c| c.borrow_mut().clear());
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.self_ns.cmp(&a.1.self_ns));
    v
}

fn profiling() -> bool {
    PROFILE.with(|p| p.borrow().is_some())
}

pub(crate) fn profiling_active() -> bool {
    profiling()
}

pub(crate) fn profile_push_frame() {
    PROFILE_CHILDREN.with(|c| c.borrow_mut().push(0));
}

pub(crate) fn profile_pop_frame(name: &str, ns: u64) {
    let children = PROFILE_CHILDREN.with(|c| {
        let mut c = c.borrow_mut();
        let mine = c.pop().unwrap_or(0);
        if let Some(parent) = c.last_mut() {
            *parent += ns;
        }
        mine
    });
    PROFILE.with(|p| {
        if let Some(m) = p.borrow_mut().as_mut() {
            let e = m.entry(name.to_string()).or_default();
            e.calls += 1;
            e.inclusive_ns += ns;
            e.self_ns += ns.saturating_sub(children);
        }
    });
}

/// A component rendered at `place` with `props`: counted as a repeat if every prop is the same
/// value as at its last render there.
fn profile_props(name: &str, place: String, props: &Value) {
    let same = PROFILE_PROPS.with(|c| {
        let mut c = c.borrow_mut();
        let key = (PROFILE_OWNER.with(|o| o.borrow().clone()), name.to_string(), place);
        let same = match (c.get(&key), props) {
            (Some(Value::Map(old)), Value::Map(new)) => {
                let (old, new) = (old.read(), new.read());
                old.len() == new.len()
                    && old
                        .iter()
                        .all(|(k, v)| new.get(k).is_some_and(|w| crate::jsvalue::same_value(v, w)))
            }
            _ => false,
        };
        c.insert(key, props.clone());
        same
    });
    if same {
        PROFILE.with(|p| {
            if let Some(m) = p.borrow_mut().as_mut() {
                m.entry(name.to_string()).or_default().same_props += 1;
            }
        });
    }
}

/// See `Interp::snapshot`.
#[derive(Clone)]
pub struct Snapshot {
    globals: Rc<Map>,
    specials: Rc<Map>,
    consts: Map,
    now: chrono::NaiveDateTime,
    path: Path,
    handlers: Vec<Value>,
    ui_seen: Map,
    consts_ready: bool,
    instances: crate::modules::Instances,
    scope: Rc<crate::modules::Instance>,
    turn_origins: Rc<TurnOrigins>,
    jinja: Option<Rc<crate::jinja_fast::JinjaClasses>>,
}

impl Snapshot {
    pub(crate) fn contains_hook(&self, key: &str) -> bool {
        self.ui_seen.contains_key(key)
    }
    pub(crate) fn with_context(&self, harness: Value, now: chrono::NaiveDateTime) -> Self {
        let mut snapshot = self.clone();
        // A reused render's captures must still alias unchanged context fields. Replacing an
        // equal model/roles object would break `captured === harness.model/machines` in handlers.
        let harness = match (self.consts.get("harness"), &harness) {
            (Some(Value::Map(old)), Value::Map(new)) => {
                if old
                    .read()
                    .iter()
                    .all(|(key, value)| new.read().get(key).is_some_and(|v| value.to_wire() == v.to_wire()))
                    && old.read().len() == new.read().len()
                {
                    Value::Map(old.clone())
                } else {
                    let values = new
                        .read()
                        .iter()
                        .map(|(key, value)| {
                            let old_value = old.read().get(key).filter(|v| v.to_wire() == value.to_wire()).cloned();
                            (key.clone(), old_value.unwrap_or_else(|| value.clone()))
                        })
                        .collect();
                    let value = Value::map(values);
                    crate::value::freeze(&value);
                    value
                }
            }
            _ => harness,
        };
        snapshot.consts.insert("harness".into(), harness);
        snapshot.now = now;
        snapshot
    }
}

#[derive(Clone)]
pub struct Interp<'p> {
    /// Contiguous register file for `regvm` (a finished run's, reused: `regvm::room`).
    pub(crate) reg_stack: Vec<Value>,
    /// Where the registers in use end while the instruction loop is in other code: a run that
    /// starts there takes the ones above, all of them `undefined`.
    pub(crate) reg_top: usize,
    /// Reusable `Vec<VmFrame>` pool for re-entrant `regvm` calls.
    pub(crate) vm_frame_pool: crate::regvm::VmFramePool,
    /// Per-run frozen module lookup cache `(module_id, sym) -> Value` for `regvm`.
    pub(crate) mod_cache: crate::hash::HashMap<(u64, Sym), Value>,
    /// Per-run frozen module property cache `(module_id, mod_sym, prop_sym) -> (recv, prop)`.
    pub(crate) mod_prop_cache: crate::hash::HashMap<(u64, Sym, Sym), (Value, Value)>,
    /// Per-run dense per-chunk inline caches for `regvm`.
    pub(crate) ic_store: crate::regvm::IcStore,
    pub(crate) realm: Option<crate::microtasks::Realm>,
    pub(crate) task: u64,
    pub(crate) services: Option<(i64, u64)>,
    /// This run's view of the instance's abort signals (the instance's own, in a handler step).
    pub(crate) signals: crate::effects::Signals,
    pub(crate) prog: &'p Program,
    instances: crate::modules::Instances,
    pub(crate) scope: Rc<crate::modules::Instance>,
    /// Steps taken by this run (`FUEL` bounds them).
    pub(crate) steps: u64,
    pub(crate) initializing: usize,
    globals: Rc<Map>,
    specials: Rc<Map>,
    consts: Map,
    pub now: chrono::NaiveDateTime,
    pub(crate) depth: usize,
    // ---- useState / actions ----
    /// The elements being built, outermost first, for descendant selectors; kept only when a
    /// sheet has one (`descendants`).
    pub(crate) ancestry: Vec<(Sym, Rc<Vec<(Sym, Value)>>)>,
    descendants: bool,
    /// Structural element path for local hook/viewport state (keyed or positional).
    path: Path,
    /// Per element scope: sibling tag counts/keys, with rollback for abandoned construction.
    sibling_counts: Vec<Siblings>,
    /// Those of elements that are done, emptied: the next elements use their room.
    spare_siblings: Vec<Siblings>,
    /// Per path level: hooks used so far in this component call.
    hook_counts: Vec<usize>,
    /// Handlers of on* props, in render order; affordance spans carry their index.
    pub handlers: Vec<Value>,
    /// true while an action handler runs: setters write here instead of failing.
    pub acting: bool,
    pub ui_updates: Map,
    /// An agent's live hook state, shared by its tasks: a setter writes here once,
    /// and components evaluated in a task read it. `None` outside an agent (the overlay above).
    pub live_ui: Option<Rc<std::cell::RefCell<Map>>>,
    /// `useEffect(setup, deps)` calls of this render: (identity, deps, setup), in tree order.
    pub effect_decls: Vec<(String, Value, Value)>,
    /// `useEvent(name, listener)` calls of this render, in order: laid out as zero-token
    /// listener spans after the root (`<aff event=name onCallback>`'s).
    event_decls: Vec<(String, Value)>,
    callback_decls: Vec<Rc<SpanSpec>>,
    /// Per component call being evaluated (the first entry: the root), the screen actions its
    /// `templateInput` calls consumed. The element lays out those its output does not carry.
    template_actions: Vec<Vec<crate::emit::Span>>,
    pub(crate) mount_decls: Vec<serde_json::Value>,
    /// The value each hook had in the last render (the setter's "current" value).
    ui_seen: Map,
    pub effects: Option<crate::effects::Effects>,
    consts_ready: bool,
    pub(crate) encoder: Option<&'p crate::emit::Encoder>,
    pub(crate) window: Option<crate::emit::Window>,
    projection_cache: Option<(&'p std::cell::RefCell<crate::emit::RunCache>, bool)>,
    /// What this agent's renders read last (`RunCache::reads`).
    reads: Option<Rc<std::cell::RefCell<crate::emit::LastReads>>>,
    /// How many spans of actions this render has opened (`action_span`).
    action_spans: usize,
    /// `LastReads::labels` of a render outside an agent.
    label_spans: Vec<Rc<SpanSpec>>,
    /// Line of the statement running now (TSX), for error locations.
    pub(crate) line: u32,
    /// Turn maps handed to a template by `templateInput`, with the log record each came from.
    pub(crate) turn_origins: Rc<TurnOrigins>,
    /// The pending thrown value, restored when an await observes a rejected promise.
    pub(crate) thrown: Option<Value>,
    /// The error text the last `throw` raised (a `catch` of that error binds `thrown`).
    pub(crate) thrown_text: String,
    /// True once step fuel is exhausted in this render/handler; uncatchable by `try/catch`.
    pub(crate) out_of_fuel: bool,
    /// `memoScan`'s store (an agent's renders), and this render's count of calls per scan site.
    memo: Option<Rc<std::cell::RefCell<crate::memo::MemoStore>>>,
    /// Classes and fallback helpers registered by `views/common/jinja.tsx`.
    pub(crate) jinja: Option<Rc<crate::jinja_fast::JinjaClasses>>,
    /// The agent's last tool table (`RunCache::tools`), bound with its memo store.
    tools: Option<crate::adapter::KeptTools>,
    memo_counts: crate::hash::HashMap<(usize, String), usize>,
    /// This run's id (see `VarCell`): closures share the variables they capture within a run.
    pub(crate) run: u64,
    /// The arrays and objects `JSON.stringify` is inside (a value that contains itself throws).
    pub(crate) json_path: Vec<usize>,
    /// The receiver of the call about to be made (`o.f()`, `f.call(t)`): the next function
    /// called takes it as `this`.
    pending_this: Option<Value>,
    /// The class of the method about to be called (its `super`).
    pending_super: Option<Rc<crate::value::Class>>,
}

/// A fresh run id.
fn next_run() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A declared `let`/`const` before its declaration runs (the temporal dead zone): reading it is
/// a ReferenceError. Only ever a variable's value, never an expression's.
pub(crate) fn uninitialized() -> Value {
    thread_local! { static TDZ: Value = Value::Setter(Rc::from("\u{0}uninitialized")) }
    TDZ.with(|v| v.clone())
}

pub(crate) fn is_uninitialized(v: &Value) -> bool {
    matches!(v, Value::Setter(k) if &**k == "\u{0}uninitialized")
}

fn tdz_error<T>(name: &str) -> RResult<T> {
    err(format!("ReferenceError: Cannot access '{name}' before initialization"))
}

impl Interp<'_> {
    /// The string a fragment stands for: text as is, tokens as their token text.
    fn frag_text(&self, f: &[Item]) -> RResult<String> {
        let mut out = crate::jsvalue::StrBuf::default();
        for it in f {
            match it {
                Item::Text(t) => out.append(t)?,
                Item::Tok(id) => {
                    if let Some((k, _)) = self
                        .specials
                        .iter()
                        .find(|(_, v)| matches!(v, Value::Int(i) if *i == *id as i64))
                    {
                        out.append(k)?;
                    }
                }
                Item::Tokens(..) => {
                    return err("laid-out app trees cannot be converted to strings; emit app.tree as a child");
                }
                Item::Turns(..) => {
                    return err("turn plans cannot be converted to strings; consume them in a template app");
                }
                _ => {}
            }
        }
        Ok(out.into_string())
    }
}

fn has_tokens(l: &[Value]) -> bool {
    l.iter().any(|v| matches!(v, Value::Token(..) | Value::Frag(_)))
}

/// join over items that hold tokens: the result is a token fragment, built with `+`.
fn join_tokens(l: &[Value], sep: &Value) -> RResult<Value> {
    let mut acc = Value::str("");
    for (i, v) in l.iter().enumerate() {
        if i > 0 {
            acc = binop(BinOp::Add, &acc, sep)?;
        }
        acc = binop(BinOp::Add, &acc, v)?;
    }
    Ok(acc)
}

fn err<T>(m: impl Into<String>) -> RResult<T> {
    Err(m.into())
}

impl<'p> Interp<'p> {
    /// Whether the program has `"use safe_text"` (dynamic text never becomes a control token).
    fn safe_text(&self) -> bool {
        self.prog.pragmas.iter().any(|p| p == "safe_text")
    }

    /// What `src/publisher.rs` hashes a prompt with: the tokenizer, safe text, the layout window
    /// and the program's media rules.
    fn publisher_cx<'e>(&'e self, enc: &'e crate::emit::Encoder) -> crate::publisher::Cx<'e> {
        crate::publisher::Cx::new(
            enc,
            self.safe_text(),
            self.window.map(crate::emit::Window::tokens),
            &self.prog.styles,
            &self.ancestry,
        )
    }

    fn finish_document_jobs(&self) -> RResult<()> {
        if self.acting || crate::microtasks::current().is_some() {
            return Ok(());
        }
        if let Some(realm) = &self.realm {
            while realm.borrow_mut().next_task().is_some() {
                crate::microtasks::Queue::native(realm, self.task)?;
            }
        }
        Ok(())
    }
    /// Action forks share immutable values from one render, but keep each
    /// independent state's setter writes and interpreter stacks separate.
    pub fn fork_for_action(&self) -> Self {
        self.clone().into_action()
    }

    /// Itself as the interpreter of one action.
    pub(crate) fn into_action(mut self) -> Self {
        self.acting = true;
        self.ui_updates = Map::default();
        self.run = next_run();
        self.reads = None;
        self
    }

    pub fn new(prog: &'p Program, globals: Rc<Map>, specials: Rc<Map>, now: chrono::NaiveDateTime) -> RResult<Self> {
        // A new run: free the cycles earlier runs left. Inside an instance's input that is done
        // once, when the input ends (`collect_at_input_end`), not by every render and handler.
        if !COLLECT_AT_INPUT_END.with(|c| c.get()) {
            crate::value::sweep();
        }
        let (reg_stack, vm_frame_pool) = crate::regvm::room();
        Ok(Interp {
            prog,
            reg_stack,
            reg_top: 0,
            vm_frame_pool,
            mod_cache: crate::hash::HashMap::default(),
            mod_prop_cache: crate::hash::HashMap::default(),
            ic_store: crate::regvm::IcStore::default(),
            realm: crate::microtasks::current(),
            task: if crate::microtasks::current().is_some() {
                crate::microtasks::DOCUMENT
            } else {
                0
            },
            services: None,
            signals: Default::default(),
            globals,
            specials,
            consts: Map::default(),
            now,
            steps: 0,
            initializing: 0,
            depth: 0,
            ancestry: vec![],
            descendants: prog.styles.iter().any(|r| !r.sel.ancestors.is_empty()),
            path: Path::default(),
            sibling_counts: vec![Siblings::default()],
            spare_siblings: vec![],
            hook_counts: vec![0],
            handlers: vec![],
            acting: false,
            ui_updates: Map::default(),
            live_ui: None,
            effect_decls: vec![],
            event_decls: vec![],
            callback_decls: vec![],
            template_actions: vec![vec![]],
            mount_decls: vec![],
            ui_seen: Map::default(),
            effects: None,
            consts_ready: false,
            instances: Default::default(),
            scope: crate::modules::Instance::none(),
            encoder: None,
            window: None,
            projection_cache: None,
            reads: None,
            action_spans: 0,
            label_spans: vec![],
            line: 0,
            turn_origins: Rc::default(),
            thrown: None,
            thrown_text: String::new(),
            out_of_fuel: false,
            json_path: vec![],
            pending_this: None,
            pending_super: None,
            memo: None,
            jinja: None,
            tools: None,
            memo_counts: Default::default(),
            run: next_run(),
        })
    }

    /// What a handler needs from the render that defined it (the state, consts, the hooks' values
    /// and the handlers), without the interpreter's borrows: an agent keeps it, and runs that
    /// render's handlers later without rendering again (`from_snapshot`).
    /// A snapshot is kept past this run (a render kept for dispatch, its handlers, its effects):
    /// what it holds is frozen first.
    pub fn snapshot(&self) -> RResult<Snapshot> {
        self.finish_document_jobs()?;
        for v in self
            .handlers
            .iter()
            .chain(self.consts.values())
            .chain(self.ui_seen.values())
        {
            crate::value::freeze(v)
        }
        for (_, deps, setup) in &self.effect_decls {
            crate::value::freeze(deps);
            crate::value::freeze(setup)
        }
        Ok(Snapshot {
            globals: self.globals.clone(),
            specials: self.specials.clone(),
            consts: self.consts.clone(),
            now: self.now,
            path: self.path.clone(),
            handlers: self.handlers.clone(),
            ui_seen: self.ui_seen.clone(),
            consts_ready: self.consts_ready,
            instances: self.instances.clone(),
            scope: self.scope.clone(),
            turn_origins: self.turn_origins.clone(),
            jinja: self.jinja.clone(),
        })
    }

    /// An interpreter as it was at the end of a render (`snapshot`), ready to run its handlers.
    pub fn from_snapshot(prog: &'p Program, s: &Snapshot) -> Self {
        let mut it =
            Interp::new(prog, s.globals.clone(), s.specials.clone(), s.now).expect("Interp::new does not fail");
        it.consts = s.consts.clone();
        it.path = s.path.clone();
        it.handlers = s.handlers.clone();
        it.ui_seen = s.ui_seen.clone();
        it.consts_ready = s.consts_ready;
        it.instances = s.instances.clone();
        it.scope = s.scope.clone();
        it.turn_origins = s.turn_origins.clone();
        it.jinja = s.jinja.clone();
        it
    }

    /// Window drivers have separate local hook state while sharing explicit app fields.
    pub fn bind_hook_namespace(&mut self, name: &str) {
        self.path.push(format_args!("{name}"));
    }

    /// Define a program-wide constant (e.g. the `tok` namespace of the bound tokenizer).
    pub fn set_const(&mut self, name: &str, v: Value) {
        self.consts.insert(Rc::from(name), v);
    }

    /// Keep between renders, in the agent's cache, what `memoScan` scanned (see `memo.rs`), the
    /// tool table `asChatTools` made and what the readers of a conversation read last.
    pub fn bind_agent(&mut self, cache: &crate::emit::RunCache) {
        self.memo = Some(cache.memo.clone());
        self.tools = Some(cache.tools.clone());
        self.reads = Some(cache.reads.clone());
    }

    pub fn bind_encoder(&mut self, enc: &'p crate::emit::Encoder) {
        self.encoder = Some(enc);
    }
    /// The model prompts are laid out for (ad-hoc `model(<View/>)` renders use it with their
    /// own `max_new`).
    pub fn bind_window(&mut self, window: Option<crate::emit::Window>) {
        self.window = window;
    }

    pub fn bind_projection_cache(&mut self, cache: &'p std::cell::RefCell<crate::emit::RunCache>, enabled: bool) {
        self.projection_cache = Some((cache, enabled));
    }

    /// Evaluate the program's constants (after `set_const` has added `tok` etc.).
    fn init_consts(&mut self) -> RResult<()> {
        if self.consts_ready {
            return Ok(());
        }
        self.consts_ready = true;
        let prog = self.prog;
        let start = prog.start();
        let instances = Rc::new(start.instances());
        self.instances = instances.clone();
        for (constant, (module, at)) in prog.consts.iter().zip(&start.constants) {
            self.initialize_value(&instances[*module], *at, constant.code())?;
        }
        self.scope = instances[start.place(&prog.root).expect("the program has its root module")].clone();
        Ok(())
    }

    pub fn render(&mut self, out: &mut dyn Out) -> RResult<()> {
        let (root, tail) = self.evaluate()?;
        emit_child(&root, out)?;
        for spec in tail {
            out.open(spec);
            out.close()?;
        }
        Ok(())
    }

    /// The document, evaluated but not laid out: its root value, and the zero-token spans after
    /// it (`useEvent` listeners, `<Mount>` callbacks). Layout replays them into an output.
    pub fn evaluate(&mut self) -> RResult<(Value, Vec<Rc<SpanSpec>>)> {
        self.init_consts()?;
        // The view is a function of state; the state is its props object.
        let f = self
            .module_function(&self.prog.entry)
            .ok_or_else(|| format!("no function `{}`", self.prog.entry))?;
        // The props object the app sees: the runtime's state, frozen (the runtime keeps it).
        let props = Value::Map(Rc::new(crate::value::Obj::frozen((*self.globals).clone())));
        let v = self.invoke(&f, vec![props])?;
        check_children(&v)?;
        let mut tail = vec![];
        // `useEvent` listeners: zero-token spans, as `<aff event=name onCallback>` lays out.
        for (event, f) in std::mem::take(&mut self.event_decls) {
            let handler = self.handlers.len();
            self.handlers.push(f.clone());
            let names = |ps: &[crate::ast::Param]| {
                ps.iter()
                    .map(|p| serde_json::Value::from(p.name.to_string()))
                    .collect::<Vec<_>>()
            };
            let (params, object_param) = match &f {
                Value::Lambda(l, _) => (
                    l.props.as_deref().map_or_else(|| names(&l.params), names),
                    l.props.is_none() && !l.params.is_empty(),
                ),
                Value::Func(g) => (
                    g.props.as_deref().map_or_else(|| names(&g.params), names),
                    g.props.is_none() && !g.params.is_empty(),
                ),
                _ => (vec![], false),
            };
            let meta = serde_json::json!({"name": "callback", "target": "", "params": params, "required_params": [], "object_param": object_param, "handler": handler, "props": {"event": event}});
            tail.push(Rc::new(SpanSpec {
                label: Rc::from("callback"),
                kind: SpanKind::Affordance,
                meta,
            }));
        }
        tail.extend(std::mem::take(&mut self.callback_decls));
        // A template app's screen actions when the entry function is the template app.
        let mut carried = crate::hash::HashSet::default();
        crate::turns::handlers_in(&v, &mut carried);
        for s in std::mem::take(&mut self.template_actions[0]) {
            if carried.insert(s.meta["handler"].as_u64().unwrap_or(u64::MAX)) {
                tail.push(Rc::new(SpanSpec {
                    label: Rc::from(s.label.as_str()),
                    kind: SpanKind::Affordance,
                    meta: s.meta,
                }));
            }
        }
        if let Some(reads) = &self.reads {
            reads.borrow_mut().actions.truncate(self.action_spans);
        }
        Ok((v, tail))
    }

    fn binding_value(&self, key: &Binding) -> Value {
        let module = self.prog.start().place(&key.module);
        module
            .and_then(|at| self.instances.get(at))
            .map_or(Value::Undef, |module| module.get(&key.name))
    }

    fn module_function(&self, name: &str) -> Option<Rc<Function>> {
        match self.lookup_raw(name) {
            Value::Func(f) => Some(f),
            _ => None,
        }
    }

    pub fn call_value(&mut self, f: &Value, args: Vec<Value>) -> RResult<Value> {
        self.call_value_with(f, args, Call::Normal)
    }

    /// Run an action handler. The handler body is the root effect scope even when it is
    /// declared `async`: its result is the patch, not a promise.
    pub fn call_handler(&mut self, f: &Value, args: Vec<Value>) -> RResult<Value> {
        if !self.async_active() {
            return self.call_value_with(f, args, Call::Body(None));
        }
        let realm = self.realm();
        let target = realm.borrow().groups[&self.task].root.clone();
        let result = self.call_value_with(f, args, Call::Body(Some(target.clone())));
        self.complete_call(&target, result);
        Ok(Value::Promise(target))
    }

    pub(crate) fn call_with_receiver(&mut self, function: &Value, receiver: Value, args: Vec<Value>) -> RResult<Value> {
        self.pending_this = Some(receiver);
        self.call_value(function, args)
    }

    fn call_value_with(&mut self, f: &Value, args: Vec<Value>, mode: Call) -> RResult<Value> {
        let result = stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || self.call_value_inner(f, args, mode));
        self.pending_this = None;
        self.pending_super = None;
        result
    }

    fn call_value_inner(&mut self, f: &Value, args: Vec<Value>, mode: Call) -> RResult<Value> {
        if self.initializing > 0
            && (matches!(f.declaration(),Value::Func(f) if f.is_async)
                || matches!(f.declaration(),Value::Lambda(f,_) if f.is_async))
        {
            return err(
                "module initializers cannot call async functions; call them from a component effect or handler",
            );
        }
        if let Value::Native(name) = f {
            if let Some(owner) = name.owner {
                let receiver = self.pending_this.take().unwrap_or(Value::Undef);
                self.pending_super = None;
                return self.intrinsic_method(owner, &receiver, &name.name, args);
            }
            if name.is_namespace() {
                return err(format!("TypeError: {name} is not a function"));
            }
            if name.starts_with("Promise.")
                && !matches!(&self.pending_this, Some(Value::Native(receiver)) if &**receiver == "Promise")
            {
                return err("TypeError: Promise static methods require the Promise receiver");
            }
            self.pending_this = None;
            self.pending_super = None;
            return self.builtin(name, args);
        }
        // Only a function takes a receiver: anything else leaves none behind for the next call.
        if !f.is_callable() {
            self.pending_this = None;
            self.pending_super = None;
        }
        if let Value::Class(c) = f {
            return err(format!(
                "TypeError: Class constructor {} cannot be invoked without 'new'",
                c.name
            ));
        }
        match f {
            Value::Method(method) => {
                self.pending_super = Some(method.home.clone());
                self.call_value_with(&method.function, args, mode)
            }
            Value::Bound(b) => {
                let (target, this, pre) = &**b;
                let mut all = pre.clone();
                all.extend(args);
                self.pending_this = Some(this.clone());
                self.call_value_with(target, all, mode)
            }
            Value::Lambda(l, _) if matches!(&mode, Call::Normal) && l.is_async && self.async_active() => {
                self.run_async(|it, entry| it.call_value_with(f, args, Call::Body(Some(entry))))
            }
            Value::Lambda(l, env) => {
                let chunk = match l.reg.get_or_init(|| crate::regvm::compile_lambda(l)) {
                    Ok(chunk) => chunk.clone(),
                    Err(msg) => return err(msg.clone()),
                };
                let this = self.pending_this.take();
                let home = self.pending_super.take();
                let self_val = l.self_name.is_some().then(|| f.clone());
                let module = env.module.clone();
                let env = Some(env.clone());
                if let Call::Body(Some(entry)) = mode
                    && l.is_async
                {
                    return self.start_regvm_activation(chunk, module, args, env, this, home, self_val, entry);
                }
                self.run_regvm(chunk, module, args, env, this, home, self_val)
            }
            Value::Func(f) => {
                let f = f.clone();
                match mode {
                    Call::Normal => self.invoke(&f, args),
                    Call::Body(entry) => self.invoke_with(&f, args, entry),
                }
            }
            // A callback prop from the parent instance (`<Mount onX={...}>`): calling it is an
            // event into the parent, which runs its handler.
            Value::Map(m) if m.read().contains_key("__parent") => {
                let name = m.read()["__parent"].clone();
                self.harness_method("parent", vec![name, Value::list(args)])
            }
            Value::Setter(key) => {
                self.pending_this = None;
                self.pending_super = None;
                if !self.acting {
                    return err("setState called during render (state changes only inside an action handler)");
                }
                let arg = args.into_iter().next().unwrap_or(Value::Undef);
                if let Some(live) = self.live_ui.clone() {
                    if !live.borrow().contains_key(key) {
                        return Ok(Value::Undef);
                    }
                    let cur = live
                        .borrow()
                        .get(key)
                        .cloned()
                        .or_else(|| self.ui_seen.get(key).cloned())
                        .or_else(|| self.ui_value(key))
                        .unwrap_or(Value::Undef);
                    let new = if arg.is_callable() {
                        self.call_value(&arg, vec![cur])?
                    } else {
                        arg
                    };
                    crate::value::freeze_state(&new)?;
                    live.borrow_mut().insert(key.clone(), new);
                    return Ok(Value::Undef);
                }
                let cur = self
                    .ui_updates
                    .get(key)
                    .cloned()
                    .or_else(|| self.ui_seen.get(key).cloned())
                    .or_else(|| self.ui_value(key))
                    .unwrap_or(Value::Undef);
                let new = if arg.is_callable() {
                    self.call_value(&arg, vec![cur])?
                } else {
                    arg
                };
                crate::value::freeze_state(&new)?;
                self.ui_updates.insert(key.clone(), new);
                Ok(Value::Undef)
            }
            other => err(format!("TypeError: '{}' is not callable", other.type_name())),
        }
    }

    /// Local hook/viewport state first used in this render: the instance keeps
    /// them from now on (state is fixed at mount, as in React), so `useState(prop)` does not follow
    /// the prop.
    pub fn mounted_hooks(&self) -> RResult<Vec<(String, Value)>> {
        self.finish_document_jobs()?;
        // The values themselves (frozen when used): a `useState(new Map())` mounts a Map.
        Ok(self
            .ui_seen
            .iter()
            .filter(|(k, _)| self.ui_value(k).is_none())
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect())
    }

    fn ui_value(&self, key: &str) -> Option<Value> {
        match self.globals.get("__ui") {
            Some(Value::Map(m)) => m.read().get(key).cloned(),
            _ => None,
        }
    }

    /// `useState(init)`: component-local state stored in the instance state's `__ui` map, keyed by
    /// the component path and hook order. `useState(init, "name")`: a named field of the instance's
    /// state (`@name`), the same for every component that names it and stable across changes to
    /// the component tree. Returns [value, setter].
    fn use_state(&mut self, init: Value, name: Option<&str>) -> RResult<Value> {
        let n = {
            let c = self.hook_counts.last_mut().unwrap();
            *c += 1;
            *c - 1
        };
        let key: Rc<str> = match name {
            Some(name) => Rc::from(format!("@{name}")),
            None => Rc::from(format!("{}/{}", self.path.text(), n)),
        };
        // In a task, components read the live hooks (a view evaluated now is current).
        let live = self.live_ui.as_ref().and_then(|l| l.borrow().get(&key).cloned());
        let v = match live
            .or_else(|| self.ui_updates.get(&key).cloned())
            .or_else(|| self.ui_value(&key))
            .or_else(|| self.ui_seen.get(&key).cloned())
        {
            Some(v) => v,
            // The initial value is the hook's from now on: frozen, as state is.
            None => {
                let init = if init.is_callable() {
                    self.call_value(&init, vec![])?
                } else {
                    init
                };
                crate::value::freeze_state(&init)?;
                init
            }
        };
        self.ui_seen.insert(key.clone(), v.clone());
        Ok(Value::list(vec![v, Value::Setter(key)]))
    }

    /// `useRef`: a hook under a `~` key (see `is_ref_key`), read through a native that refuses
    /// renders, written through an ordinary setter.
    fn use_ref(&mut self, init: Value, name: Option<&str>) -> RResult<Value> {
        let n = {
            let c = self.hook_counts.last_mut().unwrap();
            *c += 1;
            *c - 1
        };
        let key: Rc<str> = match name {
            Some(name) => Rc::from(format!("~{name}")),
            None => Rc::from(format!("~{}/{}", self.path.text(), n)),
        };
        let known = self.live_ui.as_ref().is_some_and(|l| l.borrow().contains_key(&key))
            || self.ui_updates.contains_key(&key)
            || self.ui_value(&key).is_some()
            || self.ui_seen.contains_key(&key);
        if !known {
            let init = if init.is_callable() {
                self.call_value(&init, vec![])?
            } else {
                init
            };
            crate::value::freeze_state(&init)?;
            self.ui_seen.insert(key.clone(), init);
        } else if !self.ui_seen.contains_key(&key) {
            let v = self.ui_value(&key).unwrap_or(Value::Undef);
            self.ui_seen.insert(key.clone(), v);
        }
        let read = Value::Bound(Rc::new((
            Value::Native("\0refget".into()),
            Value::Undef,
            vec![Value::Str(key.clone().into())],
        )));
        Ok(Value::list(vec![read, Value::Setter(key)]))
    }

    /// Call a user function (positional args, or one props object for a component).
    pub fn invoke(&mut self, f: &Rc<Function>, pos: Vec<Value>) -> RResult<Value> {
        if f.is_async && self.async_active() {
            return self.run_async(|it, entry| it.invoke_with(f, pos, Some(entry)));
        }
        self.invoke_with(f, pos, None)
    }

    fn invoke_with(
        &mut self,
        f: &Rc<Function>,
        pos: Vec<Value>,
        entry: Option<Rc<crate::effects::Promise>>,
    ) -> RResult<Value> {
        let chunk = match f.reg.get_or_init(|| crate::regvm::compile_func(f)) {
            Ok(chunk) => chunk.clone(),
            Err(msg) => return err(msg.clone()),
        };
        let this = self.pending_this.take();
        let home = self.pending_super.take();
        if let Some(entry) = entry
            && f.is_async
        {
            return self.start_regvm_activation(chunk, f.module.clone(), pos, None, this, home, None, entry);
        }
        self.run_regvm(chunk, f.module.clone(), pos, None, this, home, None)
    }

    /// One step of the run's fuel.
    pub(crate) fn spend(&mut self) -> RResult<()> {
        self.spend_n(1)
    }

    /// `n` steps of the run's fuel.
    #[inline]
    pub(crate) fn spend_n(&mut self, n: u64) -> RResult<()> {
        self.steps += n;
        if self.steps > FUEL {
            self.out_of_fuel = true;
            return err(format!(
                "out of fuel: more than {FUEL} steps in one render or handler (a loop iteration or a call is one step, a component element is {})",
                1 + COMPONENT_STEPS
            ));
        }
        Ok(())
    }

    /// JavaScript's ToPrimitive for an object that defines `toString` or `valueOf` itself (or
    /// whose class does): the first of the two that returns a primitive gives the value,
    /// `toString` first where text is wanted and `valueOf` first elsewhere. Any other value, and
    /// an object that defines neither, is returned as it is, and converts as built in.
    pub(crate) fn primitive(&mut self, v: &Value, text: bool) -> RResult<Value> {
        if let Value::List(_) = v {
            // An array's text is its items' texts joined: an item that defines its own is asked.
            return Ok(self.items_asked(v)?.unwrap_or_else(|| v.clone()));
        }
        if !matches!(v, Value::Map(_)) {
            return Ok(v.clone());
        }
        let mut defined = false;
        for name in if text {
            ["toString", "valueOf"]
        } else {
            ["valueOf", "toString"]
        } {
            let method = self.get_prop(v, name)?;
            let own = matches!(
                method,
                Value::Lambda(..) | Value::Func(_) | Value::Method(_) | Value::Bound(_)
            );
            // The built-in `toString` answers with text, so where text is wanted nothing after
            // it is asked.
            if text && name == "toString" && !own {
                break;
            }
            if own {
                defined = true;
                let result = self.call_with_receiver(&method, v.clone(), vec![])?;
                if !matches!(
                    result,
                    Value::Map(_) | Value::List(_) | Value::Coll(_) | Value::Regex(_)
                ) {
                    return Ok(result);
                }
            }
        }
        if defined {
            return err("TypeError: Cannot convert object to primitive value");
        }
        Ok(v.clone())
    }

    /// `list` with each item that defines its own `toString` replaced by that text, at any depth;
    /// `None` if no item does. An array inside itself adds no text, as in JavaScript's join. The
    /// walk keeps its own stack, so an array nested any number of levels deep is safe.
    fn items_asked(&mut self, list: &Value) -> RResult<Option<Value>> {
        struct Frame {
            at: *const (),
            items: std::vec::IntoIter<Value>,
            out: Vec<Value>,
            changed: bool,
        }
        fn frame(list: &Value) -> Option<Frame> {
            let Value::List(l) = list else { return None };
            let items: Vec<Value> = l.read().clone();
            Some(Frame {
                at: Rc::as_ptr(l) as *const (),
                out: Vec::with_capacity(items.len()),
                items: items.into_iter(),
                changed: false,
            })
        }
        crate::value::check_text_size(list)?;
        let Some(first) = frame(list) else { return Ok(None) };
        let mut open = std::collections::HashSet::from([first.at]);
        let mut stack = vec![first];
        loop {
            let top = stack.last_mut().expect("a frame");
            let Some(item) = top.items.next() else {
                // This array is done: it goes to the one that holds it, changed or as it was.
                let done = stack.pop().expect("a frame");
                open.remove(&done.at);
                let asked = done.changed.then(|| Value::list(done.out));
                let Some(parent) = stack.last_mut() else {
                    return Ok(asked);
                };
                parent.changed |= asked.is_some();
                // The original is the item `parent` just handed out; it kept it in `out`.
                if let Some(asked) = asked {
                    *parent.out.last_mut().expect("the item") = asked;
                }
                continue;
            };
            match &item {
                Value::Map(_) => {
                    let asked = self.primitive(&item, true)?;
                    let top = stack.last_mut().expect("a frame");
                    top.changed |= !matches!(asked, Value::Map(_));
                    top.out.push(asked);
                }
                Value::List(l) if open.contains(&(Rc::as_ptr(l) as *const ())) => {
                    top.changed = true;
                    top.out.push(Value::str(""));
                }
                Value::List(_) => {
                    top.out.push(item.clone());
                    let inner = frame(&item).expect("a list");
                    open.insert(inner.at);
                    stack.push(inner);
                }
                _ => top.out.push(item),
            }
        }
    }

    /// The arguments of a built-in method, with an object where text or a number is expected
    /// asked for it (`primitive`). A string method's arguments are text, except the positions
    /// that are counts or indexes; a number method's are numbers; `join` asks the array's items.
    fn asked(
        &mut self,
        owner: crate::value::Prototype,
        recv: &Value,
        name: &str,
        mut a: Vec<Value>,
    ) -> RResult<(Value, Vec<Value>)> {
        use crate::value::Prototype;
        let mut recv = recv.clone();
        if !a
            .iter()
            .chain([&recv])
            .any(|v| matches!(v, Value::Map(_) | Value::List(_)))
        {
            return Ok((recv, a));
        }
        match owner {
            Prototype::String => {
                for (i, v) in a.iter_mut().enumerate() {
                    let number = match name {
                        "at" | "charAt" | "charCodeAt" | "codePointAt" | "slice" | "substring" | "substr"
                        | "repeat" => true,
                        "padStart" | "padEnd" => i == 0,
                        "indexOf" | "lastIndexOf" | "includes" | "startsWith" | "endsWith" | "split" => i == 1,
                        _ => false,
                    };
                    if matches!(v, Value::Map(_)) || (!number && matches!(v, Value::List(_))) {
                        *v = self.primitive(v, !number)?;
                    }
                }
            }
            Prototype::Number => {
                for v in a.iter_mut().filter(|v| matches!(v, Value::Map(_))) {
                    *v = self.primitive(v, false)?;
                }
            }
            Prototype::Array if matches!(name, "join" | "toString") => {
                recv = self.primitive(&recv, true)?;
                if let Some(separator @ Value::Map(_)) = a.first_mut() {
                    *separator = self.primitive(separator, true)?;
                }
            }
            _ => {}
        }
        Ok((recv, a))
    }

    /// A binary operator on two values. An operator that works on primitives first asks an
    /// object operand for its primitive (`primitive`); `===`, `in` and `instanceof` do not, and
    /// `==` does only against a primitive.
    pub(crate) fn bin(&mut self, op: BinOp, a: &Value, b: &Value) -> RResult<Value> {
        let object = |v: &Value| matches!(v, Value::Map(_) | Value::List(_));
        let (object_a, object_b) = (object(a), object(b));
        if op == BinOp::In && object_a {
            return binop(op, &self.primitive(a, true)?, b);
        }
        let converts = match op {
            BinOp::StrictEq | BinOp::StrictNe | BinOp::In | BinOp::InstanceOf => false,
            BinOp::Eq | BinOp::Ne => {
                let primitive = |v: &Value| {
                    matches!(
                        v,
                        Value::Bool(_) | Value::Int(_) | Value::BigInt(_) | Value::Float(_) | Value::Str(_)
                    )
                };
                (object_a && primitive(b)) || (object_b && primitive(a))
            }
            _ => object_a || object_b,
        };
        if !converts {
            return binop(op, a, b);
        }
        let a = self.primitive(a, false)?;
        let b = self.primitive(b, false)?;
        binop(op, &a, &b)
    }

    /// Call a function value (`f(x)` of a computed `f`): a TypeError if it is not a function.
    pub(crate) fn get_dynamic(&mut self, receiver: &Value, key: &Value) -> RResult<Value> {
        if matches!(receiver, Value::Map(_) | Value::Class(_) | Value::Native(_)) {
            let key = self.primitive(key, true)?;
            return self.get_prop(receiver, &crate::jsvalue::to_string(&key));
        }
        let value = crate::jsvalue::index(receiver, key)?;
        if matches!(value, Value::Undef)
            && let Value::Str(name) = key
        {
            return self.get_prop(receiver, name);
        }
        Ok(value)
    }
    /// `delete obj[key]`, which is `true` for every value that allows it.
    pub(crate) fn delete_property(&mut self, obj: &Value, key: &Value) -> RResult<()> {
        match obj {
            Value::Map(m) => {
                // The key may be the object itself: its text comes before the object is taken to be changed.
                let key = crate::jsvalue::to_string(&self.primitive(key, true)?);
                m.write()?.shift_remove(key.as_str());
                Ok(())
            }
            Value::List(_) => {
                err("deleting an array element leaves a hole (sparse arrays are not supported): use splice")
            }
            Value::Undef | Value::None => err(format!(
                "TypeError: Cannot convert {} to object",
                crate::jsvalue::to_string(obj)
            )),
            _ => Ok(()),
        }
    }

    /// `memoScan(items, init, step, deps)`: see `memo.rs`.
    pub(crate) fn memo_scan(&mut self, site: usize, a: Vec<Value>) -> RResult<Value> {
        let Some(Value::List(items)) = a.first() else {
            return err("memoScan(items, init, step, deps): items must be a list");
        };
        // (The items as they are now: a step may write to the list.)
        let items = items.read().clone();
        let init = a.get(1).cloned().unwrap_or(Value::Undef);
        let Some(step) = a.get(2) else {
            return err("memoScan(items, init, step, deps): no step");
        };
        let deps = a.get(3).cloned().unwrap_or(Value::Undef);
        let key = {
            let path = self.path.text().to_string();
            let c = self.memo_counts.entry((site, path.clone())).or_insert(0);
            *c += 1;
            (site, path, *c - 1)
        };
        // What a scan keeps never changes: its init, deps, items, and each step's state and out are
        // frozen. With no store to keep them in they are frozen all the same, so that a program that
        // writes to one of them fails in every render and not only in an agent's.
        let kept = self.memo.is_some();
        crate::value::freeze(&init);
        crate::value::freeze(&deps);
        items.iter().for_each(crate::value::freeze);
        // The kept prefix: items equal to a kept variant's.
        let (start, mut states, mut outs) = match &self.memo {
            Some(m) => m.borrow_mut().resume(&key, &deps, &init, &items),
            None => (0, vec![], vec![]),
        };
        let mut state = if start == 0 {
            init.clone()
        } else {
            states[start - 1].clone()
        };
        let steps = |it: &mut Self,
                     from: usize,
                     mut state: Value,
                     states: &mut Vec<Value>,
                     outs: &mut Vec<Value>|
         -> RResult<Value> {
            if from == items.len() {
                return Ok(state);
            }
            it.calling(step, Value::Undef, |it, step| {
                for (i, item) in items.iter().enumerate().skip(from) {
                    let r = it.call_back(step, [state, item.clone(), Value::Int(i as i64)])?;
                    let Value::List(pair) = r else {
                        return err("memoScan: step must return [state, out]");
                    };
                    let (s, o) = match pair.read().as_slice() {
                        [s, o] => (s.clone(), o.clone()),
                        _ => return err("memoScan: step must return [state, out]"),
                    };
                    // What a step made is the cache's: a recovery image may not hold it, since a
                    // cold cache would make a new object where the original reuses this one.
                    let freeze = match kept {
                        true => crate::value::freeze_derived,
                        false => crate::value::freeze,
                    };
                    freeze(&s);
                    freeze(&o);
                    states.push(s.clone());
                    outs.push(o);
                    state = s;
                }
                Ok(state)
            })
        };
        state = match steps(self, start, state, &mut states, &mut outs) {
            Ok(state) => state,
            Err(e) => {
                // A failed render keeps the prefix it computed: the next resumes there, not from
                // index 0 (a scan grown one item per render may not fit one render's fuel whole).
                if let Some(m) = &self.memo
                    && !states.is_empty()
                {
                    let prefix = items[..states.len()].to_vec();
                    m.borrow_mut().put(
                        key,
                        crate::memo::Entry {
                            _module: self.scope.clone(),
                            deps,
                            init,
                            items: prefix,
                            states,
                            outs,
                        },
                    );
                }
                return Err(e);
            }
        };
        if let Some(m) = self.memo.clone() {
            {
                let mut m = m.borrow_mut();
                m.reused += start;
                m.computed += items.len() - start;
            }
            if m.borrow().verify && start > 0 {
                let (mut s2, mut o2) = (vec![], vec![]);
                let fresh = steps(self, 0, init.clone(), &mut s2, &mut o2)?;
                if !crate::memo::deep_eq(&fresh, &state)
                    || o2.len() != outs.len()
                    || !o2.iter().zip(&outs).all(|(x, y)| crate::memo::deep_eq(x, y))
                {
                    return err(
                        "memoScan: a kept result differs from a fresh one: the step depends on something besides (state, item, index, deps)",
                    );
                }
            }
            m.borrow_mut().put(
                key,
                crate::memo::Entry {
                    _module: self.scope.clone(),
                    deps,
                    init,
                    items,
                    states,
                    outs: outs.clone(),
                },
            );
        }
        let mut r = Map::default();
        r.insert(Rc::from("state"), state);
        r.insert(Rc::from("outs"), Value::list(outs));
        Ok(Value::map(r))
    }

    /// What `catch (e)` binds: the thrown value itself, or for a failed operation an error
    /// object (`{name, message, stack}`).
    pub(crate) fn caught(&mut self, e: &str) -> Value {
        let same = !self.thrown_text.is_empty()
            && (e == self.thrown_text
                || e.strip_prefix(&self.thrown_text).is_some_and(|rest| {
                    rest.starts_with("\n    at ") || rest.starts_with("\n    while rendering TurnStrategy")
                }));
        if self.thrown.is_some() && same {
            self.thrown_text.clear();
            return self.thrown.take().unwrap();
        }
        self.thrown = None;
        self.thrown_text.clear();
        self.error_object(e)
    }

    /// Non-local variable lookup for `regvm` (module bindings, consts, globals, intrinsics, with
    /// exact ReferenceError / TDZ diagnostics).
    pub(crate) fn lookup_raw(&self, name: &str) -> Value {
        if self.scope.contains(name) {
            return self.scope.get(name);
        }
        if let Some(value) = self.consts.get(name) {
            return value.clone();
        }
        let own = intrinsic(name);
        if !matches!(own, Value::Undef) {
            return self.prog.globals.get(name).map_or(own, |key| self.binding_value(key));
        }
        // A field of the state answers a name that nothing declares.
        if let Some(v) = self.globals.get(name) {
            return v.clone();
        }
        self.prog
            .globals
            .get(name)
            .map_or(Value::Undef, |key| self.binding_value(key))
    }

    pub(crate) fn is_declared_non_local(&self, name: &str) -> bool {
        self.scope.contains(name) || self.prog.globals.contains_key(name) || self.consts.contains_key(name)
    }

    pub(crate) fn lookup_non_local(&self, name: &str, escape: bool) -> RResult<Value> {
        match self.lookup_raw(name) {
            Value::Undef => match self.scope.unavailable(name) {
                Some(e) => err(format!("{e} (needed by const {name})")),
                None => match crate::migrate::name(name) {
                    Some(js) => err(format!("ReferenceError: {name} is not defined (Python; use {js})")),
                    None if !self.scope.contains(name)
                        && !self.prog.globals.contains_key(name)
                        && !self.consts.contains_key(name)
                        && !self.globals.contains_key(name)
                        && name != "undefined"
                        && matches!(intrinsic(name), Value::Undef) =>
                    {
                        err(match crate::migrate::platform(name) {
                            Some(hint) => format!("ReferenceError: {name} is not defined ({hint})"),
                            None => format!("ReferenceError: {name} is not defined"),
                        })
                    }
                    None => Ok(Value::Undef),
                },
            },
            v if is_uninitialized(&v) => tdz_error(name),
            v => {
                if escape && matches!(v, Value::Map(_)) {
                    crate::observe::escape(&v);
                }
                Ok(v)
            }
        }
    }

    pub(crate) fn set_prop_value(&mut self, obj: &Value, key: &Sym, val: Value) -> RResult<()> {
        self.set_member(obj, &Value::Str(key.clone().into()), val)
    }

    pub(crate) fn set_index_value(&mut self, obj: &Value, key: &Value, val: Value) -> RResult<()> {
        let key = if matches!(key, Value::Map(_) | Value::List(_)) {
            self.primitive(key, true)?
        } else {
            key.clone()
        };
        self.set_member(obj, &key, val)
    }

    pub(crate) fn eval_keys(&self, v: &Value) -> RResult<Value> {
        Ok(Value::list(crate::jsvalue::keys(v)))
    }

    pub(crate) fn rethrow_value(&mut self, text: String, v: Value) -> String {
        self.thrown = Some(v);
        self.thrown_text = text.clone();
        text
    }

    pub(crate) fn throw_value(&mut self, v: Value) -> String {
        let msg = match member_read(&v, &Value::str("message")) {
            Ok(m @ Value::Str(_)) if matches!(&v, Value::Map(_)) => crate::jsvalue::to_string(&m),
            _ => crate::jsvalue::to_string(&v),
        };
        let type_error = matches!(&v, Value::Map(m) if m.class().is_some_and(|c| c.is_a(&error_class("TypeError"))));
        let text = if type_error {
            format!("TypeError: {msg}")
        } else {
            format!("raise: {msg}")
        };
        self.thrown = Some(v);
        self.thrown_text = text.clone();
        text
    }

    // ---------------- builtins ----------------

    pub(crate) fn builtin(&mut self, name: &str, a: Vec<Value>) -> RResult<Value> {
        if name == "\0compiler.loadModule" {
            return self.load_module(a);
        }
        if self.initializing > 0 && matches!(name, "useState" | "useRef" | "useEffect" | "useEvent") {
            return err("hooks belong in component functions, not module initializers");
        }
        if name == "\0scroll" {
            return self.scroll(a);
        }
        // A ref's read (`useRef`): in a handler only. A ref does not render, so a render may not
        // read it (as React's rule for `ref.current`).
        if name == "\0refget" {
            if !self.acting {
                return err(
                    "a ref is read in handlers, not during render (it does not render): read it in an event, effect or tool",
                );
            }
            let key: Rc<str> = match a.first() {
                Some(Value::Str(k)) => k.to_rc(),
                _ => unreachable!(),
            };
            let live = self.live_ui.as_ref().and_then(|l| l.borrow().get(&key).cloned());
            return Ok(live
                .or_else(|| self.ui_updates.get(&key).cloned())
                .or_else(|| self.ui_value(&key))
                .or_else(|| self.ui_seen.get(&key).cloned())
                .unwrap_or(Value::Undef));
        }
        let a0 = a.first().cloned().unwrap_or(Value::Undef);
        Ok(match name {
            "__testPanic" if TEST_PANIC.load(Ordering::Relaxed) => panic!("{}", crate::jsvalue::to_string(&a0)),
            "useState" => self.use_state(a0.clone(), a.get(1).and_then(Value::as_str))?,
            // `useRef(initial, name?)`: `[read, write]`, storage that does not render. Kept with
            // the instance's hooks (journal, images), but a write to it alone does not change
            // what renders, so the last evaluated document stays current (React's useRef).
            "useRef" => self.use_ref(a0.clone(), a.get(1).and_then(Value::as_str))?,
            // `useEvent(name, listener)`: the listener runs when an event `name` arrives (the
            // browser's addEventListener, as a hook: registered by each committed render).
            "useEvent" => {
                if !self.acting {
                    let Some(name) = a0.as_str() else {
                        return err("useEvent(name, listener): name is a string");
                    };
                    let f = a
                        .get(1)
                        .cloned()
                        .filter(Value::is_callable)
                        .ok_or("useEvent(name, listener): listener is a function")?;
                    self.event_decls.push((name.to_string(), f));
                }
                Value::Undef
            }
            // What a function's declaration says (a tool reads it): its name (`function f`, or the
            // `const` it is bound to), its JSDoc summary, its props parameter's type as a schema.
            "nameOf" => match a0.declaration() {
                Value::Func(f) => Value::str(&f.name),
                Value::Lambda(l, _) => l.name.as_ref().map_or(Value::Undef, |n| Value::str(n)),
                _ => Value::Undef,
            },
            "docOf" => match a0.declaration() {
                Value::Func(f) => f.doc.as_ref().map_or(Value::Undef, |d| Value::str(d)),
                Value::Lambda(l, _) => l.doc.as_ref().map_or(Value::Undef, |d| Value::str(d)),
                _ => Value::Undef,
            },
            "schemaOf" => {
                let (name, ty, types) = match a0.declaration() {
                    Value::Func(f) => (f.name.to_string(), f.props_type.clone(), &f.module.types),
                    Value::Lambda(l, env) => (
                        l.name.as_deref().unwrap_or("this function").to_string(),
                        l.props_type.clone(),
                        &env.module.types,
                    ),
                    _ => return err("schemaOf(fn): fn is a function"),
                };
                let Some(ty) = ty else {
                    return err(format!(
                        "schemaOf({name}): its parameter has no type (write ({{ q }}: {{ q: string }}) or give the tool a schema)"
                    ));
                };
                match crate::schema::schema_of(&ty, types) {
                    Ok(s) => Value::from_json(&s),
                    Err(e) => return err(format!("schemaOf({name}): {e}")),
                }
            }
            // `model(view?, opts)` and `dispatch(output)`: the model call (the browser's `fetch`,
            // with a view as its request) and running a reply's calls.
            "model" => return self.harness_method("model", a),
            "dispatch" => return self.harness_method("dispatch", a),
            // `useEffect(setup, deps)`: declared by the render; the agent runs `setup` (a task)
            // after a render whose `deps` differ by value from the last committed one's, and its
            // returned cleanup before the next run or when the effect goes away. Its identity is
            // its component path and hook index (the rules of hooks: call it unconditionally).
            "useEffect" => {
                if !self.acting {
                    let n = {
                        let c = self.hook_counts.last_mut().unwrap();
                        *c += 1;
                        *c - 1
                    };
                    let key = format!("{}/effect{}", self.path.text(), n);
                    if matches!(&a0, Value::Lambda(l, _) if l.is_async) || matches!(&a0, Value::Func(f) if f.is_async) {
                        return err(
                            "useEffect(setup): setup must be synchronous (start async work inside it and return a cleanup)",
                        );
                    }
                    self.effect_decls
                        .push((key, a.get(1).cloned().unwrap_or(Value::Undef), a0.clone()));
                }
                Value::Undef
            }
            "RegExp" => {
                let flags = match a.get(1) {
                    Some(Value::Str(f)) => Some(f.to_string()),
                    None | Some(Value::Undef) => None,
                    Some(o) => Some(crate::jsvalue::to_string(o)),
                };
                match (&a0, flags) {
                    (Value::Regex(r), None) => Value::Regex(r.clone()),
                    (Value::Regex(r), Some(f)) => Value::Regex(Rc::new(crate::jsregex::compile(&r.source, &f)?)),
                    (Value::Str(s), f) => {
                        Value::Regex(Rc::new(crate::jsregex::compile(s, f.as_deref().unwrap_or(""))?))
                    }
                    (Value::Undef, f) => {
                        Value::Regex(Rc::new(crate::jsregex::compile("", f.as_deref().unwrap_or(""))?))
                    }
                    (o, f) => Value::Regex(Rc::new(crate::jsregex::compile(
                        &crate::jsvalue::to_string(o),
                        f.as_deref().unwrap_or(""),
                    )?)),
                }
            }
            "asChatTools" => {
                let enc = self.encoder.ok_or("asChatTools requires a bound encoder")?;
                let safe = self.safe_text();
                let callable = match a.get(1) {
                    None | Some(Value::Undef) => true,
                    Some(Value::Map(options)) => {
                        let options = options.read();
                        if options.keys().any(|k| &**k != "callable") {
                            return err("asChatTools: unknown option (use callable)");
                        }
                        match options.get("callable") {
                            None | Some(Value::Undef) => true,
                            Some(Value::Bool(value)) => *value,
                            _ => return err("asChatTools: callable must be a boolean"),
                        }
                    }
                    _ => return err("asChatTools: options must be an object"),
                };
                let mut reads = self.reads.as_ref().map(|reads| reads.borrow_mut());
                let last = reads.as_mut().map(|reads| &mut reads.table);
                if let Some((cache, enabled)) = self.projection_cache {
                    let mut cache = cache.borrow_mut();
                    cache.enabled = enabled;
                    crate::adapter::project(
                        &a0,
                        enc,
                        safe,
                        &mut cache,
                        self.tools.as_ref(),
                        last,
                        callable,
                        self.window.map(crate::emit::Window::tokens),
                    )?
                } else {
                    crate::adapter::project(
                        &a0,
                        enc,
                        safe,
                        &mut crate::emit::RunCache::new(false),
                        self.tools.as_ref(),
                        last,
                        callable,
                        self.window.map(crate::emit::Window::tokens),
                    )?
                }
            }
            // logTurns(log, {skip}): each record (but the kinds in `skip`) as a turn, natively and
            // memoized per record (a record is never changed in place). A turn strategy's building
            // block (views/strategies/turn_strategy.tsx).
            "logTurns" => {
                let skip: Vec<String> = match a.get(1).map(Value::to_wire) {
                    Some(serde_json::Value::Object(o)) => o
                        .get("skip")
                        .and_then(|s| s.as_array())
                        .map(|l| l.iter().filter_map(|k| k.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default(),
                    _ => vec![],
                };
                let memo = self.memo.clone();
                let mut memo = memo.as_ref().map(|m| m.borrow_mut());
                let (turns, origins) =
                    crate::turns::log_turns(&a0, &skip, memo.as_deref_mut(), &self.prog.styles, &self.ancestry)?;
                // Each turn remembers its record, for error messages and the template's checks.
                let table = Rc::make_mut(&mut self.turn_origins);
                for (t, (i, kind)) in turns.iter().zip(origins) {
                    if let Value::Map(m) = t {
                        table.insert(Rc::as_ptr(m) as usize, (i, kind));
                    }
                }
                Value::list(turns)
            }
            // turnPlan(screen, turns): a turn plan for a template app: the turns, then the laid-out
            // screen (`asChatTools(children)`) as the final user turn.
            "turnPlan" => {
                let Value::Map(app) = a0 else {
                    return err("turnPlan(screen, turns): screen is asChatTools(children)");
                };
                let turns: Vec<Value> = match a.get(1) {
                    Some(Value::List(l)) => l.read().to_vec(),
                    None | Some(Value::Undef) => vec![],
                    _ => return err("turnPlan(screen, turns): turns is a list"),
                };
                let origins = turns
                    .iter()
                    .map(|t| match t {
                        Value::Map(m) => self
                            .turn_origins
                            .get(&(Rc::as_ptr(m) as usize))
                            .map(|(i, k)| (*i, k.clone())),
                        _ => None,
                    })
                    .collect();
                crate::turns::fragment(crate::turns::plan(&app.read(), turns, origins)?)
            }
            // templateInput(children, system, generated_ok): the third argument opts the template
            // into model records with exact `ids` (it renders `generated` assistant turns).
            "templateInput" => {
                // templateInput(children, system, generated_ok, alternate)
                let generated_ok = a.get(2).is_some_and(crate::jsvalue::truthy);
                let alternate = a.get(3).is_some_and(crate::jsvalue::truthy);
                let (input, plan) = crate::turns::template_input(
                    &a0,
                    a.get(1)
                        .cloned()
                        .unwrap_or(Value::str("Use the available tools to interact with the app.")),
                    generated_ok,
                    alternate,
                )?;
                let origins = Rc::make_mut(&mut self.turn_origins);
                for (t, o) in plan.turns.iter().zip(&plan.origins) {
                    if let (Value::Map(m), Some((i, kind))) = (t, o) {
                        origins.insert(Rc::as_ptr(m) as usize, (*i, kind.clone()));
                    }
                }
                let actions = crate::turns::screen_actions(&plan);
                self.template_actions.last_mut().unwrap().extend(actions);
                input
            }
            // tokens(ids): exact token ids as a laid-out fragment (spliced, never re-encoded).
            "tokens" if token_run(&a0).is_some() => a0,
            "tokens" => {
                let ids = iterate(&a0)?
                    .iter()
                    .map(|v| match v {
                        Value::Int(n) if (0..=u32::MAX as i64).contains(n) => Ok(*n as u32),
                        o => err(format!(
                            "tokens() takes a list of token ids; got an element of type {}",
                            o.type_name()
                        )),
                    })
                    .collect::<RResult<Vec<u32>>>()?;
                Value::Frag(Rc::new(vec![Item::Tokens(ids.into(), Rc::from(Vec::new()))]))
            }
            // laidText(content): what a template app needs of a format's laid-out content, read
            // in one pass (`turns::laid_text`): `text` as textContent reads it, `controls`, where
            // the format's own tokens are in it ([offset, text] pairs), and its `generation` span:
            // `generation`, the generation prompt's text, and `think`, where it declares the reply
            // starts.
            "laidText" => {
                let enc = self.encoder.ok_or("laidText requires a bound encoder")?;
                // A format that returns its pieces as a list (ERNIE 5.5's) is read as their fragment.
                let content = match &a0 {
                    Value::List(_) => {
                        let mut cap = crate::emit::Capture::default();
                        emit_child(&a0, &mut cap)?;
                        Value::Frag(Rc::new(cap.into_items()?))
                    }
                    v => v.clone(),
                };
                let names = crate::publisher::controls_of(enc);
                let window = self.window.map(crate::emit::Window::tokens);
                let mut reads = self.reads.as_ref().map(|reads| reads.borrow_mut());
                let last = reads.as_mut().map(|reads| &mut reads.laid_text);
                let run = |cache: &mut crate::emit::RunCache| {
                    let safe = self.safe_text();
                    crate::turns::laid_text(&content, enc, safe, window, &mut None, cache, last, Some(&*names))
                };
                let laid = match self.projection_cache {
                    Some((cache, enabled)) => {
                        let mut cache = cache.borrow_mut();
                        cache.enabled = enabled;
                        run(&mut cache)?
                    }
                    None => run(&mut crate::emit::RunCache::new(false))?,
                };
                let mut m = Map::default();
                m.insert(Rc::from("text"), laid.text);
                m.insert(Rc::from("controls"), crate::publisher::mark_pairs(&laid.controls));
                m.insert(Rc::from("think"), laid.think.map_or(Value::Undef, Value::Bool));
                m.insert(
                    Rc::from("generation"),
                    laid.generation.map_or(Value::Undef, |g| Value::str(&g)),
                );
                Value::map(m)
            }
            // safeText(): whether the program has `"use safe_text"`.
            "safeText" => Value::Bool(self.safe_text()),
            // pieceControls(pieces): the added tokens a format's own pieces hold (`J.join`'s
            // `[text, data]` pairs), as [offset, text] pairs over their text
            // (`publisher::piece_controls`).
            "pieceControls" => {
                let enc = self.encoder.ok_or("pieceControls requires a bound encoder")?;
                let pieces = iterate(&a0)?;
                crate::publisher::mark_pairs(&crate::publisher::piece_controls(&pieces, enc))
            }
            // thinkingMarks(syntax): the text that opens a reply's thinking and those that end it,
            // as the reply syntax reads them, or null (`reply::Syntax::thinking`).
            "thinkingMarks" => {
                let name = crate::jsvalue::to_string(&a0);
                match crate::reply::Syntax::parse(&name).ok().and_then(|s| s.thinking()) {
                    Some((open, ends)) => Value::list(
                        std::iter::once(open)
                            .chain(ends.iter().copied())
                            .map(Value::str)
                            .collect(),
                    ),
                    None => Value::None,
                }
            }
            // publisherCheck(parts, controls, replies, splice): a publisher prompt's length and
            // digest, the past replies it writes as generated, and with `splice` its parts with
            // each kept reply's span as `{reply: i}` (`crate::publisher::check`).
            "publisherCheck" => {
                let enc = self.encoder.ok_or("publisherCheck requires a bound encoder")?;
                let parts = iterate(&a0)?;
                let replies = match a.get(2) {
                    None | Some(Value::Undef) | Some(Value::None) => vec![],
                    Some(v) => iterate(v)?,
                };
                let splice = a.get(3).is_some_and(crate::jsvalue::truthy);
                let cx = self.publisher_cx(enc);
                let mut reads = self.reads.as_ref().map(|reads| reads.borrow_mut());
                let last = reads.as_mut().map(|reads| &mut reads.publisher);
                crate::publisher::check(&parts, a.get(1).unwrap_or(&Value::None), &replies, splice, &cx, last)?
            }
            // Token length of plain text under the bound tokenizer (special-token strings count as text).
            "countTokens" => {
                let enc = self.encoder.ok_or("countTokens requires a bound encoder")?;
                Value::Int(match (&a0, self.projection_cache) {
                    (Value::Str(Text::Heap(s)), Some((cache, true))) => cache.borrow_mut().count(enc, s),
                    (Value::Str(s), _) => enc.try_count_run(s),
                    (Value::Frag(f), _) => enc.try_count_run(&self.frag_text(f)?),
                    (v, _) => enc.try_count_run(&crate::jsvalue::try_to_string(v)?),
                }? as i64)
            }
            // textContent(content): the text laid-out content stands for, as the browser's
            // Node.textContent reads a node: for a template whose model tokenizes one whole string.
            // Both lay content out with the view's run cache during an agent's renders (text
            // tokenized once across renders), else a fresh one.
            "textContent" => {
                let enc = self.encoder.ok_or("textContent requires a bound encoder")?;
                let window = self.window.map(crate::emit::Window::tokens);
                let mut reads = self.reads.as_ref().map(|reads| reads.borrow_mut());
                let last = reads.as_mut().map(|reads| &mut reads.text_content);
                let read = |cache: &mut crate::emit::RunCache| {
                    crate::turns::laid_text(&a0, enc, self.safe_text(), window, &mut None, cache, last, None)
                };
                let laid = match self.projection_cache {
                    Some((cache, enabled)) => {
                        let mut cache = cache.borrow_mut();
                        cache.enabled = enabled;
                        read(&mut cache)?
                    }
                    None => read(&mut crate::emit::RunCache::new(false))?,
                };
                laid.text
            }
            "messagesJson" => {
                let enc = self.encoder.ok_or("messagesJson requires a bound encoder")?;
                let window = self.window.map(crate::emit::Window::tokens);
                match self.projection_cache {
                    Some((cache, enabled)) => {
                        let mut cache = cache.borrow_mut();
                        cache.enabled = enabled;
                        crate::turns::messages_json(
                            &a0,
                            enc,
                            self.safe_text(),
                            window,
                            &self.prog.styles,
                            &self.ancestry,
                            &mut cache,
                        )?
                    }
                    None => crate::turns::messages_json(
                        &a0,
                        enc,
                        self.safe_text(),
                        window,
                        &self.prog.styles,
                        &self.ancestry,
                        &mut crate::emit::RunCache::new(false),
                    )?,
                }
            }
            // A protocol's textual content coercion, with a native-fragment arm.
            "asContent" => {
                if matches!(a0, Value::Frag(_)) {
                    a0
                } else {
                    crate::value::check_size(&a0)?;
                    Value::string(a0.to_py_str())
                }
            }
            // The special token with this text if the tokenizer has one, else the plain text.
            "textOrToken" => match (&a0, a0.as_str().and_then(|t| self.specials.get(t))) {
                (Value::Str(t), Some(Value::Int(id))) => Value::Token(*id as u32, t.to_rc()),
                _ => a0.clone(),
            },
            "isFragment" => Value::Bool(matches!(a0, Value::Frag(_))),
            // `formatNow("%d %b %Y")`: the render clock in strftime format (templates print dates).
            "strftime_now" | "formatNow" => {
                if self.acting && self.effects.is_some() {
                    return err("window handlers read time through harness.now() only");
                }
                // An unknown specifier is an error here; chrono panics when asked to print one.
                let format = a0.as_str().unwrap_or("");
                let items: Vec<_> = chrono::format::StrftimeItems::new(format).collect();
                if items.iter().any(|item| matches!(item, chrono::format::Item::Error)) {
                    crate::observe::clock();
                    return err(format!("formatNow: `{format}` is not a strftime format"));
                }
                // A time zone (`%z`, `%Z`, `%+`) cannot be printed: the render clock has none.
                use std::fmt::Write as _;
                let mut text = String::new();
                if write!(text, "{}", self.now.format_with_items(items.iter())).is_err() {
                    crate::observe::clock();
                    return err(format!(
                        "formatNow: `{format}` cannot be printed (the render clock is UTC with no time zone)"
                    ));
                }
                crate::observe::clock_format(format);
                Value::string(text)
            }
            // Promise combinators (JavaScript semantics: `race` settles and does not cancel).
            "Promise.all" | "Promise.race" | "Promise.any" | "Promise.allSettled" => {
                use crate::effects::Combinator;
                let kind = match name {
                    "Promise.all" => Combinator::All,
                    "Promise.race" => Combinator::Race,
                    "Promise.any" => Combinator::Any,
                    _ => Combinator::AllSettled,
                };
                self.promise_combinator(kind, &a0)
            }
            "Promise.resolve" => self.promise_resolve(a0),
            "Promise.reject" => {
                let msg = crate::jsvalue::to_string(&a0);
                Value::Promise(crate::effects::Promise::settled(crate::effects::Settle::Err(
                    crate::effects::Rejection {
                        text: format!("raise: {msg}"),
                        reason: a0,
                    },
                )))
            }
            "__constAssign" => return err("TypeError: Assignment to constant variable."),
            "JSON.stringify" => self.json_stringify(&a)?,
            "JSON.parse" => self.json_parse(&a)?,
            "structuredClone" => crate::jsbuiltins::structured_clone(&a0)?,
            "Map" | "Set" => crate::jsbuiltins::new_coll(name == "Set", &a0)?,
            "Map.groupBy" => {
                let mut c = crate::value::Coll::new(false);
                let f = a.get(1).cloned().unwrap_or(Value::Undef);
                for (i, x) in iterate(&a0)?.into_iter().enumerate() {
                    let k = self.call_value(&f, vec![x.clone(), Value::Int(i as i64)])?;
                    match c.get(&k).cloned() {
                        Some(Value::List(l)) => l.write()?.push(x),
                        _ => c.insert(k, Value::list(vec![x])),
                    }
                }
                Value::Coll(Rc::new(crate::value::Obj::new(c)))
            }
            "Array.from" => self.array_from(&a)?,
            // `console.log(..)`: a line for whoever watches the app (its trace); it changes nothing.
            n if n
                .strip_prefix("console.")
                .is_some_and(|l| crate::console::level(l).is_some()) =>
            {
                let text = a
                    .iter()
                    .map(|v| match v {
                        Value::Str(s) => s.to_string(),
                        v => match crate::value::check_graph(v, crate::value::MAX_DATA_NESTING) {
                            Ok(()) => v.to_wire().to_string(),
                            Err(crate::value::GraphFault::Cycle) => "[Circular]".to_string(),
                            Err(crate::value::GraphFault::Deep) => "[nested too deeply to print]".to_string(),
                            Err(crate::value::GraphFault::Large) => "[too large to print]".to_string(),
                        },
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                crate::console::push(crate::console::level(&n["console.".len()..]).unwrap(), text);
                Value::Undef
            }
            // `Date.now()`: the instance's clock, in milliseconds. In a handler it is the journal's
            // (`harness.now()`), so a replay reads the same time; in a render, the render's.
            "Date.now" => {
                if self.acting && self.effects.is_some() {
                    return self.harness_method("now", vec![]);
                }
                crate::observe::clock();
                Value::Int(self.now.and_utc().timestamp_millis())
            }
            "__jinjaRuntime" => self.jinja_register(a)?,
            n if n.starts_with("\0jinja_") => self.jinja_builtin(n, a)?,
            n if n.contains('.')
                || matches!(
                    n,
                    "String"
                        | "Number"
                        | "Boolean"
                        | "parseInt"
                        | "parseFloat"
                        | "isNaN"
                        | "isFinite"
                        | "Error"
                        | "TypeError"
                        | "RangeError"
                        | "SyntaxError"
                        | "ReferenceError"
                        | "URIError"
                        | "EvalError"
                        | "Array"
                        | "__arrayFill"
                        | "isPlainObject"
                        | "formatJSON"
                        | "formatPythonValue"
                        | "formatPythonRepr"
                        | "trimChars"
                        | "trimStartChars"
                        | "trimEndChars"
                        | "capitalize"
                        | "titleCase"
                ) =>
            {
                // A function of text or of numbers asks an object argument for its text or its
                // number (`primitive`).
                let text = matches!(n, "String" | "parseInt" | "parseFloat");
                let number = n.starts_with("Math.") || matches!(n, "Number" | "isNaN" | "isFinite");
                if (text || number) && a.iter().any(|v| matches!(v, Value::Map(_) | Value::List(_))) {
                    let a = a.iter().map(|v| self.primitive(v, text)).collect::<RResult<Vec<_>>>()?;
                    js_global(n, &a)?
                } else {
                    js_global(n, &a)?
                }
            }
            _ => {
                return err(match crate::migrate::function(name) {
                    Some(hint) => {
                        format!("ReferenceError: {name} is not defined (Python/Jinja `{name}(..)`: use {hint})")
                    }
                    None => match crate::migrate::platform(name) {
                        Some(hint) => format!("ReferenceError: {name} is not defined ({hint})"),
                        None => format!("ReferenceError: {name} is not defined"),
                    },
                });
            }
        })
    }

    pub(crate) fn method(&mut self, recv: &Value, name: &str, args: Vec<Value>) -> RResult<Value> {
        let function = self.get_prop(recv, name)?;
        self.call_with_receiver(&function, recv.clone(), args)
    }

    pub(crate) fn intrinsic_method(
        &mut self,
        owner: crate::value::Prototype,
        recv: &Value,
        name: &str,
        a: Vec<Value>,
    ) -> RResult<Value> {
        use crate::value::Prototype;
        let (recv, a) = self.asked(owner, recv, name, a)?;
        let recv = &recv;
        match owner {
            Prototype::Object => self.object_method(recv, name, &a),
            Prototype::Error => self.error_string(recv),
            Prototype::Array => {
                if let Value::List(l) = recv
                    && name == "join"
                    && has_tokens(&l.read())
                {
                    return join_tokens(&l.read().clone(), &a.first().cloned().unwrap_or(Value::str(",")));
                }
                self.array_method(recv, name, a)
            }
            Prototype::Map | Prototype::Set => match recv {
                Value::Coll(c) if c.read().set == (owner == Prototype::Set) => self.coll_method(recv, c, name, a),
                _ => err(format!(
                    "TypeError: {owner:?}.prototype.{name} called on incompatible receiver"
                )),
            },
            Prototype::RegExp => {
                if name == "toString" {
                    if !recv.is_object() {
                        return err("TypeError: RegExp.toString requires an object");
                    }
                    let source = self.get_prop(recv, "source")?;
                    let flags = self.get_prop(recv, "flags")?;
                    return Ok(Value::string(format!(
                        "/{}/{}",
                        crate::jsvalue::try_to_string(&source)?,
                        crate::jsvalue::try_to_string(&flags)?
                    )));
                }
                match recv {
                    Value::Regex(re) => self.regex_method(re, name, &a),
                    _ => err("TypeError: RegExp method called on incompatible receiver"),
                }
            }
            Prototype::Number | Prototype::Boolean => {
                let valid = match owner {
                    Prototype::Number => {
                        matches!(recv, Value::Int(_) | Value::Float(_) | Value::BigInt(_))
                    }
                    _ => matches!(recv, Value::Bool(_)),
                };
                if !valid {
                    return err(format!("TypeError: {owner:?} method called on incompatible receiver"));
                }
                self.primitive_method(recv, name, &a)?
                    .ok_or_else(|| not_a_function(crate::jsvalue::type_of(recv), name))
            }
            Prototype::String => {
                if matches!(recv, Value::None | Value::Undef) {
                    return err("TypeError: String method called on null or undefined");
                }
                if matches!(name, "toString" | "valueOf") && !matches!(recv, Value::Str(_)) {
                    return err("TypeError: String method called on incompatible receiver");
                }
                let s = match recv {
                    Value::Str(s) => s.clone(),
                    recv => crate::value::Text::from(crate::jsvalue::try_to_string(recv)?),
                };
                let first = a.first().unwrap_or(&Value::Undef);
                if matches!(
                    name,
                    "match" | "matchAll" | "search" | "replace" | "replaceAll" | "split"
                ) && (matches!(first, Value::Regex(_))
                    || matches!(name, "match" | "matchAll" | "search") && !matches!(first, Value::Undef))
                {
                    self.str_regex_method(&s, name, &a)
                } else if matches!(name, "match" | "matchAll" | "search") {
                    // With no pattern JavaScript matches the empty one (`"abc".match()` is `[""]`).
                    self.str_regex_method(&s, name, &[Value::str("")])
                } else {
                    self.string_method(&s, name, &a)
                }
            }
            Prototype::Promise => {
                if self.initializing > 0 {
                    return err("Promise reactions belong in component effects or handlers, not module initializers");
                }
                if matches!(recv, Value::Promise(_)) {
                    self.promise_method(recv, name, a)
                } else {
                    err("TypeError: Promise method called on incompatible receiver")
                }
            }
            Prototype::Function => {
                if name == "toString" {
                    return err("Function source formatting is not supported");
                }
                if !recv.is_callable() {
                    return err("TypeError: Function method called on incompatible receiver");
                }
                let this = a.first().cloned().unwrap_or(Value::Undef);
                let rest = if name == "apply" {
                    match a.get(1) {
                        None | Some(Value::None | Value::Undef) => vec![],
                        Some(value) => {
                            if !value.is_object() {
                                return err("TypeError: CreateListFromArrayLike called on non-object");
                            }
                            self.array_like_values(value)?
                        }
                    }
                } else {
                    a.into_iter().skip(1).collect()
                };
                if name == "bind" {
                    Ok(Value::Bound(Rc::new((recv.clone(), this, rest))))
                } else {
                    self.call_with_receiver(recv, this, rest)
                }
            }
            Prototype::Fragment => self.fragment_method(recv, name, a),
        }
    }

    fn fragment_method(&mut self, recv: &Value, name: &str, a: Vec<Value>) -> RResult<Value> {
        let a0 = a.first().cloned().unwrap_or(Value::Undef);
        if let Some(ids) = token_run(recv) {
            let index = |v: &Value| match v {
                Value::Int(i) => Some(*i),
                Value::Float(f) => Some(*f as i64),
                _ => None,
            };
            let n = ids.len() as i64;
            let clamp = |i: i64| (if i < 0 { i + n } else { i }).clamp(0, n) as usize;
            match name {
                "at" => {
                    let i = index(&a0).unwrap_or(0);
                    let j = if i < 0 { i + n } else { i };
                    return Ok(if (0..n).contains(&j) {
                        Value::Int(ids[j as usize] as i64)
                    } else {
                        Value::Undef
                    });
                }
                "slice" => {
                    let lo = a.first().and_then(index).map_or(0, clamp);
                    let hi = a.get(1).and_then(index).map_or(ids.len(), clamp);
                    let part: Rc<[u32]> = if lo < hi {
                        ids[lo..hi].into()
                    } else {
                        Rc::from(Vec::new())
                    };
                    return Ok(Value::Frag(Rc::new(vec![Item::Tokens(part, Rc::from(Vec::new()))])));
                }
                "includes" => {
                    return Ok(Value::Bool(
                        index(&a0).is_some_and(|t| ids.iter().any(|&x| x as i64 == t)),
                    ));
                }
                _ => {}
            }
        }
        match recv {
            // A token fragment trims like the string it stands for: tokens are never whitespace.
            Value::Frag(f) if matches!(name, "trim" | "trimStart" | "trimEnd") => {
                let (l, r) = (name != "trimEnd", name != "trimStart");
                let mut v: Vec<Item> = f.iter().cloned().collect();
                if l {
                    while let Some(Item::Text(t)) = v.first() {
                        let t2 = t.trim_start();
                        if t2.is_empty() {
                            v.remove(0);
                        } else {
                            v[0] = Item::Text(Rc::from(t2));
                            break;
                        }
                    }
                }
                if r {
                    while let Some(Item::Text(t)) = v.last() {
                        let t2 = t.trim_end();
                        let n = v.len() - 1;
                        if t2.is_empty() {
                            v.pop();
                        } else {
                            v[n] = Item::Text(Rc::from(t2));
                            break;
                        }
                    }
                }
                Ok(Value::Frag(Rc::new(v)))
            }
            // Read-only questions about a fragment look at the text it stands for (tokens as their text).
            Value::Frag(f) if matches!(name, "startsWith" | "endsWith" | "includes" | "indexOf" | "lastIndexOf") => {
                let flat = Value::string(self.frag_text(f)?);
                self.method(&flat, name, a)
            }
            Value::Undef | Value::None => err(format!(
                "TypeError: Cannot read properties of {} (reading '{name}')",
                crate::jsvalue::to_string(recv)
            )),
            other => err(not_a_function(crate::jsvalue::type_of(other), name)),
        }
    }
}

/// Intrinsic names are deliberately resolved only after every app binding.
fn intrinsic(name: &str) -> Value {
    const FUNCTIONS: &[&str] = &[
        "Math",
        "JSON",
        "Object",
        "Array",
        "Number",
        "String",
        "Boolean",
        "Promise",
        "Map",
        "Set",
        "RegExp",
        "Function",
        "Date",
        "WeakMap",
        "WeakSet",
        "Error",
        "TypeError",
        "RangeError",
        "SyntaxError",
        "ReferenceError",
        "URIError",
        "EvalError",
        "parseInt",
        "parseFloat",
        "isNaN",
        "isFinite",
        "structuredClone",
        "console",
    ];
    match name {
        "NaN" => Value::Float(f64::NAN),
        "Infinity" => Value::Float(f64::INFINITY),
        _ => match FUNCTIONS.iter().find(|known| **known == name) {
            Some(known) => Value::Native((*known).into()),
            None => Value::Undef,
        },
    }
}

// ---------------- value helpers ----------------

/// `TypeError: string.strip is not a function`, with the JavaScript to write for a Python method.
pub(crate) fn not_a_function(kind: &str, name: &str) -> String {
    match crate::migrate::method(name) {
        Some(hint) => format!("TypeError: {kind}.{name} is not a function (Python `.{name}()`: use {hint})"),
        None => format!("TypeError: {kind}.{name} is not a function"),
    }
}

pub(crate) fn not_a_function_msg(recv: &Value, name: &str) -> String {
    not_a_function(
        if matches!(recv, Value::List(_)) {
            "array"
        } else {
            crate::jsvalue::type_of(recv)
        },
        name,
    )
}

/// How deeply child lists nest (`{[[x]]}`), as `JSON.stringify` nests.
pub const MAX_CHILD_NESTING: usize = 400;

/// React-style child rendering: strings as text, numbers as JavaScript prints them, arrays spliced,
/// fragments replayed; true/false/null/undefined render nothing; objects are an error. A list
/// inside itself is a TypeError, and lists nested past `MAX_CHILD_NESTING` a RangeError (where
/// React's recursion would exhaust the stack), as are lists that share so much that they come to
/// more children than there is time to go through.
pub fn emit_child(v: &Value, out: &mut dyn Out) -> RResult<()> {
    check_children(v)?;
    emit_checked(v, out)
}

/// `emit_child` of a value that is not needed again: what only it holds is moved.
pub(crate) fn emit_owned(v: Value, out: &mut dyn Out) -> RResult<()> {
    check_children(&v)?;
    emit_last(v, out)
}

/// `Err` for lists that cannot be gone through child by child.
pub(crate) fn check_children(v: &Value) -> RResult<()> {
    use crate::value::GraphFault;
    if !matches!(v, Value::List(_)) {
        return Ok(());
    }
    match crate::value::check_graph(v, MAX_CHILD_NESTING) {
        Ok(()) => Ok(()),
        Err(GraphFault::Cycle) => err("TypeError: a child list contains itself (a circular structure cannot render)"),
        Err(GraphFault::Deep) => err(format!(
            "RangeError: child lists nest more than {MAX_CHILD_NESTING} levels"
        )),
        Err(GraphFault::Large) => err(crate::value::too_large()),
    }
}

/// `emit_checked` of a value that is not needed again.
pub(crate) fn emit_last(v: Value, out: &mut dyn Out) -> RResult<()> {
    match v {
        Value::Frag(items) => match Rc::try_unwrap(items) {
            Ok(items) => out.take(items),
            Err(items) => out.replay(&items),
        },
        Value::List(list) if Rc::strong_count(&list) == 1 => stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
            list.take_items().into_iter().try_for_each(|x| {
                emit_last(x, out)?;
                out.room()
            })
        }),
        v => emit_checked(&v, out),
    }
}

/// `emit_child` of a value that `check_children` has passed, or a child of one.
pub(crate) fn emit_checked(v: &Value, out: &mut dyn Out) -> RResult<()> {
    match v {
        Value::Str(s) => out.text_rc(&s.to_rc()),
        // Numbers print as JavaScript does (`2.0` is `2`).
        Value::Int(_) | Value::BigInt(_) | Value::Float(_) => out.text(&crate::jsvalue::to_string(v)),
        Value::Bool(_) | Value::None | Value::Undef => {}
        Value::List(l) => stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || {
            l.read().iter().try_for_each(|x| {
                emit_checked(x, out)?;
                out.room()
            })
        })?,
        Value::Frag(f) => out.replay(f)?,
        Value::Token(id, _) => out.tok(*id),
        other => {
            return err(format!(
                "an object is not a valid child (use JSON.stringify(x) or String(x) to print a {})",
                other.type_name()
            ));
        }
    }
    Ok(())
}

/// A run of exact token ids (a model turn's `ids`: one laid-out `Tokens` item, no spans). It reads
/// like a list of ids (`length`, `[i]`, `at`, `slice`, `includes`, iteration) without one value per id.
pub fn token_run(v: &Value) -> Option<&Rc<[u32]>> {
    match v {
        Value::Frag(f) => match f.as_slice() {
            [Item::Tokens(ids, spans)] if spans.is_empty() => Some(ids),
            _ => None,
        },
        _ => None,
    }
}

pub fn get_attr(v: &Value, k: &str) -> RResult<Value> {
    crate::observe::field(v, k);
    if let Value::Native(ns) = v {
        if let Some(v) = crate::jsbuiltins::global_constant(ns, k) {
            return Ok(v);
        }
        if let Some(function) = crate::jsbuiltins::global_function(ns, k) {
            return Ok(Value::Native(function.into()));
        }
        if k == "name" {
            return Ok(Value::string(ns.rsplit('.').next().unwrap_or(ns).to_string()));
        }
    }

    if k == "length"
        && let Some(ids) = token_run(v)
    {
        return Ok(Value::Int(ids.len() as i64));
    }
    match v {
        Value::Map(m) => Ok(match m.read().get(k) {
            Some(x) => x.clone(),
            None => crate::intrinsic::member(v, k).unwrap_or(Value::Undef),
        }),
        Value::Str(s) if k == "length" => Ok(Value::Int(s.char_count() as i64)),
        // tok.x.text: the token's string, for inspecting data (never emitted as text by itself)
        Value::Token(id, s) => Ok(match k {
            "text" => Value::Str(s.into()),
            "id" => Value::Int(*id as i64),
            _ => Value::Undef,
        }),
        Value::List(l) if k == "length" => Ok(Value::Int(l.read().len() as i64)),
        Value::Coll(c) if k == "size" => Ok(Value::Int(c.read().len() as i64)),
        Value::Regex(r) => Ok(match k {
            "source" => Value::str(&r.source),
            "flags" => Value::str(&r.flags),
            "global" => Value::Bool(r.global),
            "ignoreCase" => Value::Bool(r.flags.contains('i')),
            "multiline" => Value::Bool(r.flags.contains('m')),
            "dotAll" => Value::Bool(r.flags.contains('s')),
            "unicode" => Value::Bool(r.flags.contains('u')),
            "sticky" | "hasIndices" | "unicodeSets" => Value::Bool(false),
            "lastIndex" => Value::Int(r.last_index.get() as i64),
            _ => crate::intrinsic::member(v, k).unwrap_or(Value::Undef),
        }),
        Value::Undef | Value::None => err(format!(
            "TypeError: Cannot read properties of {} (reading '{}')",
            crate::jsvalue::to_string(v),
            k
        )),
        _ => Ok(crate::intrinsic::member(v, k).unwrap_or(Value::Undef)),
    }
}

/// `base[k] = v`.
fn set_prop(base: &Value, k: &Value, v: Value) -> RResult<()> {
    crate::value::note_write(base, &v);
    match base {
        Value::Map(m) => {
            // The key may be the object itself: its text comes before the object is taken to be changed.
            let key = Rc::from(crate::jsvalue::to_string(k));
            let mut w = m.write()?;
            crate::jsvalue::obj_insert(&mut w, key, v);
            Ok(())
        }
        Value::List(l) => {
            if matches!(k, Value::Str(s) if &**s == "length") {
                let n = crate::jsvalue::to_number(&v);
                if n.fract() != 0.0 || n < 0.0 || n > u32::MAX as f64 {
                    return err("RangeError: Invalid array length");
                }
                if n as usize > l.read().len() {
                    return err("arrays cannot be lengthened by setting length (sparse arrays are not supported)");
                }
                l.write()?.truncate(n as usize);
                return Ok(());
            }
            let Some(i) = crate::jsvalue::array_index_of(k) else {
                return err(format!(
                    "cannot set property '{}' on an array (arrays hold only their items)",
                    crate::jsvalue::to_string(k)
                ));
            };
            let mut l = l.write()?;
            if i < l.len() {
                l[i] = v;
            } else if i == l.len() {
                l.push(v);
            } else {
                return err(format!(
                    "cannot set index {i} of an array of length {} (sparse arrays are not supported)",
                    l.len()
                ));
            }
            Ok(())
        }
        Value::Undef | Value::None => err(format!(
            "TypeError: Cannot set properties of {} (setting '{}')",
            crate::jsvalue::to_string(base),
            crate::jsvalue::to_string(k)
        )),
        Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::BigInt(_) | Value::Bool(_) => err(format!(
            "TypeError: Cannot create property '{}' on {} '{}'",
            crate::jsvalue::to_string(k),
            crate::jsvalue::type_of(base),
            crate::jsvalue::to_string(base)
        )),
        other => err(format!(
            "TypeError: cannot set property '{}' on a {}",
            crate::jsvalue::to_string(k),
            other.type_name()
        )),
    }
}

/// The values `for..of` and `...` visit: array items, string characters.
pub fn iterate(v: &Value) -> RResult<Vec<Value>> {
    match v {
        Value::List(l) => Ok(l.read().clone()),
        // A Map yields its [key, value] entries; a Set its values.
        Value::Coll(c) => {
            let c = c.read();
            Ok(if c.set {
                c.iter().map(|(k, _)| k.clone()).collect()
            } else {
                c.iter().map(|(k, v)| Value::list(vec![k.clone(), v.clone()])).collect()
            })
        }
        Value::Str(s) => {
            crate::jsvalue::bulk_array(s.char_count())?;
            Ok(s.chars().map(|c| Value::string(c.to_string())).collect())
        }
        Value::Frag(_) if token_run(v).is_some() => {
            Ok(token_run(v).unwrap().iter().map(|&t| Value::Int(t as i64)).collect())
        }
        Value::Undef | Value::None => err(format!("TypeError: {} is not iterable", crate::jsvalue::to_string(v))),
        _ => err(format!("TypeError: {} is not iterable", crate::jsvalue::type_of(v))),
    }
}

pub fn binop(op: BinOp, a: &Value, b: &Value) -> RResult<Value> {
    use crate::jsvalue as js;
    use Value::*;
    Ok(match op {
        // Tokens and text concatenate into a fragment (a token is never text). Other values are
        // not silently printed into a prompt: convert them first (`String(x)`, `JSON.stringify(x)`).
        BinOp::Add if matches!(a, Token(..) | Frag(_)) || matches!(b, Token(..) | Frag(_)) => {
            // (Of both, before either is copied: a string made of parts is only now joined.)
            let weight = |v: &Value| match v {
                Frag(items) => crate::emit::weight_of(items),
                Str(s) => crate::emit::ITEM.saturating_add(s.len()),
                _ => crate::emit::ITEM,
            };
            crate::emit::room_for(weight(a).saturating_add(weight(b)))?;
            let len = |v: &Value| if let Frag(items) = v { items.len() } else { 1 };
            let mut items = Vec::with_capacity(len(a) + len(b));
            for v in [a, b] {
                match v {
                    Token(id, _) => items.push(crate::emit::Item::Tok(*id)),
                    Frag(f) => items.extend(f.iter().cloned()),
                    Str(s) => items.push(crate::emit::Item::Text(s.to_rc())),
                    o => {
                        return err(format!(
                            "TypeError: cannot add {} to a token fragment (convert it with String(x) first)",
                            js::to_string(o).chars().take(40).collect::<String>()
                        ));
                    }
                }
            }
            Frag(Rc::new(items))
        }
        BinOp::Add => js::add(a, b)?,
        BinOp::Sub => js::arith('-', a, b),
        BinOp::Mul => js::arith('*', a, b),
        BinOp::Div => js::arith('/', a, b),
        BinOp::Mod => js::arith('%', a, b),
        BinOp::Eq => Bool(js::loose_eq(a, b)),
        BinOp::Ne => Bool(!js::loose_eq(a, b)),
        BinOp::StrictEq => Bool(js::strict_eq(a, b)),
        BinOp::StrictNe => Bool(!js::strict_eq(a, b)),
        BinOp::Lt => Bool(js::compare("<", a, b)),
        BinOp::Le => Bool(js::compare("<=", a, b)),
        BinOp::Gt => Bool(js::compare(">", a, b)),
        BinOp::Ge => Bool(js::compare(">=", a, b)),
        BinOp::In => Bool(js::has(b, a)?),
        BinOp::Pow => js::arith('^', a, b),
        BinOp::BitAnd => Int((js::to_int32(a) & js::to_int32(b)) as i64),
        BinOp::BitOr => Int((js::to_int32(a) | js::to_int32(b)) as i64),
        BinOp::BitXor => Int((js::to_int32(a) ^ js::to_int32(b)) as i64),
        BinOp::Shl => Int(js::to_int32(a).wrapping_shl(js::to_uint32(b) & 31) as i64),
        BinOp::Shr => Int((js::to_int32(a) >> (js::to_uint32(b) & 31)) as i64),
        BinOp::UShr => Int((js::to_uint32(a) >> (js::to_uint32(b) & 31)) as i64),
        // Both lexical classes and intrinsic constructor aliases are runtime values.
        BinOp::InstanceOf if matches!(b, Class(_)) => {
            let Class(c) = b else { unreachable!() };
            Bool(matches!(a, Map(m) if m.class().is_some_and(|k| k.is_a(c))))
        }
        BinOp::InstanceOf => {
            let Native(name) = b else {
                return err("TypeError: Right-hand side of instanceof is not callable");
            };
            Bool(match &**name {
                "Array" => matches!(a, List(_)),
                "Object" => matches!(
                    a,
                    List(_) | Map(_) | Regex(_) | Native(_) | Lambda(..) | Func(_) | Setter(_) | Promise(_)
                ),
                "Function" => matches!(a, Native(_) | Lambda(..) | Func(_) | Setter(_)),
                "RegExp" => matches!(a, Regex(_)),
                "Promise" => matches!(a, Promise(_)),
                "Error" => matches!(a, Map(m) if m.class().is_some_and(|c| c.error_kind().is_some())),
                "TypeError" | "RangeError" | "SyntaxError" | "ReferenceError" | "URIError" | "EvalError"
                | "AggregateError" | "AbortError" | "TimeoutError" => {
                    matches!(a, Map(m) if m.class().is_some_and(|c| c.is_a(&error_class(name))))
                }
                "Map" => matches!(a, Coll(c) if !c.read().set),
                "Set" => matches!(a, Coll(c) if c.read().set),
                "String" | "Number" | "Boolean" | "Date" | "WeakMap" | "WeakSet" => false,
                other => {
                    return err(format!(
                        "TypeError: Right-hand side of 'instanceof' is not callable (`{other}` is not a built-in constructor)"
                    ));
                }
            })
        }
    })
}

fn strip_set(s: &str, chars: Option<&str>, left: bool, right: bool) -> String {
    let pred = |c: char| match chars {
        Some(cs) => cs.contains(c),
        // ECMAScript white space and line terminators.
        None => crate::jsvalue::is_js_space(c),
    };
    let mut t = s;
    if left {
        t = t.trim_start_matches(pred);
    }
    if right {
        t = t.trim_end_matches(pred);
    }
    t.to_string()
}

/// JavaScript globals: `Math.*`, `Object.*`, `JSON.*`, `Array.*`, `Number.*`, `String(..)`, `parseInt`, ...
fn js_global(name: &str, a: &[Value]) -> RResult<Value> {
    use crate::jsvalue as js;
    let a0 = a.first().cloned().unwrap_or(Value::Undef);
    if let Some(v) = crate::jsbuiltins::math(name, a) {
        return Ok(v);
    }
    if let Some(r) = crate::jsbuiltins::object_global(name, a) {
        return r;
    }
    Ok(match name {
        "Math.random" => {
            return err("Math.random() would make renders non-deterministic; use await harness.random() in a handler");
        }
        "Array.isArray" => Value::Bool(matches!(a0, Value::List(_))),
        // A plain object (not an array, string, fragment, token or null).
        "isPlainObject" => Value::Bool(matches!(a0, Value::Map(_))),
        "Array.of" => Value::list(a.to_vec()),
        "Number.isInteger" => Value::Bool(
            matches!(a0, Value::Int(_)) || matches!(a0, Value::Float(f) if f.fract() == 0.0 && f.is_finite()),
        ),
        "Number.isFinite" => {
            Value::Bool(matches!(a0, Value::Int(_) | Value::Float(_)) && js::to_number(&a0).is_finite())
        }
        "isFinite" => Value::Bool(js::to_number(&a0).is_finite()),
        "Number.isNaN" => Value::Bool(matches!(a0, Value::Float(f) if f.is_nan())),
        "isNaN" => Value::Bool(js::to_number(&a0).is_nan()),
        "Number.parseFloat" | "parseFloat" => crate::jsbuiltins::parse_float(&a0),
        "Number.parseInt" | "parseInt" => crate::jsbuiltins::parse_int(&a0, a.get(1)),
        "Error" | "TypeError" | "RangeError" | "SyntaxError" | "ReferenceError" | "URIError" | "EvalError" => {
            let message = if matches!(a0, Value::Undef) {
                String::new()
            } else {
                js::to_string(&a0)
            };
            let e = make_error(name, &message, None, None);
            if let (Value::Map(m), Some(Value::Map(o))) = (&e, a.get(1))
                && let Some(c) = o.read().get("cause")
            {
                m.ext()
                    .unwrap()
                    .hidden
                    .borrow_mut()
                    .insert(Rc::from("cause"), c.clone());
            }
            e
        }
        // Text helpers for exact output (the official templates print Python-formatted values).
        // `formatJSON(value, {indent, separators: [item, key], ascii, sortKeys})`: JSON text with
        // explicit formatting; defaults ", " / ": " (item / key separators), "," with an indent.
        "formatJSON" => {
            let format = crate::value::JsonFormat::read(|name| match a.get(1) {
                Some(Value::Map(m)) => m.read().get(name).cloned(),
                _ => None,
            })?;
            // The same bounds as JSON.stringify: a value that contains itself, or nests past 400
            // levels, is an error and never a native recursion without end.
            match crate::value::check_graph(&a0, 400) {
                Ok(()) => {}
                Err(crate::value::GraphFault::Cycle) => {
                    return err("TypeError: Converting circular structure to JSON");
                }
                Err(crate::value::GraphFault::Deep) => return err("RangeError: JSON nesting exceeds 400 levels"),
                Err(crate::value::GraphFault::Large) => return err(crate::value::too_large()),
            }
            Value::string(format.text(&a0)?)
        }
        // The text the official (Python) templates print for a value: `True`, `None`, `1.0`, `{'a': 1}`.
        // `str(x)`. Laid-out text (a fragment, e.g. a template app's screen) is its own text: it
        // passes through, keeping its tokens and spans.
        "formatPythonValue" => match a0 {
            Value::Frag(_) => a0,
            _ => {
                crate::value::check_size(&a0)?;
                Value::string(a0.to_py_str())
            }
        },
        "formatPythonRepr" => {
            crate::value::check_size(&a0)?;
            let mut s = String::new();
            a0.py_repr(&mut s);
            Value::string(s)
        }
        // `trimChars(s, chars)` etc.: strip any of `chars` (whitespace if omitted) from the ends.
        "trimChars" | "trimStartChars" | "trimEndChars" => {
            let chars = a
                .get(1)
                .filter(|c| !matches!(c, Value::Undef | Value::None))
                .map(js::to_string);
            Value::string(strip_set(
                &js::to_string(&a0),
                chars.as_deref(),
                name != "trimEndChars",
                name != "trimStartChars",
            ))
        }
        // First character upper case, the rest lower case; and every word so.
        "capitalize" => {
            let s = js::to_string(&a0);
            let mut c = s.chars();
            Value::string(match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            })
        }
        "titleCase" => {
            let mut out = String::new();
            let mut prev_cased = false;
            for ch in js::to_string(&a0).chars() {
                if ch.is_alphabetic() {
                    if prev_cased {
                        out.extend(ch.to_lowercase())
                    } else {
                        out.extend(ch.to_uppercase())
                    }
                    prev_cased = true;
                } else {
                    out.push(ch);
                    prev_cased = false;
                }
            }
            Value::string(out)
        }
        "Number" => js::number(js::to_number(&a0)),
        "String" => Value::string(js::try_to_string(&a0)?),
        "Boolean" => Value::Bool(js::truthy(&a0)),
        other => return err(format!("unknown function `{other}`")),
    })
}

/// What a value is if it cannot cross an instance boundary as JSON (`<Mount>` props), else `None`.
/// The walk is iterative and visits each container once; a cycle, or nesting past
/// `MAX_DATA_NESTING`, is refused as state is.
fn not_json(v: &Value) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut work = vec![v.clone()];
    while let Some(v) = work.pop() {
        match &v {
            Value::Method(_)
            | Value::Native(_)
            | Value::Lambda(..)
            | Value::Func(_)
            | Value::Bound(_)
            | Value::Setter(_) => return Some("a function".into()),
            Value::Frag(_) => return Some("markup".into()),
            Value::Token(..) => return Some("a special token".into()),
            Value::Promise(_) => return Some("a promise".into()),
            Value::Regex(_) => return Some("a regular expression".into()),
            // Reversed: the first offending item (in order) is the one named.
            Value::List(l) if seen.insert(Rc::as_ptr(l) as usize) => work.extend(l.read().iter().rev().cloned()),
            Value::Map(m) if seen.insert(Rc::as_ptr(m) as usize) => work.extend(m.read().values().rev().cloned()),
            _ => {}
        }
    }
    if seen.is_empty() {
        return None;
    }
    match crate::value::check_graph(v, crate::value::MAX_DATA_NESTING) {
        Ok(()) => None,
        Err(crate::value::GraphFault::Cycle) => Some("a value that contains itself".into()),
        Err(crate::value::GraphFault::Deep) => Some(format!(
            "nested more than {} levels deep",
            crate::value::MAX_DATA_NESTING
        )),
        Err(crate::value::GraphFault::Large) => Some(format!("more than {} values", crate::value::MAX_TREE_VALUES)),
    }
}

// ---------------- classes ----------------

/// A member read without calling anything (`read_path`, compound assignment): own data, a private
/// member, an own non-enumerable property, a class's static; else `jsvalue::index`.
fn member_read(v: &Value, k: &Value) -> RResult<Value> {
    if let Value::Map(m) = v
        && let (Some(e), Value::Str(name)) = (m.ext(), k)
        && !m.read().contains_key(&**name)
        && let Some(x) = e.hidden.borrow().get(&**name)
    {
        return Ok(x.clone());
    }
    if let Value::Class(c) = v {
        let name = crate::jsvalue::to_string(k);
        return Ok(static_member(c, &name).unwrap_or(Value::Undef));
    }
    crate::jsvalue::index(v, k)
}

/// A class's static member, own or inherited (static members are inherited along `extends`).
fn static_member(c: &Rc<crate::value::Class>, name: &str) -> Option<Value> {
    let mut k = Some(c.clone());
    while let Some(x) = k {
        if let Some(v) = x.statics.read().get(name) {
            return Some(
                if x.static_methods
                    .get(name)
                    .is_some_and(|f| crate::jsvalue::strict_eq(f, v))
                {
                    method_value(v.clone(), x.clone())
                } else {
                    v.clone()
                },
            );
        }
        k = x.parent.clone();
    }
    if name == "name" {
        return Some(Value::str(&c.name));
    }
    None
}

/// The built-in error class `kind` (`Error`, `TypeError`, ..): what `extends Error` extends.
pub(crate) fn error_class(kind: &str) -> Rc<crate::value::Class> {
    thread_local! { static CLASSES: std::cell::RefCell<HashMap<String, Rc<crate::value::Class>>> = Default::default(); }
    CLASSES.with(|c| {
        if let Some(x) = c.borrow().get(kind) {
            return x.clone();
        }
        let parent = (kind != "Error").then(|| error_class("Error"));
        let x = Rc::new(crate::value::Class {
            definition: None,
            name: Rc::from(kind),
            parent,
            error: Some(Rc::from(kind)),
            ctor: None,
            methods: Map::default(),
            getters: Map::default(),
            setters: Map::default(),
            fields: vec![],
            private_members: Default::default(),
            private_statics: Rc::new(crate::value::Obj::frozen(Map::default())),
            static_methods: Map::default(),
            statics: Rc::new(crate::value::Obj::frozen(Map::default())),
            static_getters: Map::default(),
            static_setters: Map::default(),
            simple_props: false,
        });
        c.borrow_mut().insert(kind.to_string(), x.clone());
        x
    })
}

/// An error, as JavaScript's are: an instance of the built-in class `kind`, its `message` and
/// `stack` own but not enumerable (`Object.keys(e)` is `[]`, `JSON.stringify(e)` is `"{}"`).
pub(crate) fn make_error(kind: &str, message: &str, stack: Option<String>, value: Option<Value>) -> Value {
    let class = error_class(kind);
    let obj = crate::value::Obj::instance(Map::default(), class);
    {
        let e = obj.ext().unwrap();
        let mut h = e.hidden.borrow_mut();
        h.insert(Rc::from("message"), Value::str(message));
        if let Some(s) = stack {
            h.insert(Rc::from("stack"), Value::string(s));
        }
        if let Some(v) = value {
            h.insert(Rc::from("value"), v);
        }
    }
    Value::Map(Rc::new(obj))
}

fn is_error_kind(name: &str) -> bool {
    matches!(
        name,
        "Error" | "TypeError" | "RangeError" | "SyntaxError" | "ReferenceError" | "URIError" | "EvalError"
    )
}

impl Interp<'_> {
    /// Class declarations keep private slots separate from public property names.
    pub(crate) fn build_class(
        &mut self,
        def: &crate::ast::ClassDef,
        definition: Option<Rc<crate::ast::ClassDef>>,
        parent_val: Option<Value>,
        mut make_lambda: impl FnMut(&mut Self, &Rc<Lambda>) -> RResult<Value>,
    ) -> RResult<Value> {
        use crate::ast::MemberKind;
        use crate::value::{Class, Field, PrivateMember};
        let parent = match parent_val {
            None => None,
            Some(Value::Class(c)) => Some(c),
            Some(Value::Native(n)) if is_error_kind(&n) => Some(error_class(&n)),
            Some(other) => {
                return err(format!(
                    "TypeError: Class extends value {} is not a constructor",
                    crate::jsvalue::to_string(&other)
                ));
            }
        };
        let ctor = def.ctor.as_ref().map(|l| make_lambda(self, l)).transpose()?;
        let (
            mut methods,
            mut getters,
            mut setters,
            mut statics,
            mut static_methods,
            mut static_getters,
            mut static_setters,
        ) = (
            Map::default(),
            Map::default(),
            Map::default(),
            Map::default(),
            Map::default(),
            Map::default(),
            Map::default(),
        );
        let mut private_members: crate::hash::HashMap<Rc<str>, PrivateMember> = Default::default();
        let mut fields = vec![];
        let mut static_fields = vec![];
        for member in &def.members {
            let value = member.value.as_ref().map(|l| make_lambda(self, l)).transpose()?;
            if member.private {
                let slot = private_members.entry(member.key.clone()).or_default();
                if (slot.field || slot.method.is_some())
                    || ((slot.get.is_some() || slot.set.is_some())
                        && (slot.is_static != member.is_static
                            || !matches!(member.kind, MemberKind::Get | MemberKind::Set)))
                {
                    return err(format!("SyntaxError: duplicate private member {}", member.key));
                }
                slot.is_static = member.is_static;
                match member.kind {
                    MemberKind::Field => slot.field = true,
                    MemberKind::Method => slot.method = value.clone(),
                    MemberKind::Get => {
                        if slot.get.is_some() {
                            return err("SyntaxError: duplicate private getter");
                        }
                        slot.get = value.clone();
                    }
                    MemberKind::Set => {
                        if slot.set.is_some() {
                            return err("SyntaxError: duplicate private setter");
                        }
                        slot.set = value.clone();
                    }
                }
            }
            match (member.kind, member.is_static, member.private) {
                (MemberKind::Field, false, private) => fields.push(Field {
                    name: member.key.clone(),
                    init: value,
                    private,
                }),
                (MemberKind::Field, true, private) => static_fields.push((member.key.clone(), value, private)),
                (_, _, true) => {}
                (MemberKind::Method, false, false) => {
                    methods.insert(member.key.clone(), value.unwrap());
                }
                (MemberKind::Get, false, false) => {
                    getters.insert(member.key.clone(), value.unwrap());
                }
                (MemberKind::Set, false, false) => {
                    setters.insert(member.key.clone(), value.unwrap());
                }
                (MemberKind::Method, true, false) => {
                    let value = value.unwrap();
                    static_methods.insert(member.key.clone(), value.clone());
                    statics.insert(member.key.clone(), value);
                }
                (MemberKind::Get, true, false) => {
                    static_getters.insert(member.key.clone(), value.unwrap());
                }
                (MemberKind::Set, true, false) => {
                    static_setters.insert(member.key.clone(), value.unwrap());
                }
            }
        }
        let simple_props = parent.is_none() && methods.is_empty() && getters.is_empty() && setters.is_empty();
        let class = Rc::new(Class {
            definition,
            name: def.name.clone().unwrap_or_else(|| Rc::from("")),
            parent,
            error: None,
            ctor,
            methods,
            getters,
            setters,
            fields,
            private_members,
            private_statics: Rc::new(crate::value::Obj::new(Map::default())),
            statics: Rc::new(crate::value::Obj::new(statics)),
            static_methods,
            static_getters,
            static_setters,
            simple_props,
        });
        for (key, initializer, private) in static_fields {
            let value = if let Some(f) = initializer {
                self.pending_this = Some(Value::Class(class.clone()));
                self.pending_super = Some(class.clone());
                self.call_value(&f, vec![])?
            } else {
                Value::Undef
            };
            let store = if private {
                &class.private_statics
            } else {
                &class.statics
            };
            crate::value::note_write(&Value::Map(store.clone()), &value);
            store.write()?.insert(key, value);
        }
        Ok(Value::Class(class))
    }

    /// `new Name(args)`: a class in scope, else a built-in constructor.
    pub(crate) fn construct_value(&mut self, constructor: &Value, args: Vec<Value>) -> RResult<Value> {
        match constructor {
            Value::Class(c) => self.construct(c, args),
            Value::Native(n) if n.owner.is_none() && !n.is_namespace() && !n.contains('.') => self.builtin(n, args),
            _ => err("TypeError: value is not a constructor (only classes and built-in constructors are supported)"),
        }
    }

    /// A new instance of `class`.
    pub(crate) fn construct(&mut self, class: &Rc<crate::value::Class>, args: Vec<Value>) -> RResult<Value> {
        let obj = Value::Map(Rc::new(crate::value::Obj::instance(Map::default(), class.clone())));
        let r = self.construct_into(class, args, &obj)?;
        // A constructor that returns an object returns that object instead.
        Ok(match r {
            Some(v @ (Value::Map(_) | Value::List(_) | Value::Coll(_))) => v,
            _ => obj,
        })
    }

    /// Run `class`'s part of making `obj`: a base class's fields then its constructor; a derived
    /// class's constructor, whose `super(..)` makes the parent's part and then this class's fields.
    fn construct_into(
        &mut self,
        class: &Rc<crate::value::Class>,
        args: Vec<Value>,
        obj: &Value,
    ) -> RResult<Option<Value>> {
        let derived = class.parent.is_some();
        if !derived {
            if let Some(kind) = &class.error {
                self.init_error(kind, &args, obj);
                return Ok(None);
            }
            self.init_fields(class, obj)?;
        }
        match &class.ctor {
            Some(f) => {
                self.pending_this = Some(obj.clone());
                self.pending_super = Some(class.clone());
                Ok(Some(self.call_value(f, args)?))
            }
            None => {
                if derived {
                    self.construct_into(class.parent.as_ref().unwrap(), args, obj)?;
                    self.init_fields(class, obj)?;
                }
                Ok(None)
            }
        }
    }

    /// An error's own properties: `message` (when given) and `stack`, not enumerable.
    fn init_error(&mut self, _kind: &str, args: &[Value], obj: &Value) {
        let Value::Map(m) = obj else { return };
        let Some(e) = m.ext() else { return };
        if let Some(msg) = args.first().filter(|a| !matches!(a, Value::Undef)) {
            e.hidden
                .borrow_mut()
                .insert(Rc::from("message"), Value::string(crate::jsvalue::to_string(msg)));
        }
        if let Some(Value::Map(o)) = args.get(1)
            && let Some(c) = o.read().get("cause")
        {
            e.hidden.borrow_mut().insert(Rc::from("cause"), c.clone());
        }
    }

    fn init_fields(&mut self, class: &Rc<crate::value::Class>, obj: &Value) -> RResult<()> {
        let Value::Map(object) = obj else { return Ok(()) };
        if let Some(ext) = object.ext() {
            ext.brands.borrow_mut().insert(class.brand());
        }
        for field in &class.fields {
            let value = if let Some(f) = &field.init {
                self.pending_this = Some(obj.clone());
                self.pending_super = Some(class.clone());
                self.call_value(f, vec![])?
            } else {
                Value::Undef
            };
            crate::value::note_write(obj, &value);
            if field.private {
                object
                    .ext()
                    .unwrap()
                    .private
                    .borrow_mut()
                    .insert((class.brand(), field.name.clone()), value);
            } else {
                crate::jsvalue::obj_insert(&mut *object.write()?, field.name.clone(), value);
            }
        }
        Ok(())
    }

    /// `super(args)` in a derived constructor.
    pub(crate) fn super_call_with(&mut self, sup: Value, this: Value, args: Vec<Value>) -> RResult<Value> {
        let Value::Class(home) = sup else {
            return err("SyntaxError: 'super' keyword unexpected here");
        };
        let Some(parent) = home.parent.clone() else {
            return err("SyntaxError: 'super' keyword unexpected here");
        };
        if let Some(kind) = &parent.error
            && (parent.parent.is_none() || parent.ctor.is_none())
        {
            let k = kind.clone();
            self.init_error(&k, &args, &this);
            self.init_fields(&home, &this)?;
            return Ok(Value::Undef);
        }
        self.construct_into(&parent, args, &this)?;
        self.init_fields(&home, &this)?;
        Ok(Value::Undef)
    }

    /// `super.m(args)` in a method: the method of the class above the method's own, on `this`.
    pub(crate) fn super_reference_with(&self, sup: Value, this: Value, name: &str) -> RResult<(Value, Value)> {
        let Value::Class(home) = sup else {
            return err("SyntaxError: 'super' keyword unexpected here");
        };
        let parent = home
            .parent
            .as_ref()
            .ok_or_else(|| format!("TypeError: (intermediate value).{name} is not a function"))?;
        if let Some((owner, f)) = parent.find(name, |c| &c.methods) {
            return Ok((method_value(f, owner), this));
        }
        if name == "toString" && parent.error_kind().is_some() {
            let to_string = crate::intrinsic::Method {
                owner: crate::intrinsic::Prototype::Error,
                name: "toString",
            };
            return Ok((to_string.into(), this));
        }
        err(format!("TypeError: (intermediate value).{name} is not a function"))
    }

    pub(crate) fn private_owner_from_val(&self, ctx: Option<&Value>, name: &str) -> RResult<Rc<crate::value::Class>> {
        if let Some(Value::List(context)) = ctx {
            for value in context.read().iter() {
                if let Value::Class(owner) = value
                    && owner.private_members.contains_key(name)
                {
                    return Ok(owner.clone());
                }
            }
        }
        err(format!(
            "SyntaxError: private member {name} is not declared in this lexical class"
        ))
    }
    fn private_receiver(&self, receiver: &Value, owner: &Rc<crate::value::Class>, name: &str) -> RResult<()> {
        let member = owner
            .private_members
            .get(name)
            .ok_or("SyntaxError: unknown private member")?;
        let valid = if member.is_static {
            matches!(receiver,Value::Class(class) if Rc::ptr_eq(class,owner))
        } else {
            matches!(receiver,Value::Map(object) if object.ext().is_some_and(|ext|ext.brands.borrow().iter().any(|brand|*brand==owner.brand())))
        };
        if valid {
            Ok(())
        } else {
            err(format!(
                "TypeError: Cannot access private member {name} on an object of another class"
            ))
        }
    }
    pub(crate) fn get_private(
        &mut self,
        receiver: &Value,
        owner: &Rc<crate::value::Class>,
        name: &str,
    ) -> RResult<Value> {
        self.private_receiver(receiver, owner, name)?;
        let member = &owner.private_members[name];
        if member.field {
            let value = if member.is_static {
                owner.private_statics.read().get(name).cloned()
            } else {
                let Value::Map(object) = receiver else { unreachable!() };
                object
                    .ext()
                    .unwrap()
                    .private
                    .borrow()
                    .iter()
                    .find(|((brand, key), _)| *brand == owner.brand() && &**key == name)
                    .map(|(_, v)| v.clone())
            };
            return value.ok_or_else(|| format!("TypeError: private field {name} is not initialized"));
        }
        if let Some(function) = &member.method {
            return Ok(method_value(function.clone(), owner.clone()));
        }
        if let Some(function) = &member.get {
            let function = function.clone();
            self.pending_this = Some(receiver.clone());
            self.pending_super = Some(owner.clone());
            return self.call_value(&function, vec![]);
        }
        err(format!("TypeError: private member {name} has no getter"))
    }
    pub(crate) fn set_private(
        &mut self,
        receiver: &Value,
        owner: &Rc<crate::value::Class>,
        name: &str,
        value: Value,
    ) -> RResult<()> {
        self.private_receiver(receiver, owner, name)?;
        let member = &owner.private_members[name];
        if let Some(function) = &member.set {
            let function = function.clone();
            self.pending_this = Some(receiver.clone());
            self.pending_super = Some(owner.clone());
            self.call_value(&function, vec![value])?;
            return Ok(());
        }
        if !member.field {
            return err(format!("TypeError: private member {name} is read only"));
        }
        if member.is_static {
            if !owner.private_statics.read().contains_key(name) {
                return err("TypeError: private field is not initialized");
            }
            crate::value::note_write(&Value::Map(owner.private_statics.clone()), &value);
            owner.private_statics.write()?.insert(Rc::from(name), value);
        } else {
            let Value::Map(object) = receiver else { unreachable!() };
            let ext = object.ext().unwrap();
            let key = ext
                .private
                .borrow()
                .keys()
                .find(|(brand, key)| *brand == owner.brand() && &**key == name)
                .cloned()
                .ok_or("TypeError: private field is not initialized")?;
            if object.is_deep() {
                return err(
                    "TypeError: Cannot change this value: it is kept by the runtime and is frozen; copy it to change it",
                );
            }
            crate::value::note_write(receiver, &value);
            ext.private.borrow_mut().insert(key, value);
        }
        Ok(())
    }

    /// Error.prototype.toString is distinct from Object.prototype.toString, and can be
    /// borrowed with call/apply. Its fields use normal property lookup and conversion.
    fn error_string(&mut self, receiver: &Value) -> RResult<Value> {
        if !receiver.is_object() {
            return err("TypeError: Error.prototype.toString requires an object");
        }
        let name = self.get_prop(receiver, "name")?;
        let name = if matches!(name, Value::Undef) {
            "Error".to_string()
        } else {
            crate::jsvalue::try_to_string(&name)?
        };
        let message = self.get_prop(receiver, "message")?;
        let message = if matches!(message, Value::Undef) {
            String::new()
        } else {
            crate::jsvalue::try_to_string(&message)?
        };
        Ok(Value::string(if name.is_empty() {
            message
        } else if message.is_empty() {
            name
        } else {
            format!("{name}: {message}")
        }))
    }

    /// `o.k`: own data, a getter or a method of its class, a static member.
    pub(crate) fn get_prop(&mut self, v: &Value, k: &str) -> RResult<Value> {
        match v {
            Value::Map(m) if m.ext().is_some() => {
                let e = m.ext().unwrap();
                if let Some(x) = m.read().get(k) {
                    return Ok(x.clone());
                }
                if let Some(x) = e.hidden.borrow().get(k) {
                    return Ok(x.clone());
                }
                let class = e.class.clone();
                if let Some((owner, g)) = class.find(k, |c| &c.getters) {
                    self.pending_this = Some(v.clone());
                    self.pending_super = Some(owner);
                    return self.call_value(&g, vec![]);
                }
                if let Some((owner, f)) = class.find(k, |c| &c.methods) {
                    return Ok(method_value(f, owner));
                }
                if k == "name"
                    && let Some(kind) = class.error_kind()
                {
                    return Ok(Value::Str((&kind).into()));
                }
                if k == "message" && class.error_kind().is_some() {
                    return Ok(Value::str(""));
                }
                if k == "constructor" {
                    return Ok(Value::Class(class));
                }
                Ok(crate::intrinsic::member(v, k).unwrap_or(Value::Undef))
            }
            Value::Class(c) => {
                if let Some(x) = static_member(c, k) {
                    return Ok(x);
                }
                let mut cl = Some(c.clone());
                while let Some(x) = cl {
                    if let Some(g) = x.static_getters.get(k) {
                        let g = g.clone();
                        self.pending_this = Some(v.clone());
                        self.pending_super = Some(x.clone());
                        return self.call_value(&g, vec![]);
                    }
                    cl = x.parent.clone();
                }
                Ok(crate::intrinsic::member(v, k).unwrap_or(Value::Undef))
            }
            _ => get_attr(v, k),
        }
    }

    /// `o[k] = v` on the object a path named: through a setter or into a private member when its
    /// class has one; a class's static; else an ordinary write.
    pub(crate) fn set_member(&mut self, base: &Value, k: &Value, v: Value) -> RResult<()> {
        match (base, k) {
            (Value::Map(m), Value::Str(name)) if m.ext().is_some() => {
                let e = m.ext().unwrap();
                if !m.read().contains_key(&**name) {
                    let mut class = Some(e.class.clone());
                    while let Some(owner) = class {
                        if owner.methods.contains_key(&**name) {
                            break;
                        }
                        if let Some(setter) = owner.setters.get(&**name).cloned() {
                            self.pending_this = Some(base.clone());
                            self.pending_super = Some(owner);
                            self.call_value(&setter, vec![v])?;
                            return Ok(());
                        }
                        if owner.getters.contains_key(&**name) {
                            return err(format!(
                                "TypeError: Cannot set property {} which has only a getter",
                                &**name
                            ));
                        }
                        class = owner.parent.clone();
                    }
                }
                set_prop(base, k, v)
            }
            (Value::Class(c), _) => {
                let name = crate::jsvalue::to_string(k);
                let mut cl = Some(c.clone());
                while let Some(x) = cl {
                    if x.statics.read().contains_key(name.as_str()) {
                        break;
                    }
                    if let Some(s) = x.static_setters.get(name.as_str()) {
                        let s = s.clone();
                        self.pending_this = Some(base.clone());
                        self.pending_super = Some(x.clone());
                        self.call_value(&s, vec![v])?;
                        return Ok(());
                    }
                    if x.static_getters.contains_key(name.as_str()) {
                        return err(format!("TypeError: Cannot set property {name} which has only a getter"));
                    }
                    cl = x.parent.clone();
                }
                crate::value::note_write(&Value::Map(c.statics.clone()), &v);
                let mut w = c.statics.write()?;
                crate::jsvalue::obj_insert(&mut w, Rc::from(name), v);
                Ok(())
            }
            (Value::Regex(r), Value::Str(name)) if &**name == "lastIndex" => {
                if r.frozen.get() {
                    return err("TypeError: Cannot assign to read only property 'lastIndex' of object");
                }
                r.last_index.set(crate::jsvalue::to_number(&v).max(0.0) as usize);
                Ok(())
            }
            _ => set_prop(base, k, v),
        }
    }
}

fn method_value(function: Value, home: Rc<crate::value::Class>) -> Value {
    Value::Method(Rc::new(crate::value::Method { function, home }))
}

#[cfg(test)]
mod error_semantics_tests {
    use crate::emit::{Encoder, RunCache};
    use crate::{View, state_from_json};
    use serde_json::json;

    fn render_src(name: &str, src: &str) -> Result<String, String> {
        let enc = Encoder::from_file(affordance_test_support::tokenizer().to_str().unwrap())?;
        let dir = std::env::temp_dir().join(format!("aff-err-sem-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.tsx"));
        std::fs::write(&path, src).unwrap();
        let res = (|| {
            let view = View::load(&path, "Main", &enc)?;
            let state = state_from_json(&json!({"messages": []}), &json!({}));
            let out = view.render(
                &enc,
                state,
                &mut RunCache::new(true),
                chrono::DateTime::from_timestamp(1_791_000_000, 0).unwrap().naive_utc(),
            )?;
            enc.decode(&out.ids)
        })();
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    #[test]
    fn catch_preserves_thrown_object_with_stack_shaped_message() {
        let out = render_src(
            "stack_shaped",
            r#"export default function Main() {
                try {
                    const err = new Error("boom\n    at Fake (fake.tsx:1)");
                    err.code = 42;
                    throw err;
                } catch (e) {
                    return String(e.code) + ":" + e.message.includes("at Fake");
                }
            }"#,
        )
        .unwrap();
        assert_eq!(out, "42:true");
    }

    #[test]
    fn catch_allows_thrown_out_of_fuel_string_but_not_real_exhaustion() {
        let caught = render_src(
            "thrown_fuel_text",
            r#"export default function Main() {
                try {
                    throw new Error("out of fuel");
                } catch (e) {
                    return "caught:" + e.message;
                }
            }"#,
        )
        .unwrap();
        assert_eq!(caught, "caught:out of fuel");

        let real = render_src(
            "real_fuel",
            r#"export default function Main() {
                try {
                    let i = 0;
                    while (true) { i++; }
                } catch (e) {
                    return "should_not_catch";
                }
            }"#,
        );
        assert!(real.is_err() && real.unwrap_err().contains("out of fuel"));
    }

    #[test]
    fn catch_cannot_swallow_promise_job_fuel_exhaustion() {
        let res = render_src(
            "promise_job_fuel",
            r#"export default function Main() {
                async function run() {
                    const p = Promise.resolve(1);
                    const batch = [];
                    for (let i = 0; i < 10000; i++) batch.push(p);
                    try {
                        while (true) {
                            await Promise.all(batch);
                        }
                    } catch (e) {
                        return "caught:" + e.message;
                    }
                }
                return run();
            }"#,
        );
        assert!(
            res.is_err() && res.as_ref().unwrap_err().contains("out of fuel"),
            "expected uncaught Promise-job fuel error, got: {res:?}"
        );
    }
}
