use super::*;
use crate::interp::{Interp, RResult};
use crate::intrinsic::{MethodName, method_name};
use crate::value::{Env, Map, Value, VarCell};
use call::{Args, Call, More, built_in};
pub(crate) use call::{Callback, VmFramePool, room};
use std::rc::Rc;

// ============================================================================
// Iterative register VM
// ============================================================================

struct IterState {
    source: Value,
    index: usize,
    items: std::vec::IntoIter<Value>,
    _walk: Option<crate::jsbuiltins::CollWalk>,
}

impl IterState {
    fn new(source: Value) -> RResult<Self> {
        let walk = if let Value::Coll(c) = &source {
            Some(crate::jsbuiltins::CollWalk::new(c))
        } else {
            None
        };
        let items = if matches!(source, Value::List(_) | Value::Coll(_)) {
            vec![]
        } else {
            crate::interp::iterate(&source)?
        };
        Ok(Self {
            source,
            index: 0,
            items: items.into_iter(),
            _walk: walk,
        })
    }
    fn next(&mut self) -> Option<Value> {
        match &self.source {
            Value::List(l) => {
                let v = l.read().get(self.index).cloned();
                self.index += 1;
                v
            }
            Value::Coll(c) => crate::jsbuiltins::coll_next(c, &mut self.index),
            _ => self.items.next(),
        }
    }
}

struct FragSlot {
    cap: crate::emit::Capture,
    mark: crate::interp::document::DocumentMark,
}

enum ElemSlot {
    Elem(crate::interp::document::Element),
    Mount(crate::interp::document::MountPending),
}

/// What a frame has besides registers.
#[derive(Default)]
struct FrameExtra {
    /// The variables closures share, each made when it is declared.
    cells: Vec<Option<Rc<VarCell>>>,
    iters: Vec<Option<IterState>>,
    frags: Vec<Option<FragSlot>>,
    elems: Vec<Option<ElemSlot>>,
    ctor_this: Option<Value>,
    profile_start: Option<std::time::Instant>,
}

struct VmFrame {
    chunk: Rc<Chunk>,
    module: Rc<crate::modules::Instance>,
    env: Option<Rc<Env>>,
    pc: usize,
    base: usize,
    ic_id: usize,
    rest_start: u32,
    rest_len: u32,
    dst: u16,
    extra: Option<Box<FrameExtra>>,
}

/// A suspended `async` function activation awaiting a `Promise`.
pub(crate) struct Activation {
    frame: VmFrame,
    regs: Vec<Value>,
    run: u64,
    suspended_doc: Option<crate::interp::document::SuspendedDoc>,
    pub result: Rc<crate::effects::Promise>,
    pub waiting: Option<(Rc<crate::effects::Promise>, u16)>,
}

enum LoopExit {
    Done(Value),
    Await { val: Value, dst: u16 },
}

/// The deepest a run's calls nest.
const MAX_DEPTH: usize = 400;

/// What a run of the instruction loop is under.
#[derive(Clone, Copy)]
struct Modes {
    /// Time is taken for every call.
    profiling: bool,
    /// The address of the render context while its reads are recorded, else 0.
    observed: usize,
    /// An `await` in the first frame suspends the run.
    suspend: bool,
}

impl Modes {
    fn now(suspend: bool) -> Self {
        Self {
            profiling: crate::interp::profiling_active(),
            observed: crate::observe::root(),
            suspend,
        }
    }
}

/// Where execution goes on after an instruction that ran outside the loop.
enum Flow {
    /// At the next instruction.
    Next,
    /// At this position of the same frame.
    Jump(u32),
    /// In another frame: a call pushed one.
    Frame,
}

impl VmFrame {
    /// Where its registers end on the register stack.
    #[inline]
    fn top(&self) -> usize {
        self.base + self.chunk.num_regs as usize
    }

    /// Where on the register stack the arguments past the named parameters are.
    #[inline]
    fn rest(&self) -> std::ops::Range<usize> {
        let start = self.rest_start as usize;
        start..start + self.rest_len as usize
    }

    /// The arguments past the named parameters, for a call the frame passes them on to.
    fn rest_args(&self) -> Args {
        Args {
            start: self.rest_start as usize,
            count: self.rest_len as usize,
            moved: false,
        }
    }

    /// Let go of what the frame's first `written` registers hold when it ends, the only ones it can
    /// have written, and of extra arguments placed right before them. The stack keeps its length:
    /// the next call finds its registers `undefined`.
    #[inline]
    fn clear_registers(&self, stack: &mut [Value], written: u16) {
        let rest = self.rest();
        let start = if !rest.is_empty() && rest.end == self.base {
            rest.start
        } else {
            self.base
        };
        let end = self.base + written as usize;
        for reg in &mut stack[start..end] {
            set_reg(reg, Value::Undef);
        }
        debug_assert!(
            stack[end..self.base + self.chunk.num_regs as usize]
                .iter()
                .all(|reg| matches!(reg, Value::Undef)),
            "a register past the {written} a `Return` clears was written"
        );
    }
}

/// Where in a closure's environment the captured variable `name` is.
#[inline]
fn captured(env: Option<&Rc<Env>>, name: &Sym) -> Option<usize> {
    env?.locals.iter().rposition(|(n, _)| n == name)
}

/// Whether a value is held by a reference count, so that a copy or a drop of it is more than a move.
#[inline(always)]
fn is_counted(v: &Value) -> bool {
    !matches!(
        v,
        Value::Undef | Value::None | Value::Bool(_) | Value::Int(_) | Value::Float(_)
    )
}

#[inline(never)]
fn release(old: Value) {
    drop(old);
}

/// Write a register, then let go of what it held. Most hold a value without a reference count,
/// which needs no drop.
#[inline(always)]
fn set_reg(reg: &mut Value, v: Value) {
    if is_counted(reg) {
        release(std::mem::replace(reg, v));
    } else {
        std::mem::forget(std::mem::replace(reg, v));
    }
}

/// Move a register's value out.
#[inline(always)]
fn take_reg(reg: &mut Value) -> Value {
    std::mem::replace(reg, Value::Undef)
}

#[inline(never)]
fn clone_val_heap(v: &Value) -> Value {
    v.clone()
}

/// Copy a value, calling out only for one with a reference count.
#[inline(always)]
fn clone_val(v: &Value) -> Value {
    match v {
        Value::Undef => Value::Undef,
        Value::None => Value::None,
        Value::Bool(b) => Value::Bool(*b),
        Value::Int(i) => Value::Int(*i),
        Value::Float(f) => Value::Float(*f),
        other => clone_val_heap(other),
    }
}

/// `v instanceof class` for the classes a view tests against, or `None` for the general operator.
#[inline]
fn instance_of(v: &Value, class: &Value) -> Option<bool> {
    match (v, class) {
        (Value::Map(m), Value::Class(c)) => Some(m.class().is_some_and(|k| k.is_a(c))),
        (_, Value::Class(_)) => Some(false),
        (v, Value::Native(n)) if matches!(&**n, "Map" | "Set") => {
            Some(matches!(v, Value::Coll(c) if c.read().set == (&**n == "Set")))
        }
        _ => None,
    }
}

