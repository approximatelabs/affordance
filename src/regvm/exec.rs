use super::*;
use crate::interp::{Interp, RResult};
use crate::value::{Env, Map, Value, VarCell};
use std::collections::HashSet;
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

struct FrameExtra {
    cells: Vec<Rc<VarCell>>,
    iters: Vec<Option<IterState>>,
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

/// Reusable pool of `Vec<VmFrame>` stacks so nested `run_regvm` calls avoid heap allocations.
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

impl Interp<'_> {
    /// Build an `IcEntry::CompiledFunc` for a compiled `Func` or zero-capture `Lambda`.
    fn compiled_func_ic(&mut self, callee: &Value, allow_this: bool, obs_recv: Option<Value>) -> Option<IcEntry> {
        let (chunk, module) = match callee {
            Value::Func(f) if !f.is_async && f.props.is_none() && (allow_this || !f.uses_this) => (
                f.reg.get_or_init(|| compile_func(f)).as_ref()?.clone(),
                f.module.clone(),
            ),
            Value::Lambda(l, env)
                if env.locals.is_empty()
                    && !l.is_async
                    && l.props.is_none()
                    && (allow_this || !l.uses_this)
                    && !l.uses_super
                    && l.self_name.is_none() =>
            {
                (
                    l.reg.get_or_init(|| compile_lambda(l)).as_ref()?.clone(),
                    env.module.clone(),
                )
            }
            _ => return None,
        };
        let ic_id = self
            .ic_store
            .get_or_alloc(Rc::as_ptr(&chunk) as usize, Rc::as_ptr(&module) as usize, chunk.num_ic);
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
        // Fast path: frozen module binding cached by (module_ptr, sym_ptr).
        let key = (Rc::as_ptr(&self.scope) as usize, Rc::as_ptr(sym) as *const u8 as usize);
        if self.initializing == 0
            && let Some(cached) = self.mod_cache.get(&key)
        {
            if observing && matches!(cached, Value::Map(_)) {
                crate::observe::escape(cached);
            }
            return Ok(cached.clone());
        }
        let v = self.lookup_non_local(sym)?;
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
                    if observing && matches!(obj, Value::Map(_)) {
                        crate::observe::escape(&obj);
                    }
                    let prop = self.get_prop(&obj, prop_sym)?;
                    return Ok((obj, prop));
                }
            }
        }
        let key = (
            Rc::as_ptr(&self.scope) as usize,
            Rc::as_ptr(mod_sym) as *const u8 as usize,
            Rc::as_ptr(prop_sym) as *const u8 as usize,
        );
        if self.initializing == 0
            && let Some((recv, prop)) = self.mod_prop_cache.get(&key)
        {
            if observing && matches!(recv, Value::Map(_)) {
                crate::observe::escape(recv);
                crate::observe::field(recv, prop_sym);
            }
            return Ok((recv.clone(), prop.clone()));
        }
        let recv = self.regvm_load_global(mod_sym, None, observing)?;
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
        }
    }

    #[inline]
    fn regvm_instanceof(&mut self, frames: &[VmFrame], fi: usize, base: usize, a: u16, b: u16) -> RResult<bool> {
        match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
            (Value::Map(m), Value::Class(c)) => Ok(m.class().is_some_and(|k| k.is_a(c))),
            (_, Value::Class(_)) => Ok(false),
            _ => self.regvm_instanceof_slow(frames, fi, base, a, b),
        }
    }

    #[cold]
    #[inline(never)]
    fn regvm_instanceof_slow(&mut self, frames: &[VmFrame], fi: usize, base: usize, a: u16, b: u16) -> RResult<bool> {
        match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
            (Value::Coll(c), Value::Native(n)) if &**n == "Map" => Ok(!c.read().set),
            (Value::Coll(c), Value::Native(n)) if &**n == "Set" => Ok(c.read().set),
            (_, Value::Native(n)) if matches!(&**n, "Map" | "Set") => Ok(false),
            _ => {
                self.sync_frame(&frames[fi]);
                let va = self.reg_stack[base + a as usize].clone();
                let vb = self.reg_stack[base + b as usize].clone();
                Ok(crate::jsvalue::truthy(&self.bin(BinOp::InstanceOf, &va, &vb)?))
            }
        }
    }

    #[inline]
    fn regvm_instanceof_global(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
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
        self.regvm_instanceof_global_slow(frames, fi, base, a, sym, ic, observing)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn regvm_instanceof_global_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        a: u16,
        sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<bool> {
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
        if self.depth + frames.len() >= 400 {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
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
        this_val: Option<Value>,
        ctor_this: Option<Value>,
        cached_ic_id: Option<usize>,
        profiling: bool,
    ) -> RResult<()> {
        self.spend()?;
        if self.depth + frames.len() >= 400 {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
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
        let profile_start = if profiling && chunk.name.is_some() {
            crate::interp::profile_push_frame();
            Some(std::time::Instant::now())
        } else {
            None
        };
        let extra = if !cells.is_empty() || !iters.is_empty() || ctor_this.is_some() || profile_start.is_some() {
            Some(Box::new(FrameExtra {
                cells,
                iters,
                ctor_this,
                profile_start,
            }))
        } else {
            None
        };
        let ic_id = if let Some(id) = cached_ic_id {
            id
        } else if self.initializing == 0 && chunk.num_ic > 0 {
            self.ic_store
                .get_or_alloc(Rc::as_ptr(&chunk) as usize, Rc::as_ptr(&module) as usize, chunk.num_ic)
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
            this_val,
            None,
            None,
            profiling,
        ) {
            self.vm_frame_pool.put(frames);
            self.reg_stack.truncate(entry_base);
            self.scope = saved_scope;
            return Err(e);
        }

        let res = self.regvm_loop(&mut frames, profiling, observing);

        // Unwind any remaining frames on error, appending stack frames & closing profile entries.
        let final_res = match res {
            Ok(v) => Ok(v),
            Err(mut e) => {
                while let Some(f) = frames.pop() {
                    if let Some(started) = f.extra.as_ref().and_then(|ex| ex.profile_start)
                        && let Some(name) = &f.chunk.name
                    {
                        crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
                    }
                    if let (Some(name), Some(file)) = (&f.chunk.name, &f.chunk.file) {
                        let line = f.chunk.line_at(f.pc.saturating_sub(1));
                        e = self.regvm_frame_error(e, name, file, line, f.base, f.chunk.num_regs as usize);
                    }
                }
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
                None,
                None,
                Some(callee_ic),
                profiling,
            )
        }
    }

    fn regvm_loop(&mut self, frames: &mut Vec<VmFrame>, profiling: bool, observing: bool) -> RResult<Value> {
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
                            frames[fi].pc = pc;
                            return Err(err);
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
                            frames[fi].pc = pc;
                            let name = &syms[sym as usize];
                            return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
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
                        *frames[fi].extra.as_ref().unwrap().cells[cell as usize]
                            .value
                            .borrow_mut() = crate::interp::uninitialized();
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
                                        crate::observe::escape(r);
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    set_reg(&mut self.reg_stack[base + recv_dst as usize], Value::Undef);
                                    set_reg(&mut self.reg_stack[base + callee_dst as usize], clone_val(func));
                                    continue;
                                }
                                IcEntry::ModPair(recv, prop) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::escape(recv);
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
                                        crate::observe::escape(r);
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    continue;
                                }
                                IcEntry::FastNative(_) => continue,
                                IcEntry::ModPair(recv, prop) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::escape(recv);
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
                        let res = try_op!(self.regvm_instanceof(frames, fi, base, a, b));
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
                            Value::Map(m) => {
                                let recv = &self.reg_stack[base + obj as usize];
                                match m.ext() {
                                    None => {
                                        if observing {
                                            crate::observe::field(recv, sym_ref);
                                        }
                                        Some(match m.read().get(&**sym_ref) {
                                            Some(v) => clone_val(v),
                                            None => crate::intrinsic::member(recv, sym_ref).unwrap_or(Value::Undef),
                                        })
                                    }
                                    Some(e) => match m.read().get(&**sym_ref) {
                                        Some(v) => Some(clone_val(v)),
                                        None if e.class.simple_props && e.hidden.borrow().is_empty() => {
                                            Some(crate::intrinsic::member(recv, sym_ref).unwrap_or(Value::Undef))
                                        }
                                        None => None,
                                    },
                                }
                            }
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
                            && match m.ext() {
                                None => true,
                                Some(e) => {
                                    ((e.class.simple_props || (e.class.parent.is_none() && e.class.setters.is_empty()))
                                        && e.hidden.borrow().is_empty())
                                        || m.read().contains_key(&**sym_ref)
                                }
                            } {
                            let v = clone_val(&self.reg_stack[base + val as usize]);
                            crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                            let mut w = try_op!(m.write());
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
                            (Value::Map(m), Value::Str(k)) => {
                                let recv = &self.reg_stack[base + obj as usize];
                                match m.ext() {
                                    None => {
                                        if observing {
                                            crate::observe::field(recv, k);
                                        }
                                        Some(match m.read().get(&**k) {
                                            Some(v) => clone_val(v),
                                            None => crate::intrinsic::member(recv, k).unwrap_or(Value::Undef),
                                        })
                                    }
                                    Some(e) => match m.read().get(&**k) {
                                        Some(v) => Some(clone_val(v)),
                                        None if e.class.simple_props && e.hidden.borrow().is_empty() => {
                                            Some(crate::intrinsic::member(recv, k).unwrap_or(Value::Undef))
                                        }
                                        None => None,
                                    },
                                }
                            }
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
                                let can_direct = match m.ext() {
                                    None => true,
                                    Some(e) => {
                                        ((e.class.simple_props
                                            || (e.class.parent.is_none() && e.class.setters.is_empty()))
                                            && e.hidden.borrow().is_empty())
                                            || m.read().contains_key(&**k)
                                    }
                                };
                                if can_direct {
                                    let v = clone_val(&self.reg_stack[base + val as usize]);
                                    crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                                    let mut w = try_op!(m.write());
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
                                if ui < l.read().len() {
                                    let v = clone_val(&self.reg_stack[base + val as usize]);
                                    crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                                    try_op!(l.write())[ui] = v;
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
                        if self.exec_tail_call_rest(frames, fi, base, callee_reg, profiling)? {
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

                    // ---- Fast array push ----
                    RegOp::ListPushReg(dst, list_reg, arg_base, argc) => {
                        let l_idx = base + list_reg as usize;
                        if let Value::List(l) = &self.reg_stack[l_idx] {
                            let l = l.clone();
                            let a_start = base + arg_base as usize;
                            let count = argc as usize;
                            let new_len = {
                                let mut w = try_op!(l.write());
                                if count > 1 {
                                    try_op!(crate::jsvalue::bulk_array(w.len() + count));
                                }
                                for i in 0..count {
                                    let v = std::mem::replace(&mut self.reg_stack[a_start + i], Value::Undef);
                                    crate::value::note_write(&self.reg_stack[l_idx], &v);
                                    w.push(v);
                                }
                                w.len()
                            };
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(new_len as i64));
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
                            try_op!(self.exec_prep_list_push_miss(frames, fi, base, callee_dst, recv_reg, profiling));
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::ListPushOrCall(dst, callee_reg, recv_reg, arg_base, argc) => {
                        let l_idx = base + recv_reg as usize;
                        if matches!(self.reg_stack[base + callee_reg as usize], Value::Undef)
                            && let Value::List(l) = &self.reg_stack[l_idx]
                        {
                            let l = l.clone();
                            let a_start = base + arg_base as usize;
                            let count = argc as usize;
                            let new_len = {
                                let mut w = try_op!(l.write());
                                if count > 1 {
                                    try_op!(crate::jsvalue::bulk_array(w.len() + count));
                                }
                                for i in 0..count {
                                    let v = std::mem::replace(&mut self.reg_stack[a_start + i], Value::Undef);
                                    crate::value::note_write(&self.reg_stack[l_idx], &v);
                                    w.push(v);
                                }
                                w.len()
                            };
                            set_reg(&mut self.reg_stack[base + dst as usize], Value::Int(new_len as i64));
                        } else {
                            frames[fi].pc = pc;
                            self.exec_call_with_recv(
                                frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                            )?;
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
                                    self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    )?;
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                    self.regvm_dispatch_call(frames, fi, dst, callee, None, a_start, ac, profiling)?;
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                IcEntry::Val(lv) => {
                                    frames[fi].pc = pc;
                                    let lv = clone_val(lv);
                                    self.regvm_dispatch_call(frames, fi, dst, lv, None, a_start, ac, profiling)?;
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
                        self.regvm_call_global(frames, fi, dst, &sym, Some((a_start, ac)), None, ic_slot, profiling)?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallGlobalSpread(dst, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        let sym = syms[sym as usize].clone();
                        let args = self.collect_spread_args(frames, fi, plan_idx)?;
                        self.regvm_call_global(frames, fi, dst, &sym, None, Some(args), None, profiling)?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::Call(dst, callee_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        self.regvm_dispatch_call(
                            frames,
                            fi,
                            dst,
                            callee,
                            None,
                            base + arg_base as usize,
                            argc as usize,
                            profiling,
                        )?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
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
                                        crate::observe::escape(r);
                                        crate::observe::field(r, &syms[prop_sym as usize]);
                                    }
                                    frames[fi].pc = pc;
                                    let callee_chunk = callee_chunk.clone();
                                    let module = module.clone();
                                    let callee_ic = *callee_ic;
                                    let new_base = base + chunk.num_regs as usize;
                                    self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    )?;
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                    self.regvm_dispatch_call(frames, fi, dst, callee, None, a_start, ac, profiling)?;
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                IcEntry::ModPair(recv, callee) => {
                                    if observing && matches!(recv, Value::Map(_)) {
                                        crate::observe::escape(recv);
                                        crate::observe::field(recv, &syms[prop_sym as usize]);
                                    }
                                    frames[fi].pc = pc;
                                    let recv = clone_val(recv);
                                    let callee = clone_val(callee);
                                    self.regvm_dispatch_call(
                                        frames,
                                        fi,
                                        dst,
                                        callee,
                                        Some(recv),
                                        a_start,
                                        ac,
                                        profiling,
                                    )?;
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        self.exec_call_mod_method_miss(
                            frames, fi, base, dst, mod_sym, prop_sym, a_start, ac, ic, profiling, observing,
                        )?;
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
                                    self.push_ic_compiled(
                                        frames,
                                        callee_chunk,
                                        module,
                                        dst,
                                        new_base,
                                        a_start,
                                        ac,
                                        callee_ic,
                                        profiling,
                                    )?;
                                    continue 'frame;
                                }
                                IcEntry::FastNative(nat) => {
                                    let nat = *nat;
                                    if self.exec_fast_native(nat, base, dst, a_start, ac) {
                                        continue;
                                    }
                                    frames[fi].pc = pc;
                                    let callee = Value::Native(Rc::<str>::from(nat.as_name()).into());
                                    self.regvm_dispatch_call(frames, fi, dst, callee, None, a_start, ac, profiling)?;
                                    if frames.len() - 1 != fi {
                                        continue 'frame;
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        frames[fi].pc = pc;
                        self.exec_call_with_recv(
                            frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                        )?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallMethod(dst, obj_reg, sym, arg_base, argc) => {
                        frames[fi].pc = pc;
                        self.exec_call_method(
                            frames, fi, base, dst, obj_reg, sym, arg_base, argc, profiling, observing,
                        )?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallWithRecv(dst, callee_reg, recv_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        self.exec_call_with_recv(
                            frames, fi, base, dst, callee_reg, recv_reg, arg_base, argc, profiling,
                        )?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallSpread(dst, callee_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        let args = self.collect_spread_args(frames, fi, plan_idx)?;
                        self.regvm_dispatch_call_vec(frames, fi, dst, callee, None, args, profiling)?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallWithRecvSpread(dst, callee_reg, recv_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        let callee = clone_val(&self.reg_stack[base + callee_reg as usize]);
                        let recv = clone_val(&self.reg_stack[base + recv_reg as usize]);
                        let args = self.collect_spread_args(frames, fi, plan_idx)?;
                        self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::CallMethodSpread(dst, obj_reg, sym, plan_idx) => {
                        frames[fi].pc = pc;
                        self.exec_call_method_spread(frames, fi, base, dst, obj_reg, sym, plan_idx, profiling)?;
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
                            self.regvm_dispatch_call(
                                frames,
                                fi,
                                dst,
                                callee,
                                None,
                                base + arg_base as usize,
                                argc as usize,
                                profiling,
                            )?;
                            if frames.len() - 1 != fi {
                                continue 'frame;
                            }
                        }
                    }
                    RegOp::OptCallMethod(dst, obj_reg, sym, arg_base, argc, short_pc) => {
                        frames[fi].pc = pc;
                        self.exec_opt_call_method(
                            frames, fi, base, dst, obj_reg, sym, arg_base, argc, short_pc, profiling,
                        )?;
                        continue 'frame;
                    }
                    RegOp::New(dst, ctor_reg, arg_base, argc) => {
                        frames[fi].pc = pc;
                        self.exec_new(frames, fi, base, dst, ctor_reg, arg_base, argc, profiling)?;
                        if frames.len() - 1 != fi {
                            continue 'frame;
                        }
                    }
                    RegOp::NewSpread(dst, ctor_reg, plan_idx) => {
                        frames[fi].pc = pc;
                        self.exec_new_spread(frames, fi, base, dst, ctor_reg, plan_idx)?;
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
                    RegOp::SliceFrom(dst, list_reg, start) => {
                        self.exec_slice_from(base, dst, list_reg, start);
                    }
                    RegOp::RequireObj(src) => {
                        if matches!(self.reg_stack[base + src as usize], Value::None | Value::Undef) {
                            frames[fi].pc = pc;
                            return Err("TypeError: Cannot destructure property of undefined or null".into());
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
                        // Weight fused register ops ~2x so loop fuel budgeting matches `vm.rs` even
                        // after branch fusion and line-table outlining.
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
                        if try_op!(self.regvm_instanceof(frames, fi, base, a, b)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotInstanceOf(a, b, target) => {
                        if !try_op!(self.regvm_instanceof(frames, fi, base, a, b)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfInstanceOfGlobal(a, sym, ic, target) => {
                        if try_op!(self.regvm_instanceof_global(frames, fi, base, a, sym, ic, observing)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::JumpIfNotInstanceOfGlobal(a, sym, ic, target) => {
                        if !try_op!(self.regvm_instanceof_global(frames, fi, base, a, sym, ic, observing)) {
                            pc = target as usize;
                        }
                    }
                    RegOp::Throw(r) => {
                        frames[fi].pc = pc;
                        self.sync_frame(&frames[fi]);
                        let val = clone_val(&self.reg_stack[base + r as usize]);
                        return Err(self.throw_value(val));
                    }
                    RegOp::Return(r) => {
                        let mut val = std::mem::replace(&mut self.reg_stack[base + r as usize], Value::Undef);
                        let popped = frames.pop().unwrap();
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
                            return Ok(val);
                        }
                    }
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn exec_load_cell(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        cell: u16,
        sym: u16,
    ) -> RResult<()> {
        let v = frames[fi].extra.as_ref().unwrap().cells[cell as usize]
            .value
            .borrow()
            .clone();
        if crate::interp::is_uninitialized(&v) {
            let name = &frames[fi].chunk.syms[sym as usize];
            return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
        }
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_store_cell(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        cell: u16,
        src: u16,
        sym: u16,
    ) -> RResult<()> {
        let c = &frames[fi].extra.as_ref().unwrap().cells[cell as usize];
        if crate::interp::is_uninitialized(&c.value.borrow()) {
            let name = &frames[fi].chunk.syms[sym as usize];
            return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
        }
        let v = self.reg_stack[base + src as usize].clone();
        crate::value::note_cell_write(c, &v);
        *c.value.borrow_mut() = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_init_cell(&mut self, frames: &[VmFrame], fi: usize, base: usize, cell: u16, src: u16) {
        let c = &frames[fi].extra.as_ref().unwrap().cells[cell as usize];
        let v = self.reg_stack[base + src as usize].clone();
        crate::value::note_cell_write(c, &v);
        *c.value.borrow_mut() = v;
    }

    #[cold]
    #[inline(never)]
    fn exec_fork_cell(&mut self, frames: &mut [VmFrame], fi: usize, cell: u16) {
        let cells = &mut frames[fi].extra.as_mut().unwrap().cells;
        let v = cells[cell as usize].value.borrow().clone();
        cells[cell as usize] = Rc::new(VarCell::new(self.run, v));
    }

    #[cold]
    #[inline(never)]
    fn exec_store_global(&mut self, frames: &[VmFrame], fi: usize, base: usize, sym: u16, src: u16) -> RResult<()> {
        self.sync_scope(&frames[fi].module);
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let v = self.reg_stack[base + src as usize].clone();
        self.regvm_store_global(sym_ref, env_ref, v)
    }

    #[cold]
    #[inline(never)]
    fn exec_in_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        key: u16,
        obj: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let v = self.exec_bin_slow(BinOp::In, base, key, obj)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_get_index_const_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        obj: u16,
        idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.get_dynamic(&o, &Value::Int(idx as i64))?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_set_index_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        obj: u16,
        key: u16,
        val: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let o = self.reg_stack[base + obj as usize].clone();
        let k = self.reg_stack[base + key as usize].clone();
        let v = self.reg_stack[base + val as usize].clone();
        self.set_index_value(&o, &k, v)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_rest_get_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        idx_reg: u16,
        rs: usize,
        rl: usize,
    ) -> RResult<()> {
        let k = self.reg_stack[base + idx_reg as usize].clone();
        let list = Value::list(self.reg_stack[rs..rs + rl].to_vec());
        self.sync_frame(&frames[fi]);
        let v = self.get_dynamic(&list, &k)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[inline(never)]
    fn exec_tail_call_rest(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        callee_reg: u16,
        profiling: bool,
    ) -> RResult<bool> {
        let callee = std::mem::replace(&mut self.reg_stack[base + callee_reg as usize], Value::Undef);
        let rs = frames[fi].rest_start as usize;
        let rl = frames[fi].rest_len as usize;
        if fi > 0
            && frames[fi].extra.is_none()
            && rs + rl <= frames[fi - 1].base + frames[fi - 1].chunk.num_regs as usize
        {
            let popped = frames.pop().unwrap();
            let end = (popped.base + popped.chunk.num_regs as usize).min(self.reg_stack.len());
            for slot in &mut self.reg_stack[popped.base..end] {
                set_reg(slot, Value::Undef);
            }
            let parent_fi = frames.len() - 1;
            self.regvm_dispatch_call_ex(frames, parent_fi, popped.dst, callee, None, rs, rl, false, profiling)?;
            return Ok(true);
        }
        self.regvm_dispatch_call_ex(frames, fi, callee_reg, callee, None, rs, rl, false, profiling)?;
        Ok(frames.len() - 1 != fi)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_list_push_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        l_idx: usize,
        arg_base: u16,
        argc: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let recv = self.reg_stack[l_idx].clone();
        let a_start = base + arg_base as usize;
        let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
        let res = self.method(&recv, "push", args)?;
        set_reg(&mut self.reg_stack[base + dst as usize], res);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_with_recv(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        callee_reg: u16,
        recv_reg: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
    ) -> RResult<()> {
        let callee = std::mem::replace(&mut self.reg_stack[base + callee_reg as usize], Value::Undef);
        let recv = match &callee {
            Value::Func(f) if !f.uses_this => None,
            Value::Lambda(l, _) if !l.uses_this && !l.uses_super => None,
            _ => Some(std::mem::replace(
                &mut self.reg_stack[base + recv_reg as usize],
                Value::Undef,
            )),
        };
        self.regvm_dispatch_call(
            frames,
            fi,
            dst,
            callee,
            recv,
            base + arg_base as usize,
            argc as usize,
            profiling,
        )
    }

    #[cold]
    #[inline(never)]
    fn exec_keys(&mut self, frames: &[VmFrame], fi: usize, base: usize, dst: u16, src: u16) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let v = self.reg_stack[base + src as usize].clone();
        let keys = self.eval_keys(&v)?;
        set_reg(&mut self.reg_stack[base + dst as usize], keys);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_iter_init(&mut self, frames: &mut [VmFrame], fi: usize, base: usize, slot: u16, src: u16) -> RResult<()> {
        let v = self.reg_stack[base + src as usize].clone();
        frames[fi].extra.as_mut().unwrap().iters[slot as usize] = Some(IterState::new(v)?);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_iter_next(&mut self, frames: &mut [VmFrame], fi: usize, base: usize, slot: u16, dst: u16) -> bool {
        if let Some(v) = frames[fi].extra.as_mut().unwrap().iters[slot as usize]
            .as_mut()
            .and_then(IterState::next)
        {
            set_reg(&mut self.reg_stack[base + dst as usize], v);
            true
        } else {
            false
        }
    }

    #[cold]
    #[inline(never)]
    fn exec_to_array(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        let v = self.reg_stack[base + src as usize].clone();
        let list = match v {
            Value::List(_) => v,
            other => Value::list(crate::interp::iterate(&other)?),
        };
        set_reg(&mut self.reg_stack[base + dst as usize], list);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_slice_from(&mut self, base: usize, dst: u16, list_reg: u16, start: u16) {
        let v = match &self.reg_stack[base + list_reg as usize] {
            Value::List(l) => {
                let r = l.read();
                let s = (start as usize).min(r.len());
                Value::list(r[s..].to_vec())
            }
            _ => Value::list(vec![]),
        };
        set_reg(&mut self.reg_stack[base + dst as usize], v);
    }

    #[cold]
    #[inline(never)]
    fn exec_neg_slow(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        let cur = self.reg_stack[base + src as usize].clone();
        let p = self.primitive(&cur, false)?;
        let v = match p {
            Value::Int(i) if i != 0 => Value::Int(-i),
            p => crate::jsvalue::number(-crate::jsvalue::to_number(&p)),
        };
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_tostring_slow(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        let cur = self.reg_stack[base + src as usize].clone();
        let p = self.primitive(&cur, true)?;
        self.reg_stack[base + dst as usize] = Value::string(crate::jsvalue::to_string(&p));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_unary(&mut self, base: usize, dst: u16, uop: UnaryOp, src: u16) -> RResult<()> {
        let v = self.reg_stack[base + src as usize].clone();
        let r = match uop {
            UnaryOp::Void => Value::Undef,
            UnaryOp::Plus => {
                let p = self.primitive(&v, false)?;
                crate::jsvalue::number(crate::jsvalue::to_number(&p))
            }
            UnaryOp::BitNot => {
                let p = self.primitive(&v, false)?;
                Value::Int((!(crate::jsvalue::to_int32(&p))) as i64)
            }
        };
        self.reg_stack[base + dst as usize] = r;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_inc_slow(&mut self, base: usize, dst: u16, t_idx: usize, delta: i8, prefix: bool) -> RResult<()> {
        let cur = self.reg_stack[t_idx].clone();
        let p = self.primitive(&cur, false)?;
        let n = crate::jsvalue::to_number(&p);
        let next = crate::jsvalue::number(n + delta as f64);
        self.reg_stack[t_idx] = next.clone();
        self.reg_stack[base + dst as usize] = if prefix { next } else { crate::jsvalue::number(n) };
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_get_attr_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        obj: u16,
        sym: u16,
        profiling: bool,
    ) -> RResult<()> {
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        if let Value::Map(m) = &self.reg_stack[base + obj as usize]
            && let Some(e) = m.ext()
            && !e.hidden.borrow().contains_key(&**sym_ref)
        {
            if e.class.parent.is_none()
                && e.class.getters.is_empty()
                && e.class.methods.is_empty()
                && e.class.error.is_none()
                && &**sym_ref != "constructor"
            {
                let v = crate::intrinsic::member(&self.reg_stack[base + obj as usize], sym_ref).unwrap_or(Value::Undef);
                self.reg_stack[base + dst as usize] = v;
                return Ok(());
            }
            if e.class.private_members.is_empty()
                && let Some((owner, Value::Lambda(l, env))) = e.class.find(sym_ref, |c| &c.getters)
                && owner.private_members.is_empty()
                && !l.is_async
                && l.props.is_none()
                && !l.uses_super
                && l.self_name.is_none()
                && let Some(chunk) = l.reg.get_or_init(|| compile_lambda(&l))
            {
                let chunk = chunk.clone();
                let module = env.module.clone();
                let env = Some(env.clone());
                let recv = self.reg_stack[base + obj as usize].clone();
                let new_base = base + frames[fi].chunk.num_regs as usize;
                return self.push_vm_frame(
                    frames,
                    chunk,
                    module,
                    env,
                    dst,
                    new_base,
                    Some((0, 0, true)),
                    None,
                    Some(recv),
                    None,
                    None,
                    profiling,
                );
            }
        }
        self.sync_frame(&frames[fi]);
        let k = sym_ref.clone();
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.get_prop(&o, &k)?;
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_get_attr_tok_check(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        obj: u16,
        sym: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let k = frames[fi].chunk.syms[sym as usize].clone();
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.get_prop(&o, &k)?;
        if matches!(v, Value::Undef) && !self.scope.contains("tok") {
            return Err(format!("this tokenizer has no special token tok.{k}"));
        }
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_set_attr_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        obj: u16,
        sym: u16,
        val: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let k = frames[fi].chunk.syms[sym as usize].clone();
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.reg_stack[base + val as usize].clone();
        self.set_prop_value(&o, &k, v)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_get_index_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        obj: u16,
        key: u16,
        profiling: bool,
    ) -> RResult<()> {
        if let (Value::Map(m), Value::Str(k)) = (
            &self.reg_stack[base + obj as usize],
            &self.reg_stack[base + key as usize],
        ) && let Some(e) = m.ext()
            && !e.hidden.borrow().contains_key(&**k)
        {
            if e.class.parent.is_none()
                && e.class.getters.is_empty()
                && e.class.methods.is_empty()
                && e.class.error.is_none()
                && &**k != "constructor"
            {
                let v = crate::intrinsic::member(&self.reg_stack[base + obj as usize], k).unwrap_or(Value::Undef);
                self.reg_stack[base + dst as usize] = v;
                return Ok(());
            }
            if e.class.private_members.is_empty()
                && let Some((owner, Value::Lambda(l, env))) = e.class.find(k, |c| &c.getters)
                && owner.private_members.is_empty()
                && !l.is_async
                && l.props.is_none()
                && !l.uses_super
                && l.self_name.is_none()
                && let Some(chunk) = l.reg.get_or_init(|| compile_lambda(&l))
            {
                let chunk = chunk.clone();
                let module = env.module.clone();
                let env = Some(env.clone());
                let recv = self.reg_stack[base + obj as usize].clone();
                let new_base = base + frames[fi].chunk.num_regs as usize;
                return self.push_vm_frame(
                    frames,
                    chunk,
                    module,
                    env,
                    dst,
                    new_base,
                    Some((0, 0, true)),
                    None,
                    Some(recv),
                    None,
                    None,
                    profiling,
                );
            }
        }
        self.sync_frame(&frames[fi]);
        let o = self.reg_stack[base + obj as usize].clone();
        let k = self.reg_stack[base + key as usize].clone();
        let v = self.get_dynamic(&o, &k)?;
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_list_push_cell(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        cell_idx: u16,
        arg_base: u16,
        argc: u16,
    ) -> RResult<()> {
        let recv = frames[fi].extra.as_ref().unwrap().cells[cell_idx as usize]
            .value
            .borrow()
            .clone();
        if let Value::List(l) = &recv {
            let a_start = base + arg_base as usize;
            let count = argc as usize;
            let new_len = {
                let mut w = l.write()?;
                if count > 1 {
                    crate::jsvalue::bulk_array(w.len() + count)?;
                }
                for i in 0..count {
                    let v = self.reg_stack[a_start + i].clone();
                    crate::value::note_write(&recv, &v);
                    w.push(v);
                }
                w.len()
            };
            self.reg_stack[base + dst as usize] = Value::Int(new_len as i64);
        } else {
            self.sync_frame(&frames[fi]);
            let a_start = base + arg_base as usize;
            let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
            let res = self.method(&recv, "push", args)?;
            self.reg_stack[base + dst as usize] = res;
        }
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_method(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        obj_reg: u16,
        sym: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
        observing: bool,
    ) -> RResult<()> {
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let a_start = base + arg_base as usize;
        let ac = argc as usize;
        let fast_map_callee = match &self.reg_stack[base + obj_reg as usize] {
            Value::Func(_) | Value::Lambda(..) if &**sym_ref == "bind" && ac <= 1 => {
                let recv = self.reg_stack[base + obj_reg as usize].clone();
                let this_arg = if ac == 1 {
                    std::mem::replace(&mut self.reg_stack[a_start], Value::Undef)
                } else {
                    Value::Undef
                };
                self.reg_stack[base + dst as usize] = Value::Bound(Rc::new((recv, this_arg, Vec::new())));
                return Ok(());
            }
            Value::Native(n) if &**n == "Array" && &**sym_ref == "isArray" => {
                let is_arr = ac > 0 && matches!(self.reg_stack[a_start], Value::List(_));
                self.reg_stack[base + dst as usize] = Value::Bool(is_arr);
                return Ok(());
            }
            Value::Str(s) if ac == 1 => match (&**sym_ref, &self.reg_stack[a_start]) {
                ("includes", Value::Str(sub)) => {
                    let b = s.contains(&**sub);
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                    return Ok(());
                }
                ("startsWith", Value::Str(sub)) => {
                    let b = s.starts_with(&**sub);
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                    return Ok(());
                }
                ("endsWith", Value::Str(sub)) => {
                    let b = s.ends_with(&**sub);
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                    return Ok(());
                }
                ("indexOf", Value::Str(sub)) => {
                    let idx = s.find(&**sub).map_or(-1, |b| {
                        if s.is_ascii() {
                            b as i64
                        } else {
                            s[..b].chars().count() as i64
                        }
                    });
                    self.reg_stack[base + dst as usize] = Value::Int(idx);
                    return Ok(());
                }
                _ => None,
            },
            Value::List(l) if &**sym_ref == "join" && ac <= 1 => {
                let sep_opt: Option<Option<&str>> = if ac == 0 {
                    Some(Some(","))
                } else {
                    match &self.reg_stack[a_start] {
                        Value::Undef => Some(Some(",")),
                        Value::Str(sep) => Some(Some(&**sep)),
                        _ => None,
                    }
                };
                if let Some(Some(sep)) = sep_opt {
                    let r = l.read();
                    if r.iter().all(|v| matches!(v, Value::Str(_))) {
                        let mut total = r.len().saturating_sub(1) * sep.len();
                        for v in r.iter() {
                            if let Value::Str(st) = v {
                                total += st.len();
                            }
                        }
                        if total <= crate::jsvalue::MAX_STRING_LENGTH {
                            let mut out = String::with_capacity(total);
                            for (i, v) in r.iter().enumerate() {
                                if i > 0 {
                                    out.push_str(sep);
                                }
                                if let Value::Str(st) = v {
                                    out.push_str(st);
                                }
                            }
                            drop(r);
                            self.reg_stack[base + dst as usize] = Value::string(out);
                            return Ok(());
                        }
                    }
                }
                None
            }
            Value::Map(m) if &**sym_ref == "call" && m.read().contains_key("__machine") => {
                let role = m.read()["__machine"].clone();
                let args = self.reg_stack[a_start..a_start + ac].to_vec();
                self.sync_frame(&frames[fi]);
                let res = self.machine_call(role, args)?;
                self.reg_stack[base + dst as usize] = res;
                return Ok(());
            }
            Value::Map(m) if m.ext().is_none() => {
                if observing {
                    crate::observe::field(&self.reg_stack[base + obj_reg as usize], sym_ref);
                }
                m.read().get(&**sym_ref).cloned()
            }
            _ => None,
        };
        if let Some(callee) = fast_map_callee {
            let recv = self.reg_stack[base + obj_reg as usize].clone();
            if !callee.is_callable() {
                return Err(crate::interp::not_a_function_msg(&recv, sym_ref));
            }
            return self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling);
        }
        self.sync_frame(&frames[fi]);
        let method_name = sym_ref.clone();
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let callee = self.get_prop(&recv, &method_name)?;
        if !callee.is_callable() {
            return Err(crate::interp::not_a_function_msg(&recv, &method_name));
        }
        self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_method_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        obj_reg: u16,
        sym: u16,
        plan_idx: u16,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let method_name = frames[fi].chunk.syms[sym as usize].clone();
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        if &*method_name == "call"
            && let Value::Map(m) = &recv
            && m.read().contains_key("__machine")
        {
            let role = m.read()["__machine"].clone();
            let args = self.collect_spread_args(frames, fi, plan_idx)?;
            let res = self.machine_call(role, args)?;
            self.reg_stack[base + dst as usize] = res;
            return Ok(());
        }
        let callee = self.get_prop(&recv, &method_name)?;
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        if !callee.is_callable() {
            return Err(crate::interp::not_a_function_msg(&recv, &method_name));
        }
        self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_opt_call_method(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        obj_reg: u16,
        sym: u16,
        arg_base: u16,
        argc: u16,
        short_pc: u32,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let method_name = frames[fi].chunk.syms[sym as usize].clone();
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let callee = self.get_prop(&recv, &method_name)?;
        if matches!(callee, Value::None | Value::Undef) {
            frames[fi].pc = short_pc as usize;
            Ok(())
        } else {
            if !callee.is_callable() {
                return Err(crate::interp::not_a_function_msg(&recv, &method_name));
            }
            self.regvm_dispatch_call(
                frames,
                fi,
                dst,
                callee,
                Some(recv),
                base + arg_base as usize,
                argc as usize,
                profiling,
            )
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_new(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        ctor_reg: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
    ) -> RResult<()> {
        let a_start = base + arg_base as usize;
        let ac = argc as usize;
        if let Value::Class(c) = &self.reg_stack[base + ctor_reg as usize]
            && c.parent.is_none()
            && c.error.is_none()
            && c.fields.is_empty()
            && c.private_members.is_empty()
        {
            let obj = Value::Map(Rc::new(crate::value::Obj::instance(Map::default(), c.clone())));
            match &c.ctor {
                None => {
                    self.reg_stack[base + dst as usize] = obj;
                    return Ok(());
                }
                Some(Value::Lambda(l, env))
                    if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() =>
                {
                    if let Some(chunk) = l.reg.get_or_init(|| compile_lambda(l)) {
                        let chunk = chunk.clone();
                        let module = env.module.clone();
                        let env = env.clone();
                        let new_base = base + frames[fi].chunk.num_regs as usize;
                        return self.push_vm_frame(
                            frames,
                            chunk,
                            module,
                            Some(env),
                            dst,
                            new_base,
                            Some((a_start, ac, true)),
                            None,
                            Some(obj.clone()),
                            Some(obj),
                            None,
                            profiling,
                        );
                    }
                }
                _ => {}
            }
        }
        self.sync_frame(&frames[fi]);
        let ctor = self.reg_stack[base + ctor_reg as usize].clone();
        let args = self.reg_stack[a_start..a_start + ac].to_vec();
        let res = self.construct_value(&ctor, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_new_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        ctor_reg: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let ctor = self.reg_stack[base + ctor_reg as usize].clone();
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        let res = self.construct_value(&ctor, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_mutate_val(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        recv_reg: u16,
        sym: u16,
        arg_base: u16,
        argc: u16,
    ) -> RResult<()> {
        let a_start = base + arg_base as usize;
        let ac = argc as usize;
        let name_ref = &*frames[fi].chunk.syms[sym as usize];
        if name_ref == "__assign" && self.fast_object_assign(base + recv_reg as usize, a_start, ac, base + dst as usize)
        {
            return Ok(());
        }
        if name_ref == "__delete"
            && ac == 1
            && let (Value::Map(m), Value::Str(k)) =
                (&self.reg_stack[base + recv_reg as usize], &self.reg_stack[a_start])
            && !m.is_frozen()
        {
            m.write()?.shift_remove(&**k);
            self.reg_stack[base + dst as usize] = Value::Bool(true);
            return Ok(());
        }
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let recv = self.reg_stack[base + recv_reg as usize].clone();
        let args = self.reg_stack[a_start..a_start + ac].to_vec();
        let res = self.mutate_value(&recv, &name, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_mutate_val_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        recv_reg: u16,
        sym: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let recv = self.reg_stack[base + recv_reg as usize].clone();
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        let res = self.mutate_value(&recv, &name, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_load_global_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_scope(&frames[fi].module);
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let v = self.regvm_load_global(sym_ref, env_ref, observing)?;
        if ic_id != usize::MAX && self.initializing == 0 && !env_has(env_ref, sym_ref) {
            self.ic_store.arena[ic_id][ic as usize] = IcEntry::Val(v.clone());
        }
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_load_mod_prop_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observing)?;
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && !env_has(env_ref, m_ref)
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            let no_this = matches!(&callee, Value::Func(f) if !f.uses_this)
                || matches!(&callee, Value::Lambda(l, env) if env.locals.is_empty() && !l.uses_this && !l.uses_super);
            if no_this {
                let obs_recv = if matches!(&recv, Value::Map(_)) {
                    Some(recv)
                } else {
                    None
                };
                self.ic_store.arena[ic_id][ic as usize] = IcEntry::ModFunc {
                    func: callee.clone(),
                    recv: obs_recv,
                };
                self.reg_stack[base + recv_dst as usize] = Value::Undef;
                self.reg_stack[base + callee_dst as usize] = callee;
                return Ok(());
            }
            self.ic_store.arena[ic_id][ic as usize] = IcEntry::ModPair(recv.clone(), callee.clone());
        }
        self.reg_stack[base + recv_dst as usize] = recv;
        self.reg_stack[base + callee_dst as usize] = callee;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_prep_list_push_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_reg: u16,
        profiling: bool,
    ) -> RResult<()> {
        let obj_val = self.reg_stack[base + recv_reg as usize].clone();
        self.sync_frame(&frames[fi]);
        let v = self.get_prop(&obj_val, "push")?;
        let _ = profiling;
        set_reg(&mut self.reg_stack[base + callee_dst as usize], v);
        Ok(())
    }

    fn mod_method_ic_entry(&mut self, recv: &Value, callee: &Value) -> IcEntry {
        let obs_recv = if matches!(recv, Value::Map(_)) {
            Some(recv.clone())
        } else {
            None
        };
        if let Some(compiled) = self.compiled_func_ic(callee, false, obs_recv) {
            compiled
        } else if let Value::Native(n) = callee
            && n.owner.is_none()
            && let Some(nat) = FastNative::from_name(n)
        {
            IcEntry::FastNative(nat)
        } else {
            IcEntry::ModPair(recv.clone(), callee.clone())
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_prep_mod_method_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        ic: u16,
        observing: bool,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observing)?;
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && !env_has(env_ref, m_ref)
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable && callee.is_callable() {
            let entry = self.mod_method_ic_entry(&recv, &callee);
            let skip_regs = matches!(entry, IcEntry::CompiledFunc { .. } | IcEntry::FastNative(_));
            self.ic_store.arena[ic_id][ic as usize] = entry;
            if skip_regs {
                return Ok(());
            }
        }
        set_reg(&mut self.reg_stack[base + recv_dst as usize], recv);
        set_reg(&mut self.reg_stack[base + callee_dst as usize], callee);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn exec_call_mod_method_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        a_start: usize,
        ac: usize,
        ic: u16,
        profiling: bool,
        observing: bool,
    ) -> RResult<()> {
        let _ = base;
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observing)?;
        if !callee.is_callable() {
            return Err(crate::interp::not_a_function_msg(&recv, p_ref));
        }
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && !env_has(env_ref, m_ref)
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            let entry = self.mod_method_ic_entry(&recv, &callee);
            self.ic_store.arena[ic_id][ic as usize] = entry;
        }
        self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling)
    }

    #[cold]
    #[inline(never)]
    fn exec_typeof_global(&mut self, frames: &[VmFrame], fi: usize, base: usize, dst: u16, sym: u16) -> RResult<()> {
        self.sync_scope(&frames[fi].module);
        let sym = frames[fi].chunk.syms[sym as usize].clone();
        let env = frames[fi].env.clone();
        let v = if let Some(env) = &env
            && let Some((_, c)) = env.locals.iter().rev().find(|(n, _)| n == &sym)
        {
            let v = c.value.borrow().clone();
            if crate::interp::is_uninitialized(&v) {
                return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
            }
            v
        } else {
            let v = self.lookup_raw(&sym);
            if crate::interp::is_uninitialized(&v) {
                return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
            }
            v
        };
        self.reg_stack[base + dst as usize] = Value::str(crate::jsvalue::type_of(&v));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_bin_slow(&mut self, op: BinOp, base: usize, a: u16, b: u16) -> RResult<Value> {
        let va = self.reg_stack[base + a as usize].clone();
        let vb = self.reg_stack[base + b as usize].clone();
        self.bin(op, &va, &vb)
    }

    #[cold]
    #[inline(never)]
    fn exec_make_list_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        let plan = &frames[fi].chunk.spreads[plan_idx as usize];
        let start = base + plan.start as usize;
        let flags = &plan.flags;
        let mut cap = 0usize;
        for (i, &is_spread) in flags.iter().enumerate() {
            if is_spread {
                if let Value::List(l) = &self.reg_stack[start + i] {
                    cap += l.read().len();
                } else {
                    cap += 1;
                }
            } else {
                cap += 1;
            }
        }
        let mut v = Vec::with_capacity(cap);
        for (i, &is_spread) in flags.iter().enumerate() {
            let item = std::mem::replace(&mut self.reg_stack[start + i], Value::Undef);
            if is_spread {
                match item {
                    Value::List(l) => {
                        let r = l.read();
                        crate::jsvalue::bulk_array(v.len() + r.len())?;
                        v.extend_from_slice(&r);
                    }
                    Value::Str(s) => {
                        crate::jsvalue::bulk_array(v.len() + s.char_count())?;
                        v.extend(s.chars().map(|c| Value::string(c.to_string())));
                    }
                    other => {
                        let items = crate::interp::iterate(&other)?;
                        crate::jsvalue::bulk_array(v.len() + items.len())?;
                        v.extend(items);
                    }
                }
            } else {
                v.push(item);
            }
        }
        self.reg_stack[base + dst as usize] = Value::list(v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_make_map(&mut self, base: usize, dst: u16, start: u16, pairs: u16) -> RResult<()> {
        let s = base + start as usize;
        let mut m = Map::with_capacity_and_hasher(pairs as usize, Default::default());
        for i in 0..pairs as usize {
            let k = std::mem::replace(&mut self.reg_stack[s + i * 2], Value::Undef);
            let k: Rc<str> = match k {
                Value::Str(st) => st.to_rc(),
                other => Rc::from(crate::jsvalue::to_string(&self.primitive(&other, true)?)),
            };
            let v = std::mem::replace(&mut self.reg_stack[s + i * 2 + 1], Value::Undef);
            crate::jsvalue::obj_insert(&mut m, k, v);
        }
        self.reg_stack[base + dst as usize] = Value::map(m);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_make_map_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        let plan = &frames[fi].chunk.map_spreads[plan_idx as usize];
        let start = base + plan.start as usize;
        let mut cap = 0usize;
        let mut scan = start;
        for &sp in &plan.is_spread {
            if sp {
                if let Value::Map(o) = &self.reg_stack[scan] {
                    cap += o.read().len();
                }
                scan += 1;
            } else {
                cap += 1;
                scan += 2;
            }
        }
        let mut r = start;
        let mut m = Map::with_capacity_and_hasher(cap, Default::default());
        for &sp in &plan.is_spread {
            if sp {
                let val = std::mem::replace(&mut self.reg_stack[r], Value::Undef);
                r += 1;
                match val {
                    Value::Map(o) => {
                        for (k, v) in o.read().iter() {
                            crate::jsvalue::obj_insert(&mut m, k.clone(), v.clone());
                        }
                    }
                    v @ (Value::List(_) | Value::Str(_)) => {
                        for (i, x) in crate::interp::iterate(&v)?.into_iter().enumerate() {
                            crate::jsvalue::obj_insert(&mut m, Rc::from(i.to_string()), x);
                        }
                    }
                    Value::None
                    | Value::Undef
                    | Value::Bool(_)
                    | Value::Int(_)
                    | Value::Float(_)
                    | Value::BigInt(_) => {}
                    other => {
                        return Err(format!("cannot spread a {} into an object", other.type_name()));
                    }
                }
            } else {
                let k = std::mem::replace(&mut self.reg_stack[r], Value::Undef);
                let v = std::mem::replace(&mut self.reg_stack[r + 1], Value::Undef);
                r += 2;
                let k: Rc<str> = match k {
                    Value::Str(st) => st.to_rc(),
                    other => Rc::from(crate::jsvalue::to_string(&self.primitive(&other, true)?)),
                };
                crate::jsvalue::obj_insert(&mut m, k, v);
            }
        }
        self.reg_stack[base + dst as usize] = Value::map(m);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_template(&mut self, base: usize, dst: u16, start: u16, len: u16) -> RResult<()> {
        let s = base + start as usize;
        let mut out = crate::jsvalue::StrBuf::default();
        for i in 0..len as usize {
            match &self.reg_stack[s + i] {
                Value::Str(t) => out.append(t)?,
                Value::Frag(_) | Value::Token(..) => {
                    return Err(
                        "template literal holds a token or fragment: use p`...` to build prompt content".into(),
                    );
                }
                other => out.append(&crate::jsvalue::to_string(other))?,
            }
        }
        self.reg_stack[base + dst as usize] = Value::string(out.into_string());
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_make_closure(&mut self, frames: &[VmFrame], fi: usize, base: usize, dst: u16, lam_idx: u16, cap_idx: u16) {
        let lambda = frames[fi].chunk.lambdas[lam_idx as usize].clone();
        let spec = &frames[fi].chunk.captures[cap_idx as usize];
        let mut locals = Vec::with_capacity(spec.slots.len() + spec.outer_names.len());
        for (name, slot) in &spec.slots {
            match *slot {
                LocalSlot::Cell(c) => locals.push((
                    name.clone(),
                    frames[fi].extra.as_ref().unwrap().cells[c as usize].clone(),
                )),
                LocalSlot::Reg(_) => unreachable!("captured local must be Cell"),
            }
        }
        if !spec.outer_names.is_empty()
            && let Some(env) = &frames[fi].env
        {
            for name in &spec.outer_names {
                if let Some((_, c)) = env.locals.iter().rev().find(|(n, _)| n == name) {
                    locals.push((name.clone(), c.clone()));
                }
            }
        }
        let closure = Value::Lambda(
            lambda,
            Rc::new(Env {
                locals,
                module: frames[fi].module.clone(),
            }),
        );
        self.reg_stack[base + dst as usize] = closure;
    }

    #[cold]
    #[inline(never)]
    fn exec_spread_snap(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        let v = self.reg_stack[base + src as usize].clone();
        let items = match v {
            Value::List(l) => {
                let r = l.read();
                crate::jsvalue::bulk_array(r.len())?;
                r.clone()
            }
            Value::Str(s) => {
                crate::jsvalue::bulk_array(s.char_count())?;
                s.chars().map(|c| Value::string(c.to_string())).collect()
            }
            other => {
                let items = crate::interp::iterate(&other)?;
                crate::jsvalue::bulk_array(items.len())?;
                items
            }
        };
        self.reg_stack[base + dst as usize] = Value::list(items);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn exec_object_rest(&mut self, base: usize, dst: u16, src: u16, keys_base: u16, n_keys: u16) {
        let k_start = base + keys_base as usize;
        let mut exclude = HashSet::with_capacity(n_keys as usize);
        for i in 0..n_keys as usize {
            exclude.insert(crate::jsvalue::to_string(&self.reg_stack[k_start + i]));
        }
        let mut out = Map::default();
        if let Value::Map(m) = &self.reg_stack[base + src as usize] {
            for (k, v) in m.read().iter() {
                if !exclude.contains(k.as_ref()) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        self.reg_stack[base + dst as usize] = Value::map(out);
    }

    #[cold]
    #[inline(never)]
    fn collect_spread_args(&mut self, frames: &[VmFrame], fi: usize, plan_idx: u16) -> RResult<Vec<Value>> {
        let plan = &frames[fi].chunk.spreads[plan_idx as usize];
        let start = frames[fi].base + plan.start as usize;
        let flags = &plan.flags;
        let mut cap = 0usize;
        for (i, &is_spread) in flags.iter().enumerate() {
            if is_spread {
                if let Value::List(l) = &self.reg_stack[start + i] {
                    cap += l.read().len();
                } else {
                    cap += 1;
                }
            } else {
                cap += 1;
            }
        }
        let mut args = Vec::with_capacity(cap);
        for (i, &is_spread) in flags.iter().enumerate() {
            let item = std::mem::replace(&mut self.reg_stack[start + i], Value::Undef);
            if is_spread {
                match item {
                    Value::List(l) => {
                        let r = l.read();
                        crate::jsvalue::bulk_array(args.len() + r.len())?;
                        args.extend_from_slice(&r);
                    }
                    other => {
                        let items = crate::interp::iterate(&other)?;
                        crate::jsvalue::bulk_array(args.len() + items.len())?;
                        args.extend(items);
                    }
                }
            } else {
                args.push(item);
            }
        }
        Ok(args)
    }

    /// Resolve and invoke a non-local call `sym(args...)`, matching `Interp::call` resolution
    /// order: captured `env.locals` -> module/const/global/intrinsic (via `mod_cache`) ->
    /// platform `builtin(sym, args)`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn regvm_call_global(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        sym: &Sym,
        arg_src: Option<(usize, usize)>,
        arg_vec: Option<Vec<Value>>,
        ic_slot: Option<(usize, usize)>,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        if let Some(env) = &frames[fi].env {
            for (n, c) in env.locals.iter().rev() {
                if n == sym {
                    let lv = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&lv) {
                        return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
                    }
                    let callable =
                        lv.is_callable() || matches!(&lv, Value::Map(m) if m.read().contains_key("__parent"));
                    if !callable {
                        return Err(format!(
                            "TypeError: {sym} is not a function (it is {})",
                            crate::jsvalue::type_of(&lv)
                        ));
                    }
                    return match arg_src {
                        Some((start, argc)) => {
                            self.regvm_dispatch_call(frames, fi, dst, lv, None, start, argc, profiling)
                        }
                        None => self.regvm_dispatch_call_vec(
                            frames,
                            fi,
                            dst,
                            lv,
                            None,
                            arg_vec.unwrap_or_default(),
                            profiling,
                        ),
                    };
                }
            }
        }
        // Check per-run module cache first.
        let key = (Rc::as_ptr(&self.scope) as usize, Rc::as_ptr(sym) as *const u8 as usize);
        let lv = if self.initializing == 0
            && let Some(cached) = self.mod_cache.get(&key)
        {
            cached.clone()
        } else {
            let v = self.lookup_raw(sym);
            if self.initializing == 0 && !matches!(v, Value::Undef) && !crate::interp::is_uninitialized(&v) {
                self.mod_cache.insert(key, v.clone());
            }
            v
        };
        if crate::interp::is_uninitialized(&lv) {
            return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
        }
        let callable = lv.is_callable() || matches!(&lv, Value::Map(m) if m.read().contains_key("__parent"));
        if callable {
            if let Some((ic_id, ic)) = ic_slot {
                let entry = if let Some(compiled) = self.compiled_func_ic(&lv, true, None) {
                    compiled
                } else if matches!(&lv, Value::Native(n) if n.owner.is_none() && &**n == "isPlainObject") {
                    IcEntry::FastNative(FastNative::IsPlainObject)
                } else {
                    IcEntry::Val(lv.clone())
                };
                self.ic_store.arena[ic_id][ic] = entry;
            }
            return match arg_src {
                Some((start, argc)) => self.regvm_dispatch_call(frames, fi, dst, lv, None, start, argc, profiling),
                None => self.regvm_dispatch_call_vec(frames, fi, dst, lv, None, arg_vec.unwrap_or_default(), profiling),
            };
        }
        if self.is_declared_non_local(sym) {
            return Err(format!("TypeError: {sym} is not a function"));
        }
        // Platform builtin (`laidText`, `formatJSON`, `isPlainObject`, `safeText`, etc.).
        if &**sym == "isPlainObject" {
            if let Some((ic_id, ic)) = ic_slot {
                self.ic_store.arena[ic_id][ic] = IcEntry::FastNative(FastNative::IsPlainObject);
            }
            let b = match arg_src {
                Some((start, argc)) => argc > 0 && matches!(self.reg_stack[start], Value::Map(_)),
                None => arg_vec
                    .as_ref()
                    .is_some_and(|v| matches!(v.first(), Some(Value::Map(_)))),
            };
            self.reg_stack[frames[fi].base + dst as usize] = Value::Bool(b);
            return Ok(());
        }
        let args = match arg_src {
            Some((start, argc)) => self.reg_stack[start..start + argc].to_vec(),
            None => arg_vec.unwrap_or_default(),
        };
        let saved_depth = self.depth;
        self.depth += frames.len();
        let res = self.builtin(sym, args);
        self.depth = saved_depth;
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn regvm_dispatch_call(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        callee: Value,
        receiver: Option<Value>,
        arg_start: usize,
        argc: usize,
        profiling: bool,
    ) -> RResult<()> {
        self.regvm_dispatch_call_ex(frames, fi, dst, callee, receiver, arg_start, argc, true, profiling)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn regvm_dispatch_call_ex(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        callee: Value,
        receiver: Option<Value>,
        arg_start: usize,
        argc: usize,
        move_args: bool,
        profiling: bool,
    ) -> RResult<()> {
        // Ultra-hot inline native fast paths (zero Vec allocation!).
        if let Value::Native(ref n) = callee
            && n.owner.is_none()
            && let Some(nat) = FastNative::from_name(n)
            && self.exec_fast_native(nat, frames[fi].base, dst, arg_start, argc)
        {
            return Ok(());
        }
        // Direct VM-to-VM call for compiled Func / Lambda / Method / Bound (zero Rust recursion, zero Vec!).
        let new_base = frames[fi].base + frames[fi].chunk.num_regs as usize;
        let resolved: Option<(Rc<Chunk>, Rc<crate::modules::Instance>, Option<Rc<Env>>, Option<Value>)> = match callee {
            Value::Func(ref f) if !f.is_async && f.props.is_none() => f
                .reg
                .get_or_init(|| compile_func(f))
                .as_ref()
                .map(|c| (c.clone(), f.module.clone(), None, receiver.clone())),
            Value::Lambda(ref l, ref env)
                if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() =>
            {
                l.reg
                    .get_or_init(|| compile_lambda(l))
                    .as_ref()
                    .map(|c| (c.clone(), env.module.clone(), Some(env.clone()), receiver.clone()))
            }
            Value::Bound(ref b) if b.2.is_empty() => match &b.0 {
                Value::Func(f) if !f.is_async && f.props.is_none() => f
                    .reg
                    .get_or_init(|| compile_func(f))
                    .as_ref()
                    .map(|c| (c.clone(), f.module.clone(), None, Some(b.1.clone()))),
                Value::Lambda(l, env) if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() => {
                    l.reg
                        .get_or_init(|| compile_lambda(l))
                        .as_ref()
                        .map(|c| (c.clone(), env.module.clone(), Some(env.clone()), Some(b.1.clone())))
                }
                _ => None,
            },
            Value::Method(ref m) if m.home.private_members.is_empty() => match &m.function {
                Value::Lambda(l, env) if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() => {
                    l.reg
                        .get_or_init(|| compile_lambda(l))
                        .as_ref()
                        .map(|c| (c.clone(), env.module.clone(), Some(env.clone()), receiver.clone()))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((chunk, module, env, this_val)) = resolved {
            if chunk.fast_frame && !profiling {
                let callee_ic = if self.initializing == 0 && chunk.num_ic > 0 {
                    self.ic_store
                        .get_or_alloc(Rc::as_ptr(&chunk) as usize, Rc::as_ptr(&module) as usize, chunk.num_ic)
                } else {
                    usize::MAX
                };
                return self.push_fast_frame(
                    frames, chunk, module, env, dst, new_base, arg_start, argc, move_args, this_val, callee_ic,
                );
            }
            return self.push_vm_frame(
                frames,
                chunk,
                module,
                env,
                dst,
                new_base,
                Some((arg_start, argc, move_args)),
                None,
                this_val,
                None,
                None,
                profiling,
            );
        }
        // General fallback (builtins, intrinsic methods, async/JSX/class/bound functions).
        self.sync_frame(&frames[fi]);
        let args = self.reg_stack[arg_start..arg_start + argc].to_vec();
        let saved_depth = self.depth;
        self.depth += frames.len();
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.depth = saved_depth;
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn regvm_dispatch_call_vec(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        callee: Value,
        receiver: Option<Value>,
        args: Vec<Value>,
        profiling: bool,
    ) -> RResult<()> {
        let new_base = frames[fi].base + frames[fi].chunk.num_regs as usize;
        match callee {
            Value::Func(ref f) if !f.is_async && f.props.is_none() => {
                if let Some(chunk) = f.reg.get_or_init(|| compile_func(f)) {
                    return self.push_vm_frame(
                        frames,
                        chunk.clone(),
                        f.module.clone(),
                        None,
                        dst,
                        new_base,
                        None,
                        Some(args),
                        receiver,
                        None,
                        None,
                        profiling,
                    );
                }
            }
            Value::Lambda(ref l, ref env)
                if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() =>
            {
                if let Some(chunk) = l.reg.get_or_init(|| compile_lambda(l)) {
                    return self.push_vm_frame(
                        frames,
                        chunk.clone(),
                        env.module.clone(),
                        Some(env.clone()),
                        dst,
                        new_base,
                        None,
                        Some(args),
                        receiver,
                        None,
                        None,
                        profiling,
                    );
                }
            }
            Value::Bound(ref b) if b.2.is_empty() => match &b.0 {
                Value::Func(f) if !f.is_async && f.props.is_none() => {
                    if let Some(chunk) = f.reg.get_or_init(|| compile_func(f)) {
                        return self.push_vm_frame(
                            frames,
                            chunk.clone(),
                            f.module.clone(),
                            None,
                            dst,
                            new_base,
                            None,
                            Some(args),
                            Some(b.1.clone()),
                            None,
                            None,
                            profiling,
                        );
                    }
                }
                Value::Lambda(l, env) if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() => {
                    if let Some(chunk) = l.reg.get_or_init(|| compile_lambda(l)) {
                        return self.push_vm_frame(
                            frames,
                            chunk.clone(),
                            env.module.clone(),
                            Some(env.clone()),
                            dst,
                            new_base,
                            None,
                            Some(args),
                            Some(b.1.clone()),
                            None,
                            None,
                            profiling,
                        );
                    }
                }
                _ => {}
            },
            _ => {}
        }
        self.sync_frame(&frames[fi]);
        let saved_depth = self.depth;
        self.depth += frames.len();
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.depth = saved_depth;
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }
}
