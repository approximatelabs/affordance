//! Outlined cold and slow-path opcode helpers for the register VM.
//! Kept out of `exec.rs` so `regvm_loop` stays readable and inside L1 instruction cache.
use super::*;

impl Interp<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn exec_load_cell(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        cell: u16,
        sym: u16,
    ) -> RResult<()> {
        let v = match &frames[fi].extra.as_ref().unwrap().cells[cell as usize] {
            Some(c) => c.value.borrow().clone(),
            None => Value::Undef,
        };
        if crate::interp::is_uninitialized(&v) {
            let name = &frames[fi].chunk.syms[sym as usize];
            return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
        }
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    /// A frame's variable that closures share, made on first use when no declaration made it.
    fn cell<'f>(&self, frame: &'f mut VmFrame, cell: u16) -> &'f Rc<VarCell> {
        let cells = &mut frame.extra.as_mut().expect("a frame with cells").cells;
        cells[cell as usize].get_or_insert_with(|| Rc::new(VarCell::new(self.run, Value::Undef)))
    }

    /// Call what a name of no local variable stands for.
    #[cold]
    #[inline(never)]
    pub(super) fn regvm_call_global(
        &mut self,
        frames: &mut Vec<VmFrame>,
        dst: u16,
        sym: &Sym,
        args: Args,
        ic_slot: Option<(usize, usize)>,
        profiling: bool,
    ) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        self.sync_frame(frame);
        let callable = |v: &Value| v.is_callable() || matches!(v, Value::Map(m) if m.read().contains_key("__parent"));
        if let Some(at) = captured(frame.env.as_ref(), sym) {
            let callee = frame.env.as_ref().expect("it holds the variable").locals[at]
                .1
                .value
                .borrow()
                .clone();
            if crate::interp::is_uninitialized(&callee) {
                self.drop_args(args);
                return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
            }
            if !callable(&callee) {
                self.drop_args(args);
                return Err(format!(
                    "TypeError: {sym} is not a function (it is {})",
                    crate::jsvalue::type_of(&callee)
                ));
            }
            return self.call_from(frames, dst, callee, None, args, profiling);
        }
        // Check per-run module cache first.
        let key = (self.scope.id, sym.clone());
        let callee = if self.initializing == 0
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
        if crate::interp::is_uninitialized(&callee) {
            self.drop_args(args);
            return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
        }
        if callable(&callee) {
            if let Some((ic_id, ic)) = ic_slot {
                let entry = if let Some(compiled) = self.compiled_func_ic(&callee, true, None) {
                    compiled
                } else if let Value::Native(n) = &callee
                    && n.owner.is_none()
                    && let Some(native) = FastNative::from_name(n)
                {
                    IcEntry::FastNative(native)
                } else {
                    IcEntry::Val(callee.clone())
                };
                self.ic_store.arena[ic_id][ic] = entry;
            }
            return self.call_from(frames, dst, callee, None, args, profiling);
        }
        if self.is_declared_non_local(sym) {
            self.drop_args(args);
            return Err(format!("TypeError: {sym} is not a function"));
        }
        if let Some((ic_id, ic)) = ic_slot {
            self.ic_store.arena[ic_id][ic] = match &**sym {
                "isPlainObject" => IcEntry::FastNative(FastNative::IsPlainObject),
                _ => IcEntry::Platform,
            };
        }
        self.call_platform(frames, dst, sym, args)
    }

    /// Call a function of the platform (`laidText`, `formatJSON`, `isPlainObject`, `safeText`, etc.).
    #[inline(never)]
    pub(super) fn call_platform(&mut self, frames: &[VmFrame], dst: u16, name: &Sym, args: Args) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        self.sync_frame(frame);
        let (at, site) = (frame.base + dst as usize, (frame.chunk.id as usize, frame.pc));
        let args = self.take_args(args);
        let v = match &**name {
            "isPlainObject" => Value::Bool(matches!(args.first(), Some(Value::Map(_)))),
            "memoScan" => self.memo_scan(site.0.wrapping_mul(1_000_003) ^ site.1, args)?,
            _ => self.builtin(name, args)?,
        };
        set_reg(&mut self.reg_stack[at], v);
        Ok(())
    }

    /// Call what the call site `ic` has cached, if it has something to call.
    #[inline(never)]
    pub(super) fn call_cached(
        &mut self,
        frames: &mut Vec<VmFrame>,
        dst: u16,
        ic: u16,
        args: Args,
        profiling: bool,
    ) -> RResult<bool> {
        let frame = frames.last().expect("a call comes from a frame");
        let (callee, receiver) = match self.cached(frame.ic_id, ic) {
            Some(IcEntry::CompiledFunc {
                chunk, module, ic_id, ..
            }) => {
                let call = Call {
                    chunk: chunk.clone(),
                    module: module.clone(),
                    env: None,
                    ic_id: *ic_id,
                    dst,
                    base: frame.top(),
                    args,
                    this_val: None,
                };
                self.push_call(frames, call, None, profiling)?;
                return Ok(true);
            }
            Some(IcEntry::FastNative(FastNative::JinjaCall))
                if args.count >= 1 && self.reg_stack[args.start].is_callable() =>
            {
                let callee = self.reg_stack[args.start].clone();
                let args = Args {
                    start: args.start + 1,
                    count: args.count - 1,
                    ..args
                };
                self.call_from(frames, dst, callee, None, args, profiling)?;
                return Ok(true);
            }
            Some(IcEntry::FastNative(native)) => {
                let callee = Value::Native(native.as_name().into());
                self.call_outside(frames, dst, &callee, None, args)?;
                return Ok(true);
            }
            Some(IcEntry::Val(callee)) => (callee.clone(), None),
            Some(IcEntry::ModPair(recv, callee)) => (callee.clone(), Some(recv.clone())),
            _ => return Ok(false),
        };
        self.call_from(frames, dst, callee, receiver, args, profiling)?;
        Ok(true)
    }

    /// Lay a call's arguments, some of them spread, above the frame's registers.
    #[cold]
    #[inline(never)]
    pub(super) fn spread_args(&mut self, frame: &VmFrame, plan: u16) -> RResult<Args> {
        let plan = &frame.chunk.spreads[plan as usize];
        let from = frame.base + plan.start as usize;
        let mut args = Args {
            start: frame.top(),
            count: 0,
            moved: true,
        };
        for (i, &is_spread) in plan.flags.iter().enumerate() {
            let item = take_reg(&mut self.reg_stack[from + i]);
            let laid = if is_spread {
                self.lay_spread(&mut args, &item)
            } else {
                self.lay_more(&mut args, [item].into_iter());
                Ok(())
            };
            if let Err(e) = laid {
                self.drop_args(args);
                return Err(e);
            }
        }
        Ok(args)
    }

    /// Lay every item of `iterable` after a call's arguments so far.
    fn lay_spread(&mut self, args: &mut Args, iterable: &Value) -> RResult<()> {
        if let Value::List(l) = iterable {
            let items = l.read();
            crate::jsvalue::bulk_array(args.count + items.len())?;
            self.lay_more(args, items.iter().cloned());
        } else {
            let items = crate::interp::iterate(iterable)?;
            crate::jsvalue::bulk_array(args.count + items.len())?;
            self.lay_more(args, items.into_iter());
        }
        Ok(())
    }

    /// The class getter that answers `key` of an object, if calling it is all the read does: its
    /// function, compiled, and the environment it runs in.
    fn plain_getter(object: &crate::value::Object, key: &str) -> Option<(Rc<Chunk>, Rc<Env>)> {
        let class = &object.ext()?.class;
        let (owner, Value::Lambda(l, env)) = class.find(key, |c| &c.getters)? else {
            return None;
        };
        let plain = class.private_members.is_empty()
            && owner.private_members.is_empty()
            && !l.is_async
            && l.props.is_none()
            && !l.uses_super
            && l.self_name.is_none();
        if !plain {
            return None;
        }
        let chunk = l.reg.get_or_init(|| compile_lambda(&l)).as_ref().ok()?;
        Some((chunk.clone(), env.clone()))
    }

    /// Read a property of the instance in `obj` when its class decides the answer without the
    /// general lookup: a getter to call in a frame of its own, or a class that adds nothing.
    /// Whether it did.
    fn read_instance(
        &mut self,
        frames: &mut Vec<VmFrame>,
        dst: u16,
        obj: usize,
        key: &str,
        profiling: bool,
    ) -> RResult<bool> {
        let recv @ Value::Map(m) = &self.reg_stack[obj] else {
            return Ok(false);
        };
        let Some(e) = m.ext() else { return Ok(false) };
        if e.hidden.borrow().contains_key(key) {
            return Ok(false);
        }
        let class = &e.class;
        let frame = frames.last().expect("a read comes from a frame");
        if class.parent.is_none()
            && class.getters.is_empty()
            && class.methods.is_empty()
            && class.error.is_none()
            && key != "constructor"
        {
            let v = crate::intrinsic::member(recv, key).unwrap_or(Value::Undef);
            set_reg(&mut self.reg_stack[frame.base + dst as usize], v);
            return Ok(true);
        }
        let Some((chunk, env)) = Self::plain_getter(m, key) else {
            return Ok(false);
        };
        let this_val = Some(recv.clone());
        let top = frame.top();
        let call = Call {
            ic_id: self.sites(&chunk, &env.module),
            chunk,
            module: env.module.clone(),
            env: Some(env),
            dst,
            base: top,
            args: Args {
                start: top,
                count: 0,
                moved: true,
            },
            this_val,
        };
        self.push_call(frames, call, None, profiling)?;
        Ok(true)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_get_attr_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: &Chunk,
        base: usize,
        dst: u16,
        obj: u16,
        sym: u16,
        profiling: bool,
    ) -> RResult<()> {
        let key = &chunk.syms[sym as usize];
        if self.read_instance(frames, dst, base + obj as usize, key, profiling)? {
            return Ok(());
        }
        self.sync_frame(frames.last().expect("a read comes from a frame"));
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.get_prop(&o, key)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_get_index_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        base: usize,
        dst: u16,
        obj: u16,
        key: u16,
        profiling: bool,
    ) -> RResult<()> {
        let k = self.reg_stack[base + key as usize].clone();
        if let Value::Str(key) = &k
            && self.read_instance(frames, dst, base + obj as usize, key, profiling)?
        {
            return Ok(());
        }
        self.sync_frame(frames.last().expect("a read comes from a frame"));
        let o = self.reg_stack[base + obj as usize].clone();
        let v = self.get_dynamic(&o, &k)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    /// `obj.name(..args)` with spread arguments.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_call_method_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: &Chunk,
        base: usize,
        dst: u16,
        obj: u16,
        sym: u16,
        plan: u16,
        profiling: bool,
    ) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        self.sync_frame(frame);
        let name = &chunk.syms[sym as usize];
        let recv = self.reg_stack[base + obj as usize].clone();
        if &**name == "call"
            && let Value::Map(m) = &recv
            && m.read().contains_key("__machine")
        {
            let role = m.read()["__machine"].clone();
            let args = self.spread_args(frame, plan)?;
            let args = self.take_args(args);
            let v = self.machine_call(role, args)?;
            set_reg(&mut self.reg_stack[base + dst as usize], v);
            return Ok(());
        }
        let callee = self.get_prop(&recv, name)?;
        if !callee.is_callable() {
            let args = self.spread_args(frame, plan)?;
            self.drop_args(args);
            return Err(crate::interp::not_a_function_msg(&recv, name));
        }
        self.call_spread(frames, dst, callee, Some(recv), plan, profiling)
    }

    /// `new Class(args)`, with the constructor in a frame of its own where the class needs nothing
    /// else done first.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_new(
        &mut self,
        frames: &mut Vec<VmFrame>,
        base: usize,
        dst: u16,
        ctor: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
    ) -> RResult<()> {
        let args = Args::of_frame(base, arg_base, argc);
        let frame = frames.last().expect("a call comes from a frame");
        if let Value::Class(c) = &self.reg_stack[base + ctor as usize]
            && c.parent.is_none()
            && c.error.is_none()
            && c.fields.is_empty()
            && c.private_members.is_empty()
        {
            let new = || Value::Map(Rc::new(crate::value::Obj::instance(Map::default(), c.clone())));
            match &c.ctor {
                None => {
                    let new = new();
                    set_reg(&mut self.reg_stack[base + dst as usize], new);
                    return Ok(());
                }
                Some(Value::Lambda(l, env))
                    if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() =>
                {
                    let chunk = l.reg.get_or_init(|| compile_lambda(l)).clone()?;
                    let (new, env) = (new(), env.clone());
                    let call = Call {
                        ic_id: self.sites(&chunk, &env.module),
                        chunk,
                        module: env.module.clone(),
                        env: Some(env),
                        dst,
                        base: frame.top(),
                        args,
                        this_val: Some(new.clone()),
                    };
                    let more = More {
                        ctor_this: Some(new),
                        ..More::default()
                    };
                    return self.push_call(frames, call, Some(more), profiling);
                }
                _ => {}
            }
        }
        self.sync_frame(frame);
        let ctor = self.reg_stack[base + ctor as usize].clone();
        let args = self.take_args(args);
        let v = self.construct_value(&ctor, args)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    /// `delete obj[key]`.
    #[cold]
    #[inline(never)]
    pub(super) fn exec_delete(&mut self, frame: &VmFrame, dst: u16, obj: u16, key: u16) -> RResult<()> {
        let (obj, key) = (frame.base + obj as usize, frame.base + key as usize);
        if let (Value::Map(m), Value::Str(k)) = (&self.reg_stack[obj], &self.reg_stack[key])
            && !m.is_frozen()
        {
            m.write()?.shift_remove(&**k);
        } else {
            self.sync_frame(frame);
            let (obj, key) = (self.reg_stack[obj].clone(), self.reg_stack[key].clone());
            self.delete_property(&obj, &key)?;
        }
        set_reg(&mut self.reg_stack[frame.base + dst as usize], Value::Bool(true));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_store_cell(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        cell: u16,
        src: u16,
        sym: u16,
    ) -> RResult<()> {
        let c = self.cell(&mut frames[fi], cell).clone();
        if crate::interp::is_uninitialized(&c.value.borrow()) {
            let name = &frames[fi].chunk.syms[sym as usize];
            return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
        }
        let c = &c;
        let v = self.reg_stack[base + src as usize].clone();
        crate::value::note_cell_write(c, &v);
        *c.value.borrow_mut() = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_init_cell(&mut self, frames: &mut [VmFrame], fi: usize, base: usize, cell: u16, src: u16) {
        let c = self.cell(&mut frames[fi], cell);
        let v = self.reg_stack[base + src as usize].clone();
        crate::value::note_cell_write(c, &v);
        *c.value.borrow_mut() = v;
    }

    #[inline(never)]
    pub(super) fn exec_new_cell(&mut self, frames: &mut [VmFrame], fi: usize, cell: u16, v: Value) {
        frames[fi].extra.as_mut().unwrap().cells[cell as usize] = Some(Rc::new(VarCell::new(self.run, v)));
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_fork_cell(&mut self, frames: &mut [VmFrame], fi: usize, cell: u16) {
        let v = self.cell(&mut frames[fi], cell).value.borrow().clone();
        self.exec_new_cell(frames, fi, cell, v);
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_store_global(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        sym: u16,
        src: u16,
    ) -> RResult<()> {
        self.sync_scope(&frames[fi].module);
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let v = self.reg_stack[base + src as usize].clone();
        self.regvm_store_global(sym_ref, env_ref, v)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_in_slow(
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
    pub(super) fn exec_get_index_const_slow(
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
    pub(super) fn exec_set_index_slow(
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
    pub(super) fn exec_rest_get_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        key: u16,
        rest: std::ops::Range<usize>,
    ) -> RResult<()> {
        let k = self.reg_stack[base + key as usize].clone();
        let list = Value::list(self.reg_stack[rest].to_vec());
        self.sync_frame(&frames[fi]);
        let v = self.get_dynamic(&list, &k)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn exec_tail_call_rest(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        callee_reg: u16,
        tail_hops: &mut usize,
        profiling: bool,
    ) -> RResult<bool> {
        let callee = take_reg(&mut self.reg_stack[base + callee_reg as usize]);
        let args = frames[fi].rest_args();
        if fi > 0
            && frames[fi].extra.is_none()
            && args.start + args.count <= frames[fi - 1].base + frames[fi - 1].chunk.num_regs as usize
        {
            if self.depth + *tail_hops >= 400 {
                return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
            }
            *tail_hops += 1;
            let popped = frames.pop().unwrap();
            self.depth -= 1;
            for slot in &mut self.reg_stack[popped.base..popped.base + popped.chunk.num_regs as usize] {
                set_reg(slot, Value::Undef);
            }
            self.call_from(frames, popped.dst, callee, None, args, profiling)?;
            return Ok(true);
        }
        self.call_from(frames, callee_reg, callee, None, args, profiling)?;
        Ok(frames.len() - 1 != fi)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_keys(&mut self, frames: &[VmFrame], fi: usize, base: usize, dst: u16, src: u16) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let v = self.reg_stack[base + src as usize].clone();
        let keys = self.eval_keys(&v)?;
        set_reg(&mut self.reg_stack[base + dst as usize], keys);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_iter_init(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        src: u16,
    ) -> RResult<()> {
        let v = self.reg_stack[base + src as usize].clone();
        frames[fi].extra.as_mut().unwrap().iters[slot as usize] = Some(IterState::new(v)?);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_to_array(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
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
    pub(super) fn exec_slice_from(&mut self, base: usize, dst: u16, list_reg: u16, start: u16) {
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
    pub(super) fn exec_neg_slow(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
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
    pub(super) fn exec_tostring_slow(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        let cur = self.reg_stack[base + src as usize].clone();
        let p = self.primitive(&cur, true)?;
        self.reg_stack[base + dst as usize] = Value::string(crate::jsvalue::to_string(&p));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_unary(&mut self, base: usize, dst: u16, uop: UnaryOp, src: u16) -> RResult<()> {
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
    pub(super) fn exec_inc_slow(
        &mut self,
        base: usize,
        dst: u16,
        t_idx: usize,
        delta: i8,
        prefix: bool,
    ) -> RResult<()> {
        let cur = self.reg_stack[t_idx].clone();
        let p = self.primitive(&cur, false)?;
        let n = crate::jsvalue::to_number(&p);
        let next = crate::jsvalue::number(n + delta as f64);
        self.reg_stack[t_idx] = next.clone();
        self.reg_stack[base + dst as usize] = if prefix { next } else { crate::jsvalue::number(n) };
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_get_attr_tok_check(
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
    pub(super) fn exec_set_attr_slow(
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

    #[cold]
    #[inline(never)]
    pub(super) fn exec_new_spread(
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
        let args = self.spread_args(&frames[fi], plan_idx)?;
        let args = self.take_args(args);
        let res = self.construct_value(&ctor, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_load_global_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        ic: u16,
        observed: usize,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_scope(&frames[fi].module);
        let sym_ref = &frames[fi].chunk.syms[sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let v = self.regvm_load_global(sym_ref, env_ref, observed)?;
        if ic_id != usize::MAX && self.initializing == 0 {
            self.ic_store.arena[ic_id][ic as usize] = match captured(env_ref, sym_ref) {
                None => IcEntry::Val(v.clone()),
                Some(at) => u16::try_from(at).map_or(IcEntry::Empty, IcEntry::Captured),
            };
        }
        self.reg_stack[base + dst as usize] = v;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_load_mod_prop_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        ic: u16,
        observed: usize,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observed)?;
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && captured(env_ref, m_ref).is_none()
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

    pub(super) fn mod_method_ic_entry(&mut self, recv: &Value, callee: &Value) -> IcEntry {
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
    pub(super) fn exec_prep_mod_method_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        ic: u16,
        observed: usize,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observed)?;
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && captured(env_ref, m_ref).is_none()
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
    pub(super) fn exec_call_mod_method_miss(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        mod_sym: u16,
        prop_sym: u16,
        args: Args,
        ic: u16,
        profiling: bool,
        observed: usize,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref, observed)?;
        if !callee.is_callable() {
            return Err(crate::interp::not_a_function_msg(&recv, p_ref));
        }
        let cacheable = ic_id != usize::MAX
            && self.initializing == 0
            && captured(env_ref, m_ref).is_none()
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            let entry = self.mod_method_ic_entry(&recv, &callee);
            self.ic_store.arena[ic_id][ic as usize] = entry;
        }
        self.call_from(frames, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_jinja_dict_get_slow(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        mod_sym: u16,
        obj_reg: u16,
        key_reg: u16,
        def_reg: u16,
        ic: u16,
        observed: usize,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let recv = self.regvm_load_global(m_ref, env_ref, observed)?;
        let is_fast_j = matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()
            && matches!(m.read().get("attr"), Some(Value::Native(a)) if a.owner.is_none() && &**a == "\0jinja_attr")
            && matches!(m.read().get("call"), Some(Value::Native(c)) if c.owner.is_none() && &**c == "\0jinja_call"));
        if is_fast_j && ic_id != usize::MAX && self.initializing == 0 && captured(env_ref, m_ref).is_none() {
            self.ic_store.arena[ic_id][ic as usize] = IcEntry::FastNative(FastNative::JinjaCall);
            let reg = |r: u16| &self.reg_stack[base + r as usize];
            let default = (def_reg != u16::MAX).then(|| reg(def_reg));
            if let Some(jc) = self.jinja.as_deref()
                && let Some(v) = crate::jinja_fast::fast_get(jc, reg(obj_reg), reg(key_reg), default)
            {
                set_reg(&mut self.reg_stack[base + dst as usize], v);
                return Ok(());
            }
        }
        let attr_fn = self.get_prop(&recv, "attr")?;
        let call_fn = self.get_prop(&recv, "call")?;
        let obj = self.reg_stack[base + obj_reg as usize].clone();
        let key = self.reg_stack[base + key_reg as usize].clone();
        let get_fn = self.call_with_receiver(&attr_fn, recv.clone(), vec![obj, Value::str("get")])?;
        let mut call_args = vec![get_fn, key];
        if def_reg != u16::MAX {
            call_args.push(self.reg_stack[base + def_reg as usize].clone());
        }
        let val = self.call_with_receiver(&call_fn, recv, call_args)?;
        self.reg_stack[base + dst as usize] = val;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_jinja_ns_append(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        mod_sym: u16,
        ns_reg: u16,
        key_sym: u16,
        rhs_reg: u16,
        replace_last: u8,
        observed: usize,
    ) -> RResult<()> {
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let k_ref = &frames[fi].chunk.syms[key_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        if captured(env_ref, m_ref).is_none() {
            let is_fast_j = |v: &Value| {
                matches!(v, Value::Map(m) if m.ext().is_none()
                    && m.is_frozen()
                    && matches!(m.read().get("setattr"), Some(Value::Native(n)) if &**n == "\0jinja_setattr")
                    && matches!(m.read().get("add"), Some(Value::Native(n)) if &**n == "\0jinja_add"))
            };
            if frames[fi].module.is_ready(m_ref, is_fast_j)
                && self.try_jinja_ns_append_in_place(base, dst, ns_reg, k_ref, rhs_reg, replace_last)?
            {
                return Ok(());
            }
        }
        self.sync_frame(&frames[fi]);
        let m_ref = frames[fi].chunk.syms[mod_sym as usize].clone();
        let k_ref = frames[fi].chunk.syms[key_sym as usize].clone();
        let recv = self.regvm_load_global(&m_ref, frames[fi].env.as_ref(), observed)?;
        let ns = self.reg_stack[base + ns_reg as usize].clone();
        let rhs = self.reg_stack[base + rhs_reg as usize].clone();
        let attr_fn = self.get_prop(&recv, "attr")?;
        let mut cur = self.call_with_receiver(
            &attr_fn,
            recv.clone(),
            vec![ns.clone(), Value::Str(k_ref.clone().into())],
        )?;
        if replace_last != 0 {
            let slice_fn = self.get_prop(&recv, "slice")?;
            cur = self.call_with_receiver(
                &slice_fn,
                recv.clone(),
                vec![cur, Value::Undef, Value::Int(-1), Value::Undef],
            )?;
        }
        let add_fn = self.get_prop(&recv, "add")?;
        let next = self.call_with_receiver(&add_fn, recv.clone(), vec![cur, rhs])?;
        let setattr_fn = self.get_prop(&recv, "setattr")?;
        let out = self.call_with_receiver(&setattr_fn, recv, vec![ns, Value::Str(k_ref.into()), next])?;
        self.reg_stack[base + dst as usize] = out;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_typeof_global(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
    ) -> RResult<()> {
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

    /// Add what a register holds to the end of the fragment in another, if nothing else holds that
    /// fragment. The left side of the second `+` in `a + b + c` is one that nothing else holds.
    pub(super) fn append(&mut self, base: usize, to: u16, piece: u16) -> bool {
        use crate::emit::Item;
        let places = [base + to as usize, base + piece as usize];
        let Ok([Value::Frag(items), piece]) = self.reg_stack.get_disjoint_mut(places) else {
            return false;
        };
        let Some(items) = Rc::get_mut(items) else {
            return false;
        };
        match piece {
            Value::Token(id, _) => items.push(Item::Tok(*id)),
            Value::Str(s) => items.push(Item::Text(s.to_rc())),
            Value::Frag(more) => items.extend(more.iter().cloned()),
            _ => return false,
        }
        true
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_bin_slow(&mut self, op: BinOp, base: usize, a: u16, b: u16) -> RResult<Value> {
        let (va, vb) = (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]);
        let object = |v: &Value| matches!(v, Value::Map(_) | Value::List(_));
        if !object(va) && !object(vb) {
            return crate::interp::binop(op, va, vb);
        }
        let (va, vb) = (va.clone(), vb.clone());
        self.bin(op, &va, &vb)
    }

    #[inline(never)]
    pub(super) fn exec_bin(&mut self, op: BinOp, base: usize, dst: u16, a: u16, b: u16) -> RResult<()> {
        let v = self.exec_bin_slow(op, base, a, b)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    pub(super) fn spread_cap(&self, start: usize, flags: &[bool]) -> usize {
        let mut cap = 0usize;
        for (i, &is_spread) in flags.iter().enumerate() {
            if is_spread && let Value::List(l) = &self.reg_stack[start + i] {
                cap += l.read().len();
            } else {
                cap += 1;
            }
        }
        cap
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_make_list_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        let plan = &frames[fi].chunk.spreads[plan_idx as usize];
        let items = self.spread_values(base + plan.start as usize, &plan.flags)?;
        self.reg_stack[base + dst as usize] = Value::list(items);
        Ok(())
    }

    /// The values that a plan gathers, some of them spread, as one list.
    pub(super) fn spread_values(&mut self, start: usize, flags: &[bool]) -> RResult<Vec<Value>> {
        let mut v = Vec::with_capacity(self.spread_cap(start, flags));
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
        Ok(v)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_make_map(&mut self, base: usize, dst: u16, start: u16, pairs: u16) -> RResult<()> {
        let s = base + start as usize;
        // (Room for one more: an object that names a macro's arguments is marked as one.)
        let mut m = crate::value::map_with_room(pairs as usize + 1);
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
    pub(super) fn exec_make_map_spread(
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
        let mut m = crate::value::map_with_room(cap);
        for &sp in &plan.is_spread {
            if sp {
                let val = std::mem::replace(&mut self.reg_stack[r], Value::Undef);
                r += 1;
                match val {
                    Value::Map(o) => crate::jsvalue::obj_spread(&mut m, &o.read()),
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
    pub(super) fn exec_template(&mut self, base: usize, dst: u16, start: u16, len: u16) -> RResult<()> {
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

    #[inline]
    fn build_capture_env(&self, frames: &mut [VmFrame], fi: usize, cap_idx: u16) -> Rc<Env> {
        let chunk = frames[fi].chunk.clone();
        let spec = &chunk.captures[cap_idx as usize];
        let mut locals = Vec::with_capacity(spec.slots.len() + spec.outer_names.len());
        for (name, slot) in &spec.slots {
            match *slot {
                LocalSlot::Cell(c) => locals.push((name.clone(), self.cell(&mut frames[fi], c).clone())),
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
        Rc::new(Env {
            locals,
            module: frames[fi].module.clone(),
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_make_closure(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        lam_idx: u16,
        cap_idx: u16,
    ) {
        let lambda = frames[fi].chunk.lambdas[lam_idx as usize].clone();
        let env = self.build_capture_env(frames, fi, cap_idx);
        self.reg_stack[base + dst as usize] = Value::Lambda(lambda, env);
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_make_class(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        class_idx: u16,
        cap_idx: u16,
        parent_reg: u16,
        is_top_level: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let def = frames[fi].chunk.classes[class_idx as usize].clone();
        let parent_val = if parent_reg == u16::MAX {
            None
        } else {
            Some(self.reg_stack[base + parent_reg as usize].clone())
        };
        let env = self.build_capture_env(frames, fi, cap_idx);
        let class_val = self.build_class(&def, is_top_level.then(|| def.clone()), parent_val, |_it, l| {
            let locals = l
                .captures
                .iter()
                .filter_map(|name| {
                    env.locals
                        .iter()
                        .rev()
                        .find(|(n, _)| n == name)
                        .map(|(_, c)| (name.clone(), c.clone()))
                })
                .collect();
            Ok(Value::Lambda(
                l.clone(),
                Rc::new(Env {
                    locals,
                    module: env.module.clone(),
                }),
            ))
        })?;
        self.reg_stack[base + dst as usize] = class_val;
        Ok(())
    }

    fn frame_special_val(&self, frames: &[VmFrame], fi: usize, slot: Option<LocalSlot>, name: &str) -> Option<Value> {
        if let Some(s) = slot {
            return Some(match s {
                LocalSlot::Reg(r) => self.reg_stack[frames[fi].base + r as usize].clone(),
                LocalSlot::Cell(c) => match &frames[fi].extra.as_ref().unwrap().cells[c as usize] {
                    Some(c) => c.value.borrow().clone(),
                    None => Value::Undef,
                },
            });
        }
        frames[fi].env.as_ref().and_then(|env| {
            env.locals
                .iter()
                .rev()
                .find(|(n, _)| &**n == name)
                .map(|(_, c)| c.value.borrow().clone())
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_get_private(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        obj_reg: u16,
        sym: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let ctx = self.frame_special_val(frames, fi, frames[fi].chunk.priv_slot, "\0private.context");
        let owner = self.private_owner_from_val(ctx.as_ref(), &name)?;
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let v = self.get_private(&recv, &owner, &name)?;
        set_reg(&mut self.reg_stack[base + dst as usize], v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_set_private(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        obj_reg: u16,
        sym: u16,
        val_reg: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let ctx = self.frame_special_val(frames, fi, frames[fi].chunk.priv_slot, "\0private.context");
        let owner = self.private_owner_from_val(ctx.as_ref(), &name)?;
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let val = self.reg_stack[base + val_reg as usize].clone();
        self.set_private(&recv, &owner, &name, val)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_call_private_method(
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
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let ctx = self.frame_special_val(frames, fi, frames[fi].chunk.priv_slot, "\0private.context");
        let owner = self.private_owner_from_val(ctx.as_ref(), &name)?;
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let callee = self.get_private(&recv, &owner, &name)?;
        let args = Args::of_frame(base, arg_base, argc);
        self.call_from(frames, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_call_private_method_spread(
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
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let ctx = self.frame_special_val(frames, fi, frames[fi].chunk.priv_slot, "\0private.context");
        let owner = self.private_owner_from_val(ctx.as_ref(), &name)?;
        let recv = self.reg_stack[base + obj_reg as usize].clone();
        let callee = self.get_private(&recv, &owner, &name)?;
        let args = self.spread_args(&frames[fi], plan_idx)?;
        self.call_from(frames, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_super_call(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        arg_base: u16,
        argc: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let sup = self
            .frame_special_val(frames, fi, frames[fi].chunk.super_slot, "super")
            .unwrap_or(Value::Undef);
        let this = self
            .frame_special_val(frames, fi, frames[fi].chunk.this_slot, "this")
            .unwrap_or(Value::Undef);
        let a_start = base + arg_base as usize;
        let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
        let res = self.super_call_with(sup, this, args)?;
        set_reg(&mut self.reg_stack[base + dst as usize], res);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_super_call_spread(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let sup = self
            .frame_special_val(frames, fi, frames[fi].chunk.super_slot, "super")
            .unwrap_or(Value::Undef);
        let this = self
            .frame_special_val(frames, fi, frames[fi].chunk.this_slot, "this")
            .unwrap_or(Value::Undef);
        let args = self.spread_args(&frames[fi], plan_idx)?;
        let args = self.take_args(args);
        let res = self.super_call_with(sup, this, args)?;
        set_reg(&mut self.reg_stack[base + dst as usize], res);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_super_get(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let sup = self
            .frame_special_val(frames, fi, frames[fi].chunk.super_slot, "super")
            .unwrap_or(Value::Undef);
        let this = self
            .frame_special_val(frames, fi, frames[fi].chunk.this_slot, "this")
            .unwrap_or(Value::Undef);
        let (f, _) = self.super_reference_with(sup, this, &name)?;
        set_reg(&mut self.reg_stack[base + dst as usize], f);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_super_method(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let sup = self
            .frame_special_val(frames, fi, frames[fi].chunk.super_slot, "super")
            .unwrap_or(Value::Undef);
        let this = self
            .frame_special_val(frames, fi, frames[fi].chunk.this_slot, "this")
            .unwrap_or(Value::Undef);
        let (f, recv) = self.super_reference_with(sup, this, &name)?;
        let args = Args::of_frame(base, arg_base, argc);
        self.call_from(frames, dst, f, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_super_method_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        _base: usize,
        dst: u16,
        sym: u16,
        plan_idx: u16,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[sym as usize].clone();
        let sup = self
            .frame_special_val(frames, fi, frames[fi].chunk.super_slot, "super")
            .unwrap_or(Value::Undef);
        let this = self
            .frame_special_val(frames, fi, frames[fi].chunk.this_slot, "this")
            .unwrap_or(Value::Undef);
        let (f, recv) = self.super_reference_with(sup, this, &name)?;
        let args = self.spread_args(&frames[fi], plan_idx)?;
        self.call_from(frames, dst, f, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_array_fill(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        ctor_reg: u16,
        cnt_reg: u16,
        arg_base: u16,
        argc: u16,
        is_new: bool,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let ctor = self.reg_stack[base + ctor_reg as usize].clone();
        let count = self.reg_stack[base + cnt_reg as usize].clone();
        let a_start = base + arg_base as usize;
        let ac = argc as usize;
        if matches!(&ctor, Value::Native(n) if &**n == "Array") {
            let mut pos = Vec::with_capacity(1 + ac);
            pos.push(count);
            pos.extend_from_slice(&self.reg_stack[a_start..a_start + ac]);
            let res = self.builtin("__arrayFill", pos)?;
            set_reg(&mut self.reg_stack[base + dst as usize], res);
            return Ok(());
        }
        let recv = if is_new {
            self.construct_value(&ctor, vec![count])?
        } else {
            self.call_value(&ctor, vec![count])?
        };
        let callee = self.get_prop(&recv, "fill")?;
        let args = Args::of_frame(base, arg_base, argc);
        self.call_from(frames, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_array_fill_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        ctor_reg: u16,
        cnt_reg: u16,
        plan_idx: u16,
        is_new: bool,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let ctor = self.reg_stack[base + ctor_reg as usize].clone();
        let count = self.reg_stack[base + cnt_reg as usize].clone();
        let args = self.spread_args(&frames[fi], plan_idx)?;
        let args = self.take_args(args);
        if matches!(&ctor, Value::Native(n) if &**n == "Array") {
            let mut pos = Vec::with_capacity(1 + args.len());
            pos.push(count);
            pos.extend(args);
            let res = self.builtin("__arrayFill", pos)?;
            set_reg(&mut self.reg_stack[base + dst as usize], res);
            return Ok(());
        }
        let recv = if is_new {
            self.construct_value(&ctor, vec![count])?
        } else {
            self.call_value(&ctor, vec![count])?
        };
        let callee = self.get_prop(&recv, "fill")?;
        let args = self.lay_args(base + frames[fi].chunk.num_regs as usize, args.into_iter());
        self.call_from(frames, dst, callee, Some(recv), args, profiling)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_spread_snap(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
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
    pub(super) fn exec_map_spread_snap(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        src: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let mut m = Map::default();
        match &self.reg_stack[base + src as usize] {
            Value::Map(o) => crate::jsvalue::obj_spread(&mut m, &o.read()),
            v @ (Value::List(_) | Value::Str(_)) => {
                for (i, x) in crate::interp::iterate(v)?.into_iter().enumerate() {
                    crate::jsvalue::obj_insert(&mut m, Rc::from(i.to_string()), x);
                }
            }
            Value::None | Value::Undef | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::BigInt(_) => {
                self.reg_stack[base + dst as usize] = Value::Undef;
                return Ok(());
            }
            other => {
                return Err(format!("cannot spread a {} into an object", other.type_name()));
            }
        }
        self.reg_stack[base + dst as usize] = Value::map(m);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_jsx_spread_snap(&mut self, base: usize, dst: u16, src: u16) -> RResult<()> {
        match &self.reg_stack[base + src as usize] {
            Value::Map(m) => {
                let mut copy = Map::default();
                crate::jsvalue::obj_spread(&mut copy, &m.read());
                self.reg_stack[base + dst as usize] = Value::map(copy);
                Ok(())
            }
            Value::None | Value::Undef => {
                self.reg_stack[base + dst as usize] = Value::Undef;
                Ok(())
            }
            other => Err(format!(
                "TypeError: {{...x}} in an element needs an object, got {}",
                crate::jsvalue::type_of(other)
            )),
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_object_rest(&mut self, base: usize, dst: u16, src: u16, keys_base: u16, n_keys: u16) {
        let k_start = base + keys_base as usize;
        let mut exclude = crate::hash::HashSet::default();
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
    fn exec_call_harness_inner(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        args: Vec<Value>,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let method = frames[fi].chunk.syms[sym as usize].clone();
        let shadowed = frames[fi]
            .env
            .as_ref()
            .is_some_and(|e| e.locals.iter().any(|(n, _)| &**n == "harness"))
            || self.scope.contains("harness");
        if shadowed {
            let h_sym: Sym = Rc::from("harness");
            let mut recv = self.regvm_load_global(&h_sym, frames[fi].env.as_ref(), crate::observe::root())?;
            let mname = if let Some((ns, m)) = method.split_once('.') {
                recv = self.get_prop(&recv, ns)?;
                m
            } else {
                &*method
            };
            let callee = self.get_prop(&recv, mname)?;
            if !callee.is_callable() {
                return Err(crate::interp::not_a_function_msg(&recv, mname));
            }
            let args = self.lay_args(base + frames[fi].chunk.num_regs as usize, args.into_iter());
            return self.call_from(frames, dst, callee, Some(recv), args, profiling);
        }
        let res = if &*method == "machine.get" {
            let role = args
                .first()
                .and_then(Value::as_str)
                .ok_or("harness.machine.get expects a machine role")?;
            let mut m = Map::default();
            m.insert(Rc::from("__machine"), Value::str(role));
            Value::map(m)
        } else if &*method == "machine.call" {
            self.machine_call(Value::str(""), args)?
        } else {
            self.harness_method(&method, args)?
        };
        set_reg(&mut self.reg_stack[base + dst as usize], res);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_call_harness(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        arg_base: u16,
        argc: u16,
        profiling: bool,
    ) -> RResult<()> {
        let a_start = base + arg_base as usize;
        let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
        self.exec_call_harness_inner(frames, fi, base, dst, sym, args, profiling)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_call_harness_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        dst: u16,
        sym: u16,
        plan_idx: u16,
        profiling: bool,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let args = self.spread_args(&frames[fi], plan_idx)?;
        let args = self.take_args(args);
        self.exec_call_harness_inner(frames, fi, base, dst, sym, args, profiling)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_frag_push_static(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        slot: u16,
        static_idx: u16,
    ) -> RResult<()> {
        use crate::emit::Out;
        let frame = &mut frames[fi];
        let cap = &mut frame.extra.as_mut().unwrap().frags[slot as usize].as_mut().unwrap().cap;
        for node in &frame.chunk.static_nodes[static_idx as usize] {
            match node {
                StaticNode::Text(t) => cap.text_rc(t),
                StaticNode::Special { text, id } => match id {
                    Some(i) => cap.tok(*i),
                    None => return Err(format!("special token {:?} not bound", text)),
                },
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_frag_push_child(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        val_reg: u16,
    ) -> RResult<()> {
        let cap = &mut frames[fi].extra.as_mut().unwrap().frags[slot as usize]
            .as_mut()
            .unwrap()
            .cap;
        Interp::emit_child_val(take_reg(&mut self.reg_stack[base + val_reg as usize]), cap)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_frag_push_val(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        val_reg: u16,
    ) -> RResult<()> {
        let cap = &mut frames[fi].extra.as_mut().unwrap().frags[slot as usize]
            .as_mut()
            .unwrap()
            .cap;
        crate::interp::emit_owned(take_reg(&mut self.reg_stack[base + val_reg as usize]), cap)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_frag_push_dyn_special(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        val_reg: u16,
    ) -> RResult<()> {
        let v = self.reg_stack[base + val_reg as usize].clone();
        let cap = &mut frames[fi].extra.as_mut().unwrap().frags[slot as usize]
            .as_mut()
            .unwrap()
            .cap;
        self.emit_dyn_special(&v, cap)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_frag_push_tok_id(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        val_reg: u16,
    ) -> RResult<()> {
        let cap = &mut frames[fi].extra.as_mut().unwrap().frags[slot as usize]
            .as_mut()
            .unwrap()
            .cap;
        Interp::emit_tok_id(&self.reg_stack[base + val_reg as usize], cap)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_resolve_component(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        name_sym: u16,
        base_reg: u16,
        ic: u16,
    ) -> RResult<()> {
        let local = base_reg != u16::MAX;
        if !local && let Some(IcEntry::Val(f)) = self.cached(frames[fi].ic_id, ic) {
            let f = f.clone();
            set_reg(&mut self.reg_stack[base + dst as usize], f);
            return Ok(());
        }
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[name_sym as usize].clone();
        let mut path = name.split('.');
        let first = path.next().unwrap();
        let mut declared = false;
        let mut f = if local {
            self.reg_stack[base + base_reg as usize].clone()
        } else if let Some(v) = frames[fi].env.as_ref().and_then(|e| {
            e.locals
                .iter()
                .rev()
                .find(|(n, _)| &**n == first)
                .map(|(_, c)| c.value.borrow().clone())
        }) {
            v
        } else {
            declared = *name == *first;
            self.lookup_raw(first)
        };
        for prop in path {
            f = self.get_prop(&f, prop)?;
        }
        if !f.is_callable() {
            return Err(format!(
                "unknown component <{}>: expected a function, got {}",
                name,
                f.type_name()
            ));
        }
        if declared && self.cached(frames[fi].ic_id, ic).is_some() {
            self.ic_store.arena[frames[fi].ic_id][ic as usize] = IcEntry::Val(f.clone());
        }
        set_reg(&mut self.reg_stack[base + dst as usize], f);
        Ok(())
    }

    fn build_attr_vals(&self, frames: &[VmFrame], fi: usize, base: usize, plan_idx: u16) -> RResult<Vec<(Sym, Value)>> {
        let plan = &frames[fi].chunk.attr_plans[plan_idx as usize];
        let mut v: Vec<(Sym, Value)> = Vec::with_capacity(plan.items.len());
        let set = |v: &mut Vec<(Sym, Value)>, name: Sym, val: Value| match v.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = val,
            None => v.push((name, val)),
        };
        let mut reg_i = 0usize;
        for item in &plan.items {
            match item {
                AttrItem::Str(name, s) => set(&mut v, name.clone(), Value::Str(s.clone().into())),
                AttrItem::Bare(name) => set(&mut v, name.clone(), Value::Bool(true)),
                AttrItem::Reg(name) => {
                    let val = self.reg_stack[base + plan.start as usize + reg_i].clone();
                    reg_i += 1;
                    set(&mut v, name.clone(), val);
                }
                AttrItem::Spread => {
                    let val = &self.reg_stack[base + plan.start as usize + reg_i];
                    reg_i += 1;
                    match val {
                        Value::Map(m) => {
                            for (k, x) in m.read().iter() {
                                set(&mut v, k.clone(), x.clone());
                            }
                        }
                        Value::None | Value::Undef => {}
                        other => {
                            return Err(format!(
                                "TypeError: {{...x}} in an element needs an object, got {}",
                                crate::jsvalue::type_of(other)
                            ));
                        }
                    }
                }
            }
        }
        Ok(v)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_elem_open_call(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        elem_slot: u16,
        frag_slot: u16,
        name_sym: u16,
        callee_reg: u16,
        plan_idx: u16,
    ) -> RResult<bool> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[name_sym as usize].clone();
        let callee = std::mem::replace(&mut self.reg_stack[base + callee_reg as usize], Value::Undef);
        let attrs = self.build_attr_vals(frames, fi, base, plan_idx)?;
        let ex = frames[fi].extra.as_mut().unwrap();
        let cap = &mut ex.frags[frag_slot as usize].as_mut().unwrap().cap;
        let el = self.element_open_call(&name, callee, attrs, cap)?;
        match el {
            Some(e) => {
                ex.elems[elem_slot as usize] = Some(ElemSlot::Elem(e));
                Ok(false)
            }
            None => Ok(true),
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_elem_open_builtin(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        elem_slot: u16,
        frag_slot: u16,
        tag_sym: u16,
        plan_idx: u16,
    ) -> RResult<bool> {
        self.sync_frame(&frames[fi]);
        let tag = frames[fi].chunk.syms[tag_sym as usize].clone();
        let attrs = self.build_attr_vals(frames, fi, base, plan_idx)?;
        let ex = frames[fi].extra.as_mut().unwrap();
        let cap = &mut ex.frags[frag_slot as usize].as_mut().unwrap().cap;
        let el = self.element_open_builtin(&tag, attrs, cap)?;
        match el {
            Some(e) => {
                ex.elems[elem_slot as usize] = Some(ElemSlot::Elem(e));
                Ok(false)
            }
            None => Ok(true),
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_elem_close(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        elem_slot: u16,
        frag_slot: u16,
        child_reg: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let child = if child_reg == u16::MAX {
            None
        } else {
            Some(std::mem::replace(
                &mut self.reg_stack[base + child_reg as usize],
                Value::Undef,
            ))
        };
        let ex = frames[fi].extra.as_mut().unwrap();
        let Some(ElemSlot::Elem(el)) = ex.elems[elem_slot as usize].take() else {
            return Ok(());
        };
        let cap = &mut ex.frags[frag_slot as usize].as_mut().unwrap().cap;
        self.element_close(el, child, cap)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_mount_open(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        elem_slot: u16,
        frag_slot: u16,
        plan_idx: u16,
        spec_idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let attrs = self.build_attr_vals(frames, fi, base, plan_idx)?;
        let (child_name, child_has_children, child_fn) = {
            let spec = &frames[fi].chunk.mount_specs[spec_idx as usize];
            let child_fn = spec.child_name.as_ref().map(|cname| {
                if spec.child_local_reg != u16::MAX {
                    self.reg_stack[base + spec.child_local_reg as usize].clone()
                } else if let Some(v) = frames[fi].env.as_ref().and_then(|e| {
                    e.locals
                        .iter()
                        .rev()
                        .find(|(n, _)| n == cname)
                        .map(|(_, c)| c.value.borrow().clone())
                }) {
                    v
                } else {
                    self.lookup_raw(cname)
                }
            });
            (spec.child_name.clone(), spec.child_has_children, child_fn)
        };
        let ex = frames[fi].extra.as_mut().unwrap();
        let cap = &mut ex.frags[frag_slot as usize].as_mut().unwrap().cap;
        let pending = self.mount_open(attrs, child_name, child_fn, child_has_children, cap)?;
        ex.elems[elem_slot as usize] = Some(ElemSlot::Mount(pending));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_mount_close(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        elem_slot: u16,
        frag_slot: u16,
        plan_idx: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let cattrs = self.build_attr_vals(frames, fi, base, plan_idx)?;
        let ex = frames[fi].extra.as_mut().unwrap();
        let Some(ElemSlot::Mount(pending)) = ex.elems[elem_slot as usize].take() else {
            return Ok(());
        };
        let cap = &mut ex.frags[frag_slot as usize].as_mut().unwrap().cap;
        self.mount_close(pending, cattrs, cap)
    }
}
