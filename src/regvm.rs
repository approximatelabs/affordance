//! Register bytecode compiler and iterative VM for synchronous TSX functions and lambdas.
//!
//! Compiles synchronous functions/lambdas into compact register instructions with O(1) lexical
//! local slots (plain registers for non-captured locals, `VarCell` slots for closure-captured
//! locals), inline IIFE lowering, reusable contiguous register windows, and iterative VM-to-VM
//! calls without Rust stack recursion or per-call `Vec<Value>` allocations.
//!
//! Functions that use `async`/`await`, `try`/`catch`/`finally`, JSX markup, `class`, `switch`,
//! labeled statements, `this`/`super`, or props destructuring return `None` from `compile_*` and
//! continue using the general suspension-capable VM (`bytecode.rs` + `vm.rs`). Both VMs
//! interoperate seamlessly in either call direction.

use crate::ast::*;
use crate::interp::{Interp, RResult};
use crate::value::{Env, Map, Value, VarCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Where a lexical local variable lives inside a VM frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalSlot {
    /// Non-captured local: lives directly in `reg_stack[base + reg]`.
    Reg(u16),
    /// Closure-captured local: lives in `frame.cells[cell]`.
    Cell(u16),
}

/// Compact register instruction executed by `Interp::run_regvm`.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RegOp {
    // ---- Loads & moves ----
    LoadConst(u16, u16),
    LoadFreshRegex(u16, u16),
    LoadInt(u16, i32),
    LoadBool(u16, bool),
    LoadUndef(u16),
    LoadNull(u16),
    LoadTdz(u16),
    Move(u16, u16),
    CheckTdz(u16, u16),
    LoadCell(u16, u16, u16),
    StoreCell(u16, u16, u16),
    InitCell(u16, u16),
    InitCellTdz(u16),
    ForkCell(u16),
    LoadGlobal(u16, u16),
    LoadModProp(u16, u16, u16, u16),
    StoreGlobal(u16, u16),
    TypeOfGlobal(u16, u16),

    // ---- Arithmetic, comparisons & unary ----
    Add(u16, u16, u16),
    Sub(u16, u16, u16),
    Mul(u16, u16, u16),
    Div(u16, u16, u16),
    Mod(u16, u16, u16),
    StrictEq(u16, u16, u16),
    StrictNe(u16, u16, u16),
    Lt(u16, u16, u16),
    Le(u16, u16, u16),
    Gt(u16, u16, u16),
    Ge(u16, u16, u16),
    InstanceOf(u16, u16, u16),
    In(u16, u16, u16),
    Bin(u16, BinOp, u16, u16),
    Not(u16, u16),
    Neg(u16, u16),
    Truthy(u16, u16),
    TypeOf(u16, u16),
    ToString(u16, u16),
    Unary(u16, UnaryOp, u16),
    IncReg(u16, u16, i8, bool),

    // ---- Properties, indexing & literals ----
    GetAttr(u16, u16, u16),
    GetAttrTokCheck(u16, u16, u16),
    SetAttr(u16, u16, u16),
    GetIndex(u16, u16, u16),
    SetIndex(u16, u16, u16),
    OptCheck(u16, u32),
    MakeList(u16, u16, u16),
    MakeListSpread(u16, u16),
    MakeMap(u16, u16, u16),
    MakeMapSpread(u16, u16),
    Template(u16, u16, u16),
    MakeClosure(u16, u16, u16),

    // ---- Calls & mutations ----
    Call(u16, u16, u16, u16),
    CallGlobal(u16, u16, u16, u16),
    CallGlobalSpread(u16, u16, u16),
    CallModMethod(u16, u16, u16, u16, u16),
    CallMethod(u16, u16, u16, u16, u16),
    CallWithRecv(u16, u16, u16, u16, u16),
    CallSpread(u16, u16, u16),
    CallMethodSpread(u16, u16, u16, u16),
    CallWithRecvSpread(u16, u16, u16, u16),
    OptCall(u16, u16, u16, u16, u32),
    OptCallMethod(u16, u16, u16, u16, u16, u32),
    New(u16, u16, u16, u16),
    NewSpread(u16, u16, u16),
    ListPushReg(u16, u16, u16, u16),
    ListPushCell(u16, u16, u16, u16),
    MutateVal(u16, u16, u16, u16, u16),
    MutateValSpread(u16, u16, u16, u16),

    // ---- Iteration & destructuring ----
    Keys(u16, u16),
    IterInit(u16, u16),
    IterNext(u16, u16, u32),
    IterEnd(u16),
    ToArray(u16, u16),
    SpreadSnap(u16, u16),
    SliceFrom(u16, u16, u16),
    ObjectRest(u16, u16, u16, u16),
    RequireObj(u16),

    // ---- Control flow ----
    Jump(u32),
    JumpBack(u32),
    JumpIfFalsy(u16, u32),
    JumpIfTruthy(u16, u32),
    JumpIfPresent(u16, u32),
    JumpIfNotUndef(u16, u32),
    Return(u16),
    Throw(u16),
    Line(u32),
}

#[derive(Debug)]
pub(crate) struct CaptureSpec {
    pub slots: Vec<(Sym, LocalSlot)>,
    pub outer_names: Vec<Sym>,
}

#[derive(Debug)]
pub(crate) struct SpreadPlan {
    pub start: u16,
    pub flags: Vec<bool>,
}

#[derive(Debug)]
pub(crate) struct MapSpreadPlan {
    pub start: u16,
    /// True = spread entry (1 register), false = key+value pair (2 registers).
    pub is_spread: Vec<bool>,
}

/// Compiled register bytecode for one synchronous function or lambda.
#[derive(Debug)]
pub(crate) struct Chunk {
    pub ops: Vec<RegOp>,
    pub consts: Vec<Value>,
    pub syms: Vec<Sym>,
    pub lambdas: Vec<Rc<Lambda>>,
    pub captures: Vec<CaptureSpec>,
    pub spreads: Vec<SpreadPlan>,
    pub map_spreads: Vec<MapSpreadPlan>,
    pub param_slots: Vec<LocalSlot>,
    pub rest_param: Option<LocalSlot>,
    pub this_slot: Option<LocalSlot>,
    pub num_regs: u16,
    pub num_cells: u16,
    pub num_iters: u16,
    /// True when every parameter is a plain non-captured register with no defaults and no `...rest`.
    pub simple_params: bool,
    pub name: Option<Sym>,
    pub file: Option<Sym>,
    pub start_line: u32,
}

// ============================================================================
// Eligibility & capture analysis
// ============================================================================

fn collect_captures_stmts(stmts: &[Stmt], out: &mut HashSet<Sym>) -> bool {
    for s in stmts {
        if !collect_captures_stmt(s, out) {
            return false;
        }
    }
    true
}

fn collect_captures_stmt(stmt: &Stmt, out: &mut HashSet<Sym>) -> bool {
    match stmt {
        Stmt::Let(_, e) | Stmt::Init(_, e) | Stmt::Return(e) | Stmt::Expr(e) | Stmt::Throw(e) => {
            collect_captures_expr(e, out)
        }
        Stmt::Assign(t, e) => collect_captures_target(t, out) && collect_captures_expr(e, out),
        Stmt::LetPattern(p, e, _) => collect_captures_pattern(p, out) && collect_captures_expr(e, out),
        Stmt::If(arms, els) => {
            arms.iter()
                .all(|(c, b)| collect_captures_expr(c, out) && collect_captures_stmts(b, out))
                && els.as_ref().is_none_or(|b| collect_captures_stmts(b, out))
        }
        Stmt::For(p, iter, body) => {
            collect_captures_pattern(p, out) && collect_captures_expr(iter, out) && collect_captures_stmts(body, out)
        }
        Stmt::While(c, body) | Stmt::DoWhile(body, c) => {
            collect_captures_expr(c, out) && collect_captures_stmts(body, out)
        }
        Stmt::ForC(init, cond, upd, body) => {
            collect_captures_stmts(init, out)
                && collect_captures_expr(cond, out)
                && collect_captures_stmts(upd, out)
                && collect_captures_stmts(body, out)
        }
        Stmt::Block(b) => collect_captures_stmts(b, out),
        Stmt::Declare(_) | Stmt::Line(_) => true,
        Stmt::Break(None) | Stmt::Continue(None) => true,
        // Rare statements fall back to `bytecode.rs` / `vm.rs`.
        Stmt::Break(Some(_))
        | Stmt::Continue(Some(_))
        | Stmt::Labeled(..)
        | Stmt::Switch(..)
        | Stmt::Try(..)
        | Stmt::AssignPattern(..) => false,
    }
}

fn collect_captures_pattern(p: &Pattern, out: &mut HashSet<Sym>) -> bool {
    match p {
        Pattern::Name(_) => true,
        Pattern::Array(items, rest) => {
            items.iter().flatten().all(|(p, d)| {
                collect_captures_pattern(p, out) && d.as_ref().is_none_or(|e| collect_captures_expr(e, out))
            }) && rest.as_ref().is_none_or(|r| collect_captures_pattern(r, out))
        }
        Pattern::Object(items, _) => items.iter().all(|(k, p, d)| {
            collect_captures_expr(k, out)
                && collect_captures_pattern(p, out)
                && d.as_ref().is_none_or(|e| collect_captures_expr(e, out))
        }),
    }
}

fn collect_captures_target(t: &Target, out: &mut HashSet<Sym>) -> bool {
    match t {
        Target::Var(_) => true,
        Target::Attr(b, _) => collect_captures_target(b, out),
        Target::Index(b, i) => collect_captures_target(b, out) && collect_captures_expr(i, out),
        Target::Expr(e) => collect_captures_expr(e, out),
        Target::Private(..) | Target::Temp(_) => false,
    }
}

fn collect_captures_expr(expr: &Expr, out: &mut HashSet<Sym>) -> bool {
    match expr {
        Expr::Lit(_) | Expr::Var(_) => true,
        Expr::List(xs) => xs.iter().all(|e| collect_captures_expr(e, out)),
        Expr::Map(ps) => ps
            .iter()
            .all(|(k, v)| collect_captures_expr(k, out) && collect_captures_expr(v, out)),
        Expr::Attr(b, _)
        | Expr::OptAttr(b, _)
        | Expr::Neg(b)
        | Expr::Not(b)
        | Expr::Truthy(b)
        | Expr::ToString(b)
        | Expr::Keys(b)
        | Expr::Typeof(b)
        | Expr::Spread(b)
        | Expr::Chain(b)
        | Expr::Unary(_, b) => collect_captures_expr(b, out),
        Expr::Index(a, b)
        | Expr::OptIndex(a, b)
        | Expr::Bin(_, a, b)
        | Expr::And(a, b)
        | Expr::Or(a, b)
        | Expr::Nullish(a, b)
        | Expr::Comma(a, b) => collect_captures_expr(a, out) && collect_captures_expr(b, out),
        Expr::Cond(c, a, b) => {
            collect_captures_expr(c, out) && collect_captures_expr(a, out) && collect_captures_expr(b, out)
        }
        Expr::Call(name, args) => {
            // Skip `regvm` if the function calls hooks/platform-special builtins that expect
            // `self.scopes` or AST-level `memoScan` call-site identity.
            if matches!(
                &**name,
                "super" | "memoScan" | "useState" | "useRef" | "useEffect" | "useEvent"
            ) {
                return false;
            }
            args.iter().all(|a| collect_captures_expr(a, out))
        }
        Expr::New(_, args) => args.iter().all(|a| collect_captures_expr(a, out)),
        Expr::Method(b, name, args) | Expr::OptMethod(b, name, args) => {
            // `harness.*`, `super.*`, and `Array(n).fill` keep exact behavior in the AST evaluator.
            if matches!(b.as_ref(), Expr::Var(v) if matches!(&**v, "harness" | "super"))
                || matches!(b.as_ref(), Expr::Attr(h, _) if matches!(h.as_ref(), Expr::Var(v) if &**v == "harness"))
                || (&**name == "fill" && matches!(b.as_ref(), Expr::Call(_, a) | Expr::New(_, a) if a.len() == 1))
            {
                return false;
            }
            collect_captures_expr(b, out) && args.iter().all(|a| collect_captures_expr(a, out))
        }
        Expr::Apply(b, args) | Expr::OptApply(b, args) => {
            // Check inlineable 1-param IIFE: `((v) => expr)(arg)` does not capture `v` externally!
            if let Expr::Apply(..) = expr
                && let Some((param, body)) = inlineable_iife(b, args)
            {
                let mut inner = HashSet::new();
                if !collect_captures_expr(body, &mut inner) {
                    return false;
                }
                inner.remove(param);
                out.extend(inner);
                return collect_captures_expr(&args[0], out);
            }
            collect_captures_expr(b, out) && args.iter().all(|a| collect_captures_expr(a, out))
        }
        Expr::Lambda(l) => {
            for c in &l.captures {
                out.insert(c.clone());
            }
            true
        }
        Expr::Template { tagged, parts } => {
            if *tagged {
                return false;
            }
            parts.iter().all(|p| match p {
                TplPart::Lit(..) => true,
                TplPart::Expr(e) => collect_captures_expr(e, out),
            })
        }
        Expr::Assign(t, _, e) => collect_captures_target(t, out) && collect_captures_expr(e, out),
        Expr::Update(t, _, _) => collect_captures_target(t, out),
        Expr::Mutate(t, _, args) => {
            collect_captures_target(t, out) && args.iter().all(|a| collect_captures_expr(a, out))
        }
        Expr::Temp(_)
        | Expr::Await(_)
        | Expr::Markup(_)
        | Expr::Class(_)
        | Expr::Private(..)
        | Expr::PrivateMethod(..) => false,
    }
}

/// True when `e` cannot mutate any object property or binding when evaluated.
fn is_pure_arg(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) => true,
        Expr::Not(a) | Expr::Neg(a) | Expr::Truthy(a) | Expr::Unary(_, a) | Expr::Typeof(a) | Expr::Spread(a) => {
            is_pure_arg(a)
        }
        Expr::Bin(_, a, b) | Expr::And(a, b) | Expr::Or(a, b) | Expr::Nullish(a, b) => is_pure_arg(a) && is_pure_arg(b),
        Expr::Cond(c, a, b) => is_pure_arg(c) && is_pure_arg(a) && is_pure_arg(b),
        Expr::List(xs) => xs.iter().all(is_pure_arg),
        _ => false,
    }
}

