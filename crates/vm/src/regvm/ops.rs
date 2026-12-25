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
    pub(super) fn exec_store_cell(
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
    pub(super) fn exec_init_cell(&mut self, frames: &[VmFrame], fi: usize, base: usize, cell: u16, src: u16) {
        let c = &frames[fi].extra.as_ref().unwrap().cells[cell as usize];
        let v = self.reg_stack[base + src as usize].clone();
        crate::value::note_cell_write(c, &v);
        *c.value.borrow_mut() = v;
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_fork_cell(&mut self, frames: &mut [VmFrame], fi: usize, cell: u16) {
        let cells = &mut frames[fi].extra.as_mut().unwrap().cells;
        let v = cells[cell as usize].value.borrow().clone();
        cells[cell as usize] = Rc::new(VarCell::new(self.run, v));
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
    pub(super) fn exec_tail_call_rest(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        base: usize,
        callee_reg: u16,
        tail_hops: &mut usize,
        profiling: bool,
    ) -> RResult<bool> {
        let callee = std::mem::replace(&mut self.reg_stack[base + callee_reg as usize], Value::Undef);
        let rs = frames[fi].rest_start as usize;
        let rl = frames[fi].rest_len as usize;
        if fi > 0
            && frames[fi].extra.is_none()
            && rs + rl <= frames[fi - 1].base + frames[fi - 1].chunk.num_regs as usize
        {
            if self.depth + *tail_hops >= 400 {
                return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
            }
            *tail_hops += 1;
            let popped = frames.pop().unwrap();
            self.depth -= 1;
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
    pub(super) fn exec_list_push_slow(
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
    pub(super) fn exec_call_with_recv(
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
    pub(super) fn exec_iter_next(
        &mut self,
        frames: &mut [VmFrame],
        fi: usize,
        base: usize,
        slot: u16,
        dst: u16,
    ) -> bool {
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

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_get_attr_miss(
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
                && let Ok(chunk) = l.reg.get_or_init(|| compile_lambda(&l))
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
                    FrameInit {
                        this_val: Some(recv),
                        ..FrameInit::default()
                    },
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

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_get_index_miss(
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
                && let Ok(chunk) = l.reg.get_or_init(|| compile_lambda(&l))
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
                    FrameInit {
                        this_val: Some(recv),
                        ..FrameInit::default()
                    },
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
    pub(super) fn exec_list_push_cell(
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
    pub(super) fn exec_call_method(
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
    pub(super) fn exec_call_method_spread(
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

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_new(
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
                    match l.reg.get_or_init(|| compile_lambda(l)) {
                        Ok(chunk) => {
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
                                FrameInit {
                                    this_val: Some(obj.clone()),
                                    ctor_this: Some(obj),
                                    ..FrameInit::default()
                                },
                                profiling,
                            );
                        }
                        Err(msg) => return Err(msg.clone()),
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        let res = self.construct_value(&ctor, args)?;
        self.reg_stack[base + dst as usize] = res;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn exec_mutate_val(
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
    pub(super) fn exec_mutate_val_spread(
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
    pub(super) fn exec_load_global_miss(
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

    #[inline]
    pub(super) fn push_list_regs(
        &mut self,
        l: &Rc<crate::value::Arr>,
        l_idx: usize,
        a_start: usize,
        count: usize,
    ) -> RResult<i64> {
        let mut w = l.write()?;
        if count > 1 {
            crate::jsvalue::bulk_array(w.len() + count)?;
        }
        for i in 0..count {
            let v = std::mem::replace(&mut self.reg_stack[a_start + i], Value::Undef);
            crate::value::note_write(&self.reg_stack[l_idx], &v);
            w.push(v);
        }
        Ok(w.len() as i64)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_prep_list_push_miss(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        callee_dst: u16,
        recv_reg: u16,
    ) -> RResult<()> {
        let obj_val = self.reg_stack[base + recv_reg as usize].clone();
        self.sync_frame(&frames[fi]);
        let v = self.get_prop(&obj_val, "push")?;
        set_reg(&mut self.reg_stack[base + callee_dst as usize], v);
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
    pub(super) fn exec_call_mod_method_miss(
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
        observing: bool,
    ) -> RResult<()> {
        let ic_id = frames[fi].ic_id;
        self.sync_frame(&frames[fi]);
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        let recv = self.regvm_load_global(m_ref, env_ref, observing)?;
        let is_fast_j = matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()
            && matches!(m.read().get("attr"), Some(Value::Native(a)) if a.owner.is_none() && &**a == "\0jinja_attr")
            && matches!(m.read().get("call"), Some(Value::Native(c)) if c.owner.is_none() && &**c == "\0jinja_call"));
        if is_fast_j && ic_id != usize::MAX && self.initializing == 0 && !env_has(env_ref, m_ref) {
            self.ic_store.arena[ic_id][ic as usize] = IcEntry::FastNative(FastNative::JinjaCall);
            if self.exec_jinja_dict_get_fast(base, dst, obj_reg, key_reg, def_reg) {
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
        observing: bool,
    ) -> RResult<()> {
        let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
        let k_ref = &frames[fi].chunk.syms[key_sym as usize];
        let env_ref = frames[fi].env.as_ref();
        if !env_has(env_ref, m_ref) {
            let is_fast_j = |v: &Value| {
                matches!(v, Value::Map(m) if m.ext().is_none()
                    && m.is_frozen()
                    && matches!(m.read().get("setattr"), Some(Value::Native(n)) if &**n == "\0jinja_setattr")
                    && matches!(m.read().get("add"), Some(Value::Native(n)) if &**n == "\0jinja_add"))
            };
            let j_ok = frames[fi]
                .module
                .bindings
                .borrow()
                .get(m_ref)
                .is_some_and(|cell| match cell {
                    crate::modules::Cell::Ready(v) => is_fast_j(v),
                    crate::modules::Cell::Alias(inst, target) => inst
                        .bindings
                        .borrow()
                        .get(target)
                        .is_some_and(|c| matches!(c, crate::modules::Cell::Ready(v) if is_fast_j(v))),
                    _ => false,
                });
            if j_ok && self.try_jinja_ns_append_in_place(base, dst, ns_reg, k_ref, rhs_reg, replace_last)? {
                return Ok(());
            }
        }
        self.sync_frame(&frames[fi]);
        let m_ref = frames[fi].chunk.syms[mod_sym as usize].clone();
        let k_ref = frames[fi].chunk.syms[key_sym as usize].clone();
        let recv = self.regvm_load_global(&m_ref, frames[fi].env.as_ref(), observing)?;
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

    #[cold]
    #[inline(never)]
    pub(super) fn exec_bin_slow(&mut self, op: BinOp, base: usize, a: u16, b: u16) -> RResult<Value> {
        let va = self.reg_stack[base + a as usize].clone();
        let vb = self.reg_stack[base + b as usize].clone();
        self.bin(op, &va, &vb)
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
        let start = base + plan.start as usize;
        let flags = &plan.flags;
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
        self.reg_stack[base + dst as usize] = Value::list(v);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_make_map(&mut self, base: usize, dst: u16, start: u16, pairs: u16) -> RResult<()> {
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
    fn build_capture_env(&self, frames: &[VmFrame], fi: usize, cap_idx: u16) -> Rc<Env> {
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
        Rc::new(Env {
            locals,
            module: frames[fi].module.clone(),
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn exec_make_closure(
        &mut self,
        frames: &[VmFrame],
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
        frames: &[VmFrame],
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
                LocalSlot::Cell(c) => frames[fi].extra.as_ref().unwrap().cells[c as usize]
                    .value
                    .borrow()
                    .clone(),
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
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
        self.regvm_dispatch_call(
            frames,
            fi,
            dst,
            f,
            Some(recv),
            base + arg_base as usize,
            argc as usize,
            profiling,
        )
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
        self.regvm_dispatch_call_vec(frames, fi, dst, f, Some(recv), args, profiling)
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
        self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling)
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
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
        self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)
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
            Value::Map(o) => {
                for (k, v) in o.read().iter() {
                    crate::jsvalue::obj_insert(&mut m, k.clone(), v.clone());
                }
            }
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
                for (k, x) in m.read().iter() {
                    crate::jsvalue::obj_insert(&mut copy, k.clone(), x.clone());
                }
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
        let mut exclude = crate::hash::HashSet::with_capacity_and_hasher(n_keys as usize, Default::default());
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
    pub(super) fn collect_spread_args(&mut self, frames: &[VmFrame], fi: usize, plan_idx: u16) -> RResult<Vec<Value>> {
        let plan = &frames[fi].chunk.spreads[plan_idx as usize];
        let start = frames[fi].base + plan.start as usize;
        let flags = &plan.flags;
        let mut args = Vec::with_capacity(self.spread_cap(start, flags));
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
    pub(super) fn regvm_call_global(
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
        let key = (self.scope.id, sym.clone());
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
                } else if let Value::Native(n) = &lv
                    && n.owner.is_none()
                    && let Some(nat) = FastNative::from_name(n)
                {
                    IcEntry::FastNative(nat)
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
        let res = if &**sym == "memoScan" {
            let site = ((frames[fi].chunk.id as usize).wrapping_mul(1_000_003)) ^ frames[fi].pc;
            self.memo_scan(site, args)
        } else {
            self.builtin(sym, args)
        };
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn regvm_dispatch_call(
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
    pub(super) fn regvm_dispatch_call_ex(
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
        let resolved: Option<(Rc<Chunk>, Rc<crate::modules::Instance>, Option<Rc<Env>>, FrameInit)> = match callee {
            Value::Func(ref f) if !f.is_async => Some((
                f.reg.get_or_init(|| compile_func(f)).clone()?,
                f.module.clone(),
                None,
                FrameInit {
                    this_val: receiver.clone(),
                    ..FrameInit::default()
                },
            )),
            Value::Lambda(ref l, ref env) if !l.is_async => Some((
                l.reg.get_or_init(|| compile_lambda(l)).clone()?,
                env.module.clone(),
                Some(env.clone()),
                FrameInit {
                    this_val: receiver.clone(),
                    self_val: l.self_name.is_some().then(|| callee.clone()),
                    ..FrameInit::default()
                },
            )),
            Value::Bound(ref b) if b.2.is_empty() => match &b.0 {
                Value::Func(f) if !f.is_async => Some((
                    f.reg.get_or_init(|| compile_func(f)).clone()?,
                    f.module.clone(),
                    None,
                    FrameInit {
                        this_val: Some(b.1.clone()),
                        ..FrameInit::default()
                    },
                )),
                Value::Lambda(l, env) if !l.is_async => Some((
                    l.reg.get_or_init(|| compile_lambda(l)).clone()?,
                    env.module.clone(),
                    Some(env.clone()),
                    FrameInit {
                        this_val: Some(b.1.clone()),
                        self_val: l.self_name.is_some().then(|| b.0.clone()),
                        ..FrameInit::default()
                    },
                )),
                _ => None,
            },
            Value::Method(ref m) => match &m.function {
                Value::Lambda(l, env) if !l.is_async => Some((
                    l.reg.get_or_init(|| compile_lambda(l)).clone()?,
                    env.module.clone(),
                    Some(env.clone()),
                    FrameInit {
                        this_val: receiver.clone(),
                        home: Some(m.home.clone()),
                        self_val: l.self_name.is_some().then(|| m.function.clone()),
                        ..FrameInit::default()
                    },
                )),
                _ => None,
            },
            _ => None,
        };
        if let Some((chunk, module, env, init)) = resolved {
            if chunk.fast_frame && !profiling {
                let callee_ic = if self.initializing == 0 && chunk.num_ic > 0 {
                    self.ic_store.get_or_alloc(chunk.id, module.id, chunk.num_ic)
                } else {
                    usize::MAX
                };
                return self.push_fast_frame(
                    frames,
                    chunk,
                    module,
                    env,
                    dst,
                    new_base,
                    arg_start,
                    argc,
                    move_args,
                    init.this_val,
                    callee_ic,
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
                init,
                profiling,
            );
        }
        // General fallback (builtins, intrinsic methods, async/JSX/class/bound functions).
        self.sync_frame(&frames[fi]);
        let args = self.reg_stack[arg_start..arg_start + argc].to_vec();
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn regvm_dispatch_call_vec(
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
            Value::Func(ref f) if !f.is_async => {
                let chunk = f.reg.get_or_init(|| compile_func(f)).clone()?;
                return self.push_vm_frame(
                    frames,
                    chunk,
                    f.module.clone(),
                    None,
                    dst,
                    new_base,
                    None,
                    Some(args),
                    FrameInit {
                        this_val: receiver,
                        ..FrameInit::default()
                    },
                    profiling,
                );
            }
            Value::Lambda(ref l, ref env) if !l.is_async => {
                let chunk = l.reg.get_or_init(|| compile_lambda(l)).clone()?;
                return self.push_vm_frame(
                    frames,
                    chunk,
                    env.module.clone(),
                    Some(env.clone()),
                    dst,
                    new_base,
                    None,
                    Some(args),
                    FrameInit {
                        this_val: receiver,
                        self_val: l.self_name.is_some().then(|| callee.clone()),
                        ..FrameInit::default()
                    },
                    profiling,
                );
            }
            Value::Bound(ref b) if b.2.is_empty() => match &b.0 {
                Value::Func(f) if !f.is_async => {
                    let chunk = f.reg.get_or_init(|| compile_func(f)).clone()?;
                    return self.push_vm_frame(
                        frames,
                        chunk,
                        f.module.clone(),
                        None,
                        dst,
                        new_base,
                        None,
                        Some(args),
                        FrameInit {
                            this_val: Some(b.1.clone()),
                            ..FrameInit::default()
                        },
                        profiling,
                    );
                }
                Value::Lambda(l, env) if !l.is_async => {
                    let chunk = l.reg.get_or_init(|| compile_lambda(l)).clone()?;
                    return self.push_vm_frame(
                        frames,
                        chunk,
                        env.module.clone(),
                        Some(env.clone()),
                        dst,
                        new_base,
                        None,
                        Some(args),
                        FrameInit {
                            this_val: Some(b.1.clone()),
                            self_val: l.self_name.is_some().then(|| b.0.clone()),
                            ..FrameInit::default()
                        },
                        profiling,
                    );
                }
                _ => {}
            },
            Value::Method(ref m) => match &m.function {
                Value::Lambda(l, env) if !l.is_async => {
                    let chunk = l.reg.get_or_init(|| compile_lambda(l)).clone()?;
                    return self.push_vm_frame(
                        frames,
                        chunk,
                        env.module.clone(),
                        Some(env.clone()),
                        dst,
                        new_base,
                        None,
                        Some(args),
                        FrameInit {
                            this_val: receiver,
                            home: Some(m.home.clone()),
                            self_val: l.self_name.is_some().then(|| m.function.clone()),
                            ..FrameInit::default()
                        },
                        profiling,
                    );
                }
                _ => {}
            },
            _ => {}
        }
        self.sync_frame(&frames[fi]);
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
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
            let mut recv = self.regvm_load_global(&h_sym, frames[fi].env.as_ref(), crate::observe::active())?;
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
            return self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling);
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
        let args = self.collect_spread_args(frames, fi, plan_idx)?;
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
        Interp::emit_child_val(&self.reg_stack[base + val_reg as usize], cap)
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
        crate::interp::emit_child(&self.reg_stack[base + val_reg as usize], cap)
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

    #[cold]
    #[inline(never)]
    pub(super) fn exec_resolve_component(
        &mut self,
        frames: &[VmFrame],
        fi: usize,
        base: usize,
        dst: u16,
        name_sym: u16,
        base_reg: u16,
    ) -> RResult<()> {
        self.sync_frame(&frames[fi]);
        let name = frames[fi].chunk.syms[name_sym as usize].clone();
        let mut path = name.split('.');
        let first = path.next().unwrap();
        let mut f = if base_reg != u16::MAX {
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
