//! Calls: the compiled function a value stands for, the frame it runs in, and the runs that
//! built-ins and the rest of the engine start.
//!
//! A call's arguments are always on the register stack: where the caller evaluated them, or, when
//! they were spread or came from outside, above the registers in use. Every register above those
//! is `undefined`, so a frame starts with nothing to clear.
use super::*;
use crate::intrinsic::{Method, MethodName, Native, Prototype};
use crate::modules::Instance;
use std::cell::RefCell;

/// A call's arguments, on the register stack.
#[derive(Clone, Copy)]
pub(super) struct Args {
    pub start: usize,
    pub count: usize,
    /// The caller is done with them: a call moves them out and does not copy them.
    pub moved: bool,
}

impl Args {
    /// Arguments in the registers of the frame that calls, which reads none of them again.
    #[inline]
    pub(super) fn of_frame(base: usize, first: u16, count: u16) -> Args {
        Args {
            start: base + first as usize,
            count: count as usize,
            moved: true,
        }
    }

    #[inline]
    fn range(self) -> std::ops::Range<usize> {
        self.start..self.start + self.count
    }
}

/// A call to a compiled function.
pub(super) struct Call {
    pub chunk: Rc<Chunk>,
    pub module: Rc<Instance>,
    pub env: Option<Rc<Env>>,
    pub ic_id: usize,
    /// The caller's register the result goes to.
    pub dst: u16,
    /// Where its registers start, past its arguments.
    pub base: usize,
    pub args: Args,
    pub this_val: Option<Value>,
}

/// What the calls of constructors, methods and named function expressions have besides.
#[derive(Default)]
pub(super) struct More {
    /// A constructor's new object: the result, unless the body returns an object.
    pub ctor_this: Option<Value>,
    /// The class that defines the method.
    pub home: Option<Rc<crate::value::Class>>,
    /// The function itself, for one that has a name of its own.
    pub self_val: Option<Value>,
}

impl Call {
    /// Push the frame of a function whose frame is registers only (`Chunk::fast_frame`), with its
    /// parameters bound. Arguments past them stay where they are, as its `...rest` window.
    #[inline(always)]
    pub(super) fn enter(self, stack: &mut Vec<Value>, frames: &mut Vec<VmFrame>) {
        room_for(stack, self.base + self.chunk.num_regs as usize);
        let params = self.chunk.param_slots.len();
        let given = self.args.count.min(params);
        let (below, regs) = stack.split_at_mut(self.base);
        let args = &mut below[self.args.range()];
        for (reg, arg) in regs.iter_mut().zip(&mut args[..given]) {
            set_reg(reg, if self.args.moved { take_reg(arg) } else { clone_val(arg) });
        }
        let (rest_start, rest_len) = if self.chunk.virtual_rest {
            ((self.args.start + params) as u32, (self.args.count - given) as u32)
        } else {
            if self.args.moved {
                args[given..].iter_mut().for_each(|arg| set_reg(arg, Value::Undef));
            }
            (0, 0)
        };
        if let Some(LocalSlot::Reg(r)) = self.chunk.this_slot {
            set_reg(&mut regs[r as usize], self.this_val.unwrap_or(Value::Undef));
        }
        frames.push(VmFrame {
            chunk: self.chunk,
            module: self.module,
            env: self.env,
            pc: 0,
            base: self.base,
            ic_id: self.ic_id,
            rest_start,
            rest_len,
            dst: self.dst,
            extra: None,
        });
    }
}

/// Make the register stack at least `n` registers long.
#[inline(always)]
fn room_for(stack: &mut Vec<Value>, n: usize) {
    #[inline(never)]
    fn grow(stack: &mut Vec<Value>, n: usize) {
        stack.resize(n, Value::Undef);
    }
    if stack.len() < n {
        grow(stack, n);
    }
}

/// The compiled function a value stands for.
struct Target {
    chunk: Rc<Chunk>,
    module: Rc<Instance>,
    env: Option<Rc<Env>>,
    /// The `this` of a bound function, in place of the call's receiver.
    bound_this: Option<Value>,
    more: Option<More>,
}

