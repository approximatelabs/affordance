//! The instruction loop.
//!
//! The loop itself holds what views execute most: the instructions that touch only the frame's
//! registers, the chunk's constants and the frame's call-site caches, and the calls and returns of
//! plain compiled functions. Each of these ends in `continue`. An instruction the loop does not
//! hold, and a case it declines (a getter, a frozen object, a cache miss), leaves the inner loop
//! and runs in [`Interp::exec_op`].
use super::*;
use crate::interp::FUEL;
use crate::jsvalue::{product, remainder, safe};
use crate::value::{Arr, Text};

#[inline(always)]
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Undef | Value::None => false,
        v => crate::jsvalue::truthy(v),
    }
}

#[inline(always)]
fn is_nullish(v: &Value) -> bool {
    matches!(v, Value::Undef | Value::None)
}

/// `list[i]`.
#[inline(always)]
fn item(list: &Arr, i: i64) -> Value {
    usize::try_from(i)
        .ok()
        .and_then(|i| list.read().get(i).map(clone_val))
        .unwrap_or(Value::Undef)
}

/// Append to a list: its new length, or the item back when the value is no list that can change.
#[inline(always)]
fn push(list: &Value, item: Value) -> Result<i64, Value> {
    if let Value::List(l) = list
        && let Ok(mut items) = l.write()
    {
        crate::value::note_write(list, &item);
        items.push(item);
        return Ok(items.len() as i64);
    }
    Err(item)
}