/// Detect `((v) => body)(arg)` (emitted by `jinja2tsx.py` for every Python `and`/`or`):
/// a single plain positional parameter, expression body, non-async, no `this`/`super`/`self_name`.
fn inlineable_iife<'a>(callee: &'a Expr, args: &[Expr]) -> Option<(&'a Sym, &'a Expr)> {
    if args.len() != 1 || matches!(args[0], Expr::Spread(_)) {
        return None;
    }
    let Expr::Lambda(l) = callee else { return None };
    if l.is_async
        || l.props.is_some()
        || l.uses_this
        || l.uses_super
        || l.self_name.is_some()
        || l.params.len() != 1
        || l.params[0].rest
        || l.params[0].default.is_some()
    {
        return None;
    }
    let LambdaBody::Expr(body) = &l.body else { return None };
    Some((&l.params[0].name, body))
}

// ============================================================================
// Register bytecode compiler
// ============================================================================

struct LoopCtx {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

struct ScopeBinding {
    name: Sym,
    slot: LocalSlot,
    tdz: bool,
}

struct Compiler {
    ops: Vec<RegOp>,
    consts: Vec<Value>,
    syms: Vec<Sym>,
    sym_map: HashMap<Sym, u16>,
    lambdas: Vec<Rc<Lambda>>,
    captures: Vec<CaptureSpec>,
    spreads: Vec<SpreadPlan>,
    map_spreads: Vec<MapSpreadPlan>,

    captured_names: HashSet<Sym>,
    scopes: Vec<Vec<ScopeBinding>>,
    next_reg: u16,
    max_reg: u16,
    next_cell: u16,
    next_iter: u16,
    loops: Vec<LoopCtx>,
    opt_chains: Vec<Vec<usize>>,
    failed: bool,
}

impl Compiler {
    fn new(captured_names: HashSet<Sym>) -> Self {
        Self {
            ops: Vec::new(),
            consts: Vec::new(),
            syms: Vec::new(),
            sym_map: HashMap::new(),
            lambdas: Vec::new(),
            captures: Vec::new(),
            spreads: Vec::new(),
            map_spreads: Vec::new(),
            captured_names,
            scopes: vec![Vec::new()],
            next_reg: 0,
            max_reg: 0,
            next_cell: 0,
            next_iter: 0,
            loops: Vec::new(),
            opt_chains: Vec::new(),
            failed: false,
        }
    }

    fn alloc_reg(&mut self) -> u16 {
        let r = self.next_reg;
        if r == u16::MAX - 2 {
            self.failed = true;
            return 0;
        }
        self.next_reg += 1;
        if self.next_reg > self.max_reg {
            self.max_reg = self.next_reg;
        }
        r
    }

    fn alloc_regs(&mut self, n: u16) -> u16 {
        let base = self.next_reg;
        if (base as u32) + (n as u32) >= (u16::MAX - 2) as u32 {
            self.failed = true;
            return 0;
        }
        self.next_reg += n;
        if self.next_reg > self.max_reg {
            self.max_reg = self.next_reg;
        }
        base
    }

    fn sym(&mut self, s: &Sym) -> u16 {
        if let Some(&id) = self.sym_map.get(s) {
            return id;
        }
        if self.syms.len() >= u16::MAX as usize {
            self.failed = true;
            return 0;
        }
        let id = self.syms.len() as u16;
        self.syms.push(s.clone());
        self.sym_map.insert(s.clone(), id);
        id
    }

    fn add_const(&mut self, v: Value) -> u16 {
        if self.consts.len() >= u16::MAX as usize {
            self.failed = true;
            return 0;
        }
        let id = self.consts.len() as u16;
        self.consts.push(v);
        id
    }

    fn alloc_slot(&mut self, name: &Sym) -> LocalSlot {
        if self.captured_names.contains(name) {
            let c = self.next_cell;
            if c == u16::MAX - 1 {
                self.failed = true;
                return LocalSlot::Cell(0);
            }
            self.next_cell += 1;
            LocalSlot::Cell(c)
        } else {
            LocalSlot::Reg(self.alloc_reg())
        }
    }

    fn declare_local(&mut self, name: &Sym, tdz: bool) -> LocalSlot {
        let slot = self.alloc_slot(name);
        self.scopes.last_mut().unwrap().push(ScopeBinding {
            name: name.clone(),
            slot,
            tdz,
        });
        slot
    }

    fn lookup_local(&self, name: &Sym) -> Option<(LocalSlot, bool)> {
        for scope in self.scopes.iter().rev() {
            for b in scope.iter().rev() {
                if &b.name == name {
                    return Some((b.slot, b.tdz));
                }
            }
        }
        None
    }

    fn mark_initialized(&mut self, name: &Sym) -> Option<LocalSlot> {
        for scope in self.scopes.iter_mut().rev() {
            for b in scope.iter_mut().rev() {
                if &b.name == name {
                    b.tdz = false;
                    return Some(b.slot);
                }
            }
        }
        None
    }

    fn patch_jump(&mut self, at: usize, target: usize) {
        let t = target as u32;
        match &mut self.ops[at] {
            RegOp::Jump(p)
            | RegOp::JumpBack(p)
            | RegOp::JumpIfFalsy(_, p)
            | RegOp::JumpIfTruthy(_, p)
            | RegOp::JumpIfPresent(_, p)
            | RegOp::JumpIfNotUndef(_, p)
            | RegOp::OptCheck(_, p)
            | RegOp::OptCall(_, _, _, _, p)
            | RegOp::OptCallMethod(_, _, _, _, _, p)
            | RegOp::IterNext(_, _, p) => *p = t,
            _ => unreachable!("invalid patch target"),
        }
    }

