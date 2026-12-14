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
use crate::value::Value;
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

mod compile;
mod exec;

pub(crate) use compile::{compile_func, compile_lambda};
pub(crate) use exec::VmFramePool;