impl Interp<'_> {
    pub(super) fn regvm_loop(&mut self, frames: &mut Vec<VmFrame>, modes: Modes) -> RResult<LoopExit> {
        let Modes {
            profiling,
            observed,
            suspend,
        } = modes;
        let mut tail_hops = 0;
        'frame: loop {
            let fi = frames.len() - 1;
            let frame = &frames[fi];
            let chunk = frame.chunk.clone();
            let (base, ic_id) = (frame.base, frame.ic_id);
            let top = base + chunk.num_regs as usize;
            let (ops, consts, syms) = (chunk.ops.as_slice(), chunk.consts.as_slice(), chunk.syms.as_slice());
            // The instructions from the next one on.
            let mut code = &ops[frame.pc..];
            loop {
                let regs = &mut self.reg_stack[base..top];
                let caches: &[IcEntry] = if ic_id != usize::MAX && self.initializing == 0 {
                    &self.ic_store.arena[ic_id]
                } else {
                    &[]
                };
                macro_rules! reg {
                    ($r:expr) => {
                        regs[$r as usize]
                    };
                }
                macro_rules! go {
                    ($to:expr) => {
                        code = &ops[$to as usize..]
                    };
                }
                // The position of the next instruction.
                macro_rules! pc {
                    () => {
                        ops.len() - code.len()
                    };
                }
                // Write a register, and go on. The register is known to be there before the value
                // is made: a value in hand when something can panic is kept in memory for the
                // unwinding to find, and written twice.
                macro_rules! set {
                    ($r:expr, $v:expr) => {{
                        let r = $r as usize;
                        assert!(r < regs.len());
                        let v = $v;
                        set_reg(&mut regs[r], v);
                        continue;
                    }};
                }
                // Write a copy of a value, and go on.
                macro_rules! copy {
                    ($r:expr, $v:expr) => {
                        match $v {
                            Value::Str(Text::Heap(s)) => set!($r, Value::Str(Text::Heap(s.clone()))),
                            Value::List(l) => set!($r, Value::List(l.clone())),
                            Value::Map(m) => set!($r, Value::Map(m.clone())),
                            v => set!($r, clone_val(v)),
                        }
                    };
                }
                macro_rules! jump_if {
                    ($cond:expr, $to:expr) => {{
                        if $cond {
                            go!($to);
                        }
                        continue;
                    }};
                }
                // Whether a value is the render context while its reads are recorded.
                macro_rules! is_observed {
                    ($v:expr) => {
                        observed != 0 && crate::observe::is_root($v, observed)
                    };
                }
                macro_rules! compare {
                    ($dst:expr, $a:expr, $op:tt, $b:expr) => {
                        if let (Value::Int(x), Value::Int(y)) = (&reg!($a), &reg!($b)) {
                            set!($dst, Value::Bool(x $op y));
                        }
                    };
                }
                // Call what the call site has cached: a native helper on its arguments, or a
                // compiled function in a new frame.
                macro_rules! call {
                    ($dst:expr, $arg_base:expr, $argc:expr, $ic:expr, $prop:expr) => {
                        match caches.get($ic as usize) {
                            Some(IcEntry::FastNative(native)) => {
                                let args = &regs[$arg_base as usize..$arg_base as usize + $argc as usize];
                                if let Some(v) = fast_native(self.jinja.as_deref(), *native, args) {
                                    set!($dst, v);
                                }
                            }
                            Some(IcEntry::CompiledFunc {
                                chunk: callee,
                                module,
                                ic_id,
                                recv,
                            }) if callee.fast_frame && !profiling && self.steps < FUEL && self.depth < MAX_DEPTH => {
                                let prop: Option<u16> = $prop;
                                if let (Some(recv), Some(prop)) = (recv, prop)
                                    && is_observed!(recv)
                                {
                                    crate::observe::field(recv, &syms[prop as usize]);
                                }
                                self.steps += 1;
                                self.depth += 1;
                                frames[fi].pc = pc!();
                                let call = Call {
                                    chunk: callee.clone(),
                                    module: module.clone(),
                                    env: None,
                                    ic_id: *ic_id,
                                    dst: $dst,
                                    base: top,
                                    args: Args::of_frame(base, $arg_base, $argc),
                                    this_val: None,
                                };
                                call.enter(&mut self.reg_stack, frames);
                                continue 'frame;
                            }
                            _ => {}
                        }
                    };
                }
                let op = loop {
                    let (op, rest) = code.split_first().expect("a chunk ends with a return");
                    code = rest;
                    match *op {
                        // ---- Loads and moves ----
                        RegOp::Move(dst, src) => copy!(dst, &reg!(src)),
                        RegOp::LoadConst(dst, k) => copy!(dst, &consts[k as usize]),
                        RegOp::LoadInt(dst, n) => set!(dst, Value::Int(n as i64)),
                        RegOp::LoadBool(dst, b) => set!(dst, Value::Bool(b)),
                        RegOp::LoadUndef(dst) => set!(dst, Value::Undef),
                        RegOp::LoadNull(dst) => set!(dst, Value::None),
                        RegOp::CheckTdz(r, _) => {
                            if !matches!(reg!(r), Value::Setter(_)) {
                                continue;
                            }
                        }
                        RegOp::LoadCell(dst, cell, _) => {
                            if let Some(extra) = &frames[fi].extra
                                && let Some(variable) = &extra.cells[cell as usize]
                            {
                                let v = clone_val(&variable.value.borrow());
                                // (An uninitialized variable holds a setter too.)
                                if !matches!(v, Value::Setter(_)) {
                                    set!(dst, v);
                                }
                            }
                        }
                        RegOp::LoadGlobal(dst, sym, ic) => match caches.get(ic as usize) {
                            Some(IcEntry::Val(v)) => {
                                if is_observed!(v) {
                                    crate::observe::escape(v);
                                }
                                copy!(dst, v);
                            }
                            Some(&IcEntry::Captured(at)) => {
                                if let Some(env) = &frames[fi].env
                                    && let Some((name, variable)) = env.locals.get(at as usize)
                                    && *name == syms[sym as usize]
                                {
                                    let v = clone_val(&variable.value.borrow());
                                    if !matches!(v, Value::Setter(_)) {
                                        if is_observed!(&v) {
                                            crate::observe::escape(&v);
                                        }
                                        set!(dst, v);
                                    }
                                }
                            }
                            _ => {}
                        },
                        RegOp::LoadModProp(callee, recv, _, prop, ic)
                        | RegOp::PrepModMethod(callee, recv, _, prop, ic) => {
                            match caches.get(ic as usize) {
                                // `CallModProp` calls what the site has cached.
                                Some(IcEntry::FastNative(_)) => continue,
                                Some(IcEntry::CompiledFunc { recv, .. }) => {
                                    if let Some(recv) = recv
                                        && is_observed!(recv)
                                    {
                                        crate::observe::field(recv, &syms[prop as usize]);
                                    }
                                    continue;
                                }
                                Some(IcEntry::ModFunc { func, recv: module }) => {
                                    if let Some(module) = module
                                        && is_observed!(module)
                                    {
                                        crate::observe::field(module, &syms[prop as usize]);
                                    }
                                    set_reg(&mut reg!(recv), Value::Undef);
                                    set!(callee, clone_val(func));
                                }
                                Some(IcEntry::ModPair(module, v)) => {
                                    if is_observed!(module) {
                                        crate::observe::field(module, &syms[prop as usize]);
                                    }
                                    set_reg(&mut reg!(recv), clone_val(module));
                                    set!(callee, clone_val(v));
                                }
                                _ => {}
                            }
                        }

                        // ---- Arithmetic, comparisons and tests ----
                        RegOp::Add(dst, a, b) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b))
                                && let Some(n) = safe(x.checked_add(*y))
                            {
                                set!(dst, Value::Int(n));
                            }
                        }
                        RegOp::Sub(dst, a, b) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b))
                                && let Some(n) = safe(x.checked_sub(*y))
                            {
                                set!(dst, Value::Int(n));
                            }
                        }
                        RegOp::Mul(dst, a, b) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b))
                                && let Some(n) = product(*x, *y)
                            {
                                set!(dst, Value::Int(n));
                            }
                        }
                        RegOp::Mod(dst, a, b) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b))
                                && let Some(n) = remainder(*x, *y)
                            {
                                set!(dst, Value::Int(n));
                            }
                        }
                        RegOp::IncReg(dst, target, delta, prefix) => {
                            if let Value::Int(old) = reg!(target)
                                && let Some(new) = safe(old.checked_add(delta as i64))
                            {
                                set_reg(&mut reg!(target), Value::Int(new));
                                set!(dst, Value::Int(if prefix { new } else { old }));
                            }
                        }
                        RegOp::Lt(dst, a, b) => compare!(dst, a, <, b),
                        RegOp::Le(dst, a, b) => compare!(dst, a, <=, b),
                        RegOp::Gt(dst, a, b) => compare!(dst, a, >, b),
                        RegOp::Ge(dst, a, b) => compare!(dst, a, >=, b),
                        RegOp::StrictEq(dst, a, b) => {
                            set!(dst, Value::Bool(crate::jsvalue::strict_eq(&reg!(a), &reg!(b))))
                        }
                        RegOp::StrictNe(dst, a, b) => {
                            set!(dst, Value::Bool(!crate::jsvalue::strict_eq(&reg!(a), &reg!(b))))
                        }
                        RegOp::Not(dst, src) => set!(dst, Value::Bool(!truthy(&reg!(src)))),
                        RegOp::Truthy(dst, src) => set!(dst, Value::Bool(truthy(&reg!(src)))),
                        RegOp::IsType(dst, src, ty) => set!(dst, Value::Bool(value_is_type(&reg!(src), ty))),

                        // ---- Properties and lists ----
                        RegOp::GetAttr(dst, obj, sym) => {
                            let name = &syms[sym as usize];
                            let found = match &reg!(obj) {
                                recv @ Value::Map(m) => {
                                    read_map_prop(recv, m, name, || chunk.methods[sym as usize], observed)
                                }
                                Value::List(l) if &**name == "length" => Some(Value::Int(l.read().len() as i64)),
                                Value::Str(s) if &**name == "length" => Some(Value::Int(s.char_count() as i64)),
                                _ => None,
                            };
                            if let Some(v) = found {
                                set!(dst, v);
                            }
                        }
                        RegOp::GetIndex(dst, obj, key) => {
                            let found = match (&reg!(obj), &reg!(key)) {
                                (Value::List(l), Value::Int(i)) => Some(item(l, *i)),
                                (recv @ Value::Map(m), Value::Str(k)) => {
                                    read_map_prop(recv, m, k, || method_name(k), observed)
                                }
                                _ => None,
                            };
                            if let Some(v) = found {
                                set!(dst, v);
                            }
                        }
                        RegOp::GetIndexConst(dst, obj, i) => {
                            if let Value::List(l) = &reg!(obj) {
                                set!(dst, item(l, i as i64));
                            }
                        }
                        RegOp::GetPropDestr(dst, props, sym) => {
                            if let props @ Value::Map(m) = &reg!(props) {
                                let name = &syms[sym as usize];
                                if is_observed!(props) {
                                    crate::observe::field(props, name);
                                }
                                set!(dst, m.read().get(name).map_or(Value::Undef, clone_val));
                            }
                        }
                        RegOp::MakeList(dst, start, len) => {
                            let items = &mut regs[start as usize..start as usize + len as usize];
                            let items = items.iter_mut().map(take_reg).collect();
                            set!(dst, Value::list(items));
                        }
                        RegOp::RequirePropObj(r, _) | RegOp::RequireObj(r) => {
                            if !is_nullish(&reg!(r)) {
                                continue;
                            }
                        }

                        // ---- Calls ----
                        RegOp::CallGlobal(dst, _, arg_base, argc, ic) => call!(dst, arg_base, argc, ic, None),
                        RegOp::CallModProp(dst, _, _, arg_base, argc, ic) => call!(dst, arg_base, argc, ic, None),
                        RegOp::CallModMethod(dst, _, prop, arg_base, argc, ic) => {
                            call!(dst, arg_base, argc, ic, Some(prop))
                        }
                        RegOp::PrepMethod(callee, obj, sym) => {
                            let (name, method) = (&syms[sym as usize], chunk.methods[sym as usize]);
                            let found = match &reg!(obj) {
                                recv @ Value::Map(m) => read_map_prop(recv, m, name, || method, observed),
                                recv => built_in(recv, method).map(|_| Value::Undef),
                            };
                            if let Some(v) = found {
                                set!(callee, v);
                            }
                        }
                        RegOp::Push(dst, callee, obj, _, item) => {
                            if callee == u16::MAX || matches!(reg!(callee), Value::Undef) {
                                let v = take_reg(&mut reg!(item));
                                match push(&reg!(obj), v) {
                                    Ok(len) => set!(dst, Value::Int(len)),
                                    Err(v) => reg!(item) = v,
                                }
                            }
                        }
                        RegOp::JinjaDictGet(dst, _, obj, key, default, ic) => {
                            if let Some(IcEntry::FastNative(FastNative::JinjaCall)) = caches.get(ic as usize)
                                && let Some(jc) = self.jinja.as_deref()
                                && let default = (default != u16::MAX).then(|| &reg!(default))
                                && let Some(v) = crate::jinja_fast::fast_get(jc, &reg!(obj), &reg!(key), default)
                            {
                                set!(dst, v);
                            }
                        }
                        RegOp::Return(r, written) => {
                            let mut v = take_reg(&mut reg!(r));
                            self.depth -= 1;
                            tail_hops = 0;
                            let frame = &mut frames[fi];
                            if frame.extra.is_some() {
                                self.end_extra(frame, &mut v);
                            }
                            frame.clear_registers(&mut self.reg_stack, written);
                            // The first frame stays: a callback's next call enters it again.
                            if fi == 0 {
                                return Ok(LoopExit::Done(v));
                            }
                            let dst = frame.dst as usize;
                            frames.pop();
                            set_reg(&mut self.reg_stack[frames[fi - 1].base + dst], v);
                            continue 'frame;
                        }
                        RegOp::Await(dst, src) if suspend && fi == 0 && self.initializing == 0 => {
                            frames[fi].pc = pc!();
                            let val = clone_val(&reg!(src));
                            return Ok(LoopExit::Await { val, dst });
                        }

                        // ---- Control flow ----
                        RegOp::Jump(to) => {
                            go!(to);
                            continue;
                        }
                        RegOp::JumpBack(to, cost) => {
                            if self.steps + cost as u64 <= FUEL {
                                self.steps += cost as u64;
                                go!(to);
                                continue;
                            }
                        }
                        RegOp::JumpIfFalsy(r, to) => jump_if!(!truthy(&reg!(r)), to),
                        RegOp::JumpIfTruthy(r, to) => jump_if!(truthy(&reg!(r)), to),
                        RegOp::JumpIfPresent(r, to) => jump_if!(!is_nullish(&reg!(r)), to),
                        RegOp::OptCheck(r, to) => jump_if!(is_nullish(&reg!(r)), to),
                        RegOp::JumpIfUndef(r, to) => jump_if!(matches!(reg!(r), Value::Undef), to),
                        RegOp::JumpIfNotUndef(r, to) => jump_if!(!matches!(reg!(r), Value::Undef), to),
                        RegOp::JumpIfNull(r, to) => jump_if!(matches!(reg!(r), Value::None), to),
                        RegOp::JumpIfNotNull(r, to) => jump_if!(!matches!(reg!(r), Value::None), to),
                        RegOp::JumpIfType(r, ty, to) => jump_if!(value_is_type(&reg!(r), ty), to),
                        RegOp::JumpIfNotType(r, ty, to) => jump_if!(!value_is_type(&reg!(r), ty), to),
                        RegOp::JumpIfStrictEq(a, b, to) => {
                            jump_if!(crate::jsvalue::strict_eq(&reg!(a), &reg!(b)), to)
                        }
                        RegOp::JumpIfStrictNe(a, b, to) => {
                            jump_if!(!crate::jsvalue::strict_eq(&reg!(a), &reg!(b)), to)
                        }
                        RegOp::JumpIfConst(r, k, to) => {
                            jump_if!(crate::jsvalue::strict_eq(&reg!(r), &consts[k as usize]), to)
                        }
                        RegOp::JumpIfNotConst(r, k, to) => {
                            jump_if!(!crate::jsvalue::strict_eq(&reg!(r), &consts[k as usize]), to)
                        }
                        RegOp::JumpIfLt(a, b, to) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b)) {
                                jump_if!(x < y, to);
                            }
                        }
                        RegOp::JumpIfNotLt(a, b, to) => {
                            if let (Value::Int(x), Value::Int(y)) = (&reg!(a), &reg!(b)) {
                                jump_if!(x >= y, to);
                            }
                        }
                        RegOp::JumpIfInstanceOfGlobal(r, _, ic, to) => {
                            if let Some(IcEntry::Val(class)) = caches.get(ic as usize)
                                && let Some(is) = instance_of(&reg!(r), class)
                            {
                                jump_if!(is, to);
                            }
                        }
                        RegOp::JumpIfNotInstanceOfGlobal(r, _, ic, to) => {
                            if let Some(IcEntry::Val(class)) = caches.get(ic as usize)
                                && let Some(is) = instance_of(&reg!(r), class)
                            {
                                jump_if!(!is, to);
                            }
                        }
                        RegOp::IterNext(slot, dst, end) => {
                            if let Some(extra) = &mut frames[fi].extra
                                && let Some(iter) = &mut extra.iters[slot as usize]
                                && let Some(v) = iter.next()
                            {
                                set!(dst, v);
                            }
                            go!(end);
                            continue;
                        }
                        _ => {}
                    }
                    break op;
                };
                frames[fi].pc = pc!();
                self.reg_top = top;
                match self.exec_op(frames, &chunk, op, modes, &mut tail_hops) {
                    Ok(Flow::Next) => {}
                    Ok(Flow::Jump(to)) => code = &ops[to as usize..],
                    Ok(Flow::Frame) => continue 'frame,
                    Err(e) => {
                        self.handle_exception(frames, e)?;
                        tail_hops = 0;
                        continue 'frame;
                    }
                }
            }
        }
    }
}
