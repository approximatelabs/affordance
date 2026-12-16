//! The runtime reference graph. Keep this match exhaustive when Value gains a new kind.
//! Safe owning handles protect every discovered node while unreachable mutable edges are cleared.
use crate::value::{Arr, Class, Coll, Env, Obj, Object, Value, VarCell};
use ahash::{AHashMap, AHashSet};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[derive(Clone)]
pub(crate) enum Node {
    Arr(Rc<Arr>),
    Object(Rc<Object>),
    Collection(Rc<Obj<Coll>>),
    Cell(Rc<VarCell>),
    Env(Rc<Env>),
    Class(Rc<Class>),
    Method(Rc<crate::value::Method>),
    Bound(Rc<(Value, Value, Vec<Value>)>),
    Regex(Rc<crate::jsregex::JsRegex>),
    Promise(Rc<crate::effects::Promise>),
    Func(Rc<crate::value::Function>),
    Fragment(Rc<Vec<crate::emit::Item>>),
    Module(Rc<crate::modules::Instance>),
}
#[derive(Clone)]
enum Candidate {
    Arr(Weak<Arr>),
    Object(Weak<Object>),
    Collection(Weak<Obj<Coll>>),
    Cell(Weak<VarCell>),
    Module(Weak<crate::modules::Instance>),
}
type Candidates = Rc<RefCell<Vec<Candidate>>>;
thread_local! { static WRITTEN: RefCell<Candidates> = RefCell::new(Rc::default()); }
/// The candidate list in use on this thread: the running instance's, or the thread's own.
fn written<R>(f: impl FnOnce(&mut Vec<Candidate>) -> R) -> R {
    let list = WRITTEN.with(|w| w.borrow().clone());
    f(&mut list.borrow_mut())
}

/// One instance's collection candidates. Instances share no values, so a cycle lies within one
/// instance, and a sweep while it runs walks only what it wrote: its cost does not grow with the
/// other instances on the thread. Dropped after the instance's own values (keep it the last
/// field), it frees the cycles they leave.
#[derive(Default)]
pub(crate) struct Written(Candidates);
/// Restores the thread's previous candidate list.
pub(crate) struct WrittenScope(Option<Candidates>);
impl Written {
    /// Use this list on this thread until the scope is dropped.
    pub(crate) fn scope(&self) -> WrittenScope {
        WrittenScope(Some(WRITTEN.with(|w| w.replace(self.0.clone()))))
    }
}
impl Drop for WrittenScope {
    fn drop(&mut self) {
        if let Some(prev) = self.0.take() {
            WRITTEN.with(|w| *w.borrow_mut() = prev);
        }
    }
}
impl Drop for Written {
    fn drop(&mut self) {
        if !self.0.borrow().is_empty() {
            let _scope = self.scope();
            sweep();
        }
    }
}