    fn emit_block(&mut self, stmts: &[Stmt]) {
        let saved_reg = self.next_reg;
        self.scopes.push(Vec::new());
        for s in stmts {
            self.emit_stmt(s);
            if self.failed {
                return;
            }
        }
        self.scopes.pop();
        self.next_reg = saved_reg;
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Line(n) => self.ops.push(RegOp::Line(*n)),
            Stmt::Declare(names) => {
                for n in names {
                    let slot = self.declare_local(n, true);
                    match slot {
                        LocalSlot::Reg(r) => self.ops.push(RegOp::LoadTdz(r)),
                        LocalSlot::Cell(c) => self.ops.push(RegOp::InitCellTdz(c)),
                    }
                }
            }
            Stmt::Let(name, expr) => {
                let saved = self.next_reg;
                let tmp = self.alloc_reg();
                self.emit_expr(expr, tmp);
                self.next_reg = saved;
                let slot = self.declare_local(name, false);
                match slot {
                    LocalSlot::Reg(r) => {
                        if r != tmp {
                            self.ops.push(RegOp::Move(r, tmp));
                        }
                    }
                    LocalSlot::Cell(c) => self.ops.push(RegOp::InitCell(c, tmp)),
                }
            }
            Stmt::Init(name, expr) => {
                let saved = self.next_reg;
                let Some(slot) = self.mark_initialized(name) else {
                    self.failed = true;
                    return;
                };
                match slot {
                    LocalSlot::Reg(r) => self.emit_expr(expr, r),
                    LocalSlot::Cell(c) => {
                        let tmp = self.alloc_reg();
                        self.emit_expr(expr, tmp);
                        self.ops.push(RegOp::InitCell(c, tmp));
                    }
                }
                self.next_reg = saved;
            }
            Stmt::LetPattern(pat, expr, init) => {
                let saved = self.next_reg;
                let val = self.alloc_reg();
                self.emit_expr(expr, val);
                self.emit_pattern(pat, val, *init);
                // Keep newly declared local registers allocated, only reclaim temporaries if none were declared.
                if *init {
                    self.next_reg = saved;
                }
            }
            Stmt::Assign(target, expr) => {
                let saved = self.next_reg;
                self.emit_assign(target, AssignOp::Set, expr, None);
                self.next_reg = saved;
            }
            Stmt::Expr(expr) => {
                let saved = self.next_reg;
                let dst = self.alloc_reg();
                self.emit_expr(expr, dst);
                self.next_reg = saved;
            }
            Stmt::Return(expr) => {
                let saved = self.next_reg;
                let dst = self.alloc_reg();
                self.emit_expr(expr, dst);
                self.ops.push(RegOp::Return(dst));
                self.next_reg = saved;
            }
            Stmt::Throw(expr) => {
                let saved = self.next_reg;
                let dst = self.alloc_reg();
                self.emit_expr(expr, dst);
                self.ops.push(RegOp::Throw(dst));
                self.next_reg = saved;
            }
            Stmt::Block(body) => self.emit_block(body),
            Stmt::If(arms, els) => {
                let mut ends = Vec::with_capacity(arms.len());
                for (cond, body) in arms {
                    let saved = self.next_reg;
                    let c = self.alloc_reg();
                    self.emit_expr(cond, c);
                    let skip = self.ops.len();
                    self.ops.push(RegOp::JumpIfFalsy(c, 0));
                    self.next_reg = saved;
                    self.emit_block(body);
                    ends.push(self.ops.len());
                    self.ops.push(RegOp::Jump(0));
                    let next_pc = self.ops.len();
                    self.patch_jump(skip, next_pc);
                }
                if let Some(body) = els {
                    self.emit_block(body);
                }
                let end_pc = self.ops.len();
                for j in ends {
                    self.patch_jump(j, end_pc);
                }
            }
            Stmt::While(cond, body) => {
                let start_pc = self.ops.len();
                let saved = self.next_reg;
                let c = self.alloc_reg();
                self.emit_expr(cond, c);
                let exit_j = self.ops.len();
                self.ops.push(RegOp::JumpIfFalsy(c, 0));
                self.next_reg = saved;
                self.loops.push(LoopCtx {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.emit_block(body);
                let ctx = self.loops.pop().unwrap();
                for cont in ctx.continues {
                    self.patch_jump(cont, start_pc);
                }
                self.ops.push(RegOp::JumpBack(start_pc as u32));
                let end_pc = self.ops.len();
                self.patch_jump(exit_j, end_pc);
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
            }
            Stmt::DoWhile(body, cond) => {
                let start_pc = self.ops.len();
                self.loops.push(LoopCtx {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.emit_block(body);
                let ctx = self.loops.pop().unwrap();
                let cond_pc = self.ops.len();
                for cont in ctx.continues {
                    self.patch_jump(cont, cond_pc);
                }
                let saved = self.next_reg;
                let c = self.alloc_reg();
                self.emit_expr(cond, c);
                let exit_j = self.ops.len();
                self.ops.push(RegOp::JumpIfFalsy(c, 0));
                self.next_reg = saved;
                self.ops.push(RegOp::JumpBack(start_pc as u32));
                let end_pc = self.ops.len();
                self.patch_jump(exit_j, end_pc);
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
            }
            Stmt::ForC(init, cond, update, body) => {
                let saved_scope_reg = self.next_reg;
                self.scopes.push(Vec::new());
                let mut loop_cells = Vec::new();
                for s in init {
                    self.emit_stmt(s);
                    if let Stmt::Let(n, _) = s
                        && let Some((LocalSlot::Cell(c), _)) = self.lookup_local(n)
                    {
                        loop_cells.push(c);
                    }
                }
                let cond_pc = self.ops.len();
                let saved_c = self.next_reg;
                let c = self.alloc_reg();
                self.emit_expr(cond, c);
                let exit_j = self.ops.len();
                self.ops.push(RegOp::JumpIfFalsy(c, 0));
                self.next_reg = saved_c;
                self.loops.push(LoopCtx {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.emit_block(body);
                let ctx = self.loops.pop().unwrap();
                let upd_pc = self.ops.len();
                for cont in ctx.continues {
                    self.patch_jump(cont, upd_pc);
                }
                for &cell in &loop_cells {
                    self.ops.push(RegOp::ForkCell(cell));
                }
                for s in update {
                    self.emit_stmt(s);
                }
                self.ops.push(RegOp::JumpBack(cond_pc as u32));
                let end_pc = self.ops.len();
                self.patch_jump(exit_j, end_pc);
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
                self.scopes.pop();
                self.next_reg = saved_scope_reg;
            }
            Stmt::For(pat, iterable, body) => {
                let saved_scope_reg = self.next_reg;
                let src = self.alloc_reg();
                self.emit_expr(iterable, src);
                let iter_slot = self.next_iter;
                if iter_slot == u16::MAX - 1 {
                    self.failed = true;
                    return;
                }
                self.next_iter += 1;
                self.ops.push(RegOp::IterInit(iter_slot, src));
                let val_reg = src; // reuse `src` register for each yielded item
                let loop_pc = self.ops.len();
                let next_idx = self.ops.len();
                self.ops.push(RegOp::IterNext(iter_slot, val_reg, 0));
                self.scopes.push(Vec::new());
                self.emit_pattern(pat, val_reg, false);
                let mut iter_cells = Vec::new();
                for b in self.scopes.last().unwrap() {
                    if let LocalSlot::Cell(c) = b.slot {
                        iter_cells.push(c);
                    }
                }
                self.loops.push(LoopCtx {
                    breaks: Vec::new(),
                    continues: Vec::new(),
                });
                self.emit_block(body);
                let ctx = self.loops.pop().unwrap();
                let cont_pc = self.ops.len();
                for cont in ctx.continues {
                    self.patch_jump(cont, cont_pc);
                }
                // Fork captured cells after the iteration so closures from this iteration keep
                // their own cells when the next iteration initializes the pattern bindings.
                for &c in &iter_cells {
                    self.ops.push(RegOp::ForkCell(c));
                }
                self.ops.push(RegOp::JumpBack(loop_pc as u32));
                let end_pc = self.ops.len();
                self.patch_jump(next_idx, end_pc);
                for brk in ctx.breaks {
                    self.patch_jump(brk, end_pc);
                }
                self.ops.push(RegOp::IterEnd(iter_slot));
                self.scopes.pop();
                self.next_reg = saved_scope_reg;
            }
            Stmt::Break(None) => {
                let at = self.ops.len();
                self.ops.push(RegOp::Jump(0));
                if let Some(l) = self.loops.last_mut() {
                    l.breaks.push(at);
                } else {
                    self.failed = true;
                }
            }
            Stmt::Continue(None) => {
                let at = self.ops.len();
                self.ops.push(RegOp::Jump(0));
                if let Some(l) = self.loops.last_mut() {
                    l.continues.push(at);
                } else {
                    self.failed = true;
                }
            }
            _ => self.failed = true,
        }
    }

    fn emit_pattern(&mut self, pat: &Pattern, val: u16, init: bool) {
        match pat {
            Pattern::Name(name) => {
                let slot = if init {
                    match self.mark_initialized(name) {
                        Some(s) => s,
                        None => {
                            self.failed = true;
                            return;
                        }
                    }
                } else {
                    self.declare_local(name, false)
                };
                match slot {
                    LocalSlot::Reg(r) => {
                        if r != val {
                            self.ops.push(RegOp::Move(r, val));
                        }
                    }
                    LocalSlot::Cell(c) => self.ops.push(RegOp::InitCell(c, val)),
                }
            }
            Pattern::Array(items, rest) => {
                let list = self.alloc_reg();
                self.ops.push(RegOp::ToArray(list, val));
                for (i, item) in items.iter().enumerate() {
                    if let Some((p, default)) = item {
                        let k = self.alloc_reg();
                        let v = self.alloc_reg();
                        self.ops.push(RegOp::LoadInt(k, i as i32));
                        self.ops.push(RegOp::GetIndex(v, list, k));
                        if let Some(d) = default {
                            let skip = self.ops.len();
                            self.ops.push(RegOp::JumpIfNotUndef(v, 0));
                            self.emit_expr(d, v);
                            let end = self.ops.len();
                            self.patch_jump(skip, end);
                        }
                        self.emit_pattern(p, v, init);
                    }
                }
                if let Some(rest) = rest {
                    let v = self.alloc_reg();
                    self.ops.push(RegOp::SliceFrom(v, list, items.len() as u16));
                    self.emit_pattern(rest, v, init);
                }
            }
            Pattern::Object(items, rest) => {
                self.ops.push(RegOp::RequireObj(val));
                let keys_base = self.alloc_regs(items.len() as u16);
                for (idx, (k_expr, p, default)) in items.iter().enumerate() {
                    let k_reg = keys_base + idx as u16;
                    self.emit_expr(k_expr, k_reg);
                    self.ops.push(RegOp::ToString(k_reg, k_reg));
                    let v = self.alloc_reg();
                    self.ops.push(RegOp::GetIndex(v, val, k_reg));
                    if let Some(d) = default {
                        let skip = self.ops.len();
                        self.ops.push(RegOp::JumpIfNotUndef(v, 0));
                        self.emit_expr(d, v);
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                    self.emit_pattern(p, v, init);
                }
                if let Some(rest_name) = rest {
                    let v = self.alloc_reg();
                    self.ops.push(RegOp::ObjectRest(v, val, keys_base, items.len() as u16));
                    self.emit_pattern(&Pattern::Name(rest_name.clone()), v, init);
                }
            }
        }
    }

    fn emit_assign(&mut self, target: &Target, op: AssignOp, expr: &Expr, out: Option<u16>) {
        match target {
            Target::Var(name) => {
                if let Some((slot, tdz)) = self.lookup_local(name) {
                    let sym = self.sym(name);
                    match (slot, op) {
                        (LocalSlot::Reg(r), AssignOp::Set) => {
                            if tdz {
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            self.emit_expr(expr, r);
                            if let Some(dst) = out
                                && dst != r
                            {
                                self.ops.push(RegOp::Move(dst, r));
                            }
                        }
                        (LocalSlot::Reg(r), AssignOp::Bin(bop)) => {
                            if tdz {
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            let rhs = self.alloc_reg();
                            self.emit_expr(expr, rhs);
                            self.emit_bin(r, bop, r, rhs);
                            if let Some(dst) = out
                                && dst != r
                            {
                                self.ops.push(RegOp::Move(dst, r));
                            }
                        }
                        (LocalSlot::Reg(r), AssignOp::And | AssignOp::Or | AssignOp::Nullish) => {
                            if tdz {
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            let skip = self.ops.len();
                            self.ops.push(match op {
                                AssignOp::And => RegOp::JumpIfFalsy(r, 0),
                                AssignOp::Or => RegOp::JumpIfTruthy(r, 0),
                                _ => RegOp::JumpIfPresent(r, 0),
                            });
                            self.emit_expr(expr, r);
                            let end = self.ops.len();
                            self.patch_jump(skip, end);
                            if let Some(dst) = out
                                && dst != r
                            {
                                self.ops.push(RegOp::Move(dst, r));
                            }
                        }
                        (LocalSlot::Cell(c), AssignOp::Set) => {
                            let val = out.unwrap_or_else(|| self.alloc_reg());
                            self.emit_expr(expr, val);
                            self.ops.push(RegOp::StoreCell(c, val, sym));
                        }
                        (LocalSlot::Cell(c), AssignOp::Bin(bop)) => {
                            let cur = self.alloc_reg();
                            self.ops.push(RegOp::LoadCell(cur, c, sym));
                            let rhs = self.alloc_reg();
                            self.emit_expr(expr, rhs);
                            let res = out.unwrap_or(cur);
                            self.emit_bin(res, bop, cur, rhs);
                            self.ops.push(RegOp::StoreCell(c, res, sym));
                        }
                        (LocalSlot::Cell(c), AssignOp::And | AssignOp::Or | AssignOp::Nullish) => {
                            let cur = out.unwrap_or_else(|| self.alloc_reg());
                            self.ops.push(RegOp::LoadCell(cur, c, sym));
                            let skip = self.ops.len();
                            self.ops.push(match op {
                                AssignOp::And => RegOp::JumpIfFalsy(cur, 0),
                                AssignOp::Or => RegOp::JumpIfTruthy(cur, 0),
                                _ => RegOp::JumpIfPresent(cur, 0),
                            });
                            self.emit_expr(expr, cur);
                            self.ops.push(RegOp::StoreCell(c, cur, sym));
                            let end = self.ops.len();
                            self.patch_jump(skip, end);
                        }
                    }
                } else {
                    // Captured outer variable in `env` (or error if module/undeclared).
                    let sym = self.sym(name);
                    match op {
                        AssignOp::Set => {
                            let val = out.unwrap_or_else(|| self.alloc_reg());
                            self.emit_expr(expr, val);
                            self.ops.push(RegOp::StoreGlobal(sym, val));
                        }
                        AssignOp::Bin(bop) => {
                            let cur = self.alloc_reg();
                            self.ops.push(RegOp::LoadGlobal(cur, sym));
                            let rhs = self.alloc_reg();
                            self.emit_expr(expr, rhs);
                            let res = out.unwrap_or(cur);
                            self.emit_bin(res, bop, cur, rhs);
                            self.ops.push(RegOp::StoreGlobal(sym, res));
                        }
                        AssignOp::And | AssignOp::Or | AssignOp::Nullish => {
                            let cur = out.unwrap_or_else(|| self.alloc_reg());
                            self.ops.push(RegOp::LoadGlobal(cur, sym));
                            let skip = self.ops.len();
                            self.ops.push(match op {
                                AssignOp::And => RegOp::JumpIfFalsy(cur, 0),
                                AssignOp::Or => RegOp::JumpIfTruthy(cur, 0),
                                _ => RegOp::JumpIfPresent(cur, 0),
                            });
                            self.emit_expr(expr, cur);
                            self.ops.push(RegOp::StoreGlobal(sym, cur));
                            let end = self.ops.len();
                            self.patch_jump(skip, end);
                        }
                    }
                }
            }
            Target::Attr(base, field) => {
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                let val = out.unwrap_or_else(|| self.alloc_reg());
                match op {
                    AssignOp::Set => {
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetAttr(obj, sym, val));
                    }
                    AssignOp::Bin(bop) => {
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetAttr(cur, obj, sym));
                        let rhs = self.alloc_reg();
                        self.emit_expr(expr, rhs);
                        self.emit_bin(val, bop, cur, rhs);
                        self.ops.push(RegOp::SetAttr(obj, sym, val));
                    }
                    AssignOp::And | AssignOp::Or | AssignOp::Nullish => {
                        self.ops.push(RegOp::GetAttr(val, obj, sym));
                        let skip = self.ops.len();
                        self.ops.push(match op {
                            AssignOp::And => RegOp::JumpIfFalsy(val, 0),
                            AssignOp::Or => RegOp::JumpIfTruthy(val, 0),
                            _ => RegOp::JumpIfPresent(val, 0),
                        });
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetAttr(obj, sym, val));
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                }
            }
            Target::Index(base, key_expr) => {
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let key = self.alloc_reg();
                self.emit_expr(key_expr, key);
                let val = out.unwrap_or_else(|| self.alloc_reg());
                match op {
                    AssignOp::Set => {
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetIndex(obj, key, val));
                    }
                    AssignOp::Bin(bop) => {
                        let cur = self.alloc_reg();
                        self.ops.push(RegOp::GetIndex(cur, obj, key));
                        let rhs = self.alloc_reg();
                        self.emit_expr(expr, rhs);
                        self.emit_bin(val, bop, cur, rhs);
                        self.ops.push(RegOp::SetIndex(obj, key, val));
                    }
                    AssignOp::And | AssignOp::Or | AssignOp::Nullish => {
                        self.ops.push(RegOp::GetIndex(val, obj, key));
                        let skip = self.ops.len();
                        self.ops.push(match op {
                            AssignOp::And => RegOp::JumpIfFalsy(val, 0),
                            AssignOp::Or => RegOp::JumpIfTruthy(val, 0),
                            _ => RegOp::JumpIfPresent(val, 0),
                        });
                        self.emit_expr(expr, val);
                        self.ops.push(RegOp::SetIndex(obj, key, val));
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                }
            }
            Target::Expr(_) | Target::Private(..) | Target::Temp(_) => self.failed = true,
        }
    }

    fn emit_target_read(&mut self, t: &Target, dst: u16) {
        match t {
            Target::Var(name) => self.emit_var(name, dst),
            Target::Attr(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                self.ops.push(RegOp::GetAttr(dst, obj, sym));
                self.next_reg = saved;
            }
            Target::Index(base, idx) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let key = self.alloc_reg();
                self.emit_expr(idx, key);
                self.ops.push(RegOp::GetIndex(dst, obj, key));
                self.next_reg = saved;
            }
            Target::Expr(e) => self.emit_expr(e, dst),
            Target::Private(..) | Target::Temp(_) => self.failed = true,
        }
    }

    fn emit_var(&mut self, name: &Sym, dst: u16) {
        if let Some((slot, tdz)) = self.lookup_local(name) {
            match slot {
                LocalSlot::Reg(r) => {
                    if tdz {
                        let sym = self.sym(name);
                        self.ops.push(RegOp::CheckTdz(r, sym));
                    }
                    if dst != r {
                        self.ops.push(RegOp::Move(dst, r));
                    }
                }
                LocalSlot::Cell(c) => {
                    let sym = self.sym(name);
                    self.ops.push(RegOp::LoadCell(dst, c, sym));
                }
            }
        } else {
            let sym = self.sym(name);
            self.ops.push(RegOp::LoadGlobal(dst, sym));
        }
    }

    fn emit_bin(&mut self, dst: u16, op: BinOp, a: u16, b: u16) {
        self.ops.push(match op {
            BinOp::Add => RegOp::Add(dst, a, b),
            BinOp::Sub => RegOp::Sub(dst, a, b),
            BinOp::Mul => RegOp::Mul(dst, a, b),
            BinOp::Div => RegOp::Div(dst, a, b),
            BinOp::Mod => RegOp::Mod(dst, a, b),
            BinOp::StrictEq => RegOp::StrictEq(dst, a, b),
            BinOp::StrictNe => RegOp::StrictNe(dst, a, b),
            BinOp::Lt => RegOp::Lt(dst, a, b),
            BinOp::Le => RegOp::Le(dst, a, b),
            BinOp::Gt => RegOp::Gt(dst, a, b),
            BinOp::Ge => RegOp::Ge(dst, a, b),
            BinOp::InstanceOf => RegOp::InstanceOf(dst, a, b),
            BinOp::In => RegOp::In(dst, a, b),
            other => RegOp::Bin(dst, other, a, b),
        });
    }

    fn emit_args(&mut self, args: &[Expr]) -> (u16, u16, Option<u16>) {
        let has_spread = args.iter().any(|a| matches!(a, Expr::Spread(_)));
        let base = self.alloc_regs(args.len() as u16);
        if !has_spread {
            for (i, a) in args.iter().enumerate() {
                self.emit_expr(a, base + i as u16);
            }
            (base, args.len() as u16, None)
        } else {
            let mut flags = Vec::with_capacity(args.len());
            for (i, a) in args.iter().enumerate() {
                let r = base + i as u16;
                if let Expr::Spread(inner) = a {
                    flags.push(true);
                    self.emit_expr(inner, r);
                    self.ops.push(RegOp::SpreadSnap(r, r));
                } else {
                    flags.push(false);
                    self.emit_expr(a, r);
                }
            }
            let plan_idx = self.spreads.len() as u16;
            self.spreads.push(SpreadPlan { start: base, flags });
            (base, args.len() as u16, Some(plan_idx))
        }
    }

    fn emit_expr(&mut self, expr: &Expr, dst: u16) {
        if self.failed {
            return;
        }
        match expr {
            Expr::Lit(v) => match v {
                Value::Undef => self.ops.push(RegOp::LoadUndef(dst)),
                Value::None => self.ops.push(RegOp::LoadNull(dst)),
                Value::Bool(b) => self.ops.push(RegOp::LoadBool(dst, *b)),
                Value::Int(i) if *i >= i32::MIN as i64 && *i <= i32::MAX as i64 => {
                    self.ops.push(RegOp::LoadInt(dst, *i as i32));
                }
                Value::Regex(r) if r.global => {
                    let c = self.add_const(v.clone());
                    self.ops.push(RegOp::LoadFreshRegex(dst, c));
                }
                other => {
                    let c = self.add_const(other.clone());
                    self.ops.push(RegOp::LoadConst(dst, c));
                }
            },
            Expr::Var(name) => self.emit_var(name, dst),
            Expr::List(items) => {
                let saved = self.next_reg;
                let (base, len, spread) = self.emit_args(items);
                if let Some(plan) = spread {
                    self.ops.push(RegOp::MakeListSpread(dst, plan));
                } else {
                    self.ops.push(RegOp::MakeList(dst, base, len));
                }
                self.next_reg = saved;
            }
            Expr::Map(entries) => {
                let saved = self.next_reg;
                let has_spread = entries.iter().any(|(k, _)| matches!(k, Expr::Spread(_)));
                if !has_spread {
                    let base = self.alloc_regs((entries.len() * 2) as u16);
                    for (i, (k, v)) in entries.iter().enumerate() {
                        self.emit_expr(k, base + (i * 2) as u16);
                        self.emit_expr(v, base + (i * 2 + 1) as u16);
                    }
                    self.ops.push(RegOp::MakeMap(dst, base, entries.len() as u16));
                } else {
                    let total_regs: usize = entries
                        .iter()
                        .map(|(k, _)| if matches!(k, Expr::Spread(_)) { 1 } else { 2 })
                        .sum();
                    let base = self.alloc_regs(total_regs as u16);
                    let mut is_spread = Vec::with_capacity(entries.len());
                    let mut r = base;
                    for (k, v) in entries {
                        if let Expr::Spread(inner) = k {
                            is_spread.push(true);
                            self.emit_expr(inner, r);
                            r += 1;
                        } else {
                            is_spread.push(false);
                            self.emit_expr(k, r);
                            self.emit_expr(v, r + 1);
                            r += 2;
                        }
                    }
                    let plan_idx = self.map_spreads.len() as u16;
                    self.map_spreads.push(MapSpreadPlan { start: base, is_spread });
                    self.ops.push(RegOp::MakeMapSpread(dst, plan_idx));
                }
                self.next_reg = saved;
            }
            Expr::Attr(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let sym = self.sym(field);
                let is_tok =
                    matches!(&**base, Expr::Var(t) if &**t == "tok") && self.lookup_local(&Rc::from("tok")).is_none();
                if is_tok {
                    self.ops.push(RegOp::GetAttrTokCheck(dst, obj, sym));
                } else {
                    self.ops.push(RegOp::GetAttr(dst, obj, sym));
                }
                self.next_reg = saved;
            }
            Expr::OptAttr(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(obj, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.failed = true;
                    return;
                }
                let sym = self.sym(field);
                self.ops.push(RegOp::GetAttr(dst, obj, sym));
                self.next_reg = saved;
            }
            Expr::Index(base, idx) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let key = self.alloc_reg();
                self.emit_expr(idx, key);
                self.ops.push(RegOp::GetIndex(dst, obj, key));
                self.next_reg = saved;
            }
            Expr::OptIndex(base, idx) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(obj, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.failed = true;
                    return;
                }
                let key = self.alloc_reg();
                self.emit_expr(idx, key);
                self.ops.push(RegOp::GetIndex(dst, obj, key));
                self.next_reg = saved;
            }
            Expr::Chain(inner) => {
                self.opt_chains.push(Vec::new());
                self.emit_expr(inner, dst);
                let jumps = self.opt_chains.pop().unwrap();
                if !jumps.is_empty() {
                    let done = self.ops.len();
                    self.ops.push(RegOp::Jump(0));
                    let short_pc = self.ops.len();
                    self.ops.push(RegOp::LoadUndef(dst));
                    let end_pc = self.ops.len();
                    self.patch_jump(done, end_pc);
                    for j in jumps {
                        self.patch_jump(j, short_pc);
                    }
                }
            }
            Expr::Neg(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Neg(dst, dst));
            }
            Expr::Not(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Not(dst, dst));
            }
            Expr::Truthy(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Truthy(dst, dst));
            }
            Expr::ToString(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::ToString(dst, dst));
            }
            Expr::Keys(x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Keys(dst, dst));
            }
            Expr::Unary(op, x) => {
                self.emit_expr(x, dst);
                self.ops.push(RegOp::Unary(dst, *op, dst));
            }
            Expr::Typeof(x) => {
                if let Expr::Var(n) = &**x
                    && self.lookup_local(n).is_none()
                {
                    let sym = self.sym(n);
                    self.ops.push(RegOp::TypeOfGlobal(dst, sym));
                } else {
                    self.emit_expr(x, dst);
                    self.ops.push(RegOp::TypeOf(dst, dst));
                }
            }
            Expr::Bin(op, a, b) => {
                let saved = self.next_reg;
                let ra = self.alloc_reg();
                self.emit_expr(a, ra);
                let rb = self.alloc_reg();
                self.emit_expr(b, rb);
                self.emit_bin(dst, *op, ra, rb);
                self.next_reg = saved;
            }
            Expr::And(a, b) => {
                self.emit_expr(a, dst);
                let skip = self.ops.len();
                self.ops.push(RegOp::JumpIfFalsy(dst, 0));
                self.emit_expr(b, dst);
                let end = self.ops.len();
                self.patch_jump(skip, end);
            }
            Expr::Or(a, b) => {
                self.emit_expr(a, dst);
                let skip = self.ops.len();
                self.ops.push(RegOp::JumpIfTruthy(dst, 0));
                self.emit_expr(b, dst);
                let end = self.ops.len();
                self.patch_jump(skip, end);
            }
            Expr::Nullish(a, b) => {
                self.emit_expr(a, dst);
                let skip = self.ops.len();
                self.ops.push(RegOp::JumpIfPresent(dst, 0));
                self.emit_expr(b, dst);
                let end = self.ops.len();
                self.patch_jump(skip, end);
            }
            Expr::Cond(c, a, b) => {
                let saved = self.next_reg;
                let rc = self.alloc_reg();
                self.emit_expr(c, rc);
                let els = self.ops.len();
                self.ops.push(RegOp::JumpIfFalsy(rc, 0));
                self.next_reg = saved;
                self.emit_expr(a, dst);
                let end_j = self.ops.len();
                self.ops.push(RegOp::Jump(0));
                let els_pc = self.ops.len();
                self.patch_jump(els, els_pc);
                self.emit_expr(b, dst);
                let end_pc = self.ops.len();
                self.patch_jump(end_j, end_pc);
            }
            Expr::Comma(a, b) => {
                let saved = self.next_reg;
                let tmp = self.alloc_reg();
                self.emit_expr(a, tmp);
                self.next_reg = saved;
                self.emit_expr(b, dst);
            }
            Expr::Call(name, args) => {
                let saved = self.next_reg;
                if let Some((slot, tdz)) = self.lookup_local(name) {
                    let callee = self.alloc_reg();
                    match slot {
                        LocalSlot::Reg(r) => {
                            if tdz {
                                let sym = self.sym(name);
                                self.ops.push(RegOp::CheckTdz(r, sym));
                            }
                            self.ops.push(RegOp::Move(callee, r));
                        }
                        LocalSlot::Cell(c) => {
                            let sym = self.sym(name);
                            self.ops.push(RegOp::LoadCell(callee, c, sym));
                        }
                    }
                    let (base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallSpread(dst, callee, plan));
                    } else {
                        self.ops.push(RegOp::Call(dst, callee, base, len));
                    }
                } else {
                    let sym = self.sym(name);
                    let (base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallGlobalSpread(dst, sym, plan));
                    } else {
                        self.ops.push(RegOp::CallGlobal(dst, sym, base, len));
                    }
                }
                self.next_reg = saved;
            }
            Expr::Apply(callee, args) => {
                // Inline 1-param IIFE `((v) => body)(arg)` — emitted for every Jinja `and`/`or`.
                if let Some((param, body)) = inlineable_iife(callee, args) {
                    let saved = self.next_reg;
                    let arg_reg = self.alloc_reg();
                    self.emit_expr(&args[0], arg_reg);
                    self.scopes.push(Vec::new());
                    let slot = self.declare_local(param, false);
                    match slot {
                        LocalSlot::Reg(r) => {
                            if r != arg_reg {
                                self.ops.push(RegOp::Move(r, arg_reg));
                            }
                        }
                        LocalSlot::Cell(c) => self.ops.push(RegOp::InitCell(c, arg_reg)),
                    }
                    self.emit_expr(body, dst);
                    self.scopes.pop();
                    self.next_reg = saved;
                    return;
                }
                let saved = self.next_reg;
                let cf = self.alloc_reg();
                self.emit_expr(callee, cf);
                let (base, len, spread) = self.emit_args(args);
                if let Some(plan) = spread {
                    self.ops.push(RegOp::CallSpread(dst, cf, plan));
                } else {
                    self.ops.push(RegOp::Call(dst, cf, base, len));
                }
                self.next_reg = saved;
            }
            Expr::OptApply(callee, args) => {
                let saved = self.next_reg;
                let cf = self.alloc_reg();
                self.emit_expr(callee, cf);
                let (base, len, spread) = self.emit_args(args);
                if spread.is_some() {
                    self.failed = true;
                    return;
                }
                let at = self.ops.len();
                self.ops.push(RegOp::OptCall(dst, cf, base, len, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(at);
                } else {
                    self.failed = true;
                }
                self.next_reg = saved;
            }
            Expr::Method(base, method, args) => {
                let saved = self.next_reg;
                let sym = self.sym(method);
                let pure = args.iter().all(is_pure_arg);
                // Non-local `M.prop(args...)` (such as `J.attr(...)`, `Array.isArray(...)`,
                // `Object.keys(...)`): resolve `(M, M.prop)` via `mod_prop_cache`.
                if let Expr::Var(mod_name) = base.as_ref()
                    && self.lookup_local(mod_name).is_none()
                {
                    let mod_sym = self.sym(mod_name);
                    if pure {
                        let (arg_base, len, spread) = self.emit_args(args);
                        if let Some(plan) = spread {
                            let obj = self.alloc_reg();
                            let callee = self.alloc_reg();
                            self.ops.push(RegOp::LoadModProp(callee, obj, mod_sym, sym));
                            self.ops.push(RegOp::CallWithRecvSpread(dst, callee, obj, plan));
                        } else {
                            self.ops.push(RegOp::CallModMethod(dst, mod_sym, sym, arg_base, len));
                        }
                    } else {
                        let obj = self.alloc_reg();
                        let callee = self.alloc_reg();
                        self.ops.push(RegOp::LoadModProp(callee, obj, mod_sym, sym));
                        let (arg_base, len, spread) = self.emit_args(args);
                        if let Some(plan) = spread {
                            self.ops.push(RegOp::CallWithRecvSpread(dst, callee, obj, plan));
                        } else {
                            self.ops.push(RegOp::CallWithRecv(dst, callee, obj, arg_base, len));
                        }
                    }
                    self.next_reg = saved;
                    return;
                }
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                if pure {
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallMethodSpread(dst, obj, sym, plan));
                    } else {
                        self.ops.push(RegOp::CallMethod(dst, obj, sym, arg_base, len));
                    }
                } else {
                    // Resolve the method property BEFORE evaluating side-effecting arguments.
                    let callee = self.alloc_reg();
                    self.ops.push(RegOp::GetAttr(callee, obj, sym));
                    let (arg_base, len, spread) = self.emit_args(args);
                    if let Some(plan) = spread {
                        self.ops.push(RegOp::CallWithRecvSpread(dst, callee, obj, plan));
                    } else {
                        self.ops.push(RegOp::CallWithRecv(dst, callee, obj, arg_base, len));
                    }
                }
                self.next_reg = saved;
            }
            Expr::OptMethod(base, method, args) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_expr(base, obj);
                let check = self.ops.len();
                self.ops.push(RegOp::OptCheck(obj, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(check);
                } else {
                    self.failed = true;
                    return;
                }
                let sym = self.sym(method);
                let (arg_base, len, spread) = self.emit_args(args);
                if spread.is_some() {
                    self.failed = true;
                    return;
                }
                let at = self.ops.len();
                self.ops.push(RegOp::OptCallMethod(dst, obj, sym, arg_base, len, 0));
                if let Some(c) = self.opt_chains.last_mut() {
                    c.push(at);
                }
                self.next_reg = saved;
            }
            Expr::New(name, args) => {
                let saved = self.next_reg;
                let ctor = self.alloc_reg();
                self.emit_var(name, ctor);
                let (base, len, spread) = self.emit_args(args);
                if let Some(plan) = spread {
                    self.ops.push(RegOp::NewSpread(dst, ctor, plan));
                } else {
                    self.ops.push(RegOp::New(dst, ctor, base, len));
                }
                self.next_reg = saved;
            }
            Expr::Assign(t, op, e) => {
                let saved = self.next_reg;
                self.emit_assign(t, *op, e, Some(dst));
                self.next_reg = saved;
            }
            Expr::Update(t, delta, prefix) => {
                if let Target::Var(name) = &**t
                    && let Some((LocalSlot::Reg(r), tdz)) = self.lookup_local(name)
                {
                    if tdz {
                        let sym = self.sym(name);
                        self.ops.push(RegOp::CheckTdz(r, sym));
                    }
                    self.ops.push(RegOp::IncReg(dst, r, *delta, *prefix));
                    return;
                }
                let saved = self.next_reg;
                let cur = self.alloc_reg();
                self.emit_target_read(t, cur);
                let num = self.alloc_reg();
                self.ops.push(RegOp::Unary(num, UnaryOp::Plus, cur));
                let one = self.alloc_reg();
                self.ops.push(RegOp::LoadInt(one, *delta as i32));
                let next = self.alloc_reg();
                self.ops.push(RegOp::Add(next, num, one));
                self.emit_target_write_reg(t, next);
                if *prefix {
                    self.ops.push(RegOp::Move(dst, next));
                } else {
                    self.ops.push(RegOp::Move(dst, num));
                }
                self.next_reg = saved;
            }
            Expr::Mutate(t, name, args) => {
                let saved = self.next_reg;
                let pure_args = args.iter().all(is_pure_arg);
                // Ultra-hot fast path: `out.push(...)` on a local list variable with pure args.
                if &**name == "push"
                    && pure_args
                    && let Target::Var(v) = &**t
                    && let Some((slot, tdz)) = self.lookup_local(v)
                    && !args.iter().any(|a| matches!(a, Expr::Spread(_)))
                {
                    if tdz && let LocalSlot::Reg(r) = slot {
                        let sym = self.sym(v);
                        self.ops.push(RegOp::CheckTdz(r, sym));
                    }
                    let (base, len, _) = self.emit_args(args);
                    match slot {
                        LocalSlot::Reg(r) => self.ops.push(RegOp::ListPushReg(dst, r, base, len)),
                        LocalSlot::Cell(c) => self.ops.push(RegOp::ListPushCell(dst, c, base, len)),
                    }
                    self.next_reg = saved;
                    return;
                }
                let recv = self.alloc_reg();
                self.emit_target_read(t, recv);
                let sym = self.sym(name);
                if !name.starts_with("__") {
                    if pure_args {
                        let (base, len, spread) = self.emit_args(args);
                        if let Some(plan) = spread {
                            self.ops.push(RegOp::CallMethodSpread(dst, recv, sym, plan));
                        } else {
                            self.ops.push(RegOp::CallMethod(dst, recv, sym, base, len));
                        }
                    } else {
                        let callee = self.alloc_reg();
                        self.ops.push(RegOp::GetAttr(callee, recv, sym));
                        let (base, len, spread) = self.emit_args(args);
                        if let Some(plan) = spread {
                            self.ops.push(RegOp::CallWithRecvSpread(dst, callee, recv, plan));
                        } else {
                            self.ops.push(RegOp::CallWithRecv(dst, callee, recv, base, len));
                        }
                    }
                    self.next_reg = saved;
                    return;
                }
                let (base, len, spread) = self.emit_args(args);
                if let Some(plan) = spread {
                    self.ops.push(RegOp::MutateValSpread(dst, recv, sym, plan));
                } else {
                    self.ops.push(RegOp::MutateVal(dst, recv, sym, base, len));
                }
                self.next_reg = saved;
            }
            Expr::Template { tagged: false, parts } => {
                let saved = self.next_reg;
                let base = self.alloc_regs(parts.len() as u16);
                for (i, p) in parts.iter().enumerate() {
                    let r = base + i as u16;
                    match p {
                        TplPart::Lit(s, _) => {
                            let c = self.add_const(Value::Str(s.clone().into()));
                            self.ops.push(RegOp::LoadConst(r, c));
                        }
                        TplPart::Expr(e) => {
                            self.emit_expr(e, r);
                            self.ops.push(RegOp::ToString(r, r));
                        }
                    }
                }
                self.ops.push(RegOp::Template(dst, base, parts.len() as u16));
                self.next_reg = saved;
            }
            Expr::Lambda(l) => {
                let mut slots = Vec::new();
                let mut outer_names = Vec::new();
                for name in &l.captures {
                    if let Some((slot, _)) = self.lookup_local(name) {
                        slots.push((name.clone(), slot));
                    } else {
                        outer_names.push(name.clone());
                    }
                }
                let lam_idx = self.lambdas.len() as u16;
                self.lambdas.push(l.clone());
                let cap_idx = self.captures.len() as u16;
                self.captures.push(CaptureSpec { slots, outer_names });
                self.ops.push(RegOp::MakeClosure(dst, lam_idx, cap_idx));
            }
            _ => self.failed = true,
        }
    }

    fn emit_target_write_reg(&mut self, t: &Target, val: u16) {
        match t {
            Target::Var(name) => {
                let sym = self.sym(name);
                if let Some((slot, _)) = self.lookup_local(name) {
                    match slot {
                        LocalSlot::Reg(r) => {
                            if r != val {
                                self.ops.push(RegOp::Move(r, val));
                            }
                        }
                        LocalSlot::Cell(c) => self.ops.push(RegOp::StoreCell(c, val, sym)),
                    }
                } else {
                    self.ops.push(RegOp::StoreGlobal(sym, val));
                }
            }
            Target::Attr(base, field) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let sym = self.sym(field);
                self.ops.push(RegOp::SetAttr(obj, sym, val));
                self.next_reg = saved;
            }
            Target::Index(base, key_expr) => {
                let saved = self.next_reg;
                let obj = self.alloc_reg();
                self.emit_target_read(base, obj);
                let key = self.alloc_reg();
                self.emit_expr(key_expr, key);
                self.ops.push(RegOp::SetIndex(obj, key, val));
                self.next_reg = saved;
            }
            Target::Expr(_) | Target::Private(..) | Target::Temp(_) => self.failed = true,
        }
    }

    fn emit_params(
        &mut self,
        params: &[Param],
        bind_this: bool,
    ) -> (Vec<LocalSlot>, Option<LocalSlot>, Option<LocalSlot>, bool) {
        let mut param_slots = Vec::new();
        let mut rest_param = None;
        let mut simple = true;
        // Pass 1: reserve slots for ALL parameters, `...rest`, and `this` before emitting any
        // default expression so temporaries in an earlier default never overlap a later slot.
        let mut reserved: Vec<(&Param, LocalSlot)> = Vec::with_capacity(params.len());
        let mut rest_binding: Option<(&Sym, LocalSlot)> = None;
        for p in params {
            if p.rest {
                simple = false;
                let slot = self.alloc_slot(&p.name);
                rest_param = Some(slot);
                rest_binding = Some((&p.name, slot));
                break;
            }
            let slot = self.alloc_slot(&p.name);
            if matches!(slot, LocalSlot::Cell(_)) || p.default.is_some() {
                simple = false;
            }
            param_slots.push(slot);
            reserved.push((p, slot));
        }
        let this_slot = if bind_this {
            let this_sym: Sym = Rc::from("this");
            let slot = self.alloc_slot(&this_sym);
            self.scopes.last_mut().unwrap().push(ScopeBinding {
                name: this_sym,
                slot,
                tdz: false,
            });
            Some(slot)
        } else {
            None
        };
        // Pass 2: bind each parameter in order, emitting default initializers using scratch
        // registers strictly above all parameter and `this` slots.
        for (p, slot) in reserved {
            if let Some(default) = &p.default {
                let saved = self.next_reg;
                match slot {
                    LocalSlot::Reg(r) => {
                        let skip = self.ops.len();
                        self.ops.push(RegOp::JumpIfNotUndef(r, 0));
                        self.emit_expr(default, r);
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                    LocalSlot::Cell(c) => {
                        let tmp = self.alloc_reg();
                        let sym = self.sym(&p.name);
                        self.ops.push(RegOp::LoadCell(tmp, c, sym));
                        let skip = self.ops.len();
                        self.ops.push(RegOp::JumpIfNotUndef(tmp, 0));
                        self.emit_expr(default, tmp);
                        self.ops.push(RegOp::InitCell(c, tmp));
                        let end = self.ops.len();
                        self.patch_jump(skip, end);
                    }
                }
                self.next_reg = saved;
            }
            self.scopes.last_mut().unwrap().push(ScopeBinding {
                name: p.name.clone(),
                slot,
                tdz: false,
            });
        }
        if let Some((name, slot)) = rest_binding {
            self.scopes.last_mut().unwrap().push(ScopeBinding {
                name: name.clone(),
                slot,
                tdz: false,
            });
        }
        (param_slots, rest_param, this_slot, simple)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        self,
        param_slots: Vec<LocalSlot>,
        rest_param: Option<LocalSlot>,
        this_slot: Option<LocalSlot>,
        simple_params: bool,
        name: Option<Sym>,
        file: Option<Sym>,
        start_line: u32,
    ) -> Option<Rc<Chunk>> {
        if self.failed {
            return None;
        }
        Some(Rc::new(Chunk {
            ops: self.ops,
            consts: self.consts,
            syms: self.syms,
            lambdas: self.lambdas,
            captures: self.captures,
            spreads: self.spreads,
            map_spreads: self.map_spreads,
            param_slots,
            rest_param,
            this_slot,
            num_regs: self.max_reg.max(1),
            num_cells: self.next_cell,
            num_iters: self.next_iter,
            simple_params,
            name,
            file,
            start_line,
        }))
    }
}

