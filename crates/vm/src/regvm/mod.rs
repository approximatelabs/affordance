//! Register bytecode compiler and iterative VM for TSX functions, lambdas, and initializers.
//!
//! Compiles every function, lambda, and module initializer into compact register instructions with
//! O(1) lexical local slots (plain registers for non-captured locals, `VarCell` slots for
//! closure-captured locals), inline IIFE lowering, reusable contiguous register windows,
//! iterative VM-to-VM calls, and single-frame `async`/`await` suspension.

use crate::ast::*;
use crate::value::Value;
use std::rc::Rc;

/// JavaScript `typeof` tag for fused type checks (`typeof x === "string"`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsType {
    Undefined,
    Boolean,
    Number,
    String,
    Function,
    Object,
}

impl JsType {
    pub(crate) fn from_str(s: &str) -> Option<Self> {
        match s {
            "undefined" => Some(Self::Undefined),
            "boolean" => Some(Self::Boolean),
            "number" => Some(Self::Number),
            "string" => Some(Self::String),
            "function" => Some(Self::Function),
            "object" => Some(Self::Object),
            _ => None,
        }
    }
}

/// Exact equivalent of `crate::jsvalue::type_of(v) == ty` without allocating or comparing strings.
#[inline]
pub(crate) fn value_is_type(v: &Value, ty: JsType) -> bool {
    match ty {
        JsType::Undefined => matches!(v, Value::Undef),
        JsType::Boolean => matches!(v, Value::Bool(_)),
        JsType::Number => matches!(v, Value::Int(_) | Value::BigInt(_) | Value::Float(_)),
        JsType::String => matches!(v, Value::Str(_)),
        JsType::Function => match v {
            Value::Native(n) => !n.is_namespace(),
            Value::Method(_)
            | Value::Lambda(..)
            | Value::Func(_)
            | Value::Setter(_)
            | Value::Bound(_)
            | Value::Class(_) => true,
            _ => false,
        },
        JsType::Object => match v {
            Value::Native(n) => n.is_namespace(),
            Value::None
            | Value::List(_)
            | Value::Map(_)
            | Value::Coll(_)
            | Value::Regex(_)
            | Value::Frag(_)
            | Value::Token(..)
            | Value::Promise(_) => true,
            _ => false,
        },
    }
}

/// Ultra-hot native builtins dispatched inline from an IC slot with zero `Vec` allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FastNative {
    IsPlainObject,
    IsArray,
    ObjectKeys,
    ObjectValues,
    ObjectAssign,
    JinjaT,
    JinjaEq,
    JinjaAttr,
    JinjaItem,
    JinjaHas,
    JinjaAdd,
    JinjaSub,
    JinjaLt,
    JinjaLe,
    JinjaGt,
    JinjaGe,
    JinjaTest,
    JinjaSetAttr,
    JinjaIter,
    JinjaStr,
    JinjaConcat,
    JinjaJoin,
    JinjaCall,
    JinjaLen,
    JinjaKw,
    JinjaNamespace,
    JinjaLoop,
    JinjaDict,
    JinjaSlice,
    JinjaNeg,
    JinjaFilter,
    JinjaUnpack,
    JinjaData,
}

