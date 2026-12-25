//! The runtime reference graph. Keep this match exhaustive when Value gains a new kind.
//! Safe owning handles protect every discovered node while unreachable mutable edges are cleared.
use crate::hash::HashMap;
use crate::value::{Arr, Class, Coll, Env, Obj, Object, Value, VarCell};
use std::{
    cell::RefCell,
    collections::hash_map::Entry,
    ops::Range,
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
pub struct Written(Candidates);
/// Restores the thread's previous candidate list.
pub struct WrittenScope(Option<Candidates>);
impl Written {
    /// Use this list on this thread until the scope is dropped.
    pub fn scope(&self) -> WrittenScope {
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
    /// Visit the runtime references that may lead to something not frozen yet.
    pub(crate) fn for_each_unfrozen_child(&self, f: impl FnMut(Node)) -> Result<(), ()> {
        self.visit_children::<false>(f)
    }
    /// Visit every strong runtime reference, with multiplicity, but those to already-acyclic/checked
    /// containers. ASTs and token/text storage have no mutable runtime references. A failed borrow
    /// defers collection rather than guessing roots.
    fn for_each_nonleaf_child(&self, f: impl FnMut(Node)) -> Result<(), ()> {
        self.visit_children::<true>(f)
    }
    /// The references are looked at before `Rc`s are cloned and without temporary `Vec`s: most lead
    /// to what is skipped (`SKIP_LEAVES`: the leaves of a cycle search, or else what is frozen).
    fn visit_children<const SKIP_LEAVES: bool>(&self, mut f: impl FnMut(Node)) -> Result<(), ()> {
        #[inline]
        fn emit<const SKIP_LEAVES: bool>(v: &Value, f: &mut impl FnMut(Node)) {
            let skipped = if SKIP_LEAVES {
                is_cycle_leaf_value(v)
            } else {
                is_frozen_value(v)
            };
            if skipped {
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
                if SKIP_LEAVES || !v.module.frozen.get() {
                    f(Self::Module(v.module.clone()));
                }
                for (_, c) in v.iter() {
                    if SKIP_LEAVES || !c.frozen.get() {
                        f(Self::Cell(c.clone()));
                    }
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
                for cell in v.cells.try_borrow().map_err(|_| ())?.iter() {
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
    /// Whether it holds a mark that says it is frozen. The others cannot change themselves.
    pub(crate) fn can_be_marked(&self) -> bool {
        match self {
            Self::Arr(_)
            | Self::Object(_)
            | Self::Collection(_)
            | Self::Cell(_)
            | Self::Regex(_)
            | Self::Promise(_)
            | Self::Module(_) => true,
            Self::Env(_) | Self::Class(_) | Self::Method(_) | Self::Bound(_) | Self::Func(_) | Self::Fragment(_) => {
                false
            }
        }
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
                if let Ok(mut cells) = v.cells.try_borrow_mut() {
                    cells.clear();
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
}

/// Whether all that `value` leads to is known to be frozen (or there is nothing).
#[inline]
pub(crate) fn is_frozen_value(value: &Value) -> bool {
    match value {
        Value::List(v) => v.is_deep(),
        Value::Map(v) => v.is_deep(),
        Value::Coll(v) => v.is_deep(),
        Value::Regex(v) => v.frozen.get(),
        Value::Promise(v) => v.frozen.get(),
        Value::Func(v) => v.module.frozen.get(),
        Value::Lambda(_, env) => env.module.frozen.get() && env.locals.iter().all(|(_, cell)| cell.frozen.get()),
        Value::Class(_) | Value::Method(_) | Value::Bound(_) => false,
        Value::Undef
        | Value::None
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::BigInt(_)
        | Value::Str(_)
        | Value::Native(_)
        | Value::Setter(_)
        | Value::Token(..)
        | Value::Frag(_) => true,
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

/// The values a sweep looks at: those written to, and all that is reached from them. Each is a
/// node once, and refers to others by their places.
#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    /// Where each node is, by its address.
    places: HashMap<usize, u32>,
    /// Every reference, those of a node together and the nodes in order.
    edges: Vec<u32>,
    /// Where each node's references start in `edges`, and the end of the last's.
    starts: Vec<u32>,
    /// How many references each node has from the others.
    incoming: Vec<u32>,
}

impl Graph {
    /// An empty one with room for `nodes`.
    fn with_room(nodes: usize) -> Self {
        Graph {
            nodes: Vec::with_capacity(nodes),
            places: HashMap::with_capacity_and_hasher(nodes, Default::default()),
            edges: Vec::with_capacity(2 * nodes),
            starts: Vec::with_capacity(nodes + 1),
            incoming: Vec::with_capacity(nodes),
        }
    }
    fn place(&mut self, node: Node) -> usize {
        match self.places.entry(node.id()) {
            Entry::Occupied(place) => *place.get() as usize,
            Entry::Vacant(place) => {
                place.insert(self.nodes.len() as u32);
                self.nodes.push(node);
                self.incoming.push(0);
                self.nodes.len() - 1
            }
        }
    }
    /// Add what the nodes refer to until all of it is there. An error when one is in use.
    fn close(&mut self) -> Result<(), ()> {
        let mut next = 0;
        while let Some(node) = self.nodes.get(next).cloned() {
            self.starts.push(self.edges.len() as u32);
            node.for_each_nonleaf_child(|child| {
                if !child.is_cycle_leaf() {
                    let at = self.place(child);
                    self.incoming[at] += 1;
                    self.edges.push(at as u32);
                }
            })?;
            next += 1;
        }
        self.starts.push(self.edges.len() as u32);
        Ok(())
    }
    /// Which of `edges` are those of the node at a place.
    fn edges_of(&self, at: usize) -> Range<usize> {
        self.starts[at] as usize..self.starts[at + 1] as usize
    }
}

pub(crate) fn sweep() {
    thread_local! {
        /// How many nodes the last graph had: an agent's sweeps look at about as many each time.
        static NODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    let candidates = written(std::mem::take);
    if candidates.is_empty() {
        return;
    }
    let mut graph = Graph::with_room(NODES.get().min(1 << 12));
    // Where each candidate is, for those that are alive and can be on a cycle.
    let places: Vec<Option<usize>> = candidates
        .iter()
        .map(|candidate| {
            let node = candidate.node()?;
            if node.is_cycle_leaf() {
                node.clear_noted();
                return None;
            }
            Some(graph.place(node))
        })
        .collect();
    if graph.nodes.is_empty() {
        return;
    }
    if graph.close().is_err() {
        written(|w| w.extend(candidates));
        return;
    }
    // Each node has exactly one collector-owned handle. Everything beyond it and the
    // graph's incoming edges is an external owner, including snapshots and frozen state.
    let n = graph.nodes.len();
    NODES.set(n);
    let mut live = vec![false; n];
    let mut work = Vec::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.strong() > graph.incoming[i] as usize + 1 {
            live[i] = true;
            work.push(i);
        }
    }
    while let Some(i) = work.pop() {
        for &j in &graph.edges[graph.edges_of(i)] {
            if !live[j as usize] {
                live[j as usize] = true;
                work.push(j as usize);
            }
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !live[i] {
            node.clear();
        }
    }
    // Any live deep-frozen container that does not lie on any cycle and cannot reach a mutable
    // node can never join a cycle in the future: mark it acyclic so later sweeps skip it.
    mark_frozen_acyclic(&graph, &live);
    let mut listed = vec![false; n];
    let again = candidates.into_iter().zip(places).filter_map(|(candidate, place)| {
        let i = place?;
        if live[i] && !graph.nodes[i].is_cycle_leaf() && !std::mem::replace(&mut listed[i], true) {
            return Some(candidate);
        }
        graph.nodes[i].clear_noted();
        None
    });
    let again: Vec<Candidate> = again.collect();
    written(|w| w.extend(again));
}

/// Iterative Tarjan SCC + reachability of mutable nodes over `live` nodes.
/// Marks any live deep-frozen container (`Arr`, `Object`, `Collection`) in a trivial SCC (size 1,
/// no self-edge) that cannot reach any mutable node as `ACYCLIC`.
fn mark_frozen_acyclic(graph: &Graph, live: &[bool]) {
    let Graph { nodes, edges, .. } = graph;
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
    let mut reaches_mutable = vec![false; n];
    let mut scc_stack: Vec<usize> = Vec::new();
    // Each node on the way down, and its next reference to follow.
    let mut dfs_stack: Vec<(usize, usize)> = Vec::new();
    let mut timer = 0u32;

    for start in 0..n {
        if !live[start] || disc[start] != 0 {
            continue;
        }
        timer += 1;
        disc[start] = timer;
        low[start] = timer;
        on_stack[start] = true;
        scc_stack.push(start);
        dfs_stack.push((start, graph.edges_of(start).start));

        while let Some((u, next)) = dfs_stack.last_mut() {
            let u = *u;
            if *next < graph.edges_of(u).end {
                let v = edges[*next] as usize;
                *next += 1;
                if !live[v] {
                    continue;
                }
                if disc[v] == 0 {
                    timer += 1;
                    disc[v] = timer;
                    low[v] = timer;
                    on_stack[v] = true;
                    scc_stack.push(v);
                    dfs_stack.push((v, graph.edges_of(v).start));
                } else if on_stack[v] && disc[v] < low[u] {
                    low[u] = disc[v];
                }
                continue;
            }
            dfs_stack.pop();
            if let Some(&(p, _)) = dfs_stack.last()
                && low[u] < low[p]
            {
                low[p] = low[u];
            }
            if low[u] != disc[u] {
                continue;
            }
            // The component `u` was reached first in. All that it reaches outside itself has been
            // settled, since Tarjan emits SCCs in reverse topological order (sinks first).
            let first = scc_stack.iter().rposition(|&w| w == u).expect("it is on the stack");
            let component = &scc_stack[first..];
            let mutable = component.iter().any(|&w| {
                nodes[w].is_mutable_edge_holder()
                    || edges[graph.edges_of(w)].iter().any(|&v| reaches_mutable[v as usize])
            });
            for &w in component {
                on_stack[w] = false;
                reaches_mutable[w] = mutable;
            }
            if !mutable && component.len() == 1 && !edges[graph.edges_of(u)].contains(&(u as u32)) {
                nodes[u].mark_acyclic();
            }
            scc_stack.truncate(first);
        }
    }
}