pub(crate) fn compile_func(f: &Func) -> Option<Rc<Chunk>> {
    if f.is_async || f.props.is_some() {
        return None;
    }
    let mut captured = HashSet::new();
    for p in &f.params {
        if let Some(d) = &p.default
            && !collect_captures_expr(d, &mut captured)
        {
            return None;
        }
    }
    if !collect_captures_stmts(&f.body, &mut captured) {
        return None;
    }
    let mut c = Compiler::new(captured);
    let (param_slots, rest_param, this_slot, simple_params) = c.emit_params(&f.params, !f.arrow && f.uses_this);
    for s in &f.body {
        c.emit_stmt(s);
        if c.failed {
            return None;
        }
    }
    let ret = c.alloc_reg();
    c.ops.push(RegOp::LoadUndef(ret));
    c.ops.push(RegOp::Return(ret));
    c.finish(
        param_slots,
        rest_param,
        this_slot,
        simple_params,
        Some(f.name.clone()),
        Some(f.loc.file.clone()),
        f.loc.line,
    )
}

pub(crate) fn compile_lambda(l: &Lambda) -> Option<Rc<Chunk>> {
    if l.is_async || l.props.is_some() || l.uses_super || l.self_name.is_some() {
        return None;
    }
    let mut captured = HashSet::new();
    for p in &l.params {
        if let Some(d) = &p.default
            && !collect_captures_expr(d, &mut captured)
        {
            return None;
        }
    }
    match &l.body {
        LambdaBody::Expr(e) => {
            if !collect_captures_expr(e, &mut captured) {
                return None;
            }
        }
        LambdaBody::Block(b) => {
            if !collect_captures_stmts(b, &mut captured) {
                return None;
            }
        }
    }
    let mut c = Compiler::new(captured);
    let (param_slots, rest_param, this_slot, simple_params) = c.emit_params(&l.params, !l.arrow && l.uses_this);
    match &l.body {
        LambdaBody::Expr(e) => {
            let ret = c.alloc_reg();
            c.emit_expr(e, ret);
            c.ops.push(RegOp::Return(ret));
        }
        LambdaBody::Block(b) => {
            for s in b {
                c.emit_stmt(s);
                if c.failed {
                    return None;
                }
            }
            let ret = c.alloc_reg();
            c.ops.push(RegOp::LoadUndef(ret));
            c.ops.push(RegOp::Return(ret));
        }
    }
    c.finish(param_slots, rest_param, this_slot, simple_params, None, None, 0)
}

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