impl FastNative {
    #[inline]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "isPlainObject" => Some(Self::IsPlainObject),
            "Array.isArray" => Some(Self::IsArray),
            "Object.keys" => Some(Self::ObjectKeys),
            "Object.values" => Some(Self::ObjectValues),
            "Object.assign" => Some(Self::ObjectAssign),
            "\0jinja_t" => Some(Self::JinjaT),
            "\0jinja_eq" => Some(Self::JinjaEq),
            "\0jinja_attr" => Some(Self::JinjaAttr),
            "\0jinja_item" => Some(Self::JinjaItem),
            "\0jinja_has" => Some(Self::JinjaHas),
            "\0jinja_add" => Some(Self::JinjaAdd),
            "\0jinja_sub" => Some(Self::JinjaSub),
            "\0jinja_lt" => Some(Self::JinjaLt),
            "\0jinja_le" => Some(Self::JinjaLe),
            "\0jinja_gt" => Some(Self::JinjaGt),
            "\0jinja_ge" => Some(Self::JinjaGe),
            "\0jinja_test" => Some(Self::JinjaTest),
            "\0jinja_setattr" => Some(Self::JinjaSetAttr),
            "\0jinja_iter" => Some(Self::JinjaIter),
            "\0jinja_str" => Some(Self::JinjaStr),
            "\0jinja_concat" => Some(Self::JinjaConcat),
            "\0jinja_join" => Some(Self::JinjaJoin),
            "\0jinja_call" => Some(Self::JinjaCall),
            "\0jinja_len" => Some(Self::JinjaLen),
            "\0jinja_kw" => Some(Self::JinjaKw),
            "\0jinja_namespace" => Some(Self::JinjaNamespace),
            "\0jinja_loop" => Some(Self::JinjaLoop),
            "\0jinja_dict" => Some(Self::JinjaDict),
            "\0jinja_slice" => Some(Self::JinjaSlice),
            "\0jinja_neg" => Some(Self::JinjaNeg),
            "\0jinja_filter" => Some(Self::JinjaFilter),
            "\0jinja_unpack" => Some(Self::JinjaUnpack),
            "\0jinja_data" => Some(Self::JinjaData),
            _ => None,
        }
    }
    pub(crate) fn as_name(self) -> &'static str {
        match self {
            Self::IsPlainObject => "isPlainObject",
            Self::IsArray => "Array.isArray",
            Self::ObjectKeys => "Object.keys",
            Self::ObjectValues => "Object.values",
            Self::ObjectAssign => "Object.assign",
            Self::JinjaT => "\0jinja_t",
            Self::JinjaEq => "\0jinja_eq",
            Self::JinjaAttr => "\0jinja_attr",
            Self::JinjaItem => "\0jinja_item",
            Self::JinjaHas => "\0jinja_has",
            Self::JinjaAdd => "\0jinja_add",
            Self::JinjaSub => "\0jinja_sub",
            Self::JinjaLt => "\0jinja_lt",
            Self::JinjaLe => "\0jinja_le",
            Self::JinjaGt => "\0jinja_gt",
            Self::JinjaGe => "\0jinja_ge",
            Self::JinjaTest => "\0jinja_test",
            Self::JinjaSetAttr => "\0jinja_setattr",
            Self::JinjaIter => "\0jinja_iter",
            Self::JinjaStr => "\0jinja_str",
            Self::JinjaConcat => "\0jinja_concat",
            Self::JinjaJoin => "\0jinja_join",
            Self::JinjaCall => "\0jinja_call",
            Self::JinjaLen => "\0jinja_len",
            Self::JinjaKw => "\0jinja_kw",
            Self::JinjaNamespace => "\0jinja_namespace",
            Self::JinjaLoop => "\0jinja_loop",
            Self::JinjaDict => "\0jinja_dict",
            Self::JinjaSlice => "\0jinja_slice",
            Self::JinjaNeg => "\0jinja_neg",
            Self::JinjaFilter => "\0jinja_filter",
            Self::JinjaUnpack => "\0jinja_unpack",
            Self::JinjaData => "\0jinja_data",
        }
    }
}

/// One per-site inline cache entry for a `(Chunk, Module)` pair within a run.
#[derive(Clone, Default)]
pub(crate) enum IcEntry {
    #[default]
    Empty,
    /// Frozen non-local value (`LoadGlobal`).
    Val(Value),
    /// Pre-resolved compiled non-`this` function for direct `CallGlobal` / `CallModMethod`.
    CompiledFunc {
        chunk: Rc<Chunk>,
        module: Rc<crate::modules::Instance>,
        ic_id: usize,
        recv: Option<Value>,
    },
    /// Pre-resolved `Value::Func` (non-`this`) for `LoadModProp` (skips `recv` clone).
    ModFunc { func: Value, recv: Option<Value> },
    /// Pre-resolved ultra-hot native builtin (`Array.isArray`, `isPlainObject`, `Object.keys`, `Object.values`).
    FastNative(FastNative),
    /// Frozen `(recv, prop)` fallback pair.
    ModPair(Value, Value),
}

/// Per-run dense inline-cache arena shared by all `regvm` frames in one `Interp`.
#[derive(Default)]
pub(crate) struct IcStore {
    pub(crate) arena: Vec<Vec<IcEntry>>,
    pub(crate) map: crate::hash::HashMap<(u64, u64), usize>,
}

impl Clone for IcStore {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl IcStore {
    #[inline]
    pub(crate) fn get_or_alloc(&mut self, chunk_id: u64, scope_id: u64, num_ic: u16) -> usize {
        if num_ic == 0 {
            return usize::MAX;
        }
        let key = (chunk_id, scope_id);
        if let Some(&id) = self.map.get(&key) {
            return id;
        }
        let id = self.arena.len();
        self.arena.push(vec![IcEntry::Empty; num_ic as usize]);
        self.map.insert(key, id);
        id
    }
}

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
    LoadGlobal(u16, u16, u16),
    LoadModProp(u16, u16, u16, u16, u16),
    PrepModMethod(u16, u16, u16, u16, u16),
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
    IsType(u16, u16, JsType),
    ToString(u16, u16),
    Unary(u16, UnaryOp, u16),
    IncReg(u16, u16, i8, bool),