impl Node {
    pub(crate) fn of(value: &Value) -> Option<Self> {
        match value {
            Value::List(v) => Some(Self::Arr(v.clone())),
            Value::Map(v) => Some(Self::Object(v.clone())),
            Value::Coll(v) => Some(Self::Collection(v.clone())),
            Value::Lambda(_, v) => Some(Self::Env(v.clone())),
            Value::Class(v) => Some(Self::Class(v.clone())),
            Value::Method(v) => Some(Self::Method(v.clone())),
            Value::Bound(v) => Some(Self::Bound(v.clone())),
            Value::Promise(v) => Some(Self::Promise(v.clone())),
            Value::Regex(v) => Some(Self::Regex(v.clone())),
            Value::Func(v) => Some(Self::Func(v.clone())),
            Value::Frag(v) => Some(Self::Fragment(v.clone())),
            Value::Undef
            | Value::None
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Float(_)
            | Value::BigInt(_)
            | Value::Str(_)
            | Value::Native(_)
            | Value::Setter(_)
            | Value::Token(..) => None,
        }
    }
    pub(crate) fn id(&self) -> usize {
        match self {
            Self::Arr(v) => Rc::as_ptr(v) as usize,
            Self::Object(v) => Rc::as_ptr(v) as usize,
            Self::Collection(v) => Rc::as_ptr(v) as usize,
            Self::Cell(v) => Rc::as_ptr(v) as usize,
            Self::Env(v) => Rc::as_ptr(v) as usize,
            Self::Class(v) => Rc::as_ptr(v) as usize,
            Self::Method(v) => Rc::as_ptr(v) as usize,
            Self::Bound(v) => Rc::as_ptr(v) as usize,
            Self::Regex(v) => Rc::as_ptr(v) as usize,
            Self::Promise(v) => Rc::as_ptr(v) as usize,
            Self::Func(v) => Rc::as_ptr(v) as usize,
            Self::Fragment(v) => Rc::as_ptr(v) as usize,
            Self::Module(v) => Rc::as_ptr(v) as usize,
        }
    }
    fn strong(&self) -> usize {
        match self {
            Self::Arr(v) => Rc::strong_count(v),
            Self::Object(v) => Rc::strong_count(v),
            Self::Collection(v) => Rc::strong_count(v),
            Self::Cell(v) => Rc::strong_count(v),
            Self::Env(v) => Rc::strong_count(v),
            Self::Class(v) => Rc::strong_count(v),
            Self::Method(v) => Rc::strong_count(v),
            Self::Bound(v) => Rc::strong_count(v),
            Self::Regex(v) => Rc::strong_count(v),
            Self::Promise(v) => Rc::strong_count(v),
            Self::Func(v) => Rc::strong_count(v),
            Self::Fragment(v) => Rc::strong_count(v),
            Self::Module(v) => Rc::strong_count(v),
        }
    }
    /// Visit every strong runtime reference, with multiplicity, without temporary `Vec` clones.
    /// ASTs and token/text storage have no mutable runtime references. A failed borrow defers
    /// collection rather than guessing roots.
    pub(crate) fn for_each_child(&self, f: impl FnMut(Node)) -> Result<(), ()> {
        self.visit_children::<false>(f)
    }
    /// Same as `for_each_child`, skipping already-acyclic/checked containers before cloning `Rc`.
    fn for_each_nonleaf_child(&self, f: impl FnMut(Node)) -> Result<(), ()> {
        self.visit_children::<true>(f)
    }
    fn visit_children<const SKIP_LEAVES: bool>(&self, mut f: impl FnMut(Node)) -> Result<(), ()> {
        #[inline]
        fn emit<const SKIP_LEAVES: bool>(v: &Value, f: &mut impl FnMut(Node)) {
            if SKIP_LEAVES && is_cycle_leaf_value(v) {
                return;
            }
            if let Some(n) = Node::of(v) {
                f(n);
            }
        }
        match self {
            Self::Arr(v) => {
                for item in v.try_read().map_err(|_| ())?.iter() {
                    emit::<SKIP_LEAVES>(item, &mut f);
                }
            }
            Self::Object(v) => {
                for val in v.try_read().map_err(|_| ())?.values() {
                    emit::<SKIP_LEAVES>(val, &mut f);
                }
                if let Some(ext) = v.ext() {
                    f(Self::Class(ext.class.clone()));
                    for val in ext.private.try_borrow().map_err(|_| ())?.values() {
                        emit::<SKIP_LEAVES>(val, &mut f);
                    }
                    for val in ext.hidden.try_borrow().map_err(|_| ())?.values() {
                        emit::<SKIP_LEAVES>(val, &mut f);
                    }
                }
            }
            Self::Collection(v) => {
                for (k, val) in v.try_read().map_err(|_| ())?.iter() {
                    emit::<SKIP_LEAVES>(k, &mut f);
                    emit::<SKIP_LEAVES>(val, &mut f);
                }
            }
            Self::Cell(v) => emit::<SKIP_LEAVES>(&*v.value.try_borrow().map_err(|_| ())?, &mut f),
            Self::Env(v) => {
                f(Self::Module(v.module.clone()));
                for (_, c) in v.iter() {
                    f(Self::Cell(c.clone()));
                }
            }
            Self::Class(v) => {
                if !SKIP_LEAVES || (!v.statics.is_checked() && !v.statics.is_acyclic()) {
                    f(Self::Object(v.statics.clone()));
                }
                if !SKIP_LEAVES || (!v.private_statics.is_checked() && !v.private_statics.is_acyclic()) {
                    f(Self::Object(v.private_statics.clone()));
                }
                if let Some(p) = &v.parent {
                    f(Self::Class(p.clone()));
                }
                for val in v
                    .ctor
                    .iter()
                    .chain(v.methods.values())
                    .chain(v.getters.values())
                    .chain(v.setters.values())
                    .chain(v.static_getters.values())
                    .chain(v.static_setters.values())
                    .chain(v.static_methods.values())
                    .chain(v.fields.iter().filter_map(|field| field.init.as_ref()))
                {
                    emit::<SKIP_LEAVES>(val, &mut f);
                }
                for member in v.private_members.values() {
                    for val in member.method.iter().chain(member.get.iter()).chain(member.set.iter()) {
                        emit::<SKIP_LEAVES>(val, &mut f);
                    }
                }
            }
            Self::Method(v) => {
                f(Self::Class(v.home.clone()));
                emit::<SKIP_LEAVES>(&v.function, &mut f);
            }
            Self::Bound(v) => {
                emit::<SKIP_LEAVES>(&v.0, &mut f);
                emit::<SKIP_LEAVES>(&v.1, &mut f);
                for arg in &v.2 {
                    emit::<SKIP_LEAVES>(arg, &mut f);
                }
            }
            Self::Func(v) => f(Self::Module(v.module.clone())),
            Self::Module(v) => {
                for cell in v.bindings.try_borrow().map_err(|_| ())?.values() {
                    match cell {
                        crate::modules::Cell::Ready(value) => emit::<SKIP_LEAVES>(value, &mut f),
                        crate::modules::Cell::Alias(module, _) => f(Self::Module(module.clone())),
                        _ => {}
                    }
                }
            }
            Self::Regex(_) | Self::Fragment(_) => {}
            Self::Promise(v) => {
                if let Some(val) = v.state.borrow().value() {
                    emit::<SKIP_LEAVES>(val, &mut f);
                }
            }
        }
        Ok(())
    }
    pub(crate) fn already_frozen(&self) -> bool {
        match self {
            Self::Arr(v) => v.is_deep(),
            Self::Object(v) => v.is_deep(),
            Self::Collection(v) => v.is_deep(),
            Self::Cell(v) => v.frozen.get(),
            Self::Regex(v) => v.frozen.get(),
            Self::Promise(v) => v.frozen.get(),
            Self::Module(v) => v.frozen.get(),
            _ => false,
        }
    }
    pub(crate) fn freeze(&self) {
        match self {
            Self::Arr(v) => v.mark_deep(),
            Self::Object(v) => v.mark_deep(),
            Self::Collection(v) => v.mark_deep(),
            Self::Cell(v) => v.frozen.set(true),
            Self::Regex(v) => v.frozen.set(true),
            Self::Promise(v) => v.frozen.set(true),
            Self::Module(v) => v.frozen.set(true),
            _ => {}
        }
    }
    pub(crate) fn mark_derived(&self) {
        match self {
            Self::Arr(v) => v.mark_derived(),
            Self::Object(v) => v.mark_derived(),
            Self::Collection(v) => v.mark_derived(),
            _ => {}
        }
    }
    fn is_cycle_leaf(&self) -> bool {
        match self {
            Self::Arr(v) => v.is_checked() || v.is_acyclic(),
            Self::Object(v) => v.is_checked() || v.is_acyclic(),
            Self::Collection(v) => v.is_checked() || v.is_acyclic(),
            _ => false,
        }
    }
    fn mark_acyclic(&self) {
        match self {
            Self::Arr(v) => v.mark_acyclic(),
            Self::Object(v) => v.mark_acyclic(),
            Self::Collection(v) => v.mark_acyclic(),
            _ => {}
        }
    }
    fn clear_noted(&self) {
        match self {
            Self::Arr(v) => v.clear_noted(),
            Self::Object(v) => v.clear_noted(),
            Self::Collection(v) => v.clear_noted(),
            _ => {}
        }
    }
    fn is_mutable_edge_holder(&self) -> bool {
        match self {
            Self::Arr(v) => !v.is_deep(),
            Self::Object(v) => !v.is_deep(),
            Self::Collection(v) => !v.is_deep(),
            Self::Cell(v) => !v.frozen.get(),
            Self::Module(v) => !v.frozen.get(),
            Self::Promise(v) => !v.frozen.get() || v.state.try_borrow().map_or(true, |s| s.value().is_none()),
            _ => false,
        }
    }
    fn clear(&self) {
        match self {
            Self::Arr(v) => {
                if let Ok(mut data) = v.data_mut() {
                    data.clear()
                }
            }
            Self::Object(v) => {
                if let Ok(mut data) = v.data_mut() {
                    data.clear()
                }
                if let Some(ext) = v.ext() {
                    if let Ok(mut data) = ext.private.try_borrow_mut() {
                        data.clear()
                    }
                    if let Ok(mut data) = ext.hidden.try_borrow_mut() {
                        data.clear()
                    }
                }
            }
            Self::Collection(v) => {
                if let Ok(mut data) = v.data_mut() {
                    data.clear()
                }
            }
            Self::Cell(v) => {
                if let Ok(mut data) = v.value.try_borrow_mut() {
                    *data = Value::Undef
                }
            }
            Self::Env(_) | Self::Class(_) | Self::Method(_) | Self::Bound(_) | Self::Regex(_) | Self::Promise(_) => {}
            Self::Module(v) => {
                if let Ok(mut bindings) = v.bindings.try_borrow_mut() {
                    bindings.clear();
                }
            }
            Self::Func(_) | Self::Fragment(_) => {}
        }
    }
}
impl Candidate {
    fn node(&self) -> Option<Node> {
        match self {
            Self::Arr(v) => v.upgrade().map(Node::Arr),
            Self::Object(v) => v.upgrade().map(Node::Object),
            Self::Collection(v) => v.upgrade().map(Node::Collection),
            Self::Cell(v) => v.upgrade().map(Node::Cell),
            Self::Module(v) => v.upgrade().map(Node::Module),
        }
    }
    fn id(&self) -> usize {
        match self {
            Self::Arr(v) => v.as_ptr() as usize,
            Self::Object(v) => v.as_ptr() as usize,
            Self::Collection(v) => v.as_ptr() as usize,
            Self::Cell(v) => v.as_ptr() as usize,
            Self::Module(v) => v.as_ptr() as usize,
        }
    }
}