/// Run a built-in on its arguments, or `None` for the cases its general form handles.
#[inline]
fn fast_native(jinja: Option<&crate::jinja_fast::JinjaClasses>, native: FastNative, args: &[Value]) -> Option<Value> {
    match (native, args) {
        (FastNative::IsPlainObject, _) => Some(Value::Bool(matches!(args.first(), Some(Value::Map(_))))),
        (FastNative::IsArray, _) => Some(Value::Bool(matches!(args.first(), Some(Value::List(_))))),
        (FastNative::ObjectKeys, [Value::Map(m), ..]) => {
            let keys = m.read().keys().map(|k| Value::Str(k.clone().into())).collect();
            Some(Value::list(keys))
        }
        (FastNative::ObjectValues, [Value::Map(m), ..]) => Some(Value::list(m.read().values().cloned().collect())),
        (FastNative::ObjectAssign, [target, sources @ ..]) => fast_object_assign(target, sources),
        (FastNative::ObjectKeys | FastNative::ObjectValues | FastNative::ObjectAssign, _) => None,
        _ => crate::jinja_fast::fast_native(jinja?, native, args),
    }
}

/// `Object.assign(target, ..sources)` where the target can be written and every source is an
/// object, `null` or `undefined`.
fn fast_object_assign(target: &Value, sources: &[Value]) -> Option<Value> {
    let Value::Map(to) = target else { return None };
    if to.is_frozen() {
        return None;
    }
    let mut more = 0;
    for source in sources {
        match source {
            Value::Undef | Value::None => {}
            Value::Map(from) if !Rc::ptr_eq(to, from) => more += from.read().len(),
            _ => return None,
        }
    }
    if more > 0 {
        let mut to = to.write().ok()?;
        to.reserve(more);
        for source in sources {
            if let Value::Map(from) = source {
                let from = from.read();
                from.values().for_each(|v| crate::value::note_write(target, v));
                crate::jsvalue::obj_spread(&mut to, &from);
            }
        }
    }
    Some(target.clone())
}

/// Read a string property off a `Value::Map` inline (plain objects and `simple_props` class
/// instances with empty `hidden`). Returns `None` when class getters/methods/hidden must run.
/// `method` finds the key among the built-in methods' names.
#[inline]
fn read_map_prop(
    recv: &Value,
    m: &Rc<crate::value::Object>,
    key: &str,
    method: impl FnOnce() -> Option<&'static MethodName>,
    observed: usize,
) -> Option<Value> {
    if Rc::as_ptr(m) as usize == observed {
        crate::observe::field(recv, key);
    }
    if let Some(v) = m.read().get(key) {
        return Some(clone_val(v));
    }
    if let Some(e) = m.ext()
        && !(e.class.simple_props && key != "constructor" && e.hidden.borrow().is_empty())
    {
        return None;
    }
    let method = method().and_then(|name| name.of(recv));
    Some(method.map_or(Value::Undef, Value::from))
}

/// True when writing `key` on unfrozen `m` can update `m.data` directly without triggering
/// prototype setters, read-only getter errors, or hidden-property shadowing.
#[inline]
fn can_direct_set(m: &Rc<crate::value::Object>, key: &str) -> bool {
    match m.ext() {
        None => true,
        Some(e) => {
            ((e.class.simple_props
                || (e.class.parent.is_none() && e.class.setters.is_empty() && !e.class.getters.contains_key(key)))
                && e.hidden.borrow().is_empty())
                || m.read().contains_key(key)
        }
    }
}

