use super::*;
use crate::interp::{Interp, RResult};
use crate::value::{Env, Map, Value, VarCell};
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

struct FrameExtra {
    cells: Vec<Rc<VarCell>>,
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
    rest_len: u16,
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

/// Optional per-call frame initialization parameters for `push_vm_frame`.
#[derive(Default)]
pub(super) struct FrameInit {
    pub this_val: Option<Value>,
    pub ctor_this: Option<Value>,
    pub home: Option<Rc<crate::value::Class>>,
    pub self_val: Option<Value>,
    pub cached_ic_id: Option<usize>,
}

#[derive(Default)]
pub(crate) struct VmFramePool(Vec<Vec<VmFrame>>);

impl Clone for VmFramePool {
    fn clone(&self) -> Self {
        Self(Vec::new())
    }
}

impl VmFramePool {
    #[inline]
    fn take(&mut self) -> Vec<VmFrame> {
        self.0.pop().unwrap_or_else(|| Vec::with_capacity(8))
    }
    #[inline]
    fn put(&mut self, mut frames: Vec<VmFrame>) {
        frames.clear();
        if self.0.len() < 8 {
            self.0.push(frames);
        }
    }
}

#[inline]
fn env_has(env: Option<&Rc<Env>>, sym: &Sym) -> bool {
    env.is_some_and(|e| e.locals.iter().any(|(n, _)| n == sym))
}

#[inline(never)]
fn drop_val_heap(v: Value) {
    drop(v);
}

#[inline(never)]
fn clone_val_heap(v: &Value) -> Value {
    v.clone()
}

/// Write `val` into a register slot without calling `drop_in_place<Value>` when the previous
/// value is one of the 5 copy-only scalar variants (contiguous discriminants `0..=4`).
#[inline(always)]
fn set_reg(slot: &mut Value, val: Value) {
    match std::mem::replace(slot, val) {
        Value::Undef | Value::None | Value::Bool(_) | Value::Int(_) | Value::Float(_) => {}
        other => drop_val_heap(other),
    }
}

/// Clone a `Value` inline for copy-only scalar variants, outlining `Rc` clones to keep
/// `regvm_loop` compact inside L1 I-cache.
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

/// Read a string property off a `Value::Map` inline (plain objects and `simple_props` class
/// instances with empty `hidden`). Returns `None` when class getters/methods/hidden must run.
#[inline]
fn read_map_prop(recv: &Value, m: &Rc<crate::value::Object>, key: &str, observing: bool) -> Option<Value> {
    match m.ext() {
        None => {
            if observing {
                crate::observe::field(recv, key);
            }
            Some(match m.read().get(key) {
                Some(v) => clone_val(v),
                None => crate::intrinsic::member(recv, key).unwrap_or(Value::Undef),
            })
        }
        Some(e) => match m.read().get(key) {
            Some(v) => Some(clone_val(v)),
            None if e.class.simple_props && key != "constructor" && e.hidden.borrow().is_empty() => {
                Some(crate::intrinsic::member(recv, key).unwrap_or(Value::Undef))
            }
            None => None,
        },
    }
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
        let ic_id = self.ic_store.get_or_alloc(chunk.id, module.id, chunk.num_ic);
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
    fn regvm_load_global(&mut self, sym: &Sym, env: Option<&Rc<Env>>, observing: bool) -> RResult<Value> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == sym {
                    let v = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&v) {
                        return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
                    }
                    if observing && matches!(v, Value::Map(_)) {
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
            if observing && matches!(cached, Value::Map(_)) {
                crate::observe::escape(cached);
            }
            return Ok(cached.clone());
        }
        let v = self.lookup_non_local(sym, observing)?;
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
        observing: bool,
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
            if observing && matches!(recv, Value::Map(_)) {
                crate::observe::field(recv, prop_sym);
            }
            return Ok((recv.clone(), prop.clone()));
        }
        let recv = self.regvm_load_global(mod_sym, None, false)?;
        let prop = self.get_prop(&recv, prop_sym)?;
        let cacheable = self.initializing == 0
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            self.mod_prop_cache.insert(key, (recv.clone(), prop.clone()));
        }
        Ok((recv, prop))
    }

    /// Fast path for `Object.assign(target, sources...)` directly on `self.reg_stack`.
    /// Returns `true` when `target` is an unfrozen `Map` and every source is `Map`/`None`/`Undef`.
    fn fast_object_assign(&mut self, target_idx: usize, src_start: usize, src_count: usize, dst_idx: usize) -> bool {
        let Value::Map(target) = &self.reg_stack[target_idx] else {
            return false;
        };
        if target.is_frozen() {
            return false;
        }
        let mut extra = 0usize;
        for i in 0..src_count {
            match &self.reg_stack[src_start + i] {
                Value::Undef | Value::None => {}
                Value::Map(src) if !Rc::ptr_eq(target, src) => {
                    extra += src.read().len();
                }
                _ => return false,
            }
        }
        let target_val = self.reg_stack[target_idx].clone();
        if extra > 0 {
            let Ok(mut w) = target.write() else {
                return false;
            };
            w.reserve(extra);
            for i in 0..src_count {
                if let Value::Map(src) = &self.reg_stack[src_start + i] {
                    let r = src.read();
                    for (k, v) in r.iter() {
                        crate::value::note_write(&target_val, v);
                        crate::jsvalue::obj_insert(&mut w, k.clone(), v.clone());
                    }
                }
            }
        }
        self.reg_stack[dst_idx] = target_val;
        true
    }

    /// Execute an inline-cached ultra-hot native builtin directly on `self.reg_stack`.
    /// Returns `true` when handled, or `false` to fall back to general dispatch (e.g. non-Map
    /// argument to `Object.keys`).
    #[inline(never)]
    fn exec_fast_native(&mut self, native: FastNative, base: usize, dst: u16, arg_start: usize, argc: usize) -> bool {
        match native {
            FastNative::IsPlainObject => {
                let b = argc > 0 && matches!(self.reg_stack[arg_start], Value::Map(_));
                self.reg_stack[base + dst as usize] = Value::Bool(b);
                true
            }
            FastNative::IsArray => {
                let b = argc > 0 && matches!(self.reg_stack[arg_start], Value::List(_));
                self.reg_stack[base + dst as usize] = Value::Bool(b);
                true
            }
            FastNative::ObjectKeys => {
                if argc > 0
                    && let Value::Map(m) = &self.reg_stack[arg_start]
                {
                    let keys: Vec<Value> = m.read().keys().map(|k| Value::Str(k.clone().into())).collect();
                    self.reg_stack[base + dst as usize] = Value::list(keys);
                    true
                } else {
                    false
                }
            }
            FastNative::ObjectValues => {
                if argc > 0
                    && let Value::Map(m) = &self.reg_stack[arg_start]
                {
                    let vals: Vec<Value> = m.read().values().cloned().collect();
                    self.reg_stack[base + dst as usize] = Value::list(vals);
                    true
                } else {
                    false
                }
            }
            FastNative::ObjectAssign => {
                argc >= 1 && self.fast_object_assign(arg_start, arg_start + 1, argc - 1, base + dst as usize)
            }
            _ => self.exec_jinja_fast(native, base, dst, arg_start, argc),
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn regvm_instanceof(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        pc: usize,
        a: u16,
        b: u16,
    ) -> RResult<bool> {
        match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
            (Value::Map(m), Value::Class(c)) => Ok(m.class().is_some_and(|k| k.is_a(c))),
            (_, Value::Class(_)) => Ok(false),
            _ => self.regvm_instanceof_slow(frames, fi, base, pc, a, b),
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn regvm_instanceof_slow(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        pc: usize,
        a: u16,
        b: u16,
    ) -> RResult<bool> {
        match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
            (Value::Coll(c), Value::Native(n)) if &**n == "Map" => Ok(!c.read().set),
            (Value::Coll(c), Value::Native(n)) if &**n == "Set" => Ok(c.read().set),
            (_, Value::Native(n)) if matches!(&**n, "Map" | "Set") => Ok(false),
            _ => {
                frames[fi].pc = pc;
                self.sync_frame(&frames[fi]);
                let va = self.reg_stack[base + a as usize].clone();
                let vb = self.reg_stack[base + b as usize].clone();
                Ok(crate::jsvalue::truthy(&self.bin(BinOp::InstanceOf, &va, &vb)?))
            }
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn regvm_instanceof_global(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        pc: usize,
        a: u16,
        sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<bool> {
        let ic_id = frames[fi].ic_id;
        if ic_id != usize::MAX
            && self.initializing == 0
            && let IcEntry::Val(ref rhs) = self.ic_store.arena[ic_id][ic as usize]
        {
            match (&self.reg_stack[base + a as usize], rhs) {
                (Value::Map(m), Value::Class(c)) => return Ok(m.class().is_some_and(|k| k.is_a(c))),
                (_, Value::Class(_)) => return Ok(false),
                (Value::Coll(c), Value::Native(n)) if &**n == "Map" => return Ok(!c.read().set),
                (Value::Coll(c), Value::Native(n)) if &**n == "Set" => return Ok(c.read().set),
                (_, Value::Native(n)) if matches!(&**n, "Map" | "Set") => return Ok(false),
                _ => {}
            }
        }
        self.regvm_instanceof_global_slow(frames, fi, base, pc, a, sym, ic, observing)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn regvm_instanceof_global_slow(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        pc: usize,
        a: u16,
        sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<bool> {
        frames[fi].pc = pc;
        let ic_id = frames[fi].ic_id;
        self.sync_scope(&frames[fi].module);
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let rhs = self.regvm_load_global(sym_ref, env_ref, observing)?;
        if ic_id != usize::MAX && self.initializing == 0 && !env_has(env_ref, sym_ref) {
            self.ic_store.arena[ic_id][ic as usize] = IcEntry::Val(rhs.clone());
        }
        match (&self.reg_stack[base + a as usize], &rhs) {
            (Value::Map(m), Value::Class(c)) => Ok(m.class().is_some_and(|k| k.is_a(c))),
            (_, Value::Class(_)) => Ok(false),
            (Value::Coll(c), Value::Native(n)) if &**n == "Map" => Ok(!c.read().set),
            (Value::Coll(c), Value::Native(n)) if &**n == "Set" => Ok(c.read().set),
            (_, Value::Native(n)) if matches!(&**n, "Map" | "Set") => Ok(false),
            _ => {
                let va = self.reg_stack[base + a as usize].clone();
                self.sync_frame(&frames[fi]);
                Ok(crate::jsvalue::truthy(&self.bin(BinOp::InstanceOf, &va, &rhs)?))
            }
        }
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

    /// Compact hot frame push for `chunk.fast_frame` (`simple_params`, no `cells`/`iters`,
    /// non-cell `this_slot`, `!profiling`), including zero-copy `virtual_rest` windows and
    /// register-bound `this`. Kept non-inlined so `regvm_loop` stays inside L1 I-cache.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_fast_frame(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        env: Option<Rc<Env>>,
        dst: u16,
        new_base: usize,
        a_start: usize,
        ac: usize,
        move_args: bool,
        this_val: Option<Value>,
        callee_ic: usize,
    ) -> RResult<()> {
        self.spend()?;
        if self.depth >= 400 {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
        self.depth += 1;
        let needed = new_base + chunk.num_regs as usize;
        if self.reg_stack.len() < needed {
            self.reg_stack.resize(needed, Value::Undef);
        }
        let np = chunk.param_slots.len();
        let copy = ac.min(np);
        if move_args {
            for i in 0..copy {
                let v = std::mem::replace(&mut self.reg_stack[a_start + i], Value::Undef);
                set_reg(&mut self.reg_stack[new_base + i], v);
            }
        } else {
            for i in 0..copy {
                let v = clone_val(&self.reg_stack[a_start + i]);
                set_reg(&mut self.reg_stack[new_base + i], v);
            }
        }
        for i in copy..np {
            set_reg(&mut self.reg_stack[new_base + i], Value::Undef);
        }
        let (rest_start, rest_len) = if chunk.virtual_rest {
            ((a_start + np) as u32, ac.saturating_sub(np) as u16)
        } else {
            if move_args {
                for i in copy..ac {
                    set_reg(&mut self.reg_stack[a_start + i], Value::Undef);
                }
            }
            (0, 0)
        };
        if let Some(LocalSlot::Reg(r)) = chunk.this_slot {
            set_reg(
                &mut self.reg_stack[new_base + r as usize],
                this_val.unwrap_or(Value::Undef),
            );
        }
        frames.push(VmFrame {
            chunk,
            module,
            env,
            pc: 0,
            base: new_base,
            ic_id: callee_ic,
            rest_start,
            rest_len,
            dst,
            extra: None,
        });
        Ok(())
    }

    /// Push a compiled VM frame onto `frames`, binding `argc` arguments from `arg_src` (or from
    /// `arg_vec` when `arg_src` is `None`). `arg_src` carries `(start, argc, move_args)`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_vm_frame(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        env: Option<Rc<Env>>,
        dst: u16,
        new_base: usize,
        arg_src: Option<(usize, usize, bool)>,
        arg_vec: Option<Vec<Value>>,
        init: FrameInit,
        profiling: bool,
    ) -> RResult<()> {
        self.spend()?;
        if self.depth >= 400 {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
        self.depth += 1;
        let np = chunk.param_slots.len();
        let mut frame_base = new_base;
        let mut rest_start: u32 = 0;
        let mut rest_len: u16 = 0;
        if chunk.virtual_rest && arg_src.is_none() {
            // Place `arg_vec` rest arguments right before `frame_base` on `reg_stack`.
            let vec_len = arg_vec.as_ref().map_or(0, Vec::len);
            let rlen = vec_len.saturating_sub(np);
            rest_start = new_base as u32;
            rest_len = rlen as u16;
            frame_base = new_base + rlen;
        }
        let needed = frame_base + chunk.num_regs as usize;
        if self.reg_stack.len() < needed {
            self.reg_stack.resize(needed, Value::Undef);
        }
        let cells = if chunk.num_cells > 0 {
            let run = self.run;
            (0..chunk.num_cells)
                .map(|_| Rc::new(VarCell::new(run, Value::Undef)))
                .collect()
        } else {
            Vec::new()
        };
        if chunk.simple_params {
            if let Some((src, argc, move_args)) = arg_src {
                let copy = argc.min(np);
                if move_args {
                    for i in 0..copy {
                        let v = std::mem::replace(&mut self.reg_stack[src + i], Value::Undef);
                        self.reg_stack[frame_base + i] = v;
                    }
                } else {
                    for i in 0..copy {
                        let v = self.reg_stack[src + i].clone();
                        self.reg_stack[frame_base + i] = v;
                    }
                }
                for i in copy..np {
                    self.reg_stack[frame_base + i] = Value::Undef;
                }
                if chunk.virtual_rest {
                    rest_start = (src + np) as u32;
                    rest_len = argc.saturating_sub(np) as u16;
                } else if move_args {
                    for i in copy..argc {
                        self.reg_stack[src + i] = Value::Undef;
                    }
                }
            } else if let Some(args) = arg_vec {
                let mut it = args.into_iter();
                for i in 0..np {
                    self.reg_stack[frame_base + i] = it.next().unwrap_or(Value::Undef);
                }
                if chunk.virtual_rest {
                    for (i, v) in it.enumerate() {
                        self.reg_stack[new_base + i] = v;
                    }
                }
            }
        } else if let Some((src, argc, move_args)) = arg_src {
            for (i, slot) in chunk.param_slots.iter().enumerate() {
                let v = if i < argc {
                    if move_args {
                        std::mem::replace(&mut self.reg_stack[src + i], Value::Undef)
                    } else {
                        self.reg_stack[src + i].clone()
                    }
                } else {
                    Value::Undef
                };
                match *slot {
                    LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = v,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = v,
                }
            }
            if chunk.virtual_rest {
                rest_start = (src + np) as u32;
                rest_len = argc.saturating_sub(np) as u16;
            } else if let Some(rest_slot) = chunk.rest_param {
                let rest = if argc > np {
                    let mut v = Vec::with_capacity(argc - np);
                    if move_args {
                        for i in np..argc {
                            v.push(std::mem::replace(&mut self.reg_stack[src + i], Value::Undef));
                        }
                    } else {
                        for i in np..argc {
                            v.push(self.reg_stack[src + i].clone());
                        }
                    }
                    Value::list(v)
                } else {
                    Value::list(Vec::new())
                };
                match rest_slot {
                    LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = rest,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = rest,
                }
            } else if move_args && argc > np {
                for i in np..argc {
                    self.reg_stack[src + i] = Value::Undef;
                }
            }
        } else {
            let mut it = arg_vec.unwrap_or_default().into_iter();
            for slot in &chunk.param_slots {
                let v = it.next().unwrap_or(Value::Undef);
                match *slot {
                    LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = v,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = v,
                }
            }
            if chunk.virtual_rest {
                for (i, v) in it.enumerate() {
                    self.reg_stack[new_base + i] = v;
                }
            } else if let Some(rest_slot) = chunk.rest_param {
                let rest = Value::list(it.collect());
                match rest_slot {
                    LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = rest,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = rest,
                }
            }
        }
        let FrameInit {
            this_val,
            ctor_this,
            home,
            self_val,
            cached_ic_id,
        } = init;
        if let Some(slot) = chunk.self_slot {
            let sv = self_val.unwrap_or(Value::Undef);
            match slot {
                LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = sv,
                LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = sv,
            }
        }
        if let Some(slot) = chunk.priv_slot {
            let mut chain: Vec<Value> = env
                .as_ref()
                .and_then(|e| {
                    e.locals
                        .iter()
                        .rev()
                        .find(|(n, _)| &**n == "\0private.context")
                        .map(|(_, c)| c.value.borrow().clone())
                })
                .and_then(|v| match v {
                    Value::List(l) => Some(l.read().clone()),
                    _ => None,
                })
                .unwrap_or_default();
            if let Some(owner) = &home {
                chain.insert(0, Value::Class(owner.clone()));
            }
            let pv = Value::list(chain);
            match slot {
                LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = pv,
                LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = pv,
            }
        }
        if let Some(slot) = chunk.super_slot {
            let sup = home.map_or(Value::Undef, Value::Class);
            match slot {
                LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = sup,
                LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = sup,
            }
        }
        if let Some(slot) = chunk.this_slot {
            let tv = this_val.unwrap_or(Value::Undef);
            match slot {
                LocalSlot::Reg(r) => self.reg_stack[frame_base + r as usize] = tv,
                LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = tv,
            }
        }
        let iters = if chunk.num_iters > 0 {
            (0..chunk.num_iters).map(|_| None).collect()
        } else {
            Vec::new()
        };
        let frags = if chunk.num_frags > 0 {
            (0..chunk.num_frags).map(|_| None).collect()
        } else {
            Vec::new()
        };
        let elems = if chunk.num_elems > 0 {
            (0..chunk.num_elems).map(|_| None).collect()
        } else {
            Vec::new()
        };
        let profile_start = if profiling && chunk.name.is_some() {
            crate::interp::profile_push_frame();
            Some(std::time::Instant::now())
        } else {
            None
        };
        let extra = if !cells.is_empty()
            || !iters.is_empty()
            || !frags.is_empty()
            || !elems.is_empty()
            || ctor_this.is_some()
            || profile_start.is_some()
        {
            Some(Box::new(FrameExtra {
                cells,
                iters,
                frags,
                elems,
                ctor_this,
                profile_start,
            }))
        } else {
            None
        };
        let ic_id = if let Some(id) = cached_ic_id {
            id
        } else if self.initializing == 0 && chunk.num_ic > 0 {
            self.ic_store.get_or_alloc(chunk.id, module.id, chunk.num_ic)
        } else {
            usize::MAX
        };
        frames.push(VmFrame {
            chunk,
            module,
            env,
            pc: 0,
            base: frame_base,
            ic_id,
            rest_start,
            rest_len,
            dst,
            extra,
        });
        Ok(())
    }

    /// Execute a compiled `Chunk` iteratively on `self.reg_stack`.
    pub(crate) fn run_regvm(
        &mut self,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        args: Vec<Value>,
        env: Option<Rc<Env>>,
        this_val: Option<Value>,
    ) -> RResult<Value> {
        self.run_regvm_ex(chunk, module, args, env, this_val, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_regvm_ex(
        &mut self,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        args: Vec<Value>,
        env: Option<Rc<Env>>,
        this_val: Option<Value>,
        home: Option<Rc<crate::value::Class>>,
        self_val: Option<Value>,
    ) -> RResult<Value> {
        let entry_base = self.reg_stack.len();
        let saved_scope = self.scope.clone();
        let saved_line = self.line;
        let saved_depth = self.depth;
        let profiling = crate::interp::profiling_active();
        let observing = crate::observe::active();
        let mut frames = self.vm_frame_pool.take();

        if let Err(e) = self.push_vm_frame(
            &mut frames,
            chunk,
            module,
            env,
            0,
            entry_base,
            None,
            Some(args),
            FrameInit {
                this_val,
                home,
                self_val,
                ..FrameInit::default()
            },
            profiling,
        ) {
            self.vm_frame_pool.put(frames);
            self.reg_stack.truncate(entry_base);
            self.scope = saved_scope;
            self.depth = saved_depth;
            return Err(e);
        }

        let res = self.regvm_loop(&mut frames, profiling, observing, false);

        // Unwind any remaining frames on error, appending stack frames & closing profile entries.
        let final_res = match res {
            Ok(LoopExit::Done(v)) => Ok(v),
            Ok(LoopExit::Await { .. }) => unreachable!(),
            Err(mut e) => {
                self.unwind_frames(&mut frames, &mut e);
                Err(e)
            }
        };

        self.vm_frame_pool.put(frames);

        self.reg_stack.truncate(entry_base);
        self.scope = saved_scope;
        self.depth = saved_depth;
        self.line = saved_line;
        final_res
    }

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
        let entry_base = self.reg_stack.len();
        let saved_scope = self.scope.clone();
        let saved_line = self.line;
        let saved_depth = self.depth;
        let saved_run = self.run;
        let profiling = crate::interp::profiling_active();
        let observing = crate::observe::active();
        let mut frames = self.vm_frame_pool.take();

        if let Err(e) = self.push_vm_frame(
            &mut frames,
            chunk,
            module,
            env,
            0,
            entry_base,
            None,
            Some(args),
            FrameInit {
                this_val,
                home,
                self_val,
                ..FrameInit::default()
            },
            profiling,
        ) {
            self.vm_frame_pool.put(frames);
            self.reg_stack.truncate(entry_base);
            self.scope = saved_scope;
            self.depth = saved_depth;
            self.line = saved_line;
            self.run = saved_run;
            return Err(e);
        }

        let outcome = self.regvm_loop(&mut frames, profiling, observing, true);
        self.finish_regvm_activation(frames, entry_base, result.clone(), outcome);
        self.scope = saved_scope;
        self.depth = saved_depth;
        self.line = saved_line;
        self.run = saved_run;
        Ok(Value::Promise(result))
    }

    /// Resume a suspended `async` activation after its awaited `Promise` has settled.
    pub(crate) fn resume_activation(&mut self, mut activation: Activation) -> RResult<()> {
        let entry_base = self.reg_stack.len();
        let saved_scope = self.scope.clone();
        let saved_line = self.line;
        let saved_depth = self.depth;
        let saved_run = self.run;
        let profiling = crate::interp::profiling_active();
        let observing = crate::observe::active();

        self.run = activation.run;
        self.depth = 1;
        self.scope = activation.frame.module.clone();
        self.reg_stack.extend(activation.regs);
        activation.frame.base = entry_base;
        activation.frame.ic_id = if self.initializing == 0 && activation.frame.chunk.num_ic > 0 {
            self.ic_store.get_or_alloc(
                activation.frame.chunk.id,
                activation.frame.module.id,
                activation.frame.chunk.num_ic,
            )
        } else {
            usize::MAX
        };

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
                    set_reg(&mut self.reg_stack[entry_base + dst as usize], val);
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
        let outcome = early.unwrap_or_else(|| self.regvm_loop(&mut frames, profiling, observing, true));
        self.finish_regvm_activation(frames, entry_base, activation.result, outcome);
        self.scope = saved_scope;
        self.depth = saved_depth;
        self.line = saved_line;
        self.run = saved_run;
        Ok(())
    }

    fn finish_regvm_activation(
        &mut self,
        mut frames: Vec<VmFrame>,
        entry_base: usize,
        result: Rc<crate::effects::Promise>,
        outcome: RResult<LoopExit>,
    ) {
        let realm = self.realm.as_ref().expect("execution realm").clone();
        match outcome {
            Ok(LoopExit::Await { val, dst }) => {
                let mut frame = frames.pop().expect("suspended root frame");
                let n = frame.chunk.num_regs as usize;
                let mut regs = Vec::with_capacity(n);
                for slot in &mut self.reg_stack[entry_base..entry_base + n] {
                    regs.push(std::mem::replace(slot, Value::Undef));
                }
                self.reg_stack.truncate(entry_base);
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
                self.reg_stack.truncate(entry_base);
                realm.borrow_mut().resolve(self.task, &result, value);
            }
            Err(error) if error == crate::interp::SUSPEND => {
                let mut ignored = error;
                self.unwind_frames(&mut frames, &mut ignored);
                self.vm_frame_pool.put(frames);
                self.reg_stack.truncate(entry_base);
            }
            Err(mut text) => {
                self.unwind_frames(&mut frames, &mut text);
                self.vm_frame_pool.put(frames);
                self.reg_stack.truncate(entry_base);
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

    /// Shared frame push for `IcEntry::CompiledFunc` hits in `CallGlobal` and `CallModMethod`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn push_ic_compiled(
        &mut self,
        frames: &mut Vec<VmFrame>,
        callee_chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        dst: u16,
        new_base: usize,
        a_start: usize,
        ac: usize,
        callee_ic: usize,
        profiling: bool,
    ) -> RResult<()> {
        if callee_chunk.fast_frame && !profiling {
            self.push_fast_frame(
                frames,
                callee_chunk,
                module,
                None,
                dst,
                new_base,
                a_start,
                ac,
                true,
                None,
                callee_ic,
            )
        } else {
            self.push_vm_frame(
                frames,
                callee_chunk,
                module,
                None,
                dst,
                new_base,
                Some((a_start, ac, true)),
                None,
                FrameInit {
                    cached_ic_id: Some(callee_ic),
                    ..FrameInit::default()
                },
                profiling,
            )
        }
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
            let start = if popped.rest_len > 0 && popped.rest_start as usize + popped.rest_len as usize == popped.base {
                popped.rest_start as usize
            } else {
                popped.base
            };
            let end = (popped.base + popped.chunk.num_regs as usize).min(self.reg_stack.len());
            for slot in &mut self.reg_stack[start..end] {
                set_reg(slot, Value::Undef);
            }
        }
    }

    fn regvm_loop(
        &mut self,
        frames: &mut Vec<VmFrame>,
        profiling: bool,
        observing: bool,
        suspend: bool,
    ) -> RResult<LoopExit> {
        let mut tail_hops: usize = 0;
        'frame: loop {
            let fi = frames.len() - 1;
            let base = frames[fi].base;
            let ic_id = frames[fi].ic_id;
            let chunk = frames[fi].chunk.clone();
            let ops = chunk.ops.as_slice();
            let consts = chunk.consts.as_slice();
            let syms = chunk.syms.as_slice();
            let mut pc = frames[fi].pc;

            macro_rules! try_op {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(err) => {
                            if frames.len() - 1 == fi {
                                frames[fi].pc = pc;
                            }
                            self.handle_exception(frames, err)?;
                            tail_hops = 0;
                            continue 'frame;
                        }
                    }
                };
            }

            loop {
                let op_pc = pc;
                let op = ops[op_pc];
                pc = op_pc + 1;

                match op {
                    RegOp::LoadConst(dst, idx) => {
                        set_reg(
                            &mut self.reg_stack[base + dst as usize],
                            clone_val(&consts[idx as usize]),
                        );
                    }
                    RegOp::LoadFreshRegex(dst, idx) => {
                        let v = match &consts[idx as usize] {
                            Value::Regex(r) => Value::Regex(Rc::new(r.fresh())),
                            other => clone_val(other),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                    }
                    RegOp::LoadInt(dst, imm) => {
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(imm as i64));
                    }
                    RegOp::LoadBool(dst, b) => {
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(b));
                    }
                    RegOp::LoadUndef(dst) => {
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Undef);
                    }
                    RegOp::LoadNull(dst) => {
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::None);
                    }
                    RegOp::LoadTdz(dst) => {
                        set_reg(&mut self.reg_stack[base + dst as usize], crate::interp::uninitialized());
                    }
                    RegOp::Move(dst, src) => {
                        let v = clone_val(&self.reg_stack[base + src as usize]);
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                    }
                    RegOp::CheckTdz(reg, sym) => {
                        if crate::interp::is_uninitialized(&self.reg_stack[base + reg as usize]) {
                            let name = &syms[sym as usize];
                            try_op!(Err(format!(
                                "ReferenceError: Cannot access '{name}' before initialization"
                            )));
                        }
                    }
                    RegOp::LoadCell(dst, cell, sym) => {
                        try_op!(self.exec_load_cell(frames, fi, base, dst, cell, sym));
                    }
                    RegOp::StoreCell(cell, src, sym) => {
                        try_op!(self.exec_store_cell(frames, fi, base, cell, src, sym));
                    }
                    RegOp::InitCell(cell, src) => {
                        self.exec_init_cell(frames, fi, base, cell, src);
                    }
                    RegOp::InitCellTdz(cell) => {
                        frames[fi].extra.as_mut().unwrap().cells[cell as usize] =
                            Rc::new(VarCell::new(self.run, crate::interp::uninitialized()));
                    }
                    RegOp::ForkCell(cell) => {
                        self.exec_fork_cell(frames, fi, cell);
                    }
                    RegOp::LoadGlobal(dst, sym, ic) => {
                        if ic_id != usize::MAX
                            && self.initializing == 0
                            && let IcEntry::Val(ref cached) = self.ic_store.arena[ic_id][ic as usize]
                        {
                            if observing && matches!(cached, Value::Map(_)) {
                                crate::observe::escape(cached);
                            }
                            set_reg(&mut self.reg_stack[base + dst as usize], clone_val(cached));
                            continue;
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_load_global_miss(frames, fi, base, dst, sym, ic, observing));
                    }
                    RegOp::LoadModProp(callee_dst, recv_dst, mod_sym, prop_sym, ic) => {
                        if ic_id != usize::MAX && self.initializing == 0 {
                            match &self.ic_store.arena[ic_id][ic as usize] {
                                IcEntry::ModFunc { func, recv } => {
                                    if observing
                                        && let Some(r) = recv
                                        && matches!(r, Value::Map(_))
                                    {
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    set_reg(&mut self.reg_stack[base + recv_dst as usize], Value::Undef);
                                    set_reg(&mut self.reg_stack[base + callee_dst as usize], clone_val(func));
                                    continue;
                                }
                                IcEntry::ModPair(recv, prop) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::field(recv, &syms[prop_sym as usize]);
                                    }
                                    set_reg(&mut self.reg_stack[base + recv_dst as usize], clone_val(recv));
                                    set_reg(&mut self.reg_stack[base + callee_dst as usize], clone_val(prop));
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_load_mod_prop_miss(
                            frames, fi, base, callee_dst, recv_dst, mod_sym, prop_sym, ic, observing,
                        ));
                    }
                    RegOp::PrepModMethod(callee_dst, recv_dst, mod_sym, prop_sym, ic) => {
                        if ic_id != usize::MAX && self.initializing == 0 {
                            match &self.ic_store.arena[ic_id][ic as usize] {
                                IcEntry::CompiledFunc { recv, .. } => {
                                    if observing
                                        && let Some(r) = recv
                                        && matches!(r, Value::Map(_))
                                    {
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    continue;
                                }
                                IcEntry::FastNative(_) => continue,
                                IcEntry::ModPair(recv, prop) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::field(recv, &syms[prop_sym as usize]);
                                    }
                                    set_reg(&mut self.reg_stack[base + recv_dst as usize], clone_val(recv));
                                    set_reg(&mut self.reg_stack[base + callee_dst as usize], clone_val(prop));
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_prep_mod_method_miss(
                            frames, fi, base, callee_dst, recv_dst, mod_sym, prop_sym, ic, observing,
                        ));
                    }
                    RegOp::StoreGlobal(sym, src) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_store_global(frames, fi, base, sym, src));
                    }
                    RegOp::TypeOfGlobal(dst, sym) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_typeof_global(frames, fi, base, dst, sym));
                    }

                    // ---- Fast-path arithmetic & comparisons ----
                    RegOp::Add(dst, a, b) => {
                        const SAFE_INT: u64 = 1u64 << 53;
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => {
                                if let Some(s) = x.checked_add(*y).filter(|z| z.unsigned_abs() <= SAFE_INT) {
                                    Value::Int(s)
                                } else {
                                    crate::jsvalue::number(*x as f64 + *y as f64)
                                }
                            }
                            (Value::Str(x), Value::Str(y))
                                if x.len() + y.len() <= crate::jsvalue::MAX_STRING_LENGTH =>
                            {
                                let mut s = String::with_capacity(x.len() + y.len());
                                s.push_str(x);
                                s.push_str(y);
                                Value::string(s)
                            }
                            _ => try_op!(self.exec_bin_slow(BinOp::Add, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Sub(dst, a, b) => {
                        const SAFE_INT: u64 = 1u64 << 53;
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => {
                                if let Some(d) = x.checked_sub(*y).filter(|z| z.unsigned_abs() <= SAFE_INT) {
                                    Value::Int(d)
                                } else {
                                    crate::jsvalue::number(*x as f64 - *y as f64)
                                }
                            }
                            _ => try_op!(self.exec_bin_slow(BinOp::Sub, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Mul(dst, a, b) => {
                        const SAFE_INT: u64 = 1u64 << 53;
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => {
                                if let Some(p) = x
                                    .checked_mul(*y)
                                    .filter(|z| (*z != 0 || (*x < 0) == (*y < 0)) && z.unsigned_abs() <= SAFE_INT)
                                {
                                    Value::Int(p)
                                } else {
                                    crate::jsvalue::number(*x as f64 * *y as f64)
                                }
                            }
                            _ => try_op!(self.exec_bin_slow(BinOp::Mul, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Div(dst, a, b) => {
                        let v = try_op!(self.exec_bin_slow(BinOp::Div, base, a, b));
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                    }
                    RegOp::Mod(dst, a, b) => {
                        const SAFE_INT: u64 = 1u64 << 53;
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => {
                                if *y != 0
                                    && let Some(r) = x
                                        .checked_rem(*y)
                                        .filter(|z| (*z != 0 || *x >= 0) && z.unsigned_abs() <= SAFE_INT)
                                {
                                    Value::Int(r)
                                } else {
                                    crate::jsvalue::number(*x as f64 % *y as f64)
                                }
                            }
                            _ => try_op!(self.exec_bin_slow(BinOp::Mod, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::StrictEq(dst, a, b) => {
                        let eq = crate::jsvalue::strict_eq(
                            &self.reg_stack[base + a as usize],
                            &self.reg_stack[base + b as usize],
                        );
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(eq));
                    }
                    RegOp::StrictNe(dst, a, b) => {
                        let eq = crate::jsvalue::strict_eq(
                            &self.reg_stack[base + a as usize],
                            &self.reg_stack[base + b as usize],
                        );
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(!eq));
                    }
                    RegOp::Lt(dst, a, b) => {
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => Value::Bool(x < y),
                            _ => try_op!(self.exec_bin_slow(BinOp::Lt, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Le(dst, a, b) => {
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => Value::Bool(x <= y),
                            _ => try_op!(self.exec_bin_slow(BinOp::Le, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Gt(dst, a, b) => {
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => Value::Bool(x > y),
                            _ => try_op!(self.exec_bin_slow(BinOp::Gt, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::Ge(dst, a, b) => {
                        let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => Value::Bool(x >= y),
                            _ => try_op!(self.exec_bin_slow(BinOp::Ge, base, a, b)),
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], res);
                    }
                    RegOp::InstanceOf(dst, a, b) => {
                        let res = try_op!(self.regvm_instanceof(frames, fi, base, pc, a, b));
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(res));
                    }
                    RegOp::In(dst, key, obj) => {
                        let fast = match (
                            &self.reg_stack[base + key as usize],
                            &self.reg_stack[base + obj as usize],
                        ) {
                            (Value::Str(k), Value::Map(m)) => {
                                if m.read().contains_key(&**k) {
                                    Some(true)
                                } else if let Some(e) = m.ext() {
                                    if e.hidden.borrow().contains_key(&**k) {
                                        Some(true)
                                    } else if e.class.simple_props {
                                        Some(crate::intrinsic::OBJECT.contains(&&**k))
                                    } else {
                                        None
                                    }
                                } else {
                                    Some(crate::jsvalue::inherits(&self.reg_stack[base + obj as usize], k))
                                }
                            }
                            _ => None,
                        };
                        if let Some(res) = fast {
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(res));
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_in_slow(frames, fi, base, dst, key, obj));
                        }
                    }
                    RegOp::Bin(dst, bop, a, b) => {
                        let v = try_op!(self.exec_bin_slow(bop, base, a, b));
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                    }
                    RegOp::Not(dst, src) => {
                        let b = !crate::jsvalue::truthy(&self.reg_stack[base + src as usize]);
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(b));
                    }
                    RegOp::Neg(dst, src) => {
                        if let Value::Int(i) = self.reg_stack[base + src as usize]
                            && i != 0
                        {
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(-i));
                        } else {
                            try_op!(self.exec_neg_slow(base, dst, src));
                        }
                    }
                    RegOp::Truthy(dst, src) => {
                        let b = crate::jsvalue::truthy(&self.reg_stack[base + src as usize]);
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(b));
                    }
                    RegOp::TypeOf(dst, src) => {
                        let t = crate::jsvalue::type_of(&self.reg_stack[base + src as usize]);
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::str(t));
                    }
                    RegOp::IsType(dst, src, ty) => {
                        let b = value_is_type(&self.reg_stack[base + src as usize], ty);
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(b));
                    }
                    RegOp::ToString(dst, src) => match &self.reg_stack[base + src as usize] {
                        v @ (Value::Str(_) | Value::Frag(_) | Value::Token(..)) => {
                            let v = clone_val_heap(v);
                            set_reg(&mut self.reg_stack[base + dst as usize], v);
                        }
                        _ => try_op!(self.exec_tostring_slow(base, dst, src)),
                    },
                    RegOp::Unary(dst, uop, src) => {
                        try_op!(self.exec_unary(base, dst, uop, src));
                    }
                    RegOp::IncReg(dst, target, delta, prefix) => {
                        const SAFE_INT: u64 = 1u64 << 53;
                        let t_idx = base + target as usize;
                        if let Value::Int(i) = self.reg_stack[t_idx]
                            && let Some(next) = i.checked_add(delta as i64).filter(|z| z.unsigned_abs() <= SAFE_INT)
                        {
                            set_reg(&mut self.reg_stack[t_idx], Value::Int(next));
                            set_reg(
                                &mut self.reg_stack[base + dst as usize],
                                Value::Int(if prefix { next } else { i }),
                            );
                        } else {
                            try_op!(self.exec_inc_slow(base, dst, t_idx, delta, prefix));
                        }
                    }

                    // ---- Properties, indexing & literals ----
                    RegOp::GetAttr(dst, obj, sym) => {
                        let sym_ref = &syms[sym as usize];
                        let fast = match &self.reg_stack[base + obj as usize] {
                            recv @ Value::Map(m) => read_map_prop(recv, m, sym_ref, observing),
                            Value::List(l) if &**sym_ref == "length" => Some(Value::Int(l.read().len() as i64)),
                            Value::Str(s) if &**sym_ref == "length" => Some(Value::Int(s.char_count() as i64)),
                            _ => None,
                        };
                        if let Some(v) = fast {
                            set_reg(&mut self.reg_stack[base + dst as usize], v);
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_get_attr_miss(frames, fi, base, dst, obj, sym, profiling));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::GetAttrTokCheck(dst, obj, sym) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_get_attr_tok_check(frames, fi, base, dst, obj, sym));
                    }
                    RegOp::SetAttr(obj, sym, val) => {
                        let sym_ref = &syms[sym as usize];
                        let fast_done = if let Value::Map(m) = &self.reg_stack[base + obj as usize]
                            && !m.is_frozen()
                            && can_direct_set(m, sym_ref)
                            && let Ok(mut w) = m.write()
                        {
                            let v = clone_val(&self.reg_stack[base + val as usize]);
                            crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                            if let Some(slot) = w.get_mut(&**sym_ref) {
                                *slot = v;
                            } else {
                                crate::jsvalue::obj_insert(&mut w, sym_ref.clone(), v);
                            }
                            true
                        } else {
                            false
                        };
                        if !fast_done {
                            frames[fi].pc = pc;
                            try_op!(self.exec_set_attr_slow(frames, fi, base, obj, sym, val));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::GetIndex(dst, obj, key) => {
                        let fast = match (
                            &self.reg_stack[base + obj as usize],
                            &self.reg_stack[base + key as usize],
                        ) {
                            (Value::List(l), Value::Int(i)) => {
                                let r = l.read();
                                Some(if *i >= 0 {
                                    r.get(*i as usize).map(clone_val).unwrap_or(Value::Undef)
                                } else {
                                    Value::Undef
                                })
                            }
                            (recv @ Value::Map(m), Value::Str(k)) => read_map_prop(recv, m, k, observing),
                            _ => None,
                        };
                        if let Some(v) = fast {
                            set_reg(&mut self.reg_stack[base + dst as usize], v);
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_get_index_miss(frames, fi, base, dst, obj, key, profiling));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::GetIndexConst(dst, obj, idx) => {
                        if let Value::List(l) = &self.reg_stack[base + obj as usize] {
                            let v = l.read().get(idx as usize).map(clone_val).unwrap_or(Value::Undef);
                            set_reg(&mut self.reg_stack[base + dst as usize], v);
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_get_index_const_slow(frames, fi, base, dst, obj, idx));
                        }
                    }
                    RegOp::SetIndex(obj, key, val) => {
                        let fast_done = match (
                            &self.reg_stack[base + obj as usize],
                            &self.reg_stack[base + key as usize],
                        ) {
                            (Value::Map(m), Value::Str(k)) if !m.is_frozen() => {
                                if can_direct_set(m, k)
                                    && let Ok(mut w) = m.write()
                                {
                                    let v = clone_val(&self.reg_stack[base + val as usize]);
                                    crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                                    if let Some(slot) = w.get_mut(&**k) {
                                        *slot = v;
                                    } else {
                                        let k_rc = k.to_rc();
                                        crate::jsvalue::obj_insert(&mut w, k_rc, v);
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                            (Value::List(l), Value::Int(i)) if !l.is_frozen() && *i >= 0 => {
                                let ui = *i as usize;
                                if ui < l.read().len()
                                    && let Ok(mut w) = l.write()
                                {
                                    let v = clone_val(&self.reg_stack[base + val as usize]);
                                    crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                                    w[ui] = v;
                                    true
                                } else {
                                    false
                                }
                            }
                            _ => false,
                        };
                        if !fast_done {
                            frames[fi].pc = pc;
                            try_op!(self.exec_set_index_slow(frames, fi, base, obj, key, val));
                        }
                    }
                    RegOp::RestLen(dst) => {
                        set_reg(
                            &mut self.reg_stack[base + dst as usize],
                            Value::Int(frames[fi].rest_len as i64),
                        );
                    }
                    RegOp::RestGet(dst, idx_reg) => {
                        let rs = frames[fi].rest_start as usize;
                        let rl = frames[fi].rest_len as usize;
                        match &self.reg_stack[base + idx_reg as usize] {
                            Value::Int(i) => {
                                let v = if *i >= 0 && (*i as usize) < rl {
                                    clone_val(&self.reg_stack[rs + *i as usize])
                                } else {
                                    Value::Undef
                                };
                                set_reg(&mut self.reg_stack[base + dst as usize], v);
                            }
                            _ => {
                                frames[fi].pc = pc;
                                try_op!(self.exec_rest_get_slow(frames, fi, base, dst, idx_reg, rs, rl));
                            }
                        }
                    }
                    RegOp::RestGetConst(dst, idx) => {
                        let rs = frames[fi].rest_start as usize;
                        let rl = frames[fi].rest_len as usize;
                        let v = if (idx as usize) < rl {
                            clone_val(&self.reg_stack[rs + idx as usize])
                        } else {
                            Value::Undef
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                    }
                    RegOp::RestToList(dst) => {
                        let rs = frames[fi].rest_start as usize;
                        let rl = frames[fi].rest_len as usize;
                        let list = Value::list(self.reg_stack[rs..rs + rl].to_vec());
                        set_reg(&mut self.reg_stack[base + dst as usize], list);
                    }
                    RegOp::CallRest(dst, callee_reg) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        let rs = frames[fi].rest_start as usize;
                        let rl = frames[fi].rest_len as usize;
                        try_op!(self.regvm_dispatch_call_ex(frames, fi, dst, callee, None, rs, rl, false, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::TailCallRest(callee_reg) => {
                        frames[fi].pc = pc;
                        if try_op!(self.exec_tail_call_rest(frames, fi, base, callee_reg, &mut tail_hops, profiling)) {
                            continue 'frame;
                        }
                    }
                    RegOp::OptCheck(obj, short_pc) => {
                        if matches!(self.reg_stack[base + obj as usize], Value::None | Value::Undef) {
                            pc = short_pc as usize;
                        }
                    }
                    RegOp::MakeList(dst, start, len) => {
                        let s = base + start as usize;
                        let n = len as usize;
                        let mut v = Vec::with_capacity(n);
                        for i in 0..n {
                            v.push(std::mem::replace(&mut self.reg_stack[s + i], Value::Undef));
                        }
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::list(v));
                    }
                    RegOp::MakeListSpread(dst, plan_idx) => {
                        try_op!(self.exec_make_list_spread(frames, fi, base, dst, plan_idx));
                    }
                    RegOp::MakeMap(dst, start, pairs) => {
                        try_op!(self.exec_make_map(base, dst, start, pairs));
                    }
                    RegOp::MakeMapSpread(dst, plan_idx) => {
                        try_op!(self.exec_make_map_spread(frames, fi, base, dst, plan_idx));
                    }
                    RegOp::Template(dst, start, len) => {
                        try_op!(self.exec_template(base, dst, start, len));
                    }
                    RegOp::MakeClosure(dst, lam_idx, cap_idx) => {
                        self.exec_make_closure(frames, fi, base, dst, lam_idx, cap_idx);
                    }
                    RegOp::MakeClass(dst, class_idx, cap_idx, parent_reg, is_top_level) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_make_class(
                            frames,
                            fi,
                            base,
                            dst,
                            class_idx,
                            cap_idx,
                            parent_reg,
                            is_top_level,
                        ));
                    }

                    // ---- Props, harness & JSX markup ----
                    RegOp::RequirePropObj(props_reg, first_sym) => {
                        if matches!(self.reg_stack[base + props_reg as usize], Value::Undef | Value::None) {
                            let s = crate::jsvalue::to_string(&self.reg_stack[base + props_reg as usize]);
                            let prop = &syms[first_sym as usize];
                            try_op!(Err(format!(
                                "TypeError: Cannot destructure property '{prop}' of '{s}' as it is {s}."
                            )));
                        }
                    }
                    RegOp::GetPropDestr(dst, props_reg, sym) => {
                        let key = &syms[sym as usize];
                        let val = match &self.reg_stack[base + props_reg as usize] {
                            Value::Map(m) => {
                                if observing {
                                    crate::observe::field(&self.reg_stack[base + props_reg as usize], key);
                                }
                                m.read().get(&**key).cloned().unwrap_or(Value::Undef)
                            }
                            other => {
                                let o = other.clone();
                                try_op!(crate::jsvalue::index(&o, &Value::Str(key.clone().into())))
                            }
                        };
                        set_reg(&mut self.reg_stack[base + dst as usize], val);
                    }
                    RegOp::CallHarness(dst, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_harness(frames, fi, base, dst, sym, arg_base, argc, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallHarnessSpread(dst, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_harness_spread(frames, fi, base, dst, sym, plan_idx, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::FragNew(slot) => {
                        let mark = self.document_mark();
                        frames[fi].extra.as_mut().unwrap().frags[slot as usize] = Some(FragSlot {
                            cap: crate::emit::Capture::default(),
                            mark,
                        });
                    }
                    RegOp::FragPushStatic(slot, static_idx) => {
                        try_op!(self.exec_frag_push_static(frames, fi, slot, static_idx));
                    }
                    RegOp::FragPushChild(slot, val_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_frag_push_child(frames, fi, base, slot, val_reg));
                    }
                    RegOp::FragPushVal(slot, val_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_frag_push_val(frames, fi, base, slot, val_reg));
                    }
                    RegOp::FragPushDynSpecial(slot, val_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_frag_push_dyn_special(frames, fi, base, slot, val_reg));
                    }
                    RegOp::FragPushTokId(slot, val_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_frag_push_tok_id(frames, fi, base, slot, val_reg));
                    }
                    RegOp::FragFinish(dst, slot) => {
                        let frag = frames[fi].extra.as_mut().unwrap().frags[slot as usize].take().unwrap();
                        set_reg(
                            &mut self.reg_stack[base + dst as usize],
                            Value::Frag(Rc::new(frag.cap.into_items())),
                        );
                    }
                    RegOp::ResolveComponent(dst, name_sym, base_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_resolve_component(frames, fi, base, dst, name_sym, base_reg));
                    }
                    RegOp::ElemOpenCall(elem_slot, frag_slot, name_sym, callee_reg, plan_idx, skip_pc) => {
                        frames[fi].pc = pc;
                        if try_op!(self.exec_elem_open_call(
                            frames, fi, base, elem_slot, frag_slot, name_sym, callee_reg, plan_idx
                        )) {
                            pc = skip_pc as usize;
                        }
                    }
                    RegOp::ElemOpenBuiltin(elem_slot, frag_slot, tag_sym, plan_idx, skip_pc) => {
                        frames[fi].pc = pc;
                        if try_op!(
                            self.exec_elem_open_builtin(frames, fi, base, elem_slot, frag_slot, tag_sym, plan_idx)
                        ) {
                            pc = skip_pc as usize;
                        }
                    }
                    RegOp::ElemClose(elem_slot, frag_slot, child_reg) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_elem_close(frames, fi, base, elem_slot, frag_slot, child_reg));
                    }
                    RegOp::MountOpen(elem_slot, frag_slot, plan_idx, spec_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_mount_open(frames, fi, base, elem_slot, frag_slot, plan_idx, spec_idx));
                    }
                    RegOp::MountClose(elem_slot, frag_slot, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_mount_close(frames, fi, base, elem_slot, frag_slot, plan_idx));
                    }

                    // ---- Private members & super ----
                    RegOp::GetPrivate(dst, obj, sym) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_get_private(frames, fi, base, dst, obj, sym));
                    }
                    RegOp::SetPrivate(obj, sym, val) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_set_private(frames, fi, base, obj, sym, val));
                    }
                    RegOp::CallPrivateMethod(dst, obj, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(
                            self.exec_call_private_method(frames, fi, base, dst, obj, sym, arg_base, argc, profiling)
                        );
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallPrivateMethodSpread(dst, obj, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(
                            self.exec_call_private_method_spread(frames, fi, base, dst, obj, sym, plan_idx, profiling)
                        );
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::SuperCall(dst, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_super_call(frames, fi, base, dst, arg_base, argc));
                    }
                    RegOp::SuperCallSpread(dst, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_super_call_spread(frames, fi, base, dst, plan_idx));
                    }
                    RegOp::SuperGet(dst, sym) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_super_get(frames, fi, base, dst, sym));
                    }
                    RegOp::SuperMethod(dst, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_super_method(frames, fi, base, dst, sym, arg_base, argc, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::SuperMethodSpread(dst, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_super_method_spread(frames, fi, base, dst, sym, plan_idx, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }

                    // ---- Fast array push ----
                    RegOp::ListPushReg(dst, list_reg, arg_base, argc) => {
                        let l_idx = base + list_reg as usize;
                        if let Value::List(l) = &self.reg_stack[l_idx] {
                            let l = l.clone();
                            let new_len =
                                try_op!(self.push_list_regs(&l, l_idx, base + arg_base as usize, argc as usize));
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(new_len));
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_list_push_slow(frames, fi, base, dst, l_idx, arg_base, argc));
                        }
                    }
                    RegOp::ListPushCell(dst, cell_idx, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_list_push_cell(frames, fi, base, dst, cell_idx, arg_base, argc));
                    }
                    RegOp::PrepListPush(callee_dst, recv_reg) => {
                        if matches!(self.reg_stack[base + recv_reg as usize], Value::List(_)) {
                            set_reg(&mut self.reg_stack[base + callee_dst as usize], Value::Undef);
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_prep_list_push_miss(frames, fi, base, callee_dst, recv_reg));
                        }
                    }
                    RegOp::ListPushOrCall(dst, callee_reg, recv_reg, arg_base, argc) => {
                        let l_idx = base + recv_reg as usize;
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::Undef)
                            && let Value::List(l) = &self.reg_stack[l_idx]
                        {
                            let l = l.clone();
                            let new_len =
                                try_op!(self.push_list_regs(&l, l_idx, base + arg_base as usize, argc as usize));
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(new_len));
                        } else {
                            frames[fi].pc = pc;
                            try_op!(self.exec_call_with_recv(
                                frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                            ));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }

                    // ---- Calls (with dense IC, direct VM-to-VM push & ultra-hot builtin inline paths) ----
                    RegOp::CallGlobal(dst, sym, arg_base, argc, ic) => {
                        let a_start = base + arg_base as usize;
                        let ac = argc as usize;
                        if ic_id != usize::MAX && self.initializing == 0 {
                            match &self.ic_store.arena[ic_id][ic as usize] {
                                IcEntry::CompiledFunc {
                                    chunk: callee_chunk,
                                    module,
                                    ic_id: callee_ic,
                                    ..
                                } => {
                                    frames[fi].pc = pc;
                                    let callee_chunk = callee_chunk.clone();
                                    let module = module.clone();
                                    let callee_ic = *callee_ic;
                                    let new_base = base + chunk.num_regs as usize;
                                    try_op!(self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    ));
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    if nat == FastNative::JinjaCall
                                        && ac >= 1
                                        && self.reg_stack[a_start].is_callable()
                                    {
                                        let target = clone_val(&self.reg_stack[a_start]);
                                        try_op!(self.regvm_dispatch_call(
                                            frames,
                                            fi,
                                            dst,
                                            target,
                                            None,
                                            a_start + 1,
                                            ac - 1,
                                            profiling,
                                        ));
                                    } else {
                                        let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                        try_op!(self.regvm_dispatch_call(
                                            frames, fi, dst, callee, None, a_start, ac, profiling
                                        ));
                                    }
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                IcEntry::Val(lv) => {
                                    frames[fi].pc = pc;
                                    let lv = clone_val(lv);
                                    try_op!(
                                        self.regvm_dispatch_call(frames, fi, dst, lv, None, a_start, ac, profiling)
                                    );
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        let sym = syms[sym as usize].clone();
                        let ic_slot = if ic_id != usize::MAX && self.initializing == 0 {
                            Some((ic_id, ic as usize))
                        } else {
                            None
                        };
                        try_op!(self.regvm_call_global(
                            frames,
                            fi,
                            dst,
                            &sym,
                            Some((a_start, ac)),
                            None,
                            ic_slot,
                            profiling
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallGlobalSpread(dst, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        let sym = syms[sym as usize].clone();
                        let args = try_op!(self.collect_spread_args(frames, fi, plan_idx));
                        try_op!(self.regvm_call_global(frames, fi, dst, &sym, None, Some(args), None, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::Call(dst, callee_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        try_op!(self.regvm_dispatch_call(
                            frames,
                            fi,
                            dst,
                            callee,
                            None,
                            base + arg_base as usize,
                            argc as usize,
                            profiling,
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::JinjaDictGet(dst, mod_sym, obj_reg, key_reg, def_reg, ic) => {
                        if ic_id != usize::MAX
                            && self.initializing == 0
                            && matches!(
                                self.ic_store.arena[ic_id][ic as usize],
                                IcEntry::FastNative(FastNative::JinjaCall)
                            )
                            && self.exec_jinja_dict_get_fast(base, dst, obj_reg, key_reg, def_reg)
                        {
                            continue;
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_jinja_dict_get_slow(
                            frames, fi, base, dst, mod_sym, obj_reg, key_reg, def_reg, ic, observing
                        ));
                    }
                    RegOp::JinjaNsAppend(dst, mod_sym, ns_reg, key_sym, rhs_reg, replace_last) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_jinja_ns_append(
                            frames,
                            fi,
                            base,
                            dst,
                            mod_sym,
                            ns_reg,
                            key_sym,
                            rhs_reg,
                            replace_last,
                            observing
                        ));
                    }
                    RegOp::CallModMethod(dst, mod_sym, prop_sym, arg_base, argc, ic) => {
                        let a_start = base + arg_base as usize;
                        let ac = argc as usize;
                        if ic_id != usize::MAX && self.initializing == 0 {
                            match &self.ic_store.arena[ic_id][ic as usize] {
                                IcEntry::CompiledFunc {
                                    chunk: callee_chunk,
                                    module,
                                    ic_id: callee_ic,
                                    recv,
                                } => {
                                    if observing
                                        && let Some(r) = recv
                                        && matches!(r, Value::Map(_))
                                    {
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    frames[fi].pc = pc;
                                    let callee_chunk = callee_chunk.clone();
                                    let module = module.clone();
                                    let callee_ic = *callee_ic;
                                    let new_base = base + chunk.num_regs as usize;
                                    try_op!(self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    ));
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    if nat == FastNative::JinjaCall
                                        && ac >= 1
                                        && self.reg_stack[a_start].is_callable()
                                    {
                                        let target = clone_val(&self.reg_stack[a_start]);
                                        try_op!(self.regvm_dispatch_call(
                                            frames,
                                            fi,
                                            dst,
                                            target,
                                            None,
                                            a_start + 1,
                                            ac - 1,
                                            profiling,
                                        ));
                                    } else {
                                        let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                        try_op!(self.regvm_dispatch_call(
                                            frames, fi, dst, callee, None, a_start, ac, profiling
                                        ));
                                    }
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                IcEntry::ModPair(recv, callee) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::field(recv, &syms[prop_sym as usize]);
                                    }
                                    frames[fi].pc = pc;
                                    let recv = clone_val(recv);
                                    let callee = clone_val(callee);
                                    try_op!(self.regvm_dispatch_call(
                                        frames,
                                        fi,
                                        dst,
                                        callee,
                                        Some(recv),
                                        a_start,
                                        ac,
                                        profiling,
                                    ));
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_mod_method_miss(
                            frames, fi, base, dst, mod_sym, prop_sym, a_start, ac, ic, profiling, observing,
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallModProp(dst, callee_reg, recv_reg, arg_base, argc, ic) => {
                        let a_start = base + arg_base as usize;
                        let ac = argc as usize;
                        if ic_id != usize::MAX && self.initializing == 0 {
                            match &self.ic_store.arena[ic_id][ic as usize] {
                                IcEntry::CompiledFunc {
                                    chunk: callee_chunk,
                                    module,
                                    ic_id: callee_ic,
                                    ..
                                } => {
                                    frames[fi].pc = pc;
                                    let callee_chunk = callee_chunk.clone();
                                    let module = module.clone();
                                    let callee_ic = *callee_ic;
                                    let new_base = base + chunk.num_regs as usize;
                                    try_op!(self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    ));
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    if nat == FastNative::JinjaCall
                                        && ac >= 1
                                        && self.reg_stack[a_start].is_callable()
                                    {
                                        let target = clone_val(&self.reg_stack[a_start]);
                                        try_op!(self.regvm_dispatch_call(
                                            frames,
                                            fi,
                                            dst,
                                            target,
                                            None,
                                            a_start + 1,
                                            ac - 1,
                                            profiling,
                                        ));
                                    } else {
                                        let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                        try_op!(self.regvm_dispatch_call(
                                            frames, fi, dst, callee, None, a_start, ac, profiling
                                        ));
                                    }
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_with_recv(
                            frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallMethod(dst, obj_reg, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_method(
                            frames, fi, base, dst, obj_reg, sym, arg_base, argc, profiling, observing,
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallWithRecv(dst, callee_reg, recv_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_with_recv(
                            frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallSpread(dst, callee_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        let args = try_op!(self.collect_spread_args(frames, fi, plan_idx));
                        try_op!(self.regvm_dispatch_call_vec(frames, fi, dst, callee, None, args, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallWithRecvSpread(dst, callee_reg, recv_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        let recv = clone_val(&self.reg_stack[base + recv_reg as usize]);
                        let args = try_op!(self.collect_spread_args(frames, fi, plan_idx));
                        try_op!(self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallMethodSpread(dst, obj_reg, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_call_method_spread(frames, fi, base, dst, obj_reg, sym, plan_idx, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::OptCall(dst, callee_reg, arg_base, argc, short_pc) => {
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::None | Value::Undef) {
                            pc = short_pc as usize;
                        } else {
                            frames[fi].pc = pc;
                            let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                            try_op!(self.regvm_dispatch_call(
                                frames,
                                fi,
                                dst,
                                callee,
                                None,
                                base + arg_base as usize,
                                argc as usize,
                                profiling,
                            ));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::OptCallSpread(dst, callee_reg, plan_idx, short_pc) => {
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::None | Value::Undef) {
                            pc = short_pc as usize;
                        } else {
                            frames[fi].pc = pc;
                            let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                            let args = try_op!(self.collect_spread_args(frames, fi, plan_idx));
                            try_op!(self.regvm_dispatch_call_vec(frames, fi, dst, callee, None, args, profiling));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::OptCallWithRecv(dst, callee_reg, recv_reg, arg_base, argc, short_pc) => {
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::None | Value::Undef) {
                            pc = short_pc as usize;
                        } else {
                            frames[fi].pc = pc;
                            let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                            let recv = clone_val(&self.reg_stack[base + recv_reg as usize]);
                            try_op!(self.regvm_dispatch_call(
                                frames,
                                fi,
                                dst,
                                callee,
                                Some(recv),
                                base + arg_base as usize,
                                argc as usize,
                                profiling,
                            ));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::OptCallWithRecvSpread(dst, callee_reg, recv_reg, plan_idx, short_pc) => {
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::None | Value::Undef) {
                            pc = short_pc as usize;
                        } else {
                            frames[fi].pc = pc;
                            let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                            let recv = clone_val(&self.reg_stack[base + recv_reg as usize]);
                            let args = try_op!(self.collect_spread_args(frames, fi, plan_idx));
                            try_op!(self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::ArrayFill(dst, ctor_reg, cnt_reg, arg_base, argc, is_new) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_array_fill(
                            frames, fi, base, dst, ctor_reg, cnt_reg, arg_base, argc, is_new, profiling
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::ArrayFillSpread(dst, ctor_reg, cnt_reg, plan_idx, is_new) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_array_fill_spread(
                            frames, fi, base, dst, ctor_reg, cnt_reg, plan_idx, is_new, profiling
                        ));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::New(dst, ctor_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_new(frames, fi, base, dst, ctor_reg, arg_base, argc, profiling));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::NewSpread(dst, ctor_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_new_spread(frames, fi, base, dst, ctor_reg, plan_idx));
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::MutateVal(dst, recv_reg, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_mutate_val(frames, fi, base, dst, recv_reg, sym, arg_base, argc));
                    }
                    RegOp::MutateValSpread(dst, recv_reg, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_mutate_val_spread(frames, fi, base, dst, recv_reg, sym, plan_idx));
                    }

                    // ---- Iteration & destructuring ----
                    RegOp::Keys(dst, src) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_keys(frames, fi, base, dst, src));
                    }
                    RegOp::IterInit(slot, src) => {
                        try_op!(self.exec_iter_init(frames, fi, base, slot, src));
                    }
                    RegOp::IterNext(slot, dst, end_pc) => {
                        if !self.exec_iter_next(frames, fi, base, slot, dst) {
                            pc = end_pc as usize;
                        }
                    }
                    RegOp::IterEnd(slot) => {
                        frames[fi].extra.as_mut().unwrap().iters[slot as usize] = None;
                    }
                    RegOp::ToArray(dst, src) => {
                        try_op!(self.exec_to_array(base, dst, src));
                    }
                    RegOp::SpreadSnap(dst, src) => {
                        try_op!(self.exec_spread_snap(base, dst, src));
                    }
                    RegOp::MapSpreadSnap(dst, src) => {
                        frames[fi].pc = pc;
                        try_op!(self.exec_map_spread_snap(frames, fi, base, dst, src));
                    }
                    RegOp::JsxSpreadSnap(dst, src) => {
                        try_op!(self.exec_jsx_spread_snap(base, dst, src));
                    }
                    RegOp::SliceFrom(dst, list_reg, start) => {
                        self.exec_slice_from(base, dst, list_reg, start);
                    }
                    RegOp::RequireObj(src) => {
                        if matches!(self.reg_stack[base + src as usize], Value::None | Value::Undef) {
                            try_op!(Err("TypeError: Cannot destructure property of undefined or null".into()));
                        }
                    }
                    RegOp::ObjectRest(dst, src, keys_base, n_keys) => {
                        self.exec_object_rest(base, dst, src, keys_base, n_keys);
                    }

                    // ---- Control flow ----
                    RegOp::Jump(target) => {
                        pc = target as usize;
                    }
                    RegOp::JumpBack(target) => {
                        // Weight fused register ops ~2x so loop fuel budgeting matches un-fused
                        // step counts even after branch fusion and line-table outlining.
                        let cost = (op_pc.saturating_sub(target as usize) * 2 + 2) as u64;
                        try_op!(self.spend_n(cost));
                        pc = target as usize;
                    }
                    RegOp::JumpIfFalsy(r, target) => {
                        if !crate::jsvalue::truthy(&self.reg_stack[base + r as usize]) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfTruthy(r, target) => {
                        if crate::jsvalue::truthy(&self.reg_stack[base + r as usize]) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfPresent(r, target) => {
                        if !matches!(self.reg_stack[base + r as usize], Value::None | Value::Undef) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfUndef(r, target) => {
                        if matches!(self.reg_stack[base + r as usize], Value::Undef) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotUndef(r, target) => {
                        if !matches!(self.reg_stack[base + r as usize], Value::Undef) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNull(r, target) => {
                        if matches!(self.reg_stack[base + r as usize], Value::None) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotNull(r, target) => {
                        if !matches!(self.reg_stack[base + r as usize], Value::None) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfType(r, ty, target) => {
                        if value_is_type(&self.reg_stack[base + r as usize], ty) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotType(r, ty, target) => {
                        if !value_is_type(&self.reg_stack[base + r as usize], ty) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfStrictEq(a, b, target) => {
                        if crate::jsvalue::strict_eq(
                            &self.reg_stack[base + a as usize],
                            &self.reg_stack[base + b as usize],
                        ) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfStrictNe(a, b, target) => {
                        if !crate::jsvalue::strict_eq(
                            &self.reg_stack[base + a as usize],
                            &self.reg_stack[base + b as usize],
                        ) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfLt(a, b, target) => {
                        let lt = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => x < y,
                            _ => crate::jsvalue::truthy(&try_op!(self.exec_bin_slow(BinOp::Lt, base, a, b))),
                        };
                        if lt {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotLt(a, b, target) => {
                        let lt = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                            (Value::Int(x), Value::Int(y)) => x < y,
                            _ => crate::jsvalue::truthy(&try_op!(self.exec_bin_slow(BinOp::Lt, base, a, b))),
                        };
                        if !lt {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfInstanceOf(a, b, target) => {
                        if try_op!(self.regvm_instanceof(frames, fi, base, pc, a, b)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotInstanceOf(a, b, target) => {
                        if !try_op!(self.regvm_instanceof(frames, fi, base, pc, a, b)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfInstanceOfGlobal(a, sym, ic, target) => {
                        if try_op!(self.regvm_instanceof_global(frames, fi, base, pc, a, sym, ic, observing)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotInstanceOfGlobal(a, sym, ic, target) => {
                        if !try_op!(self.regvm_instanceof_global(frames, fi, base, pc, a, sym, ic, observing)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::Throw(r) => {
                        frames[fi].pc = pc;
                        self.sync_frame(&frames[fi]);
                        let val = clone_val(&self.reg_stack[base + r as usize]);
                        let msg = self.throw_value(val);
                        try_op!(Err(msg));
                    }
                    RegOp::Rethrow(text_reg, val_reg) => {
                        frames[fi].pc = pc;
                        self.sync_frame(&frames[fi]);
                        let text = match &self.reg_stack[base + text_reg as usize] {
                            Value::Str(s) => s.to_string(),
                            other => crate::jsvalue::to_string(other),
                        };
                        let val = clone_val(&self.reg_stack[base + val_reg as usize]);
                        let msg = self.rethrow_value(text, val);
                        try_op!(Err(msg));
                    }
                    RegOp::Await(dst, src) => {
                        frames[fi].pc = pc;
                        if self.initializing > 0 {
                            try_op!(Err("module initializers cannot await".into()));
                        }
                        let val = clone_val(&self.reg_stack[base + src as usize]);
                        if suspend && fi == 0 {
                            return Ok(LoopExit::Await { val, dst });
                        }
                        self.sync_frame(&frames[fi]);
                        let resolved = try_op!(self.resolve_promise(&val));
                        set_reg(&mut self.reg_stack[base + dst as usize], resolved);
                    }
                    RegOp::RuntimeError(sym) => {
                        frames[fi].pc = pc;
                        let msg = syms[sym as usize].to_string();
                        try_op!(Err(msg));
                    }
                    RegOp::Return(r) => {
                        let mut val = std::mem::replace(&mut self.reg_stack[base + r as usize], Value::Undef);
                        let popped = frames.pop().unwrap();
                        self.depth -= 1;
                        tail_hops = 0;
                        if let Some(ex) = popped.extra {
                            if let Some(obj) = ex.ctor_this
                                && !matches!(val, Value::Map(_) | Value::List(_) | Value::Coll(_))
                            {
                                val = obj;
                            }
                            if let Some(started) = ex.profile_start
                                && let Some(name) = &popped.chunk.name
                            {
                                crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
                            }
                        }
                        // Clear heap-holding registers in place without shrinking `reg_stack`, avoiding
                        // per-call `truncate` + `resize` churn while releasing any `Rc` promptly.
                        let start = if popped.rest_len > 0
                            && popped.rest_start as usize + popped.rest_len as usize == popped.base
                        {
                            popped.rest_start as usize
                        } else {
                            popped.base
                        };
                        let end = (popped.base + popped.chunk.num_regs as usize).min(self.reg_stack.len());
                        for slot in &mut self.reg_stack[start..end] {
                            set_reg(slot, Value::Undef);
                        }
                        if let Some(parent) = frames.last() {
                            set_reg(&mut self.reg_stack[parent.base + popped.dst as usize], val);
                            continue 'frame;
                        } else {
                            return Ok(LoopExit::Done(val));
                        }
                    }
                }
            }
        }
    }
}

#[path = "ops.rs"]
mod ops;