#[inline]
fn is_cycle_leaf_value(value: &Value) -> bool {
    match value {
        Value::List(v) => v.is_checked() || v.is_acyclic(),
        Value::Map(v) => v.is_checked() || v.is_acyclic(),
        Value::Coll(v) => v.is_checked() || v.is_acyclic(),
        Value::Frag(_) | Value::Regex(_) => true,
        _ => false,
    }
}

/// Whether writing `value` somewhere can close a cycle: it must reach other values. A fragment,
/// regex, or deeply frozen acyclic/checked container holds no mutable path back, so a container
/// they are written into need not be checked for them.
#[inline]
fn may_close_cycle(value: &Value) -> bool {
    !is_cycle_leaf_value(value) && Node::of(value).is_some()
}

pub(crate) fn note_write(target: &Value, value: &Value) {
    if !may_close_cycle(value) {
        return;
    }
    let candidate = match target {
        Value::List(v) => {
            if v.is_noted() {
                return;
            }
            v.mark_noted();
            Candidate::Arr(Rc::downgrade(v))
        }
        Value::Map(v) => {
            if v.is_noted() {
                return;
            }
            v.mark_noted();
            Candidate::Object(Rc::downgrade(v))
        }
        Value::Coll(v) => {
            if v.is_noted() {
                return;
            }
            v.mark_noted();
            Candidate::Collection(Rc::downgrade(v))
        }
        _ => return,
    };
    written(|w| w.push(candidate));
}
pub(crate) fn note_module_write(module: &Rc<crate::modules::Instance>, value: &Value) {
    if may_close_cycle(value) {
        written(|w| w.push(Candidate::Module(Rc::downgrade(module))));
    }
}
pub(crate) fn note_cell_write(cell: &Rc<VarCell>, value: &Value) {
    if may_close_cycle(value) {
        written(|w| w.push(Candidate::Cell(Rc::downgrade(cell))));
    }
}