impl Target {
    /// `None` for what has no frame here: a built-in, a class, an `async` function, a bound
    /// function with arguments of its own.
    fn of(callee: &Value) -> RResult<Option<Target>> {
        let (function, bound_this, home) = match callee {
            Value::Bound(b) if b.2.is_empty() => (&b.0, Some(&b.1), None),
            Value::Method(m) => (&m.function, None, Some(&m.home)),
            function => (function, None, None),
        };
        let (chunk, module, env, named) = match function {
            Value::Func(f) if !f.is_async && home.is_none() => {
                (f.reg.get_or_init(|| compile_func(f)), &f.module, None, false)
            }
            Value::Lambda(l, env) if !l.is_async => (
                l.reg.get_or_init(|| compile_lambda(l)),
                &env.module,
                Some(env),
                l.self_name.is_some(),
            ),
            _ => return Ok(None),
        };
        let chunk = chunk.clone()?;
        // (A frame that is registers only has no place for these.)
        let more = (!chunk.fast_frame && (named || home.is_some())).then(|| More {
            ctor_this: None,
            home: home.cloned(),
            self_val: named.then(|| function.clone()),
        });
        Ok(Some(Target {
            chunk,
            module: module.clone(),
            env: env.cloned(),
            bound_this: bound_this.cloned(),
            more,
        }))
    }
}

/// What a run that starts inside another gives back when it ends.
pub(super) struct Outer {
    top: usize,
    scope: Rc<Instance>,
    line: u32,
    depth: usize,
}

/// A function that a built-in calls, once per item or more, in one run ([`Interp::calling`]).
pub(crate) struct Callback<'f> {
    function: &'f Value,
    this: Value,
    compiled: Option<Target>,
    ic_id: usize,
    modes: Modes,
    /// Each call has the same frame, of registers only: it is made for the first one, and entered
    /// again for the next.
    one_frame: bool,
    frames: Vec<VmFrame>,
    /// What runs around the calls.
    outer: Outer,
}

impl Callback<'_> {
    /// Whether the function can see its argument `i`.
    #[inline]
    pub(crate) fn sees(&self, i: usize) -> bool {
        !self.one_frame || self.compiled.as_ref().is_some_and(|f| i < f.chunk.param_slots.len())
    }
}

/// The most entries that a list in the pool keeps room for: what a deep recursion or a large function
/// needed is given back.
const KEPT_ROOM: usize = 64;

/// Frames of finished runs, and what frames had besides registers, for the next ones.
#[derive(Default)]
pub(crate) struct VmFramePool {
    frames: Vec<Vec<VmFrame>>,
    /// (The boxes are what a frame holds, so they are kept too.)
    #[allow(clippy::vec_box)]
    extras: Vec<Box<FrameExtra>>,
}

impl Clone for VmFramePool {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl VmFramePool {
    #[inline]
    pub(super) fn take(&mut self) -> Vec<VmFrame> {
        self.frames.pop().unwrap_or_else(|| Vec::with_capacity(8))
    }
    #[inline]
    pub(super) fn put(&mut self, mut frames: Vec<VmFrame>) {
        frames.clear();
        if self.frames.len() < 8 && frames.capacity() <= KEPT_ROOM {
            self.frames.push(frames);
        }
    }

    /// What a frame of `chunk` has besides registers, if it has anything.
    fn extra(&mut self, chunk: &Chunk) -> Option<Box<FrameExtra>> {
        if chunk.num_cells == 0 && chunk.num_iters == 0 && chunk.num_frags == 0 && chunk.num_elems == 0 {
            return None;
        }
        let mut extra = self.extras.pop().unwrap_or_default();
        extra.cells.resize_with(chunk.num_cells as usize, || None);
        extra.iters.resize_with(chunk.num_iters as usize, || None);
        extra.frags.resize_with(chunk.num_frags as usize, || None);
        extra.elems.resize_with(chunk.num_elems as usize, || None);
        Some(extra)
    }