    // ---- Properties, indexing & literals ----
    GetAttr(u16, u16, u16),
    GetAttrTokCheck(u16, u16, u16),
    SetAttr(u16, u16, u16),
    GetIndex(u16, u16, u16),
    GetIndexConst(u16, u16, u16),
    SetIndex(u16, u16, u16),
    RestLen(u16),
    RestGet(u16, u16),
    RestGetConst(u16, u16),
    RestToList(u16),
    CallRest(u16, u16),
    TailCallRest(u16),
    OptCheck(u16, u32),
    MakeList(u16, u16, u16),
    MakeListSpread(u16, u16),
    MakeMap(u16, u16, u16),
    MakeMapSpread(u16, u16),
    Template(u16, u16, u16),
    MakeClosure(u16, u16, u16),
    MakeClass(u16, u16, u16, u16, bool),

    // ---- Props, harness & JSX markup ----
    RequirePropObj(u16, u16),
    GetPropDestr(u16, u16, u16),
    CallHarness(u16, u16, u16, u16),
    CallHarnessSpread(u16, u16, u16),
    FragNew(u16),
    FragPushStatic(u16, u16),
    FragPushChild(u16, u16),
    FragPushVal(u16, u16),
    FragPushDynSpecial(u16, u16),
    FragPushTokId(u16, u16),
    FragFinish(u16, u16),
    ResolveComponent(u16, u16, u16),
    ElemOpenCall(u16, u16, u16, u16, u16, u32),
    ElemOpenBuiltin(u16, u16, u16, u16, u32),
    ElemClose(u16, u16, u16),
    MountOpen(u16, u16, u16, u16),
    MountClose(u16, u16, u16),

    // ---- Private members & super ----
    GetPrivate(u16, u16, u16),
    SetPrivate(u16, u16, u16),
    CallPrivateMethod(u16, u16, u16, u16, u16),
    CallPrivateMethodSpread(u16, u16, u16, u16),
    SuperCall(u16, u16, u16),
    SuperCallSpread(u16, u16),
    SuperGet(u16, u16),
    SuperMethod(u16, u16, u16, u16),
    SuperMethodSpread(u16, u16, u16),

    // ---- Calls & mutations ----
    Call(u16, u16, u16, u16),
    CallGlobal(u16, u16, u16, u16, u16),
    CallGlobalSpread(u16, u16, u16),
    CallModMethod(u16, u16, u16, u16, u16, u16),
    CallModProp(u16, u16, u16, u16, u16, u16),
    /// Fused `J.call(J.attr(obj, "get"), key [, def])` (`def == u16::MAX` when omitted).
    JinjaDictGet(u16, u16, u16, u16, u16, u16),
    /// Fused `J.setattr(ns, key, J.add([J.slice(]J.attr(ns, key)[, undef, -1, undef)], rhs))`.
    JinjaNsAppend(u16, u16, u16, u16, u16, u8),
    CallMethod(u16, u16, u16, u16, u16),
    CallWithRecv(u16, u16, u16, u16, u16),
    CallSpread(u16, u16, u16),
    CallMethodSpread(u16, u16, u16, u16),
    CallWithRecvSpread(u16, u16, u16, u16),
    OptCall(u16, u16, u16, u16, u32),
    OptCallSpread(u16, u16, u16, u32),
    OptCallWithRecv(u16, u16, u16, u16, u16, u32),
    OptCallWithRecvSpread(u16, u16, u16, u16, u32),
    ArrayFill(u16, u16, u16, u16, u16, bool),
    ArrayFillSpread(u16, u16, u16, u16, bool),
    New(u16, u16, u16, u16),
    NewSpread(u16, u16, u16),
    ListPushReg(u16, u16, u16, u16),
    ListPushCell(u16, u16, u16, u16),
    PrepListPush(u16, u16),
    ListPushOrCall(u16, u16, u16, u16, u16),
    MutateVal(u16, u16, u16, u16, u16),
    MutateValSpread(u16, u16, u16, u16),

    // ---- Iteration & destructuring ----
    Keys(u16, u16),
    IterInit(u16, u16),
    IterNext(u16, u16, u32),
    IterEnd(u16),
    ToArray(u16, u16),
    SpreadSnap(u16, u16),
    MapSpreadSnap(u16, u16),
    JsxSpreadSnap(u16, u16),
    SliceFrom(u16, u16, u16),
    ObjectRest(u16, u16, u16, u16),
    RequireObj(u16),