impl Interp<'_> {
    /// Build an `IcEntry::CompiledFunc` for a compiled `Func` or zero-capture `Lambda`.
    fn compiled_func_ic(&mut self, callee: &Value, allow_this: bool, obs_recv: Option<Value>) -> Option<IcEntry> {
        let (chunk, module) = match callee {
            Value::Func(f) if !f.is_async && (allow_this || !f.uses_this) => (
                f.reg.get_or_init(|| compile_func(f)).as_ref().ok()?.clone(),
                f.module.clone(),
            ),
            Value::Lambda(l, env)
                if env.locals.is_empty()
                    && !l.is_async
                    && (allow_this || !l.uses_this)
                    && !l.uses_super
                    && l.self_name.is_none() =>
            {
                (
                    l.reg.get_or_init(|| compile_lambda(l)).as_ref().ok()?.clone(),
                    env.module.clone(),
                )
            }
            _ => return None,
        };
        let ic_id = self.sites(&chunk, &module);
        Some(IcEntry::CompiledFunc {
            chunk,
            module,
            ic_id,
            recv: obs_recv,
        })
    }
    #[inline]
    fn sync_scope(&mut self, module: &Rc<crate::modules::Instance>) {
        if !Rc::ptr_eq(&self.scope, module) {
            self.scope = module.clone();
        }
    }

    #[inline]
    fn sync_frame(&mut self, frame: &VmFrame) {
        if !Rc::ptr_eq(&self.scope, &frame.module) {
            self.scope = frame.module.clone();
        }
        self.line = frame.chunk.line_at(frame.pc.saturating_sub(1));
    }

    /// Look up a non-local name in the current module/env/globals with a per-run frozen cache.
    #[cold]
    #[inline(never)]
    fn regvm_load_global(&mut self, sym: &Sym, env: Option<&Rc<Env>>, observed: usize) -> RResult<Value> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == sym {
                    let v = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&v) {
                        return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
                    }
                    if crate::observe::is_root(&v, observed) {
                        crate::observe::escape(&v);
                    }
                    return Ok(v);
                }
            }
        }
        // Fast path: frozen module binding cached by (module_id, sym).
        let key = (self.scope.id, sym.clone());
        if self.initializing == 0
            && let Some(cached) = self.mod_cache.get(&key)
        {
            if crate::observe::is_root(cached, observed) {
                crate::observe::escape(cached);
            }
            return Ok(cached.clone());
        }
        let v = self.lookup_non_local(sym, observed != 0)?;
        if self.initializing == 0 {
            self.mod_cache.insert(key, v.clone());
        }
        Ok(v)
    }

    /// Look up `(M, M.prop)` for a non-local `M.prop` access, caching frozen plain objects and
    /// intrinsic namespaces in `self.mod_prop_cache`.
    #[cold]
    #[inline(never)]
    fn regvm_load_mod_prop(
        &mut self,
        mod_sym: &Sym,
        prop_sym: &Sym,
        env: Option<&Rc<Env>>,
        observed: usize,
    ) -> RResult<(Value, Value)> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == mod_sym {
                    let obj = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&obj) {
                        return Err(format!(
                            "ReferenceError: Cannot access '{mod_sym}' before initialization"
                        ));
                    }
                    let prop = self.get_prop(&obj, prop_sym)?;
                    return Ok((obj, prop));
                }
            }
        }
        let key = (self.scope.id, mod_sym.clone(), prop_sym.clone());
        if self.initializing == 0
            && let Some((recv, prop)) = self.mod_prop_cache.get(&key)
        {
            if crate::observe::is_root(recv, observed) {
                crate::observe::field(recv, prop_sym);
            }
            return Ok((recv.clone(), prop.clone()));
        }
        let recv = self.regvm_load_global(mod_sym, None, 0)?;
        let prop = self.get_prop(&recv, prop_sym)?;
        let cacheable = self.initializing == 0
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            self.mod_prop_cache.insert(key, (recv.clone(), prop.clone()));
        }
        Ok((recv, prop))
    }

    fn regvm_instanceof(&mut self, frame: &VmFrame, a: u16, b: u16) -> RResult<bool> {
        let (v, class) = (
            &self.reg_stack[frame.base + a as usize],
            &self.reg_stack[frame.base + b as usize],
        );
        if let Some(is) = instance_of(v, class) {
            return Ok(is);
        }
        let (v, class) = (v.clone(), class.clone());
        self.sync_frame(frame);
        Ok(crate::jsvalue::truthy(&self.bin(BinOp::InstanceOf, &v, &class)?))
    }

    /// `v instanceof Name` of a non-local name, which the call site keeps from its first run.
    fn regvm_instanceof_global(
        &mut self,
        frame: &VmFrame,
        v: u16,
        sym: u16,
        ic: u16,
        observed: usize,
    ) -> RResult<bool> {
        let class = if let Some(IcEntry::Val(class)) = self.cached(frame.ic_id, ic) {
            class.clone()
        } else {
            self.sync_scope(&frame.module);
            let name = &frame.chunk.syms[sym as usize];
            let class = self.regvm_load_global(name, frame.env.as_ref(), observed)?;
            if frame.ic_id != usize::MAX && self.initializing == 0 && captured(frame.env.as_ref(), name).is_none() {
                self.ic_store.arena[frame.ic_id][ic as usize] = IcEntry::Val(class.clone());
            }
            class
        };
        let v = &self.reg_stack[frame.base + v as usize];
        if let Some(is) = instance_of(v, &class) {
            return Ok(is);
        }
        let v = v.clone();
        self.sync_frame(frame);
        Ok(crate::jsvalue::truthy(&self.bin(BinOp::InstanceOf, &v, &class)?))
    }

    /// What the call site `ic` of a frame has cached.
    #[inline]
    fn cached(&self, ic_id: usize, ic: u16) -> Option<&IcEntry> {
        (ic_id != usize::MAX && self.initializing == 0).then(|| &self.ic_store.arena[ic_id][ic as usize])
    }

    #[cold]
    #[inline(never)]
    fn regvm_store_global(&mut self, sym: &Sym, env: Option<&Rc<Env>>, val: Value) -> RResult<()> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == sym {
                    if crate::interp::is_uninitialized(&c.value.borrow()) {
                        return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
                    }
                    if c.run != self.run || c.frozen.get() {
                        return Err(format!(
                            "TypeError: Assignment to `{sym}`, a variable of a closure kept from an earlier run (a render's handler or effect): the assignment would not last past this run; keep it in state (useState)"
                        ));
                    }
                    crate::value::note_cell_write(c, &val);
                    *c.value.borrow_mut() = val;
                    return Ok(());
                }
            }
        }
        if self.scope.contains(sym) {
            return Err(format!(
                "TypeError: Assignment to read-only module binding `{sym}`; keep mutable app data in useState"
            ));
        }
        Err(format!(
            "ReferenceError: {sym} is not defined (assignment to an undeclared variable; declare it with let)"
        ))
    }

    /// End every frame of a run that failed, adding each to the error's trace.
    fn unwind_frames(&mut self, frames: &mut Vec<VmFrame>, e: &mut String) {
        while let Some(mut f) = frames.pop() {
            if let Some(ex) = f.extra.as_mut() {
                self.abort_frame_docs(ex, 0, 0);
            }
            if let Some(started) = f.extra.as_ref().and_then(|ex| ex.profile_start)
                && let Some(name) = &f.chunk.name
            {
                crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
            }
            if let (Some(name), Some(file)) = (&f.chunk.name, &f.chunk.file) {
                let line = f.chunk.line_at(f.pc.saturating_sub(1));
                let cur = std::mem::take(e);
                *e = self.regvm_frame_error(cur, name, file, line, f.base, f.chunk.num_regs as usize);
            }
            f.clear_registers(&mut self.reg_stack, f.chunk.num_regs);
        }
    }

    /// Start an `async` function or lambda activation on `regvm`, settling `result` or suspending
    /// on the first `await` into the microtask realm.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_regvm_activation(
        &mut self,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        args: Vec<Value>,
        env: Option<Rc<Env>>,
        this_val: Option<Value>,
        home: Option<Rc<crate::value::Class>>,
        self_val: Option<Value>,
        result: Rc<crate::effects::Promise>,
    ) -> RResult<Value> {
        let outer = self.begin_run();
        let saved_run = self.run;
        let modes = Modes::now(true);
        let mut frames = self.vm_frame_pool.take();
        let first = self.push_first(
            &mut frames,
            chunk,
            module,
            args,
            env,
            this_val,
            home,
            self_val,
            modes.profiling,
        );
        match first {
            Ok(()) => {
                let outcome = self.regvm_loop(&mut frames, modes);
                self.finish_regvm_activation(frames, result.clone(), outcome);
            }
            Err(_) => self.vm_frame_pool.put(frames),
        }
        self.end_run(&outer);
        self.run = saved_run;
        first.map(|()| Value::Promise(result))
    }

    /// Resume a suspended `async` activation after its awaited `Promise` has settled.
    pub(crate) fn resume_activation(&mut self, mut activation: Activation) -> RResult<()> {
        let outer = self.begin_run();
        let base = self.reg_top;
        let saved_run = self.run;
        let modes = Modes::now(true);

        self.run = activation.run;
        self.depth = 1;
        self.scope = activation.frame.module.clone();
        self.lay_args(base, activation.regs.into_iter());
        activation.frame.base = base;
        activation.frame.ic_id = self.sites(&activation.frame.chunk, &activation.frame.module);

        let cur_mark = self.document_mark();
        if let Some(doc) = activation.suspended_doc.take()
            && let Some(ex) = activation.frame.extra.as_mut()
        {
            let mut marks: Vec<&mut crate::interp::document::DocumentMark> = ex
                .elems
                .iter_mut()
                .flatten()
                .map(|slot| match slot {
                    ElemSlot::Elem(e) => &mut e.mark,
                    ElemSlot::Mount(m) => &mut m.mark,
                })
                .collect();
            self.resume_document(doc, &mut marks);
        }
        if let Some(ex) = activation.frame.extra.as_mut() {
            for frag in ex.frags.iter_mut().flatten() {
                frag.mark = cur_mark;
            }
        }
        let mut frames = self.vm_frame_pool.take();
        frames.push(activation.frame);

        let mut early: Option<RResult<LoopExit>> = None;
        if let Some((source, dst)) = activation.waiting.take() {
            match source.completed().expect("await reaction") {
                crate::effects::Settle::Ok(val) => {
                    set_reg(&mut self.reg_stack[base + dst as usize], val);
                }
                crate::effects::Settle::Err(error) => {
                    self.thrown = Some(error.reason);
                    self.thrown_text = error.text.clone();
                    if let Err(e) = self.handle_exception(&mut frames, error.text) {
                        early = Some(Err(e));
                    }
                }
                crate::effects::Settle::Pending => unreachable!(),
            }
        }
        let outcome = early.unwrap_or_else(|| self.regvm_loop(&mut frames, modes));
        self.finish_regvm_activation(frames, activation.result, outcome);
        self.end_run(&outer);
        self.run = saved_run;
        Ok(())
    }

    fn finish_regvm_activation(
        &mut self,
        mut frames: Vec<VmFrame>,
        result: Rc<crate::effects::Promise>,
        outcome: RResult<LoopExit>,
    ) {
        let realm = self.realm.as_ref().expect("execution realm").clone();
        match outcome {
            Ok(LoopExit::Await { val, dst }) => {
                let mut frame = frames.pop().expect("suspended root frame");
                let regs = frame.base..frame.base + frame.chunk.num_regs as usize;
                let regs = self.reg_stack[regs].iter_mut().map(take_reg).collect();
                self.vm_frame_pool.put(frames);
                frame.base = 0;
                let suspended_doc = frame
                    .extra
                    .as_ref()
                    .and_then(|ex| {
                        ex.elems
                            .iter()
                            .flatten()
                            .map(|slot| match slot {
                                ElemSlot::Elem(e) => e.mark,
                                ElemSlot::Mount(m) => m.mark,
                            })
                            .min_by_key(|m| (m.path, m.identity_edits))
                    })
                    .map(|base_mark| self.suspend_document(base_mark));
                let source = realm.borrow_mut().promise(self.task, val);
                let activation = Activation {
                    frame,
                    regs,
                    run: self.run,
                    suspended_doc,
                    result,
                    waiting: Some((source, dst)),
                };
                realm.borrow_mut().wait_body(self.task, activation);
            }
            Ok(LoopExit::Done(value)) => {
                self.vm_frame_pool.put(frames);
                realm.borrow_mut().resolve(self.task, &result, value);
            }
            Err(error) if error == crate::interp::SUSPEND => {
                let mut ignored = error;
                self.unwind_frames(&mut frames, &mut ignored);
                self.vm_frame_pool.put(frames);
            }
            Err(mut text) => {
                self.unwind_frames(&mut frames, &mut text);
                self.vm_frame_pool.put(frames);
                let reason = self.caught(&text);
                realm.borrow_mut().settle(
                    &result,
                    crate::effects::Settle::Err(crate::effects::Rejection { text, reason }),
                );
            }
        }
    }

    fn regvm_frame_error(
        &self,
        mut e: String,
        name: &str,
        file: &str,
        line: u32,
        base: usize,
        num_regs: usize,
    ) -> String {
        if e == crate::interp::SUSPEND {
            return e;
        }
        e.push_str(&format!("\n    at {name} ({file}:{line})"));
        if !self.turn_origins.is_empty() && !e.contains("\n    while rendering TurnStrategy log[") {
            let end = (base + num_regs).min(self.reg_stack.len());
            let found = self.reg_stack[base..end].iter().rev().find_map(|v| match v {
                Value::Map(m) => self.turn_origins.get(&(Rc::as_ptr(m) as usize)),
                _ => None,
            });
            if let Some((i, kind)) = found {
                e.push_str(&format!("\n    while rendering TurnStrategy log[{i}] (kind {kind:?})"));
            }
        }
        e
    }

    fn abort_frame_docs(&mut self, ex: &mut FrameExtra, frag_base: usize, elem_base: usize) {
        let mut marks = Vec::new();
        let fs = frag_base.min(ex.frags.len());
        for slot in &mut ex.frags[fs..] {
            if let Some(f) = slot.take() {
                marks.push(f.mark);
            }
        }
        let es = elem_base.min(ex.elems.len());
        for slot in &mut ex.elems[es..] {
            if let Some(el) = slot.take() {
                match el {
                    ElemSlot::Elem(e) => marks.push(e.mark),
                    ElemSlot::Mount(m) => marks.push(m.mark),
                }
            }
        }
        if !marks.is_empty() {
            self.abort_elements(marks);
        }
    }

    /// Unwind `frames` looking for an active `TryHandler` covering the faulting PC.
    /// Returns `Ok(())` when a handler caught the exception (leaving the catching frame on top of
    /// `frames` with its `pc` moved to `handler_pc`), or `Err(err)` when uncaught.
    #[cold]
    #[inline(never)]
    fn handle_exception(&mut self, frames: &mut Vec<VmFrame>, mut err: String) -> RResult<()> {
        if self.out_of_fuel || err == crate::interp::SUSPEND {
            return Err(err);
        }
        loop {
            let fi = frames.len() - 1;
            let fault_pc = frames[fi].pc.saturating_sub(1) as u32;
            let found = frames[fi]
                .chunk
                .handlers
                .iter()
                .find(|h| h.start_pc <= fault_pc && fault_pc < h.end_pc)
                .copied();
            if let Some(h) = found {
                let base = frames[fi].base;
                if let Some(ex) = frames[fi].extra.as_mut() {
                    let start = (h.iter_base as usize).min(ex.iters.len());
                    for it in &mut ex.iters[start..] {
                        *it = None;
                    }
                    self.abort_frame_docs(ex, h.frag_base as usize, h.elem_base as usize);
                }
                let val = self.caught(&err);
                set_reg(&mut self.reg_stack[base + h.val_reg as usize], val);
                if h.is_finally {
                    set_reg(&mut self.reg_stack[base + h.text_reg as usize], Value::string(err));
                    set_reg(&mut self.reg_stack[base + h.kind_reg as usize], Value::Int(2));
                }
                frames[fi].pc = h.handler_pc as usize;
                return Ok(());
            }
            if frames.len() == 1 {
                return Err(err);
            }
            let mut popped = frames.pop().unwrap();
            if let Some(ex) = popped.extra.as_mut() {
                self.abort_frame_docs(ex, 0, 0);
            }
            self.depth -= 1;
            if let Some(started) = popped.extra.as_ref().and_then(|ex| ex.profile_start)
                && let Some(name) = &popped.chunk.name
            {
                crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
            }
            if let (Some(name), Some(file)) = (&popped.chunk.name, &popped.chunk.file) {
                let line = popped.chunk.line_at(popped.pc.saturating_sub(1));
                err = self.regvm_frame_error(err, name, file, line, popped.base, popped.chunk.num_regs as usize);
            }
            popped.clear_registers(&mut self.reg_stack, popped.chunk.num_regs);
        }
    }

    /// Run `op`, the instruction before the `pc` of the last frame, whose code is `chunk`: one the
    /// loop does not hold, or a case the loop left.
    #[inline(never)]
    fn exec_op(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: &Chunk,
        op: &RegOp,
        modes: Modes,
        tail_hops: &mut usize,
    ) -> RResult<Flow> {
        let Modes {
            profiling, observed, ..
        } = modes;
        let fi = frames.len() - 1;
        let base = frames[fi].base;
        let (consts, syms) = (chunk.consts.as_slice(), chunk.syms.as_slice());
        macro_rules! reg {
            ($r:expr) => {
                self.reg_stack[base + $r as usize]
            };
        }
        match *op {
            // ---- Loads and variables ----
            RegOp::LoadFreshRegex(dst, k) => {
                let v = match &consts[k as usize] {
                    Value::Regex(r) => Value::Regex(Rc::new(r.fresh())),
                    other => other.clone(),
                };
                set_reg(&mut reg!(dst), v);
            }
            RegOp::LoadTdz(dst) => set_reg(&mut reg!(dst), crate::interp::uninitialized()),
            RegOp::CheckTdz(r, sym) => {
                if crate::interp::is_uninitialized(&reg!(r)) {
                    let name = &syms[sym as usize];
                    return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
                }
            }
            RegOp::LoadCell(dst, cell, sym) => self.exec_load_cell(frames, fi, base, dst, cell, sym)?,
            RegOp::StoreCell(cell, src, sym) => self.exec_store_cell(frames, fi, base, cell, src, sym)?,
            RegOp::InitCell(cell, src) => self.exec_init_cell(frames, fi, base, cell, src),
            RegOp::InitCellTdz(cell) => self.exec_new_cell(frames, fi, cell, crate::interp::uninitialized()),
            RegOp::NewCell(cell, src) => {
                let v = clone_val(&reg!(src));
                self.exec_new_cell(frames, fi, cell, v);
            }
            RegOp::ForkCell(cell) => self.exec_fork_cell(frames, fi, cell),
            RegOp::LoadGlobal(dst, sym, ic) => self.exec_load_global_miss(frames, fi, base, dst, sym, ic, observed)?,
            RegOp::LoadModProp(callee, recv, module, prop, ic) => {
                self.exec_load_mod_prop_miss(frames, fi, base, callee, recv, module, prop, ic, observed)?
            }
            RegOp::PrepModMethod(callee, recv, module, prop, ic) => {
                self.exec_prep_mod_method_miss(frames, fi, base, callee, recv, module, prop, ic, observed)?
            }
            RegOp::StoreGlobal(sym, src) => self.exec_store_global(frames, fi, base, sym, src)?,
            RegOp::TypeOfGlobal(dst, sym) => self.exec_typeof_global(frames, fi, base, dst, sym)?,

            // ---- Arithmetic, comparisons and tests ----
            RegOp::Add(dst, a, b) => {
                let v = match (&reg!(a), &reg!(b)) {
                    (Value::Str(x), Value::Str(y)) if x.len() + y.len() <= crate::jsvalue::MAX_STRING_LENGTH => {
                        Value::written(|text| {
                            text.reserve(x.len() + y.len());
                            text.push_str(x);
                            text.push_str(y);
                        })
                    }
                    (Value::Frag(_), _) if dst == a => {
                        if self.append(base, a, b) {
                            return Ok(Flow::Next);
                        }
                        self.exec_bin_slow(BinOp::Add, base, a, b)?
                    }
                    _ => self.exec_bin_slow(BinOp::Add, base, a, b)?,
                };
                set_reg(&mut reg!(dst), v);
            }
            RegOp::Sub(dst, a, b) => self.exec_bin(BinOp::Sub, base, dst, a, b)?,
            RegOp::Mul(dst, a, b) => self.exec_bin(BinOp::Mul, base, dst, a, b)?,
            RegOp::Div(dst, a, b) => self.exec_bin(BinOp::Div, base, dst, a, b)?,
            RegOp::Mod(dst, a, b) => self.exec_bin(BinOp::Mod, base, dst, a, b)?,
            RegOp::Lt(dst, a, b) => self.exec_bin(BinOp::Lt, base, dst, a, b)?,
            RegOp::Le(dst, a, b) => self.exec_bin(BinOp::Le, base, dst, a, b)?,
            RegOp::Gt(dst, a, b) => self.exec_bin(BinOp::Gt, base, dst, a, b)?,
            RegOp::Ge(dst, a, b) => self.exec_bin(BinOp::Ge, base, dst, a, b)?,
            RegOp::Bin(dst, bin, a, b) => self.exec_bin(bin, base, dst, a, b)?,
            RegOp::InstanceOf(dst, a, b) => {
                let is = self.regvm_instanceof(&frames[fi], a, b)?;
                set_reg(&mut reg!(dst), Value::Bool(is));
            }
            RegOp::In(dst, key, obj) => {
                let found = match (&reg!(key), &reg!(obj)) {
                    (Value::Str(k), recv @ Value::Map(m)) => {
                        if m.read().contains_key(&**k) {
                            Some(true)
                        } else if let Some(e) = m.ext() {
                            if e.hidden.borrow().contains_key(&**k) {
                                Some(true)
                            } else if e.class.simple_props {
                                Some(crate::intrinsic::is_object_method(k))
                            } else {
                                None
                            }
                        } else {
                            Some(crate::jsvalue::inherits(recv, k))
                        }
                    }
                    _ => None,
                };
                match found {
                    Some(found) => set_reg(&mut reg!(dst), Value::Bool(found)),
                    None => self.exec_in_slow(frames, fi, base, dst, key, obj)?,
                }
            }
            RegOp::Neg(dst, src) => match reg!(src) {
                Value::Int(i) if i != 0 => set_reg(&mut reg!(dst), Value::Int(-i)),
                _ => self.exec_neg_slow(base, dst, src)?,
            },
            RegOp::TypeOf(dst, src) => {
                let ty = crate::jsvalue::type_of(&reg!(src));
                set_reg(&mut reg!(dst), Value::str(ty));
            }
            RegOp::ToString(dst, src) => match &reg!(src) {
                v @ (Value::Str(_) | Value::Frag(_) | Value::Token(..)) => {
                    let v = v.clone();
                    set_reg(&mut reg!(dst), v);
                }
                _ => self.exec_tostring_slow(base, dst, src)?,
            },
            RegOp::Unary(dst, unary, src) => self.exec_unary(base, dst, unary, src)?,
            RegOp::IncReg(dst, target, delta, prefix) => {
                self.exec_inc_slow(base, dst, base + target as usize, delta, prefix)?
            }

            // ---- Properties, lists and objects ----
            RegOp::GetAttr(dst, obj, sym) => self.exec_get_attr_miss(frames, chunk, base, dst, obj, sym, profiling)?,
            RegOp::GetAttrTokCheck(dst, obj, sym) => {
                let token = match &reg!(obj) {
                    Value::Map(tok) if Rc::as_ptr(tok) as usize != observed => {
                        tok.read().get(&syms[sym as usize]).cloned()
                    }
                    _ => None,
                };
                match token {
                    Some(id) => set_reg(&mut reg!(dst), id),
                    None => self.exec_get_attr_tok_check(frames, fi, base, dst, obj, sym)?,
                }
            }
            RegOp::SetAttr(obj, sym, val) => {
                let name = &syms[sym as usize];
                if let recv @ Value::Map(m) = &reg!(obj)
                    && !m.is_frozen()
                    && can_direct_set(m, name)
                    && let Ok(mut w) = m.write()
                {
                    let v = clone_val(&reg!(val));
                    crate::value::note_write(recv, &v);
                    match w.get_mut(name) {
                        Some(slot) => *slot = v,
                        None => crate::jsvalue::obj_insert(&mut w, name.clone(), v),
                    }
                } else {
                    self.exec_set_attr_slow(frames, fi, base, obj, sym, val)?;
                }
            }
            RegOp::GetIndex(dst, obj, key) => self.exec_get_index_miss(frames, base, dst, obj, key, profiling)?,
            RegOp::GetIndexConst(dst, obj, i) => self.exec_get_index_const_slow(frames, fi, base, dst, obj, i)?,
            RegOp::SetIndex(obj, key, val) => {
                let done = match (&reg!(obj), &reg!(key)) {
                    (recv @ Value::Map(m), Value::Str(k)) if !m.is_frozen() && can_direct_set(m, k) => {
                        m.write().is_ok_and(|mut w| {
                            let v = clone_val(&reg!(val));
                            crate::value::note_write(recv, &v);
                            match w.get_mut(&**k) {
                                Some(slot) => *slot = v,
                                None => crate::jsvalue::obj_insert(&mut w, k.to_rc(), v),
                            }
                            true
                        })
                    }
                    (recv @ Value::List(l), Value::Int(i)) if !l.is_frozen() && *i >= 0 => {
                        let i = *i as usize;
                        i < l.read().len()
                            && l.write().is_ok_and(|mut w| {
                                let v = clone_val(&reg!(val));
                                crate::value::note_write(recv, &v);
                                w[i] = v;
                                true
                            })
                    }
                    _ => false,
                };
                if !done {
                    self.exec_set_index_slow(frames, fi, base, obj, key, val)?;
                }
            }
            RegOp::MakeListSpread(dst, plan) => self.exec_make_list_spread(frames, fi, base, dst, plan)?,
            RegOp::MakeMap(dst, start, pairs) => self.exec_make_map(base, dst, start, pairs)?,
            RegOp::MakeMapSpread(dst, plan) => self.exec_make_map_spread(frames, fi, base, dst, plan)?,
            RegOp::Template(dst, start, len) => self.exec_template(base, dst, start, len)?,
            RegOp::MakeClosure(dst, lambda, captures) => {
                self.exec_make_closure(frames, fi, base, dst, lambda, captures)
            }
            RegOp::MakeClass(dst, class, captures, parent, top_level) => {
                self.exec_make_class(frames, fi, base, dst, class, captures, parent, top_level)?
            }

            // ---- The `...rest` window ----
            RegOp::RestLen(dst) => set_reg(&mut reg!(dst), Value::Int(frames[fi].rest_len as i64)),
            RegOp::RestGet(dst, key) => {
                let rest = frames[fi].rest();
                match reg!(key) {
                    Value::Int(i) => {
                        let at = usize::try_from(i).ok().and_then(|i| rest.clone().nth(i));
                        let v = at.map_or(Value::Undef, |i| clone_val(&self.reg_stack[i]));
                        set_reg(&mut reg!(dst), v);
                    }
                    _ => self.exec_rest_get_slow(frames, fi, base, dst, key, rest)?,
                }
            }
            RegOp::RestGetConst(dst, i) => {
                let at = frames[fi].rest().nth(i as usize);
                let v = at.map_or(Value::Undef, |i| clone_val(&self.reg_stack[i]));
                set_reg(&mut reg!(dst), v);
            }
            RegOp::RestToList(dst) => {
                let rest = Value::list(self.reg_stack[frames[fi].rest()].to_vec());
                set_reg(&mut reg!(dst), rest);
            }
            RegOp::CallRest(dst, callee) => {
                let callee = clone_val(&reg!(callee));
                let args = frames[fi].rest_args();
                self.call_from(frames, dst, callee, None, args, profiling)?;
            }
            RegOp::TailCallRest(callee) => {
                // The frame may have made way for one at the same depth.
                if self.exec_tail_call_rest(frames, fi, base, callee, tail_hops, profiling)? {
                    return Ok(Flow::Frame);
                }
            }

            // ---- Props, harness and markup ----
            RegOp::RequirePropObj(props, first) => {
                let s = crate::jsvalue::to_string(&reg!(props));
                let prop = &syms[first as usize];
                return Err(format!(
                    "TypeError: Cannot destructure property '{prop}' of '{s}' as it is {s}."
                ));
            }
            RegOp::RequireObj(_) => return Err("TypeError: Cannot destructure property of undefined or null".into()),
            RegOp::GetPropDestr(dst, props, sym) => {
                let props = reg!(props).clone();
                let v = crate::jsvalue::index(&props, &Value::Str(syms[sym as usize].clone().into()))?;
                set_reg(&mut reg!(dst), v);
            }
            RegOp::CallHarness(dst, sym, args, argc) => {
                self.exec_call_harness(frames, fi, base, dst, sym, args, argc, profiling)?
            }
            RegOp::CallHarnessSpread(dst, sym, plan) => {
                self.exec_call_harness_spread(frames, fi, base, dst, sym, plan, profiling)?
            }
            RegOp::FragNew(slot) => {
                let mark = self.document_mark();
                frames[fi].extra.as_mut().unwrap().frags[slot as usize] = Some(FragSlot {
                    cap: crate::emit::Capture::default(),
                    mark,
                });
            }
            RegOp::FragPushStatic(slot, node) => self.exec_frag_push_static(frames, fi, slot, node)?,
            RegOp::FragPushChild(slot, v) => self.exec_frag_push_child(frames, fi, base, slot, v)?,
            RegOp::FragPushVal(slot, v) => self.exec_frag_push_val(frames, fi, base, slot, v)?,
            RegOp::FragPushDynSpecial(slot, v) => self.exec_frag_push_dyn_special(frames, fi, base, slot, v)?,
            RegOp::FragPushTokId(slot, v) => self.exec_frag_push_tok_id(frames, fi, base, slot, v)?,
            RegOp::FragFinish(dst, slot) => {
                let frag = frames[fi].extra.as_mut().unwrap().frags[slot as usize].take().unwrap();
                set_reg(&mut reg!(dst), Value::Frag(Rc::new(frag.cap.into_items()?)));
            }
            RegOp::ResolveComponent(dst, name, from, ic) => {
                self.exec_resolve_component(frames, fi, base, dst, name, from, ic)?
            }
            RegOp::ElemOpenCall(elem, frag, name, callee, plan, skip) => {
                if self.exec_elem_open_call(frames, fi, base, elem, frag, name, callee, plan)? {
                    return Ok(Flow::Jump(skip));
                }
            }
            RegOp::ElemOpenBuiltin(elem, frag, tag, plan, skip) => {
                if self.exec_elem_open_builtin(frames, fi, base, elem, frag, tag, plan)? {
                    return Ok(Flow::Jump(skip));
                }
            }
            RegOp::ElemClose(elem, frag, child) => self.exec_elem_close(frames, fi, base, elem, frag, child)?,
            RegOp::MountOpen(elem, frag, plan, spec) => {
                self.exec_mount_open(frames, fi, base, elem, frag, plan, spec)?
            }
            RegOp::MountClose(elem, frag, plan) => self.exec_mount_close(frames, fi, base, elem, frag, plan)?,

            // ---- Private members and super ----
            RegOp::GetPrivate(dst, obj, sym) => self.exec_get_private(frames, fi, base, dst, obj, sym)?,
            RegOp::SetPrivate(obj, sym, val) => self.exec_set_private(frames, fi, base, obj, sym, val)?,
            RegOp::CallPrivateMethod(dst, obj, sym, args, argc) => {
                self.exec_call_private_method(frames, fi, base, dst, obj, sym, args, argc, profiling)?
            }
            RegOp::CallPrivateMethodSpread(dst, obj, sym, plan) => {
                self.exec_call_private_method_spread(frames, fi, base, dst, obj, sym, plan, profiling)?
            }
            RegOp::SuperCall(dst, args, argc) => self.exec_super_call(frames, fi, base, dst, args, argc)?,
            RegOp::SuperCallSpread(dst, plan) => self.exec_super_call_spread(frames, fi, base, dst, plan)?,
            RegOp::SuperGet(dst, sym) => self.exec_super_get(frames, fi, base, dst, sym)?,
            RegOp::SuperMethod(dst, sym, args, argc) => {
                self.exec_super_method(frames, fi, base, dst, sym, args, argc, profiling)?
            }
            RegOp::SuperMethodSpread(dst, sym, plan) => {
                self.exec_super_method_spread(frames, fi, base, dst, sym, plan, profiling)?
            }

            // ---- Calls ----
            RegOp::CallGlobal(dst, sym, args, argc, ic) => {
                let (name, args) = (&syms[sym as usize], Args::of_frame(base, args, argc));
                if matches!(self.cached(frames[fi].ic_id, ic), Some(IcEntry::Platform)) {
                    self.call_platform(frames, dst, name, args)?;
                } else if !self.call_cached(frames, dst, ic, args, profiling)? {
                    let cache = (frames[fi].ic_id != usize::MAX && self.initializing == 0)
                        .then(|| (frames[fi].ic_id, ic as usize));
                    self.regvm_call_global(frames, dst, name, args, cache, profiling)?;
                }
            }
            RegOp::CallModMethod(dst, module, prop, args, argc, ic) => {
                let args = Args::of_frame(base, args, argc);
                if let Some(IcEntry::CompiledFunc { recv: Some(recv), .. } | IcEntry::ModPair(recv, _)) =
                    self.cached(frames[fi].ic_id, ic)
                    && crate::observe::is_root(recv, observed)
                {
                    crate::observe::field(recv, &syms[prop as usize]);
                }
                if !self.call_cached(frames, dst, ic, args, profiling)? {
                    self.exec_call_mod_method_miss(frames, fi, dst, module, prop, args, ic, profiling, observed)?;
                }
            }
            RegOp::CallModProp(dst, callee, recv, args, argc, ic) => {
                // (Any other entry has its function and receiver in the registers.)
                let cached = matches!(
                    self.cached(frames[fi].ic_id, ic),
                    Some(IcEntry::CompiledFunc { .. } | IcEntry::FastNative(_))
                );
                let args = Args::of_frame(base, args, argc);
                if cached {
                    self.call_cached(frames, dst, ic, args, profiling)?;
                } else {
                    let (callee, recv) = (take_reg(&mut reg!(callee)), take_reg(&mut reg!(recv)));
                    self.call_from(frames, dst, callee, Some(recv), args, profiling)?;
                }
            }
            RegOp::CallGlobalSpread(dst, sym, plan) => {
                let args = self.spread_args(&frames[fi], plan)?;
                self.regvm_call_global(frames, dst, &syms[sym as usize], args, None, profiling)?;
            }
            RegOp::Call(dst, callee, args, argc) => {
                let callee = clone_val(&reg!(callee));
                self.call_from(frames, dst, callee, None, Args::of_frame(base, args, argc), profiling)?;
            }
            RegOp::JinjaDictGet(dst, module, obj, key, default, ic) => {
                self.exec_jinja_dict_get_slow(frames, fi, base, dst, module, obj, key, default, ic, observed)?
            }
            RegOp::JinjaNsAppend(dst, module, ns, key, rhs, replace_last) => {
                self.exec_jinja_ns_append(frames, fi, base, dst, module, ns, key, rhs, replace_last, observed)?
            }
            RegOp::PrepMethod(callee, obj, sym) => {
                self.exec_get_attr_miss(frames, chunk, base, callee, obj, sym, profiling)?
            }
            RegOp::CallMethod(dst, obj, sym, args, argc) => {
                let args = Args::of_frame(base, args, argc);
                self.call_method(frames, chunk, dst, None, obj, sym, args, modes)?
            }
            RegOp::CallPrepared(dst, callee, obj, sym, args, argc) => {
                let args = Args::of_frame(base, args, argc);
                self.call_method(frames, chunk, dst, Some(callee), obj, sym, args, modes)?
            }
            RegOp::Push(dst, callee, obj, sym, item) => {
                let found = (callee != u16::MAX).then_some(callee);
                let args = Args::of_frame(base, item, 1);
                self.call_method(frames, chunk, dst, found, obj, sym, args, modes)?
            }
            RegOp::CallWithRecv(dst, callee, recv, args, argc) => {
                let (callee, recv) = (take_reg(&mut reg!(callee)), take_reg(&mut reg!(recv)));
                let args = Args::of_frame(base, args, argc);
                self.call_from(frames, dst, callee, Some(recv), args, profiling)?;
            }
            RegOp::CallSpread(dst, callee, plan) => {
                let callee = clone_val(&reg!(callee));
                self.call_spread(frames, dst, callee, None, plan, profiling)?;
            }
            RegOp::CallWithRecvSpread(dst, callee, recv, plan) => {
                let (callee, recv) = (clone_val(&reg!(callee)), clone_val(&reg!(recv)));
                self.call_spread(frames, dst, callee, Some(recv), plan, profiling)?;
            }
            RegOp::CallMethodSpread(dst, obj, sym, plan) => {
                self.exec_call_method_spread(frames, chunk, base, dst, obj, sym, plan, profiling)?
            }
            RegOp::OptCall(dst, callee, args, argc, short) => {
                if matches!(reg!(callee), Value::None | Value::Undef) {
                    return Ok(Flow::Jump(short));
                }
                let callee = clone_val(&reg!(callee));
                self.call_from(frames, dst, callee, None, Args::of_frame(base, args, argc), profiling)?;
            }
            RegOp::OptCallSpread(dst, callee, plan, short) => {
                if matches!(reg!(callee), Value::None | Value::Undef) {
                    return Ok(Flow::Jump(short));
                }
                let callee = clone_val(&reg!(callee));
                self.call_spread(frames, dst, callee, None, plan, profiling)?;
            }
            RegOp::OptCallWithRecv(dst, callee, recv, args, argc, short) => {
                if matches!(reg!(callee), Value::None | Value::Undef) {
                    return Ok(Flow::Jump(short));
                }
                let (callee, recv) = (clone_val(&reg!(callee)), clone_val(&reg!(recv)));
                let args = Args::of_frame(base, args, argc);
                self.call_from(frames, dst, callee, Some(recv), args, profiling)?;
            }
            RegOp::OptCallWithRecvSpread(dst, callee, recv, plan, short) => {
                if matches!(reg!(callee), Value::None | Value::Undef) {
                    return Ok(Flow::Jump(short));
                }
                let (callee, recv) = (clone_val(&reg!(callee)), clone_val(&reg!(recv)));
                self.call_spread(frames, dst, callee, Some(recv), plan, profiling)?;
            }
            RegOp::ArrayFill(dst, ctor, count, args, argc, is_new) => {
                self.exec_array_fill(frames, fi, base, dst, ctor, count, args, argc, is_new, profiling)?
            }
            RegOp::ArrayFillSpread(dst, ctor, count, plan, is_new) => {
                self.exec_array_fill_spread(frames, fi, base, dst, ctor, count, plan, is_new, profiling)?
            }
            RegOp::New(dst, ctor, args, argc) => self.exec_new(frames, base, dst, ctor, args, argc, profiling)?,
            RegOp::NewSpread(dst, ctor, plan) => self.exec_new_spread(frames, fi, base, dst, ctor, plan)?,
            RegOp::Delete(dst, obj, key) => self.exec_delete(&frames[fi], dst, obj, key)?,

            // ---- Iteration and destructuring ----
            RegOp::Keys(dst, src) => self.exec_keys(frames, fi, base, dst, src)?,
            RegOp::IterInit(slot, src) => self.exec_iter_init(frames, fi, base, slot, src)?,
            RegOp::IterEnd(slot) => frames[fi].extra.as_mut().unwrap().iters[slot as usize] = None,
            RegOp::ToArray(dst, src) => self.exec_to_array(base, dst, src)?,
            RegOp::SpreadSnap(dst, src) => self.exec_spread_snap(base, dst, src)?,
            RegOp::MapSpreadSnap(dst, src) => self.exec_map_spread_snap(frames, fi, base, dst, src)?,
            RegOp::JsxSpreadSnap(dst, src) => self.exec_jsx_spread_snap(base, dst, src)?,
            RegOp::SliceFrom(dst, list, start) => self.exec_slice_from(base, dst, list, start),
            RegOp::ObjectRest(dst, src, keys, n) => self.exec_object_rest(base, dst, src, keys, n),

            // ---- Control flow ----
            RegOp::JumpBack(to, cost) => {
                self.spend_n(cost as u64)?;
                return Ok(Flow::Jump(to));
            }
            RegOp::JumpIfLt(a, b, to) => {
                if crate::jsvalue::truthy(&self.exec_bin_slow(BinOp::Lt, base, a, b)?) {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::JumpIfNotLt(a, b, to) => {
                if !crate::jsvalue::truthy(&self.exec_bin_slow(BinOp::Lt, base, a, b)?) {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::JumpIfInstanceOf(a, b, to) => {
                if self.regvm_instanceof(&frames[fi], a, b)? {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::JumpIfNotInstanceOf(a, b, to) => {
                if !self.regvm_instanceof(&frames[fi], a, b)? {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::JumpIfInstanceOfGlobal(a, sym, ic, to) => {
                if self.regvm_instanceof_global(&frames[fi], a, sym, ic, observed)? {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::JumpIfNotInstanceOfGlobal(a, sym, ic, to) => {
                if !self.regvm_instanceof_global(&frames[fi], a, sym, ic, observed)? {
                    return Ok(Flow::Jump(to));
                }
            }
            RegOp::Throw(r) => {
                self.sync_frame(&frames[fi]);
                let v = clone_val(&reg!(r));
                return Err(self.throw_value(v));
            }
            RegOp::Rethrow(text, val) => {
                self.sync_frame(&frames[fi]);
                let text = crate::jsvalue::to_string(&reg!(text));
                let v = clone_val(&reg!(val));
                return Err(self.rethrow_value(text, v));
            }
            RegOp::Await(dst, src) => {
                if self.initializing > 0 {
                    return Err("module initializers cannot await".into());
                }
                let val = clone_val(&reg!(src));
                self.sync_frame(&frames[fi]);
                let v = self.resolve_promise(&val)?;
                set_reg(&mut reg!(dst), v);
            }
            RegOp::RuntimeError(sym) => return Err(syms[sym as usize].to_string()),

            RegOp::Move(..)
            | RegOp::LoadConst(..)
            | RegOp::LoadInt(..)
            | RegOp::LoadBool(..)
            | RegOp::LoadUndef(_)
            | RegOp::LoadNull(_)
            | RegOp::StrictEq(..)
            | RegOp::StrictNe(..)
            | RegOp::Not(..)
            | RegOp::Truthy(..)
            | RegOp::IsType(..)
            | RegOp::MakeList(..)
            | RegOp::OptCheck(..)
            | RegOp::IterNext(..)
            | RegOp::Jump(_)
            | RegOp::JumpIfFalsy(..)
            | RegOp::JumpIfTruthy(..)
            | RegOp::JumpIfPresent(..)
            | RegOp::JumpIfUndef(..)
            | RegOp::JumpIfNotUndef(..)
            | RegOp::JumpIfNull(..)
            | RegOp::JumpIfNotNull(..)
            | RegOp::JumpIfType(..)
            | RegOp::JumpIfNotType(..)
            | RegOp::JumpIfStrictEq(..)
            | RegOp::JumpIfStrictNe(..)
            | RegOp::JumpIfConst(..)
            | RegOp::JumpIfNotConst(..)
            | RegOp::Return(..) => unreachable!("the loop runs every case of this instruction"),
        }
        // A call pushes its frame.
        Ok(if frames.len() - 1 == fi {
            Flow::Next
        } else {
            Flow::Frame
        })
    }
}

#[path = "call.rs"]
mod call;
#[path = "hot.rs"]
mod hot;
#[path = "ops.rs"]
mod ops;