pub(crate) fn sweep() {
    let candidates = written(std::mem::take);
    if candidates.is_empty() {
        return;
    }
    let mut nodes: Vec<Node> = Vec::new();
    let mut index: AHashMap<usize, usize> = AHashMap::new();
    let mut edges: Vec<Vec<usize>> = Vec::new();
    let insert =
        |node: Node, nodes: &mut Vec<Node>, index: &mut AHashMap<usize, usize>, edges: &mut Vec<Vec<usize>>| {
            let id = node.id();
            if let Some(&i) = index.get(&id) {
                return i;
            }
            let i = nodes.len();
            index.insert(id, i);
            nodes.push(node);
            edges.push(Vec::new());
            i
        };
    for candidate in &candidates {
        if let Some(node) = candidate.node() {
            if node.is_cycle_leaf() {
                node.clear_noted();
            } else {
                insert(node, &mut nodes, &mut index, &mut edges);
            }
        }
    }
    if nodes.is_empty() {
        return;
    }
    let mut expanded = vec![false; nodes.len()];
    let mut work: Vec<usize> = (0..nodes.len()).collect();
    let mut child_buf = Vec::new();
    while let Some(i) = work.pop() {
        if expanded[i] {
            continue;
        }
        expanded[i] = true;
        child_buf.clear();
        if nodes[i].for_each_nonleaf_child(|child| child_buf.push(child)).is_err() {
            written(|w| w.extend(candidates));
            return;
        }
        for child in child_buf.drain(..) {
            if child.is_cycle_leaf() {
                continue;
            }
            let j = insert(child, &mut nodes, &mut index, &mut edges);
            if expanded.len() < nodes.len() {
                expanded.resize(nodes.len(), false);
            }
            edges[i].push(j);
            if !expanded[j] {
                work.push(j);
            }
        }
    }
    let n = nodes.len();
    let mut incoming = vec![0usize; n];
    for children in &edges {
        for &j in children {
            incoming[j] += 1;
        }
    }
    // Each node has exactly one collector-owned handle. Everything beyond it and the
    // graph's incoming edges is an external owner, including snapshots and frozen state.
    let mut live = vec![false; n];
    let mut work = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        if node.strong() > incoming[i] + 1 {
            live[i] = true;
            work.push(i);
        }
    }
    while let Some(i) = work.pop() {
        for &j in &edges[i] {
            if !live[j] {
                live[j] = true;
                work.push(j);
            }
        }
    }
    for (i, node) in nodes.iter().enumerate() {
        if !live[i] {
            node.clear();
        }
    }
    // Any live deep-frozen container that does not lie on any cycle and cannot reach a mutable
    // node can never join a cycle in the future: mark it acyclic so later sweeps skip it.
    mark_frozen_acyclic(&nodes, &edges, &live);
    let mut seen = AHashSet::with_capacity(candidates.len());
    let again = candidates
        .into_iter()
        .filter(|c| {
            let Some(&i) = index.get(&c.id()) else {
                return false;
            };
            if live[i] && !nodes[i].is_cycle_leaf() && seen.insert(c.id()) {
                true
            } else {
                nodes[i].clear_noted();
                false
            }
        })
        .collect::<Vec<_>>();
    written(|w| w.extend(again));
    drop(nodes);
}