    /// Keep the room of what a finished frame had.
    fn put_extra(&mut self, mut extra: Box<FrameExtra>) {
        extra.cells.clear();
        extra.iters.clear();
        extra.frags.clear();
        extra.elems.clear();
        extra.ctor_this = None;
        extra.profile_start = None;
        let most = [
            extra.cells.capacity(),
            extra.iters.capacity(),
            extra.frags.capacity(),
            extra.elems.capacity(),
        ];
        if self.extras.len() < 16 && most.iter().all(|n| *n <= KEPT_ROOM) {
            self.extras.push(extra);
        }
    }
}

thread_local! {
    /// The registers and frames of finished runs, for the runs after them. (All of them are empty.)
    static ROOM: RefCell<Vec<(Vec<Value>, VmFramePool)>> = const { RefCell::new(Vec::new()) };
}

/// Registers and frames for a run, with the room that an earlier one needed.
pub(crate) fn room() -> (Vec<Value>, VmFramePool) {
    ROOM.with(|room| room.borrow_mut().pop()).unwrap_or_default()
}

/// The most registers kept for the next run (a deep recursion's are given back).
const KEPT_REGISTERS: usize = 1 << 14;

impl Drop for Interp<'_> {
    /// Leave the registers and frames, which hold nothing any more, for the next run.
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if self.reg_stack.capacity() > KEPT_REGISTERS {
            return;
        }
        // Whoever runs next must not find another run's value: registers that hold one are dropped.
        let is_clear = self.reg_stack.iter().all(|v| matches!(v, Value::Undef));
        debug_assert!(is_clear, "a finished run left a value in a register");
        if !is_clear {
            return;
        }
        let room = (
            std::mem::take(&mut self.reg_stack),
            std::mem::take(&mut self.vm_frame_pool),
        );
        // (There is no list any more when the thread is ending.)
        let _ = ROOM.try_with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() < 4 {
                pool.push(room);
            }
        });
    }
}

/// The built-in method a value has under a name, for a value whose properties are all built in.
#[inline]
pub(super) fn built_in(value: &Value, name: Option<&'static MethodName>) -> Option<Method> {
    match value {
        Value::Undef | Value::None | Value::Map(_) | Value::Class(_) | Value::Native(_) | Value::Token(..) => None,
        value => name?.of(value),
    }
}