struct VmFrame {
    chunk: Rc<Chunk>,
    module: Rc<crate::modules::Instance>,
    env: Option<Rc<Env>>,
    pc: usize,
    base: usize,
    dst: u16,
    cells: Vec<Rc<VarCell>>,
    iters: Vec<Option<IterState>>,
    ctor_this: Option<Value>,
    line: u32,
    profile_start: Option<std::time::Instant>,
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

impl Interp<'_> {
    /// Look up a non-local name in the current module/env/globals with a per-run frozen cache.
    #[inline]
    fn regvm_load_global(&mut self, sym: &Sym, env: Option<&Rc<Env>>) -> RResult<Value> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == sym {
                    let v = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&v) {
                        return Err(format!("ReferenceError: Cannot access '{sym}' before initialization"));
                    }
                    if matches!(v, Value::Map(_)) {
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
            if matches!(cached, Value::Map(_)) {
                crate::observe::escape(cached);
            }
            return Ok(cached.clone());
        }
        let v = self.lookup_non_local(sym)?;
        if self.initializing == 0 && !matches!(v, Value::Undef) {
            self.mod_cache.insert(key, v.clone());
        }
        Ok(v)
    }

    /// Look up `(M, M.prop)` for a non-local `M.prop` access, caching frozen plain objects and
    /// intrinsic namespaces in `self.mod_prop_cache`.
    #[inline]
    fn regvm_load_mod_prop(&mut self, mod_sym: &Sym, prop_sym: &Sym, env: Option<&Rc<Env>>) -> RResult<(Value, Value)> {
        if let Some(env) = env {
            for (n, c) in env.locals.iter().rev() {
                if n == mod_sym {
                    let obj = c.value.borrow().clone();
                    if crate::interp::is_uninitialized(&obj) {
                        return Err(format!(
                            "ReferenceError: Cannot access '{mod_sym}' before initialization"
                        ));
                    }
                    if matches!(obj, Value::Map(_)) {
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
            if matches!(recv, Value::Map(_)) {
                crate::observe::escape(recv);
                crate::observe::field(recv, prop_sym);
            }
            return Ok((recv.clone(), prop.clone()));
        }
        let recv = self.regvm_load_global(mod_sym, None)?;
        let prop = self.get_prop(&recv, prop_sym)?;
        let cacheable = self.initializing == 0
            && (matches!(&recv, Value::Native(_))
                || matches!(&recv, Value::Map(m) if m.ext().is_none() && m.is_frozen()));
        if cacheable {
            self.mod_prop_cache.insert(key, (recv.clone(), prop.clone()));
        }
        Ok((recv, prop))
    }

    #[inline]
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

    /// Push a compiled VM frame onto `frames`, binding `argc` arguments from `arg_slice` (or from
    /// `self.reg_stack[arg_src..arg_src+argc]` when `arg_slice` is `None`).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn push_vm_frame(
        &mut self,
        frames: &mut Vec<VmFrame>,
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        env: Option<Rc<Env>>,
        dst: u16,
        new_base: usize,
        arg_src: Option<(usize, usize)>,
        arg_vec: Option<Vec<Value>>,
        this_val: Option<Value>,
        ctor_this: Option<Value>,
        profiling: bool,
    ) -> RResult<()> {
        self.spend()?;
        if self.depth + frames.len() >= 400 {
            return Err("RangeError: Maximum call stack size exceeded (recursion deeper than 400 calls)".into());
        }
        let needed = new_base + chunk.num_regs as usize;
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
            let np = chunk.param_slots.len();
            if let Some((src, argc)) = arg_src {
                let copy = argc.min(np);
                for i in 0..copy {
                    let v = std::mem::replace(&mut self.reg_stack[src + i], Value::Undef);
                    self.reg_stack[new_base + i] = v;
                }
                for i in copy..np {
                    self.reg_stack[new_base + i] = Value::Undef;
                }
                // Drop any excess caller temporary args promptly.
                for i in copy..argc {
                    self.reg_stack[src + i] = Value::Undef;
                }
            } else if let Some(args) = arg_vec {
                let mut it = args.into_iter();
                for i in 0..np {
                    self.reg_stack[new_base + i] = it.next().unwrap_or(Value::Undef);
                }
            }
        } else if let Some((src, argc)) = arg_src {
            let np = chunk.param_slots.len();
            for (i, slot) in chunk.param_slots.iter().enumerate() {
                let v = if i < argc {
                    std::mem::replace(&mut self.reg_stack[src + i], Value::Undef)
                } else {
                    Value::Undef
                };
                match *slot {
                    LocalSlot::Reg(r) => self.reg_stack[new_base + r as usize] = v,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = v,
                }
            }
            if let Some(rest_slot) = chunk.rest_param {
                let rest = if argc > np {
                    let mut v = Vec::with_capacity(argc - np);
                    for i in np..argc {
                        v.push(std::mem::replace(&mut self.reg_stack[src + i], Value::Undef));
                    }
                    Value::list(v)
                } else {
                    Value::list(Vec::new())
                };
                match rest_slot {
                    LocalSlot::Reg(r) => self.reg_stack[new_base + r as usize] = rest,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = rest,
                }
            } else if argc > np {
                for i in np..argc {
                    self.reg_stack[src + i] = Value::Undef;
                }
            }
        } else {
            let mut it = arg_vec.unwrap_or_default().into_iter();
            for slot in &chunk.param_slots {
                let v = it.next().unwrap_or(Value::Undef);
                match *slot {
                    LocalSlot::Reg(r) => self.reg_stack[new_base + r as usize] = v,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = v,
                }
            }
            if let Some(rest_slot) = chunk.rest_param {
                let rest = Value::list(it.collect());
                match rest_slot {
                    LocalSlot::Reg(r) => self.reg_stack[new_base + r as usize] = rest,
                    LocalSlot::Cell(c) => *cells[c as usize].value.borrow_mut() = rest,
                }
            }
        }
        if let Some(slot) = chunk.this_slot {
            let tv = this_val.unwrap_or(Value::Undef);
            match slot {
                LocalSlot::Reg(r) => self.reg_stack[new_base + r as usize] = tv,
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
        let line = chunk.start_line;
        if !Rc::ptr_eq(&self.scope, &module) {
            self.scope = module.clone();
        }
        frames.push(VmFrame {
            chunk,
            module,
            env,
            pc: 0,
            base: new_base,
            dst,
            cells,
            iters,
            ctor_this,
            line,
            profile_start,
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
            profiling,
        ) {
            self.vm_frame_pool.put(frames);
            self.reg_stack.truncate(entry_base);
            self.scope = saved_scope;
            return Err(e);
        }

        let res = self.regvm_loop(&mut frames, profiling);

        // Unwind any remaining frames on error, appending stack frames & closing profile entries.
        let final_res = match res {
            Ok(v) => Ok(v),
            Err(mut e) => {
                while let Some(f) = frames.pop() {
                    if let Some(started) = f.profile_start
                        && let Some(name) = &f.chunk.name
                    {
                        crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
                    }
                    if let (Some(name), Some(file)) = (&f.chunk.name, &f.chunk.file) {
                        e = self.regvm_frame_error(e, name, file, f.line, f.base, f.chunk.num_regs as usize);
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

    fn regvm_loop(&mut self, frames: &mut Vec<VmFrame>, profiling: bool) -> RResult<Value> {
        loop {
            let fi = frames.len() - 1;
            let base = frames[fi].base;
            let pc = frames[fi].pc;
            let op = frames[fi].chunk.ops[pc];
            frames[fi].pc = pc + 1;

            match op {
                RegOp::LoadConst(dst, idx) => {
                    let v = frames[fi].chunk.consts[idx as usize].clone();
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::LoadFreshRegex(dst, idx) => {
                    let v = match &frames[fi].chunk.consts[idx as usize] {
                        Value::Regex(r) => Value::Regex(Rc::new(r.fresh())),
                        other => other.clone(),
                    };
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::LoadInt(dst, imm) => {
                    self.reg_stack[base + dst as usize] = Value::Int(imm as i64);
                }
                RegOp::LoadBool(dst, b) => {
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                }
                RegOp::LoadUndef(dst) => {
                    self.reg_stack[base + dst as usize] = Value::Undef;
                }
                RegOp::LoadNull(dst) => {
                    self.reg_stack[base + dst as usize] = Value::None;
                }
                RegOp::LoadTdz(dst) => {
                    self.reg_stack[base + dst as usize] = crate::interp::uninitialized();
                }
                RegOp::Move(dst, src) => {
                    let v = self.reg_stack[base + src as usize].clone();
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::CheckTdz(reg, sym) => {
                    if crate::interp::is_uninitialized(&self.reg_stack[base + reg as usize]) {
                        let name = &frames[fi].chunk.syms[sym as usize];
                        return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
                    }
                }
                RegOp::LoadCell(dst, cell, sym) => {
                    let v = frames[fi].cells[cell as usize].value.borrow().clone();
                    if crate::interp::is_uninitialized(&v) {
                        let name = &frames[fi].chunk.syms[sym as usize];
                        return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
                    }
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::StoreCell(cell, src, sym) => {
                    let c = &frames[fi].cells[cell as usize];
                    if crate::interp::is_uninitialized(&c.value.borrow()) {
                        let name = &frames[fi].chunk.syms[sym as usize];
                        return Err(format!("ReferenceError: Cannot access '{name}' before initialization"));
                    }
                    let v = self.reg_stack[base + src as usize].clone();
                    crate::value::note_cell_write(c, &v);
                    *c.value.borrow_mut() = v;
                }
                RegOp::InitCell(cell, src) => {
                    let c = &frames[fi].cells[cell as usize];
                    let v = self.reg_stack[base + src as usize].clone();
                    crate::value::note_cell_write(c, &v);
                    *c.value.borrow_mut() = v;
                }
                RegOp::InitCellTdz(cell) => {
                    *frames[fi].cells[cell as usize].value.borrow_mut() = crate::interp::uninitialized();
                }
                RegOp::ForkCell(cell) => {
                    let v = frames[fi].cells[cell as usize].value.borrow().clone();
                    frames[fi].cells[cell as usize] = Rc::new(VarCell::new(self.run, v));
                }
                RegOp::LoadGlobal(dst, sym) => {
                    let sym_ref = &frames[fi].chunk.syms[sym as usize];
                    let env_ref = frames[fi].env.as_ref();
                    let v = self.regvm_load_global(sym_ref, env_ref)?;
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::LoadModProp(callee_dst, recv_dst, mod_sym, prop_sym) => {
                    let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
                    let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
                    if self.initializing == 0 && frames[fi].env.is_none() {
                        let key = (
                            Rc::as_ptr(&self.scope) as usize,
                            Rc::as_ptr(m_ref) as *const u8 as usize,
                            Rc::as_ptr(p_ref) as *const u8 as usize,
                        );
                        if let Some((recv, prop)) = self.mod_prop_cache.get(&key) {
                            if matches!(recv, Value::Map(_)) {
                                crate::observe::escape(recv);
                                crate::observe::field(recv, p_ref);
                            }
                            let need_recv = !matches!(prop, Value::Func(f) if !f.uses_this);
                            self.reg_stack[base + recv_dst as usize] =
                                if need_recv { recv.clone() } else { Value::Undef };
                            self.reg_stack[base + callee_dst as usize] = prop.clone();
                            continue;
                        }
                    }
                    let env_ref = frames[fi].env.as_ref();
                    let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref)?;
                    self.reg_stack[base + recv_dst as usize] = recv;
                    self.reg_stack[base + callee_dst as usize] = callee;
                }
                RegOp::StoreGlobal(sym, src) => {
                    let sym_ref = &frames[fi].chunk.syms[sym as usize];
                    let env_ref = frames[fi].env.as_ref();
                    let v = self.reg_stack[base + src as usize].clone();
                    self.regvm_store_global(sym_ref, env_ref, v)?;
                }
                RegOp::TypeOfGlobal(dst, sym) => {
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
                        (Value::Str(x), Value::Str(y)) => {
                            if x.len() + y.len() <= crate::jsvalue::MAX_STRING_LENGTH {
                                let mut s = String::with_capacity(x.len() + y.len());
                                s.push_str(x);
                                s.push_str(y);
                                Value::string(s)
                            } else {
                                let mut buf = crate::jsvalue::StrBuf::from(x.to_string());
                                buf.append(y)?;
                                Value::string(buf.into_string())
                            }
                        }
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Add, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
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
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Sub, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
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
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Mul, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::Div(dst, a, b) => {
                    let va = self.reg_stack[base + a as usize].clone();
                    let vb = self.reg_stack[base + b as usize].clone();
                    self.reg_stack[base + dst as usize] = self.bin(BinOp::Div, &va, &vb)?;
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
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Mod, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::StrictEq(dst, a, b) => {
                    let eq = crate::jsvalue::strict_eq(
                        &self.reg_stack[base + a as usize],
                        &self.reg_stack[base + b as usize],
                    );
                    self.reg_stack[base + dst as usize] = Value::Bool(eq);
                }
                RegOp::StrictNe(dst, a, b) => {
                    let eq = crate::jsvalue::strict_eq(
                        &self.reg_stack[base + a as usize],
                        &self.reg_stack[base + b as usize],
                    );
                    self.reg_stack[base + dst as usize] = Value::Bool(!eq);
                }
                RegOp::Lt(dst, a, b) => {
                    let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                        (Value::Int(x), Value::Int(y)) => Value::Bool(x < y),
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Lt, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::Le(dst, a, b) => {
                    let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                        (Value::Int(x), Value::Int(y)) => Value::Bool(x <= y),
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Le, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::Gt(dst, a, b) => {
                    let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                        (Value::Int(x), Value::Int(y)) => Value::Bool(x > y),
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Gt, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::Ge(dst, a, b) => {
                    let res = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                        (Value::Int(x), Value::Int(y)) => Value::Bool(x >= y),
                        _ => {
                            let va = self.reg_stack[base + a as usize].clone();
                            let vb = self.reg_stack[base + b as usize].clone();
                            self.bin(BinOp::Ge, &va, &vb)?
                        }
                    };
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::InstanceOf(dst, a, b) => {
                    let fast = match (&self.reg_stack[base + a as usize], &self.reg_stack[base + b as usize]) {
                        (Value::Map(m), Value::Class(c)) => Some(m.class().is_some_and(|k| k.is_a(c))),
                        (_, Value::Class(_)) => Some(false),
                        (Value::Coll(c), Value::Native(n)) if &**n == "Map" => Some(!c.read().set),
                        (Value::Coll(c), Value::Native(n)) if &**n == "Set" => Some(c.read().set),
                        (_, Value::Native(n)) if matches!(&**n, "Map" | "Set") => Some(false),
                        _ => None,
                    };
                    if let Some(res) = fast {
                        self.reg_stack[base + dst as usize] = Value::Bool(res);
                    } else {
                        let va = self.reg_stack[base + a as usize].clone();
                        let vb = self.reg_stack[base + b as usize].clone();
                        self.reg_stack[base + dst as usize] = self.bin(BinOp::InstanceOf, &va, &vb)?;
                    }
                }
                RegOp::In(dst, key, obj) => {
                    let fast = match (
                        &self.reg_stack[base + key as usize],
                        &self.reg_stack[base + obj as usize],
                    ) {
                        (Value::Str(k), Value::Map(m)) if m.ext().is_none() => {
                            let o_ref = &self.reg_stack[base + obj as usize];
                            Some(m.read().contains_key(&**k) || crate::jsvalue::inherits(o_ref, k))
                        }
                        _ => None,
                    };
                    if let Some(res) = fast {
                        self.reg_stack[base + dst as usize] = Value::Bool(res);
                    } else {
                        let vk = self.reg_stack[base + key as usize].clone();
                        let vo = self.reg_stack[base + obj as usize].clone();
                        self.reg_stack[base + dst as usize] = self.bin(BinOp::In, &vk, &vo)?;
                    }
                }
                RegOp::Bin(dst, bop, a, b) => {
                    let va = self.reg_stack[base + a as usize].clone();
                    let vb = self.reg_stack[base + b as usize].clone();
                    self.reg_stack[base + dst as usize] = self.bin(bop, &va, &vb)?;
                }
                RegOp::Not(dst, src) => {
                    let b = !crate::jsvalue::truthy(&self.reg_stack[base + src as usize]);
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                }
                RegOp::Neg(dst, src) => {
                    let v = match &self.reg_stack[base + src as usize] {
                        Value::Int(i) if *i != 0 => Value::Int(-i),
                        other => {
                            let p = self.primitive(&other.clone(), false)?;
                            match p {
                                Value::Int(i) if i != 0 => Value::Int(-i),
                                p => crate::jsvalue::number(-crate::jsvalue::to_number(&p)),
                            }
                        }
                    };
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::Truthy(dst, src) => {
                    let b = crate::jsvalue::truthy(&self.reg_stack[base + src as usize]);
                    self.reg_stack[base + dst as usize] = Value::Bool(b);
                }
                RegOp::TypeOf(dst, src) => {
                    let t = crate::jsvalue::type_of(&self.reg_stack[base + src as usize]);
                    self.reg_stack[base + dst as usize] = Value::str(t);
                }
                RegOp::ToString(dst, src) => {
                    let v = match &self.reg_stack[base + src as usize] {
                        v @ (Value::Str(_) | Value::Frag(_) | Value::Token(..)) => v.clone(),
                        other => {
                            let p = self.primitive(&other.clone(), true)?;
                            Value::string(crate::jsvalue::to_string(&p))
                        }
                    };
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::Unary(dst, uop, src) => {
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
                }
                RegOp::IncReg(dst, target, delta, prefix) => {
                    const SAFE_INT: u64 = 1u64 << 53;
                    let t_idx = base + target as usize;
                    if let Value::Int(i) = self.reg_stack[t_idx]
                        && let Some(next) = i.checked_add(delta as i64).filter(|z| z.unsigned_abs() <= SAFE_INT)
                    {
                        self.reg_stack[t_idx] = Value::Int(next);
                        self.reg_stack[base + dst as usize] = Value::Int(if prefix { next } else { i });
                    } else {
                        let cur = self.reg_stack[t_idx].clone();
                        let p = self.primitive(&cur, false)?;
                        let n = crate::jsvalue::to_number(&p);
                        let next = crate::jsvalue::number(n + delta as f64);
                        self.reg_stack[t_idx] = next.clone();
                        self.reg_stack[base + dst as usize] = if prefix { next } else { crate::jsvalue::number(n) };
                    }
                }

                // ---- Properties, indexing & literals ----
                RegOp::GetAttr(dst, obj, sym) => {
                    let sym_ref = &frames[fi].chunk.syms[sym as usize];
                    let mut getter_call: Option<(Rc<Chunk>, Rc<crate::modules::Instance>, Option<Rc<Env>>, Value)> =
                        None;
                    let fast = match &self.reg_stack[base + obj as usize] {
                        Value::Map(m) => {
                            let recv = &self.reg_stack[base + obj as usize];
                            if m.ext().is_none() {
                                crate::observe::field(recv, sym_ref);
                                let val = match m.read().get(&**sym_ref) {
                                    Some(v) => v.clone(),
                                    None => crate::intrinsic::member(recv, sym_ref).unwrap_or(Value::Undef),
                                };
                                Some(val)
                            } else if let Some(v) = m.read().get(&**sym_ref) {
                                Some(v.clone())
                            } else {
                                let e = m.ext().unwrap();
                                if !e.hidden.borrow().contains_key(&**sym_ref)
                                    && e.class.private_members.is_empty()
                                    && let Some((owner, Value::Lambda(l, env))) = e.class.find(sym_ref, |c| &c.getters)
                                    && owner.private_members.is_empty()
                                    && !l.is_async
                                    && l.props.is_none()
                                    && !l.uses_super
                                    && l.self_name.is_none()
                                    && let Some(chunk) = l.reg.get_or_init(|| compile_lambda(&l))
                                {
                                    getter_call =
                                        Some((chunk.clone(), env.module.clone(), Some(env.clone()), recv.clone()));
                                }
                                None
                            }
                        }
                        Value::List(l) if &**sym_ref == "length" => Some(Value::Int(l.read().len() as i64)),
                        Value::Str(s) if &**sym_ref == "length" => Some(Value::Int(s.char_count() as i64)),
                        _ => None,
                    };
                    if let Some(v) = fast {
                        self.reg_stack[base + dst as usize] = v;
                    } else if let Some((chunk, module, env, recv)) = getter_call {
                        let new_base = base + frames[fi].chunk.num_regs as usize;
                        self.push_vm_frame(
                            frames,
                            chunk,
                            module,
                            env,
                            dst,
                            new_base,
                            Some((0, 0)),
                            None,
                            Some(recv),
                            None,
                            profiling,
                        )?;
                    } else {
                        let k = sym_ref.clone();
                        let o = self.reg_stack[base + obj as usize].clone();
                        let v = self.get_prop(&o, &k)?;
                        self.reg_stack[base + dst as usize] = v;
                    }
                }
                RegOp::GetAttrTokCheck(dst, obj, sym) => {
                    let k = frames[fi].chunk.syms[sym as usize].clone();
                    let o = self.reg_stack[base + obj as usize].clone();
                    let v = self.get_prop(&o, &k)?;
                    if matches!(v, Value::Undef) && !self.scope.contains("tok") {
                        return Err(format!("this tokenizer has no special token tok.{k}"));
                    }
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::SetAttr(obj, sym, val) => {
                    let sym_ref = &frames[fi].chunk.syms[sym as usize];
                    let fast_done = if let Value::Map(m) = &self.reg_stack[base + obj as usize]
                        && !m.is_frozen()
                        && (m.ext().is_none() || m.read().contains_key(&**sym_ref))
                    {
                        let v = self.reg_stack[base + val as usize].clone();
                        crate::value::note_write(&self.reg_stack[base + obj as usize], &v);
                        let mut w = m.write()?;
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
                        let k = sym_ref.clone();
                        let o = self.reg_stack[base + obj as usize].clone();
                        let v = self.reg_stack[base + val as usize].clone();
                        self.set_prop_value(&o, &k, v)?;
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
                                r.get(*i as usize).cloned().unwrap_or(Value::Undef)
                            } else {
                                Value::Undef
                            })
                        }
                        (Value::Map(m), Value::Str(k)) if m.ext().is_none() => {
                            let recv = &self.reg_stack[base + obj as usize];
                            crate::observe::field(recv, k);
                            let val = match m.read().get(&**k) {
                                Some(v) => v.clone(),
                                None => crate::intrinsic::member(recv, k).unwrap_or(Value::Undef),
                            };
                            Some(val)
                        }
                        _ => None,
                    };
                    if let Some(v) = fast {
                        self.reg_stack[base + dst as usize] = v;
                    } else {
                        let o = self.reg_stack[base + obj as usize].clone();
                        let k = self.reg_stack[base + key as usize].clone();
                        let v = self.get_dynamic(&o, &k)?;
                        self.reg_stack[base + dst as usize] = v;
                    }
                }
                RegOp::SetIndex(obj, key, val) => {
                    let o = self.reg_stack[base + obj as usize].clone();
                    let k = self.reg_stack[base + key as usize].clone();
                    let v = self.reg_stack[base + val as usize].clone();
                    self.set_index_value(&o, &k, v)?;
                }
                RegOp::OptCheck(obj, short_pc) => {
                    if matches!(self.reg_stack[base + obj as usize], Value::None | Value::Undef) {
                        frames[fi].pc = short_pc as usize;
                    }
                }
                RegOp::MakeList(dst, start, len) => {
                    let s = base + start as usize;
                    let n = len as usize;
                    let mut v = Vec::with_capacity(n);
                    for i in 0..n {
                        v.push(std::mem::replace(&mut self.reg_stack[s + i], Value::Undef));
                    }
                    self.reg_stack[base + dst as usize] = Value::list(v);
                }
                RegOp::MakeListSpread(dst, plan_idx) => {
                    let plan = &frames[fi].chunk.spreads[plan_idx as usize];
                    let start = base + plan.start as usize;
                    let flags = plan.flags.clone();
                    let mut v = Vec::with_capacity(flags.len());
                    for (i, is_spread) in flags.into_iter().enumerate() {
                        let item = self.reg_stack[start + i].clone();
                        if is_spread {
                            match item {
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
                }
                RegOp::MakeMap(dst, start, pairs) => {
                    let s = base + start as usize;
                    let mut m = Map::default();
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
                }
                RegOp::MakeMapSpread(dst, plan_idx) => {
                    let plan = &frames[fi].chunk.map_spreads[plan_idx as usize];
                    let mut r = base + plan.start as usize;
                    let is_spread = plan.is_spread.clone();
                    let mut m = Map::default();
                    for sp in is_spread {
                        if sp {
                            let val = self.reg_stack[r].clone();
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
                            let k = self.reg_stack[r].clone();
                            let v = self.reg_stack[r + 1].clone();
                            r += 2;
                            let k: Rc<str> = match k {
                                Value::Str(st) => st.to_rc(),
                                other => Rc::from(crate::jsvalue::to_string(&self.primitive(&other, true)?)),
                            };
                            crate::jsvalue::obj_insert(&mut m, k, v);
                        }
                    }
                    self.reg_stack[base + dst as usize] = Value::map(m);
                }
                RegOp::Template(dst, start, len) => {
                    let s = base + start as usize;
                    let mut out = crate::jsvalue::StrBuf::default();
                    for i in 0..len as usize {
                        match &self.reg_stack[s + i] {
                            Value::Str(t) => out.append(t)?,
                            Value::Frag(_) | Value::Token(..) => {
                                return Err(
                                    "template literal holds a token or fragment: use p`...` to build prompt content"
                                        .into(),
                                );
                            }
                            other => out.append(&crate::jsvalue::to_string(other))?,
                        }
                    }
                    self.reg_stack[base + dst as usize] = Value::string(out.into_string());
                }
                RegOp::MakeClosure(dst, lam_idx, cap_idx) => {
                    let lambda = frames[fi].chunk.lambdas[lam_idx as usize].clone();
                    let spec = &frames[fi].chunk.captures[cap_idx as usize];
                    let mut locals = Vec::with_capacity(spec.slots.len() + spec.outer_names.len());
                    for (name, slot) in &spec.slots {
                        match *slot {
                            LocalSlot::Cell(c) => locals.push((name.clone(), frames[fi].cells[c as usize].clone())),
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

                // ---- Fast array push ----
                RegOp::ListPushReg(dst, list_reg, arg_base, argc) => {
                    let l_idx = base + list_reg as usize;
                    if let Value::List(l) = self.reg_stack[l_idx].clone() {
                        let a_start = base + arg_base as usize;
                        let count = argc as usize;
                        let new_len = {
                            let mut w = l.write()?;
                            if count > 1 {
                                crate::jsvalue::bulk_array(w.len() + count)?;
                            }
                            for i in 0..count {
                                let v = std::mem::replace(&mut self.reg_stack[a_start + i], Value::Undef);
                                crate::value::note_write(&self.reg_stack[l_idx], &v);
                                w.push(v);
                            }
                            w.len()
                        };
                        self.reg_stack[base + dst as usize] = Value::Int(new_len as i64);
                    } else {
                        let recv = self.reg_stack[l_idx].clone();
                        let a_start = base + arg_base as usize;
                        let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
                        let res = self.method(&recv, "push", args)?;
                        self.reg_stack[base + dst as usize] = res;
                    }
                }
                RegOp::ListPushCell(dst, cell_idx, arg_base, argc) => {
                    let recv = frames[fi].cells[cell_idx as usize].value.borrow().clone();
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
                        let a_start = base + arg_base as usize;
                        let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
                        let res = self.method(&recv, "push", args)?;
                        self.reg_stack[base + dst as usize] = res;
                    }
                }

                // ---- Calls (with direct VM-to-VM push & ultra-hot builtin inline paths) ----
                RegOp::CallGlobal(dst, sym, arg_base, argc) => {
                    let sym = frames[fi].chunk.syms[sym as usize].clone();
                    self.regvm_call_global(
                        frames,
                        fi,
                        dst,
                        &sym,
                        Some((base + arg_base as usize, argc as usize)),
                        None,
                        profiling,
                    )?;
                }
                RegOp::CallGlobalSpread(dst, sym, plan_idx) => {
                    let sym = frames[fi].chunk.syms[sym as usize].clone();
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    self.regvm_call_global(frames, fi, dst, &sym, None, Some(args), profiling)?;
                }
                RegOp::Call(dst, callee_reg, arg_base, argc) => {
                    let callee = self.reg_stack[base + callee_reg as usize].clone();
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
                }
                RegOp::CallModMethod(dst, mod_sym, prop_sym, arg_base, argc) => {
                    // Ultra-hot zero-clone fast path when `(scope, mod_sym, prop_sym)` hits
                    // `mod_prop_cache` with a compiled non-`this` function (every `J.*` call!).
                    let m_ref = &frames[fi].chunk.syms[mod_sym as usize];
                    let p_ref = &frames[fi].chunk.syms[prop_sym as usize];
                    if self.initializing == 0 && frames[fi].env.is_none() {
                        let key = (
                            Rc::as_ptr(&self.scope) as usize,
                            Rc::as_ptr(m_ref) as *const u8 as usize,
                            Rc::as_ptr(p_ref) as *const u8 as usize,
                        );
                        if let Some((recv, Value::Func(f))) = self.mod_prop_cache.get(&key)
                            && !f.is_async
                            && f.props.is_none()
                            && !f.uses_this
                        {
                            if matches!(recv, Value::Map(_)) {
                                crate::observe::escape(recv);
                                crate::observe::field(recv, p_ref);
                            }
                            if let Some(chunk) = f.reg.get_or_init(|| compile_func(f)) {
                                let chunk = chunk.clone();
                                let module = f.module.clone();
                                let new_base = base + frames[fi].chunk.num_regs as usize;
                                self.push_vm_frame(
                                    frames,
                                    chunk,
                                    module,
                                    None,
                                    dst,
                                    new_base,
                                    Some((base + arg_base as usize, argc as usize)),
                                    None,
                                    None,
                                    None,
                                    profiling,
                                )?;
                                continue;
                            }
                        }
                    }
                    let env_ref = frames[fi].env.as_ref();
                    let (recv, callee) = self.regvm_load_mod_prop(m_ref, p_ref, env_ref)?;
                    if !callee.is_callable() {
                        return Err(crate::interp::not_a_function_msg(&recv, p_ref));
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
                    )?;
                }
                RegOp::CallMethod(dst, obj_reg, sym, arg_base, argc) => {
                    let sym_ref = &frames[fi].chunk.syms[sym as usize];
                    let a_start = base + arg_base as usize;
                    let ac = argc as usize;
                    // Inline fast paths for ultra-hot non-shadowable native methods & plain-object dispatch.
                    let fast_map_callee = match &self.reg_stack[base + obj_reg as usize] {
                        Value::Native(n) if &**n == "Array" && &**sym_ref == "isArray" => {
                            let is_arr = ac > 0 && matches!(self.reg_stack[a_start], Value::List(_));
                            self.reg_stack[base + dst as usize] = Value::Bool(is_arr);
                            continue;
                        }
                        Value::Str(s) if ac == 1 => match (&**sym_ref, &self.reg_stack[a_start]) {
                            ("includes", Value::Str(sub)) => {
                                let b = s.contains(&**sub);
                                self.reg_stack[base + dst as usize] = Value::Bool(b);
                                continue;
                            }
                            ("startsWith", Value::Str(sub)) => {
                                let b = s.starts_with(&**sub);
                                self.reg_stack[base + dst as usize] = Value::Bool(b);
                                continue;
                            }
                            ("endsWith", Value::Str(sub)) => {
                                let b = s.ends_with(&**sub);
                                self.reg_stack[base + dst as usize] = Value::Bool(b);
                                continue;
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
                                continue;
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
                                        continue;
                                    }
                                }
                            }
                            None
                        }
                        Value::Map(m) if &**sym_ref == "call" && m.read().contains_key("__machine") => {
                            let role = m.read()["__machine"].clone();
                            let args = self.reg_stack[a_start..a_start + ac].to_vec();
                            let res = self.machine_call(role, args)?;
                            self.reg_stack[base + dst as usize] = res;
                            continue;
                        }
                        Value::Map(m) if m.ext().is_none() => {
                            crate::observe::field(&self.reg_stack[base + obj_reg as usize], sym_ref);
                            m.read().get(&**sym_ref).cloned()
                        }
                        _ => None,
                    };
                    if let Some(callee) = fast_map_callee {
                        let recv = self.reg_stack[base + obj_reg as usize].clone();
                        if !callee.is_callable() {
                            return Err(crate::interp::not_a_function_msg(&recv, sym_ref));
                        }
                        self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling)?;
                        continue;
                    }
                    let method_name = sym_ref.clone();
                    let recv = self.reg_stack[base + obj_reg as usize].clone();
                    let callee = self.get_prop(&recv, &method_name)?;
                    if !callee.is_callable() {
                        return Err(crate::interp::not_a_function_msg(&recv, &method_name));
                    }
                    self.regvm_dispatch_call(frames, fi, dst, callee, Some(recv), a_start, ac, profiling)?;
                }
                RegOp::CallWithRecv(dst, callee_reg, recv_reg, arg_base, argc) => {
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
                    )?;
                }
                RegOp::CallSpread(dst, callee_reg, plan_idx) => {
                    let callee = self.reg_stack[base + callee_reg as usize].clone();
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    self.regvm_dispatch_call_vec(frames, fi, dst, callee, None, args, profiling)?;
                }
                RegOp::CallWithRecvSpread(dst, callee_reg, recv_reg, plan_idx) => {
                    let callee = self.reg_stack[base + callee_reg as usize].clone();
                    let recv = self.reg_stack[base + recv_reg as usize].clone();
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)?;
                }
                RegOp::CallMethodSpread(dst, obj_reg, sym, plan_idx) => {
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
                        continue;
                    }
                    let callee = self.get_prop(&recv, &method_name)?;
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    if !callee.is_callable() {
                        return Err(crate::interp::not_a_function_msg(&recv, &method_name));
                    }
                    self.regvm_dispatch_call_vec(frames, fi, dst, callee, Some(recv), args, profiling)?;
                }
                RegOp::OptCall(dst, callee_reg, arg_base, argc, short_pc) => {
                    let callee = self.reg_stack[base + callee_reg as usize].clone();
                    if matches!(callee, Value::None | Value::Undef) {
                        frames[fi].pc = short_pc as usize;
                    } else {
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
                    }
                }
                RegOp::OptCallMethod(dst, obj_reg, sym, arg_base, argc, short_pc) => {
                    let method_name = frames[fi].chunk.syms[sym as usize].clone();
                    let recv = self.reg_stack[base + obj_reg as usize].clone();
                    let callee = self.get_prop(&recv, &method_name)?;
                    if matches!(callee, Value::None | Value::Undef) {
                        frames[fi].pc = short_pc as usize;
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
                        )?;
                    }
                }
                RegOp::New(dst, ctor_reg, arg_base, argc) => {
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
                                continue;
                            }
                            Some(Value::Lambda(l, env))
                                if !l.is_async && l.props.is_none() && !l.uses_super && l.self_name.is_none() =>
                            {
                                if let Some(chunk) = l.reg.get_or_init(|| compile_lambda(l)) {
                                    let chunk = chunk.clone();
                                    let module = env.module.clone();
                                    let env = env.clone();
                                    let new_base = base + frames[fi].chunk.num_regs as usize;
                                    self.push_vm_frame(
                                        frames,
                                        chunk,
                                        module,
                                        Some(env),
                                        dst,
                                        new_base,
                                        Some((a_start, ac)),
                                        None,
                                        Some(obj.clone()),
                                        Some(obj),
                                        profiling,
                                    )?;
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                    let ctor = self.reg_stack[base + ctor_reg as usize].clone();
                    let args = self.reg_stack[a_start..a_start + ac].to_vec();
                    let res = self.construct_value(&ctor, args)?;
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::NewSpread(dst, ctor_reg, plan_idx) => {
                    let ctor = self.reg_stack[base + ctor_reg as usize].clone();
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    let res = self.construct_value(&ctor, args)?;
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::MutateVal(dst, recv_reg, sym, arg_base, argc) => {
                    let name = frames[fi].chunk.syms[sym as usize].clone();
                    let recv = self.reg_stack[base + recv_reg as usize].clone();
                    let a_start = base + arg_base as usize;
                    let args = self.reg_stack[a_start..a_start + argc as usize].to_vec();
                    let res = self.mutate_value(&recv, &name, args)?;
                    self.reg_stack[base + dst as usize] = res;
                }
                RegOp::MutateValSpread(dst, recv_reg, sym, plan_idx) => {
                    let name = frames[fi].chunk.syms[sym as usize].clone();
                    let recv = self.reg_stack[base + recv_reg as usize].clone();
                    let args = self.collect_spread_args(frames, fi, plan_idx)?;
                    let res = self.mutate_value(&recv, &name, args)?;
                    self.reg_stack[base + dst as usize] = res;
                }

                // ---- Iteration & destructuring ----
                RegOp::Keys(dst, src) => {
                    let v = self.reg_stack[base + src as usize].clone();
                    let keys = self.eval_keys(&v)?;
                    self.reg_stack[base + dst as usize] = keys;
                }
                RegOp::IterInit(slot, src) => {
                    let v = self.reg_stack[base + src as usize].clone();
                    frames[fi].iters[slot as usize] = Some(IterState::new(v)?);
                }
                RegOp::IterNext(slot, dst, end_pc) => {
                    if let Some(v) = frames[fi].iters[slot as usize].as_mut().and_then(IterState::next) {
                        self.reg_stack[base + dst as usize] = v;
                    } else {
                        frames[fi].pc = end_pc as usize;
                    }
                }
                RegOp::IterEnd(slot) => {
                    frames[fi].iters[slot as usize] = None;
                }
                RegOp::ToArray(dst, src) => {
                    let v = self.reg_stack[base + src as usize].clone();
                    let list = match v {
                        Value::List(_) => v,
                        other => Value::list(crate::interp::iterate(&other)?),
                    };
                    self.reg_stack[base + dst as usize] = list;
                }
                RegOp::SpreadSnap(dst, src) => {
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
                }
                RegOp::SliceFrom(dst, list_reg, start) => {
                    let v = match &self.reg_stack[base + list_reg as usize] {
                        Value::List(l) => {
                            let r = l.read();
                            let s = (start as usize).min(r.len());
                            Value::list(r[s..].to_vec())
                        }
                        _ => Value::list(vec![]),
                    };
                    self.reg_stack[base + dst as usize] = v;
                }
                RegOp::RequireObj(src) => {
                    if matches!(self.reg_stack[base + src as usize], Value::None | Value::Undef) {
                        return Err("TypeError: Cannot destructure property of undefined or null".into());
                    }
                }
                RegOp::ObjectRest(dst, src, keys_base, n_keys) => {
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

                // ---- Control flow ----
                RegOp::Jump(target) => {
                    frames[fi].pc = target as usize;
                }
                RegOp::JumpBack(target) => {
                    let cost = (pc.saturating_sub(target as usize) + 2) as u64;
                    self.spend_n(cost)?;
                    frames[fi].pc = target as usize;
                }
                RegOp::JumpIfFalsy(r, target) => {
                    if !crate::jsvalue::truthy(&self.reg_stack[base + r as usize]) {
                        frames[fi].pc = target as usize;
                    }
                }
                RegOp::JumpIfTruthy(r, target) => {
                    if crate::jsvalue::truthy(&self.reg_stack[base + r as usize]) {
                        frames[fi].pc = target as usize;
                    }
                }
                RegOp::JumpIfPresent(r, target) => {
                    if !matches!(self.reg_stack[base + r as usize], Value::None | Value::Undef) {
                        frames[fi].pc = target as usize;
                    }
                }
                RegOp::JumpIfNotUndef(r, target) => {
                    if !matches!(self.reg_stack[base + r as usize], Value::Undef) {
                        frames[fi].pc = target as usize;
                    }
                }
                RegOp::Line(n) => {
                    frames[fi].line = n;
                    self.line = n;
                }
                RegOp::Throw(r) => {
                    let val = self.reg_stack[base + r as usize].clone();
                    return Err(self.throw_value(val));
                }
                RegOp::Return(r) => {
                    let mut val = std::mem::replace(&mut self.reg_stack[base + r as usize], Value::Undef);
                    let popped = frames.pop().unwrap();
                    if let Some(obj) = popped.ctor_this
                        && !matches!(val, Value::Map(_) | Value::List(_) | Value::Coll(_))
                    {
                        val = obj;
                    }
                    if let Some(started) = popped.profile_start
                        && let Some(name) = &popped.chunk.name
                    {
                        crate::interp::profile_pop_frame(name, started.elapsed().as_nanos() as u64);
                    }
                    self.reg_stack.truncate(popped.base);
                    if let Some(parent) = frames.last() {
                        if !Rc::ptr_eq(&self.scope, &parent.module) {
                            self.scope = parent.module.clone();
                        }
                        self.line = parent.line;
                        self.reg_stack[parent.base + popped.dst as usize] = val;
                    } else {
                        return Ok(val);
                    }
                }
            }
        }
    }

    fn collect_spread_args(&mut self, frames: &[VmFrame], fi: usize, plan_idx: u16) -> RResult<Vec<Value>> {
        let plan = &frames[fi].chunk.spreads[plan_idx as usize];
        let start = frames[fi].base + plan.start as usize;
        let flags = plan.flags.clone();
        let mut args = Vec::with_capacity(flags.len());
        for (i, is_spread) in flags.into_iter().enumerate() {
            let item = self.reg_stack[start + i].clone();
            if is_spread {
                let items = crate::interp::iterate(&item)?;
                crate::jsvalue::bulk_array(args.len() + items.len())?;
                args.extend(items);
            } else {
                args.push(item);
            }
        }
        Ok(args)
    }

    /// Resolve and invoke a non-local call `sym(args...)`, matching `Interp::call` resolution
    /// order: captured `env.locals` -> module/const/global/intrinsic (via `mod_cache`) ->
    /// platform `builtin(sym, args)`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn regvm_call_global(
        &mut self,
        frames: &mut Vec<VmFrame>,
        fi: usize,
        dst: u16,
        sym: &Sym,
        arg_src: Option<(usize, usize)>,
        arg_vec: Option<Vec<Value>>,
        profiling: bool,
    ) -> RResult<()> {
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
        if !Rc::ptr_eq(&self.scope, &frames[fi].module) {
            self.scope = frames[fi].module.clone();
        }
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
        // Ultra-hot inline native fast paths (zero Vec allocation!).
        if let Value::Native(ref n) = callee
            && n.owner.is_none()
        {
            match &**n {
                "isPlainObject" => {
                    let b = argc > 0 && matches!(self.reg_stack[arg_start], Value::Map(_));
                    self.reg_stack[frames[fi].base + dst as usize] = Value::Bool(b);
                    return Ok(());
                }
                "Array.isArray" => {
                    let b = argc > 0 && matches!(self.reg_stack[arg_start], Value::List(_));
                    self.reg_stack[frames[fi].base + dst as usize] = Value::Bool(b);
                    return Ok(());
                }
                "Object.keys" if argc > 0 => {
                    if let Value::Map(m) = &self.reg_stack[arg_start] {
                        let keys: Vec<Value> = m.read().keys().map(|k| Value::Str(k.clone().into())).collect();
                        self.reg_stack[frames[fi].base + dst as usize] = Value::list(keys);
                        return Ok(());
                    }
                }
                "Object.values" if argc > 0 => {
                    if let Value::Map(m) = &self.reg_stack[arg_start] {
                        let vals: Vec<Value> = m.read().values().cloned().collect();
                        self.reg_stack[frames[fi].base + dst as usize] = Value::list(vals);
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        // Direct VM-to-VM call for compiled Func / Lambda / Method (zero Rust recursion, zero Vec!).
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
                        Some((arg_start, argc)),
                        None,
                        receiver,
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
                        Some((arg_start, argc)),
                        None,
                        receiver,
                        None,
                        profiling,
                    );
                }
            }
            Value::Method(ref m) if m.home.private_members.is_empty() => {
                if let Value::Lambda(ref l, ref env) = m.function
                    && !l.is_async
                    && l.props.is_none()
                    && !l.uses_super
                    && l.self_name.is_none()
                    && let Some(chunk) = l.reg.get_or_init(|| compile_lambda(l))
                {
                    return self.push_vm_frame(
                        frames,
                        chunk.clone(),
                        env.module.clone(),
                        Some(env.clone()),
                        dst,
                        new_base,
                        Some((arg_start, argc)),
                        None,
                        receiver,
                        None,
                        profiling,
                    );
                }
            }
            _ => {}
        }
        // General fallback (builtins, intrinsic methods, async/JSX/class/bound functions).
        let args = self.reg_stack[arg_start..arg_start + argc].to_vec();
        let saved_depth = self.depth;
        self.depth += frames.len();
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.depth = saved_depth;
        if !Rc::ptr_eq(&self.scope, &frames[fi].module) {
            self.scope = frames[fi].module.clone();
        }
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
                        profiling,
                    );
                }
            }
            _ => {}
        }
        let saved_depth = self.depth;
        self.depth += frames.len();
        let res = if let Some(recv) = receiver {
            self.call_with_receiver(&callee, recv, args)
        } else {
            self.call_value(&callee, args)
        };
        self.depth = saved_depth;
        if !Rc::ptr_eq(&self.scope, &frames[fi].module) {
            self.scope = frames[fi].module.clone();
        }
        self.reg_stack[frames[fi].base + dst as usize] = res?;
        Ok(())
    }
}