/// Iterative Tarjan SCC + reachability of mutable nodes over `live` nodes.
/// Marks any live deep-frozen container (`Arr`, `Object`, `Collection`) in a trivial SCC (size 1,
/// no self-edge) that cannot reach any mutable node as `ACYCLIC`.
fn mark_frozen_acyclic(nodes: &[Node], edges: &[Vec<usize>], live: &[bool]) {
    let n = nodes.len();
    // Skip work if no live deep-frozen container is present.
    if !nodes.iter().enumerate().any(|(i, node)| {
        live[i]
            && match node {
                Node::Arr(v) => v.is_deep(),
                Node::Object(v) => v.is_deep(),
                Node::Collection(v) => v.is_deep(),
                _ => false,
            }
    }) {
        return;
    }
    let mut disc = vec![0u32; n];
    let mut low = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut scc_stack: Vec<usize> = Vec::new();
    let mut dfs_stack: Vec<(usize, usize)> = Vec::new();
    let mut timer = 0u32;
    let mut in_cycle = vec![false; n];
    let mut scc_order: Vec<Vec<usize>> = Vec::new();

    for start in 0..n {
        if !live[start] || disc[start] != 0 {
            continue;
        }
        timer += 1;
        disc[start] = timer;
        low[start] = timer;
        on_stack[start] = true;
        scc_stack.push(start);
        dfs_stack.push((start, 0));

        while let Some((u, ei)) = dfs_stack.last_mut() {
            let u = *u;
            if *ei < edges[u].len() {
                let v = edges[u][*ei];
                *ei += 1;
                if v == u {
                    in_cycle[u] = true;
                }
                if !live[v] {
                    continue;
                }
                if disc[v] == 0 {
                    timer += 1;
                    disc[v] = timer;
                    low[v] = timer;
                    on_stack[v] = true;
                    scc_stack.push(v);
                    dfs_stack.push((v, 0));
                } else if on_stack[v] && disc[v] < low[u] {
                    low[u] = disc[v];
                }
            } else {
                dfs_stack.pop();
                if let Some(&(p, _)) = dfs_stack.last()
                    && low[u] < low[p]
                {
                    low[p] = low[u];
                }
                if low[u] == disc[u] {
                    let mut comp = Vec::new();
                    while let Some(w) = scc_stack.pop() {
                        on_stack[w] = false;
                        comp.push(w);
                        if w == u {
                            break;
                        }
                    }
                    if comp.len() > 1 {
                        for &w in &comp {
                            in_cycle[w] = true;
                        }
                    }
                    // Tarjan emits SCCs in reverse topological order (sinks first).
                    scc_order.push(comp);
                }
            }
        }
    }

    let mut reaches_mutable = vec![false; n];
    for comp in &scc_order {
        let mut mut_here = false;
        for &u in comp {
            if nodes[u].is_mutable_edge_holder() {
                mut_here = true;
                break;
            }
            for &v in &edges[u] {
                if reaches_mutable[v] {
                    mut_here = true;
                    break;
                }
            }
            if mut_here {
                break;
            }
        }
        if mut_here {
            for &u in comp {
                reaches_mutable[u] = true;
            }
        } else if comp.len() == 1 {
            let u = comp[0];
            if !in_cycle[u] {
                nodes[u].mark_acyclic();
            }
        }
    }
}