    // ---- Control flow ----
    Jump(u32),
    JumpBack(u32),
    JumpIfFalsy(u16, u32),
    JumpIfTruthy(u16, u32),
    JumpIfPresent(u16, u32),
    JumpIfUndef(u16, u32),
    JumpIfNotUndef(u16, u32),
    JumpIfNull(u16, u32),
    JumpIfNotNull(u16, u32),
    JumpIfType(u16, JsType, u32),
    JumpIfNotType(u16, JsType, u32),
    JumpIfStrictEq(u16, u16, u32),
    JumpIfStrictNe(u16, u16, u32),
    JumpIfLt(u16, u16, u32),
    JumpIfNotLt(u16, u16, u32),
    JumpIfInstanceOf(u16, u16, u32),
    JumpIfNotInstanceOf(u16, u16, u32),
    JumpIfInstanceOfGlobal(u16, u16, u16, u32),
    JumpIfNotInstanceOfGlobal(u16, u16, u16, u32),
    Return(u16),
    Throw(u16),
    Rethrow(u16, u16),
    Await(u16, u16),
    RuntimeError(u16),
}

/// Exception handler range in `Chunk::handlers` (ordered inner-to-outer).
#[derive(Debug, Clone, Copy)]
pub(crate) struct TryHandler {
    pub start_pc: u32,
    pub end_pc: u32,
    pub handler_pc: u32,
    /// Register receiving the caught JS value (`catch`) or pending thrown value (`finally`).
    pub val_reg: u16,
    /// For `finally`: register receiving the original error string (`Value::Str`).
    pub text_reg: u16,
    /// For `finally`: register set to `Value::Int(2)` (Throw completion tag).
    pub kind_reg: u16,
    pub is_finally: bool,
    /// Active `for-of` iterator count at handler entry; unwind closes `iters[iter_base..]`.
    pub iter_base: u16,
    /// Active fragment/element counts at handler entry; unwind aborts `frags[frag_base..]` and `elems[elem_base..]`.
    pub frag_base: u16,
    pub elem_base: u16,
}

#[derive(Debug)]
pub(crate) enum AttrItem {
    Str(Sym, Rc<str>),
    Bare(Sym),
    Reg(Sym),
    Spread,
}

#[derive(Debug)]
pub(crate) struct AttrPlan {
    pub start: u16,
    pub items: Vec<AttrItem>,
}

#[derive(Debug)]
pub(crate) enum StaticNode {
    Text(Rc<str>),
    Special { text: Rc<str>, id: Option<u32> },
}

#[derive(Debug)]
pub(crate) struct MountSpec {
    pub child_name: Option<Sym>,
    pub child_has_children: bool,
    pub child_local_reg: u16,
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

/// Compiled register bytecode for a function, lambda, or expression.
#[derive(Debug)]
pub(crate) struct Chunk {
    /// Monotonic id used as an IC key (immune to allocator address reuse after `loadModule` drops).
    pub id: u64,
    pub ops: Vec<RegOp>,
    pub consts: Vec<Value>,
    pub syms: Vec<Sym>,
    pub lambdas: Vec<Rc<Lambda>>,
    pub classes: Vec<Rc<ClassDef>>,
    pub captures: Vec<CaptureSpec>,
    pub spreads: Vec<SpreadPlan>,
    pub map_spreads: Vec<MapSpreadPlan>,
    pub attr_plans: Vec<AttrPlan>,
    pub static_nodes: Vec<Vec<StaticNode>>,
    pub mount_specs: Vec<MountSpec>,
    pub handlers: Vec<TryHandler>,
    pub param_slots: Vec<LocalSlot>,
    pub rest_param: Option<LocalSlot>,
    pub this_slot: Option<LocalSlot>,
    pub super_slot: Option<LocalSlot>,
    pub self_slot: Option<LocalSlot>,
    pub priv_slot: Option<LocalSlot>,
    pub num_regs: u16,
    pub num_cells: u16,
    pub num_iters: u16,
    pub num_frags: u16,
    pub num_elems: u16,
    pub num_ic: u16,
    /// True when every parameter is a plain non-captured register with no defaults and no `...rest`.
    pub simple_params: bool,
    /// True when `...rest` stays as a virtual `(rest_start, rest_len)` window on `reg_stack`.
    pub virtual_rest: bool,
    /// True when `simple_params && num_cells == 0 && num_iters == 0 && !is_async && ...`.
    pub fast_frame: bool,
    pub name: Option<Sym>,
    pub file: Option<Sym>,
    pub start_line: u32,
    /// Cold `(pc, line)` source-line table consulted only on error unwind or slow fallbacks.
    pub line_table: Vec<(u32, u32)>,
}

impl Chunk {
    #[inline]
    pub(crate) fn line_at(&self, pc: usize) -> u32 {
        let target = pc as u32;
        let idx = self.line_table.partition_point(|(p, _)| *p <= target);
        if idx > 0 {
            self.line_table[idx - 1].1
        } else {
            self.start_line
        }
    }
}

mod compile;
mod exec;

pub(crate) use compile::{compile_expr, compile_func, compile_lambda};
pub(crate) use exec::{Activation, VmFramePool};