impl Interp<'_> {
    /// Count a call: its fuel, and its depth.
    #[inline]
    pub(crate) fn enter_call(&mut self) -> RResult<()> {
        self.spend()?;
        if self.depth >= MAX_DEPTH {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
        self.depth += 1;
        Ok(())
    }

    /// Where the call sites of `chunk` keep what they find, in a frame of `module`.
    #[inline]
    pub(super) fn sites(&mut self, chunk: &Chunk, module: &Instance) -> usize {
        if self.initializing > 0 {
            return usize::MAX;
        }
        self.ic_store.place(chunk, module.id)
    }

    /// Put values on the register stack at `at`, above the registers in use, as a call's
    /// arguments.
    pub(super) fn lay_args(&mut self, at: usize, values: impl ExactSizeIterator<Item = Value>) -> Args {
        let mut args = Args {
            start: at,
            count: 0,
            moved: true,
        };
        self.lay_more(&mut args, values);
        args
    }

    /// Put more values after the arguments laid so far.
    pub(super) fn lay_more(&mut self, args: &mut Args, values: impl ExactSizeIterator<Item = Value>) {
        let at = args.start + args.count;
        args.count += values.len();
        room_for(&mut self.reg_stack, args.start + args.count);
        for (reg, v) in self.reg_stack[at..].iter_mut().zip(values) {
            set_reg(reg, v);
        }
    }

    /// A call's arguments as a list, for what has no frame. A frame's own registers keep them too:
    /// an error looks there for the turn it is about.
    pub(super) fn take_args(&mut self, args: Args) -> Vec<Value> {
        let laid = args.start >= self.reg_top;
        let regs = &mut self.reg_stack[args.range()];
        if laid {
            regs.iter_mut().map(take_reg).collect()
        } else {
            regs.to_vec()
        }
    }

    /// Clear arguments that were laid for a call that is not made.
    pub(super) fn drop_args(&mut self, args: Args) {
        if args.start >= self.reg_top {
            for reg in &mut self.reg_stack[args.range()] {
                set_reg(reg, Value::Undef);
            }
        }
    }

    /// Push the frame of a call.
    pub(super) fn push_call(
        &mut self,
        frames: &mut Vec<VmFrame>,
        call: Call,
        more: Option<More>,
        profiling: bool,
    ) -> RResult<()> {
        if let Err(e) = self.enter_call() {
            self.drop_args(call.args);
            return Err(e);
        }
        if call.chunk.fast_frame && !profiling && more.is_none() {
            call.enter(&mut self.reg_stack, frames);
        } else {
            self.push_frame(frames, call, more.unwrap_or_default(), profiling);
        }
        Ok(())
    }

    /// Push a frame of any kind.
    #[inline(never)]
    fn push_frame(&mut self, frames: &mut Vec<VmFrame>, call: Call, more: More, profiling: bool) {
        let Call {
            chunk,
            module,
            env,
            ic_id,
            dst,
            base,
            args,
            this_val,
        } = call;
        let run = self.run;
        let mut extra = self.vm_frame_pool.extra(&chunk);
        let stack = &mut self.reg_stack;
        room_for(stack, base + chunk.num_regs as usize);
        let params = chunk.param_slots.len();
        let arg = |stack: &mut Vec<Value>, i: usize| {
            let reg = &mut stack[args.start + i];
            if args.moved { take_reg(reg) } else { clone_val(reg) }
        };
        let mut bind = |stack: &mut Vec<Value>, slot: LocalSlot, v: Value| match slot {
            LocalSlot::Reg(r) => set_reg(&mut stack[base + r as usize], v),
            LocalSlot::Cell(c) => {
                let cells = &mut extra.as_mut().expect("a chunk with cells has them in its frame").cells;
                cells[c as usize] = Some(Rc::new(VarCell::new(run, v)));
            }
        };
        for (i, slot) in chunk.param_slots.iter().enumerate() {
            let v = if i < args.count { arg(stack, i) } else { Value::Undef };
            bind(stack, *slot, v);
        }
        let past = params.min(args.count)..args.count;
        let (mut rest_start, mut rest_len) = (0, 0);
        if chunk.virtual_rest {
            rest_start = (args.start + params) as u32;
            rest_len = past.len() as u32;
        } else if let Some(slot) = chunk.rest_param {
            let rest = Value::list(past.map(|i| arg(stack, i)).collect());
            bind(stack, slot, rest);
        } else if args.moved {
            past.for_each(|i| drop(arg(stack, i)));
        }
        if let Some(slot) = chunk.self_slot {
            bind(stack, slot, more.self_val.unwrap_or(Value::Undef));
        }
        if let Some(slot) = chunk.priv_slot {
            let context = env
                .as_ref()
                .and_then(|e| e.locals.iter().rev().find(|(n, _)| &**n == "\0private.context"))
                .map(|(_, cell)| cell.value.borrow().clone());
            let mut chain: Vec<Value> = match context {
                Some(Value::List(l)) => l.read().clone(),
                _ => Vec::new(),
            };
            if let Some(owner) = &more.home {
                chain.insert(0, Value::Class(owner.clone()));
            }
            bind(stack, slot, Value::list(chain));
        }
        if let Some(slot) = chunk.super_slot {
            bind(stack, slot, more.home.map_or(Value::Undef, Value::Class));
        }
        if let Some(slot) = chunk.this_slot {
            bind(stack, slot, this_val.unwrap_or(Value::Undef));
        }
        if more.ctor_this.is_some() {
            extra.get_or_insert_default().ctor_this = more.ctor_this;
        }
        if profiling && chunk.name.is_some() {
            crate::interp::profile_push_frame();
            extra.get_or_insert_default().profile_start = Some(std::time::Instant::now());
        }
        frames.push(VmFrame {
            chunk,
            module,
            env,
            pc: 0,
            base,
            ic_id,
            rest_start,
            rest_len,
            dst,
            extra,
        });
    }

    /// End a frame that has more than registers: the call's time, and what a constructor call
    /// gives when its body returned no object.
    #[inline(never)]
    pub(super) fn end_extra(&mut self, frame: &mut VmFrame, returned: &mut Value) {
        let Some(mut extra) = frame.extra.take() else { return };
        if let Some(this) = extra.ctor_this.take()
            && !matches!(returned, Value::Map(_) | Value::List(_) | Value::Coll(_))
        {
            *returned = this;
        }
        if let Some(started) = extra.profile_start
            && let Some(name) = &frame.chunk.name
        {
            crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
        }
        self.vm_frame_pool.put_extra(extra);
    }

    /// Call a value from the last frame, with a new frame for a compiled function. The result goes
    /// to the frame's register `dst`.
    #[inline(never)]
    pub(super) fn call_from(
        &mut self,
        frames: &mut Vec<VmFrame>,
        dst: u16,
        callee: Value,
        receiver: Option<Value>,
        args: Args,
        profiling: bool,
    ) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        let (base, top) = (frame.base, frame.top());
        if let Value::Native(native) = &callee {
            if native.owner.is_none()
                && let Some(native) = FastNative::from_name(native)
                && let Some(v) = fast_native(self.jinja.as_deref(), native, &self.reg_stack[args.range()])
            {
                self.drop_args(args);
                set_reg(&mut self.reg_stack[base + dst as usize], v);
                return Ok(());
            }
            return self.call_outside(frames, dst, &callee, receiver, args);
        }
        let target = match Target::of(&callee) {
            Ok(Some(target)) => target,
            Ok(None) => return self.call_outside(frames, dst, &callee, receiver, args),
            Err(e) => {
                self.drop_args(args);
                return Err(e);
            }
        };
        let call = Call {
            ic_id: self.sites(&target.chunk, &target.module),
            chunk: target.chunk,
            module: target.module,
            env: target.env,
            dst,
            base: top.max(args.start + args.count),
            args,
            this_val: target.bound_this.or(receiver),
        };
        self.push_call(frames, call, target.more, profiling)
    }

    /// The same with the arguments that a plan gathers, some of them spread.
    pub(super) fn call_spread(
        &mut self,
        frames: &mut Vec<VmFrame>,
        dst: u16,
        callee: Value,
        receiver: Option<Value>,
        plan: u16,
        profiling: bool,
    ) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        let is_built_in = |n: &Native| n.owner.is_some() || FastNative::from_name(n).is_none();
        if matches!(&callee, Value::Native(n) if is_built_in(n)) {
            // It takes a list, so its arguments need no registers.
            let plan = &frame.chunk.spreads[plan as usize];
            let args = self.spread_values(frame.base + plan.start as usize, &plan.flags)?;
            return self.call_listed(frame, dst, &callee, receiver, args);
        }
        let args = self.spread_args(frame, plan)?;
        self.call_from(frames, dst, callee, receiver, args, profiling)
    }

    /// Call what has no frame of its own here: a built-in, a class, an `async` function, a bound
    /// function with arguments.
    pub(super) fn call_outside(
        &mut self,
        frames: &[VmFrame],
        dst: u16,
        callee: &Value,
        receiver: Option<Value>,
        args: Args,
    ) -> RResult<()> {
        let args = self.take_args(args);
        self.call_listed(
            frames.last().expect("a call comes from a frame"),
            dst,
            callee,
            receiver,
            args,
        )
    }

    /// Call a value that has no frame of its own, with its arguments as a list.
    fn call_listed(
        &mut self,
        frame: &VmFrame,
        dst: u16,
        callee: &Value,
        receiver: Option<Value>,
        args: Vec<Value>,
    ) -> RResult<()> {
        self.sync_frame(frame);
        let v = match receiver {
            Some(recv) => self.call_with_receiver(callee, recv, args),
            None => self.call_value(callee, args),
        }?;
        set_reg(&mut self.reg_stack[frame.base + dst as usize], v);
        Ok(())
    }

    /// `obj.name(args)`. With `found`, that register holds what the lookup before the arguments
    /// found, or nothing for a built-in method of a value that has no properties of its own.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_method(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: &Chunk,
        dst: u16,
        found: Option<u16>,
        obj: u16,
        sym: u16,
        args: Args,
        modes: Modes,
    ) -> RResult<()> {
        let frame = frames.last().expect("a call comes from a frame");
        let (base, at) = (frame.base, frame.base + obj as usize);
        let callee = found.map(|r| take_reg(&mut self.reg_stack[base + r as usize]));
        if matches!(callee, None | Some(Value::Undef))
            && let Some(method) = built_in(&self.reg_stack[at], chunk.methods[sym as usize])
        {
            let v = self.call_built_in(frame, method, at, args)?;
            set_reg(&mut self.reg_stack[base + dst as usize], v);
            return Ok(());
        }
        let name = &chunk.syms[sym as usize];
        let callee = match callee {
            Some(callee) => callee,
            None => {
                let callee = match &self.reg_stack[at] {
                    Value::Native(n) if &**n == "Array" && &**name == "isArray" => {
                        let is = args.count > 0 && matches!(self.reg_stack[args.start], Value::List(_));
                        set_reg(&mut self.reg_stack[base + dst as usize], Value::Bool(is));
                        return Ok(());
                    }
                    Value::Map(m) if &**name == "call" && m.read().contains_key("__machine") => {
                        let role = m.read()["__machine"].clone();
                        self.sync_frame(frame);
                        let args = self.take_args(args);
                        let v = self.machine_call(role, args)?;
                        set_reg(&mut self.reg_stack[base + dst as usize], v);
                        return Ok(());
                    }
                    recv @ Value::Map(m) if m.ext().is_none() => {
                        if crate::observe::is_root(recv, modes.observed) {
                            crate::observe::field(recv, name);
                        }
                        m.read().get(name).cloned()
                    }
                    _ => None,
                };
                let callee = match callee {
                    Some(callee) => callee,
                    None => {
                        self.sync_frame(frame);
                        let recv = self.reg_stack[at].clone();
                        self.get_prop(&recv, name)?
                    }
                };
                if !callee.is_callable() {
                    return Err(crate::interp::not_a_function_msg(&self.reg_stack[at], name));
                }
                callee
            }
        };
        let recv = self.reg_stack[at].clone();
        self.call_from(frames, dst, callee, Some(recv), args, modes.profiling)
    }

    /// A built-in method of the value at `at` on the register stack.
    fn call_built_in(&mut self, frame: &VmFrame, method: Method, at: usize, args: Args) -> RResult<Value> {
        let direct = match method.owner {
            Prototype::Array => self.list_method_in_place(method.name, at, args.range()),
            Prototype::String => self.text_method_in_place(method.name, at, args.range()),
            Prototype::Function if method.name == "bind" && args.count <= 1 => {
                let this = self.reg_stack[args.range()].iter_mut().map(take_reg).next();
                let function = self.reg_stack[at].clone();
                Some(Value::Bound(Rc::new((
                    function,
                    this.unwrap_or(Value::Undef),
                    Vec::new(),
                ))))
            }
            _ => None,
        };
        if let Some(v) = direct {
            return Ok(v);
        }
        self.sync_frame(frame);
        let recv = self.reg_stack[at].clone();
        let args = self.take_args(args);
        deep(|| self.intrinsic_method(method.owner, &recv, method.name, args))
    }

    /// Start a run inside whatever runs now.
    pub(super) fn begin_run(&self) -> Outer {
        Outer {
            top: self.reg_top,
            scope: self.scope.clone(),
            line: self.line,
            depth: self.depth,
        }
    }

    /// End a run, or a call of a callback: what ran before it goes on.
    #[inline]
    pub(super) fn end_run(&mut self, outer: &Outer) {
        self.reg_top = outer.top;
        if !Rc::ptr_eq(&self.scope, &outer.scope) {
            self.scope = outer.scope.clone();
        }
        self.line = outer.line;
        self.depth = outer.depth;
    }

    /// Run the frames to the end of the first one, which stays in `frames` when it returns.
    fn run_frames(&mut self, frames: &mut Vec<VmFrame>, modes: Modes) -> RResult<Value> {
        match self.regvm_loop(frames, modes) {
            Ok(LoopExit::Done(v)) => Ok(v),
            Ok(LoopExit::Await { .. }) => unreachable!("only an activation suspends"),
            Err(mut e) => {
                self.unwind_frames(frames, &mut e);
                Err(e)
            }
        }
    }

    /// Push the first frame of a run.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_first(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: Rc<Chunk>,
        module: Rc<Instance>,
        args: Vec<Value>,
        env: Option<Rc<Env>>,
        this_val: Option<Value>,
        home: Option<Rc<crate::value::Class>>,
        self_val: Option<Value>,
        profiling: bool,
    ) -> RResult<()> {
        let args = self.lay_args(self.reg_top, args.into_iter());
        let more = (!chunk.fast_frame && (home.is_some() || self_val.is_some())).then_some(More {
            ctor_this: None,
            home,
            self_val,
        });
        let call = Call {
            ic_id: self.sites(&chunk, &module),
            chunk,
            module,
            env,
            dst: 0,
            base: args.start + args.count,
            args,
            this_val,
        };
        self.push_call(frames, call, more, profiling)
    }

    /// Run a compiled function on `args`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_regvm(
        &mut self,
        chunk: Rc<Chunk>,
        module: Rc<Instance>,
        args: Vec<Value>,
        env: Option<Rc<Env>>,
        this_val: Option<Value>,
        home: Option<Rc<crate::value::Class>>,
        self_val: Option<Value>,
    ) -> RResult<Value> {
        let outer = self.begin_run();
        let modes = Modes::now(false);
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
        let result = first.and_then(|()| self.run_frames(&mut frames, modes));
        self.vm_frame_pool.put(frames);
        self.end_run(&outer);
        result
    }

    /// Run `body`, which calls `function` any number of times ([`Interp::call_back`]).
    pub(crate) fn calling<T>(
        &mut self,
        function: &Value,
        this: Value,
        body: impl FnOnce(&mut Self, &mut Callback) -> RResult<T>,
    ) -> RResult<T> {
        // (A function that does not compile says so when it is called.)
        let compiled = Target::of(function).ok().flatten();
        let modes = Modes::now(false);
        let mut callback = Callback {
            function,
            this,
            ic_id: match &compiled {
                Some(target) => self.sites(&target.chunk, &target.module),
                None => usize::MAX,
            },
            modes,
            one_frame: compiled
                .as_ref()
                .is_some_and(|f| f.chunk.fast_frame && !f.chunk.virtual_rest && !modes.profiling),
            compiled,
            frames: self.vm_frame_pool.take(),
            outer: self.begin_run(),
        };
        let result = deep(|| body(self, &mut callback));
        self.vm_frame_pool.put(callback.frames);
        self.end_run(&callback.outer);
        result
    }

    /// Call the function a built-in was given.
    pub(crate) fn call_back<const N: usize>(&mut self, callback: &mut Callback, args: [Value; N]) -> RResult<Value> {
        let Some(target) = &callback.compiled else {
            return self.call_with_receiver(callback.function, callback.this.clone(), args.into());
        };
        let (chunk, frames, base) = (&target.chunk, &mut callback.frames, callback.outer.top);
        let this = || target.bound_this.as_ref().unwrap_or(&callback.this).clone();
        if callback.one_frame {
            self.enter_call()?;
            let end = base + chunk.num_regs as usize;
            room_for(&mut self.reg_stack, end);
            let regs = &mut self.reg_stack[base..end];
            // Arguments past the parameters are seen by nothing.
            for (reg, arg) in regs[..chunk.param_slots.len()].iter_mut().zip(args) {
                set_reg(reg, arg);
            }
            if let Some(LocalSlot::Reg(r)) = chunk.this_slot {
                set_reg(&mut regs[r as usize], this());
            }
            match frames.first_mut() {
                Some(frame) => frame.pc = 0,
                None => frames.push(VmFrame {
                    chunk: chunk.clone(),
                    module: target.module.clone(),
                    env: target.env.clone(),
                    pc: 0,
                    base,
                    ic_id: callback.ic_id,
                    rest_start: 0,
                    rest_len: 0,
                    dst: 0,
                    extra: None,
                }),
            }
        } else {
            frames.clear();
            let seen = if chunk.virtual_rest || chunk.rest_param.is_some() {
                N
            } else {
                N.min(chunk.param_slots.len())
            };
            let mut args = args.into_iter();
            let args = self.lay_args(base, args.by_ref().take(seen));
            let call = Call {
                chunk: chunk.clone(),
                module: target.module.clone(),
                env: target.env.clone(),
                ic_id: callback.ic_id,
                dst: 0,
                base: args.start + args.count,
                args,
                this_val: chunk.this_slot.map(|_| this()),
            };
            let more = target.more.as_ref().map(|more| More {
                ctor_this: None,
                home: more.home.clone(),
                self_val: more.self_val.clone(),
            });
            self.push_call(frames, call, more, callback.modes.profiling)?;
        }
        let result = self.run_frames(frames, callback.modes);
        self.end_run(&callback.outer);
        result
    }
}

/// Run what may start another run of the loop, on a new part of the native stack when little of
/// this one is left.
#[inline]
fn deep<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, run)
}
